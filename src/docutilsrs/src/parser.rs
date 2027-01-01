//! rST parser slice covering phase 1 + phase 2.
//!
//! See `docs/compat.md` for the supported feature matrix and accepted
//! deviations. Code directives use the optional `pygmentsrs` tokenizer when
//! syntax-highlighting support is enabled, with a plain literal fallback.

#![allow(
    clippy::needless_range_loop,
    clippy::collapsible_if,
    clippy::enum_variant_names,
    clippy::type_complexity,
    dead_code
)]

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::doctree::{Doctree, NodeAttributeValue, NodeId, NodeKind};

pub fn parse_rst(source: &str) -> Doctree {
    parse_rst_with_source(source, "<string>")
}

pub fn parse_rst_with_source(source: &str, source_path: &str) -> Doctree {
    parse_rst_with_options(source, source_path, TitlePromotion::Promote)
}

/// Controls whether a lone top-level section's title is promoted into
/// `Document.title` (and its children hoisted up a level), for use with
/// [`parse_rst_with_options`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitlePromotion {
    /// Promote a lone top-level section into `Document.title`: plain
    /// docutils' standalone-reader default, and what [`parse_rst_with_source`]
    /// uses.
    Promote,
    /// Never promote. Real Sphinx builds its docutils `document.settings`
    /// with `doctitle_xform = False` and `sectsubtitle_xform = False`
    /// (`sphinx/environment/__init__.py`'s `default_settings`), so every
    /// heading — including a document's sole top-level one — stays a real
    /// `Section` node with its own `Title` child. Builders that need
    /// byte-accurate parity with real `sphinx-build` output (text, XML,
    /// pseudo-XML, LaTeX, manpage, gettext, ...) should use this.
    Preserve,
}

/// Like [`parse_rst_with_source`], but with explicit control over title
/// promotion via [`TitlePromotion`].
pub fn parse_rst_with_options(
    source: &str,
    source_path: &str,
    title_promotion: TitlePromotion,
) -> Doctree {
    parse_rst_with_options_and_docutils_links(source, source_path, title_promotion, true)
}

/// Parse rST with explicit title-promotion and Docutils-link settings.
pub fn parse_rst_with_options_and_docutils_links(
    source: &str,
    source_path: &str,
    title_promotion: TitlePromotion,
    show_docutils_links: bool,
) -> Doctree {
    parse_rst_impl(
        source,
        source_path,
        title_promotion == TitlePromotion::Promote,
        show_docutils_links,
        false,
        &crate::cli::ParserOptions::default(),
    )
}

/// Parse rST using Sphinx's anonymous-target ID allocation behavior.
pub fn parse_rst_for_sphinx(
    source: &str,
    source_path: &str,
    title_promotion: TitlePromotion,
    show_docutils_links: bool,
) -> Doctree {
    parse_rst_for_sphinx_with_options(
        source,
        source_path,
        title_promotion,
        show_docutils_links,
        &crate::cli::ParserOptions::default(),
    )
}

/// Parse rST using Sphinx's anonymous-target ID allocation behavior and
/// explicit [`crate::cli::ParserOptions`].
pub fn parse_rst_for_sphinx_with_options(
    source: &str,
    source_path: &str,
    title_promotion: TitlePromotion,
    show_docutils_links: bool,
    options: &crate::cli::ParserOptions,
) -> Doctree {
    parse_rst_impl(
        source,
        source_path,
        title_promotion == TitlePromotion::Promote,
        show_docutils_links,
        true,
        options,
    )
}

/// Parse rST enforcing [`crate::cli::ParserOptions`].
pub fn parse_rst_with_security_options(
    source: &str,
    source_path: &str,
    title_promotion: TitlePromotion,
    show_docutils_links: bool,
    sphinx_compat: bool,
    options: &crate::cli::ParserOptions,
) -> Doctree {
    parse_rst_impl(
        source,
        source_path,
        title_promotion == TitlePromotion::Promote,
        show_docutils_links,
        sphinx_compat,
        options,
    )
}

/// Parse rST enforcing flags from [`crate::cli::CommonOptions`].
pub fn parse_rst_with_common_options(
    source: &str,
    source_path: &str,
    title_promotion: TitlePromotion,
    show_docutils_links: bool,
    common: &crate::cli::CommonOptions,
) -> Doctree {
    let options = common.parser_options();
    parse_rst_impl(
        source,
        source_path,
        title_promotion == TitlePromotion::Promote,
        show_docutils_links,
        false,
        &options,
    )
}

fn parse_rst_impl(
    source: &str,
    source_path: &str,
    promote_title: bool,
    show_docutils_links: bool,
    sphinx_compat: bool,
    security: &crate::cli::ParserOptions,
) -> Doctree {
    let _role_lock = crate::roles::lock_global();
    let mut tree = Doctree::new_document(source_path);
    let document = tree.root();
    let expanded_source = expand_tabs(source);

    // Pre-scan for substitution definitions so inline substitution
    // references can be expanded during inline parsing.
    let mut subs: HashMap<String, String> = HashMap::new();
    let lines: Vec<&str> = expanded_source.lines().collect();
    collect_substitutions(&lines, &mut subs);

    let base_dir = std::path::Path::new(source_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let block_opts = BlockParseOpts {
        security,
        base_dir: &base_dir,
        include_depth: 0,
    };
    let blocks = parse_blocks_with_opts(&lines, 0, 1, block_opts);
    let mut ctx = ParseCtx {
        subs,
        anon_target_count: 0,
        anon_target_uris: Vec::new(),
        footnote_count: 0,
        citation_count: 0,
        current_program: None,
        current_line: 0,
        show_docutils_links,
        sphinx_compat,
        unknown_cite_roles_are_errors: sphinx_compat,
        unknown_roles: Vec::new(),
        inline_ref_sites: Vec::new(),
        security: security.clone(),
        base_dir,
    };
    for block in blocks {
        emit_block(&mut tree, document, &mut ctx, block);
    }

    normalize_target_placement(&mut tree);
    assign_generated_ids(&mut tree, sphinx_compat);
    resolve_references(&mut tree, &ctx);
    if promote_title {
        promote_document_title(&mut tree);
        promote_docinfo(&mut tree);
    }
    emit_unresolved_system_messages(&mut tree, &ctx);
    crate::plugins::apply_transforms(&mut tree);
    // Restore the "default" default role after parsing a document, as
    // `docutils.parsers.rst.Parser.parse` does.
    crate::roles::restore_default_role();
    tree
}

fn expand_tabs(source: &str) -> Cow<'_, str> {
    if !source.contains('\t') {
        return Cow::Borrowed(source);
    }

    let mut expanded = String::with_capacity(source.len());
    let mut column = 0usize;
    for character in source.chars() {
        match character {
            '\t' => {
                let spaces = 8 - column % 8;
                for _ in 0..spaces {
                    expanded.push(' ');
                }
                column += spaces;
            }
            '\n' => {
                expanded.push(character);
                column = 0;
            }
            _ => {
                expanded.push(character);
                column += 1;
            }
        }
    }
    Cow::Owned(expanded)
}

fn normalize_target_placement(tree: &mut Doctree) {
    fn visit(tree: &mut Doctree, parent: NodeId) {
        let children = tree.node(parent).children.clone();
        for child in children {
            visit(tree, child);
        }

        let mut index = 0;
        while index + 1 < tree.node(parent).children.len() {
            let first = tree.node(parent).children[index];
            let second = tree.node(parent).children[index + 1];
            if !matches!(tree.node(first).kind, NodeKind::Section { .. })
                || !matches!(tree.node(second).kind, NodeKind::Section { .. })
            {
                index += 1;
                continue;
            }
            let mut moved = Vec::new();
            while let Some(&child) = tree.node(first).children.last() {
                if matches!(&tree.node(child).kind, NodeKind::Target { refuri, .. } if refuri.is_empty())
                {
                    moved.push(tree.node_mut(first).children.pop().unwrap());
                } else {
                    break;
                }
            }
            if moved.is_empty() {
                index += 1;
                continue;
            }
            moved.reverse();
            tree.node_mut(parent)
                .children
                .splice(index + 1..index + 1, moved);
            index += 1;
        }

        let mut index = 0;
        while index + 1 < tree.node(parent).children.len() {
            let target = tree.node(parent).children[index];
            let section = tree.node(parent).children[index + 1];
            let target_refuri = match &tree.node(target).kind {
                NodeKind::Target { refuri, .. } => refuri.clone(),
                _ => {
                    index += 1;
                    continue;
                }
            };
            if target_refuri.is_empty() {
                tree.node_mut(parent).children.remove(index);
                tree.node_mut(section).children.insert(0, target);
            } else {
                index += 1;
            }
        }
    }

    visit(tree, tree.root());
}

fn assign_generated_ids(tree: &mut Doctree, sphinx_compat: bool) {
    let mut targets_to_reidentify = HashSet::new();
    fn find_duplicate_targets(tree: &Doctree, parent: NodeId, targets: &mut HashSet<NodeId>) {
        let children = tree.node(parent).children.clone();
        let containing_section_id = match &tree.node(parent).kind {
            NodeKind::Section { ids, .. } => Some(ids.as_str()),
            _ => None,
        };
        for window in children.windows(2) {
            let (target_id, target_refuri) = match &tree.node(window[0]).kind {
                NodeKind::Target { ids, refuri, .. } => (ids.as_str(), refuri.as_str()),
                _ => continue,
            };
            let section_id = match &tree.node(window[1]).kind {
                NodeKind::Section { ids, .. } => ids.as_str(),
                _ => continue,
            };
            if target_refuri.is_empty() && !target_id.is_empty() && target_id == section_id {
                targets.insert(window[0]);
            }
        }
        if let Some(section_id) = containing_section_id
            && let Some(&target) = children.first()
            && let NodeKind::Target { ids, refuri, .. } = &tree.node(target).kind
            && refuri.is_empty()
            && !ids.is_empty()
            && ids == section_id
        {
            targets.insert(target);
        }
        for child in children {
            find_duplicate_targets(tree, child, targets);
        }
    }

    find_duplicate_targets(tree, tree.root(), &mut targets_to_reidentify);

    let mut reserved = HashSet::new();
    let mut ids_claimed_by_targets = HashSet::new();
    fn reserve_existing_ids(
        tree: &Doctree,
        parent: NodeId,
        reserved: &mut HashSet<String>,
        ids_claimed_by_targets: &mut HashSet<String>,
        targets_to_reidentify: &HashSet<NodeId>,
        sphinx_compat: bool,
    ) {
        match &tree.node(parent).kind {
            NodeKind::Section { ids, .. } if !ids.is_empty() => {
                reserved.insert(ids.clone());
            }
            NodeKind::Footnote { ids, .. } if sphinx_compat && !ids.is_empty() => {
                reserved.insert(ids.clone());
            }
            NodeKind::Target {
                anonymous: true, ..
            } if sphinx_compat => {}
            NodeKind::Target {
                ids,
                anonymous: false,
                ..
            }
            | NodeKind::ObjectDescription { ids, .. }
                if !ids.is_empty() =>
            {
                reserved.insert(ids.clone());
                if !targets_to_reidentify.contains(&parent) {
                    ids_claimed_by_targets.insert(ids.clone());
                }
            }
            NodeKind::Target { ids, .. } if !ids.is_empty() => {
                reserved.insert(ids.clone());
            }
            NodeKind::Figure { ids, .. } if !ids.is_empty() => {
                reserved.insert(ids.clone());
            }
            NodeKind::LiteralBlock { ids: Some(ids), .. } if !ids.is_empty() => {
                reserved.insert(ids.clone());
            }
            NodeKind::FootnoteReference { ids, .. } | NodeKind::CitationReference { ids, .. }
                if !ids.is_empty() =>
            {
                reserved.insert(ids.clone());
            }
            _ => {}
        }
        for &child in &tree.node(parent).children {
            reserve_existing_ids(
                tree,
                child,
                reserved,
                ids_claimed_by_targets,
                targets_to_reidentify,
                sphinx_compat,
            );
        }
    }

    reserve_existing_ids(
        tree,
        tree.root(),
        &mut reserved,
        &mut ids_claimed_by_targets,
        &targets_to_reidentify,
        sphinx_compat,
    );

    fn allocate_id(reserved: &mut HashSet<String>, next_id: &mut u32) -> String {
        loop {
            let candidate = format!("id{}", *next_id);
            *next_id += 1;
            if reserved.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    struct VisitState<'a> {
        reserved: &'a mut HashSet<String>,
        ids_claimed_by_targets: &'a HashSet<String>,
        targets_to_reidentify: &'a HashSet<NodeId>,
        seen_sections: HashSet<String>,
        seen_targets: HashSet<String>,
        next_id: &'a mut u32,
        sphinx_compat: bool,
    }

    fn visit(tree: &mut Doctree, parent: NodeId, state: &mut VisitState<'_>) {
        match tree.node(parent).kind.clone() {
            NodeKind::Target {
                anonymous: true, ..
            } if state.sphinx_compat => {
                let replacement = allocate_id(state.reserved, state.next_id);
                if let NodeKind::Target { ids, .. } = &mut tree.node_mut(parent).kind {
                    *ids = replacement;
                }
            }
            NodeKind::Target {
                ids,
                names,
                anonymous: false,
                ..
            } => {
                let duplicate = !ids.is_empty()
                    && !names.is_empty()
                    && !state.seen_targets.insert(names.clone())
                    && !ids.starts_with("module-");
                if duplicate || state.targets_to_reidentify.contains(&parent) {
                    let replacement = allocate_id(state.reserved, state.next_id);
                    if let NodeKind::Target { ids, .. } = &mut tree.node_mut(parent).kind {
                        *ids = replacement;
                    }
                }
            }
            NodeKind::Section { ids, names, .. } if !ids.is_empty() => {
                let duplicate = !state.seen_sections.insert(ids.clone());
                if duplicate || state.ids_claimed_by_targets.contains(&ids) {
                    let replacement = allocate_id(state.reserved, state.next_id);
                    let explicit_label = if state.sphinx_compat {
                        tree.node(parent)
                            .children
                            .first()
                            .copied()
                            .and_then(|target| match &tree.node(target).kind {
                                NodeKind::Target {
                                    ids,
                                    names,
                                    refuri,
                                    anonymous: false,
                                } if !ids.is_empty() && !names.is_empty() && refuri.is_empty() => {
                                    Some((target, ids.clone(), names.clone()))
                                }
                                _ => None,
                            })
                    } else {
                        None
                    };
                    if let Some((target, label_id, label_name)) = explicit_label {
                        if let NodeKind::Section {
                            ids,
                            names: section_name,
                            ..
                        } = &mut tree.node_mut(parent).kind
                        {
                            *ids = label_id;
                            *section_name = label_name.replace("\\ ", " ");
                        }
                        if let NodeKind::Target {
                            ids: target_id,
                            names: target_name,
                            ..
                        } = &mut tree.node_mut(target).kind
                        {
                            *target_id = replacement;
                            *target_name = names.split_whitespace().collect::<Vec<_>>().join("\\ ");
                        }
                    } else if let NodeKind::Section { ids, .. } = &mut tree.node_mut(parent).kind {
                        *ids = replacement;
                    }
                }
            }
            NodeKind::FootnoteReference { ids, .. } if ids.is_empty() => {
                let replacement = allocate_id(state.reserved, state.next_id);
                if let NodeKind::FootnoteReference { ids, .. } = &mut tree.node_mut(parent).kind {
                    *ids = replacement;
                }
            }
            NodeKind::CitationReference { ids, .. } if ids.is_empty() => {
                let replacement = allocate_id(state.reserved, state.next_id);
                if let NodeKind::CitationReference { ids, .. } = &mut tree.node_mut(parent).kind {
                    *ids = replacement;
                }
            }
            _ => {}
        }

        for child in tree.node(parent).children.clone() {
            visit(tree, child, state);
        }
    }

    fn visit_caption_ids(
        tree: &mut Doctree,
        parent: NodeId,
        reserved: &mut HashSet<String>,
        next_id: &mut u32,
    ) {
        match tree.node(parent).kind.clone() {
            NodeKind::Figure { ids, .. } if ids.is_empty() => {
                let replacement = allocate_id(reserved, next_id);
                if let NodeKind::Figure { ids, .. } = &mut tree.node_mut(parent).kind {
                    *ids = replacement;
                }
            }
            NodeKind::LiteralBlock { ids: Some(ids), .. } if ids.is_empty() => {
                let replacement = allocate_id(reserved, next_id);
                if let NodeKind::LiteralBlock { ids: Some(ids), .. } =
                    &mut tree.node_mut(parent).kind
                {
                    *ids = replacement;
                }
            }
            _ => {}
        }

        for child in tree.node(parent).children.clone() {
            visit_caption_ids(tree, child, reserved, next_id);
        }
    }

    fn visit_sphinx_footnote_ids(
        tree: &mut Doctree,
        parent: NodeId,
        reserved: &mut HashSet<String>,
        next_id: &mut u32,
    ) {
        let is_generated_footnote = matches!(
            &tree.node(parent).kind,
            NodeKind::Footnote { ids, .. } if ids.is_empty()
        );
        if is_generated_footnote {
            let replacement = allocate_id(reserved, next_id);
            if let NodeKind::Footnote { ids, .. } = &mut tree.node_mut(parent).kind {
                *ids = replacement;
            }
        }

        for child in tree.node(parent).children.clone() {
            visit_sphinx_footnote_ids(tree, child, reserved, next_id);
        }
    }

    let mut next_id = 1;
    {
        let mut state = VisitState {
            reserved: &mut reserved,
            ids_claimed_by_targets: &ids_claimed_by_targets,
            targets_to_reidentify: &targets_to_reidentify,
            seen_sections: HashSet::new(),
            seen_targets: HashSet::new(),
            next_id: &mut next_id,
            sphinx_compat,
        };
        visit(tree, tree.root(), &mut state);
    }
    visit_caption_ids(tree, tree.root(), &mut reserved, &mut next_id);
    if sphinx_compat {
        visit_sphinx_footnote_ids(tree, tree.root(), &mut reserved, &mut next_id);
    }
}

// ────────────────────────────────────────────────────────────────────────────
// Parser context shared across emit_block calls.
// ────────────────────────────────────────────────────────────────────────────

pub struct ParseCtx {
    pub(crate) subs: HashMap<String, String>,
    pub(crate) anon_target_count: u32,
    pub(crate) anon_target_uris: Vec<String>,
    pub(crate) footnote_count: u32,
    pub(crate) citation_count: u32,
    pub(crate) current_program: Option<String>,
    pub(crate) show_docutils_links: bool,
    pub(crate) sphinx_compat: bool,
    /// Source line of the paragraph currently being emitted, or 0 when
    /// unknown. Used to stamp `line=` on system messages for unresolved
    /// references discovered during inline parsing.
    pub(crate) current_line: u32,
    /// Sphinx treats an unregistered `:cite:` role as a docutils error,
    /// rather than preserving it as generic inline markup.
    pub(crate) unknown_cite_roles_are_errors: bool,
    pub(crate) unknown_roles: Vec<UnknownInterpretedRole>,
    /// `(reference_node_id, source_line, name)` for every inline
    /// `Reference` produced; consulted post-resolution to emit
    /// `<problematic>` placeholders and a `system-messages` section for
    /// unresolved targets.
    pub(crate) inline_ref_sites: Vec<(NodeId, u32, String)>,
    pub(crate) security: crate::cli::ParserOptions,
    pub(crate) base_dir: std::path::PathBuf,
}

#[derive(Clone, Copy)]
struct BlockParseOpts<'a> {
    security: &'a crate::cli::ParserOptions,
    base_dir: &'a std::path::Path,
    include_depth: usize,
}

pub(crate) struct UnknownInterpretedRole {
    line: u32,
    node_id: NodeId,
    name: String,
}

impl ParseCtx {
    fn next_anon_target(&mut self) -> u32 {
        self.anon_target_count += 1;
        self.anon_target_count
    }
}

// ────────────────────────────────────────────────────────────────────────────
// Block model
// ────────────────────────────────────────────────────────────────────────────

pub enum Block {
    /// `line` is the 1-based source line the paragraph starts on,
    /// or 0 when unknown (e.g. for content re-parsed from a nested
    /// context).
    Paragraph {
        text: String,
        line: u32,
    },
    /// A paragraph returned by a Python extension with its inline doctree
    /// preserved instead of flattened through `astext()`.
    RichParagraph {
        children: Vec<InlineBlock>,
        line: u32,
    },
    BulletList {
        bullet: char,
        items: Vec<Vec<Block>>,
    },
    EnumeratedList {
        enumtype: &'static str,
        prefix: String,
        suffix: String,
        start: Option<u32>,
        items: Vec<Vec<Block>>,
    },
    DefinitionList {
        items: Vec<DefItem>,
    },
    FieldList {
        items: Vec<FieldItem>,
    },
    BlockQuote(Vec<Block>),
    LiteralBlock {
        text: String,
        classes: String,
        caption: Option<String>,
        tokens: Option<Vec<crate::code_block::Span>>,
    },
    Section {
        title: String,
        level: usize,
        classes: String,
        children: Vec<Block>,
    },
    Transition,
    Target {
        name: String,
        refuri: String,
        anonymous: bool,
        explicit_id: Option<String>,
    },
    SubstitutionDefinition {
        name: String,
        text: String,
        content: Option<Box<Block>>,
    },
    Comment(String),
    /// `.. default-role:: [name]` — applied in document order during
    /// `emit_block`, so text before the directive keeps the previous default.
    /// `None` restores the built-in default role.
    DefaultRole(Option<String>),
    Program(Option<String>),
    SystemMessage {
        line: u32,
        message: String,
    },
    Warning {
        line: u32,
        message: String,
    },
    Admonition {
        kind: &'static str,
        children: Vec<Block>,
    },
    /// `.. container:: classes` \u2014 generic named container.
    Container {
        classes: String,
        children: Vec<Block>,
    },
    /// `.. admonition:: Title` (optionally `:class: extra`) \u2014 generic
    /// admonition with an arbitrary title, distinct from the fixed-kind
    /// `Admonition` variant used for `.. note::`/`.. warning::`/etc.
    GenericAdmonition {
        title: String,
        classes: String,
        children: Vec<Block>,
    },
    /// `.. epigraph::` \u2014 a blockquote with the `epigraph` class.
    Epigraph {
        classes: String,
        children: Vec<Block>,
    },
    /// `.. toctree::` \u2014 placeholder marker; expanded into a real
    /// visible subtree later by `sphinxdocrs` (see `NodeKind::Toctree`).
    Toctree {
        caption: Option<String>,
        maxdepth: i32,
        hidden: bool,
        entries: Vec<String>,
    },
    /// `.. class::`/`.. cssclass:: name` with no body: attaches `name` as
    /// an extra CSS class onto the following sibling block (mirrors
    /// docutils' "pending" class-attribute mechanism, applied here at
    /// parse time to the immediately following block in the same list).
    PendingClass(String),
    /// A domain "object description" directive, e.g.
    /// `.. rst:directive::`/`.. rst:role::` (Tier **H3c**). `sig_text` is
    /// the already-formatted signature line (e.g. `".. toctree::"` or
    /// `":ref:"`), `ids` the `<dt id="...">` anchor.
    ObjectDescription {
        classes: String,
        ids: String,
        no_contents_entry: bool,
        sig_text: String,
        aliases: Vec<String>,
        children: Vec<Block>,
    },
    Image {
        uri: String,
        alt: Option<String>,
        width: Option<String>,
        height: Option<String>,
        classes: String,
        target: Option<String>,
    },
    Graphviz {
        filename: Option<String>,
        code: String,
        alt: Option<String>,
        align: Option<String>,
        caption: Option<String>,
        classes: Vec<String>,
        layout: Option<String>,
    },
    InheritanceDiagram {
        classes: Vec<String>,
        parts: i32,
        private_bases: bool,
        top_classes: Vec<String>,
        include_subclasses: bool,
    },
    Figure {
        uri: String,
        alt: Option<String>,
        width: Option<String>,
        height: Option<String>,
        classes: String,
        target: Option<String>,
        caption: Option<String>,
        legend: Vec<Block>,
    },
    Raw {
        format: String,
        text: String,
    },
    /// `.. math::` directive — accumulated LaTeX source. Routed through
    /// `mathrenderrs` at HTML-emit time.
    MathBlock {
        latex: String,
    },
    Footnote {
        label: String,
        body: Vec<Block>,
    },
    Citation {
        label: String,
        body: Vec<Block>,
    },
    VersionModified {
        kind: &'static str,
        version: String,
        children: Vec<Block>,
    },
    Rubric(String),
    /// Spliced result of a Python directive plugin: emitted as if its
    /// children were siblings of the directive site.
    PluginResult(Vec<Block>),
    /// A node returned by a Python directive that has no built-in block
    /// equivalent. Its registered Sphinx visitor pair handles rendering.
    Extension {
        class_name: String,
        attrs: std::collections::BTreeMap<String, crate::doctree::NodeAttributeValue>,
        children: Vec<Block>,
    },
    Table(TableData),
}

pub enum InlineBlock {
    Text(String),
    Emphasis(Vec<InlineBlock>),
    Strong(Vec<InlineBlock>),
    Literal(Vec<InlineBlock>),
    TitleReference(Vec<InlineBlock>),
    Inline {
        classes: String,
        children: Vec<InlineBlock>,
    },
}

pub struct DefItem {
    pub terms: Vec<(String, Option<String>)>,
    pub definition: Vec<Block>,
}

pub struct FieldItem {
    pub name: String,
    pub body: Vec<Block>,
    pub body_text: String,
}

pub struct TableData {
    /// Column widths in characters.
    pub cols: Vec<usize>,
    /// Optional header row(s).
    pub head: Vec<Vec<Option<TableCell>>>,
    pub body: Vec<Vec<Option<TableCell>>>,
}

pub struct TableCell {
    /// Raw cell lines (between borders), dedented; may contain blank
    /// lines to introduce multiple paragraphs.
    pub lines: Vec<String>,
    pub morecols: u32,
    pub morerows: u32,
}

// ────────────────────────────────────────────────────────────────────────────
// Block-level parser
// ────────────────────────────────────────────────────────────────────────────

fn parse_blocks(lines: &[&str], base_indent: usize, base_line: u32) -> Vec<Block> {
    let default_opts = crate::cli::ParserOptions::default();
    parse_blocks_with_opts(
        lines,
        base_indent,
        base_line,
        BlockParseOpts {
            security: &default_opts,
            base_dir: std::path::Path::new("."),
            include_depth: 0,
        },
    )
}

