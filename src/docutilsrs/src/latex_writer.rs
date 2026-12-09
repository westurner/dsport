//! Minimal LaTeX writer.
//!
//! Produces a self-contained LaTeX document body suitable for
//! downstream consumers that want to render the supported node kinds.
//! Output is not parity-gated against `docutils.writers.latex2e`; see
//! `docs/compat.md` for the accepted-deviation note.

use crate::doctree::{Doctree, NodeId, NodeKind};
use std::collections::HashMap;
use std::fmt::Write as _;

const SECTION_CMDS: &[&str] = &[
    "\\section",
    "\\subsection",
    "\\subsubsection",
    "\\paragraph",
    "\\subparagraph",
];

pub fn latex(
    tree: &Doctree,
    _options: &crate::cli::LatexOptions,
    _common: &crate::cli::CommonOptions,
) -> String {
    let mut out = String::new();
    out.push_str("\\documentclass{article}\n");
    out.push_str("\\usepackage[utf8]{inputenc}\n");
    out.push_str("\\usepackage{hyperref}\n");
    out.push_str("\\begin{document}\n");
    let root = tree.root();
    if let NodeKind::Document { title, .. } = &tree.node(root).kind {
        if !title.is_empty() {
            let _ = writeln!(out, "\\title{{{}}}", escape(title));
            out.push_str("\\maketitle\n");
        }
    }
    out.push_str(&latex_body(tree, _options, _common));
    out.push_str("\\end{document}\n");
    out
}

/// Render the body of a LaTeX document without its preamble or root title.
///
/// Sphinx's project-oriented LaTeX builder assembles several source
/// documents into one master file. Keeping this body operation separate from
/// [`latex`] lets that builder reuse the writer without nesting complete
/// LaTeX documents or repeating `\\title`/`\\maketitle` blocks.
pub fn latex_body(
    tree: &Doctree,
    _options: &crate::cli::LatexOptions,
    _common: &crate::cli::CommonOptions,
) -> String {
    let mut out = String::new();
    let mut footnotes = None;
    let root = tree.root();
    for &c in &tree.node(root).children {
        emit(tree, c, 0, &mut footnotes, &mut out);
    }
    out
}

