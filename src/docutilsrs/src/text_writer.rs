//! Minimal plain-text writer.
//!
//! There is no upstream `docutils.writers.text`; Sphinx's own `text`
//! builder uses `sphinx.writers.text.TextWriter`, a purpose-built writer
//! with full line-wrapping, table-drawing, and indentation-stack logic.
//! Reproducing that in full is out of scope here — this module is a
//! **deliberately simplified, accepted-deviation** plain-text renderer:
//! no line wrapping (each source line/paragraph becomes one or more
//! output lines verbatim), a fixed 3-column indent step, and no visual
//! table-drawing (table rows are rendered as `cell | cell | cell`).
//!
//! Covered constructs: sections (title + underline), paragraphs, emphasis/
//! strong/literal/title-reference inline markup (rendered with their
//! original RST marker characters), bullet/enumerated lists, definition
//! lists, field lists, block quotes (+ attribution), admonitions, literal
//! blocks, transitions, footnotes/citations (+ their inline references),
//! inline/block math, and simple tables. Images, raw passthrough,
//! comments, and system messages/problematic nodes are intentionally
//! silent (matching how docutils' own non-XML writers treat comments).

use crate::doctree::{Doctree, NodeId, NodeKind};
use crate::signature::domain_signature_text;

const INDENT_STEP: usize = 3;