fn parse_blocks_with_opts(
    lines: &[&str],
    base_indent: usize,
    base_line: u32,
    opts: BlockParseOpts<'_>,
) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut i = 0;
    // Section detection: track underline level → integer.
    let mut section_chars: Vec<(char, bool)> = Vec::new();
    while i < lines.len() {
        let line = lines[i];
        // Blank line.
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        // Line must start at our indent.
        if !at_indent(line, base_indent) {
            break;
        }
        let stripped = &line[base_indent..];

        // Section (incl. overlined variant). Must be checked BEFORE the
        // transition rule, because an overline looks like a transition.
        if let Some((level, title, consumed)) =
            section_at(lines, i, &mut section_chars, base_indent)
        {
            let body_start = i + consumed;
            // Section body extends until the next title underlined with a
            // section char already seen at this or a shallower level.
            let mut end = body_start;
            while end < lines.len() {
                if let Some((nl, _, _)) =
                    section_at(lines, end, &mut section_chars.clone(), base_indent)
                {
                    if nl <= level {
                        break;
                    }
                }
                end += 1;
            }
            let body = parse_blocks_with_opts(&lines[body_start..end], 0, 0, opts);
            blocks.push(Block::Section {
                title,
                level,
                classes: String::new(),
                children: body,
            });
            i = end;
            continue;
        }

        // Transition: 4+ identical punctuation chars on a line, surrounded by
        // blank lines. Cheap detection: at column 0, line is all one of
        // -=~`#"^*+<>:_'.
        if base_indent == 0 && is_transition(stripped) {
            blocks.push(Block::Transition);
            i += 1;
            continue;
        }

        // Explicit markup block: `.. name:: ...` / `.. _target: uri` /
        // `.. |name| directive::` / `.. comment text`.
        if let Some(b) = parse_explicit(lines, &mut i, base_indent, opts) {
            blocks.push(b);
            continue;
        }

        // Grid / simple table.
        if let Some(tbl) = parse_table(lines, &mut i, base_indent) {
            blocks.push(Block::Table(tbl));
            continue;
        }

        // Bullet list.
        if let Some((bullet, _)) = bullet_marker(stripped) {
            let mut items: Vec<Vec<Block>> = Vec::new();
            while i < lines.len() {
                let l = lines[i];
                if !at_indent(l, base_indent) {
                    break;
                }
                let after_indent = &l[base_indent..];
                if let Some((b, rest)) = bullet_marker(after_indent) {
                    if b != bullet {
                        break;
                    }
                    let item_indent = base_indent + 2;
                    // Build the item's content as text spanning subsequent
                    // continuation lines, then recursively parse it as
                    // blocks at `item_indent`.
                    let mut item_lines: Vec<String> = vec![format!(
                        "{indent}{rest}",
                        indent = " ".repeat(item_indent),
                        rest = rest
                    )];
                    i += 1;
                    while i < lines.len() {
                        let cl = lines[i];
                        if cl.trim().is_empty() {
                            item_lines.push(String::new());
                            i += 1;
                            continue;
                        }
                        if !at_indent(cl, item_indent) {
                            // Trim trailing blanks we added.
                            break;
                        }
                        item_lines.push(cl.to_string());
                        i += 1;
                    }
                    while item_lines.last().map(|s| s.is_empty()).unwrap_or(false) {
                        item_lines.pop();
                    }
                    let refs: Vec<&str> = item_lines.iter().map(|s| s.as_str()).collect();
                    items.push(parse_blocks_with_opts(&refs, item_indent, 0, opts));
                } else {
                    break;
                }
            }
            blocks.push(Block::BulletList { bullet, items });
            continue;
        }

        // Enumerated list.
        if let Some((enumtype, prefix, suffix, first_value, _rest)) = enum_marker(stripped) {
            let enumtype =
                disambiguate_alpha_roman(enumtype, &prefix, &suffix, lines, i, base_indent);
            let start = enumerator_value(enumtype, &first_value).filter(|&v| v != 1);
            let mut items: Vec<Vec<Block>> = Vec::new();
            while i < lines.len() {
                let l = lines[i];
                if !at_indent(l, base_indent) {
                    break;
                }
                let after_indent = &l[base_indent..];
                let m = match enum_marker(after_indent) {
                    Some(m) if m.1 == prefix && m.2 == suffix && value_matches(enumtype, &m.3) => m,
                    _ => break,
                };
                let item_indent = base_indent + prefix.len() + m.3.len() + suffix.len() + 1;
                let mut item_lines: Vec<String> = vec![format!(
                    "{indent}{rest}",
                    indent = " ".repeat(item_indent),
                    rest = m.4
                )];
                i += 1;
                while i < lines.len() {
                    let cl = lines[i];
                    if cl.trim().is_empty() {
                        item_lines.push(String::new());
                        i += 1;
                        continue;
                    }
                    if !at_indent(cl, item_indent) {
                        break;
                    }
                    item_lines.push(cl.to_string());
                    i += 1;
                }
                while item_lines.last().map(|s| s.is_empty()).unwrap_or(false) {
                    item_lines.pop();
                }
                let refs: Vec<&str> = item_lines.iter().map(|s| s.as_str()).collect();
                items.push(parse_blocks_with_opts(&refs, item_indent, 0, opts));
            }
            blocks.push(Block::EnumeratedList {
                enumtype,
                prefix,
                suffix,
                start,
                items,
            });
            continue;
        }

        // Field list (`:Name: value`).
        if let Some(fl) = parse_field_list(lines, &mut i, base_indent, opts) {
            blocks.push(fl);
            continue;
        }

        // Definition list (`term\n    definition`).
        if let Some(dl) = parse_def_list(lines, &mut i, base_indent, opts) {
            blocks.push(dl);
            continue;
        }

        // Block quote: an indented block when we are at base_indent==0 (or
        // at any depth, indentation strictly greater than base counts).
        if let Some(qb_indent) = leading_spaces(line).filter(|&n| n > base_indent) {
            let mut quote_lines: Vec<&str> = Vec::new();
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty() {
                    quote_lines.push("");
                    i += 1;
                    continue;
                }
                if leading_spaces(l).unwrap_or(0) < qb_indent {
                    break;
                }
                quote_lines.push(l);
                i += 1;
            }
            while quote_lines.last().map(|s| s.is_empty()).unwrap_or(false) {
                quote_lines.pop();
            }
            let children = parse_blocks_with_opts(&quote_lines, qb_indent, 0, opts);
            blocks.push(Block::BlockQuote(children));
            continue;
        }

        // Paragraph (with possible trailing `::` literal block).
        let para_start = i;
        let mut buf: Vec<&str> = Vec::new();
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() {
                break;
            }
            if !at_indent(l, base_indent) {
                break;
            }
            buf.push(l);
            i += 1;
        }
        if buf.is_empty() {
            i += 1;
            continue;
        }
        let mut text = buf
            .iter()
            .map(|l| &l[base_indent..])
            .collect::<Vec<&str>>()
            .join("\n");

        // `::` at end of paragraph → followed literal_block.
        let mut want_literal = false;
        if let Some(stripped) = text.strip_suffix("::") {
            want_literal = true;
            let before = stripped;
            if before.ends_with(' ') || before.is_empty() {
                // Drop the marker entirely.
                let cut = before.trim_end_matches(' ');
                if cut.is_empty() {
                    text.clear();
                } else {
                    text = cut.to_string();
                }
            } else {
                // Replace `::` with `:`.
                text = format!("{}:", before);
            }
        }
        if !text.is_empty() {
            let line = if base_line == 0 {
                0
            } else {
                base_line + para_start as u32
            };
            blocks.push(Block::Paragraph { text, line });
        }
        if want_literal {
            // Skip blank lines, then consume indented block as literal.
            while i < lines.len() && lines[i].trim().is_empty() {
                i += 1;
            }
            if i < lines.len() {
                if let Some(lb_indent) = leading_spaces(lines[i]).filter(|&n| n > base_indent) {
                    let mut text_lines: Vec<String> = Vec::new();
                    while i < lines.len() {
                        let l = lines[i];
                        if l.trim().is_empty() {
                            text_lines.push(String::new());
                            i += 1;
                            continue;
                        }
                        if leading_spaces(l).unwrap_or(0) < lb_indent {
                            break;
                        }
                        text_lines.push(l[lb_indent..].to_string());
                        i += 1;
                    }
                    while text_lines.last().map(|s| s.is_empty()).unwrap_or(false) {
                        text_lines.pop();
                    }
                    blocks.push(Block::LiteralBlock {
                        text: text_lines.join("\n"),
                        classes: String::new(),
                        caption: None,
                        tokens: None,
                    });
                }
            }
        }
    }
    merge_pending_classes(blocks)
}

pub(crate) fn parse_plugin_blocks(
    lines: &[&str],
    security: &crate::cli::ParserOptions,
    base_dir: &std::path::Path,
    include_depth: usize,
) -> Vec<Block> {
    if include_depth >= 16 {
        return vec![Block::Warning {
            line: 0,
            message: "extension directive nesting depth limit exceeded".into(),
        }];
    }
    parse_blocks_with_opts(
        lines,
        0,
        0,
        BlockParseOpts {
            security,
            base_dir,
            include_depth,
        },
    )
}

pub(crate) fn lower_plugin_blocks(
    blocks: Vec<Block>,
    source_path: &str,
    security: &crate::cli::ParserOptions,
) -> Doctree {
    let _role_lock = crate::roles::lock_global();
    let mut tree = Doctree::new_document(source_path);
    let base_dir = std::path::Path::new(source_path)
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let mut ctx = ParseCtx {
        subs: HashMap::new(),
        anon_target_count: 0,
        anon_target_uris: Vec::new(),
        footnote_count: 0,
        citation_count: 0,
        current_program: None,
        current_line: 0,
        show_docutils_links: true,
        sphinx_compat: false,
        unknown_cite_roles_are_errors: false,
        unknown_roles: Vec::new(),
        inline_ref_sites: Vec::new(),
        security: security.clone(),
        base_dir,
    };
    let document = tree.root();
    for block in blocks {
        emit_block(&mut tree, document, &mut ctx, block);
    }
    normalize_target_placement(&mut tree);
    assign_generated_ids(&mut tree, false);
    resolve_references(&mut tree, &ctx);
    emit_unresolved_system_messages(&mut tree, &ctx);
    crate::plugins::apply_transforms(&mut tree);
    tree
}

/// Merges `Block::PendingClass` markers (from `.. class::`/`.. cssclass::`
/// with no body) into the `classes` field of the immediately following
/// sibling block, for the block kinds that carry a `classes` field.
/// Mirrors docutils' "pending" class-attribute propagation, applied here
/// at parse time within a single block list.
fn merge_pending_classes(blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    let mut pending: Vec<String> = Vec::new();
    for b in blocks {
        match b {
            Block::PendingClass(c) => pending.push(c),
            mut other => {
                if !pending.is_empty() {
                    let extra = pending.join(" ");
                    let target = match &mut other {
                        Block::Container { classes, .. }
                        | Block::GenericAdmonition { classes, .. }
                        | Block::Epigraph { classes, .. }
                        | Block::Section { classes, .. } => Some(classes),
                        _ => None,
                    };
                    if let Some(classes) = target {
                        *classes = if classes.is_empty() {
                            extra
                        } else {
                            format!("{classes} {extra}")
                        };
                    }
                    pending.clear();
                }
                out.push(other);
            }
        }
    }
    out
}

fn at_indent(line: &str, indent: usize) -> bool {
    if line.trim().is_empty() {
        return true;
    }
    line.chars().take(indent).count() == indent && line.chars().take(indent).all(|c| c == ' ')
}

fn leading_spaces(line: &str) -> Option<usize> {
    if line.trim().is_empty() {
        return None;
    }
    Some(line.chars().take_while(|&c| c == ' ').count())
}

// ────────────────────────────────────────────────────────────────────────────
// Sections / transitions
// ────────────────────────────────────────────────────────────────────────────

const SECTION_CHARS: &str = "=-`:.'\"~^_*+#<>";

fn is_section_char(c: char) -> bool {
    SECTION_CHARS.contains(c)
}

fn is_transition(line: &str) -> bool {
    let trimmed = line.trim_end();
    if trimmed.len() < 4 {
        return false;
    }
    let first = trimmed.chars().next().unwrap();
    if !is_section_char(first) {
        return false;
    }
    trimmed.chars().all(|c| c == first)
}

/// If `lines[i..]` begins with a title line + matching underline, return
/// `(level, title_text, lines_consumed)`. `section_chars` records the
/// adornment *style* (punctuation character plus whether it's used with a
/// matching overline) per level encountered so far — mirroring real
/// docutils, an overlined `=` title and a underline-only `=` heading are
/// different styles (and thus different nesting levels) even though they
/// share the same punctuation character.
fn section_at(
    lines: &[&str],
    i: usize,
    section_chars: &mut Vec<(char, bool)>,
    base_indent: usize,
) -> Option<(usize, String, usize)> {
    fn strip_indent(line: &str, base_indent: usize) -> Option<&str> {
        if leading_spaces(line).unwrap_or(0) < base_indent {
            return None;
        }
        line.get(base_indent..)
    }

    if i + 1 >= lines.len() {
        return None;
    }
    // ── overlined variant: `over` + title + `under` (same char) ─────
    if i + 2 < lines.len()
        && let (Some(over), Some(title_o), Some(under_o)) = (
            strip_indent(lines[i], base_indent),
            strip_indent(lines[i + 1], base_indent),
            strip_indent(lines[i + 2], base_indent),
        )
    {
        if !over.is_empty() && !title_o.trim().is_empty() && !under_o.is_empty() {
            let first = over.chars().next().unwrap();
            if is_section_char(first) {
                let over_trim = over.trim_end();
                let under_trim_o = under_o.trim_end();
                if over_trim.chars().all(|c| c == first)
                    && under_trim_o == over_trim
                    && over_trim.chars().count() >= title_o.trim_end().chars().count()
                {
                    // Overlined sections always get level 0 in docutils when
                    // they appear as the document title; nested overlines
                    // get their own level keyed on the (char, overlined) style.
                    let level = match section_chars.iter().position(|&s| s == (first, true)) {
                        Some(idx) => idx,
                        None => {
                            section_chars.push((first, true));
                            section_chars.len() - 1
                        }
                    };
                    return Some((level, title_o.trim().to_string(), 3));
                }
            }
        }
    }
    let title = strip_indent(lines[i], base_indent)?;
    let under = strip_indent(lines[i + 1], base_indent)?;
    if title.trim().is_empty() {
        return None;
    }
    if under.is_empty() {
        return None;
    }
    let first = under.chars().next()?;
    if !is_section_char(first) {
        return None;
    }
    let under_trim = under.trim_end();
    if !under_trim.chars().all(|c| c == first) {
        return None;
    }
    if under_trim.chars().count() < title.trim_end().chars().count() {
        return None;
    }
    let level = match section_chars.iter().position(|&s| s == (first, false)) {
        Some(idx) => idx,
        None => {
            section_chars.push((first, false));
            section_chars.len() - 1
        }
    };
    Some((level, title.trim().to_string(), 2))
}

// ────────────────────────────────────────────────────────────────────────────
// Bullet / enum markers
// ────────────────────────────────────────────────────────────────────────────

fn bullet_marker(line: &str) -> Option<(char, &str)> {
    let first = line.chars().next()?;
    if !matches!(first, '-' | '*' | '+') {
        return None;
    }
    let after = &line[first.len_utf8()..];
    let mut chars = after.chars();
    let second = chars.next()?;
    if second != ' ' {
        return None;
    }
    let rest = chars.as_str();
    if rest.trim().is_empty() {
        return None;
    }
    Some((first, rest))
}

fn enum_marker(line: &str) -> Option<(&'static str, String, String, String, &str)> {
    let bytes = line.as_bytes();
    let (prefix, value_start) = if bytes.first() == Some(&b'(') {
        ("(", 1)
    } else {
        ("", 0)
    };
    let mut end = value_start;
    if bytes.get(end) == Some(&b'#') {
        end += 1;
    } else {
        while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
            end += 1;
        }
    }
    if end == value_start {
        return None;
    }
    let value = &line[value_start..end];
    let suffix_byte = *bytes.get(end)?;
    let suffix = match (prefix, suffix_byte) {
        ("(", b')') => ")",
        ("", b'.') => ".",
        ("", b')') => ")",
        _ => return None,
    };
    let after_suffix = end + 1;
    let rest = line.get(after_suffix..)?;
    if !rest.starts_with(' ') {
        return None;
    }
    let body = &rest[1..];
    if body.trim().is_empty() {
        return None;
    }
    let enumtype = classify_enumerator(value)?;
    Some((
        enumtype,
        prefix.to_string(),
        suffix.to_string(),
        value.to_string(),
        body,
    ))
}

fn enumerator_value(enumtype: &'static str, value: &str) -> Option<u32> {
    if value == "#" {
        return Some(1);
    }
    match enumtype {
        "arabic" => value.parse().ok(),
        "loweralpha" => value
            .chars()
            .next()
            .filter(|c| c.is_ascii_lowercase())
            .map(|c| (c as u32) - (b'a' as u32) + 1),
        "upperalpha" => value
            .chars()
            .next()
            .filter(|c| c.is_ascii_uppercase())
            .map(|c| (c as u32) - (b'A' as u32) + 1),
        "lowerroman" => roman_to_int(&value.to_uppercase()),
        "upperroman" => roman_to_int(value),
        _ => None,
    }
}

fn roman_to_int(s: &str) -> Option<u32> {
    let mut total: i64 = 0;
    let mut prev: i64 = 0;
    for c in s.chars().rev() {
        let v: i64 = match c {
            'I' => 1,
            'V' => 5,
            'X' => 10,
            'L' => 50,
            'C' => 100,
            'D' => 500,
            'M' => 1000,
            _ => return None,
        };
        if v < prev {
            total -= v;
        } else {
            total += v;
            prev = v;
        }
    }
    if total <= 0 { None } else { Some(total as u32) }
}

fn value_matches(enumtype: &'static str, value: &str) -> bool {
    if value == "#" {
        return true;
    }
    match enumtype {
        "arabic" => value.chars().all(|c| c.is_ascii_digit()),
        "loweralpha" => value.len() == 1 && value.chars().next().unwrap().is_ascii_lowercase(),
        "upperalpha" => value.len() == 1 && value.chars().next().unwrap().is_ascii_uppercase(),
        "lowerroman" => value
            .chars()
            .all(|c| matches!(c, 'i' | 'v' | 'x' | 'l' | 'c' | 'd' | 'm')),
        "upperroman" => value
            .chars()
            .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M')),
        _ => false,
    }
}

fn classify_enumerator(value: &str) -> Option<&'static str> {
    if value == "#" {
        return Some("arabic");
    }
    if value.chars().all(|c| c.is_ascii_digit()) {
        return Some("arabic");
    }
    if value.len() == 1 {
        let c = value.chars().next().unwrap();
        if c.is_ascii_lowercase() {
            return Some("loweralpha");
        }
        if c.is_ascii_uppercase() {
            return Some("upperalpha");
        }
    }
    if value
        .chars()
        .all(|c| matches!(c, 'i' | 'v' | 'x' | 'l' | 'c' | 'd' | 'm'))
    {
        return Some("lowerroman");
    }
    if value
        .chars()
        .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M'))
    {
        return Some("upperroman");
    }
    None
}

fn disambiguate_alpha_roman(
    enumtype: &'static str,
    prefix: &str,
    suffix: &str,
    lines: &[&str],
    first_idx: usize,
    base_indent: usize,
) -> &'static str {
    let target_roman = match enumtype {
        "loweralpha" => "lowerroman",
        "upperalpha" => "upperroman",
        _ => return enumtype,
    };
    let l0 = lines[first_idx];
    if !at_indent(l0, base_indent) {
        return enumtype;
    }
    let first_value = match enum_marker(&l0[base_indent..]) {
        Some(m) => m.3,
        None => return enumtype,
    };
    if first_value.len() != 1 {
        return enumtype;
    }
    let roman_chars: &[char] = if target_roman == "lowerroman" {
        &['i', 'v', 'x', 'l', 'c', 'd', 'm']
    } else {
        &['I', 'V', 'X', 'L', 'C', 'D', 'M']
    };
    if !roman_chars.contains(&first_value.chars().next().unwrap()) {
        return enumtype;
    }
    let mut j = first_idx + 1;
    while j < lines.len() && lines[j].trim().is_empty() {
        j += 1;
    }
    if j >= lines.len() || !at_indent(lines[j], base_indent) {
        return enumtype;
    }
    let next = match enum_marker(&lines[j][base_indent..]) {
        Some(m) if m.1 == prefix && m.2 == suffix => m,
        _ => return enumtype,
    };
    if next.3.len() < 2 {
        return enumtype;
    }
    if next.3.chars().all(|c| roman_chars.contains(&c)) {
        target_roman
    } else {
        enumtype
    }
}

// ────────────────────────────────────────────────────────────────────────────
// Field lists
// ────────────────────────────────────────────────────────────────────────────

fn field_marker(line: &str) -> Option<(String, &str)> {
    if !line.starts_with(':') {
        return None;
    }
    let rest = &line[1..];
    // Field name terminates at unescaped `:`. We support the simple case
    // (no embedded backslashes / inline markup in name).
    let colon = rest.find(':')?;
    let name = &rest[..colon];
    if name.is_empty() {
        return None;
    }
    let body = &rest[colon + 1..];
    // Field marker requires the value to be either empty or to begin with
    // whitespace. Otherwise we'd misread inline roles like
    // `:emphasis:`hi`` as field markers.
    if !body.is_empty() && !body.starts_with(char::is_whitespace) {
        return None;
    }
    let body = body.strip_prefix(' ').unwrap_or(body);
    Some((name.to_string(), body))
}

fn parse_field_list(
    lines: &[&str],
    i_ref: &mut usize,
    base_indent: usize,
    opts: BlockParseOpts<'_>,
) -> Option<Block> {
    let mut i = *i_ref;
    let l = lines[i];
    let after = &l[base_indent..];
    field_marker(after)?;

    let mut items: Vec<FieldItem> = Vec::new();
    while i < lines.len() {
        let l = lines[i];
        if !at_indent(l, base_indent) {
            break;
        }
        let after = &l[base_indent..];
        let (name, body) = match field_marker(after) {
            Some(v) => v,
            None => break,
        };
        let body_indent = peek_inner_indent(lines, i + 1, base_indent).unwrap_or(base_indent + 4);
        let mut body_lines: Vec<String> = if body.is_empty() {
            Vec::new()
        } else {
            vec![format!("{}{}", " ".repeat(body_indent), body)]
        };
        i += 1;
        while i < lines.len() {
            let cl = lines[i];
            if cl.trim().is_empty() {
                body_lines.push(String::new());
                i += 1;
                continue;
            }
            if leading_spaces(cl).unwrap_or(0) <= base_indent {
                break;
            }
            body_lines.push(cl.to_string());
            i += 1;
        }
        while body_lines.last().map(|s| s.is_empty()).unwrap_or(false) {
            body_lines.pop();
        }
        let refs: Vec<&str> = body_lines.iter().map(|s| s.as_str()).collect();
        let body_blocks = parse_blocks_with_opts(&refs, body_indent, 0, opts);
        let body_text = body_lines
            .iter()
            .map(|s| s.trim_start().to_string())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
        items.push(FieldItem {
            name,
            body: body_blocks,
            body_text,
        });
    }
    *i_ref = i;
    Some(Block::FieldList { items })
}

// ────────────────────────────────────────────────────────────────────────────
// Definition lists
// ────────────────────────────────────────────────────────────────────────────

fn parse_def_list(
    lines: &[&str],
    i_ref: &mut usize,
    base_indent: usize,
    opts: BlockParseOpts<'_>,
) -> Option<Block> {
    let i_start = *i_ref;
    // Definition-list items may have multiple consecutive terms sharing a
    // single indented definition, as in glossary entries with synonyms.
    if i_start + 1 >= lines.len() {
        return None;
    }
    let next = lines[i_start + 1];
    if next.trim().is_empty() {
        return None;
    }
    if leading_spaces(next).unwrap_or(0) < base_indent {
        return None;
    }

    let mut i = i_start;
    let mut items: Vec<DefItem> = Vec::new();
    'items: while i < lines.len() {
        let item_start = i;
        let l = lines[i];
        if !at_indent(l, base_indent) {
            break;
        }
        let mut terms = Vec::new();
        loop {
            let raw_term = lines[i][base_indent..].trim().to_string();
            let term = match raw_term.find(" : ") {
                Some(pos) => (
                    raw_term[..pos].trim().to_string(),
                    Some(raw_term[pos + 3..].trim().to_string()),
                ),
                None => (raw_term, None),
            };
            if bullet_marker(&term.0).is_some()
                || enum_marker(&term.0).is_some()
                || field_marker(&term.0).is_some()
                || is_explicit_start(&term.0)
            {
                if items.is_empty() {
                    *i_ref = i_start;
                    return None;
                }
                break 'items;
            }
            terms.push(term);
            i += 1;
            if i >= lines.len() || lines[i].trim().is_empty() {
                if items.is_empty() {
                    *i_ref = i_start;
                    return None;
                }
                i = item_start;
                break 'items;
            }
            let indent = leading_spaces(lines[i]).unwrap_or(0);
            if indent > base_indent {
                break;
            }
            if indent < base_indent {
                i = item_start;
                break 'items;
            }
        }
        let def_indent = leading_spaces(lines[i]).unwrap_or(base_indent + 1);
        let mut def_lines: Vec<String> = Vec::new();
        while i < lines.len() {
            let cl = lines[i];
            if cl.trim().is_empty() {
                def_lines.push(String::new());
                i += 1;
                continue;
            }
            if leading_spaces(cl).unwrap_or(0) < def_indent {
                break;
            }
            def_lines.push(cl.to_string());
            i += 1;
        }
        while def_lines.last().map(|s| s.is_empty()).unwrap_or(false) {
            def_lines.pop();
        }
        let refs: Vec<&str> = def_lines.iter().map(|s| s.as_str()).collect();
        let definition = parse_blocks_with_opts(&refs, def_indent, 0, opts);
        items.push(DefItem { terms, definition });
    }
    *i_ref = i;
    Some(Block::DefinitionList { items })
}

// ────────────────────────────────────────────────────────────────────────────
// Explicit markup (`..` constructs): targets, directives, substitutions,
// comments.
// ────────────────────────────────────────────────────────────────────────────

fn is_explicit_start(line: &str) -> bool {
    line.starts_with(".. ") || line == ".." || line.starts_with("__ ")
}

fn parse_explicit(
    lines: &[&str],
    i_ref: &mut usize,
    base_indent: usize,
    opts: BlockParseOpts<'_>,
) -> Option<Block> {
    let i = *i_ref;
    let l = lines[i];
    if !at_indent(l, base_indent) {
        return None;
    }
    let after = &l[base_indent..];
    if !is_explicit_start(after) {
        return None;
    }
    if after.starts_with(".. ..") {
        let mut text_lines = vec![after[3..].to_string()];
        *i_ref = i + 1;
        text_lines.extend(consume_indented_text(lines, i_ref, base_indent));
        return Some(Block::Comment(text_lines.join("\n")));
    }
    // Anonymous-target shorthand: a line beginning with `__ ` is treated as
    // `.. __ ...`.
    let rest = if let Some(r) = after.strip_prefix("__ ") {
        format!("__ {r}")
    } else {
        after.strip_prefix(".. ").unwrap_or("").to_string()
    };
    let rest = rest.as_str();

    // Hyperlink target: `.. _name: refuri`, `__ refuri`, or indented continuation lines.
    if let Some((name, mut refuri, anonymous)) = parse_target_inline(rest) {
        *i_ref = i + 1;
        if anonymous {
            while *i_ref < lines.len() {
                let line = lines[*i_ref];
                if line.trim().is_empty() || leading_spaces(line).unwrap_or(0) <= base_indent {
                    break;
                }
                refuri.push_str(line.trim());
                *i_ref += 1;
            }
        } else {
            let continuation = consume_indented_text(lines, i_ref, base_indent);
            refuri.push_str(
                &continuation
                    .iter()
                    .map(|line| line.trim())
                    .collect::<String>(),
            );
        }
        return Some(Block::Target {
            name,
            refuri,
            anonymous,
            explicit_id: None,
        });
    }

    // Footnote / citation: `.. [label] body`.
    if let Some((label, first_line)) = parse_footnote_head(rest) {
        // Body: first line (after label) joined with subsequent indented
        // lines, then re-parsed as blocks.
        *i_ref = i + 1;
        let mut body_lines: Vec<String> = Vec::new();
        if !first_line.is_empty() {
            body_lines.push(first_line.to_string());
        }
        // Collect continuation lines indented past the explicit-markup
        // prefix (column `base_indent + 3`).
        let cont_indent = base_indent + 3;
        while *i_ref < lines.len() {
            let l = lines[*i_ref];
            if l.trim().is_empty() {
                body_lines.push(String::new());
                *i_ref += 1;
                continue;
            }
            if leading_spaces(l).unwrap_or(0) < cont_indent {
                break;
            }
            body_lines.push(l[cont_indent..].to_string());
            *i_ref += 1;
        }
        // Drop trailing blanks.
        while body_lines.last().map(|s| s.is_empty()).unwrap_or(false) {
            body_lines.pop();
        }
        let body_refs: Vec<&str> = body_lines.iter().map(|s| s.as_str()).collect();
        let body = parse_blocks_with_opts(&body_refs, 0, 0, opts);
        return Some(if is_citation_label(&label) {
            Block::Citation { label, body }
        } else {
            Block::Footnote { label, body }
        });
    }

    // Substitution definition: `.. |name| directive:: args`.
    if let Some((subname, dir_rest)) = parse_substitution_head(rest) {
        let (directive, dargs) = split_directive(dir_rest)?;
        if directive == "replace" {
            let text = parse_directive_inline_or_indented(lines, i_ref, base_indent, dargs);
            return Some(Block::SubstitutionDefinition {
                name: subname,
                text,
                content: None,
            });
        }
        if directive == "image" {
            let content = parse_directive(
                lines,
                i_ref,
                base_indent,
                directive.to_string(),
                dargs,
                opts,
            );
            return Some(Block::SubstitutionDefinition {
                name: subname,
                text: String::new(),
                content: Some(Box::new(content)),
            });
        }
        // Unsupported substitution directives are retained as empty
        // definitions instead of being mistaken for ordinary text.
        *i_ref = i + 1;
        consume_indented(lines, i_ref, base_indent);
        return Some(Block::SubstitutionDefinition {
            name: subname,
            text: String::new(),
            content: None,
        });
    }

    // Directive: `name:: args`.
    if let Some((directive, dargs)) = split_directive(rest) {
        return Some(parse_directive(
            lines,
            i_ref,
            base_indent,
            directive,
            dargs,
            opts,
        ));
    }

    // Comment: anything else under `..`.
    let mut text_lines: Vec<String> = Vec::new();
    if !rest.is_empty() {
        text_lines.push(rest.to_string());
    }
    *i_ref = i + 1;
    let inner = consume_indented_lines(lines, i_ref, base_indent + 1);
    for ln in inner {
        let stripped = ln.get(base_indent + 1..).unwrap_or(ln.as_str());
        text_lines.push(stripped.to_string());
    }
    Some(Block::Comment(text_lines.join("\n")))
}