fn emit<'a>(
    tree: &'a Doctree,
    id: NodeId,
    section_depth: usize,
    footnotes: &mut Option<HashMap<&'a str, NodeId>>,
    out: &mut String,
) {
    let node = tree.node(id);
    match &node.kind {
        NodeKind::Emphasis => wrap_cmd(tree, &node.children, "\\emph", section_depth, footnotes, out),
        NodeKind::Strong => wrap_cmd(tree, &node.children, "\\textbf", section_depth, footnotes, out),
        NodeKind::Literal => wrap_cmd(tree, &node.children, "\\texttt", section_depth, footnotes, out),
        NodeKind::Abbreviation { .. }
        | NodeKind::Keyboard
        | NodeKind::PendingXref { .. } 
        | NodeKind::Rubric
        | NodeKind::Subscript
        | NodeKind::Superscript
        | NodeKind::VersionModified { .. } => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::Admonition { kind } => {
            let _ = writeln!(out, "\\textbf{{{}}}\\par", escape(kind));
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::Attribution => {
            out.push_str("\\par\\hfill --- ");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push('\n');
        }
        NodeKind::Bibliographic { tag } => {
            let _ = write!(out, "\\item[{}] ", escape(tag));
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::BlockQuote => {
            out.push_str("\\begin{quote}\n");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\\end{quote}\n");
        }
        NodeKind::BulletList { .. } => {
            out.push_str("\\begin{itemize}\n");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\\end{itemize}\n");
        }
        NodeKind::Caption => {
            out.push_str("\\caption{");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("}\n");
        }
        NodeKind::Classifier => {
            out.push_str(" : ");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::Comment => {
            for &c in &node.children {
                if let NodeKind::Text(s) = &tree.node(c).kind {
                    out.push_str("% ");
                    out.push_str(s);
                    out.push('\n');
                }
            }
        }
        NodeKind::Citation { .. } | NodeKind::Footnote { .. } | NodeKind::Label => {
            // Rendered inline by their references; suppress definitions.
        }
        NodeKind::CitationReference { refid, .. } | NodeKind::FootnoteReference { refid, .. } => {
            if let Some(body) = find_footnote_or_citation_body(tree, refid, section_depth, footnotes) {
                out.push_str("\\footnote{");
                out.push_str(&body);
                out.push('}');
            } else {
                out.push_str("\\footnotemark{}");
            }
        }
        NodeKind::Container { .. } => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::Definition | NodeKind::FieldBody => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::DefinitionList | NodeKind::FieldList | NodeKind::Docinfo => {
            out.push_str("\\begin{description}\n");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\\end{description}\n");
        }
        NodeKind::DefinitionListItem | NodeKind::Field => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::Document { .. } => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::EnumeratedList { .. } => {
            out.push_str("\\begin{enumerate}\n");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\\end{enumerate}\n");
        }
        NodeKind::Epigraph { .. } => {
            out.push_str("\\begin{quote}\n");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\\end{quote}\n");
        }
        NodeKind::Extension { class_name, attrs } => {
            let visit = crate::plugins::invoke_node_visit(class_name, "latex", attrs);
            if let Some(open) = &visit {
                out.push_str(open);
            }
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            if visit.is_some() {
                if let Some(close) = crate::plugins::invoke_node_depart(class_name, "latex", attrs)
                {
                    out.push_str(&close);
                }
            }
        }
        NodeKind::FieldName | NodeKind::Term => {
            out.push_str("\\item[");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("] ");
        }
        NodeKind::Figure { .. } => {
            out.push_str("\\begin{figure}[h]\n\\centering\n");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\\end{figure}\n");
        }
        NodeKind::GenericAdmonition { title, .. } => {
            let _ = writeln!(out, "\\textbf{{{}}}\\par", escape(title));
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::Image { uri, .. } => {
            let _ = writeln!(out, "\\includegraphics{{{}}}", escape(uri));
        }
        NodeKind::Inline { .. } => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::Legend => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::ListItem => {
            out.push_str("\\item ");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::LiteralBlock { .. } => {
            out.push_str("\\begin{verbatim}\n");
            for &c in &node.children {
                if let NodeKind::Text(s) = &tree.node(c).kind {
                    out.push_str(s);
                }
            }
            out.push_str("\n\\end{verbatim}\n");
        }
        NodeKind::Math { latex } => {
            // Inline math in LaTeX output round-trips as `$…$`.
            out.push('$');
            out.push_str(latex);
            out.push('$');
        }
        NodeKind::MathBlock { latex } => {
            // Display math in LaTeX output uses the `equation*`
            // environment (matches docutils' `latex2e` writer for
            // `<math_block>` without a label).
            out.push_str("\\begin{equation*}\n");
            out.push_str(latex);
            if !latex.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("\\end{equation*}\n");
        }
        NodeKind::ObjectDescription { sig_text, .. } => {
            out.push_str("\\begin{quote}\n\\texttt{");
            out.push_str(sig_text);
            out.push_str("}\n\n");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\\end{quote}\n");
        }
        NodeKind::Paragraph => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\n\n");
        }
        NodeKind::Problematic { .. } => {
            out.push_str("\\textcolor{red}{");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push('}');
        }
        NodeKind::Raw { format } => {
            if format == "latex" {
                for &c in &node.children {
                    if let NodeKind::Text(s) = &tree.node(c).kind {
                        out.push_str(s);
                    }
                }
            }
        }
        NodeKind::Reference { refuri, .. } => {
            if refuri.is_empty() {
                for &c in &node.children {
                    emit(tree, c, section_depth, footnotes, out);
                }
            } else {
                let _ = write!(out, "\\href{{{}}}{{", escape(refuri));
                for &c in &node.children {
                    emit(tree, c, section_depth, footnotes, out);
                }
                out.push('}');
            }
        }
        NodeKind::Section { .. } => {
            for &c in &node.children {
                emit(tree, c, section_depth + 1, footnotes, out);
            }
        }
        NodeKind::Subtitle { .. } => {
            out.push_str("\\subsection*{");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("}\n");
        }
        NodeKind::SubstitutionDefinition { .. } => {}
        NodeKind::SubstitutionReference { refname } => {
            out.push_str(&escape(refname));
        }
        NodeKind::SystemMessage { .. } => {
            // Suppressed in body output.
        }
        NodeKind::Table => {
            // Minimal: tabular with l columns; counts cols from first row.
            let cols = first_row_len(tree, id);
            if cols == 0 {
                return;
            }
            let spec: String = std::iter::repeat_n('l', cols).collect();
            let _ = writeln!(out, "\\begin{{tabular}}{{{}}}", spec);
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("\\end{tabular}\n");
        }
        NodeKind::Tgroup { .. } | NodeKind::Thead | NodeKind::Tbody => {
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
        }
        NodeKind::Colspec { .. } => {}
        NodeKind::Row => {
            let kids = &node.children;
            for (i, &c) in kids.iter().enumerate() {
                if i > 0 {
                    out.push_str(" & ");
                }
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str(" \\\\\n");
        }
        NodeKind::Entry { .. } => {
            for &c in &node.children {
                if let NodeKind::Paragraph = &tree.node(c).kind {
                    for &cc in &tree.node(c).children {
                        emit(tree, cc, section_depth, footnotes, out);
                    }
                } else {
                    emit(tree, c, section_depth, footnotes, out);
                }
            }
        }
        NodeKind::Target { .. } => {}
        NodeKind::Text(s) => out.push_str(&escape(s)),
        NodeKind::Title => {
            let cmd = SECTION_CMDS
                .get(section_depth.saturating_sub(1))
                .unwrap_or(&"\\paragraph");
            let _ = write!(out, "{cmd}{{");
            for &c in &node.children {
                emit(tree, c, section_depth, footnotes, out);
            }
            out.push_str("}\n");
        }
        NodeKind::TitleReference => wrap_cmd(tree, &node.children, "\\textit", section_depth, footnotes, out),
        NodeKind::Toctree { .. } => {}
        NodeKind::Transition => out.push_str("\\hrulefill\n"),
    }
}

fn find_footnote_or_citation_body<'a>(
    tree: &'a Doctree,
    refid: &str,
    section_depth: usize,
    footnotes: &mut Option<HashMap<&'a str, NodeId>>,
) -> Option<String> {
    if refid.is_empty() {
        return None;
    }
    let map = footnotes.get_or_insert_with(|| {
        let mut idx = HashMap::new();
        for id in 0..tree.nodes_len() {
            match &tree.node(id).kind {
                NodeKind::Footnote { ids, .. } | NodeKind::Citation { ids, .. } => {
                    for key in ids.split_whitespace() {
                        idx.entry(key).or_insert(id);
                    }
                }
                _ => {}
            }
        }
        idx
    });
    let target_id = *map.get(refid)?;
    let node = tree.node(target_id);
    let mut body = String::new();
    for &child in &node.children {
        if matches!(tree.node(child).kind, NodeKind::Label) {
            continue;
        }
        emit(tree, child, section_depth, footnotes, &mut body);
    }
    let trimmed = body.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn wrap_cmd<'a>(
    tree: &'a Doctree,
    children: &[NodeId],
    cmd: &str,
    section_depth: usize,
    footnotes: &mut Option<HashMap<&'a str, NodeId>>,
    out: &mut String,
) {
    let _ = write!(out, "{cmd}{{");
    for &c in children {
        emit(tree, c, section_depth, footnotes, out);
    }
    out.push('}');
}

fn first_row_len(tree: &Doctree, table_id: NodeId) -> usize {
    let mut stack = vec![table_id];
    while let Some(id) = stack.pop() {
        let node = tree.node(id);
        if let NodeKind::Row = &node.kind {
            return node.children.len();
        }
        for &child in node.children.iter().rev() {
            stack.push(child);
        }
    }
    0
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '$' => out.push_str("\\$"),
            '&' => out.push_str("\\&"),
            '%' => out.push_str("\\%"),
            '#' => out.push_str("\\#"),
            '_' => out.push_str("\\_"),
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            _ => out.push(ch),
        }
    }
    out
}
