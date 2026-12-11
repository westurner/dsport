//! `.tex` (LaTeX) document format parser, typed [`LatexDocumentAst`], and
//! [`Doctree`] lowering for `docutilsrs` and downstream extensions (such as
//! `leanblueprintrs::BlueprintDocumentAst`).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::doctree::{Doctree, NodeId, NodeKind};
use crate::parser::normalize_id;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatexMetadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub date: Option<String>,
    /// Ordered custom/metadata macro invocations `(command_name, brace_args)`.
    pub commands: Vec<(String, Vec<String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LatexItem {
    Prose(String),
    Command {
        name: String,
        args: Vec<String>,
    },
    Environment {
        name: String,
        optional_arg: Option<String>,
        label: Option<String>,
        body: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatexSectionNode {
    pub level: u8,
    pub title: String,
    pub label: Option<String>,
    pub items: Vec<LatexItem>,
    pub children: Vec<LatexSectionNode>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatexDocumentAst {
    pub metadata: LatexMetadata,
    pub preamble_items: Vec<LatexItem>,
    pub sections: Vec<LatexSectionNode>,
    pub input_files: Vec<PathBuf>,
}

/// An included file encountered while parsing LaTeX `\input`, `\include`,
/// `\lstinputlisting`, `\VerbatimInput`, or `\verbatiminput` commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TexIncludedFile {
    pub path: PathBuf,
    /// `true` for literal source inclusions (`\lstinputlisting`, `\VerbatimInput`,
    /// `\verbatiminput`) that are file dependencies only, not Sphinx document inclusions.
    pub is_literal: bool,
}

/// Result of splitting a `.tex` / `.latex` document into optional YAML frontmatter
/// (`---` ... `---` or TeX-commented `% ---` ... `% ---`) and body.
#[derive(Debug, Clone, Default)]
pub struct TexFrontmatterSplit<'a> {
    pub front_matter: Option<serde_yaml::Value>,
    pub raw_front_matter: Option<String>,
    pub body: &'a str,
}

/// Split a `.tex` / `.latex` source string into optional YAML frontmatter and
/// the remaining LaTeX body.
///
/// Recognizes either plain MyST-style YAML frontmatter (`---` on line 1,
/// closed by `---` or `...`) or TeX-commented YAML frontmatter (`% ---` on
/// line 1, closed by `% ---` or `% ...`, with `%` / `% ` stripped from each
/// YAML line so standard LaTeX compilers treat the block as comments).
pub fn split_tex_frontmatter(source: &str) -> TexFrontmatterSplit<'_> {
    let mut lines = source.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return TexFrontmatterSplit {
            front_matter: None,
            raw_front_matter: None,
            body: source,
        };
    };
    let first_trimmed = first.trim_end_matches(['\r', '\n']);
    let commented = match first_trimmed {
        "---" => false,
        "% ---" => true,
        _ => {
            return TexFrontmatterSplit {
                front_matter: None,
                raw_front_matter: None,
                body: source,
            };
        }
    };

    let after_open = source.len() - lines.clone().map(str::len).sum::<usize>();
    let mut cursor = after_open;
    let mut yaml_lines = Vec::new();
    for line in lines {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if commented {
            if trimmed == "% ---" || trimmed == "% ..." {
                let raw = yaml_lines.join("\n");
                let body_start = cursor + line.len();
                let body = source.get(body_start..).unwrap_or("");
                let parsed = serde_yaml::from_str::<serde_yaml::Value>(&raw).ok();
                return TexFrontmatterSplit {
                    front_matter: parsed,
                    raw_front_matter: Some(raw),
                    body,
                };
            }
            let Some(after_pct) = trimmed.strip_prefix('%') else {
                return TexFrontmatterSplit {
                    front_matter: None,
                    raw_front_matter: None,
                    body: source,
                };
            };
            yaml_lines.push(after_pct.strip_prefix(' ').unwrap_or(after_pct));
        } else if trimmed == "---" || trimmed == "..." {
            let raw = yaml_lines.join("\n");
            let body_start = cursor + line.len();
            let body = source.get(body_start..).unwrap_or("");
            let parsed = serde_yaml::from_str::<serde_yaml::Value>(&raw).ok();
            return TexFrontmatterSplit {
                front_matter: parsed,
                raw_front_matter: Some(raw),
                body,
            };
        } else {
            yaml_lines.push(trimmed);
        }
        cursor += line.len();
    }

    TexFrontmatterSplit {
        front_matter: None,
        raw_front_matter: None,
        body: source,
    }
}

/// Parse a `.tex` file (recursively resolving `\input{...}` / `\include{...}`
/// relative to each file's directory with cycle protection) into a typed
/// [`LatexDocumentAst`].
pub fn parse_tex_file(path: &Path) -> Result<LatexDocumentAst, std::io::Error> {
    parse_tex_file_with_options(path, &crate::cli::ParserOptions::default())
}

