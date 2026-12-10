//! Minimal manpage (troff) writer.
//!
//! Produces a small subset of `man(7)` output suitable for downstream
//! rendering. Not parity-gated against `docutils.writers.manpage`; see
//! `docs/compat.md` for the accepted-deviation note.

use crate::doctree::{Doctree, Node, NodeId, NodeKind};
use std::fmt::Write as _;

/// A deferred unit of output work, driven by an explicit stack instead of
/// renderer-local recursion (see `docs/sphinxdocrs-port-plan.md`'s H12
/// tier). `Enter` dispatches on the node's kind at the given section
/// depth; `EnterListItemChild` mirrors the old `emit_li_child` special
/// case (a list item's leading paragraph doesn't get its own `.PP`);
/// `Append` is a plain string applied verbatim.
enum Task {
    Enter(NodeId, usize),
    EnterListItemChild(NodeId, usize),
    Append(String),
}

/// Push `sub` (already in document order) onto `tasks` such that popping
/// `tasks` yields `sub` in the same order.
fn push_all(tasks: &mut Vec<Task>, sub: Vec<Task>) {
    for t in sub.into_iter().rev() {
        tasks.push(t);
    }
}

/// Schedule `node`'s children (at `depth`) followed by `close`.
fn schedule(node: &Node, depth: usize, close: impl Into<String>, tasks: &mut Vec<Task>) {
    tasks.push(Task::Append(close.into()));
    for &c in node.children.iter().rev() {
        tasks.push(Task::Enter(c, depth));
    }
}

/// Schedule `node`'s children (at `depth`) with no closing text.
fn schedule_children(node: &Node, depth: usize, tasks: &mut Vec<Task>) {
    for &c in node.children.iter().rev() {
        tasks.push(Task::Enter(c, depth));
    }
}

pub fn manpage(
    tree: &Doctree,
    options: &crate::cli::ManOptions,
    _common: &crate::cli::CommonOptions,
) -> String {
    let mut body = String::new();
    let root = tree.root();
    let doc_title = if let NodeKind::Document { title, .. } = &tree.node(root).kind {
        title.clone()
    } else {
        String::new()
    };
    let explicit_title = options
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let header_title = if let Some(t) = explicit_title {
        t.to_uppercase()
    } else if !doc_title.is_empty() {
        doc_title.to_uppercase()
    } else if let Some(first_heading) = find_first_title(tree, root) {
        first_heading.to_uppercase()
    } else {
        "UNTITLED".to_string()
    };
    let section = options
        .section
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("1");
    let _ = writeln!(body, ".TH {} {}", header_title, section);

    let mut has_table = false;
    let mut tasks: Vec<Task> = Vec::new();
    for &c in tree.node(root).children.iter().rev() {
        tasks.push(Task::Enter(c, 0));
    }
    while let Some(task) = tasks.pop() {
        match task {
            Task::Append(s) => body.push_str(&s),
            Task::Enter(id, depth) => {
                emit_enter(tree, id, depth, &mut body, &mut tasks, &mut has_table);
            }
            Task::EnterListItemChild(id, depth) => {
                // Inside an `.IP`, the first paragraph should not
                // introduce its own `.PP` (which resets indentation).
                if let NodeKind::Paragraph = &tree.node(id).kind {
                    let node = tree.node(id);
                    tasks.push(Task::Append("\n".to_string()));
                    for &c in node.children.iter().rev() {
                        tasks.push(Task::Enter(c, depth));
                    }
                } else {
                    emit_enter(tree, id, depth, &mut body, &mut tasks, &mut has_table);
                }
            }
        }
    }
    if has_table {
        format!("'\\\" t\n{body}")
    } else {
        body
    }
}

fn find_first_title(tree: &Doctree, root: NodeId) -> Option<String> {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let node = tree.node(id);
        if matches!(node.kind, NodeKind::Title) {
            let mut text = String::new();
            collect_plain_text(tree, id, &mut text);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        for &c in node.children.iter().rev() {
            stack.push(c);
        }
    }
    None
}

