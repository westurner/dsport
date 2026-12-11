//! MyST Markdown to `docutilsrs` doctree lowering.
//!
//! The HTML renderer is intentionally kept separate from this module. Sphinx
//! needs a docutils-shaped tree for transforms, persistence, references, and
//! writers; converting Markdown to HTML first would bypass all of those
//! stages.

use docutilsrs::doctree::NodeId;
use docutilsrs::{Doctree, NodeKind};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use crate::{directives, frontmatter, preprocess, role};

/// Configuration for the Markdown-to-doctree bridge.
///
/// Mirrors [`docutilsrs::ParserOptions`] for input-safety and include-path
/// controls (`file_insertion_enabled`, `raw_enabled`, `root_prefix`,
/// `source_root`, `include_outside_srcroot_patterns`) while retaining upstream
/// `MyST-Parser` (`MdParserConfig` / `myst_*`) options.
#[derive(Debug, Clone)]
pub struct DoctreeOptions {
    pub enable_tables: bool,
    pub enable_footnotes: bool,
    pub enable_strikethrough: bool,
    pub enable_tasklists: bool,
    pub enable_heading_attributes: bool,
    pub enable_gfm: bool,
    pub enable_definition_lists: bool,
    pub enable_table_spans: bool,
    /// Parse embedded rST with Sphinx-compatible diagnostics and transforms.
    pub sphinx_eval_rst: bool,
    pub substitutions: BTreeMap<String, String>,
    /// Optional prefix prepended when an included path starts with `/`
    /// (mirrors [`docutilsrs::ParserOptions::root_prefix`]).
    pub root_prefix: Option<PathBuf>,
    /// Root directory that MyST include directives may read from (`None` allows
    /// relative includes outside the document directory, matching MyST-Parser/Sphinx).
    pub source_root: Option<PathBuf>,
    /// Glob patterns (relative to `source_root`, or absolute) permitting
    /// specific files outside `source_root` such as `../README.md`.
    pub include_outside_srcroot_patterns: Vec<String>,
    /// Enable `{include}` and delegated RST file-insertion directives.
    pub file_insertion_enabled: bool,
    /// Enable raw HTML passthrough, `{raw}` directives/roles, and delegated RST `.. raw::`.
    pub raw_enabled: bool,
    /// Upstream `MyST-Parser` (`MdParserConfig`) enabled extension names.
    pub enable_extensions: BTreeSet<String>,
    /// Upstream `MyST-Parser` (`MdParserConfig`) disabled CommonMark syntax names.
    pub disable_syntax: Vec<String>,
    /// Preserved upstream `MyST-Parser` Python configuration entries (normalized
    /// without the `myst_` prefix).
    pub python_config: BTreeMap<String, serde_yaml::Value>,
}

impl Default for DoctreeOptions {
    fn default() -> Self {
        Self {
            enable_tables: true,
            enable_footnotes: true,
            enable_strikethrough: true,
            enable_tasklists: true,
            enable_heading_attributes: true,
            enable_gfm: true,
            enable_definition_lists: true,
            enable_table_spans: true,
            sphinx_eval_rst: false,
            substitutions: BTreeMap::new(),
            root_prefix: None,
            source_root: None,
            include_outside_srcroot_patterns: Vec::new(),
            file_insertion_enabled: true,
            raw_enabled: true,
            enable_extensions: BTreeSet::new(),
            disable_syntax: Vec::new(),
            python_config: BTreeMap::new(),
        }
    }
}

impl From<&docutilsrs::ParserOptions> for DoctreeOptions {
    fn from(opts: &docutilsrs::ParserOptions) -> Self {
        Self::default().with_parser_options(opts)
    }
}

impl From<docutilsrs::ParserOptions> for DoctreeOptions {
    fn from(opts: docutilsrs::ParserOptions) -> Self {
        Self::from(&opts)
    }
}

impl DoctreeOptions {
    /// Copy the shared parser-safety and include-path fields from
    /// [`docutilsrs::ParserOptions`].
    pub fn with_parser_options(mut self, opts: &docutilsrs::ParserOptions) -> Self {
        self.file_insertion_enabled = opts.file_insertion_enabled;
        self.raw_enabled = opts.raw_enabled;
        self.root_prefix = opts.root_prefix.clone();
        self.source_root = opts.source_root.clone();
        self.include_outside_srcroot_patterns = opts.include_outside_srcroot_patterns.clone();
        self
    }

    /// Export the shared parser-safety and include-path fields as
    /// [`docutilsrs::ParserOptions`] (used when delegating to `docutilsrs`, for
    /// example inside `{eval-rst}`).
    pub fn parser_options(&self) -> docutilsrs::ParserOptions {
        docutilsrs::ParserOptions {
            file_insertion_enabled: self.file_insertion_enabled,
            raw_enabled: self.raw_enabled,
            root_prefix: self.root_prefix.clone(),
            source_root: self.source_root.clone(),
            include_outside_srcroot_patterns: self.include_outside_srcroot_patterns.clone(),
        }
    }

    /// Apply a configuration entry from either `docutilsrs` parser settings
    /// (`file_insertion_enabled`, `raw_enabled`, `root_prefix`, `source_root`,
    /// `include_outside_srcroot_patterns`) or upstream `MyST-Parser` Python
    /// configuration (`MdParserConfig` field names, with or without the `myst_`
    /// prefix).
    ///
    /// Returns `Ok(true)` if the key was recognized and applied, `Ok(false)` if
    /// the key is unrelated (for example general Docutils settings), or
    /// `Err(message)` on invalid values.
    pub fn apply_python_config_entry(
        &mut self,
        raw_key: &str,
        value: &serde_yaml::Value,
    ) -> Result<bool, String> {
        let key = raw_key.strip_prefix("myst_").unwrap_or(raw_key);
        match key {
            "file_insertion_enabled" => {
                self.file_insertion_enabled = yaml_bool(key, value)?;
                Ok(true)
            }
            "raw_enabled" => {
                self.raw_enabled = yaml_bool(key, value)?;
                Ok(true)
            }
            "root_prefix" => {
                self.root_prefix = yaml_optional_path(key, value)?;
                Ok(true)
            }
            "source_root" => {
                self.source_root = yaml_optional_path(key, value)?;
                Ok(true)
            }
            "include_outside_srcroot_patterns" => {
                self.include_outside_srcroot_patterns = yaml_string_list(key, value)?;
                Ok(true)
            }
            "commonmark_only" => {
                let flag = yaml_bool(key, value)?;
                if flag {
                    self.enable_tables = false;
                    self.enable_strikethrough = false;
                    self.enable_tasklists = false;
                    self.enable_heading_attributes = false;
                    self.enable_gfm = false;
                    self.enable_definition_lists = false;
                    self.enable_table_spans = false;
                }
                self.python_config.insert(key.into(), value.clone());
                Ok(true)
            }
            "gfm_only" => {
                let flag = yaml_bool(key, value)?;
                if flag {
                    self.enable_tables = true;
                    self.enable_strikethrough = true;
                    self.enable_tasklists = true;
                    self.enable_gfm = true;
                    self.enable_heading_attributes = false;
                    self.enable_definition_lists = false;
                    self.enable_table_spans = false;
                }
                self.python_config.insert(key.into(), value.clone());
                Ok(true)
            }
            "enable_extensions" => {
                let exts = yaml_string_list(key, value)?;
                for ext in &exts {
                    if !KNOWN_MYST_EXTENSIONS.contains(&ext.as_str()) {
                        return Err(format!("'enable_extensions' item not recognised: {ext:?}"));
                    }
                }
                self.enable_extensions = exts.into_iter().collect();
                if self.enable_extensions.contains("deflist") {
                    self.enable_definition_lists = true;
                }
                if self.enable_extensions.contains("strikethrough") {
                    self.enable_strikethrough = true;
                }
                if self.enable_extensions.contains("tasklist") {
                    self.enable_tasklists = true;
                }
                if self.enable_extensions.contains("attrs_block")
                    || self.enable_extensions.contains("attrs_inline")
                {
                    self.enable_heading_attributes = true;
                }
                if self.enable_extensions.contains("gfm_autolink") {
                    self.enable_gfm = true;
                }
                self.python_config.insert(key.into(), value.clone());
                Ok(true)
            }
            "disable_syntax" => {
                self.disable_syntax = yaml_string_list(key, value)?;
                self.python_config.insert(key.into(), value.clone());
                Ok(true)
            }
            "substitutions" => {
                let serde_yaml::Value::Mapping(mapping) = value else {
                    return Err(format!("'{key}' is not a mapping"));
                };
                for (sub_k, sub_v) in mapping {
                    if let Some(sub_k) = sub_k.as_str() {
                        let rendered = match sub_v {
                            serde_yaml::Value::String(s) => s.clone(),
                            serde_yaml::Value::Bool(b) => b.to_string(),
                            serde_yaml::Value::Number(n) => n.to_string(),
                            serde_yaml::Value::Null => String::new(),
                            other => serde_yaml::to_string(other)
                                .unwrap_or_default()
                                .trim()
                                .to_owned(),
                        };
                        self.substitutions.insert(sub_k.to_string(), rendered);
                    }
                }
                self.python_config.insert(key.into(), value.clone());
                Ok(true)
            }
            _ if KNOWN_MYST_PYTHON_CONFIG_FIELDS.contains(&key) => {
                self.python_config.insert(key.into(), value.clone());
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Build [`DoctreeOptions`] from a mapping of `docutilsrs` / `MyST-Parser`
    /// Python config keys.
    pub fn from_python_config(
        entries: &BTreeMap<String, serde_yaml::Value>,
    ) -> Result<Self, String> {
        let mut opts = Self::default();
        for (k, v) in entries {
            let _ = opts.apply_python_config_entry(k, v)?;
        }
        Ok(opts)
    }
}

const KNOWN_MYST_EXTENSIONS: &[&str] = &[
    "alert",
    "amsmath",
    "attrs_image",
    "attrs_inline",
    "attrs_block",
    "colon_fence",
    "deflist",
    "dollarmath",
    "fieldlist",
    "gfm_autolink",
    "html_admonition",
    "html_image",
    "linkify",
    "replacements",
    "smartquotes",
    "strikethrough",
    "substitution",
    "tasklist",
];

const KNOWN_MYST_PYTHON_CONFIG_FIELDS: &[&str] = &[
    "all_links_external",
    "colon_fence_exact_match",
    "dmath_allow_digits",
    "dmath_allow_labels",
    "dmath_allow_space",
    "dmath_double_inline",
    "enable_checkboxes",
    "fence_as_directive",
    "footnote_sort",
    "footnote_transition",
    "heading_anchors",
    "heading_slug_func",
    "highlight_code_blocks",
    "html_meta",
    "inventories",
    "linkify_fuzzy_links",
    "links_external_new_tab",
    "mathjax_classes",
    "number_code_blocks",
    "ref_domains",
    "strikethrough_single_tilde",
    "sub_delimiters",
    "suppress_warnings",
    "title_to_header",
    "update_mathjax",
    "url_schemes",
    "words_per_minute",
];

fn yaml_bool(key: &str, value: &serde_yaml::Value) -> Result<bool, String> {
    match value {
        serde_yaml::Value::Bool(b) => Ok(*b),
        serde_yaml::Value::Number(n) if n.as_i64() == Some(0) => Ok(false),
        serde_yaml::Value::Number(n) if n.as_i64() == Some(1) => Ok(true),
        serde_yaml::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(true),
            "false" | "0" | "no" | "off" => Ok(false),
            _ => Err(format!("'{key}' must be a boolean, got {s:?}")),
        },
        _ => Err(format!("'{key}' must be a boolean")),
    }
}

fn yaml_optional_path(key: &str, value: &serde_yaml::Value) -> Result<Option<PathBuf>, String> {
    match value {
        serde_yaml::Value::Null => Ok(None),
        serde_yaml::Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(PathBuf::from(trimmed)))
            }
        }
        _ => Err(format!("'{key}' must be a path string or null")),
    }
}

fn yaml_string_list(key: &str, value: &serde_yaml::Value) -> Result<Vec<String>, String> {
    match value {
        serde_yaml::Value::Sequence(seq) => seq
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("'{key}' items must be strings"))
            })
            .collect(),
        serde_yaml::Value::String(s) => Ok(s
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect()),
        _ => Err(format!("'{key}' must be a list of strings")),
    }
}

enum Frame {
    Container(NodeId),
    Heading {
        section: NodeId,
        title: NodeId,
        level: usize,
        explicit_id: Option<String>,
        classes: String,
    },
    Code {
        id: NodeId,
        parent: NodeId,
        kind: CodeKind,
        body: String,
    },
    Image(NodeId),
    Table {
        tgroup: NodeId,
        alignments: Vec<Alignment>,
        next_cell: usize,
    },
    DefinitionList {
        id: NodeId,
        last_item: Option<NodeId>,
    },
}

enum CodeKind {
    Literal(String),
    Directive { name: String, argument: String },
    Math,
}

impl Frame {
    fn id(&self) -> NodeId {
        match self {
            Self::Container(id) | Self::Image(id) => *id,
            Self::Heading { title, .. } => *title,
            Self::Code { id, .. } => *id,
            Self::Table { tgroup, .. } => *tgroup,
            Self::DefinitionList { id, .. } => *id,
        }
    }
}