/// Like [`parse_tex_file`], enforcing [`crate::cli::ParserOptions`]
/// (`file_insertion_enabled`, `root_prefix`, and `source_root`).
pub fn parse_tex_file_with_options(
    path: &Path,
    options: &crate::cli::ParserOptions,
) -> Result<LatexDocumentAst, std::io::Error> {
    let mut visited = BTreeSet::new();
    let mut ast = LatexDocumentAst::default();
    let mut current_stack = Vec::new();
    let mut deps = Vec::new();
    parse_tex_file_into(
        path,
        &mut visited,
        &mut current_stack,
        &mut ast,
        &mut deps,
        options,
    )?;
    pop_to_level(0, &mut current_stack, &mut ast.sections);
    Ok(ast)
}

/// Parse an in-memory `.tex` source string into a [`LatexDocumentAst`],
/// resolving any `\input{...}` / `\include{...}` directives relative to `base_dir`.
pub fn parse_tex_str(source: &str, base_dir: &Path) -> Result<LatexDocumentAst, std::io::Error> {
    parse_tex_str_with_options(source, base_dir, &crate::cli::ParserOptions::default())
}

/// Like [`parse_tex_str`], enforcing [`crate::cli::ParserOptions`].
pub fn parse_tex_str_with_options(
    source: &str,
    base_dir: &Path,
    options: &crate::cli::ParserOptions,
) -> Result<LatexDocumentAst, std::io::Error> {
    Ok(parse_tex_str_with_dependencies(source, base_dir, options)?.0)
}

fn parse_tex_str_with_dependencies(
    source: &str,
    base_dir: &Path,
    options: &crate::cli::ParserOptions,
) -> Result<(LatexDocumentAst, Vec<TexIncludedFile>), std::io::Error> {
    let mut visited = BTreeSet::new();
    let mut ast = LatexDocumentAst::default();
    let mut current_stack = Vec::new();
    let mut deps = Vec::new();
    parse_tex_str_into(
        source,
        base_dir,
        &mut visited,
        &mut current_stack,
        &mut ast,
        &mut deps,
        options,
    )?;
    pop_to_level(0, &mut current_stack, &mut ast.sections);
    Ok((ast, deps))
}

/// Parse `.tex` source directly into a `docutilsrs` [`Doctree`] so `.tex` works
/// as a first-class document input format alongside `.rst`.
pub fn parse_tex_to_doctree(source: &str, source_path: &str) -> Doctree {
    parse_tex_to_doctree_with_options(source, source_path, &crate::cli::ParserOptions::default())
}

/// Like [`parse_tex_to_doctree`], enforcing [`crate::cli::ParserOptions`].
pub fn parse_tex_to_doctree_with_options(
    source: &str,
    source_path: &str,
    options: &crate::cli::ParserOptions,
) -> Doctree {
    parse_tex_to_doctree_with_dependencies_and_options(source, source_path, options).0
}

/// Parse `.tex` source into a `docutilsrs` [`Doctree`] and return all
/// included/literal-included file dependencies resolved relative to `source_path`.
pub fn parse_tex_to_doctree_with_dependencies(
    source: &str,
    source_path: &str,
) -> (Doctree, Vec<TexIncludedFile>) {
    parse_tex_to_doctree_with_dependencies_and_options(
        source,
        source_path,
        &crate::cli::ParserOptions::default(),
    )
}

