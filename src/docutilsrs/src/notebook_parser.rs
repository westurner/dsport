//! Optional Jupyter notebook source parser.

use std::path::Path;

use nbconvertrs::{
    ParserSafetyOptions, TransformOptions, detect_input_format, source_to_notebook_with_options,
};
use nbformat::v4::Cell;

use crate::doctree::{Doctree, NodeKind};
use crate::plugins::{NativeSourceParser, ParsedSource, register_native_parser};

/// Markdown handling for notebook cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotebookMarkdownMode {
    /// Parse basic headings, paragraphs, and fenced code without extensions.
    #[default]
    Myst,
    /// Keep Markdown cell content as plain text paragraphs.
    Text,
}

/// Options for parsing notebooks into a Docutils tree.
#[derive(Debug, Clone, Default)]
pub struct NotebookParseOptions {
    /// How Markdown cells are represented.
    pub markdown_mode: NotebookMarkdownMode,
    /// Optional `nbconvertrs` input format override.
    pub input_format: Option<String>,
    /// Optional Markdown cell-splitting policy.
    pub cell_split: Option<String>,
    /// Shared parser safety policy.
    pub parser_options: crate::ParserOptions,
}

/// Parse notebook JSON using default options.
pub fn parse_notebook_to_doctree(source: &str, source_path: &str) -> Result<Doctree, String> {
    parse_notebook_to_doctree_with_options(source, source_path, &NotebookParseOptions::default())
}

/// Parse any supported `nbconvertrs` input format into a Docutils tree.
pub fn parse_notebook_to_doctree_with_options(
    source: &str,
    source_path: &str,
    options: &NotebookParseOptions,
) -> Result<Doctree, String> {
    let input_format = options
        .input_format
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| detect_input_format(Path::new(source_path), source).canonical_name());
    let safety = ParserSafetyOptions {
        file_insertion_enabled: options.parser_options.file_insertion_enabled,
        raw_enabled: options.parser_options.raw_enabled,
        root_prefix: options.parser_options.root_prefix.clone(),
        source_root: options.parser_options.source_root.clone(),
        include_outside_srcroot_patterns: options
            .parser_options
            .include_outside_srcroot_patterns
            .clone(),
    };
    let notebook = source_to_notebook_with_options(
        source,
        &input_format,
        &TransformOptions {
            safety,
            cell_split: options.cell_split.clone(),
        },
    )
    .map_err(|error| error.to_string())?;
    let mut tree = Doctree::new_document(source_path);
    let root = tree.root();
    for cell in notebook.cells {
        append_cell(&mut tree, root, cell, options);
    }
    Ok(tree)
}

fn append_cell(tree: &mut Doctree, root: usize, cell: Cell, options: &NotebookParseOptions) {
    match cell {
        Cell::Code {
            metadata, source, ..
        } => {
            let language = metadata
                .additional
                .get("language")
                .and_then(serde_json::Value::as_str)
                .map(safe_language)
                .unwrap_or_else(|| "text".into());
            let code = source.concat();
            let block = tree.append(
                root,
                NodeKind::LiteralBlock {
                    ids: None,
                    classes: format!("code {language}"),
                    caption: None,
                    source: Some(code.clone()),
                },
            );
            tree.append(block, NodeKind::Text(code));
        }
        Cell::Markdown { source, .. } => {
            let markdown = source.concat();
            match options.markdown_mode {
                NotebookMarkdownMode::Myst => {
                    parse_myst_markdown(tree, root, &markdown);
                }
                NotebookMarkdownMode::Text => {
                    parse_text(tree, root, &markdown);
                }
            }
        }
        Cell::Raw {
            metadata, source, ..
        } if options.parser_options.raw_enabled => {
            let raw = tree.append(
                root,
                NodeKind::Raw {
                    format: metadata.format.unwrap_or_else(|| "html".into()),
                },
            );
            tree.append(raw, NodeKind::Text(source.concat()));
        }
        Cell::Raw { .. } => {}
    }
}

/// Native parser adapter registered for notebook and script file types.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotebookSourceParser;

impl NativeSourceParser for NotebookSourceParser {
    fn name(&self) -> &str {
        "nbconvertrs"
    }

    fn supported_filetypes(&self) -> &[&str] {
        &[
            "notebook",
            "ipynb",
            "jl:light",
            "jl:percent",
            "julia:light",
            "julia:percent",
            "m:light",
            "m:percent",
            "markdown",
            "matlab:light",
            "matlab:percent",
            "md",
            "myst",
            "nbconvertrs",
            "pandoc",
            "py:light",
            "py:percent",
            "python:light",
            "python:percent",
            "qmd",
            "quarto",
            "r:light",
            "r:percent",
        ]
    }

    fn suffixes(&self) -> &[&str] {
        &[".ipynb"]
    }