/// Parse MyST Markdown into a native [`docutilsrs::Doctree`].
///
/// `source_path` is written to the document's `source` attribute and should
/// be the source file path used by the Sphinx environment. The parser options
/// are explicit so this API does not depend on a global HTML renderer.
pub fn parse_to_doctree(
    source: &str,
    source_path: impl Into<String>,
    options: &DoctreeOptions,
) -> Doctree {
    parse_to_doctree_with_registered_roles(source, source_path, options, &[])
}

/// An included file encountered while lowering MyST `{include}` directives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludedFile {
    pub path: PathBuf,
    /// `true` for `:literal:` or `:code:` inclusions (a file dependency only,
    /// not a Sphinx document inclusion).
    pub is_literal: bool,
}

/// Result of lowering a MyST Markdown document into a [`Doctree`].
#[derive(Debug, Clone)]
pub struct ParsedMystDoctree {
    pub tree: Doctree,
    pub included_files: Vec<IncludedFile>,
}

/// Parse MyST with additional roles registered by the hosting application.
pub fn parse_to_doctree_with_registered_roles(
    source: &str,
    source_path: impl Into<String>,
    options: &DoctreeOptions,
    registered_roles: &[String],
) -> Doctree {
    parse_to_doctree_with_registered_roles_and_dependencies(
        source,
        source_path,
        options,
        registered_roles,
    )
    .tree
}

/// Parse MyST with additional roles and return both the lowered [`Doctree`]
/// and any files resolved by `{include}` directives.
pub fn parse_to_doctree_with_registered_roles_and_dependencies(
    source: &str,
    source_path: impl Into<String>,
    options: &DoctreeOptions,
    registered_roles: &[String],
) -> ParsedMystDoctree {
    let source_path = source_path.into();
    let source_path_buf = PathBuf::from(&source_path);
    let source_root = options
        .source_root
        .as_deref()
        .or_else(|| source_path_buf.parent())
        .unwrap_or_else(|| Path::new("."));
    let source_root = canonical_or_absolute(source_root);
    let mut include_stack = vec![canonical_or_absolute(&source_path_buf)];
    let mut included_files = Vec::new();
    let tree = parse_to_doctree_inner(
        source,
        &source_path,
        options,
        &source_root,
        &mut include_stack,
        &mut included_files,
        registered_roles,
    );
    ParsedMystDoctree {
        tree,
        included_files,
    }
}

fn parse_to_doctree_inner(
    source: &str,
    source_path: &str,
    options: &DoctreeOptions,
    source_root: &Path,
    include_stack: &mut Vec<PathBuf>,
    included_files: &mut Vec<IncludedFile>,
    registered_roles: &[String],
) -> Doctree {
    let split = frontmatter::split(source);
    let front_matter_diagnostics = front_matter_diagnostics(&split);
    let substitutions = collect_substitutions(split.front_matter.as_ref(), &options.substitutions);
    let body_start = source.len() - split.body.len();
    let body_line_offset = source[..body_start]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count() as u32;
    let (substituted, substitution_diagnostics) = apply_substitutions(split.body, &substitutions);
    let duplicate_reference_diagnostics = duplicate_reference_definitions(split.body);
    let body = preprocess::preprocess(&substituted);
    let mut parser_options = Options::empty();
    if options.enable_tables {
        parser_options.insert(Options::ENABLE_TABLES);
    }
    if options.enable_footnotes {
        parser_options.insert(Options::ENABLE_FOOTNOTES);
    }
    if options.enable_strikethrough {
        parser_options.insert(Options::ENABLE_STRIKETHROUGH);
    }
    if options.enable_tasklists {
        parser_options.insert(Options::ENABLE_TASKLISTS);
    }
    if options.enable_heading_attributes {
        parser_options.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    }
    if options.enable_gfm {
        parser_options.insert(Options::ENABLE_GFM);
    }
    if options.enable_definition_lists {
        parser_options.insert(Options::ENABLE_DEFINITION_LIST);
    }
    if options.enable_table_spans {
        parser_options.insert(Options::ENABLE_TABLE_SPANS);
    }
    let mut footnote_definitions = HashSet::new();
    let mut footnote_definition_locations = Vec::new();
    let mut duplicate_footnote_definitions = Vec::new();
    for (event, offset) in Parser::new_ext(&body, parser_options).into_offset_iter() {
        let Event::Start(Tag::FootnoteDefinition(label)) = event else {
            continue;
        };
        let label = label.into_string();
        let line = body[..offset.start]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count() as u32
            + body_line_offset
            + 1;
        if footnote_definitions.insert(label.to_lowercase()) {
            footnote_definition_locations.push((line, label));
        } else {
            duplicate_footnote_definitions.push((line, label));
        }
    }

    let mut tree = Doctree::new_document(source_path.to_owned());
    let root = tree.root();
    let mut frames = Vec::new();
    let mut sections: Vec<(usize, NodeId)> = Vec::new();
    let mut pending_role: Option<(String, u32)> = None;
    let mut current_program: Option<String> = None;
    let mut previous_heading_level = None;
    let mut heading_warnings = Vec::new();
    let mut missing_footnote_references = Vec::new();
    let mut missing_autonumbered_footnote_references = Vec::new();
    let mut footnote_references = HashSet::new();
    for (event, offset) in Parser::new_ext(&body, parser_options).into_offset_iter() {
        let mut line = body[..offset.start]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count() as u32
            + body_line_offset
            + 1;
        if let Event::Start(Tag::Heading { level, .. }) = &event {
            let current_level = heading_level(*level);
            match previous_heading_level {
                None if current_level > 1 => heading_warnings.push((
                    line,
                    format!(
                        "Document headings start at H{current_level}, not H1 [myst.header]"
                    ),
                )),
                Some(previous) if current_level > previous + 1 => heading_warnings.push((
                    line,
                    format!(
                        "Non-consecutive header level increase; H{previous} to H{current_level} [myst.header]"
                    ),
                )),
                _ => {}
            }
            previous_heading_level = Some(current_level);
        }
        if !matches!(&event, Event::Code(_)) {
            if let Some((name, role_line)) = pending_role.take() {
                let start = tree.nodes_len();
                append_text(
                    &mut tree,
                    &mut frames,
                    &sections,
                    root,
                    &format!("{{{name}}}"),
                    role_line,
                    source_path,
                    registered_roles,
                    options,
                );
                for id in start..tree.nodes_len() {
                    tree.set_line(id, role_line);
                }
            }
        }
        let node_start = tree.nodes_len();
        match event {
            Event::Start(tag) => start_tag(&mut tree, &mut frames, &mut sections, root, tag),
            Event::End(end) => end_tag(
                &mut tree,
                &mut frames,
                &mut sections,
                end,
                options,
                source_path,
                source_root,
                include_stack,
                included_files,
                registered_roles,
                &mut current_program,
            ),
            Event::Text(text) => {
                if !frames
                    .iter()
                    .any(|frame| matches!(frame, Frame::Code { .. }))
                {
                    if let Some(label) = unresolved_footnote_label(
                        &body,
                        offset.start,
                        offset.end,
                        &footnote_definitions,
                    ) {
                        footnote_references.insert(label.to_lowercase());
                        if !label.chars().all(|character| character.is_ascii_digit()) {
                            missing_autonumbered_footnote_references.push((line, label.clone()));
                        }
                        missing_footnote_references.push((line, label));
                    }
                }
                let text = text.into_string();
                if let Some((prefix, name)) = role::role_opener_suffix(&text) {
                    append_text(
                        &mut tree,
                        &mut frames,
                        &sections,
                        root,
                        prefix,
                        line,
                        source_path,
                        registered_roles,
                        options,
                    );
                    pending_role = Some((name.to_owned(), line));
                } else {
                    append_text(
                        &mut tree,
                        &mut frames,
                        &sections,
                        root,
                        &text,
                        line,
                        source_path,
                        registered_roles,
                        options,
                    );
                }
            }
            Event::Code(text) => {
                let parent = content_parent(&mut tree, &frames, &sections, root);
                if let Some((name, role_line)) = pending_role.take() {
                    line = role_line;
                    append_role(
                        &mut tree,
                        parent,
                        &name,
                        &text,
                        role_line,
                        source_path,
                        registered_roles,
                        options,
                    );
                } else {
                    let id = tree.append(parent, NodeKind::Literal);
                    tree.append(id, NodeKind::Text(text.into_string()));
                }
            }
            Event::InlineMath(math) => {
                let parent = content_parent(&mut tree, &frames, &sections, root);
                tree.append(
                    parent,
                    NodeKind::Math {
                        latex: math.into_string(),
                    },
                );
            }
            Event::DisplayMath(math) => {
                let parent = content_parent(&mut tree, &frames, &sections, root);
                tree.append(
                    parent,
                    NodeKind::MathBlock {
                        latex: math.into_string(),
                    },
                );
            }
            Event::SoftBreak | Event::HardBreak => append_text(
                &mut tree,
                &mut frames,
                &sections,
                root,
                "\n",
                line,
                source_path,
                registered_roles,
                options,
            ),
            Event::Html(html) | Event::InlineHtml(html) => {
                let parent = current_parent(&frames, &sections, root);
                if options.raw_enabled {
                    let raw = tree.append(
                        parent,
                        NodeKind::Raw {
                            format: "html".into(),
                        },
                    );
                    tree.append(raw, NodeKind::Text(html.into_string()));
                } else {
                    append_include_warning(
                        &mut tree,
                        parent,
                        line,
                        "\"raw\" HTML disabled.".into(),
                    );
                }
            }
            Event::Rule => {
                let parent = content_parent(&mut tree, &frames, &sections, root);
                tree.append(parent, NodeKind::Transition);
            }
            Event::TaskListMarker(checked) => {
                let parent = content_parent(&mut tree, &frames, &sections, root);
                tree.append(
                    parent,
                    NodeKind::Text(if checked { "[x] " } else { "[ ] " }.into()),
                );
            }
            Event::FootnoteReference(label) => {
                let parent = content_parent(&mut tree, &frames, &sections, root);
                let label = label.into_string();
                footnote_references.insert(label.to_lowercase());
                tree.append(parent, NodeKind::Text(format!("[^{label}]")));
                if !footnote_definitions.contains(&label.to_lowercase()) {
                    if !label.chars().all(|character| character.is_ascii_digit()) {
                        missing_autonumbered_footnote_references.push((line, label.clone()));
                    }
                    missing_footnote_references.push((line, label));
                }
            }
        }
        for id in node_start..tree.nodes_len() {
            if tree.node(id).line.is_none() {
                tree.set_line(id, line);
            }
            if let NodeKind::SystemMessage {
                level,
                line: message_line,
                ty,
                ids,
                backrefs,
                ..
            } = tree.node(id).kind.clone()
            {
                tree.set_kind(
                    id,
                    NodeKind::SystemMessage {
                        level,
                        line: Some(message_line.unwrap_or(line)),
                        ty,
                        ids,
                        backrefs,
                    },
                );
            }
        }
    }

    if let Some((name, role_line)) = pending_role {
        let start = tree.nodes_len();
        append_text(
            &mut tree,
            &mut frames,
            &sections,
            root,
            &format!("{{{name}}}"),
            role_line,
            source_path,
            registered_roles,
            options,
        );
        for id in start..tree.nodes_len() {
            tree.set_line(id, role_line);
        }
    }

    for (line, message) in substitution_diagnostics {
        let source_line = line + body_line_offset;
        let id = tree.append(
            root,
            NodeKind::SystemMessage {
                level: 2,
                line: Some(source_line),
                ty: "WARNING",
                ids: String::new(),
                backrefs: String::new(),
            },
        );
        tree.set_line(id, source_line);
        tree.append(id, NodeKind::Text(message));
    }
    for (line, message) in duplicate_reference_diagnostics {
        append_include_warning(&mut tree, root, line + body_line_offset, message);
    }
    for (level, ty, message) in front_matter_diagnostics {
        append_include_message(&mut tree, root, 1, level, ty, message);
    }
    for (line, message) in heading_warnings {
        append_include_warning(&mut tree, root, line, message);
    }
    for (line, label) in missing_footnote_references {
        append_include_message(
            &mut tree,
            root,
            line,
            3,
            "ERROR",
            format!("Unknown target name: \"{label}\"."),
        );
    }
    if let Some((line, _)) = missing_autonumbered_footnote_references.first() {
        append_include_message(
            &mut tree,
            root,
            *line,
            3,
            "ERROR",
            "Too many autonumbered footnote references: only 0 corresponding footnotes available."
                .into(),
        );
    }
    for (line, label) in duplicate_footnote_definitions {
        append_include_warning(
            &mut tree,
            root,
            line,
            format!("Duplicate footnote definition found for label: '{label}' [ref.footnote]"),
        );
    }
    for (line, label) in footnote_definition_locations {
        if !footnote_references.contains(&label.to_lowercase()) {
            let display_label = if label.chars().all(|character| character.is_ascii_digit()) {
                label
            } else {
                "#".into()
            };
            append_include_warning(
                &mut tree,
                root,
                line,
                format!("Footnote [{display_label}] is not referenced. [ref.footnote]"),
            );
        }
    }
    for (line, target) in unresolved_local_links(&tree, source_path, source_root) {
        append_include_message(
            &mut tree,
            root,
            line,
            3,
            "ERROR",
            format!("Unknown target name: \"{target}\"."),
        );
    }

    tree
}