/// Like [`parse_tex_to_doctree_with_dependencies`], enforcing [`crate::cli::ParserOptions`].
pub fn parse_tex_to_doctree_with_dependencies_and_options(
    source: &str,
    source_path: &str,
    options: &crate::cli::ParserOptions,
) -> (Doctree, Vec<TexIncludedFile>) {
    let base_dir = Path::new(source_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let (ast, deps) =
        parse_tex_str_with_dependencies(source, base_dir, options).unwrap_or_default();
    let mut tree = Doctree::new_document(source_path);
    let root = tree.root();

    if let Some(title) = &ast.metadata.title {
        if let NodeKind::Document { title: doc_title, .. } = &mut tree.node_mut(root).kind {
            *doc_title = title.clone();
        }
    }

    for item in &ast.preamble_items {
        append_item(&mut tree, root, item);
    }
    for section in &ast.sections {
        append_section(&mut tree, root, section);
    }
    (tree, deps)
}

fn append_section(tree: &mut Doctree, parent: NodeId, section: &LatexSectionNode) {
    let id = section
        .label
        .as_deref()
        .map(normalize_id)
        .unwrap_or_else(|| normalize_id(&section.title));
    let sec_node = tree.append(
        parent,
        NodeKind::Section {
            ids: id.clone(),
            names: section.title.to_ascii_lowercase(),
            classes: String::new(),
        },
    );
    let title_node = tree.append(sec_node, NodeKind::Title);
    tree.append(title_node, NodeKind::Text(section.title.clone()));
    if let Some(label) = &section.label {
        tree.append(
            sec_node,
            NodeKind::Target {
                ids: normalize_id(label),
                names: label.to_ascii_lowercase(),
                refuri: String::new(),
                anonymous: false,
            },
        );
    }
    for item in &section.items {
        append_item(tree, sec_node, item);
    }
    for child in &section.children {
        append_section(tree, sec_node, child);
    }
}

fn append_item(tree: &mut Doctree, parent: NodeId, item: &LatexItem) {
    match item {
        LatexItem::Prose(text) => {
            let p = tree.append(parent, NodeKind::Paragraph);
            tree.append(p, NodeKind::Text(text.clone()));
        }
        LatexItem::Command { name, args } => {
            if name == "label"
                && let Some(label) = args.first()
            {
                tree.append(
                    parent,
                    NodeKind::Target {
                        ids: normalize_id(label),
                        names: label.to_ascii_lowercase(),
                        refuri: String::new(),
                        anonymous: false,
                    },
                );
            } else if name == "__tex_warning"
                && let Some(msg) = args.first()
            {
                let system = tree.append(
                    parent,
                    NodeKind::SystemMessage {
                        level: 2,
                        line: None,
                        ty: "WARNING",
                        ids: String::new(),
                        backrefs: String::new(),
                    },
                );
                let p = tree.append(system, NodeKind::Paragraph);
                tree.append(p, NodeKind::Text(msg.clone()));
            }
        }
        LatexItem::Environment {
            name,
            optional_arg,
            label,
            body,
        } => {
            if name == "toctree" {
                let (caption, maxdepth, hidden, entries) =
                    parse_tex_toctree_env(optional_arg.as_deref(), body);
                tree.append(
                    parent,
                    NodeKind::Toctree {
                        caption,
                        maxdepth,
                        hidden,
                        entries,
                    },
                );
            } else if matches!(name.as_str(), "verbatim" | "lstlisting") {
                let lb = tree.append(
                    parent,
                    NodeKind::LiteralBlock {
                        ids: None,
                        classes: format!("tex-{name}"),
                        source: None,
                        caption: None,
                    },
                );
                tree.append(lb, NodeKind::Text(body.clone()));
            } else {
                let ids = label.as_deref().map(normalize_id).unwrap_or_default();
                let container = tree.append(
                    parent,
                    NodeKind::Container {
                        classes: format!("tex-env tex-env-{name}"),
                    },
                );
                if !ids.is_empty() {
                    tree.append(
                        container,
                        NodeKind::Target {
                            ids,
                            names: label.as_deref().unwrap_or_default().to_ascii_lowercase(),
                            refuri: String::new(),
                            anonymous: false,
                        },
                    );
                }
                if let Some(opt) = optional_arg {
                    let p = tree.append(container, NodeKind::Paragraph);
                    let strong = tree.append(p, NodeKind::Strong);
                    tree.append(strong, NodeKind::Text(format!("{name} ({opt})")));
                }
                if !body.trim().is_empty() {
                    let p = tree.append(container, NodeKind::Paragraph);
                    tree.append(p, NodeKind::Text(body.trim().to_string()));
                }
            }
        }
    }
}

fn pop_to_level(
    target_level: u8,
    stack: &mut Vec<LatexSectionNode>,
    roots: &mut Vec<LatexSectionNode>,
) {
    while let Some(last) = stack.last() {
        if last.level < target_level {
            break;
        }
        let finished = stack.pop().unwrap();
        if let Some(parent) = stack.last_mut() {
            parent.children.push(finished);
        } else {
            roots.push(finished);
        }
    }
}

fn parse_tex_file_into(
    path: &Path,
    visited: &mut BTreeSet<PathBuf>,
    current_stack: &mut Vec<LatexSectionNode>,
    ast: &mut LatexDocumentAst,
    deps: &mut Vec<TexIncludedFile>,
    options: &crate::cli::ParserOptions,
) -> Result<(), std::io::Error> {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical.clone()) {
        return Ok(());
    }
    ast.input_files.push(canonical);
    let text = fs::read_to_string(path)?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    parse_tex_str_into(&text, base_dir, visited, current_stack, ast, deps, options)
}

fn resolve_tex_candidate(
    base_dir: &Path,
    rel_input: &str,
    try_tex_extension: bool,
    options: &crate::cli::ParserOptions,
) -> Result<(PathBuf, PathBuf), String> {
    let req = Path::new(rel_input);
    let mut candidate = if req.is_absolute() {
        if let Some(prefix) = &options.root_prefix {
            prefix.join(rel_input.trim_start_matches('/'))
        } else {
            req.to_path_buf()
        }
    } else {
        base_dir.join(req)
    };
    if try_tex_extension && !candidate.exists() && candidate.extension().is_none() {
        candidate.set_extension("tex");
    }
    let dep_path = candidate.canonicalize().unwrap_or_else(|_| candidate.clone());
    if let Some(root) = &options.source_root {
        crate::cli::check_include_source_root(
            &candidate,
            root,
            &options.include_outside_srcroot_patterns,
        )
        .map_err(|_| format!("path {rel_input:?} escapes source root"))?;
    }
    Ok((candidate, dep_path))
}

fn record_tex_dependency(deps: &mut Vec<TexIncludedFile>, path: PathBuf, is_literal: bool) {
    let entry = TexIncludedFile { path, is_literal };
    if !deps.contains(&entry) {
        deps.push(entry);
    }
}

