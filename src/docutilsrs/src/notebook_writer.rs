//! Optional nbformat writer for supported Docutils tree nodes.

use nbformat::v4::{Cell, CellId, CellMetadata, Metadata, Notebook as NotebookV4};

use crate::ParserOptions;
use crate::doctree::{Doctree, NodeKind};

/// Serialize a supported Docutils tree as nbformat JSON.
pub fn notebook(tree: &Doctree) -> Result<String, String> {
    notebook_with_format(tree, "ipynb")
}

/// Render a supported Docutils tree through an `nbconvertrs` output format.
pub fn notebook_with_format(tree: &Doctree, format: &str) -> Result<String, String> {
    let notebook = notebook_from_doctree(tree, &ParserOptions::default())?;
    nbconvertrs::export_notebook(&notebook, format)
        .map(|result| result.body)
        .map_err(|error| error.to_string())
}

/// Convert supported top-level document blocks into notebook cells.
pub fn notebook_from_doctree(
    tree: &Doctree,
    options: &ParserOptions,
) -> Result<NotebookV4, String> {
    let mut cells = Vec::new();
    for &id in &tree.node(tree.root()).children {
        append_node(tree, id, 0, options, &mut cells)?;
    }
    Ok(NotebookV4 {
        metadata: Metadata::default(),
        nbformat: 4,
        nbformat_minor: 5,
        cells,
    })
}