fn start_tag(
    tree: &mut Doctree,
    frames: &mut Vec<Frame>,
    sections: &mut Vec<(usize, NodeId)>,
    root: NodeId,
    tag: Tag<'_>,
) {
    match tag {
        Tag::Heading {
            level, id, classes, ..
        } => {
            let level = heading_level(level);
            while sections.last().is_some_and(|(old, _)| *old >= level) {
                sections.pop();
            }
            let parent = sections.last().map(|(_, id)| *id).unwrap_or(root);
            let classes = classes
                .iter()
                .map(|class| class.as_ref())
                .collect::<Vec<_>>()
                .join(" ");
            let explicit_id = id.clone().map(String::from);
            let section = tree.append(
                parent,
                NodeKind::Section {
                    ids: explicit_id.clone().unwrap_or_default(),
                    names: String::new(),
                    classes: classes.clone(),
                },
            );
            let title = tree.append(section, NodeKind::Title);
            sections.push((level, section));
            frames.push(Frame::Heading {
                section,
                title,
                level,
                explicit_id,
                classes,
            });
        }
        Tag::Paragraph => push_container(tree, frames, sections, root, NodeKind::Paragraph),
        Tag::Emphasis => push_container(tree, frames, sections, root, NodeKind::Emphasis),
        Tag::Strong => push_container(tree, frames, sections, root, NodeKind::Strong),
        Tag::Strikethrough => push_container(
            tree,
            frames,
            sections,
            root,
            NodeKind::Inline {
                classes: "strikethrough".into(),
            },
        ),
        Tag::Superscript => push_container(tree, frames, sections, root, NodeKind::Superscript),
        Tag::Subscript => push_container(tree, frames, sections, root, NodeKind::Subscript),
        Tag::BlockQuote(_) => push_container(tree, frames, sections, root, NodeKind::BlockQuote),
        Tag::ContainerBlock(_, name) => push_container(
            tree,
            frames,
            sections,
            root,
            NodeKind::Container {
                classes: format!("myst-container {name}"),
            },
        ),
        Tag::List(start) => {
            let kind = match start {
                Some(start) => NodeKind::EnumeratedList {
                    enumtype: "arabic",
                    prefix: String::new(),
                    suffix: ".".into(),
                    start: Some(start as u32),
                },
                None => NodeKind::BulletList { bullet: '-' },
            };
            push_container(tree, frames, sections, root, kind);
        }
        Tag::Item => push_container(tree, frames, sections, root, NodeKind::ListItem),
        Tag::Link { dest_url, .. } => {
            let dest = dest_url.into_string();
            let classes = if dest.starts_with('#') {
                "reference internal"
            } else {
                "reference external"
            };
            let parent = content_parent(tree, frames, sections, root);
            let id = tree.append(
                parent,
                NodeKind::Reference {
                    name: String::new(),
                    refuri: dest,
                    anonymous: false,
                    classes: classes.into(),
                },
            );
            frames.push(Frame::Container(id));
        }
        Tag::Image { dest_url, .. } => {
            let parent = content_parent(tree, frames, sections, root);
            let id = tree.append(
                parent,
                NodeKind::Image {
                    uri: dest_url.into_string(),
                    alt: None,
                    width: None,
                    height: None,
                    classes: String::new(),
                },
            );
            frames.push(Frame::Image(id));
        }
        Tag::CodeBlock(kind) => {
            let code_kind = match kind {
                CodeBlockKind::Fenced(info) => {
                    let info = info.into_string();
                    if info == "math" {
                        CodeKind::Math
                    } else if let Some((name, argument)) = directive_info(&info) {
                        CodeKind::Directive { name, argument }
                    } else {
                        CodeKind::Literal(info)
                    }
                }
                CodeBlockKind::Indented => CodeKind::Literal(String::new()),
            };
            let node_kind = match &code_kind {
                CodeKind::Math => NodeKind::MathBlock {
                    latex: String::new(),
                },
                CodeKind::Directive { name, .. } if is_admonition(name) => NodeKind::Admonition {
                    kind: admonition_kind(name),
                },
                CodeKind::Directive { name, argument } if name == "admonition" => {
                    NodeKind::GenericAdmonition {
                        title: argument.clone(),
                        classes: String::new(),
                    }
                }
                CodeKind::Directive { name, .. } if known_directive(name) => NodeKind::Container {
                    classes: format!("myst-directive {name}"),
                },
                CodeKind::Directive { .. } => NodeKind::SystemMessage {
                    level: 2,
                    line: None,
                    ty: "WARNING",
                    ids: String::new(),
                    backrefs: String::new(),
                },
                CodeKind::Literal(info) => NodeKind::LiteralBlock {
                    ids: None,
                    classes: if info.is_empty() {
                        String::new()
                    } else {
                        format!("code {info}")
                    },
                    caption: None,
                    source: None,
                },
            };
            let parent = current_parent(frames, sections, root);
            let id = tree.append(parent, node_kind);
            frames.push(Frame::Code {
                id,
                parent,
                kind: code_kind,
                body: String::new(),
            });
        }
        Tag::Table(alignments) => {
            let parent = current_parent(frames, sections, root);
            let table = tree.append(parent, NodeKind::Table);
            let tgroup = tree.append(
                table,
                NodeKind::Tgroup {
                    cols: alignments.len() as u32,
                },
            );
            let width = if alignments.is_empty() {
                0
            } else {
                100 / alignments.len() as u32
            };
            for _ in &alignments {
                tree.append(tgroup, NodeKind::Colspec { colwidth: width });
            }
            frames.push(Frame::Table {
                tgroup,
                alignments,
                next_cell: 0,
            });
        }
        Tag::TableHead => {
            reset_table_cell_index(frames);
            let parent = current_parent(frames, sections, root);
            let head = tree.append(parent, NodeKind::Thead);
            frames.push(Frame::Container(head));
            let row = tree.append(head, NodeKind::Row);
            frames.push(Frame::Container(row));
        }
        Tag::TableRow => {
            reset_table_cell_index(frames);
            let parent = current_parent(frames, sections, root);
            let row = tree.append(parent, NodeKind::Row);
            frames.push(Frame::Container(row));
        }
        Tag::TableCell { colspan, rowspan } => {
            let parent = current_parent(frames, sections, root);
            let classes = table_cell_class(frames);
            let entry = tree.append(
                parent,
                NodeKind::Entry {
                    morecols: colspan.saturating_sub(1) as u32,
                    morerows: rowspan.saturating_sub(1) as u32,
                    classes,
                },
            );
            let paragraph = tree.append(entry, NodeKind::Paragraph);
            frames.push(Frame::Container(paragraph));
        }
        Tag::DefinitionList => {
            let parent = current_parent(frames, sections, root);
            let id = tree.append(parent, NodeKind::DefinitionList);
            frames.push(Frame::DefinitionList {
                id,
                last_item: None,
            });
        }
        Tag::DefinitionListTitle => {
            let Some(index) = frames
                .iter()
                .rposition(|frame| matches!(frame, Frame::DefinitionList { .. }))
            else {
                return;
            };
            let list = frames[index].id();
            let item = tree.append(list, NodeKind::DefinitionListItem);
            let term = tree.append(item, NodeKind::Term);
            if let Frame::DefinitionList { last_item, .. } = &mut frames[index] {
                *last_item = Some(item);
            }
            frames.push(Frame::Container(term));
        }
        Tag::DefinitionListDefinition => {
            let Some(item) = frames.iter().rev().find_map(|frame| {
                if let Frame::DefinitionList { last_item, .. } = frame {
                    *last_item
                } else {
                    None
                }
            }) else {
                return;
            };
            let definition = tree.append(item, NodeKind::Definition);
            let paragraph = tree.append(definition, NodeKind::Paragraph);
            frames.push(Frame::Container(paragraph));
        }
        Tag::HtmlBlock | Tag::FootnoteDefinition(_) | Tag::MetadataBlock(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn end_tag(
    tree: &mut Doctree,
    frames: &mut Vec<Frame>,
    sections: &mut Vec<(usize, NodeId)>,
    end: TagEnd,
    options: &DoctreeOptions,
    source_path: &str,
    source_root: &Path,
    include_stack: &mut Vec<PathBuf>,
    included_files: &mut Vec<IncludedFile>,
    registered_roles: &[String],
    current_program: &mut Option<String>,
) {
    match end {
        TagEnd::Heading(level) => {
            let Some(Frame::Heading {
                section,
                title,
                level: heading_level,
                explicit_id,
                classes,
            }) = frames.pop()
            else {
                return;
            };
            let heading_text = collect_text(tree, title);
            let id = explicit_id.unwrap_or_else(|| slugify(&heading_text));
            tree.set_kind(
                section,
                NodeKind::Section {
                    ids: id,
                    names: heading_text.clone(),
                    classes,
                },
            );
            let _ = heading_level;
            let _ = level;
        }
        TagEnd::CodeBlock => {
            let Some(Frame::Code {
                id,
                parent,
                kind,
                body,
            }) = frames.pop()
            else {
                return;
            };
            let body = body.strip_suffix('\n').unwrap_or(&body).to_string();
            match kind {
                CodeKind::Math => tree.set_kind(id, NodeKind::MathBlock { latex: body }),
                CodeKind::Directive { name, argument } if name == "include" => handle_include(
                    tree,
                    id,
                    parent,
                    &argument,
                    &body,
                    options,
                    source_root,
                    include_stack,
                    included_files,
                    registered_roles,
                ),
                CodeKind::Directive { name, .. } if name == "toctree" => {
                    let source_line = tree.node(id).line.unwrap_or(0);
                    tree.detach(id);
                    let mut rst = String::from(".. toctree::\n");
                    for body_line in body.lines() {
                        if body_line.trim().is_empty() {
                            rst.push('\n');
                        } else {
                            rst.push_str("   ");
                            rst.push_str(body_line);
                            rst.push('\n');
                        }
                    }
                    let included = docutilsrs::parse_rst_for_sphinx(
                        &rst,
                        "<toctree>",
                        docutilsrs::TitlePromotion::Preserve,
                        true,
                    );
                    clone_children_with_line_offset(
                        &included,
                        included.root(),
                        tree,
                        parent,
                        source_line,
                    );
                }
                CodeKind::Directive { name, .. } if name == "eval-rst" => {
                    let source_line = tree.node(id).line.unwrap_or(0);
                    tree.detach(id);
                    let parser_opts = options.parser_options();
                    let included = if options.sphinx_eval_rst {
                        docutilsrs::parse_rst_for_sphinx_with_options(
                            &body,
                            "<eval-rst>",
                            docutilsrs::TitlePromotion::Preserve,
                            true,
                            &parser_opts,
                        )
                    } else {
                        docutilsrs::parse_rst_with_security_options(
                            &body,
                            "<eval-rst>",
                            docutilsrs::TitlePromotion::Promote,
                            true,
                            false,
                            &parser_opts,
                        )
                    };
                    clone_children_with_line_offset(
                        &included,
                        included.root(),
                        tree,
                        parent,
                        source_line,
                    );
                }
                CodeKind::Directive { name, .. } if name == "raw" && !options.raw_enabled => {
                    let line = tree.node(id).line.unwrap_or(1);
                    tree.detach(id);
                    append_include_warning(
                        tree,
                        parent,
                        line,
                        "\"raw\" directive disabled.".into(),
                    );
                }
                CodeKind::Directive { name, .. } if name == "date" => {
                    let line = tree.node(id).line.unwrap_or(1);
                    tree.set_kind(
                        id,
                        NodeKind::SystemMessage {
                            level: 3,
                            line: Some(line),
                            ty: "ERROR",
                            ids: String::new(),
                            backrefs: String::new(),
                        },
                    );
                    let paragraph = tree.append(id, NodeKind::Paragraph);
                    tree.append(
                        paragraph,
                        NodeKind::Text(
                            "Invalid context: the \"date\" directive can only be used within a substitution definition."
                                .into(),
                        ),
                    );
                }
                CodeKind::Directive { name, argument } if !known_directive(&name) => {
                    let line = tree.node(id).line.unwrap_or(1);
                    if let Some(plugin_tree) =
                        parse_registered_directive(&name, &argument, &body, source_path, options)
                    {
                        tree.set_kind(
                            id,
                            NodeKind::Container {
                                classes: "myst-extension".into(),
                            },
                        );
                        tree.set_line(id, line);
                        append_tree_children(&plugin_tree, plugin_tree.root(), tree, id);
                    } else {
                        tree.append(
                            id,
                            NodeKind::Text(format!(
                                "Unknown directive type: '{name}' [myst.directive_unknown]"
                            )),
                        );
                        if !body.is_empty() {
                            let paragraph = tree.append(id, NodeKind::Paragraph);
                            tree.append(paragraph, NodeKind::Text(body));
                        }
                        tree.set_line(id, line);
                    }
                }
                CodeKind::Directive { name, argument } => {
                    let body_lines = body.lines().collect::<Vec<_>>();
                    let spec = directive_spec(&name);
                    let line = tree.node(id).line.unwrap_or(1);
                    let parsed = directives::parse_directive_text(&spec, &argument, &body_lines);
                    let mut parse_failed = false;
                    let (parsed_args, directive_body, class, warnings) = match parsed {
                        Ok(parsed) => (
                            parsed.arguments,
                            parsed.body.join("\n"),
                            parsed.coerced_options.get("class").and_then(|value| {
                                if let directives::OptionValue::Classes(classes) = value {
                                    Some(classes.join(" "))
                                } else {
                                    None
                                }
                            }),
                            parsed.warnings,
                        ),
                        Err(directives::DirectiveError::Syntax(error)) => {
                            parse_failed = true;
                            tree.set_kind(
                                id,
                                NodeKind::SystemMessage {
                                    level: 3,
                                    line: Some(line),
                                    ty: "ERROR",
                                    ids: String::new(),
                                    backrefs: String::new(),
                                },
                            );
                            let paragraph = tree.append(id, NodeKind::Paragraph);
                            tree.append(
                                paragraph,
                                NodeKind::Text(format!("Directive '{name}': {error}")),
                            );
                            (Vec::new(), String::new(), None, Vec::new())
                        }
                        Err(_) => {
                            tree.set_kind(
                                id,
                                NodeKind::SystemMessage {
                                    level: 2,
                                    line: None,
                                    ty: "ERROR",
                                    ids: String::new(),
                                    backrefs: String::new(),
                                },
                            );
                            (Vec::new(), body.clone(), None, Vec::new())
                        }
                    };
                    for warning in warnings {
                        append_include_warning(
                            tree,
                            parent,
                            line,
                            format!("'{name}': {warning} [myst.directive_option]"),
                        );
                    }
                    let content_optional = matches!(
                        name.as_str(),
                        "versionadded"
                            | "versionchanged"
                            | "versiondeprecated"
                            | "versionremoved"
                            | "deprecated"
                    );
                    if !parse_failed
                        && spec.has_content
                        && !content_optional
                        && directive_body.trim().is_empty()
                    {
                        append_include_message(
                            tree,
                            parent,
                            line,
                            3,
                            "ERROR",
                            format!(
                                "Content block expected for the \"{name}\" directive; none found."
                            ),
                        );
                    }
                    if let Some(class) = class {
                        match &mut tree.node_mut(id).kind {
                            NodeKind::Container { classes } => {
                                classes.push(' ');
                                classes.push_str(&class);
                            }
                            NodeKind::GenericAdmonition { classes, .. } => *classes = class,
                            _ => {}
                        }
                    }
                    if !parse_failed && name == "program" {
                        let prog = parsed_args.first().map(|s| s.trim()).unwrap_or("");
                        *current_program = (!prog.is_empty() && prog != "None").then(|| prog.to_string());
                        tree.detach(id);
                    } else if !parse_failed && name == "rubric" {
                        tree.set_kind(id, NodeKind::Rubric);
                        let title_arg = parsed_args.first().map(String::as_str).unwrap_or("");
                        if !title_arg.is_empty() {
                            append_inline_text(
                                tree,
                                id,
                                title_arg,
                                line,
                                source_path,
                                registered_roles,
                                options,
                            );
                        }
                    } else if !parse_failed
                        && matches!(
                            name.as_str(),
                            "versionadded"
                                | "versionchanged"
                                | "versiondeprecated"
                                | "versionremoved"
                                | "deprecated"
                        )
                    {
                        let kind_str: &'static str = match name.as_str() {
                            "versionadded" => "added",
                            "versionchanged" => "changed",
                            "versiondeprecated" | "deprecated" => "deprecated",
                            "versionremoved" => "removed",
                            _ => "changed",
                        };
                        let version = parsed_args.first().cloned().unwrap_or_default();
                        tree.set_kind(
                            id,
                            NodeKind::VersionModified {
                                kind: kind_str,
                                version,
                            },
                        );
                        if !directive_body.trim().is_empty() {
                            let nested = parse_to_doctree_with_registered_roles(
                                &directive_body,
                                source_path,
                                options,
                                registered_roles,
                            );
                            clone_children_with_line_offset(
                                &nested,
                                nested.root(),
                                tree,
                                id,
                                line,
                            );
                        }
                    } else if !parse_failed
                        && matches!(name.as_str(), "option" | "confval" | "describe")
                    {
                        let sig_text = parsed_args.first().cloned().unwrap_or_default();
                        let (classes, ids) = match name.as_str() {
                            "option" => {
                                let primary = sig_text.split(',').next().unwrap_or(&sig_text).trim();
                                (
                                    "std std-option".to_string(),
                                    docutilsrs::command_option_id(
                                        current_program.as_deref(),
                                        primary,
                                    ),
                                )
                            }
                            "confval" => (
                                "std std-confval".to_string(),
                                format!("confval-{}", normalize_myst_confval_id(&sig_text)),
                            ),
                            _ => ("describe".to_string(), String::new()),
                        };
                        tree.set_kind(
                            id,
                            NodeKind::ObjectDescription {
                                classes,
                                ids,
                                sig_text,
                                signature_references: Vec::new(),
                                source_link: None,
                                no_contents_entry: false,
                            },
                        );
                        if !directive_body.trim().is_empty() {
                            let nested = parse_to_doctree_with_registered_roles(
                                &directive_body,
                                source_path,
                                options,
                                registered_roles,
                            );
                            clone_children_with_line_offset(
                                &nested,
                                nested.root(),
                                tree,
                                id,
                                line,
                            );
                        }
                    } else {
                        let paragraph = tree.append(id, NodeKind::Paragraph);
                        if !directive_body.is_empty() {
                            let first_body_line = directive_body
                                .lines()
                                .find(|body_line| !body_line.trim().is_empty())
                                .unwrap_or_default()
                                .trim();
                            let body_line_offset = body
                                .lines()
                                .position(|body_line| body_line.trim() == first_body_line)
                                .unwrap_or(0) as u32;
                            for (line_offset, body_line) in directive_body.split('\n').enumerate() {
                                if line_offset > 0 {
                                    tree.append(paragraph, NodeKind::Text("\n".into()));
                                }
                                append_inline_text(
                                    tree,
                                    paragraph,
                                    body_line,
                                    line + 1 + body_line_offset + line_offset as u32,
                                    if include_stack.len() > 1 {
                                        source_path
                                    } else {
                                        ""
                                    },
                                    registered_roles,
                                    options,
                                );
                            }
                        }
                    }
                }
                CodeKind::Literal(_) => {
                    if !body.is_empty() {
                        tree.append(id, NodeKind::Text(body));
                    }
                }
            }
        }
        TagEnd::Table => {
            if matches!(frames.last(), Some(Frame::Container(_))) {
                frames.pop();
            }
            if matches!(frames.last(), Some(Frame::Table { .. })) {
                frames.pop();
            }
        }
        TagEnd::TableHead => {
            let _ = frames.pop();
            let _ = frames.pop();
            let Some(tgroup) = frames.iter().rev().find_map(|frame| {
                if let Frame::Table { tgroup, .. } = frame {
                    Some(*tgroup)
                } else {
                    None
                }
            }) else {
                return;
            };
            let body = tree.append(tgroup, NodeKind::Tbody);
            frames.push(Frame::Container(body));
        }
        TagEnd::TableRow | TagEnd::TableCell => {
            let _ = frames.pop();
        }
        TagEnd::DefinitionListTitle | TagEnd::DefinitionListDefinition => {
            let _ = frames.pop();
        }
        TagEnd::DefinitionList => {
            if matches!(frames.last(), Some(Frame::DefinitionList { .. })) {
                frames.pop();
            }
        }
        TagEnd::Image
        | TagEnd::Paragraph
        | TagEnd::BlockQuote(_)
        | TagEnd::List(_)
        | TagEnd::Item
        | TagEnd::Emphasis
        | TagEnd::Strong
        | TagEnd::Strikethrough
        | TagEnd::Superscript
        | TagEnd::Subscript
        | TagEnd::Link => {
            let _ = frames.pop();
        }
        TagEnd::ContainerBlock(_) => {
            let _ = frames.pop();
        }
        TagEnd::HtmlBlock | TagEnd::FootnoteDefinition | TagEnd::MetadataBlock(_) => {}
    }
    let _ = sections;
}

fn append_text(
    tree: &mut Doctree,
    frames: &mut [Frame],
    sections: &[(usize, NodeId)],
    root: NodeId,
    text: &str,
    line: u32,
    source_path: &str,
    registered_roles: &[String],
    options: &DoctreeOptions,
) {
    if let Some(Frame::Code { body, .. }) = frames.last_mut() {
        body.push_str(text);
        return;
    }
    if let Some(Frame::Image(id)) = frames.last() {
        if let NodeKind::Image { alt, .. } = &mut tree.node_mut(*id).kind {
            if alt.is_none() {
                *alt = Some(text.to_string());
            }
        }
        return;
    }
    let parent = content_parent(tree, frames, sections, root);
    append_inline_text(
        tree,
        parent,
        text,
        line,
        source_path,
        registered_roles,
        options,
    );
}

fn append_inline_text(
    tree: &mut Doctree,
    parent: NodeId,
    text: &str,
    line: u32,
    source_path: &str,
    registered_roles: &[String],
    options: &DoctreeOptions,
) {
    for piece in role::split_text(text) {
        match piece {
            role::Piece::Text(value) => {
                if !value.is_empty() {
                    tree.append(parent, NodeKind::Text(value.into()));
                }
            }
            role::Piece::Role { name, content } => {
                append_role(
                    tree,
                    parent,
                    name,
                    content,
                    line,
                    source_path,
                    registered_roles,
                    options,
                );
            }
            role::Piece::InlineMath(content) => {
                tree.append(
                    parent,
                    NodeKind::Math {
                        latex: content.into(),
                    },
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_role(
    tree: &mut Doctree,
    parent: NodeId,
    name: &str,
    content: &str,
    line: u32,
    source_path: &str,
    registered_roles: &[String],
    options: &DoctreeOptions,
) {
    if name == "raw" && !options.raw_enabled {
        let prob = tree.append(
            parent,
            NodeKind::Problematic {
                ids: String::new(),
                refid: String::new(),
            },
        );
        tree.append(prob, NodeKind::Text(format!("{{raw}}`{content}`")));
        append_include_warning(
            tree,
            parent,
            line,
            "raw (and derived) roles disabled".to_string(),
        );
        return;
    }
    let parser_options = options.parser_options();
    if let Some(result) =
        docutilsrs::plugins::invoke_python_role(name, content, &parser_options)
    {
        for replacement in result.nodes {
            if !options.raw_enabled && matches!(&replacement.kind, NodeKind::Raw { .. }) {
                append_include_warning(
                    tree,
                    parent,
                    line,
                    "raw (and derived) roles disabled".into(),
                );
                continue;
            }
            let node = tree.append(parent, replacement.kind);
            tree.append(node, NodeKind::Text(replacement.text));
        }
        for message in result.messages {
            append_include_warning(tree, parent, line, message);
        }
        return;
    }
    if let Some(kind) =
        docutilsrs::plugins::invoke_native_role(name, name, content, &parser_options)
    {
        if !options.raw_enabled && matches!(&kind, NodeKind::Raw { .. }) {
            append_include_warning(
                tree,
                parent,
                line,
                "raw (and derived) roles disabled".into(),
            );
            return;
        }
        tree.append(parent, kind);
        return;
    }
    let id = tree.append(
        parent,
        NodeKind::Inline {
            classes: format!("myst-role {name}"),
        },
    );
    tree.append(id, NodeKind::Text(content.to_owned()));
    if !role::is_known_role(name, registered_roles) {
        let source_context = if source_path.is_empty() {
            String::new()
        } else {
            format!(" in {source_path}")
        };
        append_include_warning(
            tree,
            parent,
            line,
            format!("Unknown interpreted text role {name:?}{source_context}. [myst.role_unknown]"),
        );
    }
}

fn parse_registered_directive(
    name: &str,
    argument: &str,
    body: &str,
    source_path: &str,
    options: &DoctreeOptions,
) -> Option<Doctree> {
    if !docutilsrs::plugins::has_native_directive(name)
        && !docutilsrs::plugins::has_plugin(name)
    {
        return None;
    }

    let mut rst = format!(".. {name}:: {argument}\n");
    if !body.is_empty() {
        rst.push('\n');
        for line in body.lines() {
            rst.push_str("   ");
            rst.push_str(line);
            rst.push('\n');
        }
    }
    Some(docutilsrs::parse_rst_with_security_options(
        &rst,
        source_path,
        docutilsrs::TitlePromotion::Preserve,
        true,
        options.sphinx_eval_rst,
        &options.parser_options(),
    ))
}

fn append_tree_children(
    source: &Doctree,
    source_parent: NodeId,
    target: &mut Doctree,
    target_parent: NodeId,
) {
    fn append_node(source: &Doctree, source_id: NodeId, target: &mut Doctree, parent: NodeId) {
        let source_node = source.node(source_id);
        let kind = source_node.kind.clone();
        let line = source_node.line;
        let children = source_node.children.clone();
        let target_node = target.append(parent, kind);
        if let Some(line) = line {
            target.set_line(target_node, line);
        }
        for child in children {
            append_node(source, child, target, target_node);
        }
    }

    for child in source.node(source_parent).children.clone() {
        append_node(source, child, target, target_parent);
    }
}

fn push_container(
    tree: &mut Doctree,
    frames: &mut Vec<Frame>,
    sections: &[(usize, NodeId)],
    root: NodeId,
    kind: NodeKind,
) {
    let parent = if matches!(
        kind,
        NodeKind::Emphasis
            | NodeKind::Strong
            | NodeKind::Literal
            | NodeKind::Inline { .. }
            | NodeKind::Reference { .. }
            | NodeKind::Math { .. }
    ) {
        content_parent(tree, frames, sections, root)
    } else {
        current_parent(frames, sections, root)
    };
    let id = tree.append(parent, kind);
    frames.push(Frame::Container(id));
}

fn current_parent(frames: &[Frame], sections: &[(usize, NodeId)], root: NodeId) -> NodeId {
    frames
        .last()
        .map(Frame::id)
        .or_else(|| sections.last().map(|(_, id)| *id))
        .unwrap_or(root)
}

fn content_parent(
    tree: &mut Doctree,
    frames: &[Frame],
    sections: &[(usize, NodeId)],
    root: NodeId,
) -> NodeId {
    let parent = current_parent(frames, sections, root);
    if matches!(tree.node(parent).kind, NodeKind::ListItem) {
        if let Some(paragraph) = tree
            .node(parent)
            .children
            .iter()
            .copied()
            .find(|child| matches!(tree.node(*child).kind, NodeKind::Paragraph))
        {
            paragraph
        } else {
            tree.append(parent, NodeKind::Paragraph)
        }
    } else {
        parent
    }
}

fn reset_table_cell_index(frames: &mut [Frame]) {
    if let Some(Frame::Table { next_cell, .. }) = frames
        .iter_mut()
        .rev()
        .find(|frame| matches!(frame, Frame::Table { .. }))
    {
        *next_cell = 0;
    }
}

fn table_cell_class(frames: &mut [Frame]) -> String {
    let Some(Frame::Table {
        alignments,
        next_cell,
        ..
    }) = frames
        .iter_mut()
        .rev()
        .find(|frame| matches!(frame, Frame::Table { .. }))
    else {
        return String::new();
    };
    let alignment = alignments
        .get(*next_cell)
        .copied()
        .unwrap_or(Alignment::None);
    *next_cell += 1;
    match alignment {
        Alignment::Left => "text-left",
        Alignment::Center => "text-center",
        Alignment::Right => "text-right",
        Alignment::None => "",
    }
    .to_string()
}

fn heading_level(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn collect_text(tree: &Doctree, id: NodeId) -> String {
    let node = tree.node(id);
    if let NodeKind::Text(text) = &node.kind {
        return text.clone();
    }
    node.children
        .iter()
        .map(|child| collect_text(tree, *child))
        .collect()
}

fn slugify(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

fn directive_name(info: &str) -> Option<&str> {
    let first = info.split_whitespace().next().unwrap_or("");
    let inner = first.strip_prefix('{')?.strip_suffix('}')?;
    (!inner.is_empty()).then_some(inner)
}

fn directive_info(info: &str) -> Option<(String, String)> {
    let name = directive_name(info)?.to_string();
    let first = info.split_whitespace().next().unwrap_or("");
    let argument = info[first.len()..].trim().to_string();
    Some((name, argument))
}

fn canonical_or_absolute(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path)
        }
    })
}

fn resolve_include_path(
    argument: &str,
    tree: &Doctree,
    options: &DoctreeOptions,
    source_root: &Path,
    include_stack: &[PathBuf],
) -> Result<PathBuf, String> {
    let source = match &tree.node(tree.root()).kind {
        NodeKind::Document { source, .. } => PathBuf::from(source),
        _ => PathBuf::new(),
    };
    let requested = PathBuf::from(argument);
    let candidate = if requested.is_absolute() {
        if let Some(prefix) = &options.root_prefix {
            prefix.join(argument.trim_start_matches('/'))
        } else {
            requested
        }
    } else {
        source.parent().unwrap_or(source_root).join(requested)
    };
    let path = candidate.canonicalize().map_err(|_| {
        let missing = candidate.strip_prefix(source_root).unwrap_or(&candidate);
        format!("file not found: '{}'", missing.display())
    })?;
    if let Some(configured_root) = &options.source_root {
        let canon_root = canonical_or_absolute(configured_root);
        docutilsrs::check_include_source_root(
            &path,
            &canon_root,
            &options.include_outside_srcroot_patterns,
        )
        .map_err(|_| {
            format!(
                "MyST include {:?} escapes source root {}",
                argument,
                canon_root.display()
            )
        })?;
    }
    if let Some(position) = include_stack.iter().position(|included| included == &path) {
        let mut cycle = include_stack[position..]
            .iter()
            .map(|included| included.display().to_string())
            .collect::<Vec<_>>();
        cycle.push(path.display().to_string());
        return Err(format!("recursive MyST include: {}", cycle.join(" -> ")));
    }
    Ok(path)
}

fn include_directive_spec() -> directives::DirectiveSpec {
    let mut option_spec = BTreeMap::new();
    option_spec.insert("literal".into(), directives::OptionKind::Flag);
    option_spec.insert("code".into(), directives::OptionKind::String);
    option_spec.insert("start-line".into(), directives::OptionKind::Integer);
    option_spec.insert("end-line".into(), directives::OptionKind::Integer);
    option_spec.insert("start-after".into(), directives::OptionKind::String);
    option_spec.insert("end-before".into(), directives::OptionKind::String);
    directives::DirectiveSpec {
        required_arguments: 1,
        has_content: false,
        final_argument_whitespace: true,
        option_spec,
        ..directives::DirectiveSpec::default()
    }
}

fn include_integer_option(
    parsed: &directives::ParsedDirective,
    name: &str,
) -> Result<Option<usize>, String> {
    match parsed.coerced_options.get(name) {
        Some(directives::OptionValue::Integer(value)) if *value >= 0 => Ok(Some(*value as usize)),
        Some(directives::OptionValue::Integer(_)) => {
            Err(format!("MyST include option {name:?} must not be negative"))
        }
        Some(_) => Err(format!("MyST include option {name:?} must be an integer")),
        None => Ok(None),
    }
}

fn include_string_option<'a>(
    parsed: &'a directives::ParsedDirective,
    name: &str,
) -> Option<&'a str> {
    match parsed.coerced_options.get(name) {
        Some(directives::OptionValue::String(value)) => Some(value),
        _ => None,
    }
}

fn select_include_lines(
    source: &str,
    parsed: &directives::ParsedDirective,
) -> Result<String, String> {
    let lines = source.lines().collect::<Vec<_>>();
    let start_line = include_integer_option(parsed, "start-line")?;
    let end_line = include_integer_option(parsed, "end-line")?;
    let start_after = include_string_option(parsed, "start-after");
    let end_before = include_string_option(parsed, "end-before");
    if start_line.is_some() && start_after.is_some() {
        return Err("MyST include start-line and start-after are mutually exclusive".into());
    }
    if end_line.is_some() && end_before.is_some() {
        return Err("MyST include end-line and end-before are mutually exclusive".into());
    }

    let start = if let Some(marker) = start_after {
        lines
            .iter()
            .position(|line| line.contains(marker))
            .map(|index| index + 1)
            .ok_or_else(|| format!("MyST include start-after marker {marker:?} was not found"))?
    } else {
        start_line.unwrap_or(0)
    };
    let end = if let Some(marker) = end_before {
        lines
            .iter()
            .enumerate()
            .skip(start.min(lines.len()))
            .find(|(_, line)| line.contains(marker))
            .map(|(index, _)| index)
            .unwrap_or(lines.len())
    } else {
        end_line.unwrap_or(lines.len()).min(lines.len())
    };
    if start > end {
        return Err("MyST include start position is after its end position".into());
    }

    let mut selected = lines[start.min(lines.len())..end].join("\n");
    if !selected.is_empty() && end == lines.len() && source.ends_with('\n') {
        selected.push('\n');
    }
    Ok(selected)
}

#[allow(clippy::too_many_arguments)]
fn handle_include(
    tree: &mut Doctree,
    id: NodeId,
    parent: NodeId,
    argument: &str,
    body: &str,
    options: &DoctreeOptions,
    source_root: &Path,
    include_stack: &mut Vec<PathBuf>,
    included_files: &mut Vec<IncludedFile>,
    registered_roles: &[String],
) {
    let line = tree.node(id).line.unwrap_or(1);
    tree.detach(id);
    if !options.file_insertion_enabled {
        append_include_warning(
            tree,
            parent,
            line,
            "\"include\" directive disabled.".to_string(),
        );
        return;
    }
    let body_lines = body.lines().collect::<Vec<_>>();
    let parsed =
        match directives::parse_directive_text(&include_directive_spec(), argument, &body_lines) {
            Ok(parsed) => parsed,
            Err(error) => {
                let message = match error {
                    directives::DirectiveError::Syntax(message) => message,
                    directives::DirectiveError::Options(error) => format!("{error:?}"),
                };
                append_include_message(
                    tree,
                    parent,
                    line,
                    3,
                    "ERROR",
                    format!("Directive 'include': {message}"),
                );
                return;
            }
        };
    for warning in &parsed.warnings {
        append_include_warning(tree, parent, line, warning.clone());
    }

    let literal = parsed.coerced_options.contains_key("literal");
    let code = include_string_option(&parsed, "code");
    if literal && code.is_some() {
        append_include_warning(
            tree,
            parent,
            line,
            "MyST include literal and code options are mutually exclusive".into(),
        );
        return;
    }

    let path = match resolve_include_path(argument, tree, options, source_root, include_stack) {
        Ok(path) => path,
        Err(message) => {
            append_include_message(
                tree,
                parent,
                line,
                4,
                "SEVERE",
                format!("Directive \"include\": {message}"),
            );
            return;
        }
    };
    let entry = IncludedFile {
        path: path.clone(),
        is_literal: literal || code.is_some(),
    };
    if !included_files.contains(&entry) {
        included_files.push(entry);
    }
    let included_source = match std::fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            append_include_message(
                tree,
                parent,
                line,
                4,
                "SEVERE",
                format!("Directive \"include\": cannot read {argument:?}: {error}"),
            );
            return;
        }
    };
    let selected = match select_include_lines(&included_source, &parsed) {
        Ok(selected) => selected,
        Err(error) => {
            append_include_warning(tree, parent, line, error);
            return;
        }
    };
    if literal || code.is_some() {
        let classes = code.map_or_else(String::new, |language| {
            if language.is_empty() {
                "code".into()
            } else {
                format!("code {language}")
            }
        });
        let block = tree.append(
            parent,
            NodeKind::LiteralBlock {
                ids: None,
                classes,
                caption: None,
                source: Some(path.to_string_lossy().into_owned()),
            },
        );
        tree.set_line(block, line);
        if code.is_some() {
            for segment in selected.split_inclusive('\n') {
                if let Some(text) = segment.strip_suffix('\n') {
                    if !text.is_empty() {
                        tree.append(block, NodeKind::Text(text.into()));
                    }
                    let whitespace = tree.append(
                        block,
                        NodeKind::Inline {
                            classes: "whitespace".into(),
                        },
                    );
                    tree.append(whitespace, NodeKind::Text("\n".into()));
                } else if !segment.is_empty() {
                    tree.append(block, NodeKind::Text(segment.into()));
                }
            }
        } else {
            tree.append(block, NodeKind::Text(selected));
        }
        return;
    }

    let included_path = path.to_string_lossy().into_owned();
    include_stack.push(path);
    let included = parse_to_doctree_inner(
        &selected,
        &included_path,
        options,
        source_root,
        include_stack,
        included_files,
        registered_roles,
    );
    include_stack.pop();
    clone_children(&included, included.root(), tree, parent);
}

fn append_include_warning(tree: &mut Doctree, parent: NodeId, line: u32, message: String) {
    append_include_message(tree, parent, line, 2, "WARNING", message);
}

fn append_include_message(
    tree: &mut Doctree,
    parent: NodeId,
    line: u32,
    level: u32,
    ty: &'static str,
    message: String,
) {
    let id = tree.append(
        parent,
        NodeKind::SystemMessage {
            level,
            line: Some(line),
            ty,
            ids: String::new(),
            backrefs: String::new(),
        },
    );
    tree.set_line(id, line);
    tree.append(id, NodeKind::Text(message));
}

fn clone_children(
    source: &Doctree,
    source_parent: NodeId,
    destination: &mut Doctree,
    parent: NodeId,
) {
    clone_children_with_line_offset(source, source_parent, destination, parent, 0);
}

fn clone_children_with_line_offset(
    source: &Doctree,
    source_parent: NodeId,
    destination: &mut Doctree,
    parent: NodeId,
    line_offset: u32,
) {
    for child in source.node(source_parent).children.clone() {
        clone_node_with_line_offset(source, child, destination, parent, line_offset);
    }
}

fn clone_node_with_line_offset(
    source: &Doctree,
    source_id: NodeId,
    destination: &mut Doctree,
    parent: NodeId,
    line_offset: u32,
) {
    let source_node = source.node(source_id);
    let kind = match &source_node.kind {
        NodeKind::SystemMessage {
            level,
            line,
            ty,
            ids,
            backrefs,
        } => NodeKind::SystemMessage {
            level: *level,
            line: line.map(|line| line.saturating_add(line_offset)),
            ty,
            ids: ids.clone(),
            backrefs: backrefs.clone(),
        },
        kind => kind.clone(),
    };
    let id = destination.append(parent, kind);
    if let Some(line) = source_node.line {
        destination.set_line(id, line.saturating_add(line_offset));
    }
    for child in source_node.children.clone() {
        clone_node_with_line_offset(source, child, destination, id, line_offset);
    }
}

fn unresolved_footnote_label(
    source: &str,
    event_start: usize,
    event_end: usize,
    definitions: &HashSet<String>,
) -> Option<String> {
    let marker_offset = source.get(event_start..)?.find("[^")?;
    let marker_start = event_start + marker_offset;
    if marker_start >= event_end {
        return None;
    }
    let label_start = marker_start + 2;
    let label_end = source.get(label_start..)?.find(']')? + label_start;
    let label = source.get(label_start..label_end)?;
    if label.is_empty()
        || label.chars().any(char::is_whitespace)
        || definitions.contains(&label.to_lowercase())
    {
        return None;
    }
    Some(label.to_owned())
}

fn collect_substitutions(
    front_matter: Option<&serde_yaml::Value>,
    configured: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut substitutions = configured.clone();
    if let Some(serde_yaml::Value::Mapping(mapping)) = front_matter {
        if let Some(serde_yaml::Value::Mapping(values)) =
            mapping.get(serde_yaml::Value::String("myst".into()))
        {
            if let Some(serde_yaml::Value::Mapping(values)) =
                values.get(serde_yaml::Value::String("substitutions".into()))
            {
                for (key, value) in values {
                    if let (Some(key), Some(value)) = (key.as_str(), value.as_str()) {
                        substitutions.insert(key.to_string(), value.to_string());
                    }
                }
            }
        }
    }
    substitutions
}

fn front_matter_diagnostics(split: &frontmatter::Split<'_>) -> Vec<(u32, &'static str, String)> {
    const KNOWN_MYST_FIELDS: &[&str] = &[
        "all_links_external",
        "colon_fence_exact_match",
        "commonmark_only",
        "disable_syntax",
        "dmath_allow_digits",
        "dmath_allow_labels",
        "dmath_allow_space",
        "dmath_double_inline",
        "enable_checkboxes",
        "enable_extensions",
        "fence_as_directive",
        "footnote_sort",
        "footnote_transition",
        "gfm_only",
        "heading_anchors",
        "heading_slug_func",
        "highlight_code_blocks",
        "html_meta",
        "linkify_fuzzy_links",
        "links_external_new_tab",
        "number_code_blocks",
        "ref_domains",
        "strikethrough_single_tilde",
        "sub_delimiters",
        "substitutions",
        "title_to_header",
        "url_schemes",
        "words_per_minute",
    ];

    let Some(raw_front_matter) = split.raw_front_matter else {
        return Vec::new();
    };
    let Some(front_matter) = split.front_matter.as_ref() else {
        let _ = raw_front_matter;
        return vec![(2, "WARNING", "Malformed YAML [myst.topmatter]".into())];
    };
    let serde_yaml::Value::Mapping(top_level) = front_matter else {
        return vec![(
            2,
            "WARNING",
            "YAML front matter must be a mapping [myst.topmatter]".into(),
        )];
    };
    let myst_key = serde_yaml::Value::String("myst".into());
    let Some(myst_config) = top_level.get(&myst_key) else {
        return Vec::new();
    };
    let serde_yaml::Value::Mapping(myst_config) = myst_config else {
        return vec![(
            2,
            "WARNING",
            "'myst' key must be a mapping [myst.topmatter]".into(),
        )];
    };

    let mut diagnostics = Vec::new();
    for (key, value) in myst_config {
        let Some(key) = key.as_str() else {
            diagnostics.push((
                2,
                "WARNING",
                format!("Unknown field: {key:?} [myst.topmatter]"),
            ));
            continue;
        };
        if !KNOWN_MYST_FIELDS.contains(&key) {
            diagnostics.push((
                2,
                "WARNING",
                format!("Unknown field: {key} [myst.topmatter]"),
            ));
            continue;
        }
        if key == "title_to_header" && !matches!(value, serde_yaml::Value::Bool(_)) {
            let actual_type = yaml_type_name(value);
            let rendered_value = serde_yaml::to_string(value)
                .unwrap_or_default()
                .trim()
                .to_owned();
            diagnostics.push((
                2,
                "WARNING",
                format!(
                    "'title_to_header' must be of type <class 'bool'> (got {rendered_value} that is a <class '{actual_type}'>). [myst.topmatter]"
                ),
            ));
        }
        if key == "url_schemes" {
            let valid_list = matches!(value, serde_yaml::Value::Sequence(values) if values.iter().all(|value| matches!(value, serde_yaml::Value::String(_))));
            let valid_mapping = matches!(value, serde_yaml::Value::Mapping(_));
            if !valid_list && !valid_mapping {
                let rendered_value = serde_yaml::to_string(value)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                diagnostics.push((
                    2,
                    "WARNING",
                    format!(
                        "'url_schemes' is not a list of strings: {rendered_value} [myst.topmatter]"
                    ),
                ));
            }
        }
        if key == "html_meta" {
            if let serde_yaml::Value::Mapping(tags) = value {
                for (attribute, content) in tags {
                    let Some(attribute) = attribute.as_str() else {
                        continue;
                    };
                    if let Some(error) = html_meta_attribute_error(attribute, content) {
                        diagnostics.push((
                            3,
                            "ERROR",
                            format!("Error parsing meta tag attribute \"{attribute}\": {error}."),
                        ));
                    }
                }
            }
        }
    }
    diagnostics
}

fn html_meta_attribute_error(attribute: &str, content: &serde_yaml::Value) -> Option<String> {
    let content = match content {
        serde_yaml::Value::Null => String::new(),
        serde_yaml::Value::String(value) => value.clone(),
        value => serde_yaml::to_string(value)
            .unwrap_or_default()
            .trim()
            .to_owned(),
    };
    if content.is_empty() {
        return Some("No content".into());
    }
    for (index, part) in attribute.split_whitespace().enumerate() {
        if !part.contains('=') && index == 0 {
            continue;
        }
        if !part.contains('=') {
            return Some(format!("no '=' in {part}"));
        }
        let (name, value) = part.split_once('=').unwrap_or_default();
        if name.is_empty() || value.is_empty() {
            return Some(format!("malformed {part}"));
        }
    }
    None
}

fn yaml_type_name(value: &serde_yaml::Value) -> &'static str {
    match value {
        serde_yaml::Value::Null => "NoneType",
        serde_yaml::Value::Bool(_) => "bool",
        serde_yaml::Value::Number(number) if number.is_i64() || number.is_u64() => "int",
        serde_yaml::Value::Number(_) => "float",
        serde_yaml::Value::String(_) => "str",
        serde_yaml::Value::Sequence(_) => "list",
        serde_yaml::Value::Mapping(_) => "dict",
        serde_yaml::Value::Tagged(_) => "tagged value",
    }
}