fn collect_plain_text(tree: &Doctree, id: NodeId, out: &mut String) {
    let node = tree.node(id);
    if let NodeKind::Text(s) = &node.kind {
        out.push_str(s);
    }
    for &c in &node.children {
        collect_plain_text(tree, c, out);
    }
}

fn emit_enter(
    tree: &Doctree,
    id: NodeId,
    section_depth: usize,
    out: &mut String,
    tasks: &mut Vec<Task>,
    has_table: &mut bool,
) {
    let node = tree.node(id);
    match &node.kind {
        NodeKind::Emphasis | NodeKind::TitleReference => {
            out.push_str("\\fI");
            schedule(node, section_depth, "\\fR", tasks);
        }
        NodeKind::Strong => {
            out.push_str("\\fB");
            schedule(node, section_depth, "\\fR", tasks);
        }
        NodeKind::Literal => {
            out.push_str("\\fB");
            schedule(node, section_depth, "\\fR", tasks);
        }
        NodeKind::Abbreviation { .. }
        | NodeKind::Keyboard
        | NodeKind::PendingXref { .. }
        | NodeKind::Subscript
        | NodeKind::Superscript => schedule_children(node, section_depth, tasks),
        NodeKind::VersionModified { kind, version } => {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            let prefix = match *kind {
                "added" => "Added in version",
                "changed" => "Changed in version",
                "deprecated" => "Deprecated since version",
                "removed" => "Removed in version",
                _ => "Modified in version",
            };
            out.push_str(".PP\n\\fI");
            out.push_str(prefix);
            out.push(' ');
            out.push_str(&escape(version));
            if node.children.is_empty() {
                out.push_str(".\\fR\n");
            } else {
                out.push_str(":\\fR ");
                let mut sub = Vec::new();
                for (i, &c) in node.children.iter().enumerate() {
                    if i == 0 {
                        sub.push(Task::EnterListItemChild(c, section_depth));
                    } else {
                        sub.push(Task::Enter(c, section_depth));
                    }
                }
                push_all(tasks, sub);
            }
        }
        NodeKind::Rubric => {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            schedule(node, section_depth, "\n", tasks);
        }
        NodeKind::Admonition { kind } => {
            let _ = writeln!(out, ".PP\n\\fB{}\\fR", kind);
            schedule_children(node, section_depth, tasks);
        }
        NodeKind::Attribution => {
            out.push_str(".RS\n-- ");
            schedule(node, section_depth, "\n.RE\n", tasks);
        }
        NodeKind::Bibliographic { tag } => {
            let _ = writeln!(out, ".TP\n{}", tag);
            schedule_children(node, section_depth, tasks);
        }
        NodeKind::BlockQuote => {
            out.push_str(".RS\n");
            schedule(node, section_depth, ".RE\n", tasks);
        }
        NodeKind::BulletList { .. } => {
            let mut sub = Vec::new();
            for &c in &node.children {
                sub.push(Task::Append(".IP \\(bu 2\n".to_string()));
                if let NodeKind::ListItem = &tree.node(c).kind {
                    for &cc in &tree.node(c).children {
                        sub.push(Task::EnterListItemChild(cc, section_depth));
                    }
                }
            }
            push_all(tasks, sub);
        }
        NodeKind::Caption => {
            out.push_str(".PP\n\\fI");
            schedule(node, section_depth, "\\fR\n", tasks);
        }
        NodeKind::Citation { .. } | NodeKind::Footnote { .. } | NodeKind::Label => {}
        NodeKind::CitationReference { .. } | NodeKind::FootnoteReference { .. } => {
            out.push_str("[*]");
        }
        NodeKind::Classifier => {
            out.push_str(" : ");
            schedule(node, section_depth, "\n", tasks);
        }
        NodeKind::Comment => {
            for &c in &node.children {
                if let NodeKind::Text(s) = &tree.node(c).kind {
                    for line in s.split('\n') {
                        let _ = writeln!(out, ".\\\" {}", line);
                    }
                }
            }
        }
        NodeKind::Container { .. } => schedule_children(node, section_depth, tasks),
        NodeKind::Definition | NodeKind::FieldBody => schedule_children(node, section_depth, tasks),
        NodeKind::DefinitionList | NodeKind::FieldList | NodeKind::Docinfo => {
            schedule_children(node, section_depth, tasks)
        }
        NodeKind::DefinitionListItem | NodeKind::Field => {
            out.push_str(".TP\n");
            schedule_children(node, section_depth, tasks);
        }
        NodeKind::Document { .. } => schedule_children(node, section_depth, tasks),
        NodeKind::Entry { .. } => {
            let mut sub = Vec::new();
            for &c in &node.children {
                if let NodeKind::Paragraph = &tree.node(c).kind {
                    for &cc in &tree.node(c).children {
                        sub.push(Task::Enter(cc, section_depth));
                    }
                } else {
                    sub.push(Task::Enter(c, section_depth));
                }
            }
            push_all(tasks, sub);
        }
        NodeKind::EnumeratedList { .. } => {
            let mut sub = Vec::new();
            for (i, &c) in node.children.iter().enumerate() {
                sub.push(Task::Append(format!(".IP {}. 4\n", i + 1)));
                if let NodeKind::ListItem = &tree.node(c).kind {
                    for &cc in &tree.node(c).children {
                        sub.push(Task::EnterListItemChild(cc, section_depth));
                    }
                }
            }
            push_all(tasks, sub);
        }
        NodeKind::Epigraph { .. } => {
            out.push_str(".RS\n");
            schedule(node, section_depth, ".RE\n", tasks);
        }
        NodeKind::Extension { class_name, attrs } => {
            let visit = crate::plugins::invoke_node_visit(class_name, "man", attrs);
            if let Some(open) = &visit {
                out.push_str(open);
            }
            let close = if visit.is_some() {
                crate::plugins::invoke_node_depart(class_name, "man", attrs)
            } else {
                None
            };
            schedule(node, section_depth, close.unwrap_or_default(), tasks);
        }
        NodeKind::FieldName | NodeKind::Term => schedule(node, section_depth, "\n", tasks),
        NodeKind::Figure { .. } => schedule_children(node, section_depth, tasks),
        NodeKind::GenericAdmonition { title, .. } => {
            let _ = writeln!(out, ".PP\n\\fB{}\\fR", title);
            schedule_children(node, section_depth, tasks);
        }
        NodeKind::Image { uri, .. } => {
            let _ = writeln!(out, "[image: {}]", uri);
        }
        NodeKind::Inline { classes } => {
            let role_name = classes
                .split_whitespace()
                .collect::<Vec<_>>()
                .windows(2)
                .find_map(|pair| (pair[0] == "myst-role").then_some(pair[1]));
            match role_name {
                Some("program" | "command" | "cmd" | "option" | "confval" | "strong") => {
                    out.push_str("\\fB");
                    schedule(node, section_depth, "\\fR", tasks);
                }
                Some("file" | "manpage" | "doc" | "emphasis" | "title-reference") => {
                    out.push_str("\\fI");
                    schedule(node, section_depth, "\\fR", tasks);
                }
                _ => schedule_children(node, section_depth, tasks),
            }
        }
        NodeKind::Legend => schedule_children(node, section_depth, tasks),
        NodeKind::ListItem => schedule_children(node, section_depth, tasks),
        NodeKind::LiteralBlock { caption, .. } => {
            if let Some(cap) = caption.as_deref().filter(|s| !s.trim().is_empty()) {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                let _ = writeln!(out, ".sp\n{}", escape(cap.trim()));
            }
            out.push_str(".nf\n");
            let mut code = String::new();
            for &c in &node.children {
                collect_plain_text(tree, c, &mut code);
            }
            out.push_str(&code);
            if !code.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(".fi\n");
        }
        NodeKind::Math { latex } => {
            // Manpages have no math typesetting; render the LaTeX
            // source verbatim wrapped in `$…$` so the original is
            // preserved for downstream tooling.
            out.push('$');
            out.push_str(latex);
            out.push('$');
        }
        NodeKind::MathBlock { latex } => {
            out.push_str(".nf\n");
            out.push_str(latex);
            if !latex.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(".fi\n");
        }
        NodeKind::ObjectDescription { sig_text, .. } => {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            let _ = writeln!(out, ".TP\n\\fB{}\\fR", escape(sig_text));
            let mut sub = Vec::new();
            for (i, &c) in node.children.iter().enumerate() {
                if i == 0 {
                    sub.push(Task::EnterListItemChild(c, section_depth));
                } else {
                    sub.push(Task::Enter(c, section_depth));
                }
            }
            push_all(tasks, sub);
        }
        NodeKind::Paragraph => {
            out.push_str(".PP\n");
            schedule(node, section_depth, "\n", tasks);
        }
        NodeKind::Problematic { .. } => schedule_children(node, section_depth, tasks),
        NodeKind::Section { .. } => schedule_children(node, section_depth + 1, tasks),
        NodeKind::Subtitle { .. } => {
            out.push_str(".SS ");
            schedule(node, section_depth, "\n", tasks);
        }
        NodeKind::SystemMessage { .. } => {}
        NodeKind::Text(s) => out.push_str(&escape(s)),
        NodeKind::Title => {
            let macro_name = match section_depth {
                0 | 1 => ".SH",
                _ => ".SS",
            };
            let _ = write!(out, "{} ", macro_name);
            schedule(node, section_depth, "\n", tasks);
        }
        NodeKind::Toctree { .. } => {}
        NodeKind::Transition => out.push_str(".br\n"),
        NodeKind::Raw { format } => {
            if format == "manpage" || format == "troff" {
                for &c in &node.children {
                    if let NodeKind::Text(s) = &tree.node(c).kind {
                        out.push_str(s);
                    }
                }
            }
        }
        NodeKind::Reference { refuri, .. } => {
            let close = if refuri.is_empty() {
                String::new()
            } else {
                format!(" <{}>", refuri)
            };
            schedule(node, section_depth, close, tasks);
        }
        NodeKind::SubstitutionDefinition { .. } | NodeKind::Target { .. } => {}
        NodeKind::SubstitutionReference { refname } => out.push_str(&escape(refname)),
        NodeKind::Table => {
            if emit_tbl_table(tree, id, section_depth, out) {
                *has_table = true;
            }
        }
        NodeKind::Tgroup { .. } | NodeKind::Thead | NodeKind::Tbody => {
            schedule_children(node, section_depth, tasks)
        }
        NodeKind::Colspec { .. } => {}
        NodeKind::Row => {
            let mut sub = Vec::new();
            for (i, &c) in node.children.iter().enumerate() {
                if i > 0 {
                    sub.push(Task::Append("\t".to_string()));
                }
                sub.push(Task::Enter(c, section_depth));
            }
            sub.push(Task::Append("\n".to_string()));
            push_all(tasks, sub);
        }
    }
}