    fn parse(
        &self,
        source: &str,
        source_path: &str,
        parser_options: &crate::ParserOptions,
    ) -> Result<ParsedSource, String> {
        let tree = parse_notebook_to_doctree_with_options(
            source,
            source_path,
            &NotebookParseOptions {
                parser_options: parser_options.clone(),
                ..NotebookParseOptions::default()
            },
        )?;
        Ok(ParsedSource {
            tree,
            included_files: Vec::new(),
        })
    }
}

/// Register the notebook parser and `.ipynb` suffix.
pub fn register_notebook_parser() -> Result<(), String> {
    register_native_parser(Box::new(NotebookSourceParser))
}

fn parse_text(tree: &mut Doctree, parent: usize, source: &str) {
    let mut paragraph = Vec::new();
    for line in source.lines() {
        if line.trim().is_empty() {
            append_paragraph(tree, parent, &mut paragraph);
        } else {
            paragraph.push(line);
        }
    }
    append_paragraph(tree, parent, &mut paragraph);
}

fn parse_myst_markdown(tree: &mut Doctree, root: usize, source: &str) {
    let lines = source.lines().collect::<Vec<_>>();
    let mut sections: Vec<(usize, usize)> = Vec::new();
    let mut paragraph = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() {
            append_paragraph(tree, current_parent(root, &sections), &mut paragraph);
            index += 1;
            continue;
        }
        if let Some((level, title)) = heading(line) {
            append_paragraph(tree, current_parent(root, &sections), &mut paragraph);
            while sections
                .last()
                .is_some_and(|(section_level, _)| *section_level >= level)
            {
                sections.pop();
            }
            let parent = current_parent(root, &sections);
            let section = tree.append(
                parent,
                NodeKind::Section {
                    ids: String::new(),
                    names: String::new(),
                    classes: String::new(),
                },
            );
            let title_node = tree.append(section, NodeKind::Title);
            tree.append(title_node, NodeKind::Text(title.into()));
            sections.push((level, section));
            index += 1;
            continue;
        }
        if let Some(language) = fence_language(line) {
            append_paragraph(tree, current_parent(root, &sections), &mut paragraph);
            index += 1;
            let mut code = Vec::new();
            while index < lines.len() && !lines[index].trim_start().starts_with("```") {
                code.push(lines[index]);
                index += 1;
            }
            if index < lines.len() {
                index += 1;
            }
            let code = if code.is_empty() {
                String::new()
            } else {
                format!("{}\n", code.join("\n"))
            };
            let block = tree.append(
                current_parent(root, &sections),
                NodeKind::LiteralBlock {
                    ids: None,
                    classes: format!("code {}", safe_language(language)),
                    caption: None,
                    source: Some(code.clone()),
                },
            );
            tree.append(block, NodeKind::Text(code));
            continue;
        }
        paragraph.push(line);
        index += 1;
    }
    append_paragraph(tree, current_parent(root, &sections), &mut paragraph);
}

fn current_parent(root: usize, sections: &[(usize, usize)]) -> usize {
    sections.last().map(|(_, id)| *id).unwrap_or(root)
}

fn append_paragraph(tree: &mut Doctree, parent: usize, lines: &mut Vec<&str>) {
    if lines.is_empty() {
        return;
    }
    let paragraph = lines.join("\n");
    lines.clear();
    let node = tree.append(parent, NodeKind::Paragraph);
    tree.append(node, NodeKind::Text(paragraph));
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let level = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    (1..=6)
        .contains(&level)
        .then(|| {
            trimmed[level..]
                .strip_prefix(' ')
                .map(|title| (level, title))
        })
        .flatten()
}

fn fence_language(line: &str) -> Option<&str> {
    let info = line.trim_start().strip_prefix("```")?;
    Some(info.split_whitespace().next().unwrap_or("text"))
}

fn safe_language(language: &str) -> String {
    let language = language
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .collect::<String>();
    if language.is_empty() {
        "text".into()
    } else {
        language
    }
}

#[cfg(test)]
mod tests {
    use super::{
        NotebookMarkdownMode, NotebookParseOptions, append_cell, parse_myst_markdown,
        parse_notebook_to_doctree, parse_notebook_to_doctree_with_options,
        register_notebook_parser,
    };
    use crate::{Doctree, DocumentFormat, NodeKind, ParserOptions};
    use nbformat::v4::{Cell, CellMetadata};
    use std::path::Path;

    #[test]
    fn parser_discovers_ipynb_suffix_and_handles_cells() {
        register_notebook_parser().unwrap();
        assert_eq!(
            DocumentFormat::from_path(Path::new("guide.ipynb")),
            DocumentFormat::Custom("notebook".into())
        );
        let source = r##"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"cell_type":"markdown","id":"md-0","metadata":{},"source":"# Title\n\nParagraph."},{"cell_type":"code","id":"code-0","metadata":{"language":"rust"},"execution_count":null,"source":"fn main() {}","outputs":[]}]}"##;
        let tree = parse_notebook_to_doctree(source, "guide.ipynb").unwrap();
        assert!(
            (0..tree.nodes_len()).any(|id| matches!(tree.node(id).kind, NodeKind::Section { .. }))
        );
        assert!(
            (0..tree.nodes_len())
                .any(|id| matches!(tree.node(id).kind, NodeKind::LiteralBlock { .. }))
        );
        let dispatched = crate::parse_document_with_options(
            source,
            "guide.ipynb",
            DocumentFormat::Custom("notebook".into()),
            &ParserOptions::default(),
        );
        assert!(
            (0..dispatched.nodes_len())
                .any(|id| matches!(dispatched.node(id).kind, NodeKind::Section { .. }))
        );
    }