fn duplicate_reference_definitions(source: &str) -> Vec<(u32, String)> {
    let mut seen = BTreeSet::new();
    let mut diagnostics = Vec::new();
    let mut fenced_code: Option<(u8, usize)> = None;

    for (line_number, line) in source.lines().enumerate() {
        if let Some((marker, minimum_length)) = fenced_code {
            if let Some((closing_marker, length)) = code_fence(line) {
                let suffix = line.trim_start().get(length..).unwrap_or_default();
                if closing_marker == marker && length >= minimum_length && suffix.trim().is_empty()
                {
                    fenced_code = None;
                }
            }
            continue;
        }
        if let Some(fence) = code_fence(line) {
            fenced_code = Some(fence);
            continue;
        }

        let indentation = line.len() - line.trim_start().len();
        if indentation >= 4 {
            continue;
        }
        let content = &line[indentation..];
        let Some(reference) = content.strip_prefix('[') else {
            continue;
        };
        if reference.starts_with('^') {
            continue;
        }
        let Some(label_end) = reference.find("]:") else {
            continue;
        };
        let label = reference[..label_end].trim();
        if label.is_empty() {
            continue;
        }
        let normalized = label
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if !seen.insert(normalized) {
            diagnostics.push((
                line_number as u32 + 1,
                format!(
                    "Duplicate reference definition: {} [myst.duplicate_def]",
                    label.to_uppercase()
                ),
            ));
        }
    }
    diagnostics
}