struct TableRowData {
    is_header: bool,
    cells: Vec<(String, usize)>,
}

fn collect_table_rows(
    tree: &Doctree,
    table_id: NodeId,
    section_depth: usize,
) -> Vec<TableRowData> {
    let mut rows = Vec::new();
    let mut stack = vec![(table_id, false)];
    while let Some((id, in_thead)) = stack.pop() {
        let node = tree.node(id);
        match &node.kind {
            NodeKind::Thead => {
                for &c in node.children.iter().rev() {
                    stack.push((c, true));
                }
            }
            NodeKind::Row => {
                let mut cells = Vec::with_capacity(node.children.len());
                for &entry_id in &node.children {
                    let rendered = render_cell_troff(tree, entry_id, section_depth);
                    let mut plain = String::new();
                    collect_plain_text(tree, entry_id, &mut plain);
                    cells.push((rendered, plain.trim().chars().count()));
                }
                rows.push(TableRowData {
                    is_header: in_thead,
                    cells,
                });
            }
            _ => {
                for &c in node.children.iter().rev() {
                    stack.push((c, in_thead));
                }
            }
        }
    }
    rows
}

fn render_cell_troff(tree: &Doctree, entry_id: NodeId, section_depth: usize) -> String {
    let mut raw = String::new();
    let mut dummy_table = false;
    let mut tasks = vec![Task::Enter(entry_id, section_depth)];
    while let Some(task) = tasks.pop() {
        match task {
            Task::Append(s) => raw.push_str(&s),
            Task::Enter(id, depth) => {
                emit_enter(tree, id, depth, &mut raw, &mut tasks, &mut dummy_table);
            }
            Task::EnterListItemChild(id, depth) => {
                emit_enter(tree, id, depth, &mut raw, &mut tasks, &mut dummy_table);
            }
        }
    }
    let cleaned = raw.replace('\t', " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "\\ ".to_string();
    }
    let mut lines_out = Vec::new();
    for line in trimmed.lines() {
        let line_trimmed = line.trim_end();
        if line_trimmed.starts_with('.') || line_trimmed.starts_with('\'') {
            lines_out.push(format!("\\&{line_trimmed}"));
        } else {
            lines_out.push(line_trimmed.to_string());
        }
    }
    lines_out.join("\n")
}