fn yaml_scalar_string(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        serde_yaml::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn apply_tex_frontmatter_metadata(
    front_matter: Option<&serde_yaml::Value>,
    metadata: &mut LatexMetadata,
) {
    let Some(serde_yaml::Value::Mapping(map)) = front_matter else {
        return;
    };
    if metadata.title.is_none()
        && let Some(val) = map.get(serde_yaml::Value::String("title".into()))
        && let Some(s) = yaml_scalar_string(val)
    {
        metadata.title = Some(s);
    }
    if metadata.author.is_none()
        && let Some(val) = map.get(serde_yaml::Value::String("author".into()))
    {
        if let Some(s) = yaml_scalar_string(val) {
            metadata.author = Some(s);
        } else if let Some(seq) = val.as_sequence() {
            let authors: Vec<String> = seq.iter().filter_map(yaml_scalar_string).collect();
            if !authors.is_empty() {
                metadata.author = Some(authors.join(", "));
            }
        }
    }
    if metadata.date.is_none()
        && let Some(val) = map.get(serde_yaml::Value::String("date".into()))
        && let Some(s) = yaml_scalar_string(val)
    {
        metadata.date = Some(s);
    }
}

fn parse_tex_toctree_env(
    optional_arg: Option<&str>,
    body: &str,
) -> (Option<String>, i32, bool, Vec<String>) {
    let mut caption: Option<String> = None;
    let mut maxdepth: i32 = 0;
    let mut hidden = false;
    let mut entries = Vec::new();

    if let Some(opts) = optional_arg {
        for raw_part in opts.split(',') {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            if part == "hidden" {
                hidden = true;
            } else if let Some((k, v)) = part.split_once('=') {
                let key = k.trim();
                let val = v.trim().trim_matches('"').trim_matches('\'');
                match key {
                    "maxdepth" => maxdepth = val.parse().unwrap_or(0),
                    "caption" if !val.is_empty() => caption = Some(val.to_string()),
                    "hidden" => hidden = matches!(val, "true" | "1" | "yes"),
                    _ => {}
                }
            }
        }
    }

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(':')
            && let Some((key, val)) = rest.split_once(':')
        {
            match key.trim() {
                "maxdepth" => maxdepth = val.trim().parse().unwrap_or(0),
                "caption" => {
                    let cap = val.trim();
                    if !cap.is_empty() {
                        caption = Some(cap.to_string());
                    }
                }
                "hidden" => hidden = true,
                _ => {}
            }
            continue;
        }
        let target = trimmed
            .strip_suffix('>')
            .and_then(|s| s.rsplit_once(" <").map(|(_, t)| t))
            .unwrap_or(trimmed);
        let normalized = [".ipynb", ".rst", ".md", ".txt", ".tex", ".latex"]
            .iter()
            .find_map(|sfx| target.strip_suffix(sfx))
            .unwrap_or(target);
        if !normalized.is_empty() {
            entries.push(normalized.to_string());
        }
    }

    (caption, maxdepth, hidden, entries)
}