fn append_node(
    tree: &Doctree,
    id: usize,
    section_depth: usize,
    options: &ParserOptions,
    cells: &mut Vec<Cell>,
) -> Result<(), String> {
    match &tree.node(id).kind {
        NodeKind::Document { .. } => {
            for &child in &tree.node(id).children {
                append_node(tree, child, section_depth, options, cells)?;
            }
        }
        NodeKind::Section { .. } => {
            let children = &tree.node(id).children;
            let title = children
                .iter()
                .find(|&&child| matches!(tree.node(child).kind, NodeKind::Title))
                .map(|&child| node_text(tree, child))
                .unwrap_or_default();
            if !title.is_empty() {
                push_markdown(
                    cells,
                    format!("{} {}\n", "#".repeat((section_depth + 1).min(6)), title),
                )?;
            }
            for &child in children {
                if !matches!(tree.node(child).kind, NodeKind::Title) {
                    append_node(tree, child, section_depth + 1, options, cells)?;
                }
            }
        }
        NodeKind::Title => {
            push_markdown(
                cells,
                format!(
                    "{} {}\n",
                    "#".repeat((section_depth + 1).min(6)),
                    node_text(tree, id)
                ),
            )?;
        }
        NodeKind::LiteralBlock {
            classes, source, ..
        } if classes.split_whitespace().next() == Some("code") => {
            let language = safe_language(classes.split_whitespace().nth(1).unwrap_or("text"));
            let mut metadata = CellMetadata::default();
            metadata
                .additional
                .insert("language".into(), serde_json::Value::String(language));
            cells.push(Cell::Code {
                id: cell_id(cells.len())?,
                metadata,
                execution_count: None,
                source: source
                    .as_deref()
                    .map(source_lines)
                    .unwrap_or_else(|| source_lines(&node_text(tree, id))),
                outputs: Vec::new(),
            });
        }
        NodeKind::LiteralBlock { .. } => {
            let body = node_text(tree, id);
            push_markdown(cells, format!("```\n{body}\n```\n"))?;
        }
        NodeKind::Raw { format } if options.raw_enabled => {
            let metadata = CellMetadata {
                format: Some(format.clone()),
                ..CellMetadata::default()
            };
            cells.push(Cell::Raw {
                id: cell_id(cells.len())?,
                metadata,
                source: source_lines(&node_text(tree, id)),
            });
        }
        NodeKind::Raw { .. } => {}
        NodeKind::Paragraph => {
            let content = node_text(tree, id);
            if !content.is_empty() {
                push_markdown(cells, content)?;
            }
        }
        NodeKind::BulletList { .. } => {
            let content = tree
                .node(id)
                .children
                .iter()
                .map(|&item| format!("- {}", node_text(tree, item).replace('\n', "\n  ")));
            push_markdown(cells, content.collect::<Vec<_>>().join("\n"))?;
        }
        NodeKind::EnumeratedList { .. } => {
            let content = tree
                .node(id)
                .children
                .iter()
                .enumerate()
                .map(|(index, &item)| {
                    format!(
                        "{}. {}",
                        index + 1,
                        node_text(tree, item).replace('\n', "\n   ")
                    )
                });
            push_markdown(cells, content.collect::<Vec<_>>().join("\n"))?;
        }
        NodeKind::BlockQuote => {
            let content = node_text(tree, id)
                .lines()
                .map(|line| format!("> {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            push_markdown(cells, content)?;
        }
        NodeKind::Admonition { kind } => {
            let content = node_text(tree, id);
            push_markdown(
                cells,
                format!("> **{kind}**\n>\n{}", content.replace('\n', "\n> ")),
            )?;
        }
        NodeKind::GenericAdmonition { title, .. } => {
            let content = node_text(tree, id);
            push_markdown(
                cells,
                format!("> **{title}**\n>\n{}", content.replace('\n', "\n> ")),
            )?;
        }
        NodeKind::Text(text) => push_markdown(cells, text.clone())?,
        _ => {
            let content = node_text(tree, id);
            if !content.is_empty() {
                push_markdown(cells, content)?;
            }
        }
    }
    Ok(())
}

fn push_markdown(cells: &mut Vec<Cell>, content: String) -> Result<(), String> {
    cells.push(Cell::Markdown {
        id: cell_id(cells.len())?,
        metadata: CellMetadata::default(),
        source: source_lines(&content),
        attachments: None,
    });
    Ok(())
}

fn cell_id(index: usize) -> Result<CellId, String> {
    CellId::new(&format!("cell-{index}")).map_err(str::to_owned)
}

fn source_lines(source: &str) -> Vec<String> {
    if source.is_empty() {
        vec![String::new()]
    } else {
        source.split_inclusive('\n').map(str::to_owned).collect()
    }
}

fn safe_language(language: &str) -> String {
    let safe = language
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .collect::<String>();
    if safe.is_empty() { "text".into() } else { safe }
}

fn node_text(tree: &Doctree, id: usize) -> String {
    let mut text = String::new();
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        let node = tree.node(id);
        if let NodeKind::Text(value) = &node.kind {
            text.push_str(value);
        }
        pending.extend(node.children.iter().rev().copied());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{notebook, notebook_from_doctree, notebook_with_format};
    use crate::{Doctree, NodeKind, ParserOptions, parse_rst};
    use nbformat::{Notebook, parse_notebook};

    #[test]
    fn writes_sections_paragraphs_and_code_cells() {
        let tree =
            parse_rst("Guide\n=====\n\nParagraph.\n\n.. code-block:: rust\n\n   fn main() {}\n");
        let json = notebook(&tree).unwrap();
        let notebook = match parse_notebook(&json).unwrap() {
            Notebook::V4(notebook) => notebook,
            _ => panic!("expected v4 notebook"),
        };
        assert!(notebook.cells.len() >= 3);
        let code_cells = notebook
            .cells
            .iter()
            .filter(|cell| matches!(cell, nbformat::v4::Cell::Code { .. }))
            .count();
        assert_eq!(code_cells, 1);
        let markdown = notebook_with_format(&tree, "myst").unwrap();
        assert!(markdown.contains("# Guide"));
        assert!(markdown.contains("Paragraph."));
    }

    #[test]
    fn raw_writer_policy_and_unsupported_language_are_safe() {
        let mut tree = crate::Doctree::new_document("raw.rst");
        let raw = tree.append(
            tree.root(),
            crate::doctree::NodeKind::Raw {
                format: "html".into(),
            },
        );
        tree.append(
            raw,
            crate::doctree::NodeKind::Text("<script>bad</script>".into()),
        );
        let notebook = notebook_from_doctree(
            &tree,
            &ParserOptions {
                raw_enabled: false,
                ..ParserOptions::default()
            },
        )
        .unwrap();
        assert!(notebook.cells.is_empty());
    }

    #[test]
    fn writes_supported_nodes_and_empty_content_without_losing_cells() {
        let mut tree = Doctree::new_document("coverage.rst");
        let root = tree.root();

        let empty_section = tree.append(
            root,
            NodeKind::Section {
                ids: String::new(),
                names: String::new(),
                classes: String::new(),
            },
        );
        tree.append(empty_section, NodeKind::Title);

        let section = tree.append(
            root,
            NodeKind::Section {
                ids: String::new(),
                names: String::new(),
                classes: String::new(),
            },
        );
        let heading = tree.append(section, NodeKind::Title);
        tree.append(heading, NodeKind::Text("Heading".into()));
        let section_paragraph = tree.append(section, NodeKind::Paragraph);
        tree.append(section_paragraph, NodeKind::Text("Section content".into()));

        tree.append(root, NodeKind::Paragraph);
        let paragraph = tree.append(root, NodeKind::Paragraph);
        tree.append(paragraph, NodeKind::Text("Paragraph".into()));

        let code_without_language = tree.append(
            root,
            NodeKind::LiteralBlock {
                ids: None,
                classes: "code !!!".into(),
                caption: None,
                source: None,
            },
        );
        tree.append(code_without_language, NodeKind::Text("print(1)".into()));
        tree.append(
            root,
            NodeKind::LiteralBlock {
                ids: None,
                classes: "code".into(),
                caption: None,
                source: Some(String::new()),
            },
        );
        tree.append(
            root,
            NodeKind::LiteralBlock {
                ids: None,
                classes: "code rust".into(),
                caption: None,
                source: Some("fn main() {}".into()),
            },
        );
        let literal = tree.append(
            root,
            NodeKind::LiteralBlock {
                ids: None,
                classes: "literal".into(),
                caption: None,
                source: None,
            },
        );
        tree.append(literal, NodeKind::Text("literal text".into()));

        let raw = tree.append(
            root,
            NodeKind::Raw {
                format: "html".into(),
            },
        );
        tree.append(raw, NodeKind::Text("<p>raw</p>".into()));

        let bullets = tree.append(root, NodeKind::BulletList { bullet: '-' });
        let bullet = tree.append(bullets, NodeKind::ListItem);
        tree.append(bullet, NodeKind::Text("bullet".into()));

        let enumerated = tree.append(
            root,
            NodeKind::EnumeratedList {
                enumtype: "arabic",
                prefix: String::new(),
                suffix: ".".into(),
                start: None,
            },
        );
        let item = tree.append(enumerated, NodeKind::ListItem);
        tree.append(item, NodeKind::Text("numbered".into()));

        let quote = tree.append(root, NodeKind::BlockQuote);
        tree.append(quote, NodeKind::Text("quoted".into()));
        let admonition = tree.append(root, NodeKind::Admonition { kind: "note" });
        tree.append(admonition, NodeKind::Text("note".into()));
        let generic = tree.append(
            root,
            NodeKind::GenericAdmonition {
                title: "Custom".into(),
                classes: String::new(),
            },
        );
        tree.append(generic, NodeKind::Text("custom".into()));

        tree.append(root, NodeKind::Title);
        let container = tree.append(
            root,
            NodeKind::Container {
                classes: String::new(),
            },
        );
        tree.append(container, NodeKind::Text("fallback".into()));
        tree.append(
            root,
            NodeKind::Container {
                classes: String::new(),
            },
        );
        tree.append(root, NodeKind::Text("plain text".into()));

        let notebook = notebook_from_doctree(
            &tree,
            &ParserOptions {
                raw_enabled: true,
                ..ParserOptions::default()
            },
        )
        .unwrap();
        let code_cells = notebook
            .cells
            .iter()
            .filter(|cell| matches!(cell, nbformat::v4::Cell::Code { .. }))
            .count();
        let raw_cells = notebook
            .cells
            .iter()
            .filter(|cell| matches!(cell, nbformat::v4::Cell::Raw { .. }))
            .count();
        assert_eq!(notebook.cells.len(), 16);
        assert_eq!(code_cells, 3);
        assert_eq!(raw_cells, 1);
    }
}