fn code_fence(line: &str) -> Option<(u8, usize)> {
    let indentation = line.len() - line.trim_start().len();
    if indentation > 3 {
        return None;
    }
    let content = &line[indentation..];
    let marker = *content.as_bytes().first()?;
    if !matches!(marker, b'`' | b'~') {
        return None;
    }
    let length = content.bytes().take_while(|byte| *byte == marker).count();
    (length >= 3).then_some((marker, length))
}

fn unresolved_local_links(
    tree: &Doctree,
    source_path: &str,
    source_root: &Path,
) -> Vec<(u32, String)> {
    (0..tree.nodes_len())
        .filter_map(|id| {
            let node = tree.node(id);
            let NodeKind::Reference { refuri, .. } = &node.kind else {
                return None;
            };
            let target_path = refuri.split(['#', '?']).next().unwrap_or_default();
            if target_path.is_empty() || target_path.starts_with('/') || has_uri_scheme(target_path)
            {
                return None;
            }
            let parent = Path::new(source_path).parent().unwrap_or(source_root);
            if local_target_exists(&parent.join(target_path), source_root) {
                return None;
            }
            Some((node.line.unwrap_or(1), refuri.clone()))
        })
        .collect()
}

fn has_uri_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    !scheme.is_empty()
        && scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
}