fn parse_tex_str_into(
    source: &str,
    base_dir: &Path,
    visited: &mut BTreeSet<PathBuf>,
    current_stack: &mut Vec<LatexSectionNode>,
    ast: &mut LatexDocumentAst,
    deps: &mut Vec<TexIncludedFile>,
    options: &crate::cli::ParserOptions,
) -> Result<(), std::io::Error> {
    let split = split_tex_frontmatter(source);
    apply_tex_frontmatter_metadata(split.front_matter.as_ref(), &mut ast.metadata);
    let mut prose_buf = Vec::new();
    let lines: Vec<&str> = split.body.lines().collect();
    let mut idx = 0usize;

    let flush_prose = |buf: &mut Vec<String>,
                       stack: &mut Vec<LatexSectionNode>,
                       preamble: &mut Vec<LatexItem>| {
        let joined = buf.join("\n").trim().to_string();
        buf.clear();
        if joined.is_empty() {
            return;
        }
        let item = LatexItem::Prose(joined);
        if let Some(top) = stack.last_mut() {
            top.items.push(item);
        } else {
            preamble.push(item);
        }
    };

    let push_item =
        |item: LatexItem, stack: &mut Vec<LatexSectionNode>, preamble: &mut Vec<LatexItem>| {
            if let Some(top) = stack.last_mut() {
                top.items.push(item);
            } else {
                preamble.push(item);
            }
        };

    while idx < lines.len() {
        let raw_line = lines[idx];
        let trimmed = raw_line.trim();
        if trimmed.starts_with('%') {
            idx += 1;
            continue;
        }

        if let Some((env_name, optional_arg, inline_rest)) = parse_begin_env(trimmed) {
            flush_prose(&mut prose_buf, current_stack, &mut ast.preamble_items);
            let end_marker = format!("\\end{{{env_name}}}");
            let mut body_lines = Vec::new();
            let mut env_label = None;
            if let Some(before_end) = inline_rest.strip_suffix(&end_marker) {
                let inner = before_end.trim();
                if let Some(lbl) = extract_brace_arg(inner, "\\label") {
                    env_label = Some(lbl);
                } else if !inner.is_empty() {
                    body_lines.push(inner.to_string());
                }
            } else {
                if !inline_rest.is_empty() {
                    if let Some(lbl) = extract_brace_arg(inline_rest, "\\label") {
                        env_label = Some(lbl);
                    } else {
                        body_lines.push(inline_rest.to_string());
                    }
                }
                idx += 1;
                while idx < lines.len() {
                    let cur = lines[idx];
                    let cur_trimmed = cur.trim();
                    if cur_trimmed == end_marker || cur_trimmed.ends_with(&end_marker) {
                        let tail = cur_trimmed
                            .strip_suffix(&end_marker)
                            .unwrap_or_default()
                            .trim();
                        if !tail.is_empty() {
                            body_lines.push(tail.to_string());
                        }
                        break;
                    }
                    if let Some(lbl) = extract_brace_arg(cur_trimmed, "\\label") {
                        env_label = Some(lbl);
                    } else if !cur_trimmed.starts_with('%') {
                        body_lines.push(strip_inline_tex_comment(cur).to_string());
                    }
                    idx += 1;
                }
            }
            push_item(
                LatexItem::Environment {
                    name: env_name,
                    optional_arg,
                    label: env_label,
                    body: body_lines.join("\n").trim().to_string(),
                },
                current_stack,
                &mut ast.preamble_items,
            );
            idx += 1;
            continue;
        }

        if let Some((level, title)) = parse_section_heading(trimmed) {
            flush_prose(&mut prose_buf, current_stack, &mut ast.preamble_items);
            pop_to_level(level, current_stack, &mut ast.sections);
            current_stack.push(LatexSectionNode {
                level,
                title,
                label: None,
                items: Vec::new(),
                children: Vec::new(),
            });
            idx += 1;
            continue;
        }

        if let Some((cmd, args)) = parse_macro_command(trimmed) {
            match cmd.as_str() {
                "title" => {
                    if let Some(val) = args.first() {
                        ast.metadata.title = Some(val.clone());
                    }
                }
                "author" => {
                    if let Some(val) = args.first() {
                        ast.metadata.author = Some(val.clone());
                    }
                }
                "date" => {
                    if let Some(val) = args.first() {
                        ast.metadata.date = Some(val.clone());
                    }
                }
                "input" | "include" => {
                    if let Some(rel_input) = args.first().map(|s| s.trim()).filter(|s| !s.is_empty())
                    {
                        flush_prose(&mut prose_buf, current_stack, &mut ast.preamble_items);
                        if !options.file_insertion_enabled {
                            push_item(
                                LatexItem::Command {
                                    name: "__tex_warning".to_string(),
                                    args: vec![format!("\\{cmd} file insertion disabled.")],
                                },
                                current_stack,
                                &mut ast.preamble_items,
                            );
                        } else {
                            match resolve_tex_candidate(base_dir, rel_input, true, options) {
                                Ok((candidate, dep_path)) => {
                                    record_tex_dependency(deps, dep_path, false);
                                    if candidate.is_file() {
                                        parse_tex_file_into(
                                            &candidate,
                                            visited,
                                            current_stack,
                                            ast,
                                            deps,
                                            options,
                                        )?;
                                    }
                                }
                                Err(msg) => {
                                    push_item(
                                        LatexItem::Command {
                                            name: "__tex_warning".to_string(),
                                            args: vec![format!("\\{cmd}: {msg}")],
                                        },
                                        current_stack,
                                        &mut ast.preamble_items,
                                    );
                                }
                            }
                        }
                    }
                }
                "lstinputlisting" | "VerbatimInput" | "verbatiminput" => {
                    if let Some(rel_input) = args.first().map(|s| s.trim()).filter(|s| !s.is_empty())
                    {
                        flush_prose(&mut prose_buf, current_stack, &mut ast.preamble_items);
                        if !options.file_insertion_enabled {
                            push_item(
                                LatexItem::Command {
                                    name: "__tex_warning".to_string(),
                                    args: vec![format!("\\{cmd} file insertion disabled.")],
                                },
                                current_stack,
                                &mut ast.preamble_items,
                            );
                        } else {
                            match resolve_tex_candidate(base_dir, rel_input, false, options) {
                                Ok((candidate, dep_path)) => {
                                    record_tex_dependency(deps, dep_path, true);
                                    if let Ok(contents) = fs::read_to_string(&candidate) {
                                        push_item(
                                            LatexItem::Environment {
                                                name: "verbatim".to_string(),
                                                optional_arg: None,
                                                label: None,
                                                body: contents,
                                            },
                                            current_stack,
                                            &mut ast.preamble_items,
                                        );
                                    } else {
                                        push_item(
                                            LatexItem::Command { name: cmd, args },
                                            current_stack,
                                            &mut ast.preamble_items,
                                        );
                                    }
                                }
                                Err(msg) => {
                                    push_item(
                                        LatexItem::Command {
                                            name: "__tex_warning".to_string(),
                                            args: vec![format!("\\{cmd}: {msg}")],
                                        },
                                        current_stack,
                                        &mut ast.preamble_items,
                                    );
                                }
                            }
                        }
                    }
                }
                "label" => {
                    if let Some(lbl) = args.first() {
                        if let Some(sec) = current_stack.last_mut()
                            && sec.label.is_none()
                            && sec.items.is_empty()
                            && prose_buf.is_empty()
                        {
                            sec.label = Some(lbl.clone());
                        } else {
                            flush_prose(
                                &mut prose_buf,
                                current_stack,
                                &mut ast.preamble_items,
                            );
                            push_item(
                                LatexItem::Command {
                                    name: cmd,
                                    args,
                                },
                                current_stack,
                                &mut ast.preamble_items,
                            );
                        }
                    }
                }
                _ => {
                    flush_prose(&mut prose_buf, current_stack, &mut ast.preamble_items);
                    ast.metadata.commands.push((cmd.clone(), args.clone()));
                    push_item(
                        LatexItem::Command { name: cmd, args },
                        current_stack,
                        &mut ast.preamble_items,
                    );
                }
            }
            idx += 1;
            continue;
        }

        if trimmed.is_empty() {
            flush_prose(&mut prose_buf, current_stack, &mut ast.preamble_items);
        } else {
            prose_buf.push(strip_inline_tex_comment(raw_line).to_string());
        }
        idx += 1;
    }

    flush_prose(&mut prose_buf, current_stack, &mut ast.preamble_items);
    Ok(())
}