/// `.. [label] body` → `(label, first_line_after_label)`.
fn parse_footnote_head(rest: &str) -> Option<(String, &str)> {
    let after = rest.strip_prefix('[')?;
    let close = after.find(']')?;
    let label = after[..close].to_string();
    if label.is_empty() {
        return None;
    }
    let tail = &after[close + 1..];
    // Must be followed by whitespace or end-of-line.
    if !tail.is_empty() && !tail.starts_with(' ') {
        return None;
    }
    Some((label, tail.trim_start()))
}

fn is_citation_label(label: &str) -> bool {
    // Numeric labels are footnotes; `#` autonumber / `*` autosymbol are
    // footnotes; everything else (e.g. `Knuth1986`) is a citation.
    if label.is_empty() {
        return false;
    }
    if label == "#" || label == "*" || label.starts_with("#") {
        return false;
    }
    !label.chars().all(|c| c.is_ascii_digit())
}

fn parse_target_inline(rest: &str) -> Option<(String, String, bool)> {
    // Anonymous target: `__ refuri` (no name, no colon).
    if let Some(after) = rest.strip_prefix("__") {
        let uri = after.trim();
        if uri.is_empty() {
            return None;
        }
        // Strip optional leading colon (rare form `.. __: uri`).
        let uri = uri.strip_prefix(':').map(str::trim_start).unwrap_or(uri);
        return Some((String::new(), uri.to_string(), true));
    }
    let after = rest.strip_prefix('_')?;
    let colon = after.find(':')?;
    let name = after[..colon].trim();
    let refuri = after[colon + 1..].trim();
    if name.is_empty() {
        return None;
    }
    let name = if let Some(s) = name.strip_prefix('`') {
        preprocess_escapes(s.strip_suffix('`')?).text
    } else {
        if name.contains(['<', '>', '\n']) {
            return None;
        }
        name.to_string()
    };
    Some((name, refuri.to_string(), false))
}

fn parse_substitution_head(rest: &str) -> Option<(String, &str)> {
    let inner = rest.strip_prefix('|')?;
    let end = inner.find('|')?;
    let name = inner[..end].trim().to_string();
    if name.is_empty() {
        return None;
    }
    let tail = inner[end + 1..].trim_start();
    Some((name, tail))
}

fn split_directive(s: &str) -> Option<(String, &str)> {
    let end = s.find("::")?;
    if s[end + 2..]
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace())
    {
        return None;
    }
    let name = s[..end].trim();
    if name.is_empty() {
        return None;
    }
    let args = s[end + 2..].trim_start();
    Some((name.to_string(), args))
}

/// Parse a domain "object description" directive signature, mirroring
/// `sphinx.domains.rst.parse_directive`: if `sig` starts with `..` (the
/// full `.. name:: args` form), split out the bare directive/role name
/// and any trailing arguments; otherwise `sig` is already the bare name
/// with no arguments.
fn parse_domain_object_sig(sig: &str) -> (String, String) {
    if let Some(rest) = sig.strip_prefix("..") {
        let rest = rest.trim_start();
        if let Some(idx) = rest.find("::") {
            let name = rest[..idx].trim().to_string();
            let extra = rest[idx + 2..].trim().to_string();
            return (name, extra);
        }
    }
    (sig.to_string(), String::new())
}

struct ObjectBody {
    children: Vec<Block>,
    no_index: bool,
    no_contents_entry: bool,
    no_typesetting: bool,
}

fn parse_object_body(
    lines: &[&str],
    i_ref: &mut usize,
    base_indent: usize,
    opts: BlockParseOpts<'_>,
) -> ObjectBody {
    let Some(indent) = peek_inner_indent(lines, *i_ref, base_indent) else {
        return ObjectBody {
            children: Vec::new(),
            no_index: false,
            no_contents_entry: false,
            no_typesetting: false,
        };
    };
    let inner = consume_indented_lines(lines, i_ref, indent);
    let mut no_index = false;
    let mut no_contents_entry = false;
    let mut no_typesetting = false;
    let mut in_options = true;
    let mut saw_option = false;
    let mut body = Vec::with_capacity(inner.len());
    for line in inner {
        let trimmed = line.trim();
        if in_options && trimmed.is_empty() {
            if saw_option {
                in_options = false;
            }
            body.push(line);
        } else if in_options {
            if let Some((name, _)) = field_marker(trimmed) {
                if matches!(
                    name.as_str(),
                    "no-index"
                        | "noindex"
                        | "no-index-entry"
                        | "no-contents-entry"
                        | "no-typesetting"
                ) {
                    saw_option = true;
                    no_index |= matches!(name.as_str(), "no-index" | "noindex");
                    no_contents_entry |= name == "no-contents-entry";
                    no_typesetting |= name == "no-typesetting";
                } else {
                    in_options = false;
                    body.push(line);
                }
            } else {
                in_options = false;
                body.push(line);
            }
        } else {
            body.push(line);
        }
    }
    let refs: Vec<&str> = body.iter().map(String::as_str).collect();
    ObjectBody {
        children: parse_blocks_with_opts(&refs, indent, 0, opts),
        no_index,
        no_contents_entry,
        no_typesetting,
    }
}

fn collect_signature_aliases(
    lines: &[&str],
    i_ref: &mut usize,
    base_indent: usize,
    directive_name: &str,
) -> Vec<String> {
    let signature_indent = base_indent + directive_name.len() + 6;
    let mut aliases = Vec::new();
    while *i_ref < lines.len() {
        let line = lines[*i_ref];
        let Some(indent) = leading_spaces(line) else {
            break;
        };
        if indent < signature_indent || line.trim().is_empty() {
            break;
        }
        let alias = line[indent..].trim();
        if alias.is_empty() || field_marker(alias).is_some() {
            break;
        }
        aliases.push(alias.to_string());
        *i_ref += 1;
    }
    aliases
}

fn parse_directive_inline_or_indented(
    lines: &[&str],
    i_ref: &mut usize,
    base_indent: usize,
    inline_args: &str,
) -> String {
    if !inline_args.is_empty() {
        *i_ref += 1;
        return inline_args.to_string();
    }
    *i_ref += 1;
    let inner = consume_indented_text(lines, i_ref, base_indent);
    inner.join("\n")
}

fn resolve_rst_include_path(
    raw_path: &str,
    opts: BlockParseOpts<'_>,
) -> Result<std::path::PathBuf, String> {
    let req = std::path::Path::new(raw_path);
    let candidate = if req.is_absolute() {
        if let Some(prefix) = &opts.security.root_prefix {
            prefix.join(raw_path.trim_start_matches('/'))
        } else {
            req.to_path_buf()
        }
    } else {
        let joined = opts.base_dir.join(req);
        if joined.exists() || opts.security.source_root.is_some() {
            joined
        } else if req.exists() {
            req.to_path_buf()
        } else {
            joined
        }
    };
    if let Some(root) = &opts.security.source_root {
        crate::cli::check_include_source_root(
            &candidate,
            root,
            &opts.security.include_outside_srcroot_patterns,
        )
        .map_err(|_| format!("path {raw_path:?} escapes source root"))?;
    }
    Ok(candidate)
}

fn append_option_continuation(value: &mut Option<String>, continuation: &str) {
    let Some(value) = value else {
        return;
    };
    if !value.is_empty() {
        value.push(' ');
    }
    value.push_str(continuation.trim());
}