fn local_target_exists(path: &Path, source_root: &Path) -> bool {
    let mut candidates = vec![path.to_path_buf()];
    if path.extension().is_none() {
        for extension in ["md", "rst", "txt"] {
            candidates.push(path.with_extension(extension));
            candidates.push(path.join(format!("index.{extension}")));
        }
    }
    candidates.into_iter().any(|candidate| {
        candidate
            .canonicalize()
            .is_ok_and(|resolved| resolved.starts_with(source_root))
    })
}

#[derive(Debug, Clone)]
struct ResolvedSubstitution {
    value: String,
    issues: Vec<String>,
}

fn apply_substitutions(
    source: &str,
    substitutions: &BTreeMap<String, String>,
) -> (String, Vec<(u32, String)>) {
    let (resolved, cycles) = resolve_substitutions(substitutions);
    let (output, issues) = expand_substitution_template(source, &resolved, &cycles);
    let diagnostics = issues
        .into_iter()
        .map(|(offset, message)| {
            let line = source[..offset]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count() as u32
                + 1;
            (line, message)
        })
        .collect();
    (output, diagnostics)
}

fn resolve_substitutions(
    substitutions: &BTreeMap<String, String>,
) -> (
    BTreeMap<String, ResolvedSubstitution>,
    BTreeMap<String, String>,
) {
    let dependencies = substitutions
        .iter()
        .map(|(name, value)| {
            let dependencies = substitution_markers(value)
                .into_iter()
                .map(|(_, _, dependency)| dependency)
                .filter(|dependency| substitutions.contains_key(dependency))
                .collect::<BTreeSet<_>>();
            (name.clone(), dependencies)
        })
        .collect::<BTreeMap<_, _>>();
    let mut dependents = substitutions
        .keys()
        .map(|name| (name.clone(), BTreeSet::new()))
        .collect::<BTreeMap<_, _>>();
    let mut pending = BTreeMap::new();
    for (name, names) in &dependencies {
        pending.insert(name.clone(), names.len());
        for dependency in names {
            dependents
                .get_mut(dependency)
                .expect("dependency comes from the substitution map")
                .insert(name.clone());
        }
    }

    let mut ready = pending
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(name, _)| name.clone())
        .collect::<VecDeque<_>>();
    let mut resolved = BTreeMap::new();
    let no_cycles = BTreeMap::new();
    while let Some(name) = ready.pop_front() {
        let (value, issues) =
            expand_substitution_template(&substitutions[&name], &resolved, &no_cycles);
        let issues = issues
            .into_iter()
            .map(|(_, issue)| issue)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        resolved.insert(name.clone(), ResolvedSubstitution { value, issues });

        for dependent in &dependents[&name] {
            let count = pending
                .get_mut(dependent)
                .expect("dependent comes from the substitution map");
            *count -= 1;
            if *count == 0 {
                ready.push_back(dependent.clone());
            }
        }
    }

    let unresolved = substitutions
        .keys()
        .filter(|name| !resolved.contains_key(*name))
        .cloned()
        .collect::<BTreeSet<_>>();
    let cycles = unresolved
        .iter()
        .filter_map(|name| {
            substitution_cycle_path(name, &dependencies, &unresolved)
                .map(|path| (name.clone(), path))
        })
        .collect();
    (resolved, cycles)
}

fn substitution_cycle_path(
    start: &str,
    dependencies: &BTreeMap<String, BTreeSet<String>>,
    unresolved: &BTreeSet<String>,
) -> Option<String> {
    let mut positions = BTreeMap::new();
    let mut path = Vec::new();
    let mut current = start.to_string();
    loop {
        if let Some(position) = positions.get(&current) {
            let mut cycle = path[*position..].to_vec();
            cycle.push(current);
            return Some(cycle.join(" -> "));
        }
        positions.insert(current.clone(), path.len());
        path.push(current.clone());
        current = dependencies
            .get(&current)?
            .iter()
            .find(|dependency| unresolved.contains(*dependency))?
            .clone();
    }
}