/// Render `tree` as plain text.
pub fn text(tree: &Doctree) -> String {
    let mut out = String::new();
    let mut blocks: Vec<String> = Vec::new();
    // A lone top-level section is promoted into `Document.title` by the
    // parser (`promote_document_title`), which also hoists that section's
    // (and, per real Sphinx's `depart_title`, the root-level title itself
    // uses the same first `text_sectionchars` entry a genuine depth-0
    // section would) children up to be the document's direct children,
    // including the hoisted `Title` node itself. Do NOT render a separate
    // synthetic heading from `Document.title` here — the loop below
    // already visits that hoisted `Title` node once (see the `Title` arm
    // in `render_block_recursive`), so rendering it again here would
    // duplicate the title.
    for &child in &tree.node(tree.root()).children {
        render_block(tree, child, 0, &mut blocks);
    }
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(block);
        if !block.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn indent_lines(s: &str, columns: usize) -> String {
    let pad = " ".repeat(columns);
    s.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Render a single block-level node (and everything nested under it).
fn render_block(tree: &Doctree, id: NodeId, depth: usize, blocks: &mut Vec<String>) {
    if block_depth(tree, id) > 512 {
        blocks.extend(render_deep_blocks(tree, id));
    } else {
        render_block_recursive(tree, id, depth, blocks);
    }
}

fn block_depth(tree: &Doctree, root: NodeId) -> usize {
    let mut stack = vec![(root, 1usize)];
    let mut deepest = 0;
    while let Some((id, depth)) = stack.pop() {
        deepest = deepest.max(depth);
        for &child in &tree.node(id).children {
            stack.push((child, depth + 1));
        }
    }
    deepest
}

fn render_deep_blocks(tree: &Doctree, root: NodeId) -> Vec<String> {
    let mut tasks = vec![(root, false)];
    let mut values: Vec<Vec<String>> = Vec::new();
    while let Some((id, exiting)) = tasks.pop() {
        if exiting {
            let child_count = tree.node(id).children.len();
            let split = values.len().saturating_sub(child_count);
            let children = values.split_off(split);
            let rendered = match &tree.node(id).kind {
                NodeKind::Comment
                | NodeKind::Image { .. }
                | NodeKind::Problematic { .. } 
                | NodeKind::Raw { .. }
                | NodeKind::SystemMessage { .. } => Vec::new(),
                NodeKind::LiteralBlock { .. } => {
                    vec![indent_lines(&inline_text(tree, id), INDENT_STEP)]
                }
                NodeKind::MathBlock { latex } => vec![indent_lines(latex, INDENT_STEP)],
                NodeKind::Paragraph | NodeKind::Subtitle { .. } | NodeKind::Title => {
                    vec![inline_text(tree, id)]
                }
                NodeKind::Transition => vec!["-".repeat(20)],
                _ => children.into_iter().flatten().collect(),
            };
            values.push(rendered);
        } else {
            tasks.push((id, true));
            for &child in tree.node(id).children.iter().rev() {
                tasks.push((child, false));
            }
        }
    }
    values.pop().unwrap_or_default()
}

fn render_block_recursive(tree: &Doctree, id: NodeId, depth: usize, blocks: &mut Vec<String>) {
    let node = tree.node(id);
    match &node.kind {
        NodeKind::Admonition { kind } => {
            let mut inner = Vec::new();
            for &c in &node.children {
                render_block(tree, c, depth, &mut inner);
            }
            let title = format!("{}{}:", &kind[..1].to_uppercase(), &kind[1..]);
            blocks.push(title);
            blocks.extend(inner.into_iter().map(|b| indent_lines(&b, INDENT_STEP)));
        }
        NodeKind::Bibliographic { tag } => {
            blocks.push(format!(":{tag}: {}", inline_text(tree, id)))
        }
        NodeKind::BlockQuote => {
            let mut inner = Vec::new();
            for &c in &node.children {
                if matches!(tree.node(c).kind, NodeKind::Attribution) {
                    inner.push(format!("-- {}", inline_text(tree, c)));
                } else {
                    render_block(tree, c, depth, &mut inner);
                }
            }
            blocks.extend(inner.into_iter().map(|b| indent_lines(&b, INDENT_STEP)));
        }
        NodeKind::BulletList { bullet } => {
            for &item in &node.children {
                let mut item_blocks = Vec::new();
                for &c in &tree.node(item).children {
                    render_block(tree, c, depth, &mut item_blocks);
                }
                blocks.push(bullet_item(*bullet, &item_blocks));
            }
        }
        NodeKind::Citation {
            ids: _,
            names,
            backrefs: _,
        } => {
            let mut inner = Vec::new();
            for &c in &node.children {
                if !matches!(tree.node(c).kind, NodeKind::Label) {
                    render_block(tree, c, depth, &mut inner);
                }
            }
            if let Some(first) = inner.first() {
                blocks.push(format!("[{names}] {first}"));
                blocks.extend(inner.into_iter().skip(1));
            } else {
                blocks.push(format!("[{names}]"));
            }
        }
        NodeKind::Container { .. } => {
            for &c in &node.children {
                render_block(tree, c, depth, blocks);
            }
        }
        // Image / Raw / Comment / SystemMessage / Problematic: silent.
        NodeKind::Comment
        | NodeKind::Image { .. }
        | NodeKind::Problematic { .. } 
        | NodeKind::Raw { .. }
        | NodeKind::SystemMessage { .. } => {}
        NodeKind::DefinitionList => {
            for &item in &node.children {
                render_block(tree, item, depth, blocks);
            }
        }
        NodeKind::DefinitionListItem => {
            let mut term_line = String::new();
            let mut def_blocks = Vec::new();
            for &c in &node.children {
                match &tree.node(c).kind {
                    NodeKind::Classifier => {
                        term_line.push_str(" : ");
                        term_line.push_str(&inline_text(tree, c));
                    }
                    NodeKind::Definition => {
                        for &dc in &tree.node(c).children {
                            render_block(tree, dc, depth, &mut def_blocks);
                        }
                    }
                    NodeKind::Term => term_line.push_str(&inline_text(tree, c)),
                    _ => {}
                }
            }
            blocks.push(term_line);
            blocks.extend(
                def_blocks
                    .into_iter()
                    .map(|b| indent_lines(&b, INDENT_STEP)),
            );
        }
        NodeKind::Docinfo => {
            for &c in &node.children {
                render_block(tree, c, depth, blocks);
            }
        }
        NodeKind::EnumeratedList { prefix, suffix, .. } => {
            for (i, &item) in node.children.iter().enumerate() {
                let mut item_blocks = Vec::new();
                for &c in &tree.node(item).children {
                    render_block(tree, c, depth, &mut item_blocks);
                }
                let marker = format!("{prefix}{}{suffix} ", i + 1);
                blocks.push(numbered_item(&marker, &item_blocks));
            }
        }
        NodeKind::Epigraph { .. } => {
            let mut inner = Vec::new();
            for &c in &node.children {
                if matches!(tree.node(c).kind, NodeKind::Attribution) {
                    inner.push(format!("-- {}", inline_text(tree, c)));
                } else {
                    render_block(tree, c, depth, &mut inner);
                }
            }
            blocks.extend(inner.into_iter().map(|b| indent_lines(&b, INDENT_STEP)));
        }
        NodeKind::Extension { class_name, attrs } => {
            let mut inner = Vec::new();
            for &c in &node.children {
                render_block(tree, c, depth, &mut inner);
            }
            let visit = crate::plugins::invoke_node_visit(class_name, "text", attrs);
            let depart = crate::plugins::invoke_node_depart(class_name, "text", attrs);
            if visit.is_some() || depart.is_some() {
                if let Some(open) = visit {
                    if let Some(first) = inner.first_mut() {
                        *first = format!("{open}{first}");
                    } else {
                        inner.push(open);
                    }
                }
                if let Some(close) = depart {
                    if let Some(last) = inner.last_mut() {
                        last.push_str(&close);
                    } else {
                        inner.push(close);
                    }
                }
            }
            blocks.extend(inner);
        }
        NodeKind::Field => {
            let mut name = String::new();
            let mut body_blocks = Vec::new();
            for &c in &node.children {
                match &tree.node(c).kind {
                    NodeKind::FieldBody => {
                        for &bc in &tree.node(c).children {
                            render_block(tree, bc, depth, &mut body_blocks);
                        }
                    }
                    NodeKind::FieldName => name = inline_text(tree, c),
                    _ => {}
                }
            }
            let body = body_blocks.join(" ");
            if body.contains('\n') || body.is_empty() {
                blocks.push(format!(":{name}:"));
                blocks.extend(
                    body_blocks
                        .into_iter()
                        .map(|b| indent_lines(&b, INDENT_STEP)),
                );
            } else {
                blocks.push(format!(":{name}: {body}"));
            }
        }
        NodeKind::FieldList => {
            for &field in &node.children {
                render_block(tree, field, depth, blocks);
            }
        }
        NodeKind::Figure { .. } => {
            let mut inner = Vec::new();
            for &c in &node.children {
                match &tree.node(c).kind {
                    NodeKind::Caption => inner.push(inline_text(tree, c)),
                    NodeKind::Image { .. } => {} // no textual content
                    NodeKind::Legend => {
                        for &lc in &tree.node(c).children {
                            render_block(tree, lc, depth, &mut inner);
                        }
                    }
                    _ => render_block(tree, c, depth, &mut inner),
                }
            }
            blocks.extend(inner);
        }
        NodeKind::Footnote {
            ids: _,
            names,
            backrefs: _,
            auto: _,
        } => {
            let mut inner = Vec::new();
            for &c in &node.children {
                if !matches!(tree.node(c).kind, NodeKind::Label) {
                    render_block(tree, c, depth, &mut inner);
                }
            }
            let label = if names.is_empty() {
                "*".to_string()
            } else {
                names.clone()
            };
            if let Some(first) = inner.first() {
                blocks.push(format!("[{label}] {first}"));
                blocks.extend(inner.into_iter().skip(1));
            } else {
                blocks.push(format!("[{label}]"));
            }
        }
        NodeKind::GenericAdmonition { title, .. } => {
            let mut inner = Vec::new();
            for &c in &node.children {
                render_block(tree, c, depth, &mut inner);
            }
            blocks.push(format!("{title}:"));
            blocks.extend(inner.into_iter().map(|b| indent_lines(&b, INDENT_STEP)));
        }
        NodeKind::LiteralBlock { .. } => {
            blocks.push(indent_lines(&inline_text(tree, id), INDENT_STEP));
        }
        NodeKind::MathBlock { latex } => blocks.push(indent_lines(latex, INDENT_STEP)),
        NodeKind::ObjectDescription {
            classes, sig_text, ..
        } => {
            let mut inner = Vec::new();
            for &c in &node.children {
                render_block(tree, c, depth, &mut inner);
            }
            let signature = if classes
                .split_whitespace()
                .any(|class| matches!(class, "c" | "cpp"))
            {
                domain_signature_text(sig_text).text
            } else {
                sig_text.clone()
            };
            blocks.push(signature);
            blocks.extend(inner.into_iter().map(|b| indent_lines(&b, INDENT_STEP)));
        }
        NodeKind::Paragraph => blocks.push(inline_text(tree, id)),
        NodeKind::Reference { .. } => blocks.push(inline_text(tree, id)),
        NodeKind::Section { .. } => {
            let mut title_text = String::new();
            let mut body_blocks: Vec<String> = Vec::new();
            for &child in &node.children {
                if matches!(tree.node(child).kind, NodeKind::Title) {
                    title_text = inline_text(tree, child);
                } else {
                    render_block(tree, child, depth + 1, &mut body_blocks);
                }
            }
            if !title_text.is_empty() {
                let underline_char = section_underline_char(depth);
                let underline: String = underline_char
                    .to_string()
                    .repeat(display_width(&title_text));
                blocks.push(format!("{title_text}\n{underline}"));
            }
            blocks.extend(body_blocks);
        }
        NodeKind::Subtitle { .. } => {
            // Promoted by `promote_document_title` when a document has a
            // single top-level section containing a single nested section;
            // render one level deeper than the document title itself.
            let t = inline_text(tree, id);
            let underline = section_underline_char(1)
                .to_string()
                .repeat(display_width(&t));
            blocks.push(format!("{t}\n{underline}"));
        }
        NodeKind::Table => {
            let mut rows: Vec<String> = Vec::new();
            collect_table_rows(tree, id, &mut rows);
            blocks.push(rows.join("\n"));
        }
        NodeKind::Title => {
            // Only reached for the root-level `Title` node left behind by
            // `promote_document_title` (a real `Section`'s `Title` child is
            // consumed directly by the `Section` arm above, never dispatched
            // here). Real Sphinx never promotes document titles
            // (`doctitle_xform`/`sectsubtitle_xform` are both `False`), so
            // this heading is really still "depth 0" from
            // `text_sectionchars`' point of view — render it with the same
            // underline rule as a genuine depth-0 section title.
            let t = inline_text(tree, id);
            let underline = section_underline_char(0)
                .to_string()
                .repeat(display_width(&t));
            blocks.push(format!("{t}\n{underline}"));
        }
        NodeKind::Transition => blocks.push("-".repeat(20)),
        NodeKind::Toctree { .. } => {}
        // Anything else that reaches block position (targets, substitution
        // defs, labels, etc.) has no standalone textual form.
        _ => {
            for &c in &node.children {
                render_block(tree, c, depth, blocks);
            }
        }
    }
}

fn bullet_item(bullet: char, item_blocks: &[String]) -> String {
    prefix_item(&format!("{bullet} "), item_blocks)
}

fn numbered_item(marker: &str, item_blocks: &[String]) -> String {
    prefix_item(marker, item_blocks)
}

fn prefix_item(marker: &str, item_blocks: &[String]) -> String {
    let pad = " ".repeat(marker.chars().count());
    let joined = item_blocks.join("\n\n");
    let mut out = String::new();
    for (i, line) in joined.lines().enumerate() {
        if i == 0 {
            out.push_str(marker);
        } else {
            out.push_str(&pad);
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim_end_matches('\n').to_string()
}

fn collect_table_rows(tree: &Doctree, id: NodeId, rows: &mut Vec<String>) {
    let node = tree.node(id);
    match &node.kind {
        NodeKind::Row => {
            let cells: Vec<String> = node
                .children
                .iter()
                .map(|&c| inline_text(tree, c).replace('\n', " "))
                .collect();
            rows.push(cells.join(" | "));
        }
        _ => {
            for &c in &node.children {
                collect_table_rows(tree, c, rows);
            }
        }
    }
}

/// Mirrors Sphinx's own `text_sectionchars` config default
/// (`sphinx.builders.text`: `app.add_config_value('text_sectionchars',
/// '*=-~"+\`', ...)`), independent of `sphinxdocrs`'s own constant of a
/// similar shape (this crate has no dependency on that one).
const SECTION_UNDERLINES: [char; 7] = ['*', '=', '-', '~', '"', '+', '`'];

fn section_underline_char(depth: usize) -> char {
    SECTION_UNDERLINES[depth.min(SECTION_UNDERLINES.len() - 1)]
}

/// Character-count width (not true terminal display width) used to size
/// the underline under a heading. Good enough for ASCII titles; wide CJK
/// characters will under-count, an accepted deviation.
fn display_width(s: &str) -> usize {
    s.chars().count().max(1)
}

/// Flatten the inline content of `id` into a single-line (or, for a
/// literal block, multi-line) string, applying simple RST-style markers
/// for emphasis/strong/literal/title-reference.
enum InlineTextTask {
    Enter(NodeId),
    Append(String),
}

fn inline_text(tree: &Doctree, id: NodeId) -> String {
    let mut out = String::new();
    let mut tasks = vec![InlineTextTask::Enter(id)];
    while let Some(task) = tasks.pop() {
        match task {
            InlineTextTask::Append(text) => out.push_str(&text),
            InlineTextTask::Enter(id) => match &tree.node(id).kind {
                NodeKind::Emphasis => schedule_inline_wrapper(tree, id, "*", "*", &mut tasks),
                NodeKind::Strong => schedule_inline_wrapper(tree, id, "**", "**", &mut tasks),
                NodeKind::Literal => schedule_inline_wrapper(tree, id, "`", "`", &mut tasks),
                NodeKind::CitationReference { .. } | NodeKind::FootnoteReference { .. } => {
                    out.push_str("[?]")
                }
                NodeKind::Comment | NodeKind::Image { .. } | NodeKind::Raw { .. } => {}
                NodeKind::Math { latex } => out.push_str(&format!(":math:`{latex}`")),
                NodeKind::Reference { name, .. } if tree.node(id).children.is_empty() => {
                    out.push_str(name)
                }
                NodeKind::Text(text) => out.push_str(text),
                NodeKind::TitleReference => {
                    schedule_inline_wrapper(tree, id, "\u{2018}", "\u{2019}", &mut tasks)
                }
                _ => {
                    for &child in tree.node(id).children.iter().rev() {
                        tasks.push(InlineTextTask::Enter(child));
                    }
                }
            },
        }
    }
    out
}

fn schedule_inline_wrapper(
    tree: &Doctree,
    id: NodeId,
    open: &str,
    close: &str,
    tasks: &mut Vec<InlineTextTask>,
) {
    tasks.push(InlineTextTask::Append(close.to_string()));
    for &child in tree.node(id).children.iter().rev() {
        tasks.push(InlineTextTask::Enter(child));
    }
    tasks.push(InlineTextTask::Append(open.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_rst_with_source;

    #[test]
    fn renders_a_section_title_with_underline() {
        // A lone top-level section is promoted into the document title by
        // the parser; real Sphinx never promotes (`doctitle_xform=False`)
        // so this heading is effectively still "depth 0" and uses the
        // first `text_sectionchars` entry ('*'), not a distinct char.
        let tree = parse_rst_with_source("Title\n=====\n\nBody text.\n", "<string>");
        let out = text(&tree);
        assert!(out.starts_with("Title\n*****\n"));
        assert!(out.contains("Body text."));
        // The promoted title must be rendered exactly once, not duplicated.
        assert_eq!(out.matches("Title").count(), 1);
    }

    #[test]
    fn nested_sections_use_rotating_underline_chars() {
        let tree = parse_rst_with_source("Top\n===\n\nSub\n---\n\nbody\n", "<string>");
        let out = text(&tree);
        assert!(out.contains("Top\n***\n"));
        assert!(out.contains("Sub\n===\n"));
    }

    #[test]
    fn emphasis_and_strong_use_rst_markers() {
        let tree = parse_rst_with_source("A *word* and **another**.\n", "<string>");
        let out = text(&tree);
        assert!(out.contains("*word*"));
        assert!(out.contains("**another**"));
    }

    #[test]
    fn bullet_list_items_get_bullet_prefix() {
        let tree = parse_rst_with_source("- one\n- two\n", "<string>");
        let out = text(&tree);
        assert!(out.contains("- one"));
        assert!(out.contains("- two"));
    }

    #[test]
    fn literal_block_is_indented_and_unwrapped() {
        let tree = parse_rst_with_source("::\n\n    code here\n", "<string>");
        let out = text(&tree);
        assert!(out.contains("   code here"));
    }

    #[test]
    fn comments_produce_no_output() {
        let tree = parse_rst_with_source(".. This is a comment.\n\nVisible.\n", "<string>");
        let out = text(&tree);
        assert!(!out.contains("This is a comment"));
        assert!(out.contains("Visible."));
    }

    #[test]
    fn transition_renders_as_a_dash_rule() {
        let tree = parse_rst_with_source("one\n\n----\n\ntwo\n", "<string>");
        let out = text(&tree);
        assert!(out.contains(&"-".repeat(20)));
    }

    #[test]
    fn empty_document_renders_empty_string() {
        let tree = parse_rst_with_source("", "<string>");
        assert_eq!(text(&tree), "");
    }

    #[test]
    fn preserves_a_trailing_newline_in_paragraph_text() {
        let mut tree = Doctree::new_document("trailing-newline.txt");
        let paragraph = tree.append(tree.root(), NodeKind::Paragraph);
        tree.append(paragraph, NodeKind::Text("already terminated\n".into()));
        assert_eq!(text(&tree), "already terminated\n");
    }

    #[test]
    fn blank_lines_are_not_indented() {
        assert_eq!(
            indent_lines("first\n\nlast", 3),
            "   first\n\n   last"
        );
    }

    #[test]
    fn cpp_object_description_text_uses_visible_signature() {
        let mut tree = Doctree::new_document("api.txt");
        let root = tree.root();
        tree.append(
            root,
            NodeKind::ObjectDescription {
                classes: "cpp cpp function".into(),
                ids: "_CPPv41fv".into(),
                sig_text: "cpp:function void f()".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );
        tree.append(
            root,
            NodeKind::ObjectDescription {
                classes: "python function".into(),
                ids: "python-example".into(),
                sig_text: "python:function example()".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );

        let rendered = text(&tree);

        assert!(rendered.contains("void f()"), "{rendered}");
        assert!(!rendered.contains("cpp:function"), "{rendered}");
        assert!(rendered.contains("python:function example()"), "{rendered}");
    }

    #[test]
    fn deeply_nested_inline_text_does_not_use_call_stack() {
        let mut tree = Doctree::new_document("deep.txt");
        let paragraph = tree.append(tree.root(), NodeKind::Paragraph);
        let mut parent = paragraph;
        for _ in 0..10_000 {
            parent = tree.append(parent, NodeKind::Emphasis);
        }
        tree.append(parent, NodeKind::Text("deep".to_string()));

        let rendered = text(&tree);
        assert!(rendered.contains("deep"));
        assert_eq!(rendered.matches('*').count(), 20_000);
    }
}