fn parse_section_heading(line: &str) -> Option<(u8, String)> {
    for (cmd, level) in [
        ("\\chapter", 1u8),
        ("\\section", 2),
        ("\\subsection", 3),
        ("\\subsubsection", 4),
    ] {
        if let Some(title) = extract_brace_arg(line, cmd) {
            return Some((level, title));
        }
    }
    None
}

fn parse_begin_env(line: &str) -> Option<(String, Option<String>, &str)> {
    let rest = line.strip_prefix("\\begin{")?;
    let close = rest.find('}')?;
    let env_name = rest[..close].trim().to_string();
    let mut after = rest[close + 1..].trim_start();
    let mut optional_arg = None;
    if after.starts_with('[') {
        // Parse optional `[title]` safely: handle `[0, 1)` half-open intervals
        // without swallowing subsequent sections if unclosed on the same line.
        if let Some(opt_end) = find_optional_arg_end(after) {
            optional_arg = Some(after[1..opt_end].to_string());
            after = after[opt_end + 1..].trim_start();
        }
    }
    Some((env_name, optional_arg, after))
}

fn find_optional_arg_end(slice: &str) -> Option<usize> {
    let bytes = slice.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut brace_depth = 0usize;
    let mut last_rbracket = None;
    for (idx, &b) in bytes.iter().enumerate().skip(1) {
        match b {
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b']' if brace_depth == 0 => {
                last_rbracket = Some(idx);
            }
            _ => {}
        }
    }
    last_rbracket
}

fn parse_macro_command(line: &str) -> Option<(String, Vec<String>)> {
    let rest = line.strip_prefix('\\')?;
    let name_end = rest
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(rest.len());
    if name_end == 0 {
        return None;
    }
    let cmd = rest[..name_end].to_string();
    let mut tail = rest[name_end..].trim_start();
    if tail.starts_with('[') {
        let opt_end = find_optional_arg_end(tail)?;
        tail = tail[opt_end + 1..].trim_start();
    }
    if !tail.starts_with('{') {
        return None;
    }
    let mut args = Vec::new();
    while let Some(after_open) = tail.strip_prefix('{') {
        let mut depth = 1usize;
        let mut end = None;
        for (idx, ch) in after_open.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(idx);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        args.push(after_open[..end].to_string());
        tail = after_open[end + 1..].trim_start();
    }
    // Only treat the line as a standalone macro command when nothing trailing remains
    // (aside from an optional trailing `%` comment).
    if tail.is_empty() || tail.starts_with('%') {
        Some((cmd, args))
    } else {
        None
    }
}