    #[test]
    fn text_mode_does_not_interpret_markdown_or_raw_cells() {
        let source = r#"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"cell_type":"markdown","id":"md-0","metadata":{},"source":".. raw:: html\n\n<script>literal</script>\n```python\ncode\n```"},{"cell_type":"raw","id":"raw-0","metadata":{},"source":"unsafe raw cell"}]}"#;
        let tree = parse_notebook_to_doctree_with_options(
            source,
            "guide.ipynb",
            &NotebookParseOptions {
                markdown_mode: NotebookMarkdownMode::Text,
                parser_options: ParserOptions {
                    raw_enabled: false,
                    ..ParserOptions::default()
                },
                ..NotebookParseOptions::default()
            },
        )
        .unwrap();
        assert!(
            !(0..tree.nodes_len()).any(|id| matches!(tree.node(id).kind, NodeKind::Raw { .. }))
        );
        assert!(
            !(0..tree.nodes_len())
                .any(|id| matches!(tree.node(id).kind, NodeKind::LiteralBlock { .. }))
        );
        let text = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Text(value) => Some(value.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains(".. raw:: html"));
    }

    #[test]
    fn parser_accepts_an_explicit_script_format() {
        let tree = parse_notebook_to_doctree_with_options(
            "# %%\nprint('hello')\n",
            "script.txt",
            &NotebookParseOptions {
                input_format: Some("py:percent".into()),
                ..NotebookParseOptions::default()
            },
        )
        .unwrap();
        assert!(
            (0..tree.nodes_len())
                .any(|id| matches!(tree.node(id).kind, NodeKind::LiteralBlock { .. }))
        );
    }

    #[test]
    fn markdown_parser_handles_nested_headings_and_fence_edges() {
        let mut tree = Doctree::new_document("guide.md");
        let root = tree.root();
        parse_myst_markdown(
            &mut tree,
            root,
            "\n# Top\n## Child\n### Nested\n# Next\n####### Too deep\n#No space\nParagraph\n\n```rust\nfn main() {}\n```\n```\n```\n```!!!\ncode\n```\n```python\nunfinished",
        );

        let sections = (0..tree.nodes_len())
            .filter(|&id| matches!(&tree.node(id).kind, NodeKind::Section { .. }))
            .count();
        let literal_blocks = (0..tree.nodes_len())
            .filter(|&id| matches!(&tree.node(id).kind, NodeKind::LiteralBlock { .. }))
            .count();
        assert_eq!(sections, 4);
        assert_eq!(literal_blocks, 4);
    }

    #[test]
    fn empty_input_format_falls_back_and_raw_cells_are_preserved_when_enabled() {
        let source = r#"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"cell_type":"code","id":"code-0","metadata":{},"execution_count":null,"source":"print(1)","outputs":[]},{"cell_type":"raw","id":"raw-0","metadata":{},"source":"<p>raw</p>"}]}"#;
        let tree = parse_notebook_to_doctree_with_options(
            source,
            "guide.ipynb",
            &NotebookParseOptions {
                input_format: Some("  ".into()),
                parser_options: ParserOptions {
                    raw_enabled: true,
                    ..ParserOptions::default()
                },
                ..NotebookParseOptions::default()
            },
        )
        .unwrap();

        let literal_classes = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::LiteralBlock { classes, .. } => Some(classes.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let raw_formats = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Raw { format } => Some(format.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(literal_classes, vec!["code text"]);
        assert_eq!(raw_formats, vec!["html"]);
    }

    #[test]
    fn raw_cells_are_ignored_when_raw_is_disabled() {
        let mut tree = Doctree::new_document("guide.ipynb");
        let root = tree.root();
        let original_node_count = tree.nodes_len();
        append_cell(
            &mut tree,
            root,
            Cell::Raw {
                id: nbformat::v4::CellId::new("raw-0").unwrap(),
                metadata: CellMetadata::default(),
                source: vec!["<p>raw</p>".into()],
            },
            &NotebookParseOptions {
                parser_options: ParserOptions {
                    raw_enabled: false,
                    ..ParserOptions::default()
                },
                ..NotebookParseOptions::default()
            },
        );
        assert_eq!(tree.nodes_len(), original_node_count);
    }

    #[test]
    fn malformed_input_is_reported() {
        assert!(parse_notebook_to_doctree("not json", "bad.ipynb").is_err());
    }
}