fn parse_directive(
    lines: &[&str],
    i_ref: &mut usize,
    base_indent: usize,
    name: String,
    args: &str,
    opts: BlockParseOpts<'_>,
) -> Block {
    let source_line = *i_ref as u32 + 1;
    let mut args = args.to_string();
    if name.starts_with("cpp:") {
        while args.trim_end().ends_with('\\') {
            let continuation_index = *i_ref + 1;
            let Some(continuation) = lines.get(continuation_index) else {
                break;
            };
            let indentation = continuation
                .chars()
                .take_while(|character| matches!(character, ' ' | '\t'))
                .count();
            if indentation <= base_indent || continuation.trim().is_empty() {
                break;
            }
            let signature = args.trim_end();
            let signature = &signature[..signature.len() - 1];
            args = format!("{} {}", signature.trim_end(), continuation.trim());
            *i_ref = continuation_index;
        }
    }

    // Extension registrations are intentionally checked before the built-in
    // table so `override=True` and custom replacements can work through the
    // same registry boundary as upstream docutils.
    let content_start = *i_ref + 1;
    let mut content_index = content_start;
    let content = if let Some(ci) = peek_inner_indent(lines, content_index, base_indent) {
        consume_indented_lines(lines, &mut content_index, ci)
    } else {
        Vec::new()
    };
    let content_refs: Vec<&str> = content.iter().map(String::as_str).collect();
    if let Some(blocks) = crate::plugins::invoke_native_directive(
        &name,
        &args,
        &content_refs,
        opts.security,
        opts.base_dir,
        opts.include_depth,
    ) {
        *i_ref = content_index;
        return Block::PluginResult(blocks);
    }
    if crate::plugins::has_plugin(&name)
        && let Some(blocks) = crate::plugins::invoke_python_directive(
            &name,
            &args,
            &content,
            *i_ref + 1,
            opts.security,
            opts.base_dir,
            opts.include_depth,
        )
    {
        *i_ref = content_index;
        return Block::PluginResult(blocks);
    }

    match name.as_str() {
        "admonition" => {
            // `.. admonition:: Title` (optionally `:class: extra`) \u2014
            // generic admonition with an arbitrary title.
            let title = args.trim().to_string();
            *i_ref += 1;
            let mut j = *i_ref;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            let mut classes = String::new();
            let mut body_indent = None;
            if j < lines.len()
                && let Some(ind) = leading_spaces(lines[j])
                && ind > base_indent
            {
                body_indent = Some(ind);
                while j < lines.len() {
                    let l = lines[j];
                    if l.trim().is_empty() {
                        break;
                    }
                    if leading_spaces(l).unwrap_or(0) < ind {
                        break;
                    }
                    let stripped = &l[ind..];
                    if let Some((k, v)) = field_marker(stripped) {
                        if k == "class" {
                            classes = v.trim().to_string();
                        }
                        j += 1;
                    } else {
                        break;
                    }
                }
                *i_ref = j;
            }
            let content_indent =
                body_indent.or_else(|| peek_inner_indent(lines, *i_ref, base_indent));
            let mut children = Vec::new();
            if let Some(ci) = content_indent {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                children = parse_blocks_with_opts(&refs, ci, 0, opts);
            }
            Block::GenericAdmonition {
                title,
                classes,
                children,
            }
        }
        "attention" | "caution" | "danger" | "error" | "hint" | "important" | "note"
        | "seealso" | "tip" | "warning" => {
            let kind: &'static str = match name.as_str() {
                "note" => "note",
                "warning" => "warning",
                "tip" => "tip",
                "hint" => "hint",
                "important" => "important",
                "attention" => "attention",
                "caution" => "caution",
                "danger" => "danger",
                "error" => "error",
                "seealso" => "seealso",
                _ => unreachable!(),
            };
            let mut child_blocks: Vec<Block> = Vec::new();
            if !args.is_empty() {
                child_blocks.push(Block::Paragraph {
                    text: args.to_string(),
                    line: 0,
                });
            }
            *i_ref += 1;
            // Skip blank lines, then collect indented content.
            let content_indent = peek_inner_indent(lines, *i_ref, base_indent);
            if let Some(ci) = content_indent {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                let mut more = parse_blocks_with_opts(&refs, ci, 0, opts);
                child_blocks.append(&mut more);
            }
            Block::Admonition {
                kind,
                children: child_blocks,
            }
        }
        "c:alias"
        | "c:enum"
        | "c:enumerator"
        | "c:function"
        | "c:macro"
        | "c:member"
        | "c:namespace"
        | "c:namespace-pop"
        | "c:namespace-push"
        | "c:struct"
        | "c:type"
        | "c:union"
        | "c:var"
        | "confval"
        | "cpp:alias"
        | "cpp:class"
        | "cpp:concept"
        | "cpp:enum"
        | "cpp:enum-class"
        | "cpp:enum-struct"
        | "cpp:enumerator"
        | "cpp:function"
        | "cpp:member"
        | "cpp:namespace"
        | "cpp:namespace-pop"
        | "cpp:namespace-push"
        | "cpp:struct"
        | "cpp:type"
        | "cpp:union"
        | "cpp:var"
        | "data"
        | "envvar"
        | "event"
        | "exception"
        | "function"
        | "js:class"
        | "js:function"
        | "lean:abbrev"
        | "lean:attribute"
        | "lean:axiom"
        | "lean:class"
        | "lean:constructor"
        | "lean:def"
        | "lean:example"
        | "lean:field"
        | "lean:inductive"
        | "lean:instance"
        | "lean:lemma"
        | "lean:macro"
        | "lean:module"
        | "lean:namespace"
        | "lean:notation"
        | "lean:opaque"
        | "lean:section"
        | "lean:structure"
        | "lean:syntax"
        | "lean:tactic"
        | "lean:theorem"
        | "method"
        | "option"
        | "py:attribute"
        | "py:class"
        | "py:classmethod"
        | "py:data"
        | "py:decorator"
        | "py:decoratormethod"
        | "py:exception"
        | "py:function"
        | "py:method"
        | "py:module"
        | "py:property"
        | "py:staticmethod"
        | "py:type"
        | "rust:associatedconst"
        | "rust:associatedtype"
        | "rust:constant"
        | "rust:enum"
        | "rust:field"
        | "rust:function"
        | "rust:impl"
        | "rust:macro"
        | "rust:method"
        | "rust:module"
        | "rust:static"
        | "rust:struct"
        | "rust:trait"
        | "rust:type"
        | "rust:union"
        | "rust:variant" => {
            let (objtype, sig) = if let Some(stripped) = name.strip_prefix("py:") {
                ("py", format!("py:{stripped} {}", args.trim()))
            } else if let Some(stripped) = name.strip_prefix("c:") {
                ("c", format!("c:{stripped} {}", args.trim()))
            } else if let Some(stripped) = name.strip_prefix("cpp:") {
                ("cpp", format!("cpp:{stripped} {}", args.trim()))
            } else if let Some(stripped) = name.strip_prefix("js:") {
                ("js", format!("js:{stripped} {}", args.trim()))
            } else if let Some(stripped) = name.strip_prefix("rust:") {
                ("rust", format!("rust:{stripped} {}", args.trim()))
            } else if let Some(stripped) = name.strip_prefix("lean:") {
                ("lean", format!("lean:{stripped} {}", args.trim()))
            } else {
                ("std", format!("{name} {}", args.trim()))
            };
            let argument = args.trim();
            let object_name = if objtype == "lean" {
                argument
                    .split(['(', '[', '{', '=', ':'])
                    .next()
                    .map(str::trim)
                    .unwrap_or(argument)
            } else if objtype == "py" {
                argument
                    .split(['(', '[', '=', ':'])
                    .next()
                    .map(str::trim)
                    .unwrap_or(argument)
            } else {
                argument
                    .split(['(', '[', '='])
                    .next()
                    .map(str::trim)
                    .unwrap_or(argument)
            };
            let is_cpp_alias = name == "cpp:alias";
            let sig_text = if is_cpp_alias {
                argument.to_string()
            } else if name == "py:class" {
                format!("class {argument}")
            } else if objtype == "py" || objtype == "std" {
                argument.to_string()
            } else {
                sig.trim().to_string()
            };
            let ids = if name == "confval" {
                format!("confval-{}", normalize_confval_id(argument))
            } else if name == "envvar" {
                format!("envvar-{argument}")
            } else if name == "py:class" && argument.contains('.') {
                argument.to_string()
            } else if name == "py:module" {
                format!("module-{argument}")
            } else if objtype == "py" {
                object_name.to_string()
            } else if name == "option" {
                command_option_id(None, argument.split(',').next().unwrap_or(argument))
            } else if objtype == "std" {
                if name == "event" {
                    format!("event-{}", normalize_id(object_name))
                } else {
                    normalize_confval_id(object_name)
                }
            } else if objtype == "lean" {
                format!("lean-{}", normalize_id(object_name))
            } else if objtype == "rust" {
                let decl_kind = match name.strip_prefix("rust:").unwrap_or("object") {
                    "type" => "type_alias",
                    "associatedconst" => "associated_constant",
                    "associatedtype" => "associated_type",
                    other => other,
                };
                let target_name = argument.split_whitespace().next().unwrap_or(argument);
                format!("rust-{decl_kind}-{}", normalize_id(target_name))
            } else {
                format!("{objtype}-{}", normalize_id(argument))
            };
            let classes = if is_cpp_alias {
                "cpp-alias".to_string()
            } else {
                format!("{objtype} {}", name.replace(':', " "))
            };
            *i_ref += 1;
            let aliases = if is_cpp_alias || name == "confval" || objtype == "std" || objtype == "py" {
                collect_signature_aliases(lines, i_ref, base_indent, &name)
            } else {
                Vec::new()
            };
            let body = parse_object_body(lines, i_ref, base_indent, opts);
            if body.no_typesetting {
                if !body.no_index && !ids.is_empty() {
                    Block::Target {
                        name: String::new(),
                        refuri: String::new(),
                        anonymous: false,
                        explicit_id: Some(ids),
                    }
                } else {
                    Block::Comment(String::new())
                }
            } else {
                Block::ObjectDescription {
                    classes,
                    ids: if body.no_index { String::new() } else { ids },
                    no_contents_entry: body.no_contents_entry,
                    sig_text,
                    aliases,
                    children: body.children,
                }
            }
        }
        "attribute" | "autoattribute" | "autoclass" | "autodata" | "autoexception"
        | "autofunction" | "automethod" | "autosummary" => {
            let title = args.trim().to_string();
            *i_ref += 1;
            let body = parse_object_body(lines, i_ref, base_indent, opts);
            let qualified_attribute = name == "autoattribute" && title.contains('.');
            let qualified_autoclass = name == "autoclass" && title.contains('.');
            let ids = if body.no_index {
                String::new()
            } else if qualified_attribute || qualified_autoclass {
                title.clone()
            } else {
                normalize_id(&title)
            };
            if body.no_typesetting {
                if !ids.is_empty() {
                    Block::Target {
                        name: String::new(),
                        refuri: String::new(),
                        anonymous: false,
                        explicit_id: Some(ids),
                    }
                } else {
                    Block::Comment(String::new())
                }
            } else {
                Block::ObjectDescription {
                    classes: format!("autodoc {}", name),
                    ids,
                    no_contents_entry: body.no_contents_entry,
                    sig_text: if qualified_attribute {
                        title.rsplit('.').next().unwrap_or(&title).to_string()
                    } else if qualified_autoclass {
                        format!("class {title}")
                    } else {
                        format!("py:{name} {title}")
                    },
                    aliases: Vec::new(),
                    children: body.children,
                }
            }
        }
        "class" | "cssclass" | "rst-class" => {
            let classes = args
                .trim()
                .replace(',', " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            *i_ref += 1;
            if let Some(ci) = peek_inner_indent(lines, *i_ref, base_indent) {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                let children = parse_blocks_with_opts(&refs, ci, 0, opts);
                Block::Container { classes, children }
            } else {
                Block::PendingClass(classes)
            }
        }
        "code" | "code-block" | "sourcecode" => {
            let lang = args.trim();
            *i_ref += 1;
            let mut caption = None;
            let mut line_numbers = false;
            let mut j = *i_ref;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j < lines.len()
                && let Some(ind) = leading_spaces(lines[j])
                && ind > base_indent
            {
                while j < lines.len() {
                    let line = lines[j];
                    if line.trim().is_empty() {
                        j += 1;
                        continue;
                    }
                    if leading_spaces(line).unwrap_or(0) < ind {
                        break;
                    }
                    let stripped = &line[ind..];
                    if let Some((key, value)) = field_marker(stripped) {
                        match key.as_str() {
                            "caption" => caption = Some(value.trim().to_string()),
                            "linenos" | "number-lines" => line_numbers = true,
                            "emphasize-lines" | "lineno-start" | "dedent" | "force" | "name"
                            | "class" => {}
                            _ => break,
                        }
                        j += 1;
                    } else {
                        break;
                    }
                }
                *i_ref = j;
            }
            let inner = consume_indented_text(lines, i_ref, base_indent);
            let mut classes = if lang.is_empty() {
                "code".to_string()
            } else {
                format!("code {}", lang)
            };
            if line_numbers {
                classes.push_str(" linenos");
            }
            let text = inner.join("\n");
            let tokens = crate::code_block::tokenize(lang, &text);
            Block::LiteralBlock {
                text,
                classes,
                caption,
                tokens,
            }
        }
        "container" => {
            let classes = args.trim().to_string();
            *i_ref += 1;
            let mut children = Vec::new();
            if let Some(ci) = peek_inner_indent(lines, *i_ref, base_indent) {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                children = parse_blocks_with_opts(&refs, ci, 0, opts);
            }
            Block::Container { classes, children }
        }
        "contents" => {
            let local = content
                .iter()
                .any(|line| field_marker(line.trim()).is_some_and(|(key, _)| key == "local"));
            let depth = content
                .iter()
                .filter_map(|line| field_marker(line.trim()))
                .find_map(|(key, value)| {
                    (key == "depth")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            let backlinks_none = content
                .iter()
                .filter_map(|line| field_marker(line.trim()))
                .any(|(key, value)| {
                    key == "backlinks" && value.trim().eq_ignore_ascii_case("none")
                });
            let custom_classes = content
                .iter()
                .filter_map(|line| field_marker(line.trim()))
                .find_map(|(key, value)| (key == "class").then_some(value))
                .unwrap_or_default()
                .replace(',', " ");
            let title = if args.trim().is_empty() && local {
                None
            } else {
                Some(if args.trim().is_empty() {
                    "Contents".to_string()
                } else {
                    args.trim().to_string()
                })
            };
            let title_id = normalize_id(title.as_deref().unwrap_or("Contents"));
            let mut classes = vec!["contents".to_string()];
            if local {
                classes.push("local".to_string());
            }
            classes.extend(custom_classes.split_whitespace().map(str::to_string));
            classes.push(format!("sphinxdocrs-contents-depth-{depth}"));
            classes.push(format!("sphinxdocrs-contents-id-{title_id}"));
            if backlinks_none {
                classes.push("sphinxdocrs-contents-backlinks-none".to_string());
            }
            *i_ref = content_index;
            Block::Container {
                classes: classes.join(" "),
                children: title
                    .into_iter()
                    .map(|text| Block::Paragraph { text, line: 0 })
                    .collect(),
            }
        }
        "csv-table" => {
            let _title = args.trim().to_string();
            *i_ref += 1;
            let mut header_rows = 0;
            let mut has_external_source = false;
            let mut j = *i_ref;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j < lines.len() && leading_spaces(lines[j]).unwrap_or(0) > base_indent {
                let ind = leading_spaces(lines[j]).unwrap();
                while j < lines.len() {
                    let l = lines[j];
                    if l.trim().is_empty() {
                        j += 1;
                        continue;
                    }
                    if leading_spaces(l).unwrap_or(0) < ind {
                        break;
                    }
                    let stripped = &l[ind..];
                    if let Some((k, v)) = field_marker(stripped) {
                        if k.as_str() == "header-rows" {
                            header_rows = v.trim().parse().unwrap_or(0);
                        } else if matches!(k.as_str(), "file" | "url") {
                            has_external_source = true;
                        }
                        j += 1;
                    } else {
                        break;
                    }
                }
                *i_ref = j;
            }
            let inner = consume_indented_text(lines, i_ref, base_indent);
            if has_external_source && !opts.security.file_insertion_enabled {
                return Block::Warning {
                    line: source_line,
                    message: "\"csv-table\" directive disabled.".to_string(),
                };
            }
            let mut head = Vec::new();
            let mut body = Vec::new();
            for (idx, line) in inner.into_iter().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let cells: Vec<Option<TableCell>> = line
                    .split(',')
                    .map(|cell_text| {
                        Some(TableCell {
                            lines: vec![cell_text.trim().to_string()],
                            morecols: 0,
                            morerows: 0,
                        })
                    })
                    .collect();
                if (idx as u32) < header_rows {
                    head.push(cells);
                } else {
                    body.push(cells);
                }
            }
            let col_count = head
                .first()
                .or_else(|| body.first())
                .map(|r| r.len())
                .unwrap_or(0);
            let cols = vec![10; col_count];
            Block::Table(TableData { cols, head, body })
        }
        "currentmodule" | "py:currentmodule" | "lean:currentnamespace" => {
            *i_ref += 1;
            let _options = consume_indented_text(lines, i_ref, base_indent);
            Block::Comment(String::new())
        }
        "default-role" => {
            *i_ref += 1;
            let name = args.trim();
            Block::DefaultRole((!name.is_empty()).then(|| name.to_owned()))
        }
        "deprecated" | "versionadded" | "versionchanged" | "versiondeprecated"
        | "versionremoved" | "version-added" | "version-changed" | "version-deprecated"
        | "version-removed" => {
            let kind = match name.as_str() {
                "versionadded" | "version-added" => "added",
                "versionchanged" | "version-changed" => "changed",
                "versiondeprecated" | "version-deprecated" | "deprecated" => "deprecated",
                "versionremoved" | "version-removed" => "removed",
                _ => "changed",
            };
            let version = args.trim().to_string();
            *i_ref += 1;
            let mut children = Vec::new();
            if let Some(ci) = peek_inner_indent(lines, *i_ref, base_indent) {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                children = parse_blocks_with_opts(&refs, ci, 0, opts);
            }
            Block::VersionModified {
                kind,
                version,
                children,
            }
        }
        "describe" | "object" => {
            let title = args.trim().to_string();
            *i_ref += 1;
            let body = parse_object_body(lines, i_ref, base_indent, opts);
            if body.no_typesetting {
                Block::Comment(String::new())
            } else {
                Block::ObjectDescription {
                    classes: name.clone(),
                    ids: String::new(),
                    no_contents_entry: body.no_contents_entry,
                    sig_text: title,
                    aliases: Vec::new(),
                    children: body.children,
                }
            }
        }
        "epigraph" => {
            let mut child_blocks: Vec<Block> = Vec::new();
            if !args.is_empty() {
                child_blocks.push(Block::Paragraph {
                    text: args.to_string(),
                    line: 0,
                });
            }
            *i_ref += 1;
            if let Some(ci) = peek_inner_indent(lines, *i_ref, base_indent) {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                let mut more = parse_blocks_with_opts(&refs, ci, 0, opts);
                child_blocks.append(&mut more);
            }
            Block::Epigraph {
                classes: String::new(),
                children: child_blocks,
            }
        }
        "image" | "figure" => {
            let is_figure = name == "figure";
            let uri = args.trim().to_string();
            *i_ref += 1;
            // Consume option lines `:opt: val`.
            let mut alt = None;
            let mut width = None;
            let mut height = None;
            let mut align = None;
            let mut target = None;
            let mut classes = None;
            let mut last_option: Option<String> = None;
            // Skip blank lines before options.
            let mut j = *i_ref;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            let mut body_indent = None;
            if j < lines.len() {
                let ind = leading_spaces(lines[j]).expect("blank image option lines were skipped");
                if ind > base_indent {
                    body_indent = Some(ind);
                    while j < lines.len() {
                        let l = lines[j];
                        if l.trim().is_empty() {
                            break;
                        }
                        if leading_spaces(l).unwrap_or(0) < ind {
                            break;
                        }
                        let stripped = &l[ind..];
                        if let Some((k, v)) = field_marker(stripped.trim_start()) {
                            match k.as_str() {
                                "alt" => alt = Some(v.to_string()),
                                "width" => width = Some(v.to_string()),
                                "height" => height = Some(v.to_string()),
                                "align" => align = Some(v.trim().to_string()),
                                "target" => target = Some(v.trim().to_string()),
                                "class" => classes = Some(v.trim().to_string()),
                                _ => {}
                            }
                            last_option = Some(k);
                            j += 1;
                        } else if leading_spaces(l).is_some_and(|line_indent| line_indent > ind) {
                            let continuation = stripped.trim();
                            if continuation.is_empty() {
                                j += 1;
                                continue;
                            }
                            match last_option.as_deref() {
                                Some("alt") => append_option_continuation(&mut alt, continuation),
                                Some("width") => {
                                    append_option_continuation(&mut width, continuation)
                                }
                                Some("height") => {
                                    append_option_continuation(&mut height, continuation)
                                }
                                Some("align") => {
                                    append_option_continuation(&mut align, continuation)
                                }
                                Some("target") => {
                                    append_option_continuation(&mut target, continuation)
                                }
                                Some("class") => {
                                    append_option_continuation(&mut classes, continuation)
                                }
                                _ => break,
                            }
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    *i_ref = j;
                }
            }
            if !is_figure {
                return Block::Image {
                    uri,
                    alt,
                    width,
                    height,
                    classes: if let Some(align) = align {
                        format!(
                            "align-{align}{}",
                            classes
                                .as_deref()
                                .filter(|value| !value.is_empty())
                                .map(|value| format!(" {value}"))
                                .unwrap_or_default()
                        )
                    } else {
                        classes.unwrap_or_default()
                    },
                    target,
                };
            }
            // Figure body: skip blanks; if indented at `body_indent`,
            // collect lines until dedent and parse them as blocks. The
            // first block becomes the caption, the rest become the legend.
            let mut caption = None;
            let mut legend = Vec::new();
            let mut k = *i_ref;
            while k < lines.len() && lines[k].trim().is_empty() {
                k += 1;
            }
            if k < lines.len() {
                let ind =
                    body_indent.or_else(|| leading_spaces(lines[k]).filter(|n| *n > base_indent));
                if let Some(ind) = ind {
                    let start = k;
                    while k < lines.len() {
                        let l = lines[k];
                        if l.trim().is_empty() {
                            k += 1;
                            continue;
                        }
                        if leading_spaces(l).unwrap_or(0) < ind {
                            break;
                        }
                        k += 1;
                    }
                    let inner = parse_blocks_with_opts(&lines[start..k], ind, 0, opts);
                    *i_ref = k;
                    let mut iter = inner.into_iter();
                    if let Some(first) = iter.next() {
                        if let Block::Paragraph { text, .. } = first {
                            caption = Some(text);
                        } else {
                            legend.push(first);
                        }
                    }
                    for b in iter {
                        legend.push(b);
                    }
                }
            }
            Block::Figure {
                uri,
                alt,
                width,
                height,
                classes: if let Some(align) = align {
                    format!(
                        "align-{align}{}",
                        classes
                            .as_deref()
                            .filter(|value| !value.is_empty())
                            .map(|value| format!(" {value}"))
                            .unwrap_or_default()
                    )
                } else {
                    classes.unwrap_or_default()
                },
                target,
                caption,
                legend,
            }
        }
        "graphviz" => {
            *i_ref = content_index;
            let mut alt = None;
            let mut align = None;
            let mut caption = None;
            let mut classes = Vec::new();
            let mut layout = None;
            let mut code = Vec::new();
            let mut reading_options = true;
            for line in content {
                let trimmed = line.trim();
                if reading_options {
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some((key, value)) = field_marker(trimmed) {
                        match key.as_str() {
                            "alt" => alt = Some(value.to_string()),
                            "align" => align = Some(value.trim().to_string()),
                            "caption" => caption = Some(value.to_string()),
                            "class" => {
                                classes = value
                                    .replace(',', " ")
                                    .split_whitespace()
                                    .map(str::to_string)
                                    .collect();
                            }
                            "layout" | "graphviz_dot" => layout = Some(value.to_string()),
                            _ => {}
                        }
                        continue;
                    }
                    reading_options = false;
                }
                code.push(line);
            }
            Block::Graphviz {
                filename: (!args.trim().is_empty()).then(|| args.trim().to_string()),
                code: code.join("\n"),
                alt,
                align,
                caption,
                classes,
                layout,
            }
        }
        "glossary" => {
            *i_ref += 1;
            let mut children = Vec::new();
            if let Some(ci) = peek_inner_indent(lines, *i_ref, base_indent) {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                children = parse_blocks_with_opts(&refs, ci, 0, opts);
            }
            Block::Container {
                classes: "glossary".to_string(),
                children,
            }
        }
        "highlight" => {
            let lang = args.trim().to_string();
            *i_ref += 1;
            let _inner = consume_indented_text(lines, i_ref, base_indent);
            Block::Comment(format!("highlight: {}", lang))
        }
        "include" => {
            let path = args.trim();
            *i_ref += 1;
            let _inner = consume_indented_text(lines, i_ref, base_indent);
            if !opts.security.file_insertion_enabled {
                return Block::Warning {
                    line: source_line,
                    message: "\"include\" directive disabled.".to_string(),
                };
            }
            if opts.include_depth >= 16 {
                return Block::Warning {
                    line: source_line,
                    message: format!("\"include\" depth limit exceeded for {path:?}"),
                };
            }
            match resolve_rst_include_path(path, opts) {
                Ok(resolved) => {
                    if let Ok(content) = std::fs::read_to_string(&resolved) {
                        let inc_lines: Vec<&str> = content.lines().collect();
                        let child_base = resolved.parent().unwrap_or(opts.base_dir);
                        let child_opts = BlockParseOpts {
                            security: opts.security,
                            base_dir: child_base,
                            include_depth: opts.include_depth + 1,
                        };
                        let blocks = parse_blocks_with_opts(&inc_lines, 0, 0, child_opts);
                        Block::PluginResult(blocks)
                    } else {
                        Block::Comment(format!("include: file not found: {path}"))
                    }
                }
                Err(msg) => Block::Warning {
                    line: source_line,
                    message: format!("\"include\" directive: {msg}"),
                },
            }
        }
        "index" => {
            let spec = args.trim().to_string();
            *i_ref += 1;
            let _inner = consume_indented_text(lines, i_ref, base_indent);
            Block::Comment(format!("index: {}", spec))
        }
        "inheritance-diagram" => {
            *i_ref = content_index;
            let mut parts = 0;
            let mut private_bases = false;
            let mut top_classes = Vec::new();
            let mut include_subclasses = false;
            for line in content {
                if let Some((key, value)) = field_marker(line.trim()) {
                    match key.as_str() {
                        "parts" => parts = value.trim().parse().unwrap_or(0),
                        "private-bases" => private_bases = true,
                        "top-classes" => {
                            top_classes = value
                                .split(',')
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .map(str::to_string)
                                .collect();
                        }
                        "include-subclasses" => include_subclasses = true,
                        _ => {}
                    }
                }
            }
            Block::InheritanceDiagram {
                classes: args.split_whitespace().map(str::to_string).collect(),
                parts,
                private_bases,
                top_classes,
                include_subclasses,
            }
        }
        "literalinclude" => {
            let path = args.trim();
            *i_ref += 1;
            let mut language = String::new();
            let mut j = *i_ref;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j < lines.len() && leading_spaces(lines[j]).unwrap_or(0) > base_indent {
                let ind = leading_spaces(lines[j]).unwrap();
                while j < lines.len() {
                    let l = lines[j];
                    if l.trim().is_empty() {
                        j += 1;
                        continue;
                    }
                    if leading_spaces(l).unwrap_or(0) < ind {
                        break;
                    }
                    let stripped = &l[ind..];
                    if let Some((k, v)) = field_marker(stripped) {
                        if k == "language" {
                            language = v.trim().to_string();
                        }
                        j += 1;
                    } else {
                        break;
                    }
                }
                *i_ref = j;
            }
            let _inner = consume_indented_text(lines, i_ref, base_indent);
            if !opts.security.file_insertion_enabled {
                return Block::Warning {
                    line: source_line,
                    message: "\"literalinclude\" directive disabled.".to_string(),
                };
            }
            match resolve_rst_include_path(path, opts) {
                Ok(resolved) => {
                    if let Ok(content) = std::fs::read_to_string(&resolved) {
                        let classes = if language.is_empty() {
                            "code".to_string()
                        } else {
                            format!("code {language}")
                        };
                        let tokens = crate::code_block::tokenize(&language, &content);
                        Block::LiteralBlock {
                            text: content,
                            classes,
                            caption: None,
                            tokens,
                        }
                    } else {
                        Block::Comment(format!("literalinclude: file not found: {path}"))
                    }
                }
                Err(msg) => Block::Warning {
                    line: source_line,
                    message: format!("\"literalinclude\" directive: {msg}"),
                },
            }
        }
        "list-table" => {
            let _title = args.trim().to_string();
            *i_ref += 1;
            let mut header_rows = 0;
            let mut widths = Vec::new();
            let mut j = *i_ref;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j < lines.len() && leading_spaces(lines[j]).unwrap_or(0) > base_indent {
                let ind = leading_spaces(lines[j]).unwrap();
                while j < lines.len() {
                    let l = lines[j];
                    if l.trim().is_empty() {
                        j += 1;
                        continue;
                    }
                    if leading_spaces(l).unwrap_or(0) < ind {
                        break;
                    }
                    let stripped = &l[ind..];
                    if let Some((k, v)) = field_marker(stripped) {
                        match k.as_str() {
                            "header-rows" => header_rows = v.trim().parse().unwrap_or(0),
                            "widths" => {
                                for w in v.split_whitespace() {
                                    if let Ok(num) = w.parse::<u32>() {
                                        widths.push(num);
                                    }
                                }
                            }
                            _ => {}
                        }
                        j += 1;
                    } else {
                        break;
                    }
                }
                *i_ref = j;
            }
            let content_indent = peek_inner_indent(lines, *i_ref, base_indent);
            let mut raw_rows: Vec<Vec<Vec<String>>> = Vec::new();
            if let Some(ci) = content_indent {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                let blocks = parse_blocks_with_opts(&refs, ci, 0, opts);
                if let Some(Block::BulletList { items, .. }) = blocks.first() {
                    for row_item in items {
                        let mut row_cells = Vec::new();
                        for cell_block in row_item {
                            if let Block::BulletList {
                                items: cell_items, ..
                            } = cell_block
                            {
                                for cell_content in cell_items {
                                    let mut cell_lines = Vec::new();
                                    for b in cell_content {
                                        match b {
                                            Block::Paragraph { text, .. } => {
                                                cell_lines.push(text.clone());
                                            }
                                            Block::Target {
                                                name,
                                                refuri,
                                                anonymous,
                                                ..
                                            } => {
                                                if *anonymous {
                                                    cell_lines.push(format!(".. __ {refuri}"));
                                                } else {
                                                    cell_lines
                                                        .push(format!(".. _{name}: {refuri}"));
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                    row_cells.push(cell_lines);
                                }
                            } else if let Block::Paragraph { text, .. } = cell_block {
                                row_cells.push(vec![text.clone()]);
                            }
                        }
                        raw_rows.push(row_cells);
                    }
                }
            }
            let mut head = Vec::new();
            let mut body = Vec::new();
            for (idx, row_item) in raw_rows.into_iter().enumerate() {
                let cell_options: Vec<Option<TableCell>> = row_item
                    .into_iter()
                    .map(|cell_lines| {
                        Some(TableCell {
                            lines: cell_lines,
                            morecols: 0,
                            morerows: 0,
                        })
                    })
                    .collect();
                if (idx as u32) < header_rows {
                    head.push(cell_options);
                } else {
                    body.push(cell_options);
                }
            }
            let col_count = head
                .first()
                .or_else(|| body.first())
                .map(|r| r.len())
                .unwrap_or(0);
            let cols = if !widths.is_empty() && widths.len() == col_count {
                widths.into_iter().map(|w| w as usize).collect()
            } else {
                vec![10; col_count]
            };
            Block::Table(TableData { cols, head, body })
        }
        "math" => {
            // `.. math:: …` — args (if any) become the first line of the
            // LaTeX body; any following indented block is appended. The
            // body is emitted verbatim into a `<math_block>` and rendered
            // through `mathrenderrs` at HTML time.
            *i_ref += 1;
            let inner = consume_indented_text(lines, i_ref, base_indent);
            let args_t = args.trim();
            let body_joined = inner.join("\n");
            let latex = match (args_t.is_empty(), body_joined.is_empty()) {
                (true, _) => body_joined,
                (false, true) => args_t.to_string(),
                (false, false) => format!("{}\n{}", args_t, body_joined),
            };
            Block::MathBlock { latex }
        }
        "module" => {
            let module = args.trim().to_string();
            *i_ref += 1;
            let _options = consume_indented_text(lines, i_ref, base_indent);
            Block::Target {
                name: module.clone(),
                refuri: String::new(),
                anonymous: false,
                explicit_id: Some(format!("module-{module}")),
            }
        }
        "moduleauthor" => {
            let line = *i_ref as u32 + 1;
            *i_ref += 1;
            Block::Paragraph {
                text: format!("*Module author: {}*", args.trim()),
                line,
            }
        }
        "only" => {
            let tag = args.trim().to_string();
            *i_ref += 1;
            let mut children = Vec::new();
            if let Some(ci) = peek_inner_indent(lines, *i_ref, base_indent) {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                children = parse_blocks_with_opts(&refs, ci, 0, opts);
            }
            Block::Container {
                classes: format!("only {}", tag),
                children,
            }
        }
        "program" => {
            let program = args.trim();
            *i_ref += 1;
            Block::Program((!program.is_empty() && program != "None").then(|| program.to_string()))
        }
        "raw" => {
            let format = args.trim().to_string();
            *i_ref += 1;
            let inner = consume_indented_text(lines, i_ref, base_indent);
            let mut file_opt: Option<String> = None;
            let mut url_opt: Option<String> = None;
            let mut option_lines = 0usize;
            for line in &inner {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = field_marker(trimmed)
                    && matches!(k.as_str(), "file" | "url" | "encoding" | "class")
                {
                    if k == "file" {
                        file_opt = Some(v.trim().to_string());
                    } else if k == "url" {
                        url_opt = Some(v.trim().to_string());
                    }
                    option_lines += 1;
                } else {
                    break;
                }
            }
            if !opts.security.raw_enabled
                || (!opts.security.file_insertion_enabled
                    && (file_opt.is_some() || url_opt.is_some()))
            {
                return Block::Warning {
                    line: source_line,
                    message: "\"raw\" directive disabled.".to_string(),
                };
            }
            let body_text = inner[option_lines..]
                .join("\n")
                .trim_start_matches('\n')
                .to_string();
            if let Some(file_path) = file_opt {
                if !body_text.trim().is_empty() {
                    return Block::SystemMessage {
                        line: source_line,
                        message: "\"raw\" directive may not both specify an external file and have content.".to_string(),
                    };
                }
                match resolve_rst_include_path(&file_path, opts) {
                    Ok(resolved) => match std::fs::read_to_string(&resolved) {
                        Ok(text) => Block::Raw { format, text },
                        Err(err) => Block::SystemMessage {
                            line: source_line,
                            message: format!(
                                "Problems with \"raw\" directive path {file_path:?}: {err}"
                            ),
                        },
                    },
                    Err(msg) => Block::Warning {
                        line: source_line,
                        message: format!("\"raw\" directive: {msg}"),
                    },
                }
            } else if let Some(url) = url_opt {
                Block::Warning {
                    line: source_line,
                    message: format!("\"raw\" directive URL fetching is not supported: {url}"),
                }
            } else {
                Block::Raw {
                    format,
                    text: inner.join("\n"),
                }
            }
        }
        "rst:directive" | "rst:role" => {
            // `.. rst:directive:: sig` / `.. rst:role:: name` (Tier H3c).
            // Mirrors `sphinx.domains.rst.ReSTDirective`/`ReSTRole`:
            // the visible signature is always synthesized as
            // `.. {name}::` (directive) or `:{name}:` (role), regardless
            // of whether the source `sig` used the full `.. name::`
            // syntax or a bare name.
            let objtype = if name == "rst:directive" {
                "directive"
            } else {
                "role"
            };
            let (bare_name, extra_args) = parse_domain_object_sig(args.trim());
            let sig_text = if objtype == "directive" {
                if extra_args.is_empty() {
                    format!(".. {bare_name}::")
                } else {
                    format!(".. {bare_name}:: {extra_args}")
                }
            } else {
                format!(":{bare_name}:")
            };
            let ids = format!("{objtype}-{}", normalize_id(&bare_name));
            let classes = format!("rst {objtype}");
            *i_ref += 1;
            let signature_indent = base_indent
                + if objtype == "directive" {
                    ".. rst:directive:: ".len()
                } else {
                    ".. rst:role:: ".len()
                };
            let mut aliases: Vec<String> = Vec::new();
            let mut next = *i_ref;
            while next < lines.len() {
                if lines[next].trim().is_empty() {
                    next += 1;
                    continue;
                }
                let line = lines[next];
                let indent = leading_spaces(line).unwrap_or(0);
                if indent < signature_indent {
                    break;
                }
                let signature = line[indent..].trim();
                let is_signature = if objtype == "directive" {
                    signature.starts_with(".. ")
                        || (!signature.is_empty() && !signature.chars().any(char::is_whitespace))
                } else {
                    !signature.is_empty() && !signature.chars().any(char::is_whitespace)
                };
                if !is_signature {
                    break;
                }
                let (alias_name, alias_args) = parse_domain_object_sig(signature);
                let is_primary_signature = alias_name == bare_name && alias_args == extra_args;
                let is_duplicate = aliases.iter().any(|alias| {
                    let (existing_name, existing_args) = parse_domain_object_sig(alias);
                    existing_name == alias_name && existing_args == alias_args
                });
                if !is_primary_signature && !is_duplicate {
                    aliases.push(signature.to_string());
                }
                next += 1;
            }
            *i_ref = next;
            let body = parse_object_body(lines, i_ref, base_indent, opts);
            let ids = if body.no_index { String::new() } else { ids };
            if body.no_typesetting {
                if !ids.is_empty() {
                    Block::Target {
                        name: String::new(),
                        refuri: String::new(),
                        anonymous: false,
                        explicit_id: Some(ids),
                    }
                } else {
                    Block::Comment(String::new())
                }
            } else {
                Block::ObjectDescription {
                    classes,
                    ids,
                    no_contents_entry: body.no_contents_entry,
                    sig_text,
                    aliases,
                    children: body.children,
                }
            }
        }
        "rst:directive:option" => {
            let raw_option = args.trim();
            let (option, description, owner) = if let Some(rest) = raw_option.strip_prefix('@') {
                if let Some((owner, option)) = rest.split_once('@') {
                    let (option, description) = option
                        .split_once(':')
                        .map_or((option.trim(), ""), |(option, description)| {
                            (option.trim(), description.trim())
                        });
                    (option, description, Some(owner.trim().to_string()))
                } else {
                    (raw_option, "", None)
                }
            } else {
                let (option, description) = raw_option
                    .split_once(':')
                    .map_or((raw_option, ""), |(option, description)| {
                        (option.trim(), description.trim())
                    });
                (option, description, None)
            };
            let sig_text = if description.is_empty() {
                format!(":{option}:")
            } else {
                format!(":{option}: {description}")
            };
            let ids = if let Some(owner) = owner {
                format!(
                    "directive-option-{}-{}",
                    normalize_id(&owner),
                    normalize_id(option)
                )
            } else {
                format!("directive-option-{}", normalize_id(option))
            };
            *i_ref += 1;
            let aliases = collect_signature_aliases(lines, i_ref, base_indent, &name);
            let body = parse_object_body(lines, i_ref, base_indent, opts);
            let ids = if body.no_index { String::new() } else { ids };
            if body.no_typesetting {
                if !ids.is_empty() {
                    Block::Target {
                        name: String::new(),
                        refuri: String::new(),
                        anonymous: false,
                        explicit_id: Some(ids),
                    }
                } else {
                    Block::Comment(String::new())
                }
            } else {
                Block::ObjectDescription {
                    classes: "rst directive:option".to_string(),
                    ids,
                    no_contents_entry: body.no_contents_entry,
                    sig_text,
                    aliases,
                    children: body.children,
                }
            }
        }
        "rubric" => {
            let title = args.trim().to_string();
            *i_ref += 1;
            Block::Rubric(title)
        }
        "role" => {
            let spec = args.trim();
            if let Some(idx) = spec.find('(') {
                let (r, rest) = spec.split_at(idx);
                let base = rest.trim_matches(|c| c == '(' || c == ')').trim();
                let r = r.trim();
                if !r.is_empty() && !base.is_empty() {
                    let canonical = crate::roles::role(base).unwrap_or_else(|| base.to_lowercase());
                    crate::roles::register_local_role(r, &canonical);
                }
            } else if !spec.is_empty() {
                crate::roles::register_local_role(spec, spec);
            }
            *i_ref += 1;
            let _inner = consume_indented_text(lines, i_ref, base_indent);
            Block::Comment(format!("role: {}", spec))
        }
        "tabularcolumns" => {
            *i_ref += 1;
            let _inner = consume_indented_text(lines, i_ref, base_indent);
            Block::Comment(format!("tabularcolumns: {}", args))
        }
        "toctree" => {
            *i_ref += 1;
            let mut maxdepth: i32 = 0;
            let mut caption: Option<String> = None;
            let mut hidden = false;
            let mut entries: Vec<String> = Vec::new();
            let mut j = *i_ref;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j < lines.len()
                && let Some(ind) = leading_spaces(lines[j])
                && ind > base_indent
            {
                while j < lines.len() {
                    let l = lines[j];
                    if l.trim().is_empty() {
                        j += 1;
                        continue;
                    }
                    if leading_spaces(l).unwrap_or(0) < ind {
                        break;
                    }
                    let stripped = &l[ind..];
                    if let Some((k, v)) = field_marker(stripped) {
                        match k.as_str() {
                            "maxdepth" => maxdepth = v.trim().parse().unwrap_or(0),
                            "caption" => caption = Some(v.trim().to_string()),
                            "hidden" => hidden = true,
                            _ => {}
                        }
                    } else {
                        let entry = stripped.trim();
                        if !entry.is_empty() {
                            entries.push(entry.to_string());
                        }
                    }
                    j += 1;
                }
                *i_ref = j;
            }
            Block::Toctree {
                caption,
                maxdepth,
                hidden,
                entries,
            }
        }
        "todo" => {
            *i_ref += 1;
            let mut children = Vec::new();
            if !args.trim().is_empty() {
                children.push(Block::Paragraph {
                    text: args.trim().to_string(),
                    line: 0,
                });
            }
            if let Some(ci) = peek_inner_indent(lines, *i_ref, base_indent) {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                let mut body = parse_blocks_with_opts(&refs, ci, 0, opts);
                children.append(&mut body);
            }
            Block::GenericAdmonition {
                title: "Todo".to_string(),
                classes: "todo".to_string(),
                children,
            }
        }
        "topic" => {
            let title = if args.trim().is_empty() {
                String::new()
            } else {
                args.trim().to_string()
            };
            *i_ref += 1;
            let mut children = Vec::new();
            if !title.is_empty() {
                children.push(Block::Paragraph {
                    text: title,
                    line: 0,
                });
            }
            if let Some(ci) = peek_inner_indent(lines, *i_ref, base_indent) {
                let inner = consume_indented_lines(lines, i_ref, ci);
                let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
                let mut body = parse_blocks_with_opts(&refs, ci, 0, opts);
                children.append(&mut body);
            }
            Block::Container {
                classes: format!("topic {}", name),
                children,
            }
        }
        _ => {
            // Unknown directive: consult native Rust registry first, then Python plugin registry.
            *i_ref += 1;
            let inner = consume_indented_text(lines, i_ref, base_indent);
            let content_refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
            if let Some(blocks) = crate::plugins::invoke_native_directive(
                &name,
                &args,
                &content_refs,
                opts.security,
                opts.base_dir,
                opts.include_depth,
            ) {
                return Block::PluginResult(blocks);
            }
            let body_text = inner.join("\n");
            if crate::plugins::has_plugin(&name) {
                if let Some(rst) = crate::plugins::invoke_plugin(&name, &args, &body_text) {
                    let rst_lines: Vec<&str> = rst.lines().collect();
                    let blocks = parse_blocks_with_opts(&rst_lines, 0, 0, opts);
                    return Block::PluginResult(blocks);
                }
            }
            Block::SystemMessage {
                line: source_line,
                message: format!("Unknown directive type \"{name}\"."),
            }
        }
    }
}

/// After a directive header line at column `base_indent`, peek at the next
/// non-blank line and return its actual indent if it is greater than base.
fn peek_inner_indent(lines: &[&str], from: usize, base_indent: usize) -> Option<usize> {
    let mut j = from;
    while j < lines.len() && lines[j].trim().is_empty() {
        j += 1;
    }
    if j >= lines.len() {
        return None;
    }
    let ind = leading_spaces(lines[j])?;
    if ind > base_indent { Some(ind) } else { None }
}

/// Consume contiguous lines whose indent ≥ `indent`; return them stripped of
/// `indent` spaces. Skips leading blank lines and stops at the first line at
/// shallower indent. Trims trailing blanks.
fn consume_indented_lines(lines: &[&str], i_ref: &mut usize, indent: usize) -> Vec<String> {
    let mut j = *i_ref;
    while j < lines.len() && lines[j].trim().is_empty() {
        j += 1;
    }
    let mut out: Vec<String> = Vec::new();
    while j < lines.len() {
        let l = lines[j];
        if l.trim().is_empty() {
            out.push(String::new());
            j += 1;
            continue;
        }
        if leading_spaces(l).unwrap_or(0) < indent {
            break;
        }
        out.push(l.to_string());
        j += 1;
    }
    while out.last().map(|s| s.is_empty()).unwrap_or(false) {
        out.pop();
    }
    *i_ref = j;
    out
}

/// Like `consume_indented_lines` but returns lines with their common indent
/// stripped (for literal-block / raw / comment / directive content).
fn consume_indented_text(lines: &[&str], i_ref: &mut usize, base_indent: usize) -> Vec<String> {
    let ci = match peek_inner_indent(lines, *i_ref, base_indent) {
        Some(n) => n,
        None => return Vec::new(),
    };
    let raw = consume_indented_lines(lines, i_ref, ci);
    raw.into_iter()
        .map(|l| if l.is_empty() { l } else { l[ci..].to_string() })
        .collect()
}

fn consume_indented(lines: &[&str], i_ref: &mut usize, base_indent: usize) {
    let _ = consume_indented_text(lines, i_ref, base_indent);
}

// ────────────────────────────────────────────────────────────────────────────
// Tables
// ────────────────────────────────────────────────────────────────────────────

fn parse_table(lines: &[&str], i_ref: &mut usize, base_indent: usize) -> Option<TableData> {
    let i = *i_ref;
    let l = lines[i];
    if !at_indent(l, base_indent) {
        return None;
    }
    let stripped = &l[base_indent..];
    if stripped.starts_with('+') && stripped.chars().all(|c| c == '+' || c == '-') {
        return parse_grid_table(lines, i_ref, base_indent);
    }
    if stripped.starts_with('=') && stripped.chars().all(|c| c == '=' || c == ' ') {
        return parse_simple_table(lines, i_ref, base_indent);
    }
    None
}

fn parse_grid_table(lines: &[&str], i_ref: &mut usize, base_indent: usize) -> Option<TableData> {
    let start = *i_ref;
    // Find table extent: contiguous lines starting with `+` or `|` at base_indent.
    let mut end = start;
    while end < lines.len() {
        let l = lines[end];
        if l.trim().is_empty() {
            break;
        }
        if !at_indent(l, base_indent) {
            break;
        }
        let stripped = &l[base_indent..];
        let first = stripped.chars().next()?;
        if first != '+' && first != '|' {
            break;
        }
        end += 1;
    }
    if end - start < 3 {
        return None;
    }

    // Build the table block as owned strings, all padded to the same width.
    let raw: Vec<&str> = (start..end).map(|k| &lines[k][base_indent..]).collect();
    let width = raw.iter().map(|s| s.len()).max().unwrap_or(0);
    let mut block: Vec<Vec<u8>> = raw
        .iter()
        .map(|s| {
            let mut v = s.as_bytes().to_vec();
            if v.len() < width {
                v.resize(width, b' ');
            }
            v
        })
        .collect();
    let bottom_row = block.len() - 1;
    let right_col = width - 1;
    if block[0][0] != b'+' || block[0][right_col] != b'+' {
        return None;
    }
    if block[bottom_row][0] != b'+' || block[bottom_row][right_col] != b'+' {
        return None;
    }

    // Detect head/body separator (row of `=` on a separator line) and
    // rewrite it in-place as `-` chars so the scan_cell algorithm can
    // treat body cells uniformly (matches docutils tableparser).
    let mut head_body_sep: Option<usize> = None;
    for i in 1..bottom_row {
        if block[i][0] == b'+' {
            let mut has_eq = false;
            let mut ok = true;
            for c in 1..right_col {
                match block[i][c] {
                    b'=' => has_eq = true,
                    b'-' | b'+' => {}
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && has_eq {
                head_body_sep = Some(i);
                for c in 0..width {
                    if block[i][c] == b'=' {
                        block[i][c] = b'-';
                    }
                }
                break;
            }
        }
    }

    // BFS scan_cell starting from (0, 0).
    use std::collections::BTreeSet;
    let mut rowseps: BTreeSet<usize> = BTreeSet::new();
    let mut colseps: BTreeSet<usize> = BTreeSet::new();
    rowseps.insert(0);
    colseps.insert(0);
    let mut cells: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut done: Vec<i64> = vec![-1; width];

    let scan_up =
        |top: usize, left: usize, bottom: usize, block: &Vec<Vec<u8>>| -> Option<Vec<usize>> {
            let mut rs = Vec::new();
            let mut i = bottom;
            while i > top + 1 {
                i -= 1;
                match block[i][left] {
                    b'+' => rs.push(i),
                    b'|' => {}
                    _ => return None,
                }
            }
            Some(rs)
        };
    let scan_left = |top: usize,
                     left: usize,
                     bottom: usize,
                     right: usize,
                     block: &Vec<Vec<u8>>|
     -> Option<(Vec<usize>, Vec<usize>)> {
        let mut cs = Vec::new();
        let line = &block[bottom];
        let mut found_sep_eq = false;
        for i in (left + 1..right).rev() {
            match line[i] {
                b'+' => cs.push(i),
                b'-' => {}
                b'=' => {
                    found_sep_eq = true;
                }
                _ => return None,
            }
        }
        if line[left] != b'+' {
            return None;
        }
        let rs = scan_up(top, left, bottom, block)?;
        let _ = found_sep_eq;
        Some((rs, cs))
    };
    let scan_down = |top: usize,
                     left: usize,
                     right: usize,
                     block: &Vec<Vec<u8>>,
                     bottom_row: usize|
     -> Option<(usize, Vec<usize>, Vec<usize>)> {
        let mut rs = Vec::new();
        for i in top + 1..=bottom_row {
            match block[i][right] {
                b'+' => {
                    rs.push(i);
                    if let Some((newrs, cs)) = scan_left(top, left, i, right, block) {
                        rs.extend(newrs);
                        return Some((i, rs, cs));
                    }
                }
                b'|' => {}
                _ => return None,
            }
        }
        None
    };
    let scan_right = |top: usize,
                      left: usize,
                      block: &Vec<Vec<u8>>,
                      bottom_row: usize,
                      right_col: usize|
     -> Option<(usize, usize, Vec<usize>, Vec<usize>)> {
        let mut cs = Vec::new();
        let line = &block[top];
        for i in left + 1..=right_col {
            match line[i] {
                b'+' => {
                    cs.push(i);
                    if let Some((bottom, rs, newcs)) = scan_down(top, left, i, block, bottom_row) {
                        cs.extend(newcs);
                        return Some((bottom, i, rs, cs));
                    }
                }
                b'-' => {}
                _ => return None,
            }
        }
        None
    };

    let mut corners: Vec<(usize, usize)> = vec![(0, 0)];
    while !corners.is_empty() {
        let (top, left) = corners.remove(0);
        if top == bottom_row || left == right_col || (top as i64) <= done[left] {
            continue;
        }
        let result = scan_right(top, left, &block, bottom_row, right_col);
        let Some((bottom, right, rs, cs)) = result else {
            continue;
        };
        for r in &rs {
            rowseps.insert(*r);
        }
        for c in &cs {
            colseps.insert(*c);
        }
        rowseps.insert(top);
        rowseps.insert(bottom);
        colseps.insert(left);
        colseps.insert(right);
        // mark_done: columns left..right consumed down to bottom-1.
        for col in left..right {
            done[col] = (bottom as i64) - 1;
        }
        cells.push((top, left, bottom, right));
        corners.push((top, right));
        corners.push((bottom, left));
        corners.sort();
    }

    let rowseps_v: Vec<usize> = rowseps.into_iter().collect();
    let colseps_v: Vec<usize> = colseps.into_iter().collect();
    if rowseps_v.len() < 2 {
        return None;
    }
    let rowindex: std::collections::HashMap<usize, usize> =
        rowseps_v.iter().enumerate().map(|(i, &r)| (r, i)).collect();
    let colindex: std::collections::HashMap<usize, usize> =
        colseps_v.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    let col_widths: Vec<usize> = (1..colseps_v.len())
        .map(|i| colseps_v[i] - colseps_v[i - 1] - 1)
        .collect();
    let num_rows = rowseps_v.len() - 1;
    let num_cols = colseps_v.len() - 1;
    let mut grid: Vec<Vec<Option<TableCell>>> = (0..num_rows)
        .map(|_| (0..num_cols).map(|_| None).collect())
        .collect();
    for (top, left, bottom, right) in cells {
        let rownum = *rowindex.get(&top)?;
        let colnum = *colindex.get(&left)?;
        let rownum_b = *rowindex.get(&bottom)?;
        let colnum_r = *colindex.get(&right)?;
        let morerows = rownum_b - rownum - 1;
        let morecols = colnum_r - colnum - 1;
        // Extract cell content: rows top+1..bottom, cols left+1..right.
        let mut cell_lines: Vec<String> = Vec::new();
        for r in top + 1..bottom {
            let slice = &block[r][left + 1..right];
            let s = std::str::from_utf8(slice)
                .unwrap_or("")
                .trim_end()
                .to_string();
            cell_lines.push(s);
        }
        // Dedent: compute min leading spaces of non-empty lines.
        let min_indent = cell_lines
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take_while(|&c| c == ' ').count())
            .min()
            .unwrap_or(0);
        if min_indent > 0 {
            for s in cell_lines.iter_mut() {
                if s.len() >= min_indent {
                    *s = s[min_indent..].to_string();
                }
            }
        }
        // Strip leading/trailing blank lines.
        while cell_lines.first().is_some_and(|s| s.is_empty()) {
            cell_lines.remove(0);
        }
        while cell_lines.last().is_some_and(|s| s.is_empty()) {
            cell_lines.pop();
        }
        grid[rownum][colnum] = Some(TableCell {
            lines: cell_lines,
            morecols: morecols as u32,
            morerows: morerows as u32,
        });
    }
    // Split into head/body by head_body_sep row index.
    let (head, body) = match head_body_sep {
        Some(hsep) => {
            let hi = *rowindex.get(&hsep).unwrap_or(&0);
            let mut h = grid;
            let b = h.split_off(hi);
            (h, b)
        }
        None => (Vec::new(), grid),
    };

    *i_ref = end;
    Some(TableData {
        cols: col_widths,
        head,
        body,
    })
}

fn parse_simple_table(lines: &[&str], i_ref: &mut usize, base_indent: usize) -> Option<TableData> {
    let start = *i_ref;
    let top = &lines[start][base_indent..];
    // Column spans from top: runs of `=` separated by spaces.
    let mut cols: Vec<(usize, usize)> = Vec::new();
    let bytes = top.as_bytes();
    let mut k = 0;
    while k < bytes.len() {
        if bytes[k] == b'=' {
            let s = k;
            while k < bytes.len() && bytes[k] == b'=' {
                k += 1;
            }
            cols.push((s, k));
        } else {
            k += 1;
        }
    }
    let col_widths: Vec<usize> = cols.iter().map(|(s, e)| e - s).collect();
    // Find next `===` line: that ends the header (if there's more before bottom)
    // or the table bottom.
    let mut sep_indices: Vec<usize> = Vec::new();
    let mut j = start + 1;
    while j < lines.len() {
        let l = lines[j];
        if l.trim().is_empty() {
            break;
        }
        if !at_indent(l, base_indent) {
            break;
        }
        let stripped = &l[base_indent..];
        if stripped.starts_with('=') && stripped.chars().all(|c| c == '=' || c == ' ') {
            sep_indices.push(j);
        }
        j += 1;
    }
    if sep_indices.is_empty() {
        return None;
    }
    let end_line = *sep_indices.last().unwrap();
    let split_row = |row: &str| -> Vec<Option<TableCell>> {
        let mut cells = Vec::with_capacity(col_widths.len());
        for (idx, &(s, e)) in cols.iter().enumerate() {
            let cell = if idx + 1 == cols.len() {
                row.get(s..).unwrap_or("").to_string()
            } else {
                row.get(s..e).unwrap_or("").to_string()
            };
            let trimmed = cell.trim().to_string();
            cells.push(Some(TableCell {
                lines: if trimmed.is_empty() {
                    Vec::new()
                } else {
                    vec![trimmed]
                },
                morecols: 0,
                morerows: 0,
            }));
        }
        cells
    };
    let (head, body): (Vec<Vec<Option<TableCell>>>, Vec<Vec<Option<TableCell>>>) =
        if sep_indices.len() >= 2 {
            let head_end = sep_indices[0];
            let mut head_rows = Vec::new();
            for k in start + 1..head_end {
                let l = lines[k];
                head_rows.push(split_row(&l[base_indent..]));
            }
            let mut body_rows = Vec::new();
            for k in head_end + 1..end_line {
                let l = lines[k];
                body_rows.push(split_row(&l[base_indent..]));
            }
            (head_rows, body_rows)
        } else {
            let mut body_rows = Vec::new();
            for k in start + 1..end_line {
                let l = lines[k];
                body_rows.push(split_row(&l[base_indent..]));
            }
            (Vec::new(), body_rows)
        };
    *i_ref = end_line + 1;
    Some(TableData {
        cols: col_widths,
        head,
        body,
    })
}

// ────────────────────────────────────────────────────────────────────────────
// Substitution pre-scan
// ────────────────────────────────────────────────────────────────────────────

fn collect_substitutions(lines: &[&str], out: &mut HashMap<String, String>) {
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if let Some(rest) = l.strip_prefix(".. ") {
            if let Some((name, dir_rest)) = parse_substitution_head(rest) {
                if let Some((directive, dargs)) = split_directive(dir_rest) {
                    if directive == "replace" {
                        let text = if dargs.is_empty() {
                            // Consume indented content.
                            let mut j = i + 1;
                            let mut text_lines: Vec<String> = Vec::new();
                            while j < lines.len() && lines[j].trim().is_empty() {
                                j += 1;
                            }
                            if j < lines.len() {
                                if let Some(ind) = leading_spaces(lines[j]) {
                                    if ind > 0 {
                                        while j < lines.len() {
                                            let ll = lines[j];
                                            if ll.trim().is_empty() {
                                                break;
                                            }
                                            if leading_spaces(ll).unwrap_or(0) < ind {
                                                break;
                                            }
                                            text_lines.push(ll[ind..].to_string());
                                            j += 1;
                                        }
                                    }
                                }
                            }
                            text_lines.join("\n")
                        } else {
                            dargs.to_string()
                        };
                        out.insert(name, text);
                    }
                }
            }
        }
        i += 1;
    }
}

// ────────────────────────────────────────────────────────────────────────────
// Emit
// ────────────────────────────────────────────────────────────────────────────

fn emit_inline_block(tree: &mut Doctree, parent: NodeId, block: InlineBlock) {
    enum Task {
        Enter(NodeId, InlineBlock),
    }

    let mut tasks = vec![Task::Enter(parent, block)];
    while let Some(Task::Enter(parent, block)) = tasks.pop() {
        let (kind, children) = match block {
            InlineBlock::Text(text) => {
                tree.append(parent, NodeKind::Text(text));
                continue;
            }
            InlineBlock::Emphasis(children) => (NodeKind::Emphasis, children),
            InlineBlock::Strong(children) => (NodeKind::Strong, children),
            InlineBlock::Literal(children) => (NodeKind::Literal, children),
            InlineBlock::TitleReference(children) => (NodeKind::TitleReference, children),
            InlineBlock::Inline { classes, children } => (NodeKind::Inline { classes }, children),
        };
        let node = tree.append(parent, kind);
        for child in children.into_iter().rev() {
            tasks.push(Task::Enter(node, child));
        }
    }
}

#[cfg(test)]
mod rich_paragraph_tests {
    use super::*;

    #[test]
    fn indentation_helpers_handle_blank_and_short_lines() {
        assert!(at_indent("", 2));
        assert!(!at_indent("x", 2));
        assert!(!at_indent("x", 1));
        assert!(at_indent(" x", 1));

        let security = crate::cli::ParserOptions::default();
        let opts = BlockParseOpts {
            security: &security,
            base_dir: std::path::Path::new("."),
            include_depth: 0,
        };
        assert!(parse_blocks_with_opts(&["outdented"], 2, 0, opts).is_empty());
    }

    #[test]
    fn expand_tabs_uses_eight_column_stops_and_resets_after_newlines() {
        assert_eq!(expand_tabs("plain text").as_ref(), "plain text");
        assert_eq!(
            expand_tabs("a\tb\n12345678\tend").as_ref(),
            "a       b\n12345678        end"
        );
    }

    #[test]
    fn normalize_target_placement_handles_section_boundaries() {
        fn append_section(tree: &mut Doctree, parent: NodeId, id: &str) -> NodeId {
            tree.append(
                parent,
                NodeKind::Section {
                    ids: id.into(),
                    names: String::new(),
                    classes: String::new(),
                },
            )
        }

        fn append_container(tree: &mut Doctree, parent: NodeId) -> NodeId {
            tree.append(
                parent,
                NodeKind::Container {
                    classes: String::new(),
                },
            )
        }

        let mut tree = Doctree::new_document("targets.rst");
        let root = tree.root();

        let movable_parent = append_container(&mut tree, root);
        let first = append_section(&mut tree, movable_parent, "first");
        tree.append(first, NodeKind::Title);
        let target = tree.append(
            first,
            NodeKind::Target {
                ids: "target".into(),
                names: "target".into(),
                refuri: String::new(),
                anonymous: false,
            },
        );
        let second = append_section(&mut tree, movable_parent, "second");
        tree.append(second, NodeKind::Title);

        let empty_parent = append_container(&mut tree, root);
        let empty_first = append_section(&mut tree, empty_parent, "empty-first");
        let empty_second = append_section(&mut tree, empty_parent, "empty-second");
        tree.append(empty_second, NodeKind::Title);

        let external_parent = append_container(&mut tree, root);
        let external_target = tree.append(
            external_parent,
            NodeKind::Target {
                ids: "external".into(),
                names: "external".into(),
                refuri: "https://example.test".into(),
                anonymous: false,
            },
        );
        let external_section = append_section(&mut tree, external_parent, "external-section");
        tree.append(external_section, NodeKind::Title);

        let nested_external_parent = append_container(&mut tree, root);
        let nested_external_section =
            append_section(&mut tree, nested_external_parent, "nested-external");
        tree.append(nested_external_section, NodeKind::Title);
        let nested_external_target = tree.append(
            nested_external_section,
            NodeKind::Target {
                ids: "nested-external".into(),
                names: "nested-external".into(),
                refuri: "https://example.test/section".into(),
                anonymous: false,
            },
        );
        let nested_next_section =
            append_section(&mut tree, nested_external_parent, "nested-next");
        tree.append(nested_next_section, NodeKind::Title);

        let non_section_parent = append_container(&mut tree, root);
        let section = append_section(&mut tree, non_section_parent, "followed-by-paragraph");
        tree.append(section, NodeKind::Title);
        tree.append(non_section_parent, NodeKind::Paragraph);

        normalize_target_placement(&mut tree);

        assert_eq!(tree.node(first).children.len(), 1);
        assert_eq!(tree.node(second).children[0], target);
        assert!(tree.node(empty_first).children.is_empty());
        assert_eq!(tree.node(empty_parent).children[0], empty_first);
        assert_eq!(tree.node(external_parent).children[0], external_target);
        assert_eq!(tree.node(external_parent).children[1], external_section);
        assert_eq!(
            tree.node(nested_external_section).children[1],
            nested_external_target
        );
    }

    #[test]
    fn reference_heads_accept_valid_labels_and_reject_malformed_forms() {
        assert_eq!(
            parse_footnote_head("[note] body"),
            Some(("note".into(), "body"))
        );
        assert_eq!(parse_footnote_head("[note]"), Some(("note".into(), "")));
        assert_eq!(parse_footnote_head("[] body"), None);
        assert_eq!(parse_footnote_head("[note]body"), None);
        assert_eq!(parse_footnote_head("[note"), None);
        assert_eq!(parse_footnote_head(" [note] body"), None);

        assert!(!is_citation_label(""));
        assert!(!is_citation_label("#"));
        assert!(!is_citation_label("*"));
        assert!(!is_citation_label("#named"));
        assert!(!is_citation_label("123"));
        assert!(is_citation_label("Knuth1986"));
        assert!(is_citation_label("١"));

        assert_eq!(
            parse_target_inline("__ https://example.test"),
            Some((String::new(), "https://example.test".into(), true))
        );
        assert_eq!(
            parse_target_inline("__: https://example.test"),
            Some((String::new(), "https://example.test".into(), true))
        );
        assert_eq!(parse_target_inline("__"), None);
        assert_eq!(
            parse_target_inline("_name: target"),
            Some(("name".into(), "target".into(), false))
        );
        assert_eq!(
            parse_target_inline("_`name`: target"),
            Some(("name".into(), "target".into(), false))
        );
        assert_eq!(parse_target_inline("_`name: target"), None);
        assert_eq!(parse_target_inline("_bad<name>: target"), None);
        assert_eq!(parse_target_inline("_: target"), None);
        assert_eq!(parse_target_inline("_name"), None);

        assert_eq!(
            parse_substitution_head("|name| tail"),
            Some(("name".into(), "tail"))
        );
        assert_eq!(parse_substitution_head("|| tail"), None);
        assert_eq!(parse_substitution_head("|name"), None);
        assert_eq!(parse_substitution_head("name"), None);
    }

    #[test]
    fn generated_ids_reidentify_a_local_target_matching_its_sibling_section() {
        let mut tree = Doctree::new_document("target.rst");
        let root = tree.root();
        let target = tree.append(
            root,
            NodeKind::Target {
                ids: "same-section".into(),
                names: "same-section".into(),
                refuri: String::new(),
                anonymous: false,
            },
        );
        let section = tree.append(
            root,
            NodeKind::Section {
                ids: "same-section".into(),
                names: "same-section".into(),
                classes: String::new(),
            },
        );

        assign_generated_ids(&mut tree, false);

        let target_id = match &tree.node(target).kind {
            NodeKind::Target { ids, .. } => ids.as_str(),
            _ => panic!("target node must remain a target"),
        };
        let section_id = match &tree.node(section).kind {
            NodeKind::Section { ids, .. } => ids.as_str(),
            _ => panic!("section node must remain a section"),
        };
        assert_eq!(target_id, "id1");
        assert_eq!(section_id, "same-section");
    }

    #[test]
    fn generated_ids_replace_duplicate_sections_with_external_first_children() {
        let mut tree = Doctree::new_document("target.rst");
        let root = tree.root();
        let first = tree.append(
            root,
            NodeKind::Section {
                ids: "same-section".into(),
                names: "same-section".into(),
                classes: String::new(),
            },
        );
        let second = tree.append(
            root,
            NodeKind::Section {
                ids: "same-section".into(),
                names: "same-section".into(),
                classes: String::new(),
            },
        );
        let target = tree.append(
            second,
            NodeKind::Target {
                ids: "external".into(),
                names: "external".into(),
                refuri: "https://example.test/".into(),
                anonymous: false,
            },
        );

        assign_generated_ids(&mut tree, true);

        let first_id = match &tree.node(first).kind {
            NodeKind::Section { ids, .. } => ids.as_str(),
            _ => panic!("section node must remain a section"),
        };
        let second_id = match &tree.node(second).kind {
            NodeKind::Section { ids, .. } => ids.as_str(),
            _ => panic!("section node must remain a section"),
        };
        let target_id = match &tree.node(target).kind {
            NodeKind::Target { ids, .. } => ids.as_str(),
            _ => panic!("target node must remain a target"),
        };
        assert_eq!(first_id, "same-section");
        assert_eq!(second_id, "id1");
        assert_eq!(target_id, "external");
    }

    #[test]
    fn definition_lists_stop_before_outdented_siblings() {
        let security = crate::cli::ParserOptions::default();
        let opts = BlockParseOpts {
            security: &security,
            base_dir: std::path::Path::new("."),
            include_depth: 0,
        };
        let lines = ["  First", "      definition", "  Second", "outdent"];
        let mut i = 0;
        let parsed = parse_def_list(&lines, &mut i, 2, opts);
        assert!(parsed.is_some());
        assert_eq!(i, 2);

        let lines = ["  Term", "outdent"];
        let mut i = 0;
        let parsed = parse_def_list(&lines, &mut i, 2, opts);
        assert!(parsed.is_none());
        assert_eq!(i, 0);

        let lines = ["  :Field: value", "outdent"];
        let mut i = 0;
        let parsed = parse_field_list(&lines, &mut i, 2, opts);
        assert!(parsed.is_some());
        assert_eq!(i, 1);
    }

    #[test]
    fn rich_paragraph_emits_nested_inline_nodes() {
        let mut tree = Doctree::new_document("<test>");
        let root = tree.root();
        let mut ctx = ParseCtx {
            subs: HashMap::new(),
            anon_target_count: 0,
            anon_target_uris: Vec::new(),
            footnote_count: 0,
            citation_count: 0,
            current_program: None,
            current_line: 0,
            show_docutils_links: true,
            sphinx_compat: false,
            unknown_cite_roles_are_errors: false,
            unknown_roles: Vec::new(),
            inline_ref_sites: Vec::new(),
            security: crate::cli::ParserOptions::default(),
            base_dir: std::path::PathBuf::from("."),
        };
        emit_block(
            &mut tree,
            root,
            &mut ctx,
            Block::RichParagraph {
                line: 0,
                children: vec![
                    InlineBlock::Text("before ".to_string()),
                    InlineBlock::Emphasis(vec![InlineBlock::Text("inside".to_string())]),
                ],
            },
        );
        let paragraph = tree.node(root).children[0];
        assert!(matches!(tree.node(paragraph).kind, NodeKind::Paragraph));
        let NodeKind::Text(before) = &tree.node(tree.node(paragraph).children[0]).kind else {
            panic!("paragraph text should be emitted as a text node");
        };
        assert_eq!(before, "before ");
        let emphasis = tree.node(paragraph).children[1];
        assert!(matches!(tree.node(emphasis).kind, NodeKind::Emphasis));
        let NodeKind::Text(inside) = &tree.node(tree.node(emphasis).children[0]).kind else {
            panic!("emphasis text should be emitted as a text node");
        };
        assert_eq!(inside, "inside");
    }

    #[test]
    fn inline_literal_preserves_backslashes() {
        let input = "``\\addto\\captions``";
        assert_eq!(preprocess_escapes(input).text, input);
    }

    #[test]
    fn figure_alt_option_collects_indented_continuation_lines() {
        let tree = parse_rst_for_sphinx(
            ".. figure:: image.png\n   :alt: HTML result of documenting a Python function\n         with cross-references\n\n   Figure caption.\n",
            "index",
            TitlePromotion::Preserve,
            true,
        );
        let alt = (0..tree.nodes_len()).find_map(|id| match &tree.node(id).kind {
            NodeKind::Image { alt, .. } => alt.clone(),
            _ => None,
        });

        assert_eq!(
            alt.as_deref(),
            Some("HTML result of documenting a Python function with cross-references")
        );
        assert!(
            (0..tree.nodes_len()).any(|id| matches!(&tree.node(id).kind, NodeKind::Caption))
        );
    }

    #[test]
    fn cve_role_uses_cve_org_and_preserves_fragments() {
        let tree = parse_rst("See :cve:`2020-10735#details`.\n");
        let reference = (0..tree.nodes_len())
            .find_map(|id| match &tree.node(id).kind {
                NodeKind::Reference { name, refuri, .. } if refuri.contains("CVERecord") => {
                    Some((name.as_str(), refuri.as_str()))
                }
                _ => None,
            })
            .expect("CVE role should create an external reference");
        assert_eq!(reference.0, "CVE 2020-10735");
        assert_eq!(
            reference.1,
            "https://www.cve.org/CVERecord?id=CVE-2020-10735#details"
        );
    }

    #[test]
    fn docutils_external_roles_use_their_configured_pages() {
        let tree = parse_rst(
            "See :dupage:`ref <roles>`, :duref:`ref <paragraphs>`, :dudir:`directives`, and :durole:`emphasis`.\n",
        );
        let uris: Vec<_> = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
                _ => None,
            })
            .collect();
        assert!(uris.contains(&"https://docutils.sourceforge.io/docs/ref/rst/roles.html"));
        assert!(
            uris.contains(&"https://docutils.sourceforge.io/docs/ref/rst/restructuredtext.html#paragraphs")
        );
        assert!(
            uris.contains(&"https://docutils.sourceforge.io/docs/ref/rst/directives.html#directives")
        );
        assert!(uris.contains(&"https://docutils.sourceforge.io/docs/ref/rst/roles.html#emphasis"));
    }

    #[test]
    fn enumerator_on_wrapped_paragraph_line_is_not_a_nested_list() {
        let tree = parse_rst("* A long paragraph (Feb.\n  2014) and earlier.\n");
        fn contains_enumerated_list(tree: &Doctree, id: NodeId) -> bool {
            matches!(&tree.node(id).kind, NodeKind::EnumeratedList { .. })
                || tree
                    .node(id)
                    .children
                    .iter()
                    .any(|child| contains_enumerated_list(tree, *child))
        }

        assert!(collect_text(&tree, tree.root()).contains("2014) and earlier"));
        assert!(!contains_enumerated_list(&tree, tree.root()));
    }

    #[test]
    fn todo_admonitions_reserve_generated_ids_before_footnotes() {
        let tree = parse_rst_for_sphinx(
            "`Write the docs`__.\n\n.. __: https://example.test\n\nSource [#]_.\n\n.. todo:: First\n\n.. todo:: Second\n\n.. todo:: Third\n\n.. [#] Footnote.\n",
            "index",
            TitlePromotion::Preserve,
            true,
        );
        fn collect_ids(
            tree: &Doctree,
            id: NodeId,
            target_ids: &mut Vec<String>,
            footnote_refids: &mut Vec<String>,
            footnote_ids: &mut Vec<String>,
        ) {
            match &tree.node(id).kind {
                NodeKind::Target { ids, anonymous: true, .. } if !ids.is_empty() => {
                    target_ids.push(ids.clone());
                }
                NodeKind::FootnoteReference { refid, .. } => footnote_refids.push(refid.clone()),
                NodeKind::Footnote { ids, .. } => footnote_ids.push(ids.clone()),
                _ => {}
            }
            for child in &tree.node(id).children {
                collect_ids(tree, *child, target_ids, footnote_refids, footnote_ids);
            }
        }

        let (mut target_ids, mut footnote_refids, mut footnote_ids) =
            (Vec::new(), Vec::new(), Vec::new());
        collect_ids(
            &tree,
            tree.root(),
            &mut target_ids,
            &mut footnote_refids,
            &mut footnote_ids,
        );
        assert_eq!(target_ids, ["id1", "id3", "id4", "id5"]);
        assert_eq!(footnote_refids, ["id6"]);
        assert_eq!(footnote_ids, ["id6"]);
    }

    #[test]
    fn rich_paragraph_emits_deep_inline_tree_without_recursion() {
        let mut children = vec![InlineBlock::Text("deep".to_string())];
        for _ in 0..10_000 {
            children = vec![InlineBlock::Emphasis(children)];
        }

        let mut tree = Doctree::new_document("<test>");
        let root = tree.root();
        let mut ctx = ParseCtx {
            subs: HashMap::new(),
            anon_target_count: 0,
            anon_target_uris: Vec::new(),
            footnote_count: 0,
            citation_count: 0,
            current_program: None,
            current_line: 0,
            show_docutils_links: true,
            sphinx_compat: false,
            unknown_cite_roles_are_errors: false,
            unknown_roles: Vec::new(),
            inline_ref_sites: Vec::new(),
            security: crate::cli::ParserOptions::default(),
            base_dir: std::path::PathBuf::from("."),
        };
        emit_block(
            &mut tree,
            root,
            &mut ctx,
            Block::RichParagraph { children, line: 0 },
        );

        let paragraph = tree.node(root).children[0];
        let mut node = tree.node(paragraph).children[0];
        for _ in 0..10_000 {
            assert!(matches!(tree.node(node).kind, NodeKind::Emphasis));
            node = tree.node(node).children[0];
        }
        let NodeKind::Text(text) = &tree.node(node).kind else {
            panic!("deep inline tree should end in a text node");
        };
        assert_eq!(text, "deep");
    }

    #[test]
    fn grid_table_parser_rejects_missing_corner_pluses() {
        let top_border = ["|---+", "| x |", "+---+"];
        let mut i = 0;
        assert!(parse_grid_table(&top_border, &mut i, 0).is_none());
        assert_eq!(i, 0);

        let bottom_border = ["+---+", "| x |", "|---+"];
        let mut i = 0;
        assert!(parse_grid_table(&bottom_border, &mut i, 0).is_none());
        assert_eq!(i, 0);
    }
}

fn emit_block(tree: &mut Doctree, parent: NodeId, ctx: &mut ParseCtx, block: Block) {
    let mut tasks = vec![(parent, block)];
    while let Some((parent, block)) = tasks.pop() {
        match block {
            Block::Paragraph { text, line } => {
                let prev_line = ctx.current_line;
                ctx.current_line = line;
                let p = tree.append(parent, NodeKind::Paragraph);
                parse_inline(tree, p, ctx, &text);
                ctx.current_line = prev_line;
            }
            Block::RichParagraph { children, line } => {
                let prev_line = ctx.current_line;
                ctx.current_line = line;
                let p = tree.append(parent, NodeKind::Paragraph);
                for child in children {
                    emit_inline_block(tree, p, child);
                }
                ctx.current_line = prev_line;
            }
            Block::BulletList { bullet, items } => {
                let list = tree.append(parent, NodeKind::BulletList { bullet });
                for item in items {
                    let li = tree.append(list, NodeKind::ListItem);
                    for b in item.into_iter().rev() {
                        tasks.push((li, b));
                    }
                }
            }
            Block::EnumeratedList {
                enumtype,
                prefix,
                suffix,
                start,
                items,
            } => {
                let list = tree.append(
                    parent,
                    NodeKind::EnumeratedList {
                        enumtype,
                        prefix,
                        suffix,
                        start,
                    },
                );
                for item in items {
                    let li = tree.append(list, NodeKind::ListItem);
                    for b in item.into_iter().rev() {
                        tasks.push((li, b));
                    }
                }
            }
            Block::DefinitionList { items } => {
                let dl = tree.append(parent, NodeKind::DefinitionList);
                for it in items {
                    let dli = tree.append(dl, NodeKind::DefinitionListItem);
                    for (term_text, classifier) in it.terms {
                        let term = tree.append(dli, NodeKind::Term);
                        parse_inline(tree, term, ctx, &term_text);
                        if let Some(classifier) = classifier {
                            let cl = tree.append(dli, NodeKind::Classifier);
                            parse_inline(tree, cl, ctx, &classifier);
                        }
                    }
                    let d = tree.append(dli, NodeKind::Definition);
                    for b in it.definition.into_iter().rev() {
                        tasks.push((d, b));
                    }
                }
            }
            Block::FieldList { items } => {
                // Promote to docinfo if all field names are recognized
                // bibliographic fields and parent is document with no prior
                // children other than potentially a title/subtitle.
                let is_doc = matches!(&tree.node(parent).kind, NodeKind::Document { .. });
                let bibliographic = is_doc
                    && tree.node(parent).children.iter().all(|&c| {
                        matches!(
                            &tree.node(c).kind,
                            NodeKind::Title | NodeKind::Subtitle { .. }
                        )
                    })
                    && items
                        .iter()
                        .all(|it| recognized_bibliographic(&it.name).is_some());
                if bibliographic {
                    let docinfo = tree.append(parent, NodeKind::Docinfo);
                    for it in items {
                        let tag = recognized_bibliographic(&it.name).unwrap();
                        let bib = tree.append(docinfo, NodeKind::Bibliographic { tag });
                        // Body is the raw field value text; inline-parse it.
                        if !it.body_text.is_empty() {
                            parse_inline(tree, bib, ctx, &it.body_text);
                        }
                    }
                } else {
                    let fl = tree.append(parent, NodeKind::FieldList);
                    for it in items {
                        let f = tree.append(fl, NodeKind::Field);
                        let n = tree.append(f, NodeKind::FieldName);
                        parse_inline(tree, n, ctx, &it.name);
                        let b = tree.append(f, NodeKind::FieldBody);
                        for blk in it.body.into_iter().rev() {
                            tasks.push((b, blk));
                        }
                    }
                }
            }
            Block::BlockQuote(mut children) => {
                // Attribution: if the last child is a single Paragraph whose
                // text begins with `-- ` or `--- `, split it off as
                // <attribution>. Indentation/whitespace are stripped.
                let attribution_text = match children.last() {
                    Some(Block::Paragraph { text, .. }) => {
                        let t = text.trim_start();
                        t.strip_prefix("--- ")
                            .or_else(|| t.strip_prefix("-- "))
                            .map(|rest| rest.to_string())
                    }
                    _ => None,
                };
                let attr = attribution_text.inspect(|_t| {
                    children.pop();
                });
                let q = tree.append(parent, NodeKind::BlockQuote);
                for b in children.into_iter().rev() {
                    tasks.push((q, b));
                }
                if let Some(text) = attr {
                    let a = tree.append(q, NodeKind::Attribution);
                    parse_inline(tree, a, ctx, &text);
                }
            }
            Block::LiteralBlock {
                text,
                classes,
                caption,
                tokens,
            } => {
                let ids = caption.as_ref().map(|_| String::new());
                let lb = tree.append(
                    parent,
                    NodeKind::LiteralBlock {
                        ids,
                        classes,
                        caption,
                        source: None,
                    },
                );
                match tokens {
                    Some(spans) => {
                        for (class, value) in spans {
                            match class {
                                Some(cls) => {
                                    let inl = tree.append(lb, NodeKind::Inline { classes: cls });
                                    tree.append(inl, NodeKind::Text(value));
                                }
                                None => {
                                    tree.append(lb, NodeKind::Text(value));
                                }
                            }
                        }
                    }
                    None => {
                        tree.append(lb, NodeKind::Text(text));
                    }
                }
            }
            Block::Section {
                title,
                level: _,
                classes,
                children,
            } => {
                let sec = tree.append(
                    parent,
                    NodeKind::Section {
                        ids: String::new(),
                        names: title.to_ascii_lowercase(),
                        classes,
                    },
                );
                let t = tree.append(sec, NodeKind::Title);
                parse_inline(tree, t, ctx, &title);
                let ids = normalize_id(&inline_text(tree, t));
                if let NodeKind::Section {
                    ids: section_ids, ..
                } = &mut tree.node_mut(sec).kind
                {
                    *section_ids = ids;
                }
                for b in children.into_iter().rev() {
                    tasks.push((sec, b));
                }
            }
            Block::Transition => {
                tree.append(parent, NodeKind::Transition);
            }
            Block::Rubric(title) => {
                let r = tree.append(parent, NodeKind::Rubric);
                parse_inline(tree, r, ctx, &title);
            }
            Block::VersionModified {
                kind,
                version,
                children,
            } => {
                let vm = tree.append(parent, NodeKind::VersionModified { kind, version });
                for b in children.into_iter().rev() {
                    tasks.push((vm, b));
                }
            }
            Block::Target {
                name,
                refuri,
                anonymous,
                explicit_id,
            } => {
                if anonymous {
                    let n = ctx.next_anon_target();
                    let ids = format!("target-{n}");
                    tree.append(
                        parent,
                        NodeKind::Target {
                            ids: explicit_id.unwrap_or(ids),
                            names: String::new(),
                            refuri: refuri.clone(),
                            anonymous: true,
                        },
                    );
                    ctx.anon_target_uris.push(refuri);
                    // Skip the named-target code below and move on to the
                    // next queued block. This used to be `return`, which
                    // was correct when `emit_block` recursed per-block, but
                    // silently abandoned every other block still queued on
                    // the shared `tasks` stack once the function became
                    // stack-based (see docs/sphinxdocrs-port-plan.md, H12).
                    continue;
                }
                let ids = explicit_id.unwrap_or_else(|| normalize_id(&name));
                let names = if name.contains(' ') {
                    name.split(' ')
                        .map(|w| w.to_ascii_lowercase())
                        .collect::<Vec<_>>()
                        .join("\\ ")
                } else {
                    name.to_ascii_lowercase()
                };
                tree.append(
                    parent,
                    NodeKind::Target {
                        ids,
                        names,
                        refuri,
                        anonymous: false,
                    },
                );
            }
            Block::SubstitutionDefinition {
                name,
                text,
                content,
            } => {
                let sd = tree.append(parent, NodeKind::SubstitutionDefinition { names: name });
                if let Some(content) = content {
                    tasks.push((sd, *content));
                } else {
                    parse_inline(tree, sd, ctx, &text);
                }
            }
            Block::Comment(text) => {
                let c = tree.append(parent, NodeKind::Comment);
                tree.append(c, NodeKind::Text(text));
            }
            Block::DefaultRole(name) => {
                // Mirrors `docutils.parsers.rst.directives.misc.DefaultRole`: an
                // unknown role leaves the previous default in place and reports
                // an error.
                if let Err(err) = crate::roles::set_default_role(name.as_deref()) {
                    let sm = tree.append(
                        parent,
                        NodeKind::SystemMessage {
                            level: 3,
                            ty: "ERROR",
                            line: Some(ctx.current_line),
                            backrefs: String::new(),
                            ids: String::new(),
                        },
                    );
                    let p = tree.append(sm, NodeKind::Paragraph);
                    tree.append(p, NodeKind::Text(err.to_string()));
                }
            }
            Block::Program(program) => {
                ctx.current_program = program;
            }
            Block::SystemMessage { line, message } => {
                let system = tree.append(
                    parent,
                    NodeKind::SystemMessage {
                        level: 3,
                        line: Some(line),
                        ty: "ERROR",
                        ids: String::new(),
                        backrefs: String::new(),
                    },
                );
                let paragraph = tree.append(system, NodeKind::Paragraph);
                tree.append(paragraph, NodeKind::Text(message));
            }
            Block::Warning { line, message } => {
                let system = tree.append(
                    parent,
                    NodeKind::SystemMessage {
                        level: 2,
                        line: Some(line),
                        ty: "WARNING",
                        ids: String::new(),
                        backrefs: String::new(),
                    },
                );
                let paragraph = tree.append(system, NodeKind::Paragraph);
                tree.append(paragraph, NodeKind::Text(message));
            }
            Block::Admonition { kind, children } => {
                let a = tree.append(parent, NodeKind::Admonition { kind });
                for b in children.into_iter().rev() {
                    tasks.push((a, b));
                }
            }
            Block::Container { classes, children } => {
                let c = tree.append(parent, NodeKind::Container { classes });
                for b in children.into_iter().rev() {
                    tasks.push((c, b));
                }
            }
            Block::GenericAdmonition {
                title,
                classes,
                children,
            } => {
                let todo_admonition = ctx.sphinx_compat
                    && classes.split_whitespace().any(|class| class == "todo");
                let a = tree.append(parent, NodeKind::GenericAdmonition { title, classes });
                if todo_admonition {
                    tree.append(
                        a,
                        NodeKind::Target {
                            ids: String::new(),
                            names: String::new(),
                            refuri: String::new(),
                            anonymous: true,
                        },
                    );
                }
                for b in children.into_iter().rev() {
                    tasks.push((a, b));
                }
            }
            Block::Epigraph { classes, children } => {
                let e = tree.append(parent, NodeKind::Epigraph { classes });
                for b in children.into_iter().rev() {
                    tasks.push((e, b));
                }
            }
            Block::Toctree {
                caption,
                maxdepth,
                hidden,
                entries,
            } => {
                tree.append(
                    parent,
                    NodeKind::Toctree {
                        caption,
                        maxdepth,
                        hidden,
                        entries,
                    },
                );
            }
            Block::PendingClass(_) => {
                // Not attached to a following sibling (e.g. trailing in its
                // block list) \u2014 nothing to render.
            }
            Block::ObjectDescription {
                classes,
                ids,
                no_contents_entry,
                sig_text,
                aliases,
                children,
            } => {
                if classes == "cpp-alias" {
                    let list = tree.append(
                        parent,
                        NodeKind::Container {
                            classes: "cpp-alias-list".to_string(),
                        },
                    );
                    for target in std::iter::once(sig_text)
                        .chain(aliases)
                        .filter(|target| !target.trim().is_empty())
                    {
                        tree.append(
                            list,
                            NodeKind::ObjectDescription {
                                classes: "cpp-alias-target".to_string(),
                                ids: String::new(),
                                no_contents_entry: true,
                                sig_text: target,
                                signature_references: Vec::new(),
                                source_link: None,
                            },
                        );
                    }
                    for block in children.into_iter().rev() {
                        tasks.push((list, block));
                    }
                    continue;
                }
                let is_standard_option = classes == "std option";
                let has_index = !ids.is_empty();
                let option_ids = if is_standard_option && has_index {
                    sig_text
                        .split(',')
                        .map(|option| command_option_id(ctx.current_program.as_deref(), option))
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                let mut ids = option_ids.first().cloned().unwrap_or(ids);
                if classes == "rst directive:option"
                    && let NodeKind::ObjectDescription {
                        classes: parent_classes,
                        ids: parent_ids,
                        ..
                    } = &tree.node(parent).kind
                    && parent_classes == "rst directive"
                    && let (Some(owner), Some(option)) = (
                        parent_ids.strip_prefix("directive-"),
                        ids.strip_prefix("directive-option-"),
                    )
                {
                    let owner_prefix = format!("{owner}-");
                    let option = option.strip_prefix(&owner_prefix).unwrap_or(option);
                    ids = format!("directive-option-{owner}-{option}");
                }
                let parent_python_class = match &tree.node(parent).kind {
                    NodeKind::ObjectDescription { classes, ids, .. }
                        if classes == "py py class" && !ids.is_empty() =>
                    {
                        Some(ids.clone())
                    }
                    _ => None,
                };
                let mut rendered_sig_text = sig_text.clone();
                let mut peer_aliases = Vec::new();
                if classes == "rst directive" {
                    let (primary_name, _) = parse_domain_object_sig(&sig_text);
                    for alias in aliases {
                        let (alias_name, args) = parse_domain_object_sig(&alias);
                        if alias_name == primary_name {
                            rendered_sig_text.push('\n');
                            if args.is_empty() {
                                rendered_sig_text.push_str(&format!(".. {alias_name}::"));
                            } else {
                                rendered_sig_text.push_str(&format!(".. {alias_name}:: {args}"));
                            }
                        } else {
                            peer_aliases.push(alias);
                        }
                    }
                } else if classes == "rst directive:option" {
                    let primary_name = sig_text
                        .strip_prefix(':')
                        .and_then(|signature| signature.split(':').next())
                        .unwrap_or(&sig_text)
                        .trim();
                    for alias in aliases {
                        let (name, description) = alias.split_once(':').map_or(
                            (alias.as_str(), ""),
                            |(name, description)| {
                                if description.chars().next().is_some_and(char::is_whitespace) {
                                    (name.trim(), description.trim())
                                } else {
                                    (alias.as_str(), "")
                                }
                            },
                        );
                        if name == primary_name {
                            rendered_sig_text.push('\n');
                            if description.is_empty() {
                                rendered_sig_text.push_str(&format!(":{name}:"));
                            } else {
                                rendered_sig_text.push_str(&format!(":{name}: {description}"));
                            }
                        } else {
                            peer_aliases.push(alias);
                        }
                    }
                } else if classes.starts_with("py ")
                    && has_index
                    && matches!(
                        classes.split_whitespace().last(),
                        Some("function" | "method" | "classmethod" | "staticmethod")
                    )
                {
                    for alias in aliases {
                        rendered_sig_text.push('\n');
                        rendered_sig_text.push_str(&alias);
                    }
                } else {
                    peer_aliases = aliases;
                }
                let d = tree.append(
                    parent,
                    NodeKind::ObjectDescription {
                        classes: classes.clone(),
                        ids: ids.clone(),
                        no_contents_entry: no_contents_entry || !has_index,
                        sig_text: rendered_sig_text,
                        signature_references: Vec::new(),
                        source_link: None,
                    },
                );
                for alias in peer_aliases {
                    let (alias_id, alias_sig_text) = if classes == "rst directive" {
                        let (name, args) = parse_domain_object_sig(&alias);
                        let sig_text = if args.is_empty() {
                            format!(".. {name}::")
                        } else {
                            format!(".. {name}:: {args}")
                        };
                        (format!("directive-{}", normalize_id(&name)), sig_text)
                    } else if classes == "rst role" {
                        let (name, _) = parse_domain_object_sig(&alias);
                        (format!("role-{}", normalize_id(&name)), format!(":{name}:"))
                    } else if classes == "std confval" {
                        (
                            format!("confval-{}", normalize_confval_id(&alias)),
                            alias.clone(),
                        )
                    } else if classes == "std event" {
                        (format!("event-{}", normalize_id(&alias)), alias.clone())
                    } else if classes == "rst directive:option" {
                        let (name, description) = alias.split_once(':').map_or(
                            (alias.as_str(), ""),
                            |(name, description)| {
                                if description.chars().next().is_some_and(char::is_whitespace) {
                                    (name.trim(), description.trim())
                                } else {
                                    (alias.as_str(), "")
                                }
                            },
                        );
                        let primary_name = sig_text
                            .strip_prefix(':')
                            .and_then(|signature| signature.split(':').next())
                            .unwrap_or(&sig_text)
                            .trim();
                        let primary_suffix = format!("-{}", normalize_id(primary_name));
                        let id_prefix = ids
                            .strip_suffix(&primary_suffix)
                            .unwrap_or("directive-option");
                        let sig_text = if description.is_empty() {
                            format!(":{name}:")
                        } else {
                            format!(":{name}: {description}")
                        };
                        (format!("{id_prefix}-{}", normalize_id(name)), sig_text)
                    } else if classes.starts_with("std ") {
                        (normalize_confval_id(&alias), alias.clone())
                    } else if classes.starts_with("py ") {
                        (
                            parent_python_class
                                .as_ref()
                                .map(|parent| format!("{parent}.{alias}"))
                                .unwrap_or_else(|| alias.clone()),
                            alias.clone(),
                        )
                    } else {
                        (normalize_id(&alias), alias.clone())
                    };
                    let alias_id = if has_index { alias_id } else { String::new() };
                    tree.append(
                        parent,
                        NodeKind::ObjectDescription {
                            classes: classes.clone(),
                            ids: alias_id,
                            no_contents_entry: no_contents_entry || !has_index,
                            sig_text: alias_sig_text,
                            signature_references: Vec::new(),
                            source_link: None,
                        },
                    );
                }
                for alias_id in option_ids.into_iter().skip(1) {
                    tree.append(
                        parent,
                        NodeKind::Target {
                            ids: alias_id,
                            names: String::new(),
                            refuri: String::new(),
                            anonymous: false,
                        },
                    );
                }
                for b in children.into_iter().rev() {
                    tasks.push((d, b));
                }
            }
            Block::Image {
                uri,
                alt,
                width,
                height,
                classes,
                target,
            } => {
                let image_parent = if let Some(target) = target {
                    let classes = if target.starts_with('#') || target.starts_with('/') {
                        "reference internal image-reference"
                    } else {
                        "reference external image-reference"
                    };
                    tree.append(
                        parent,
                        NodeKind::Reference {
                            name: String::new(),
                            refuri: target,
                            anonymous: false,
                            classes: classes.to_string(),
                        },
                    )
                } else {
                    parent
                };
                tree.append(
                    image_parent,
                    NodeKind::Image {
                        uri,
                        alt,
                        width,
                        height,
                        classes,
                    },
                );
            }
            Block::Figure {
                uri,
                alt,
                width,
                height,
                classes,
                target,
                caption,
                legend,
            } => {
                let fig = tree.append(
                    parent,
                    NodeKind::Figure {
                        ids: String::new(),
                        classes,
                    },
                );
                let image_parent = if let Some(target) = target {
                    let classes = if target.starts_with('#') || target.starts_with('/') {
                        "reference internal image-reference"
                    } else {
                        "reference external image-reference"
                    };
                    tree.append(
                        fig,
                        NodeKind::Reference {
                            name: String::new(),
                            refuri: target,
                            anonymous: false,
                            classes: classes.to_string(),
                        },
                    )
                } else {
                    fig
                };
                tree.append(
                    image_parent,
                    NodeKind::Image {
                        uri,
                        alt,
                        width,
                        height,
                        classes: String::new(),
                    },
                );
                if let Some(text) = caption {
                    let cap = tree.append(fig, NodeKind::Caption);
                    parse_inline(tree, cap, ctx, &text);
                }
                if !legend.is_empty() {
                    let leg = tree.append(fig, NodeKind::Legend);
                    for b in legend.into_iter().rev() {
                        tasks.push((leg, b));
                    }
                }
            }
            Block::Graphviz {
                filename,
                code,
                alt,
                align,
                caption,
                classes,
                layout,
            } => {
                if !ctx.sphinx_compat {
                    let body = filename.unwrap_or(code);
                    tasks.push((
                        parent,
                        Block::Container {
                            classes: "graphviz graphviz".to_string(),
                            children: vec![Block::LiteralBlock {
                                text: body,
                                classes: "graphviz".to_string(),
                                caption: None,
                                tokens: None,
                            }],
                        },
                    ));
                    continue;
                }
                let mut attrs = std::collections::BTreeMap::new();
                for (name, value) in [
                    ("filename", filename),
                    ("alt", alt),
                    ("align", align),
                    ("caption", caption),
                    ("layout", layout),
                ] {
                    if let Some(value) = value {
                        attrs.insert(name.to_string(), NodeAttributeValue::String(value));
                    }
                }
                attrs.insert(
                    "classes".to_string(),
                    NodeAttributeValue::List(
                        classes
                            .into_iter()
                            .map(NodeAttributeValue::String)
                            .collect(),
                    ),
                );
                let graphviz = tree.append(
                    parent,
                    NodeKind::Extension {
                        class_name: "sphinxdocrs.graphviz".to_string(),
                        attrs,
                    },
                );
                tree.append(graphviz, NodeKind::Text(code));
            }
            Block::InheritanceDiagram {
                classes,
                parts,
                private_bases,
                top_classes,
                include_subclasses,
            } => {
                if !ctx.sphinx_compat {
                    tasks.push((
                        parent,
                        Block::Container {
                            classes: "graphviz inheritance-diagram".to_string(),
                            children: vec![Block::LiteralBlock {
                                text: classes.join(" "),
                                classes: "graphviz".to_string(),
                                caption: None,
                                tokens: None,
                            }],
                        },
                    ));
                    continue;
                }
                let mut attrs = std::collections::BTreeMap::new();
                attrs.insert(
                    "classes".to_string(),
                    NodeAttributeValue::List(
                        classes
                            .into_iter()
                            .map(NodeAttributeValue::String)
                            .collect(),
                    ),
                );
                attrs.insert(
                    "parts".to_string(),
                    NodeAttributeValue::Signed(i64::from(parts)),
                );
                attrs.insert(
                    "private_bases".to_string(),
                    NodeAttributeValue::Bool(private_bases),
                );
                attrs.insert(
                    "top_classes".to_string(),
                    NodeAttributeValue::List(
                        top_classes
                            .into_iter()
                            .map(NodeAttributeValue::String)
                            .collect(),
                    ),
                );
                attrs.insert(
                    "include_subclasses".to_string(),
                    NodeAttributeValue::Bool(include_subclasses),
                );
                tree.append(
                    parent,
                    NodeKind::Extension {
                        class_name: "sphinxdocrs.inheritance-diagram".to_string(),
                        attrs,
                    },
                );
            }
            Block::Raw { format, text } => {
                let r = tree.append(parent, NodeKind::Raw { format });
                tree.append(r, NodeKind::Text(text));
            }
            Block::MathBlock { latex } => {
                tree.append(parent, NodeKind::MathBlock { latex });
            }
            Block::Table(td) => {
                emit_table(tree, parent, ctx, td);
            }
            Block::Footnote { label, body } => {
                // Classify autonumber / autosymbol vs manual. Auto footnotes
                // get an `auto` marker plus placeholder ids/names that the
                // post-pass in resolve_footnotes rewrites once the document
                // order is known.
                let (ids, names, auto, label_text) = if label == "#" {
                    ctx.footnote_count += 1;
                    let ids = if ctx.sphinx_compat {
                        String::new()
                    } else {
                        format!("footnote-{}", ctx.footnote_count)
                    };
                    (ids, String::new(), Some("1"), "#".to_string())
                } else if let Some(name) = label.strip_prefix('#') {
                    if !name.is_empty() {
                        let n = name.to_ascii_lowercase();
                        (n.clone(), n, Some("1"), label.clone())
                    } else {
                        ctx.footnote_count += 1;
                        let ids = if ctx.sphinx_compat {
                            String::new()
                        } else {
                            format!("footnote-{}", ctx.footnote_count)
                        };
                        (ids, label.to_ascii_lowercase(), None, label.clone())
                    }
                } else if label == "*" {
                    ctx.footnote_count += 1;
                    let ids = if ctx.sphinx_compat {
                        String::new()
                    } else {
                        format!("footnote-{}", ctx.footnote_count)
                    };
                    (ids, String::new(), Some("*"), "*".to_string())
                } else {
                    ctx.footnote_count += 1;
                    let ids = if ctx.sphinx_compat {
                        String::new()
                    } else {
                        format!("footnote-{}", ctx.footnote_count)
                    };
                    (ids, label.to_ascii_lowercase(), None, label.clone())
                };
                let f = tree.append(
                    parent,
                    NodeKind::Footnote {
                        ids,
                        names,
                        backrefs: String::new(),
                        auto,
                    },
                );
                let lbl = tree.append(f, NodeKind::Label);
                tree.append(lbl, NodeKind::Text(label_text));
                let _ = label;
                for b in body.into_iter().rev() {
                    tasks.push((f, b));
                }
            }
            Block::Citation { label, body } => {
                ctx.citation_count += 1;
                let ids = label.to_ascii_lowercase();
                let names = ids.clone();
                let c = tree.append(
                    parent,
                    NodeKind::Citation {
                        ids,
                        names,
                        backrefs: String::new(),
                    },
                );
                let lbl = tree.append(c, NodeKind::Label);
                tree.append(lbl, NodeKind::Text(label));
                for b in body.into_iter().rev() {
                    tasks.push((c, b));
                }
            }
            Block::PluginResult(blocks) => {
                for b in blocks.into_iter().rev() {
                    tasks.push((parent, b));
                }
            }
            Block::Extension {
                class_name,
                attrs,
                children,
            } => {
                let node = tree.append(parent, NodeKind::Extension { class_name, attrs });
                for child in children.into_iter().rev() {
                    tasks.push((node, child));
                }
            }
        }
    }
}

fn emit_table(tree: &mut Doctree, parent: NodeId, ctx: &mut ParseCtx, td: TableData) {
    let tbl = tree.append(parent, NodeKind::Table);
    let tgroup = tree.append(
        tbl,
        NodeKind::Tgroup {
            cols: td.cols.len() as u32,
        },
    );
    for w in &td.cols {
        tree.append(
            tgroup,
            NodeKind::Colspec {
                colwidth: *w as u32,
            },
        );
    }
    if !td.head.is_empty() {
        let thead = tree.append(tgroup, NodeKind::Thead);
        for row in td.head {
            let r = tree.append(thead, NodeKind::Row);
            for slot in row {
                let Some(cell) = slot else { continue };
                let e = tree.append(
                    r,
                    NodeKind::Entry {
                        morecols: cell.morecols,
                        morerows: cell.morerows,
                        classes: String::new(),
                    },
                );
                emit_cell_content(tree, e, ctx, &cell.lines);
            }
        }
    }
    let tbody = tree.append(tgroup, NodeKind::Tbody);
    for row in td.body {
        let r = tree.append(tbody, NodeKind::Row);
        for slot in row {
            let Some(cell) = slot else { continue };
            let e = tree.append(
                r,
                NodeKind::Entry {
                    morecols: cell.morecols,
                    morerows: cell.morerows,
                    classes: String::new(),
                },
            );
            emit_cell_content(tree, e, ctx, &cell.lines);
        }
    }
}

fn emit_cell_content(tree: &mut Doctree, entry: NodeId, ctx: &mut ParseCtx, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    // If the cell is a single non-empty line, emit a single paragraph
    // with inline parsing (fast path; matches docutils on simple cells).
    let has_blank = lines.iter().any(|l| l.is_empty());
    if !has_blank && lines.len() == 1 {
        let p = tree.append(entry, NodeKind::Paragraph);
        parse_inline(tree, p, ctx, &lines[0]);
        return;
    }
    // Otherwise parse the cell content as a sub-block sequence so that
    // multi-paragraph cells produce one `<paragraph>` per blank-line
    // separated chunk.
    let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
    let cell_opts = BlockParseOpts {
        security: &ctx.security,
        base_dir: &ctx.base_dir,
        include_depth: 0,
    };
    let blocks = parse_blocks_with_opts(&refs, 0, 0, cell_opts);
    for b in blocks {
        emit_block(tree, entry, ctx, b);
    }
}

fn recognized_bibliographic(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "author" => Some("author"),
        "authors" => Some("authors"),
        "organization" => Some("organization"),
        "address" => Some("address"),
        "contact" => Some("contact"),
        "version" => Some("version"),
        "revision" => Some("revision"),
        "status" => Some("status"),
        "date" => Some("date"),
        "copyright" => Some("copyright"),
        "abstract" => Some("topic"),
        "dedication" => Some("topic"),
        _ => None,
    }
}

pub(crate) fn normalize_id(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut last_dash = true;
    for c in lower.chars() {
        if c.is_ascii_alphanumeric() {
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

fn inline_text(tree: &Doctree, id: NodeId) -> String {
    let mut text = String::new();
    let mut pending = vec![id];
    while let Some(node_id) = pending.pop() {
        let node = tree.node(node_id);
        match &node.kind {
            NodeKind::Text(value) | NodeKind::Math { latex: value } => text.push_str(value),
            NodeKind::Image {
                alt: Some(value), ..
            } => text.push_str(value),
            _ => {}
        }
        pending.extend(node.children.iter().rev().copied());
    }
    text
}

fn normalize_confval_id(name: &str) -> String {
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

pub fn command_option_id(program: Option<&str>, option: &str) -> String {
    let option = option.trim().split(['=', ' ']).next().unwrap_or(option);
    let prefix = program
        .map(|program| format!("cmdoption-{program}"))
        .unwrap_or_else(|| "cmdoption".to_string());
    let mut normalized = String::with_capacity(option.len());
    let mut last_dash = true;
    for character in option.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            normalized.push(character);
            last_dash = false;
        } else if !last_dash {
            normalized.push('-');
            last_dash = true;
        }
    }
    while normalized.ends_with('-') {
        normalized.pop();
    }
    format!("{prefix}-{normalized}")
}

// ────────────────────────────────────────────────────────────────────────────
// Post-processing
// ────────────────────────────────────────────────────────────────────────────

pub(crate) fn resolve_references(tree: &mut Doctree, ctx: &ParseCtx) {
    let mut targets: HashMap<String, String> = HashMap::new();
    collect_targets(tree, tree.root(), &mut targets);
    let mut anon_iter = ctx.anon_target_uris.iter().cloned();
    apply_targets(tree, tree.root(), &targets, &mut anon_iter);
    resolve_footnotes(tree);
}

/// Walk `ctx.inline_ref_sites` for `Reference` nodes that remained
/// unresolved (empty `refuri`, non-anonymous), convert each into a
/// `<problematic>` placeholder, and append a `<section
/// classes="system-messages">` at the end of the document containing
/// one `<system_message>` per unresolved target.
pub(crate) fn emit_unresolved_system_messages(tree: &mut Doctree, ctx: &ParseCtx) {
    let mut unresolved: Vec<(NodeId, u32, String)> = Vec::new();
    for (id, line, name) in &ctx.inline_ref_sites {
        if let NodeKind::Reference {
            refuri, anonymous, ..
        } = &tree.node(*id).kind
        {
            if refuri.is_empty() && !anonymous && !name.is_empty() {
                unresolved.push((*id, *line, name.clone()));
            }
        }
    }
    if unresolved.is_empty() && ctx.unknown_roles.is_empty() {
        return;
    }

    for (idx, (ref_id, _line, _name)) in unresolved.iter().enumerate() {
        let n = idx + 1;
        let ids = format!("problematic-{n}");
        let refid = format!("system-message-{n}");
        tree.set_kind(*ref_id, NodeKind::Problematic { ids, refid });
        // Append trailing underscore to the existing reference text so
        // the problematic renders as `name_`.
        let kids = tree.node(*ref_id).children.clone();
        if let Some(&first) = kids.first() {
            if let NodeKind::Text(t) = &tree.node(first).kind {
                let new_text = format!("{t}_");
                tree.set_kind(first, NodeKind::Text(new_text));
            }
        }
    }

    let root = tree.root();
    if !unresolved.is_empty() {
        let sec = tree.append(
            root,
            NodeKind::Section {
                ids: String::new(),
                names: String::new(),
                classes: "system-messages".to_string(),
            },
        );
        let title = tree.append(sec, NodeKind::Title);
        tree.append(
            title,
            NodeKind::Text("Docutils System Messages".to_string()),
        );
        for (idx, (_ref_id, line, name)) in unresolved.iter().enumerate() {
            let n = idx + 1;
            let sm = tree.append(
                sec,
                NodeKind::SystemMessage {
                    level: 3,
                    line: if *line > 0 { Some(*line) } else { None },
                    ty: "ERROR",
                    ids: format!("system-message-{n}"),
                    backrefs: format!("problematic-{n}"),
                },
            );
            let p = tree.append(sm, NodeKind::Paragraph);
            let message = if *line > 0 {
                format!(
                    "Unknown target name: \"{}\" at line {}.",
                    name.to_lowercase(),
                    line
                )
            } else {
                format!("Unknown target name: \"{}\".", name.to_lowercase())
            };
            tree.append(p, NodeKind::Text(message));
        }
    }
    let mut document_order = HashMap::new();
    let mut pending = vec![tree.root()];
    let mut order = 0;
    while let Some(node) = pending.pop() {
        document_order.insert(node, order);
        order += 1;
        pending.extend(tree.node(node).children.iter().rev().copied());
    }
    let mut unknown_roles: Vec<_> = ctx.unknown_roles.iter().collect();
    unknown_roles.sort_by_key(|role| {
        document_order
            .get(&role.node_id)
            .copied()
            .unwrap_or(usize::MAX)
    });
    for (index, role) in unknown_roles.into_iter().enumerate() {
        let system_id = format!("id{}", index * 2 + 1);
        let problematic_id = format!("id{}", index * 2 + 2);
        tree.set_kind(
            role.node_id,
            NodeKind::Problematic {
                ids: problematic_id.clone(),
                refid: system_id.clone(),
            },
        );
        let sm = tree.append(
            root,
            NodeKind::SystemMessage {
                level: 3,
                line: (role.line > 0).then_some(role.line),
                ty: "ERROR",
                ids: system_id,
                backrefs: problematic_id,
            },
        );
        let paragraph = tree.append(sm, NodeKind::Paragraph);
        tree.append(
            paragraph,
            NodeKind::Text(format!("Unknown interpreted text role \"{}\".", role.name)),
        );
    }
}

/// Map footnote labels → ids, then resolve `FootnoteReference.refid` and
/// append back-references into the corresponding footnote's `backrefs`.
fn resolve_footnotes(tree: &mut Doctree) {
    // label (name) → footnote id
    let mut label_to_id: HashMap<String, String> = HashMap::new();
    // id → list of reference ids targeting it
    let mut backrefs: HashMap<String, Vec<String>> = HashMap::new();
    collect_footnote_labels(tree, tree.root(), &mut label_to_id);
    // Auto pass first: rewrites Footnote.names + Label text and turns
    // auto FootnoteReference sentinels into real refids + display text.
    // Manual references that target an auto-named footnote (e.g.,
    // `[a]_` pointing at `.. [#a]`) are resolved via `label_to_id`
    // updated in place.
    resolve_auto_footnotes(tree, &mut label_to_id, &mut backrefs);
    apply_footnote_refs(tree, tree.root(), &label_to_id, &mut backrefs);
    apply_footnote_backrefs(tree, tree.root(), &backrefs);
}

const AUTOSYMBOL_CHARS: &[&str] = &[
    "*", "\u{2020}", "\u{2021}", "\u{a7}", "\u{b6}", "#", "\u{2660}", "\u{2665}", "\u{2666}",
    "\u{2663}",
];

fn autosymbol_label(n: usize) -> String {
    // 1-based n: positions 1..=10 use single chars, 11..=20 doubled, etc.
    let idx = (n - 1) % AUTOSYMBOL_CHARS.len();
    let reps = (n - 1) / AUTOSYMBOL_CHARS.len() + 1;
    AUTOSYMBOL_CHARS[idx].repeat(reps)
}

#[derive(Clone, Copy)]
enum AutoKind {
    Anon,
    Named,
    Sym,
}

fn resolve_auto_footnotes(
    tree: &mut Doctree,
    label_to_id: &mut HashMap<String, String>,
    backrefs: &mut HashMap<String, Vec<String>>,
) {
    // Collect in document order.
    let mut auto_defs: Vec<(NodeId, AutoKind)> = Vec::new();
    let mut auto_refs: Vec<(NodeId, AutoKind, Option<String>)> = Vec::new();
    let mut used_numbers: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
    collect_auto_footnotes(
        tree,
        tree.root(),
        &mut auto_defs,
        &mut auto_refs,
        &mut used_numbers,
    );
    // Assign numeric labels to anon / named autos (skipping used numbers).
    let mut next_num: u32 = 1;
    let next_unused = |start: &mut u32, used: &std::collections::BTreeSet<u32>| -> u32 {
        while used.contains(start) {
            *start += 1;
        }
        let n = *start;
        *start += 1;
        n
    };
    // Per-kind ordered lists of (def_node, assigned_label_string).
    let mut anon_defs: Vec<(NodeId, String)> = Vec::new();
    let mut named_defs: Vec<(NodeId, String)> = Vec::new();
    let mut sym_defs: Vec<(NodeId, String)> = Vec::new();
    let mut sym_counter: usize = 0;
    for (nid, kind) in &auto_defs {
        match kind {
            AutoKind::Anon => {
                let n = next_unused(&mut next_num, &used_numbers);
                let s = n.to_string();
                anon_defs.push((*nid, s.clone()));
                // Update Footnote.names to assigned numeric string.
                if let NodeKind::Footnote { names, .. } = &mut tree.node_mut(*nid).kind {
                    *names = s.clone();
                }
                // names lookup for manual `[N]_` style refs (rare overlap).
                let ids = footnote_ids(tree, *nid);
                label_to_id.insert(s.clone(), ids);
                update_label_text(tree, *nid, &s);
            }
            AutoKind::Named => {
                let n = next_unused(&mut next_num, &used_numbers);
                let s = n.to_string();
                named_defs.push((*nid, s.clone()));
                update_label_text(tree, *nid, &s);
            }
            AutoKind::Sym => {
                sym_counter += 1;
                let s = autosymbol_label(sym_counter);
                sym_defs.push((*nid, s.clone()));
                update_label_text(tree, *nid, &s);
            }
        }
    }
    // Resolve references.
    let mut anon_iter = 0usize;
    let mut sym_iter = 0usize;
    // Build a map for named auto by lowercased name (= ids).
    let mut named_map: HashMap<String, (NodeId, String)> = HashMap::new();
    for (nid, label) in &named_defs {
        if let NodeKind::Footnote { ids, .. } = &tree.node(*nid).kind {
            named_map.insert(ids.clone(), (*nid, label.clone()));
        }
    }
    for (ref_nid, kind, name) in auto_refs {
        let (target_def, display) = match kind {
            AutoKind::Anon => {
                if anon_iter >= anon_defs.len() {
                    (None, String::new())
                } else {
                    let (nid, lbl) = &anon_defs[anon_iter];
                    anon_iter += 1;
                    (Some(*nid), lbl.clone())
                }
            }
            AutoKind::Sym => {
                if sym_iter >= sym_defs.len() {
                    (None, String::new())
                } else {
                    let (nid, lbl) = &sym_defs[sym_iter];
                    sym_iter += 1;
                    (Some(*nid), lbl.clone())
                }
            }
            AutoKind::Named => {
                if let Some(key) = name.as_ref() {
                    if let Some((nid, lbl)) = named_map.get(key) {
                        (Some(*nid), lbl.clone())
                    } else {
                        (None, String::new())
                    }
                } else {
                    (None, String::new())
                }
            }
        };
        let ref_ids = if let NodeKind::FootnoteReference { ids, .. } = &tree.node(ref_nid).kind {
            ids.clone()
        } else {
            continue;
        };
        if let Some(def_nid) = target_def {
            let def_ids = footnote_ids(tree, def_nid);
            if let NodeKind::FootnoteReference { refid, .. } = &mut tree.node_mut(ref_nid).kind {
                *refid = def_ids.clone();
            }
            backrefs.entry(def_ids).or_default().push(ref_ids);
            // Rewrite displayed Text child to the assigned label.
            let children = tree.node(ref_nid).children.clone();
            if let Some(text_id) = children.first() {
                if let NodeKind::Text(t) = &mut tree.node_mut(*text_id).kind {
                    *t = display;
                }
            }
        } else if let NodeKind::FootnoteReference { refid, .. } = &mut tree.node_mut(ref_nid).kind {
            refid.clear();
        }
    }
}

fn footnote_ids(tree: &Doctree, id: NodeId) -> String {
    if let NodeKind::Footnote { ids, .. } = &tree.node(id).kind {
        ids.clone()
    } else {
        String::new()
    }
}

fn update_label_text(tree: &mut Doctree, footnote: NodeId, new_text: &str) {
    let children = tree.node(footnote).children.clone();
    for c in children {
        if matches!(tree.node(c).kind, NodeKind::Label) {
            let label_children = tree.node(c).children.clone();
            if let Some(tid) = label_children.first() {
                if let NodeKind::Text(t) = &mut tree.node_mut(*tid).kind {
                    *t = new_text.to_string();
                }
            }
            break;
        }
    }
}

fn collect_auto_footnotes(
    tree: &Doctree,
    id: NodeId,
    defs: &mut Vec<(NodeId, AutoKind)>,
    refs: &mut Vec<(NodeId, AutoKind, Option<String>)>,
    used_numbers: &mut std::collections::BTreeSet<u32>,
) {
    match &tree.node(id).kind {
        NodeKind::Footnote {
            auto, names, ids, ..
        } => match auto {
            Some("*") => defs.push((id, AutoKind::Sym)),
            Some("1") => {
                // Anon auto has empty names at this point; named auto has
                // a non-empty alphabetic ids.
                if names.is_empty() {
                    defs.push((id, AutoKind::Anon));
                } else {
                    defs.push((id, AutoKind::Named));
                }
            }
            _ => {
                // Manual numeric → mark its label number as used.
                if let Ok(n) = names.parse::<u32>() {
                    used_numbers.insert(n);
                }
                let _ = ids;
            }
        },
        NodeKind::FootnoteReference { auto, refid, .. } => match auto {
            Some("*") => refs.push((id, AutoKind::Sym, None)),
            Some("1") => {
                if let Some(name) = refid.strip_prefix("__fnauto_named:") {
                    refs.push((id, AutoKind::Named, Some(name.to_string())));
                } else {
                    refs.push((id, AutoKind::Anon, None));
                }
            }
            _ => {}
        },
        _ => {}
    }
    let children = tree.node(id).children.clone();
    for c in children {
        collect_auto_footnotes(tree, c, defs, refs, used_numbers);
    }
}

fn collect_footnote_labels(tree: &Doctree, id: NodeId, out: &mut HashMap<String, String>) {
    if let NodeKind::Footnote { ids, names, .. } = &tree.node(id).kind {
        out.insert(names.clone(), ids.clone());
    }
    let children = tree.node(id).children.clone();
    for c in children {
        collect_footnote_labels(tree, c, out);
    }
}

fn apply_footnote_refs(
    tree: &mut Doctree,
    id: NodeId,
    labels: &HashMap<String, String>,
    backrefs: &mut HashMap<String, Vec<String>>,
) {
    if let NodeKind::FootnoteReference { ids, refid, .. } = &mut tree.node_mut(id).kind {
        if let Some(label) = refid.strip_prefix("__fnlabel:") {
            let key = label.to_ascii_lowercase();
            if let Some(target) = labels.get(&key) {
                *refid = target.clone();
                backrefs
                    .entry(target.clone())
                    .or_default()
                    .push(ids.clone());
            } else {
                // No matching footnote; leave refid empty so an unresolved
                // pass (future work) can flag it.
                refid.clear();
            }
        }
    }
    if let NodeKind::CitationReference { ids, refid } = &tree.node(id).kind {
        // Citation refs already carry the lowercased label as refid; just
        // record the backref so the citation can list us.
        backrefs.entry(refid.clone()).or_default().push(ids.clone());
    }
    let children = tree.node(id).children.clone();
    for c in children {
        apply_footnote_refs(tree, c, labels, backrefs);
    }
}

fn apply_footnote_backrefs(
    tree: &mut Doctree,
    id: NodeId,
    backrefs: &HashMap<String, Vec<String>>,
) {
    if let NodeKind::Footnote {
        ids, backrefs: br, ..
    } = &mut tree.node_mut(id).kind
    {
        if let Some(list) = backrefs.get(ids) {
            *br = list.join(" ");
        }
    }
    if let NodeKind::Citation {
        ids, backrefs: br, ..
    } = &mut tree.node_mut(id).kind
    {
        if let Some(list) = backrefs.get(ids) {
            *br = list.join(" ");
        }
    }
    let children = tree.node(id).children.clone();
    for c in children {
        apply_footnote_backrefs(tree, c, backrefs);
    }
}

fn collect_targets(tree: &Doctree, id: NodeId, out: &mut HashMap<String, String>) {
    let children = tree.node(id).children.clone();
    let section_label = match &tree.node(id).kind {
        NodeKind::Section { ids, .. } if !ids.is_empty() => {
            let key = normalize_reference_name(ids);
            let is_explicit_label = children.iter().any(|child| match &tree.node(*child).kind {
                NodeKind::Target {
                    names,
                    anonymous: false,
                    ..
                } => normalize_reference_name(&names.replace("\\ ", " ")) == key,
                _ => false,
            });
            is_explicit_label.then(|| (key, format!("#{ids}")))
        }
        _ => None,
    };
    match &tree.node(id).kind {
        NodeKind::Target {
            ids,
            names,
            refuri,
            anonymous,
        } if !anonymous => {
            let key = normalize_reference_name(&names.replace("\\ ", " "));
            let uri = if refuri.is_empty() && !ids.is_empty() {
                format!("#{ids}")
            } else {
                refuri.clone()
            };
            out.insert(key, uri);
        }
        NodeKind::Section { ids, names, .. } if !ids.is_empty() && !names.is_empty() => {
            let key = normalize_reference_name(names);
            let uri = format!("#{ids}");
            match out.get_mut(&key) {
                Some(existing) if existing.is_empty() => *existing = uri,
                Some(_) => {}
                None => {
                    out.insert(key, uri);
                }
            }
        }
        _ => {}
    }
    for c in children {
        collect_targets(tree, c, out);
    }
    if let Some((name, uri)) = section_label {
        out.insert(name, uri);
    }
}

fn apply_targets<I: Iterator<Item = String>>(
    tree: &mut Doctree,
    id: NodeId,
    targets: &HashMap<String, String>,
    anon_iter: &mut I,
) {
    if let NodeKind::Reference {
        name,
        refuri,
        anonymous,
        ..
    } = &mut tree.node_mut(id).kind
    {
        if refuri.is_empty() {
            if *anonymous {
                if let Some(uri) = anon_iter.next() {
                    *refuri = uri;
                }
            } else {
                let key = normalize_reference_name(name);
                if let Some(uri) = targets.get(&key) {
                    *refuri = uri.clone();
                }
            }
        }
    }
    let children = tree.node(id).children.clone();
    for c in children {
        apply_targets(tree, c, targets, anon_iter);
    }
}

fn normalize_reference_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Promote a leading section to document title (and optionally a second one
/// to subtitle), matching docutils' DocTitle transform.
pub(crate) fn promote_document_title(tree: &mut Doctree) {
    let root = tree.root();
    let children = tree.node(root).children.clone();

    // Mirrors upstream docutils' `DocTitle.candidate_index`: skip leading
    // "invisible for title purposes" nodes (comments, hyperlink targets,
    // substitution definitions — real docutils' `PreBibliographic` class)
    // before looking for the sole top-level section to promote. Without
    // this, a document starting with e.g. `.. highlight:: rst` or a
    // `.. _label:` target before its title (an extremely common Sphinx
    // convention) would never get its title promoted at all.
    let candidate_idx = children
        .iter()
        .position(|c| !is_preamble_node(&tree.node(*c).kind));
    let i = match candidate_idx {
        Some(i) => i,
        None => return,
    };
    // The candidate must be the *only* remaining top-level child (nothing
    // else follows it) and must itself be a section.
    if i != children.len() - 1 {
        return;
    }
    let sec_id = children[i];
    let (sec_ids, sec_names) = match &tree.node(sec_id).kind {
        NodeKind::Section { ids, names, .. } => (ids.clone(), names.clone()),
        _ => return,
    };
    // Section children may begin with preamble nodes moved there by target
    // normalization. The first non-preamble child must be the title.
    let sec_children = tree.node(sec_id).children.clone();
    let title_idx = sec_children
        .iter()
        .position(|child| !is_preamble_node(&tree.node(*child).kind));
    let Some(title_idx) = title_idx else {
        return;
    };
    let title_id = sec_children[title_idx];
    if !matches!(&tree.node(title_id).kind, NodeKind::Title) {
        return;
    }
    // Extract title text.
    let title_text = collect_text(tree, title_id);
    // Move title to be a child of root (right where the section used to
    // be, so any leading preamble nodes stay before it); replace
    // document's source attr with ids/names/title.
    tree.detach(title_id);
    tree.detach(sec_id);
    if let NodeKind::Document {
        source: _,
        ids,
        names,
        title,
    } = &mut tree.node_mut(root).kind
    {
        *ids = sec_ids.clone();
        *names = sec_names.clone();
        *title = title_text;
    }
    tree.node_mut(root).children.insert(i, title_id);
    tree.node_mut(title_id).parent = Some(root);
    // Preamble nodes that were inside the section belong after the promoted
    // title, matching docutils' DocTitle transform.
    let mut insert_at = i + 1;
    for preamble in sec_children[..title_idx].iter().copied() {
        tree.detach(preamble);
        tree.node_mut(root).children.insert(insert_at, preamble);
        tree.node_mut(preamble).parent = Some(root);
        insert_at += 1;
    }
    // Hoist the section's other children to be children of root, in order.
    let promoted_to_subtitle = {
        let body = &sec_children[title_idx + 1..];
        body.len() == 1 && matches!(&tree.node(body[0]).kind, NodeKind::Section { .. })
    };
    if promoted_to_subtitle {
        let sub_id = sec_children[1];
        let (sids, snames) = match &tree.node(sub_id).kind {
            NodeKind::Section { ids, names, .. } => (ids.clone(), names.clone()),
            _ => unreachable!(),
        };
        let sub_children = tree.node(sub_id).children.clone();
        let sub_title = sub_children[0];
        let sub_title_text = collect_text(tree, sub_title);
        tree.detach(sub_id);
        // Build subtitle node.
        let subtitle = tree.append(
            root,
            NodeKind::Subtitle {
                ids: sids,
                names: snames,
            },
        );
        tree.append(subtitle, NodeKind::Text(sub_title_text));
        // Move the subtitle just after the title.
        let last_idx = tree.node(root).children.len() - 1;
        let id = tree.node_mut(root).children.remove(last_idx);
        tree.node_mut(root).children.insert(insert_at, id);
        // Hoist the subtitle's remaining body to root.
        for c in sub_children.into_iter().skip(1) {
            tree.detach(c);
            tree.node_mut(root).children.push(c);
            tree.node_mut(c).parent = Some(root);
        }
    } else {
        for c in sec_children.into_iter().skip(title_idx + 1) {
            tree.detach(c);
            tree.node_mut(root).children.insert(insert_at, c);
            tree.node_mut(c).parent = Some(root);
            insert_at += 1;
        }
    }
}

/// Node kinds docutils treats as invisible "preamble" for the purposes of
/// title promotion (its `PreBibliographic` marker class): comments,
/// hyperlink targets, and substitution definitions may all legally precede
/// a document's title section without blocking its promotion.
fn is_preamble_node(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Comment | NodeKind::Target { .. } | NodeKind::SubstitutionDefinition { .. }
    )
}

fn collect_text(tree: &Doctree, id: NodeId) -> String {
    let mut out = String::new();
    walk_text(tree, id, &mut out);
    out
}

fn walk_text(tree: &Doctree, id: NodeId, out: &mut String) {
    let mut stack = vec![id];
    while let Some(id) = stack.pop() {
        if let NodeKind::Text(s) = &tree.node(id).kind {
            out.push_str(s);
        }
        for &child in tree.node(id).children.iter().rev() {
            stack.push(child);
        }
    }
}

/// After title promotion, convert a leading `<field_list>` of all
/// bibliographic fields into a `<docinfo>` block. Mirrors the docutils
/// DocInfo transform on a hoisted document.
pub(crate) fn promote_docinfo(tree: &mut Doctree) {
    let root = tree.root();
    let children = tree.node(root).children.clone();
    // Find the first FieldList that follows only Title/Subtitle siblings.
    let mut target_idx: Option<usize> = None;
    for (i, c) in children.iter().enumerate() {
        match &tree.node(*c).kind {
            NodeKind::Title | NodeKind::Subtitle { .. } => continue,
            NodeKind::FieldList => {
                target_idx = Some(i);
                break;
            }
            _ => return,
        }
    }
    let fl_idx = match target_idx {
        Some(i) => i,
        None => return,
    };
    let fl_id = children[fl_idx];
    // Collect (tag, body_text) for each field; bail if any is unrecognized.
    let fields: Vec<NodeId> = tree.node(fl_id).children.clone();
    let mut promoted: Vec<(&'static str, String)> = Vec::new();
    for field in &fields {
        let fc = tree.node(*field).children.clone();
        if fc.len() < 2 {
            return;
        }
        let name = collect_text(tree, fc[0]);
        let tag = match recognized_bibliographic(&name) {
            Some(t) => t,
            None => return,
        };
        // Body's first paragraph text.
        let body_id = fc[1];
        let body_text = collect_text(tree, body_id);
        promoted.push((tag, body_text));
    }
    // Replace field_list with docinfo.
    tree.detach(fl_id);
    // Insert docinfo at fl_idx.
    let docinfo = tree.append(root, NodeKind::Docinfo);
    let last = tree.node(root).children.len() - 1;
    let id = tree.node_mut(root).children.remove(last);
    tree.node_mut(root).children.insert(fl_idx, id);
    for (tag, body_text) in promoted {
        let bib = tree.append(docinfo, NodeKind::Bibliographic { tag });
        if !body_text.is_empty() {
            tree.append(bib, NodeKind::Text(body_text));
        }
    }
}

// ────────────────────────────────────────────────────────────────────────────
// Inline
// ────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
enum InlineKind {
    Strong,
    Literal,
    Emphasis,
}

impl InlineKind {
    fn marker(self) -> &'static str {
        match self {
            InlineKind::Strong => "**",
            InlineKind::Literal => "``",
            InlineKind::Emphasis => "*",
        }
    }

    fn node(self) -> NodeKind {
        match self {
            InlineKind::Strong => NodeKind::Strong,
            InlineKind::Literal => NodeKind::Literal,
            InlineKind::Emphasis => NodeKind::Emphasis,
        }
    }
}

const ORDER: [InlineKind; 3] = [
    InlineKind::Strong,
    InlineKind::Literal,
    InlineKind::Emphasis,
];

struct Escaped {
    text: String,
    escaped: Vec<bool>,
}

fn preprocess_escapes(input: &str) -> Escaped {
    let mut text = String::with_capacity(input.len());
    let mut escaped: Vec<bool> = Vec::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_literal = false;
    while let Some(c) = chars.next() {
        if c == '`' && chars.peek() == Some(&'`') {
            chars.next();
            text.push_str("``");
            escaped.extend([false, false]);
            in_literal = !in_literal;
            continue;
        }
        if c == '\\' {
            if in_literal {
                text.push(c);
                while escaped.len() < text.len() {
                    escaped.push(false);
                }
                continue;
            }
            match chars.peek().copied() {
                Some(nc) if nc.is_whitespace() => {
                    chars.next();
                }
                Some(nc) => {
                    chars.next();
                    let prev = text.len();
                    text.push(nc);
                    while escaped.len() < text.len() {
                        escaped.push(true);
                    }
                    let _ = prev;
                }
                None => {
                    text.push('\\');
                    while escaped.len() < text.len() {
                        escaped.push(false);
                    }
                }
            }
            continue;
        }
        text.push(c);
        while escaped.len() < text.len() {
            escaped.push(false);
        }
    }
    Escaped { text, escaped }
}

fn parse_inline(tree: &mut Doctree, parent: NodeId, ctx: &mut ParseCtx, raw: &str) {
    let pre = preprocess_escapes(raw);
    let text = &pre.text;
    let bytes = text.as_bytes();
    let mut cursor = 0;
    let mut text_start = 0;

    while cursor < bytes.len() {
        // Substitution reference: `|name|`.
        if let Some((name, end)) = try_match_substitution(text, &pre.escaped, cursor) {
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            if let Some(value) = ctx.subs.get(&name) {
                // Inline expansion: emit the substitution body as plain text.
                push_text(tree, parent, value);
            } else {
                let n = tree.append(parent, NodeKind::SubstitutionReference { refname: name });
                push_text(tree, n, "");
            }
            cursor = end;
            text_start = cursor;
            continue;
        }
        // Role + interpreted text: `:role:`text``.
        if let Some((role, content, end)) = try_match_role(text, &pre.escaped, cursor) {
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            emit_role(
                tree,
                parent,
                &role,
                &content,
                &text[cursor..end],
                ctx.show_docutils_links,
                ctx,
            );
            cursor = end;
            text_start = cursor;
            continue;
        }
        if let Some((uri, end)) = try_match_bare_uri(text, &pre.escaped, cursor) {
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            let reference = tree.append(
                parent,
                NodeKind::Reference {
                    name: uri.clone(),
                    refuri: uri.clone(),
                    anonymous: false,
                    classes: String::new(),
                },
            );
            push_text(tree, reference, &uri);
            cursor = end;
            text_start = cursor;
            continue;
        }
        // Footnote / citation reference: `[label]_`.
        if let Some((label, end)) = try_match_footnote_reference(text, &pre.escaped, cursor) {
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            if is_citation_label(&label) {
                let ids = String::new();
                let refid = label.to_ascii_lowercase();
                let n = tree.append(parent, NodeKind::CitationReference { ids, refid });
                push_text(tree, n, &label);
            } else {
                let ids = String::new();
                // Classify autonumber / autosymbol vs manual numeric. Auto
                // refs get a sentinel refid + the matching `auto` marker;
                // the post-pass in resolve_footnotes assigns the real id
                // and rewrites the displayed label.
                let (refid, auto) = if label == "#" {
                    ("__fnauto_anon:".to_string(), Some("1"))
                } else if let Some(name) = label.strip_prefix('#') {
                    if !name.is_empty() {
                        (
                            format!("__fnauto_named:{}", name.to_ascii_lowercase()),
                            Some("1"),
                        )
                    } else {
                        (format!("__fnlabel:{}", label), None)
                    }
                } else if label == "*" {
                    ("__fnauto_sym:".to_string(), Some("*"))
                } else {
                    (format!("__fnlabel:{}", label), None)
                };
                let n = tree.append(parent, NodeKind::FootnoteReference { ids, refid, auto });
                push_text(tree, n, &label);
            }
            cursor = end;
            text_start = cursor;
            continue;
        }
        if let Some((kind, end_after_close)) = try_match_inline(text, &pre.escaped, cursor) {
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            let marker_len = kind.marker().len();
            let inner = &text[cursor + marker_len..end_after_close - marker_len];
            let node = tree.append(parent, kind.node());
            push_text(tree, node, inner);
            cursor = end_after_close;
            text_start = cursor;
        } else if let Some((name, embedded_uri, end, anonymous)) =
            try_match_phrase_reference(text, &pre.escaped, cursor)
        {
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            let indirect_target = embedded_uri
                .as_deref()
                .and_then(|uri| uri.strip_suffix('_'))
                .filter(|target| !target.is_empty())
                .map(str::to_string);
            let reference_name = indirect_target.clone().unwrap_or_else(|| name.clone());
            let reference_anonymous = anonymous && indirect_target.is_none();
            let refuri = if indirect_target.is_some() {
                String::new()
            } else {
                embedded_uri.clone().unwrap_or_default()
            };
            let node = tree.append(
                parent,
                NodeKind::Reference {
                    name: reference_name.clone(),
                    refuri: refuri.clone(),
                    anonymous: reference_anonymous,
                    classes: String::new(),
                },
            );
            if refuri.is_empty() && !reference_anonymous {
                ctx.inline_ref_sites
                    .push((node, ctx.current_line, reference_name));
            }
            push_text(tree, node, &name);
            // For embedded URIs (non-anonymous), docutils also emits an
            // implicit Target sibling within the same paragraph.
            if !reference_anonymous && embedded_uri.is_some() && indirect_target.is_none() {
                let ids = normalize_id(&name);
                let names = if name.contains(' ') {
                    name.split(' ')
                        .map(|w| w.to_ascii_lowercase())
                        .collect::<Vec<_>>()
                        .join("\\ ")
                } else {
                    name.to_ascii_lowercase()
                };
                tree.append(
                    parent,
                    NodeKind::Target {
                        ids,
                        names,
                        refuri,
                        anonymous: false,
                    },
                );
            }
            cursor = end;
            text_start = cursor;
        } else if let Some((name, end, anonymous)) = try_match_reference(text, &pre.escaped, cursor)
        {
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            let node = tree.append(
                parent,
                NodeKind::Reference {
                    name: name.clone(),
                    refuri: String::new(),
                    anonymous,
                    classes: String::new(),
                },
            );
            if !anonymous {
                ctx.inline_ref_sites
                    .push((node, ctx.current_line, name.clone()));
            }
            push_text(tree, node, &name);
            cursor = end;
            text_start = cursor;
        } else if let Some((email, end)) = try_match_email_reference(text, &pre.escaped, cursor) {
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            push_text(tree, parent, "<");
            let reference = tree.append(
                parent,
                NodeKind::Reference {
                    name: email.clone(),
                    refuri: format!("mailto:{email}"),
                    anonymous: false,
                    classes: String::new(),
                },
            );
            push_text(tree, reference, &email);
            cursor = end;
            text_start = cursor;
        } else if let Some((role, content, end)) =
            try_match_interpreted_text(text, &pre.escaped, cursor)
        {
            // Bare `` `text` `` (default role) or postfix `` `text`:role: ``.
            if cursor > text_start {
                push_text(tree, parent, &text[text_start..cursor]);
            }
            emit_role(
                tree,
                parent,
                &role,
                &content,
                &text[cursor..end],
                ctx.show_docutils_links,
                ctx,
            );
            cursor = end;
            text_start = cursor;
        } else {
            cursor += utf8_char_len(bytes[cursor]);
        }
    }

    if text_start < bytes.len() {
        push_text(tree, parent, &text[text_start..]);
    }
}

fn split_phrase_title(content: &str) -> (Option<String>, String) {
    if let Some(index) = content.find('<')
        && content.ends_with('>')
    {
        return (
            Some(content[..index].trim().to_string()),
            content[index + 1..content.len() - 1].trim().to_string(),
        );
    }
    (None, content.to_string())
}

fn emit_role(
    tree: &mut Doctree,
    parent: NodeId,
    role: &str,
    content: &str,
    raw_markup: &str,
    show_docutils_links: bool,
    ctx: &mut ParseCtx,
) {
    // Resolve language-dependent aliases before extension dispatch so an
    // alias for `raw` cannot let a plugin bypass the parser's raw policy.
    let registered_role = crate::roles::role(role);
    let canonical = registered_role
        .clone()
        .unwrap_or_else(|| role.to_lowercase());
    if canonical == "raw" && !ctx.security.raw_enabled {
        emit_disabled_raw_role(tree, parent, raw_markup, ctx.current_line);
        return;
    }
    if let Some(nodes) = crate::plugins::invoke_python_role(role, content, &ctx.security) {
        for replacement in nodes.nodes {
            if !ctx.security.raw_enabled && matches!(&replacement.kind, NodeKind::Raw { .. }) {
                emit_disabled_raw_role(tree, parent, raw_markup, ctx.current_line);
                continue;
            }
            let node = tree.append(parent, replacement.kind);
            push_text(tree, node, &replacement.text);
        }
        for message in nodes.messages {
            let system = tree.append(
                parent,
                NodeKind::SystemMessage {
                    level: 2,
                    line: Some(0),
                    ty: "WARNING",
                    ids: String::new(),
                    backrefs: String::new(),
                },
            );
            let paragraph = tree.append(system, NodeKind::Paragraph);
            push_text(tree, paragraph, &message);
        }
        return;
    }
    if let Some(node_kind) =
        crate::plugins::invoke_native_role(&canonical, role, content, &ctx.security)
    {
        if !ctx.security.raw_enabled && matches!(&node_kind, NodeKind::Raw { .. }) {
            emit_disabled_raw_role(tree, parent, raw_markup, ctx.current_line);
            return;
        }
        tree.append(parent, node_kind);
        return;
    }
    if ctx.unknown_cite_roles_are_errors && canonical == "cite" {
        let node = tree.append(
            parent,
            NodeKind::Problematic {
                ids: String::new(),
                refid: String::new(),
            },
        );
        push_text(tree, node, raw_markup);
        ctx.unknown_roles.push(UnknownInterpretedRole {
            line: ctx.current_line,
            node_id: node,
            name: canonical,
        });
        return;
    }
    if ctx.unknown_cite_roles_are_errors && registered_role.is_none() {
        let node = tree.append(
            parent,
            NodeKind::Problematic {
                ids: String::new(),
                refid: String::new(),
            },
        );
        push_text(tree, node, raw_markup);
        ctx.unknown_roles.push(UnknownInterpretedRole {
            line: ctx.current_line,
            node_id: node,
            name: canonical,
        });
        return;
    }
    match canonical.as_str() {
        "emphasis" => {
            let n = tree.append(parent, NodeKind::Emphasis);
            push_text(tree, n, content);
        }
        "strong" => {
            let n = tree.append(parent, NodeKind::Strong);
            push_text(tree, n, content);
        }
        "literal" | "code" => {
            let n = tree.append(parent, NodeKind::Literal);
            push_text(tree, n, content);
        }
        "title" | "title-reference" | "t" => {
            let n = tree.append(parent, NodeKind::TitleReference);
            push_text(tree, n, content);
        }
        "abbreviation" | "ab" | "abbr" => {
            let (abbr_text, explanation) = if let Some(idx) = content.rfind('(') {
                if content.ends_with(')') {
                    let text = content[..idx].trim().to_string();
                    let exp = content[idx + 1..content.len() - 1].trim().to_string();
                    (text, exp)
                } else {
                    (content.to_string(), String::new())
                }
            } else {
                (content.to_string(), String::new())
            };
            let n = tree.append(parent, NodeKind::Abbreviation { explanation });
            push_text(tree, n, &abbr_text);
        }
        "subscript" | "sub" => {
            let n = tree.append(parent, NodeKind::Subscript);
            push_text(tree, n, content);
        }
        "superscript" | "sup" => {
            let n = tree.append(parent, NodeKind::Superscript);
            push_text(tree, n, content);
        }
        "keyboard" | "kbd" => {
            let n = tree.append(parent, NodeKind::Keyboard);
            push_text(tree, n, content);
        }
        "code-py" | "code-rst" | "code-tex" => {
            let lang = match canonical.as_str() {
                "code-py" => "python",
                "code-rst" => "rst",
                "code-tex" => "tex",
                _ => "",
            };
            let n = tree.append(
                parent,
                NodeKind::Inline {
                    classes: format!("code {lang}"),
                },
            );
            push_text(tree, n, content);
        }
        "dudir" | "dupage" | "duref" | "durole" => {
            let (title, target) = split_phrase_title(content);
            let display_text = match title {
                Some(title) if show_docutils_links => format!("{title} <{target}>"),
                Some(title) => title,
                None => target.clone(),
            };
            let uri = match canonical.as_str() {
                "dupage" => {
                    format!("https://docutils.sourceforge.io/docs/ref/rst/{target}.html")
                }
                "dudir" => format!(
                    "https://docutils.sourceforge.io/docs/ref/rst/directives.html#{target}"
                ),
                "durole" => {
                    format!("https://docutils.sourceforge.io/docs/ref/rst/roles.html#{target}")
                }
                _ => format!(
                    "https://docutils.sourceforge.io/docs/ref/rst/restructuredtext.html#{target}"
                ),
            };
            let n = tree.append(
                parent,
                NodeKind::Reference {
                    name: display_text.clone(),
                    refuri: uri,
                    anonymous: false,
                    classes: format!("extlink-{canonical} reference external"),
                },
            );
            push_text(tree, n, &display_text);
        }
        "cve" => {
            let (explicit_title, link_target) = split_phrase_title(content);
            let (number, fragment) = link_target
                .split_once('#')
                .map_or((link_target.as_str(), None), |(number, fragment)| {
                    (number, Some(fragment))
                });
            let number = number.trim_start_matches("CVE-").trim_start_matches("cve-");
            let mut uri = format!("https://www.cve.org/CVERecord?id=CVE-{number}");
            if let Some(fragment) = fragment {
                uri.push('#');
                uri.push_str(fragment);
            }
            let n = tree.append(
                parent,
                NodeKind::Reference {
                    name: explicit_title
                        .clone()
                        .unwrap_or_else(|| format!("CVE {number}")),
                    refuri: uri,
                    anonymous: false,
                    classes: "reference external cve".to_string(),
                },
            );
            push_text(
                tree,
                n,
                &explicit_title.unwrap_or_else(|| format!("CVE {number}")),
            );
        }
        "cwe" => {
            let num = content
                .trim_start_matches("CWE-")
                .trim_start_matches("cwe-");
            let uri = format!("https://cwe.mitre.org/data/definitions/{num}.html");
            let display_name = format!("CWE-{num}");
            let n = tree.append(
                parent,
                NodeKind::Reference {
                    name: display_name.clone(),
                    refuri: uri,
                    anonymous: false,
                    classes: "reference external cwe".to_string(),
                },
            );
            push_text(tree, n, &display_name);
        }
        "ref"
        | "doc"
        | "download"
        | "source"
        | "envvar"
        | "event"
        | "option"
        | "term"
        | "py:attr"
        | "py:class"
        | "py:data"
        | "py:deco"
        | "py:func"
        | "py:meth"
        | "py:mod"
        | "attr"
        | "class"
        | "data"
        | "exc"
        | "func"
        | "meth"
        | "mod"
        | "c:data"
        | "c:enum"
        | "c:enumerator"
        | "c:expr"
        | "c:func"
        | "c:function"
        | "c:macro"
        | "c:member"
        | "c:struct"
        | "c:texpr"
        | "c:type"
        | "c:union"
        | "c:var"
        | "cpp:any"
        | "cpp:class"
        | "cpp:concept"
        | "cpp:enum"
        | "cpp:enumerator"
        | "cpp:expr"
        | "cpp:func"
        | "cpp:function"
        | "cpp:member"
        | "cpp:struct"
        | "cpp:templateparam"
        | "cpp:texpr"
        | "cpp:type"
        | "cpp:union"
        | "cpp:var"
        | "rst:dir"
        | "rst:role"
        | "rust:associatedconst"
        | "rust:associatedtype"
        | "rust:const"
        | "rust:enum"
        | "rust:field"
        | "rust:func"
        | "rust:impl"
        | "rust:macro"
        | "rust:meth"
        | "rust:mod"
        | "rust:static"
        | "rust:struct"
        | "rust:trait"
        | "rust:type"
        | "rust:union"
        | "rust:variant" => {
            let explicit_title_index = content.char_indices().find_map(|(index, character)| {
                (character == '<'
                    && content[..index]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_whitespace))
                .then_some(index)
            });
            let (explicit_title, target) = if let Some(idx) = explicit_title_index {
                if content.ends_with('>') {
                    let title = content[..idx].trim().to_string();
                    let tgt = content[idx + 1..content.len() - 1].trim().to_string();
                    (Some(title), tgt)
                } else {
                    (None, content.to_string())
                }
            } else {
                (None, content.to_string())
            };
            let refexplicit = explicit_title.is_some();
            let display_text = explicit_title.unwrap_or_else(|| target.clone());
            let (domain, reftype) = if let Some((dom, rt)) = canonical.split_once(':') {
                (dom.to_string(), rt.to_string())
            } else if matches!(
                canonical.as_str(),
                "attr" | "class" | "data" | "exc" | "func" | "meth" | "mod"
            ) {
                ("py".to_string(), canonical.clone())
            } else {
                ("std".to_string(), canonical.clone())
            };
            let n = tree.append(
                parent,
                NodeKind::PendingXref {
                    reftype,
                    reftarget: target,
                    refdoc: String::new(),
                    refdomain: domain,
                    refprogram: ctx.current_program.clone(),
                    refexplicit,
                    warn_missing: true,
                },
            );
            push_text(tree, n, &display_text);
        }
        "math" => {
            // Inline math role: `:math:`E=mc^2``. The renderer side
            // (html5_writer) routes this through `mathrenderrs` using
            // whichever backend the writer was configured with
            // (default RaTeX → SVG).
            tree.append(
                parent,
                NodeKind::Math {
                    latex: content.to_string(),
                },
            );
        }
        _ => {
            let n = tree.append(
                parent,
                NodeKind::Inline {
                    classes: canonical.clone(),
                },
            );
            push_text(tree, n, content);
        }
    }

    fn emit_disabled_raw_role(tree: &mut Doctree, parent: NodeId, raw_markup: &str, line: u32) {
        let node = tree.append(
            parent,
            NodeKind::Problematic {
                ids: String::new(),
                refid: String::new(),
            },
        );
        push_text(tree, node, raw_markup);
        let system = tree.append(
            parent,
            NodeKind::SystemMessage {
                level: 2,
                line: (line > 0).then_some(line),
                ty: "WARNING",
                ids: String::new(),
                backrefs: String::new(),
            },
        );
        let paragraph = tree.append(system, NodeKind::Paragraph);
        push_text(tree, paragraph, "raw (and derived) roles disabled");
    }
}

fn push_text(tree: &mut Doctree, parent: NodeId, s: &str) {
    if !s.is_empty() {
        tree.append(parent, NodeKind::Text(s.to_string()));
    }
}

fn try_match_inline(text: &str, escaped: &[bool], start: usize) -> Option<(InlineKind, usize)> {
    for &kind in &ORDER {
        let marker = kind.marker();
        if !text[start..].starts_with(marker) {
            continue;
        }
        if escaped[start..start + marker.len()].iter().any(|&e| e) {
            continue;
        }
        if !valid_start_context(text, start) {
            continue;
        }
        let content_start = start + marker.len();
        if content_start >= text.len() {
            continue;
        }
        let first = text[content_start..].chars().next()?;
        if first.is_whitespace() {
            continue;
        }
        if let Some(end_of_marker) = find_close(text, escaped, content_start, marker) {
            return Some((kind, end_of_marker));
        }
    }
    None
}

fn try_match_footnote_reference(
    text: &str,
    escaped: &[bool],
    start: usize,
) -> Option<(String, usize)> {
    if escaped.get(start).copied().unwrap_or(false) {
        return None;
    }
    if text.as_bytes().get(start)? != &b'[' {
        return None;
    }
    if !valid_start_context(text, start) {
        return None;
    }
    let after = &text[start + 1..];
    let close_rel = after.find(']')?;
    let abs_close = start + 1 + close_rel;
    if escaped[abs_close] {
        return None;
    }
    let label = &text[start + 1..abs_close];
    if label.is_empty() || label.contains('\n') {
        return None;
    }
    if text.as_bytes().get(abs_close + 1) != Some(&b'_') {
        return None;
    }
    if escaped[abs_close + 1] {
        return None;
    }
    Some((label.to_string(), abs_close + 2))
}

fn try_match_substitution(text: &str, escaped: &[bool], start: usize) -> Option<(String, usize)> {
    if escaped.get(start).copied().unwrap_or(false) {
        return None;
    }
    if text.as_bytes().get(start)? != &b'|' {
        return None;
    }
    if !valid_start_context(text, start) {
        return None;
    }
    let rest = &text[start + 1..];
    let end_rel = rest.find('|')?;
    let abs_end = start + 1 + end_rel;
    if escaped[abs_end] {
        return None;
    }
    let name = &text[start + 1..abs_end];
    if name.is_empty() || name.contains('\n') {
        return None;
    }
    Some((name.to_string(), abs_end + 1))
}

/// A single role-name segment: letters, digits, `-`, `_`, `+` (matching
/// docutils' `simplename` character class used for both plain role names
/// and domain names/reftypes in `:domain:reftype:` roles).
fn is_role_segment_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_' || c == '+'
}

fn try_match_role(text: &str, escaped: &[bool], start: usize) -> Option<(String, String, usize)> {
    if escaped.get(start).copied().unwrap_or(false) {
        return None;
    }
    if text.as_bytes().get(start)? != &b':' {
        return None;
    }
    if !valid_start_context(text, start) && !text[..start].ends_with('-') {
        return None;
    }
    let after = &text[start + 1..];
    let end_first = after.find(':')?;
    let first = &after[..end_first];
    if first.is_empty() || !first.chars().all(is_role_segment_char) {
        return None;
    }
    let abs_after_first = start + 1 + end_first + 1;
    // Domain-prefixed role, e.g. `:rst:dir:`x` or `:py:func:`x`: an
    // optional second `segment:` before the backtick.
    let (role, abs_after_role) = if text.as_bytes().get(abs_after_first) == Some(&b'`') {
        (first.to_string(), abs_after_first)
    } else {
        let after_first = &text[abs_after_first..];
        let end_second = after_first.find(':')?;
        let second = &after_first[..end_second];
        if second.is_empty() || !second.chars().all(is_role_segment_char) {
            return None;
        }
        let abs_after_second = abs_after_first + end_second + 1;
        if text.as_bytes().get(abs_after_second)? != &b'`' {
            return None;
        }
        (format!("{first}:{second}"), abs_after_second)
    };
    let content_start = abs_after_role + 1;
    let rest = &text[content_start..];
    let end_rel = rest.find('`')?;
    let content = &rest[..end_rel];
    Some((role, content.to_string(), content_start + end_rel + 1))
}

fn try_match_bare_uri(text: &str, escaped: &[bool], start: usize) -> Option<(String, usize)> {
    if escaped.get(start).copied().unwrap_or(false) || !valid_start_context(text, start) {
        return None;
    }
    let remaining = &text[start..];
    let scheme_len = ["https://", "http://", "ftp://"]
        .iter()
        .find_map(|scheme| remaining.starts_with(scheme).then_some(scheme.len()))?;
    let mut end = start + scheme_len;
    while end < text.len() {
        let character = text[end..].chars().next()?;
        if character.is_whitespace() || matches!(character, '<' | '>') {
            break;
        }
        end += character.len_utf8();
    }
    while end > start + scheme_len {
        let last = text[..end].chars().next_back()?;
        let uri = &text[start..end];
        let unmatched_closing_delimiter = match last {
            ')' => uri.matches(')').count() > uri.matches('(').count(),
            ']' => uri.matches(']').count() > uri.matches('[').count(),
            '}' => uri.matches('}').count() > uri.matches('{').count(),
            _ => false,
        };
        if matches!(last, '.' | ',' | ';' | ':' | '!') || unmatched_closing_delimiter {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    (end > start + scheme_len).then(|| (text[start..end].to_string(), end))
}

/// Match interpreted text with no prefixed role: `` `text` `` (bare, using the
/// current default role) or the postfix form `` `text`:role: ``.
///
/// Returns `(role_name, content, end)` where an empty `role_name` means "use
/// the default role". Callers must try `try_match_role` and
/// `try_match_phrase_reference` first, so that `` :role:`x` `` and
/// `` `phrase`_ `` win over the bare form, exactly as docutils' inline
/// patterns are ordered.
fn try_match_interpreted_text(
    text: &str,
    escaped: &[bool],
    start: usize,
) -> Option<(String, String, usize)> {
    if escaped.get(start).copied().unwrap_or(false) {
        return None;
    }
    if text.as_bytes().get(start)? != &b'`' {
        return None;
    }
    // A double backtick is inline literal, handled elsewhere.
    if text.as_bytes().get(start + 1) == Some(&b'`') {
        return None;
    }
    if !valid_start_context(text, start) {
        return None;
    }

    let content_start = start + 1;
    let rest = &text[content_start..];
    // Find the first unescaped closing backtick.
    let end_rel = rest
        .char_indices()
        .find(|(offset, c)| {
            *c == '`'
                && !escaped
                    .get(content_start + offset)
                    .copied()
                    .unwrap_or(false)
        })
        .map(|(offset, _)| offset)?;
    let content = &rest[..end_rel];
    if content.trim().is_empty() {
        return None;
    }
    let after_close = content_start + end_rel + 1;

    // Postfix role: `` `text`:role: ``
    if text.as_bytes().get(after_close) == Some(&b':') {
        let tail = &text[after_close + 1..];
        if let Some(end_role) = tail.find(':') {
            let role = &tail[..end_role];
            if !role.is_empty()
                && role
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
            {
                return Some((
                    role.to_owned(),
                    content.to_owned(),
                    after_close + 1 + end_role + 1,
                ));
            }
        }
    }

    // A trailing `_` makes this a reference, not interpreted text.
    if text.as_bytes().get(after_close) == Some(&b'_') {
        return None;
    }
    Some((String::new(), content.to_owned(), after_close))
}

/// Returns `(name, embedded_uri, end, anonymous)`. `embedded_uri` is the
/// `<uri>` part inside the backticks, if present.
fn try_match_phrase_reference(
    text: &str,
    escaped: &[bool],
    start: usize,
) -> Option<(String, Option<String>, usize, bool)> {
    if escaped.get(start).copied().unwrap_or(false) {
        return None;
    }
    if text.as_bytes().get(start)? != &b'`' {
        return None;
    }
    if !valid_start_context(text, start) {
        return None;
    }
    let after = &text[start + 1..];
    let end_rel = after.find('`')?;
    let abs_close = start + 1 + end_rel;
    let after_close = &text[abs_close + 1..];
    if !after_close.starts_with('_') {
        return None;
    }
    let mut abs_under_end = abs_close + 2; // past the first `_`
    let mut anonymous = false;
    if text.as_bytes().get(abs_under_end) == Some(&b'_') {
        anonymous = true;
        abs_under_end += 1;
    }
    if let Some(b) = text.as_bytes().get(abs_under_end)
        && b.is_ascii_alphanumeric()
    {
        return None;
    }
    let inner = &text[start + 1..abs_close];
    let inner_start = start + 1;
    // Embedded URI: `text <uri>` where the URI must be at the end and
    // preceded by whitespace.
    let angle_only_uri = inner.starts_with('<')
        && inner.ends_with('>')
        && !escaped.get(inner_start).copied().unwrap_or(false)
        && !escaped.get(abs_close - 1).copied().unwrap_or(false);
    let (name, uri) = if angle_only_uri {
        let uri = inner[1..inner.len() - 1].trim().to_string();
        (uri.clone(), Some(uri))
    } else if inner.ends_with('>') {
        if let Some(lt) = inner.rfind('<')
            && inner[..lt]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace)
            && !escaped.get(inner_start + lt).copied().unwrap_or(false)
            && !escaped.get(abs_close - 1).copied().unwrap_or(false)
        {
            let name = inner[..lt].trim().to_string();
            let uri = inner[lt + 1..inner.len() - 1].trim().to_string();
            (name, Some(uri))
        } else {
            (inner.to_string(), None)
        }
    } else {
        (inner.to_string(), None)
    };
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    Some((name, uri, abs_under_end, anonymous))
}

fn try_match_email_reference(
    text: &str,
    escaped: &[bool],
    start: usize,
) -> Option<(String, usize)> {
    if escaped.get(start).copied().unwrap_or(false) || text.as_bytes().get(start) != Some(&b'<') {
        return None;
    }
    if text[..start]
        .chars()
        .next_back()
        .is_some_and(|character| !character.is_whitespace())
    {
        return None;
    }

    let end = start + 1 + text[start + 1..].find('>')?;
    let email = &text[start + 1..end];
    let (local, domain) = email.split_once('@')?;
    if local.is_empty()
        || domain.is_empty()
        || email.matches('@').count() != 1
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '%' | '+' | '-')
        })
    {
        return None;
    }
    let labels = domain.split('.').collect::<Vec<_>>();
    if labels.len() < 2
        || labels.iter().any(|label| {
            label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-')
        })
    {
        return None;
    }
    Some((email.to_string(), end))
}

fn try_match_reference(
    text: &str,
    escaped: &[bool],
    start: usize,
) -> Option<(String, usize, bool)> {
    if escaped.get(start).copied().unwrap_or(false) {
        return None;
    }
    if !valid_start_context(text, start) {
        return None;
    }
    let bytes = text.as_bytes();
    let first = *bytes.get(start)?;
    if !first.is_ascii_alphanumeric() {
        return None;
    }
    let mut end = start + 1;
    while end < bytes.len() {
        let b = bytes[end];
        if b.is_ascii_alphanumeric() {
            end += 1;
            continue;
        }
        if matches!(b, b'.' | b'-' | b'_' | b'+' | b':') {
            let next = bytes.get(end + 1).copied();
            if matches!(next, Some(n) if n.is_ascii_alphanumeric()) {
                end += 1;
                continue;
            }
            break;
        }
        break;
    }
    if end >= bytes.len() || bytes[end] != b'_' {
        return None;
    }
    if escaped.get(end).copied().unwrap_or(false) {
        return None;
    }
    let mut after = end + 1;
    let mut anonymous = false;
    if bytes.get(after) == Some(&b'_') {
        anonymous = true;
        after += 1;
    }
    if after < bytes.len() && bytes[after].is_ascii_alphanumeric() {
        return None;
    }
    let name = text[start..end].to_string();
    Some((name, after, anonymous))
}

fn find_close(text: &str, escaped: &[bool], from: usize, marker: &str) -> Option<usize> {
    let mut search = from;
    let bytes = text.as_bytes();
    while let Some(rel) = text[search..].find(marker) {
        let mut abs = search + rel;
        if escaped[abs..abs + marker.len()].iter().any(|&e| e) {
            search = abs + 1;
            continue;
        }

        // For backtick markers (e.g. "``" or "`"), if there is a run of backticks
        // starting at abs, the closing delimiter is the LAST marker.len() backticks in the run.
        if marker.chars().all(|c| c == '`') {
            let m_len = marker.len();
            let mut run_len = 0;
            while abs + run_len < bytes.len() && bytes[abs + run_len] == b'`' {
                run_len += 1;
            }
            if run_len >= m_len {
                abs = abs + run_len - m_len;
            }
        }

        let prev_char = text[..abs].chars().next_back()?;
        if prev_char.is_whitespace() {
            search = abs + marker.len();
            continue;
        }
        if marker == "*" && text[abs..].starts_with("**") {
            search = abs + 1;
            continue;
        }
        let end = abs + marker.len();
        if !valid_end_context(text, end) {
            search = end;
            continue;
        }
        return Some(end);
    }
    None
}

fn valid_start_context(text: &str, start: usize) -> bool {
    if start == 0 {
        return true;
    }
    let prev = text[..start].chars().next_back();
    match prev {
        None => true,
        Some(c) => c.is_whitespace() || is_open_punct(c),
    }
}

fn valid_end_context(text: &str, end: usize) -> bool {
    if end >= text.len() {
        return true;
    }
    let next = text[end..].chars().next();
    match next {
        None => true,
        Some(c) => c.is_whitespace() || is_close_punct(c),
    }
}

fn is_open_punct(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '<' | '\'' | '"')
}

fn is_close_punct(c: char) -> bool {
    matches!(
        c,
        ')' | ']' | '}' | '>' | '\'' | '"' | '.' | ',' | ':' | ';' | '!' | '?' | '-' | '/' | '\\'
    )
}

fn utf8_char_len(first_byte: u8) -> usize {
    match first_byte {
        b if b < 0x80 => 1,
        b if b < 0xC0 => 1,
        b if b < 0xE0 => 2,
        b if b < 0xF0 => 3,
        _ => 4,
    }
}