fn extract_brace_arg(line: &str, command: &str) -> Option<String> {
    let rest = line.strip_prefix(command)?;
    let rest = rest.strip_prefix('*').unwrap_or(rest).trim_start();
    let after_open = rest.strip_prefix('{')?;
    let mut depth = 1usize;
    for (idx, ch) in after_open.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(after_open[..idx].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_inline_tex_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'%' {
            return line[..i].trim_end();
        }
        i += 1;
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tex_sections_environments_and_custom_macros_without_catcode_hazards() {
        let src = r#"
\title{Signals Blueprint}
\author{Test Author}
\home{https://example.org}
\graphcolor{can_state}{blue}{Blue}

\chapter{Core Theory}
\label{chap:core}

Intro prose with 50% and $876k/yr and A & B.

\section{Orbits}
\begin{definition}[Half-open interval e ∈ [0, 1)]
\label{def:orbit}
For $e \in [0, 1)$, the orbit is elliptical.
\end{definition}

\inputleanmodule{Signals.Orbit}
"#;
        let ast = parse_tex_str(src, Path::new(".")).unwrap();
        assert_eq!(ast.metadata.title.as_deref(), Some("Signals Blueprint"));
        assert_eq!(ast.metadata.author.as_deref(), Some("Test Author"));
        assert_eq!(ast.sections.len(), 1);
        assert_eq!(ast.sections[0].label.as_deref(), Some("chap:core"));
        assert_eq!(ast.sections[0].children.len(), 1);
        assert!(matches!(
            &ast.sections[0].children[0].items[0],
            LatexItem::Environment {
                name,
                optional_arg: Some(opt),
                label: Some(lbl),
                ..
            } if name == "definition" && opt == "Half-open interval e ∈ [0, 1)" && lbl == "def:orbit"
        ));

        let tree = parse_tex_to_doctree(src, "content.tex");
        let html = crate::html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );
        assert!(html.contains("Core Theory"), "{html}");
        assert!(html.contains("Orbits"), "{html}");
        assert!(html.contains("Half-open interval e ∈ [0, 1)"), "{html}");
    }

    #[test]
    fn latex_ast_covers_all_directives_environments_inputs_and_edge_branches() {
        let tmp = std::env::temp_dir().join(format!("docutilsrs_tex_cov_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let main_tex = tmp.join("main.tex");
        let sub_tex = tmp.join("sub.tex");
        // Cyclic `\input{main}` tests cycle guard.
        std::fs::write(
            &sub_tex,
            "\\input{main}\n\\section*{Nested Star}\nSub prose with 50\\% valid percent % hidden\n",
        )
        .unwrap();
        std::fs::write(
            &main_tex,
            r#"% leading comment
\title{Full {Nested} Title}
\author{Author}
\date{2026-12-09}
Preamble paragraph.
\label{lbl:preamble}
\begin{verbatim}
code line
\end{verbatim}
\begin{note}\label{lbl:inline}
inline start
body % comment
tail\end{note}
\begin{remark}single line\end{remark}
\begin{remark}\label{lbl:single}\end{remark}
\begin{note}inline non-label start
\end{note}
\unknownMacro{arg1} % trailing comment
\unknownMacro{arg1} trailing text
\input{sub}
\chapter{Ch1}
\subsection{Sub1}
\section{Sib}
\unclosed{arg
"#,
        )
        .unwrap();

        let ast = parse_tex_file(&main_tex).unwrap();
        assert_eq!(ast.metadata.title.as_deref(), Some("Full {Nested} Title"));
        assert_eq!(ast.metadata.date.as_deref(), Some("2026-12-09"));
        assert_eq!(ast.input_files.len(), 2);

        let _ = parse_tex_to_doctree("Simple", "");
        let tree = crate::parse_document(
            &std::fs::read_to_string(&main_tex).unwrap(),
            main_tex.to_str().unwrap(),
            crate::DocumentFormat::from_path(&main_tex),
        );
        let xml = crate::pseudo_xml(&tree);
        assert!(xml.contains("code line"), "{xml}");
        assert!(xml.contains("lbl-preamble"), "{xml}");
        assert!(xml.contains("Ch1"), "{xml}");
        assert!(xml.contains("Sib"), "{xml}");

        assert_eq!(
            crate::DocumentFormat::from_path(Path::new("a.latex")),
            crate::DocumentFormat::Tex
        );
        assert_eq!(
            crate::DocumentFormat::from_path(Path::new("a.rst")),
            crate::DocumentFormat::Rst
        );
        assert!(parse_tex_file(&tmp.join("missing.tex")).is_err());

        // Exercise extract_brace_arg / find_optional_arg_end edge cases.
        assert_eq!(find_optional_arg_end("not-bracket"), None);
        assert_eq!(find_optional_arg_end("[{a}]"), Some(4));
        assert_eq!(parse_macro_command("not_macro"), None);
        assert_eq!(parse_macro_command("\\"), None);
        assert_eq!(parse_macro_command("\\foo"), None);
        assert_eq!(parse_macro_command("\\foo[unclosed"), None);
        assert_eq!(parse_macro_command("\\foo{unclosed"), None);
        assert_eq!(extract_brace_arg("\\cmd{a}", "\\other"), None);
        assert_eq!(extract_brace_arg("\\cmd{unclosed", "\\cmd"), None);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parse_tex_to_doctree_records_input_include_and_literal_listing_dependencies() {
        let tmp = std::env::temp_dir().join(format!("docutilsrs_tex_deps_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let part_tex = tmp.join("part.tex");
        let chap_tex = tmp.join("chap.tex");
        let code_rs = tmp.join("sample.rs");
        let verb_txt = tmp.join("verbatim.txt");
        let main_tex = tmp.join("main.tex");

        std::fs::write(&part_tex, "\\section{Part}\nFrom input.\n").unwrap();
        std::fs::write(&chap_tex, "\\section{Chapter}\nFrom include.\n").unwrap();
        std::fs::write(&code_rs, "fn demo() {}\n").unwrap();
        std::fs::write(&verb_txt, "verbatim text\n").unwrap();
        let main_src = concat!(
            "\\input{part}\n",
            "\\include{chap}\n",
            "\\lstinputlisting[language=Rust]{sample.rs}\n",
            "\\VerbatimInput{verbatim.txt}\n",
        );
        std::fs::write(&main_tex, main_src).unwrap();

        let (tree, deps) =
            parse_tex_to_doctree_with_dependencies(main_src, main_tex.to_str().unwrap());
        let xml = crate::pseudo_xml(&tree);
        assert!(xml.contains("From input."), "{xml}");
        assert!(xml.contains("From include."), "{xml}");
        assert!(xml.contains("fn demo() {}"), "{xml}");
        assert!(xml.contains("verbatim text"), "{xml}");
        assert_eq!(
            deps,
            vec![
                TexIncludedFile {
                    path: part_tex.canonicalize().unwrap(),
                    is_literal: false,
                },
                TexIncludedFile {
                    path: chap_tex.canonicalize().unwrap(),
                    is_literal: false,
                },
                TexIncludedFile {
                    path: code_rs.canonicalize().unwrap(),
                    is_literal: true,
                },
                TexIncludedFile {
                    path: verb_txt.canonicalize().unwrap(),
                    is_literal: true,
                },
            ]
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn split_tex_frontmatter_and_toctree_env_support_plain_and_commented_yaml() {
        let plain = "---\ntitle: Plain Title\nauthor:\n  - Alice\n  - Bob\ndate: 2026-12-11\n---\n\\section{Body}\n";
        let split_plain = split_tex_frontmatter(plain);
        assert!(split_plain.front_matter.is_some());
        assert_eq!(split_plain.body, "\\section{Body}\n");
        let ast_plain = parse_tex_str(plain, Path::new(".")).unwrap();
        assert_eq!(ast_plain.metadata.title.as_deref(), Some("Plain Title"));
        assert_eq!(ast_plain.metadata.author.as_deref(), Some("Alice, Bob"));
        assert_eq!(ast_plain.metadata.date.as_deref(), Some("2026-12-11"));

        let commented = concat!(
            "% ---\n",
            "% title: Commented Title\n",
            "% author: Carol\n",
            "% date: 2026-12-11\n",
            "% ...\n",
            "\\begin{toctree}[maxdepth=2, caption=Chapters]\n",
            "intro\n",
            "Custom <chapters/proofs.tex>\n",
            "\\end{toctree}\n",
            "\\begin{toctree}\n",
            ":hidden:\n",
            "appendix.latex\n",
            "\\end{toctree}\n",
        );
        let split_commented = split_tex_frontmatter(commented);
        assert!(split_commented.front_matter.is_some());
        let tree = parse_tex_to_doctree(commented, "index.tex");
        assert!(matches!(
            &tree.node(tree.root()).kind,
            NodeKind::Document { title, .. } if title == "Commented Title"
        ));
        let toctrees: Vec<_> = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Toctree {
                    caption,
                    maxdepth,
                    hidden,
                    entries,
                } => Some((caption.clone(), *maxdepth, *hidden, entries.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            toctrees,
            vec![
                (
                    Some("Chapters".to_string()),
                    2,
                    false,
                    vec!["intro".to_string(), "chapters/proofs".to_string()],
                ),
                (None, 0, true, vec!["appendix".to_string()]),
            ]
        );

        let unterminated = "% ---\n% title: Broken\n\\section{Still body}\n";
        assert!(split_tex_frontmatter(unterminated).front_matter.is_none());
        assert_eq!(split_tex_frontmatter(unterminated).body, unterminated);
    }

    #[test]
    fn tex_parser_enforces_file_insertion_disabled_and_source_root() {
        let tmp = std::env::temp_dir().join(format!("docutilsrs_tex_sec_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = tmp.join("docs");
        let outside = tmp.join("secret.txt");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&outside, "TOP_SECRET_VALUE\n").unwrap();
        let inside_tex = root.join("child.tex");
        std::fs::write(&inside_tex, "Inside child.\n").unwrap();
        let main_tex = root.join("main.tex");
        let src = "\\input{child}\n\\lstinputlisting{../secret.txt}\n\\VerbatimInput{../secret.txt}\n";
        std::fs::write(&main_tex, src).unwrap();

        let disabled_opts = crate::cli::ParserOptions {
            file_insertion_enabled: false,
            ..Default::default()
        };
        let (disabled_tree, disabled_deps) = parse_tex_to_doctree_with_dependencies_and_options(
            src,
            main_tex.to_str().unwrap(),
            &disabled_opts,
        );
        let disabled_xml = crate::pseudo_xml(&disabled_tree);
        assert!(!disabled_xml.contains("Inside child."), "{disabled_xml}");
        assert!(!disabled_xml.contains("TOP_SECRET_VALUE"), "{disabled_xml}");
        assert!(
            disabled_xml.contains("file insertion disabled"),
            "{disabled_xml}"
        );
        assert!(disabled_deps.is_empty());

        let confined_opts = crate::cli::ParserOptions {
            file_insertion_enabled: true,
            source_root: Some(root.clone()),
            ..Default::default()
        };
        let (confined_tree, confined_deps) = parse_tex_to_doctree_with_dependencies_and_options(
            src,
            main_tex.to_str().unwrap(),
            &confined_opts,
        );
        let confined_xml = crate::pseudo_xml(&confined_tree);
        assert!(confined_xml.contains("Inside child."), "{confined_xml}");
        assert!(!confined_xml.contains("TOP_SECRET_VALUE"), "{confined_xml}");
        assert!(confined_xml.contains("escapes source root"), "{confined_xml}");
        assert_eq!(confined_deps.len(), 1);

        let allowed_readme = tmp.join("README.tex");
        std::fs::write(&allowed_readme, "Allowed TeX README.\n").unwrap();
        let allow_opts = crate::cli::ParserOptions {
            file_insertion_enabled: true,
            source_root: Some(root.clone()),
            include_outside_srcroot_patterns: vec!["../README.tex".to_string()],
            ..Default::default()
        };
        let (allow_tree, allow_deps) = parse_tex_to_doctree_with_dependencies_and_options(
            "\\input{../README.tex}\n\\lstinputlisting{../secret.txt}\n",
            main_tex.to_str().unwrap(),
            &allow_opts,
        );
        let allow_xml = crate::pseudo_xml(&allow_tree);
        assert!(allow_xml.contains("Allowed TeX README."), "{allow_xml}");
        assert!(!allow_xml.contains("TOP_SECRET_VALUE"), "{allow_xml}");
        assert!(allow_xml.contains("escapes source root"), "{allow_xml}");
        assert_eq!(allow_deps.len(), 1);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