fn emit_tbl_table(
    tree: &Doctree,
    table_id: NodeId,
    section_depth: usize,
    out: &mut String,
) -> bool {
    let rows = collect_table_rows(tree, table_id, section_depth);
    let ncols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    if rows.is_empty() || ncols == 0 {
        return false;
    }

    let mut col_max = vec![0usize; ncols];
    for row in &rows {
        for (idx, (_, len)) in row.cells.iter().enumerate() {
            col_max[idx] = col_max[idx].max(*len);
        }
    }

    let mut any_expand = false;
    let mut col_specs = Vec::with_capacity(ncols);
    for (idx, &max_len) in col_max.iter().enumerate() {
        if max_len > 20 || (idx + 1 == ncols && !any_expand) {
            any_expand = true;
            col_specs.push("lx");
        } else {
            col_specs.push("l");
        }
    }

    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(".PP\n.TS\nbox;\n");
    out.push_str(&col_specs.join("|"));
    out.push_str(".\n");

    for (r_idx, row) in rows.iter().enumerate() {
        for c_idx in 0..ncols {
            if c_idx > 0 {
                out.push('\t');
            }
            let cell_text = row
                .cells
                .get(c_idx)
                .map(|(t, _)| t.as_str())
                .unwrap_or("\\ ");
            if row.is_header {
                let _ = write!(out, "T{{\n.na\n\\fB{cell_text}\\fR\nT}}");
            } else {
                let _ = write!(out, "T{{\n.na\n{cell_text}\nT}}");
            }
        }
        out.push('\n');
        if r_idx + 1 < rows.len() {
            if row.is_header && !rows[r_idx + 1].is_header {
                out.push_str("=\n");
            } else {
                out.push_str("_\n");
            }
        }
    }
    out.push_str(".TE\n");
    true
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '-' => out.push_str("\\-"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctree::Doctree;

    #[test]
    fn deeply_nested_manpage_does_not_use_call_stack() {
        let mut tree = Doctree::new_document("deep.man");
        let mut parent = tree.root();
        for _ in 0..10_000 {
            parent = tree.append(
                parent,
                NodeKind::Container {
                    classes: String::new(),
                },
            );
        }
        tree.append(parent, NodeKind::Text("deep".to_string()));

        let options = crate::cli::ManOptions::default();
        let common = crate::cli::CommonOptions::default();
        let rendered = manpage(&tree, &options, &common);
        assert!(rendered.contains("deep"));
    }
}