fn expand_substitution_template(
    template: &str,
    resolved: &BTreeMap<String, ResolvedSubstitution>,
    cycles: &BTreeMap<String, String>,
) -> (String, Vec<(usize, String)>) {
    let markers = substitution_markers(template);
    let mut output = String::with_capacity(template.len());
    let mut issues = Vec::new();
    let mut cursor = 0;
    for (start, end, name) in markers {
        output.push_str(&template[cursor..start]);
        if let Some(substitution) = resolved.get(&name) {
            output.push_str(&substitution.value);
            issues.extend(
                substitution
                    .issues
                    .iter()
                    .map(|issue| (start, issue.clone())),
            );
        } else if let Some(cycle) = cycles.get(&name) {
            output.push_str(&template[start..end]);
            issues.push((start, format!("substitution cycle: {cycle}")));
        } else {
            output.push_str(&template[start..end]);
            issues.push((start, format!("undefined substitution '{name}'")));
        }
        cursor = end;
    }
    output.push_str(&template[cursor..]);
    (output, issues)
}

fn substitution_markers(template: &str) -> Vec<(usize, usize, String)> {
    let mut markers = Vec::new();
    let mut cursor = 0;
    while let Some(start_offset) = template[cursor..].find("{{") {
        let start = cursor + start_offset;
        let name_start = start + 2;
        let Some(end_offset) = template[name_start..].find("}}") else {
            break;
        };
        let name_end = name_start + end_offset;
        let end = name_end + 2;
        let name = template[name_start..name_end].trim();
        if !name.is_empty() {
            markers.push((start, end, name.to_string()));
        }
        cursor = end;
    }
    markers
}

fn is_admonition(name: &str) -> bool {
    matches!(
        name,
        "attention"
            | "caution"
            | "danger"
            | "error"
            | "hint"
            | "important"
            | "note"
            | "seealso"
            | "tip"
            | "warning"
    )
}

fn normalize_myst_confval_id(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_dash = true;
    for c in name.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn known_directive(name: &str) -> bool {
    matches!(
        name,
        "admonition"
            | "class"
            | "container"
            | "code-block"
            | "date"
            | "raw"
            | "math"
            | "include"
            | "eval-rst"
            | "toctree"
            | "program"
            | "option"
            | "confval"
            | "describe"
            | "rubric"
            | "versionadded"
            | "versionchanged"
            | "versiondeprecated"
            | "versionremoved"
            | "deprecated"
    ) || is_admonition(name)
}

fn directive_spec(name: &str) -> directives::DirectiveSpec {
    let mut spec = directives::DirectiveSpec {
        has_content: !matches!(name, "program" | "rubric"),
        ..directives::DirectiveSpec::default()
    };
    if matches!(
        name,
        "admonition"
            | "class"
            | "program"
            | "option"
            | "confval"
            | "describe"
            | "rubric"
            | "versionadded"
            | "versionchanged"
            | "versiondeprecated"
            | "versionremoved"
            | "deprecated"
    ) {
        spec.required_arguments = 1;
        spec.optional_arguments = 0;
        spec.final_argument_whitespace = true;
    }
    spec.option_spec
        .insert("class".into(), directives::OptionKind::Classes);
    spec
}

fn admonition_kind(name: &str) -> &'static str {
    match name {
        "attention" => "attention",
        "caution" => "caution",
        "danger" => "danger",
        "error" => "error",
        "hint" => "hint",
        "important" => "important",
        "seealso" => "seealso",
        "tip" => "tip",
        "warning" => "warning",
        _ => "note",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn child_kinds(tree: &Doctree, parent: NodeId) -> Vec<NodeKind> {
        tree.node(parent)
            .children
            .iter()
            .map(|id| tree.node(*id).kind.clone())
            .collect()
    }

    #[test]
    fn lowers_sections_inline_nodes_and_source_metadata() {
        let tree = parse_to_doctree(
            "# Guide\n\nA **bold** *word* with `code` and [link](guide.md).\n",
            "docs/guide.md",
            &DoctreeOptions::default(),
        );

        assert!(matches!(
            tree.node(tree.root()).kind,
            NodeKind::Document { ref source, ref title, .. }
                if source == "docs/guide.md" && title.is_empty()
        ));
        let section = tree.node(tree.root()).children[0];
        assert!(matches!(
            tree.node(section).kind,
            NodeKind::Section { ref ids, ref names, .. }
                if ids == "guide" && names == "Guide"
        ));
        let title = tree.node(section).children[0];
        assert!(matches!(tree.node(title).kind, NodeKind::Title));
        let paragraph = tree.node(section).children[1];
        assert!(matches!(tree.node(paragraph).kind, NodeKind::Paragraph));
        assert_eq!(tree.node(paragraph).line, Some(3));
        let kinds = child_kinds(&tree, paragraph);
        assert!(kinds.iter().any(|kind| matches!(kind, NodeKind::Strong)));
        assert!(kinds.iter().any(|kind| matches!(kind, NodeKind::Emphasis)));
        assert!(kinds.iter().any(|kind| matches!(kind, NodeKind::Literal)));
        assert!(
            kinds
                .iter()
                .any(|kind| matches!(kind, NodeKind::Reference { .. }))
        );
    }

    #[test]
    fn tight_list_inline_nodes_stay_in_the_list_paragraph() {
        let tree = parse_to_doctree(
            "- Creating a project with `sphinx-quickstart-rs`\n  and `sphinx-build-rs`.\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let list = tree.node(tree.root()).children[0];
        let item = tree.node(list).children[0];
        let item_children = child_kinds(&tree, item);
        assert_eq!(item_children.len(), 1);
        assert!(matches!(item_children[0], NodeKind::Paragraph));

        let html = docutilsrs::html5(
            &tree,
            &docutilsrs::cli::Html5Options::default(),
            &docutilsrs::cli::CommonOptions::default(),
        );
        assert!(html.contains(
            "<ul class=\"simple\">\n<li><p>Creating a project with <code class=\"docutils literal notranslate\"><span class=\"pre\">sphinx-quickstart-rs</span></code>\nand <code class=\"docutils literal notranslate\"><span class=\"pre\">sphinx-build-rs</span></code>.</p></li>\n</ul>\n"
        ));
    }

    #[test]
    fn lowers_directives_math_and_front_matter_without_html_intermediate() {
        let source = "---\ntitle: Demo\n---\n\n# Demo\n\n:::note\nRead this.\n:::\n\nInline $x^2$ and:\n\n$$\ny = mx + b\n$$\n";
        let tree = parse_to_doctree(source, "index.md", &DoctreeOptions::default());

        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("<note>"));
        assert!(xml.contains("<math>"));
        assert!(xml.contains("<math_block"));
        assert!(
            !xml.contains("myst-directive"),
            "HTML wrapper must not be the bridge representation"
        );
    }

    #[test]
    fn lowers_directive_options_and_generic_admonition_title() {
        let tree = parse_to_doctree(
            "```{note}\n:class: important\n\nRead this.\n```\n\n```{admonition} A heading\n:class: custom\n\nBody.\n```\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("<note>"));
        assert!(xml.contains("Read this."));
        assert!(
            xml.contains("<admonition title=\"A heading\" classes=\"custom\">")
                || xml.contains("<admonition classes=\"custom\" title=\"A heading\">")
        );
        assert!(xml.contains("Body."));
        assert!(!xml.contains(":class:"));
    }

    #[test]
    fn malformed_generic_admonition_preserves_a_diagnostic_node() {
        let tree = parse_to_doctree(
            "```{admonition}\nBody.\n```\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        assert!(
            tree.node(tree.root())
                .children
                .iter()
                .any(|id| matches!(tree.node(*id).kind, NodeKind::SystemMessage { .. }))
        );
    }

    #[test]
    fn doctree_round_trip_preserves_native_html_output() {
        let tree = parse_to_doctree(
            "# Title\n\nText with **emphasis**.\n",
            "guide.md",
            &DoctreeOptions::default(),
        );
        let restored = Doctree::from_bytes(&tree.to_bytes()).expect("doctree should deserialize");
        assert_eq!(
            tree.node(tree.root()).line,
            restored.node(restored.root()).line
        );
        assert_eq!(
            docutilsrs::html5(&tree, &Default::default(), &Default::default()),
            docutilsrs::html5(&restored, &Default::default(), &Default::default())
        );
    }

    #[test]
    fn lowers_tables_definition_lists_and_heading_attributes() {
        let source = "# Title {#custom .lead}\n\na | b | c\n:- | :-: | -:\n1 | 2 | 3\n\nTerm\n: Definition\n";
        let tree = parse_to_doctree(source, "index.md", &DoctreeOptions::default());
        let xml = docutilsrs::to_xml(&tree);

        assert!(xml.contains("<section classes=\"lead\" ids=\"custom\" names=\"Title\">"));
        assert!(xml.contains("<table>"));
        assert!(xml.contains("<tgroup cols=\"3\">"));
        assert!(xml.contains("<thead>"));
        assert!(xml.contains("<tbody>"));
        assert!(xml.contains("<entry"));
        assert!(xml.contains("classes=\"text-left\""));
        assert!(xml.contains("classes=\"text-center\""));
        assert!(xml.contains("classes=\"text-right\""));
        assert!(xml.contains("<definition_list>"));
        assert!(xml.contains("<definition_list_item>"));
        assert!(xml.contains("<term>"));
        assert!(xml.contains("<definition>"));
        let definition = xml.find("<definition>").expect("definition node");
        assert!(xml[definition..].contains("<paragraph>"));
    }

    #[test]
    fn expands_front_matter_substitutions() {
        let tree = parse_to_doctree(
            "---\nmyst:\n  substitutions:\n    product: Rust\n---\n\n# {{ product }}\n\nWelcome to {{product}}.\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("names=\"Rust\""));
        assert!(xml.contains("Welcome to Rust."));
    }

    #[test]
    fn malformed_front_matter_reports_a_source_warning() {
        let tree = parse_to_doctree(
            "---\na: {\n---\nBody.\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("Malformed YAML [myst.topmatter]"));
        assert!(matches!(
            tree.node(tree.root())
                .children
                .iter()
                .find_map(|id| {
                    matches!(tree.node(*id).kind, NodeKind::SystemMessage { .. }).then_some(*id)
                })
                .map(|id| &tree.node(id).kind),
            Some(NodeKind::SystemMessage {
                line: Some(1),
                ty: "WARNING",
                ..
            })
        ));
    }

    #[test]
    fn unknown_myst_front_matter_field_reports_a_warning() {
        let tree = parse_to_doctree(
            "---\nmyst:\n  unknown: true\n---\nBody.\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("Unknown field: unknown [myst.topmatter]"));
    }

    #[test]
    fn invalid_myst_front_matter_types_report_warnings() {
        let tree = parse_to_doctree(
            "---\nmyst:\n  title_to_header: 1\n  url_schemes: [1]\n  substitutions:\n    key: []\n---\nBody.\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("title_to_header"));
        assert!(xml.contains("url_schemes"));
        assert!(!xml.contains("substitutions"));
    }

    #[test]
    fn resolves_transitive_substitutions_without_a_pass_limit() {
        let mut options = DoctreeOptions::default();
        for index in 0..12 {
            let value = if index == 0 {
                "complete".to_string()
            } else {
                format!("{{{{ key{:02} }}}}", index - 1)
            };
            options
                .substitutions
                .insert(format!("key{index:02}"), value);
        }

        let tree = parse_to_doctree("Use {{ key11 }}.\n", "index.md", &options);
        let xml = docutilsrs::to_xml(&tree);

        assert!(xml.contains("Use complete."));
    }

    #[test]
    fn undefined_substitution_reports_source_line() {
        let tree = parse_to_doctree(
            "---\ntitle: Example\n---\nFirst paragraph.\n\nUse {{ missing }} here.\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let diagnostics = tree
            .node(tree.root())
            .children
            .iter()
            .filter(|id| matches!(tree.node(**id).kind, NodeKind::SystemMessage { .. }))
            .copied()
            .collect::<Vec<_>>();

        assert_eq!(diagnostics.len(), 1);
        assert!(matches!(
            tree.node(diagnostics[0]).kind,
            NodeKind::SystemMessage {
                level: 2,
                line: Some(6),
                ty: "WARNING",
                ..
            }
        ));
        assert!(docutilsrs::to_xml(&tree).contains("undefined substitution 'missing'"));
    }

    #[test]
    fn cyclic_substitution_reports_dependency_path() {
        let mut options = DoctreeOptions::default();
        options
            .substitutions
            .insert("alpha".into(), "{{ beta }}".into());
        options
            .substitutions
            .insert("beta".into(), "{{ alpha }}".into());

        let tree = parse_to_doctree("Use {{ alpha }}.\n", "index.md", &options);
        let xml = docutilsrs::to_xml(&tree);

        assert!(xml.contains("substitution cycle: alpha -&gt; beta -&gt; alpha"));
    }

    #[test]
    fn unknown_role_warning_uses_the_text_event_source_line() {
        let tree = parse_to_doctree(
            "Before.\n\n{a}`b`\n",
            "included.md",
            &DoctreeOptions::default(),
        );
        let warning = (0..tree.nodes_len())
            .find(|id| matches!(tree.node(*id).kind, NodeKind::SystemMessage { .. }))
            .expect("unknown-role warning");
        assert!(matches!(
            tree.node(warning).kind,
            NodeKind::SystemMessage { line: Some(3), .. }
        ));
    }

    #[test]
    fn lowers_eval_rst_into_native_nodes() {
        let tree = parse_to_doctree(
            "```{eval-rst}\n**bold**\n```\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("<strong>"));
        assert!(!xml.contains("eval-rst"));
    }

    #[test]
    fn lowers_sphinx_cli_and_toctree_directives_and_roles() {
        let md = concat!(
            "# CLI\n\n",
            "```{program} mytool\n```\n\n",
            "````{option} -f <file>, --file <file>\n",
            "Read {file}`<file>` for {program}`mytool`.\n\n",
            "```{versionadded} 1.0\n```\n",
            "````\n\n",
            "```{confval} my_setting\nDefault value.\n```\n\n",
            "```{describe} subcmd\nRun subcommand.\n```\n\n",
            "```{rubric} Extra\n```\n\n",
            "```{toctree}\n:maxdepth: 1\n\nchild\n```\n\n",
            "See {option}`-f`, {confval}`my_setting`, {manpage}`mytool(1)`, {doc}`child`.\n",
        );
        let tree = parse_to_doctree(md, "cli.md", &DoctreeOptions::default());
        assert!(!(0..tree.nodes_len()).any(|id| matches!(tree.node(id).kind, NodeKind::SystemMessage { .. })));
        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("cmdoption-mytool-f"), "{xml}");
        assert!(xml.contains("confval-my_setting"), "{xml}");
        assert!(xml.contains("<rubric>"), "{xml}");
        assert!(xml.contains("<toctree"), "{xml}");
    }

    #[test]
    fn reports_unknown_directive_with_source_line() {
        let tree = parse_to_doctree(
            "before\n\n```{unknown}\nbody\n```\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let message = tree
            .node(tree.root())
            .children
            .iter()
            .find(|id| matches!(tree.node(**id).kind, NodeKind::SystemMessage { .. }))
            .copied()
            .expect("diagnostic node");
        assert!(matches!(
            tree.node(message).kind,
            NodeKind::SystemMessage { line: Some(3), .. }
        ));
        let message_text = tree
            .node(message)
            .children
            .iter()
            .filter_map(|child| match &tree.node(*child).kind {
                NodeKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert_eq!(
            message_text,
            "Unknown directive type: 'unknown' [myst.directive_unknown]"
        );
    }

    #[test]
    fn heading_starting_below_h1_reports_source_warning() {
        let tree = parse_to_doctree("## A heading\n", "index.md", &DoctreeOptions::default());
        let warning = (0..tree.nodes_len())
            .find(|id| matches!(tree.node(*id).kind, NodeKind::SystemMessage { .. }))
            .expect("heading-level warning");
        let message =
            tree.node(warning)
                .children
                .iter()
                .find_map(|child| match &tree.node(*child).kind {
                    NodeKind::Text(text) => Some(text.as_str()),
                    _ => None,
                });
        assert!(matches!(
            tree.node(warning).kind,
            NodeKind::SystemMessage {
                line: Some(1),
                ty: "WARNING",
                ..
            }
        ));
        assert!(
            message
                .unwrap()
                .contains("Document headings start at H2, not H1")
        );
    }

    #[test]
    fn nonconsecutive_heading_reports_level_transition() {
        let tree = parse_to_doctree(
            "# First\n\n### Skipped level\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let warning = (0..tree.nodes_len())
            .find(|id| {
                matches!(
                    &tree.node(*id).kind,
                    NodeKind::SystemMessage { line: Some(3), .. }
                )
            })
            .expect("non-consecutive heading warning");
        let message =
            tree.node(warning)
                .children
                .iter()
                .find_map(|child| match &tree.node(*child).kind {
                    NodeKind::Text(text) => Some(text.as_str()),
                    _ => None,
                });
        assert!(message.unwrap().contains("H1 to H3"));
    }

    #[test]
    fn duplicate_reference_definition_reports_the_second_line() {
        let tree = parse_to_doctree(
            "[a]: one\n[a]: two\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let warning = (0..tree.nodes_len())
            .find(|id| matches!(tree.node(*id).kind, NodeKind::SystemMessage { .. }))
            .expect("duplicate-reference warning");
        let message =
            tree.node(warning)
                .children
                .iter()
                .find_map(|child| match &tree.node(*child).kind {
                    NodeKind::Text(text) => Some(text.as_str()),
                    _ => None,
                });
        assert!(matches!(
            tree.node(warning).kind,
            NodeKind::SystemMessage { line: Some(2), .. }
        ));
        assert_eq!(
            message,
            Some("Duplicate reference definition: A [myst.duplicate_def]")
        );
    }

    #[test]
    fn duplicate_reference_definition_syntax_in_fenced_code_is_ignored() {
        let tree = parse_to_doctree(
            "```md\n[a]: one\n[a]: two\n```\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        assert!(
            !(0..tree.nodes_len())
                .any(|id| matches!(tree.node(id).kind, NodeKind::SystemMessage { .. }))
        );
    }

    #[test]
    fn lowers_table_spans_into_docutils_entry_spans() {
        let tree = parse_to_doctree(
            "| a {colspan=2 rowspan=2} | b |\n|---|---|\n| c | d |\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        let xml = docutilsrs::to_xml(&tree);
        assert!(xml.contains("morecols=\"1\""));
        assert!(xml.contains("morerows=\"1\""));
    }

    #[test]
    fn parse_to_doctree_records_myst_and_literal_include_dependencies() {
        let root = std::env::temp_dir().join(format!(
            "myst-include-deps-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("leaf.md"),
            "Leaf body.\n\n```{include} snippet.txt\n:literal:\n```\n",
        )
        .unwrap();
        std::fs::write(root.join("snippet.txt"), "hello world\n").unwrap();
        let source = "# Main\n\n```{include} leaf.md\n```\n";
        let main_path = root.join("main.md");
        std::fs::write(&main_path, source).unwrap();

        let options = DoctreeOptions {
            source_root: Some(root.clone()),
            ..Default::default()
        };
        let parsed = parse_to_doctree_with_registered_roles_and_dependencies(
            source,
            main_path.to_string_lossy().into_owned(),
            &options,
            &[],
        );

        let expected = vec![
            IncludedFile {
                path: root.join("leaf.md").canonicalize().unwrap(),
                is_literal: false,
            },
            IncludedFile {
                path: root.join("snippet.txt").canonicalize().unwrap(),
                is_literal: true,
            },
        ];
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(parsed.included_files, expected);
    }

    #[test]
    fn myst_enforces_file_insertion_and_raw_disabled_flags() {
        let root = std::env::temp_dir().join(format!(
            "myst-sec-flags-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("secret.md"), "SECRET_INCLUDE\n").unwrap();
        let source = concat!(
            "# Title\n\n",
            "```{include} secret.md\n```\n\n",
            "<script>alert(1)</script>\n\n",
            "Inline {raw}`<b>x</b>`.\n\n",
            "```{eval-rst}\n.. include:: secret.md\n\n.. raw:: html\n\n   <p>raw</p>\n```\n",
        );
        let options = DoctreeOptions {
            source_root: Some(root.clone()),
            file_insertion_enabled: false,
            raw_enabled: false,
            ..Default::default()
        };
        let parsed = parse_to_doctree_with_registered_roles_and_dependencies(
            source,
            root.join("main.md").to_string_lossy().into_owned(),
            &options,
            &[],
        );
        let xml = docutilsrs::pseudo_xml(&parsed.tree);
        assert!(!xml.contains("SECRET_INCLUDE"), "{xml}");
        assert!(!xml.contains("<raw "), "{xml}");
        assert!(xml.contains("\"include\" directive disabled."), "{xml}");
        assert!(xml.contains("\"raw\" HTML disabled."), "{xml}");
        assert!(xml.contains("raw (and derived) roles disabled"), "{xml}");
        assert!(xml.contains("\"raw\" directive disabled."), "{xml}");
        assert!(parsed.included_files.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn myst_include_supports_compat_unconfined_mode_and_outside_srcroot_globs() {
        let tmp = std::env::temp_dir().join(format!(
            "myst-include-glob-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let docs = tmp.join("docs");
        let outside = tmp.join("outside");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(tmp.join("README.md"), "# Crate README\n\nAllowed.\n").unwrap();
        std::fs::write(outside.join("secret.md"), "FORBIDDEN_SECRET\n").unwrap();
        let main_path = docs.join("readme.md");

        let source = concat!(
            "```{include} ../README.md\n```\n\n",
            "```{include} ../outside/secret.md\n```\n\n",
            "```{eval-rst}\n.. include:: ../README.md\n```\n",
        );

        // 1. Confined to `docs/` with `../README.md` allowlist glob:
        //    README.md succeeds in both `{include}` and `{eval-rst}`, while `../outside/secret.md` fails.
        let allow_opts = DoctreeOptions {
            source_root: Some(docs.clone()),
            include_outside_srcroot_patterns: vec!["../README.md".into()],
            ..Default::default()
        };
        let allow_parsed = parse_to_doctree_with_registered_roles_and_dependencies(
            source,
            main_path.to_string_lossy().into_owned(),
            &allow_opts,
            &[],
        );
        let allow_xml = docutilsrs::pseudo_xml(&allow_parsed.tree);
        assert!(allow_xml.contains("Crate README"), "{allow_xml}");
        assert!(!allow_xml.contains("FORBIDDEN_SECRET"), "{allow_xml}");
        assert!(allow_xml.contains("escapes source root"), "{allow_xml}");

        // 2. Compat mode (`source_root: None`) matches Sphinx/MyST-Parser and allows relative `../` includes.
        let compat_opts = DoctreeOptions::default();
        let compat_parsed = parse_to_doctree_with_registered_roles_and_dependencies(
            "```{include} ../README.md\n```\n",
            main_path.to_string_lossy().into_owned(),
            &compat_opts,
            &[],
        );
        let compat_xml = docutilsrs::pseudo_xml(&compat_parsed.tree);
        assert!(compat_xml.contains("Crate README"), "{compat_xml}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn doctree_options_match_docutilsrs_parser_options_and_upstream_myst_python_config() {
        let tmp = std::env::temp_dir().join(format!(
            "myst-root-prefix-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let sandbox = tmp.join("sandbox");
        let docs = sandbox.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(sandbox.join("ROOT_README.md"), "From root prefix.\n").unwrap();
        std::fs::write(sandbox.join("RST_PART.rst"), "From RST root prefix.\n").unwrap();

        let parser_opts = docutilsrs::ParserOptions {
            file_insertion_enabled: true,
            raw_enabled: false,
            root_prefix: Some(sandbox.clone()),
            source_root: Some(docs.clone()),
            include_outside_srcroot_patterns: vec!["../ROOT_README.md".into(), "../RST_PART.rst".into()],
        };
        let mut myst_opts = DoctreeOptions::from(&parser_opts);
        assert_eq!(myst_opts.parser_options(), parser_opts);

        // Apply upstream MyST-Parser config (both `myst_*` prefixed and unprefixed keys).
        assert!(myst_opts
            .apply_python_config_entry(
                "myst_substitutions",
                &serde_yaml::from_str("greeting: HelloMyST").unwrap(),
            )
            .unwrap());
        assert!(myst_opts
            .apply_python_config_entry(
                "myst_enable_extensions",
                &serde_yaml::from_str("[deflist, dollarmath, substitution]").unwrap(),
            )
            .unwrap());
        assert!(myst_opts
            .apply_python_config_entry("myst_dmath_double_inline", &serde_yaml::Value::Bool(true))
            .unwrap());
        assert!(!myst_opts
            .apply_python_config_entry("unrelated_docutils_setting", &serde_yaml::Value::Bool(true))
            .unwrap());
        assert!(myst_opts
            .apply_python_config_entry(
                "enable_extensions",
                &serde_yaml::from_str("[unknown_ext]").unwrap(),
            )
            .is_err());

        let md = concat!(
            "{{ greeting }}\n\n",
            "```{include} /ROOT_README.md\n```\n\n",
            "```{eval-rst}\n.. include:: /RST_PART.rst\n```\n\n",
            "<script>blocked()</script>\n",
        );
        let tree = parse_to_doctree(md, docs.join("index.md").to_string_lossy(), &myst_opts);
        let xml = docutilsrs::pseudo_xml(&tree);
        assert!(xml.contains("HelloMyST"), "{xml}");
        assert!(xml.contains("From root prefix."), "{xml}");
        assert!(xml.contains("From RST root prefix."), "{xml}");
        assert!(!xml.contains("<raw "), "{xml}");
        assert!(xml.contains("HTML disabled."), "{xml}");

        // `commonmark_only` / `gfm_only` map upstream parser modes cleanly.
        let mut cm_cfg = BTreeMap::new();
        cm_cfg.insert("myst_commonmark_only".into(), serde_yaml::Value::Bool(true));
        let cm_opts = DoctreeOptions::from_python_config(&cm_cfg).unwrap();
        assert!(!cm_opts.enable_tables);
        assert!(!cm_opts.enable_gfm);

        let mut gfm_cfg = BTreeMap::new();
        gfm_cfg.insert("gfm_only".into(), serde_yaml::Value::Bool(true));
        let gfm_opts = DoctreeOptions::from_python_config(&gfm_cfg).unwrap();
        assert!(gfm_opts.enable_tables);
        assert!(gfm_opts.enable_gfm);
        assert!(!gfm_opts.enable_definition_lists);

        // New non-global_only MdParserConfig fields are accepted in `myst:` topmatter.
        let fm_tree = parse_to_doctree(
            "---\nmyst:\n  dmath_double_inline: true\n  colon_fence_exact_match: true\n---\nBody.\n",
            "index.md",
            &DoctreeOptions::default(),
        );
        assert!(!(0..fm_tree.nodes_len())
            .any(|id| matches!(fm_tree.node(id).kind, NodeKind::SystemMessage { .. })));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
