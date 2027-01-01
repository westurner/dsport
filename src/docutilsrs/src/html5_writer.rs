//! Minimal HTML5 writer.
//!
//! Produces a small, predictable subset of `docutils.writers.html5_polyglot`
//! output suitable for downstream consumers that just need semantic HTML
//! for the supported node kinds. This is intentionally not a parity
//! gate; see `docs/compat.md` for the accepted-deviation note.
//!
//! Output is a fragment (no `<html>`/`<head>`/`<body>` envelope).

use crate::doctree::{Doctree, Node, NodeId, NodeKind, SignatureReference};
use crate::signature::{SignatureDisplay, SignatureReplacement, domain_signature_text};
use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Default)]
struct TocLinkIds {
    next_id: u32,
    links: HashMap<(NodeId, String), String>,
    backrefs: HashMap<String, String>,
    module_section_ids: HashMap<NodeId, String>,
    python_object_ids: HashMap<NodeId, String>,
}

struct ContentsLinkContext<'a> {
    contents_node: NodeId,
    ids: &'a mut TocLinkIds,
    allocate_ids: bool,
    backlinks: bool,
}

impl TocLinkIds {
    fn for_tree(tree: &Doctree) -> Self {
        let mut last_id = 0;
        let mut module_section_ids = HashMap::new();
        let mut python_object_ids = HashMap::new();
        let mut actual_parents = HashMap::new();
        for parent_id in 0..tree.nodes_len() {
            for &child_id in &tree.node(parent_id).children {
                actual_parents.insert(child_id, parent_id);
            }
        }
        for id in 0..tree.nodes_len() {
            let generated_id = match &tree.node(id).kind {
                NodeKind::Citation { ids, .. }
                | NodeKind::CitationReference { ids, .. }
                | NodeKind::Document { ids, .. }
                | NodeKind::Figure { ids, .. }
                | NodeKind::Footnote { ids, .. }
                | NodeKind::FootnoteReference { ids, .. }
                | NodeKind::ObjectDescription { ids, .. }
                | NodeKind::Problematic { ids, .. }
                | NodeKind::Section { ids, .. }
                | NodeKind::Target { ids, .. }
                | NodeKind::SystemMessage { ids, .. } => Some(ids.as_str()),
                NodeKind::LiteralBlock { ids: Some(ids), .. } => Some(ids.as_str()),
                _ => None,
            };
            let module_id = match &tree.node(id).kind {
                NodeKind::Target { ids, .. } if ids.starts_with("module-") => Some(ids),
                NodeKind::ObjectDescription { classes, ids, .. }
                    if classes.split_whitespace().any(|class| class == "py")
                        && classes.split_whitespace().last() == Some("module")
                        && ids.starts_with("module-") =>
                {
                    Some(ids)
                }
                _ => None,
            };
            if let Some(module_id) = module_id
                && let Some(parent) = tree.node(id).parent
                && matches!(tree.node(parent).kind, NodeKind::Section { .. })
            {
                let module_target_is_python_object = actual_parents.get(&id).is_some_and(
                    |&actual_parent| {
                        matches!(
                            &tree.node(actual_parent).kind,
                            NodeKind::ObjectDescription { classes, .. }
                                if classes.split_whitespace().any(|class| class == "py")
                        )
                    },
                );
                let section_is_document_title = tree
                    .node(parent)
                    .parent
                    .is_some_and(|ancestor| matches!(tree.node(ancestor).kind, NodeKind::Document { .. }));
                if section_is_document_title || !module_target_is_python_object {
                    module_section_ids
                        .entry(parent)
                        .or_insert_with(|| module_id.clone());
                }
            }
            if let NodeKind::ObjectDescription { classes, ids, .. } = &tree.node(id).kind
                && classes.split_whitespace().any(|class| class == "py")
                && matches!(
                    classes.split_whitespace().last(),
                    Some("method" | "classmethod" | "staticmethod" | "attribute" | "property")
                )
                && !ids.is_empty()
                && let Some(class_name) = python_class_ancestor_name(tree, id)
            {
                let member = ids.strip_prefix('.').unwrap_or(ids);
                let class_prefix = format!("{class_name}.");
                let short_class = class_name.rsplit('.').next().unwrap_or(&class_name);
                let short_class_prefix = format!("{short_class}.");
                let qualified_member = if member.starts_with(&class_prefix) {
                    None
                } else if let Some(suffix) = member.strip_prefix(&short_class_prefix) {
                    Some(format!("{class_name}.{suffix}"))
                } else if !member.contains('.') {
                    Some(format!("{class_name}.{member}"))
                } else {
                    None
                };
                if let Some(qualified_member) = qualified_member {
                    python_object_ids.insert(id, qualified_member);
                }
            }
            if let Some(number) = generated_id
                .and_then(|value| value.strip_prefix("id"))
                .and_then(|value| value.parse::<u32>().ok())
            {
                last_id = last_id.max(number);
            }
        }
        Self {
            next_id: last_id.saturating_add(1).max(1),
            links: HashMap::new(),
            backrefs: HashMap::new(),
            module_section_ids,
            python_object_ids,
        }
    }

    fn link_id(
        &mut self,
        contents_node: NodeId,
        target: &str,
        allocate: bool,
        backlinks: bool,
    ) -> Option<String> {
        let key = (contents_node, target.to_owned());
        if let Some(id) = self.links.get(&key) {
            if backlinks {
                self.backrefs
                    .entry(target.to_owned())
                    .or_insert_with(|| id.clone());
            }
            return Some(id.clone());
        }
        if !allocate {
            return None;
        }
        let id = format!("id{}", self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.links.insert(key, id.clone());
        if backlinks {
            self.backrefs
                .entry(target.to_owned())
                .or_insert_with(|| id.clone());
        }
        Some(id)
    }
}

fn python_class_ancestor_name(tree: &Doctree, id: NodeId) -> Option<String> {
    let mut parent = tree.node(id).parent;
    while let Some(parent_id) = parent {
        if let NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(parent_id).kind
            && classes.split_whitespace().any(|class| class == "py")
            && classes.split_whitespace().last() == Some("class")
        {
            let prefix = sig_text.strip_prefix("class ").unwrap_or(sig_text);
            let name = prefix.split_once('(').map(|(name, _)| name).unwrap_or(prefix);
            if !name.trim().is_empty() {
                return Some(name.trim().to_string());
            }
        }
        parent = tree.node(parent_id).parent;
    }
    None
}

fn python_method_receiver_range(signature: &str, name_end: usize) -> Option<(usize, usize)> {
    if signature.as_bytes().get(name_end) != Some(&b'(') {
        return None;
    }
    let parameters_start = name_end + 1;
    let parameters_end = parameters_start + signature[parameters_start..].find(')')?;
    let parameters = &signature[parameters_start..parameters_end];
    let receiver = parameters
        .split(',')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .trim();
    if !matches!(receiver, "self" | "cls") {
        return None;
    }
    let remove_end = parameters.find(',').map_or(parameters.len(), |comma| {
        let after_comma = &parameters[comma + 1..];
        comma + 1 + after_comma.len() - after_comma.trim_start().len()
    });
    Some((parameters_start, parameters_start + remove_end))
}

fn python_signature_display(
    tree: &Doctree,
    id: NodeId,
    classes: &str,
    object_id: &str,
    sig_text: &str,
) -> SignatureDisplay {
    let object_type = classes.split_whitespace().last().unwrap_or_default();
    let class_ancestor = python_class_ancestor_name(tree, id);
    let mut text = String::with_capacity(sig_text.len());
    let mut replacements = Vec::new();
    let mut offset = 0;
    let mut inserted_len = 0;

    for line in sig_text.split_inclusive('\n') {
        let line_text = line.strip_suffix('\n').unwrap_or(line);
        let insertion = if object_type == "exception"
            && offset == 0
            && !line_text.starts_with("exception ")
        {
            "exception "
        } else {
            ""
        };
        if !insertion.is_empty() {
            inserted_len = insertion.len();
        }
        let keyword_len = usize::from(line_text.starts_with("class ")) * "class ".len();
        let name_start = keyword_len;
        let name_end = line_text[name_start..]
            .find(['(', ':', '='])
            .map_or(line_text.len(), |index| name_start + index);
        let name = &line_text[name_start..name_end];
        let display_name = if matches!(object_type, "class" | "exception") {
            if name.contains('.') {
                name.to_string()
            } else if let Some((module_name, object_name)) = object_id.rsplit_once('.')
                && object_name == name
            {
                format!("{module_name}.{name}")
            } else {
                name.to_string()
            }
        } else if object_type == "data" {
            name.to_string()
        } else if let Some(class_name) = &class_ancestor {
            let short_class = class_name.rsplit('.').next().unwrap_or(class_name);
            name.strip_prefix(&format!("{class_name}."))
                .or_else(|| name.strip_prefix(&format!("{short_class}.")))
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if matches!(object_type, "method" | "classmethod" | "staticmethod" | "property" | "attribute") {
                        name.rsplit('.').next().unwrap_or(name).to_string()
                    } else {
                        name.to_string()
                    }
                })
        } else if matches!(
            object_type,
            "method" | "classmethod" | "staticmethod" | "property" | "attribute"
        ) {
            name.rsplit('.').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(".")
        } else {
            name.rsplit('.').next().unwrap_or(name).to_string()
        };
        let display_name = if object_type == "property" {
            format!("property {display_name}")
        } else {
            display_name
        };
        let replacement_start = offset + inserted_len + name_start;
        let replacement_end = offset + inserted_len + name_end;
        if display_name != name {
            replacements.push(SignatureReplacement {
                start: replacement_start,
                end: replacement_end,
                replacement_len: display_name.len(),
            });
        }

        let receiver_range = if class_ancestor.is_some()
            && matches!(object_type, "method" | "classmethod")
        {
            python_method_receiver_range(line_text, name_end)
        } else {
            None
        };
        if let Some((start, end)) = receiver_range {
            replacements.push(SignatureReplacement {
                start: offset + inserted_len + start,
                end: offset + inserted_len + end,
                replacement_len: 0,
            });
        }

        text.push_str(insertion);
        text.push_str(&line_text[..name_start]);
        text.push_str(&display_name);
        if let Some((start, end)) = receiver_range {
            text.push_str(&line_text[name_end..start]);
            text.push_str(&line_text[end..]);
        } else {
            text.push_str(&line_text[name_end..]);
        }
        if line.ends_with('\n') {
            text.push('\n');
        }
        offset += line.len();
    }

    SignatureDisplay {
        text,
        removed_prefix: 0,
        insertion_point: 0,
        inserted_len,
        replacements,
    }
}

fn collect_toc_link_ids(tree: &Doctree) -> TocLinkIds {
    let mut ids = TocLinkIds::for_tree(tree);
    for id in 0..tree.nodes_len() {
        if let NodeKind::Container { classes } = &tree.node(id).kind
            && classes.split_whitespace().any(|class| class == "contents")
        {
            let _ = render_contents(tree, id, classes, &mut ids, true);
        }
    }
    ids
}

pub fn html5(
    tree: &Doctree,
    options: &crate::cli::Html5Options,
    common: &crate::cli::CommonOptions,
) -> String {
    let mut toc_link_ids = collect_toc_link_ids(tree);
    let mut out = String::new();
    let root = tree.root();
    let mut tasks: Vec<Task> = Vec::new();
    for &c in tree.node(root).children.iter().rev() {
        tasks.push(Task::Enter(c));
    }
    while let Some(task) = tasks.pop() {
        match task {
            Task::Append(s) => out.push_str(&s),
            Task::Enter(id) => emit_enter(tree, id, &mut out, options, &mut toc_link_ids, &mut tasks),
        }
    }

    // Add generator / date string to end of document
    let include_generator = common.no_generator.is_none() && common.generator.is_some();
    let datestamp = get_datestamp(common);
    if include_generator || datestamp.is_some() {
        if include_generator {
            out.push_str("Generated by <a href=\"https://docutils.sourceforge.io/\">Docutils</a> from <a href=\"https://docutils.sourceforge.io/rst.html\">reStructuredText</a> source.");
        }
        if let Some(date_str) = datestamp {
            if include_generator {
                out.push('\n');
            }
            out.push_str("Generated on: ");
            out.push_str(&escape(&date_str));
            out.push('.');
        }
    }

    out
}

fn write_signature_text(out: &mut String, sig_text: &str, references: &[SignatureReference]) {
    let mut cursor = 0;
    for reference in references {
        if reference.start < cursor
            || reference.end > sig_text.len()
            || reference.start >= reference.end
        {
            continue;
        }
        write_signature_fragment(out, &sig_text[cursor..reference.start]);
        let _ = write!(
            out,
            "<a class=\"{}\" href=\"{}\">",
            escape(&reference.classes),
            escape(&reference.uri)
        );
        write_signature_fragment(out, &sig_text[reference.start..reference.end]);
        out.push_str("</a>");
        cursor = reference.end;
    }
    write_signature_fragment(out, &sig_text[cursor..]);
}

fn write_python_signature_text(
    out: &mut String,
    sig_text: &str,
    references: &[SignatureReference],
) {
    let mut cursor = 0;
    for reference in references {
        if reference.start < cursor
            || reference.end > sig_text.len()
            || reference.start >= reference.end
        {
            continue;
        }
        let short_reference =
            reference.start > cursor && sig_text.as_bytes().get(reference.start - 1) == Some(&b'~');
        let prefix_end = reference.start - usize::from(short_reference);
        write_signature_fragment(out, &sig_text[cursor..prefix_end]);
        let _ = write!(
            out,
            "<a class=\"{}\" href=\"{}\">",
            escape(&reference.classes),
            escape(&reference.uri)
        );
        let target = &sig_text[reference.start..reference.end];
        let label = if short_reference {
            target.rsplit('.').next().unwrap_or(target)
        } else {
            target
        };
        write_signature_fragment(out, label);
        out.push_str("</a>");
        cursor = reference.end;
    }
    write_signature_fragment(out, &sig_text[cursor..]);
}

fn write_signature_fragment(out: &mut String, fragment: &str) {
    let mut lines = fragment.split('\n');
    if let Some(first) = lines.next() {
        out.push_str(&escape(first));
    }
    for line in lines {
        out.push_str("<br />");
        out.push_str(&escape(line));
    }
}

fn signature_references_after_display(
    references: &[SignatureReference],
    display: &SignatureDisplay,
) -> Vec<SignatureReference> {
    references
        .iter()
        .filter_map(|reference| {
            let start = reference.start.checked_sub(display.removed_prefix)?;
            let end = reference.end.checked_sub(display.removed_prefix)?;
            let start_shift = if reference.start >= display.insertion_point {
                display.inserted_len
            } else {
                0
            };
            let end_shift = if reference.end > display.insertion_point {
                display.inserted_len
            } else {
                0
            };
            Some(SignatureReference {
                start: signature_position_after_replacements(
                    start + start_shift,
                    false,
                    &display.replacements,
                ),
                end: signature_position_after_replacements(
                    end + end_shift,
                    true,
                    &display.replacements,
                ),
                uri: reference.uri.clone(),
                classes: reference.classes.clone(),
            })
        })
        .collect()
}

fn signature_position_after_replacements(
    position: usize,
    is_end: bool,
    replacements: &[SignatureReplacement],
) -> usize {
    let mut shift = 0isize;
    let position = position as isize;
    for replacement in replacements {
        let start = replacement.start as isize;
        let end = replacement.end as isize;
        let replacement_len = replacement.replacement_len as isize;
        let delta = replacement_len - (end - start);
        if position < start {
            break;
        }
        if position <= end {
            if position == end {
                return (end + shift + delta) as usize;
            }
            if position == start || !is_end {
                return (start + shift) as usize;
            }
            return (start + shift + replacement_len) as usize;
        }
        shift += delta;
    }
    (position + shift).max(0) as usize
}

enum Task {
    Enter(NodeId),
    Append(String),
}

/// Schedule `node`'s children (in document order) followed by `close`,
/// applied after any tasks already on the stack. Since `tasks` is a LIFO
/// stack, `close` is pushed first so it ends up underneath (and
/// therefore runs after) the children.
fn schedule(node: &Node, close: impl Into<String>, tasks: &mut Vec<Task>) {
    tasks.push(Task::Append(close.into()));
    for &c in node.children.iter().rev() {
        tasks.push(Task::Enter(c));
    }
}

fn literal_block_line_count(tree: &Doctree, root: NodeId) -> usize {
    let mut text = String::new();
    let mut pending = tree.node(root).children.clone();
    while let Some(id) = pending.pop() {
        match &tree.node(id).kind {
            NodeKind::Text(value) => text.push_str(value),
            _ => pending.extend(tree.node(id).children.iter().rev().copied()),
        }
    }
    text.split('\n').count().max(1)
}

fn glossary_term_id(tree: &Doctree, term: NodeId) -> Option<String> {
    let mut ancestor = tree.node(term).parent;
    let mut in_glossary = false;
    while let Some(id) = ancestor {
        let node = tree.node(id);
        if matches!(&node.kind, NodeKind::Container { classes } if classes.split_whitespace().any(|class| class == "glossary"))
        {
            in_glossary = true;
            break;
        }
        ancestor = node.parent;
    }
    if !in_glossary {
        return None;
    }

    fn collect_text(tree: &Doctree, id: NodeId, out: &mut String) {
        match &tree.node(id).kind {
            NodeKind::Text(text) => out.push_str(text),
            _ => {
                for &child in &tree.node(id).children {
                    collect_text(tree, child, out);
                }
            }
        }
    }

    let mut term_text = String::new();
    collect_text(tree, term, &mut term_text);
    let mut id = String::from("term-");
    let mut last_dash = true;
    for character in term_text.trim().chars() {
        if character.is_ascii_alphanumeric() {
            id.push(character);
            last_dash = false;
        } else if !last_dash {
            id.push('-');
            last_dash = true;
        }
    }
    while id.ends_with('-') {
        id.pop();
    }
    (id.len() > "term-".len()).then_some(id)
}

fn wrap(node: &Node, tag: &str, out: &mut String, tasks: &mut Vec<Task>) {
    let _ = write!(out, "<{tag}>");
    schedule(node, format!("</{tag}>"), tasks);
}

fn wrap_block(node: &Node, tag: &str, out: &mut String, tasks: &mut Vec<Task>) {
    let _ = write!(out, "<{tag}>");
    schedule(node, format!("</{tag}>\n"), tasks);
}

fn wrap_with_class(node: &Node, tag: &str, class: &str, out: &mut String, tasks: &mut Vec<Task>) {
    let _ = write!(out, "<{tag} class=\"{class}\">");
    schedule(node, format!("</{tag}>"), tasks);
}

fn heading_level(tree: &Doctree, id: NodeId) -> usize {
    let mut level = 0;
    let mut parent = tree.node(id).parent;
    while let Some(parent_id) = parent {
        if matches!(tree.node(parent_id).kind, NodeKind::Section { .. }) {
            level += 1;
        }
        parent = tree.node(parent_id).parent;
    }
    level.clamp(1, 6)
}

fn toctree_level(tree: &Doctree, id: NodeId) -> Option<usize> {
    let mut level = 1;
    let mut parent = tree.node(id).parent;
    while let Some(parent_id) = parent {
        match &tree.node(parent_id).kind {
            NodeKind::ListItem => level += 1,
            NodeKind::Container { classes } if classes == "toctree-wrapper compound" => {
                return Some(level);
            }
            _ => {}
        }
        parent = tree.node(parent_id).parent;
    }
    None
}

fn contents_text(tree: &Doctree, id: NodeId) -> String {
    match &tree.node(id).kind {
        NodeKind::Text(text) => text.clone(),
        _ => tree
            .node(id)
            .children
            .iter()
            .map(|&child| contents_text(tree, child))
            .collect(),
    }
}

fn section_title(tree: &Doctree, id: NodeId) -> Option<String> {
    tree.node(id).children.iter().find_map(|&child| {
        matches!(tree.node(child).kind, NodeKind::Title).then(|| contents_text(tree, child))
    })
}

fn render_contents_list(
    tree: &Doctree,
    parent: NodeId,
    level: usize,
    depth: usize,
    out: &mut String,
    links: &mut ContentsLinkContext<'_>,
) -> bool {
    let sections = tree
        .node(parent)
        .children
        .iter()
        .filter_map(|&id| match &tree.node(id).kind {
            NodeKind::Section { ids, .. } => section_title(tree, id).map(|title| (id, ids, title)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if sections.is_empty() {
        return false;
    }

    out.push_str("<ul class=\"simple\">\n");
    for (id, ids, title) in sections {
        let target = ids.split_whitespace().next().unwrap_or(ids);
        if let Some(link_id) = links
            .ids
            .link_id(
                links.contents_node,
                target,
                links.allocate_ids,
                links.backlinks,
            )
        {
            let _ = write!(
                out,
                "<li><p><a class=\"reference internal\" href=\"#{}\" id=\"{}\">{}</a></p>",
                escape(target),
                escape(&link_id),
                escape(&title)
            );
        } else {
            let _ = write!(
                out,
                "<li><p><a class=\"reference internal\" href=\"#{}\">{}</a></p>",
                escape(target),
                escape(&title)
            );
        }
        if depth == 0 || level < depth {
            let _ = writeln!(out);
            render_contents_list(
                tree,
                id,
                level + 1,
                depth,
                out,
                links,
            );
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ul>\n");
    true
}

fn render_contents(
    tree: &Doctree,
    id: NodeId,
    classes: &str,
    toc_link_ids: &mut TocLinkIds,
    allocate_ids: bool,
) -> String {
    let mut output_classes = Vec::new();
    let mut depth = 0;
    let mut target_id = "contents".to_string();
    let mut backlinks = true;
    for class in classes.split_whitespace() {
        if let Some(value) = class.strip_prefix("sphinxdocrs-contents-depth-") {
            depth = value.parse().unwrap_or(0);
        } else if let Some(value) = class.strip_prefix("sphinxdocrs-contents-id-") {
            target_id = value.to_string();
        } else if class == "sphinxdocrs-contents-backlinks-none" {
            backlinks = false;
        } else {
            output_classes.push(class);
        }
    }

    let mut root = tree.root();
    if output_classes.contains(&"local") {
        let mut ancestor = tree.node(id).parent;
        while let Some(parent) = ancestor {
            if matches!(
                tree.node(parent).kind,
                NodeKind::Document { .. } | NodeKind::Section { .. }
            ) {
                root = parent;
                break;
            }
            ancestor = tree.node(parent).parent;
        }
    }
    let document_title = match &tree.node(root).kind {
        NodeKind::Document { title, .. } => title.as_str(),
        _ => "",
    };
    if matches!(tree.node(root).kind, NodeKind::Document { .. })
        && let Some(&first_section) = tree
            .node(root)
            .children
            .iter()
            .find(|&&child| matches!(tree.node(child).kind, NodeKind::Section { .. }))
        && section_title(tree, first_section)
            .is_some_and(|title| !document_title.is_empty() && title == document_title)
    {
        root = first_section;
    }

    let mut list = String::new();
    let mut links = ContentsLinkContext {
        contents_node: id,
        ids: toc_link_ids,
        allocate_ids,
        backlinks,
    };
    if !render_contents_list(
        tree,
        root,
        1,
        depth,
        &mut list,
        &mut links,
    ) {
        return String::new();
    }

    let title = tree.node(id).children.iter().find_map(|&child| {
        matches!(tree.node(child).kind, NodeKind::Paragraph).then(|| contents_text(tree, child))
    });
    let classes = output_classes.join(" ");
    let mut output = format!(
        "<nav class=\"{}\" id=\"{}\">\n",
        escape(&classes),
        escape(&target_id)
    );
    if let Some(title) = title.filter(|title| !title.is_empty()) {
        let _ = writeln!(output, "<p class=\"topic-title\">{}</p>", escape(&title));
    }
    output.push_str(&list);
    output.push_str("</nav>\n");
    output
}

fn citation_group_bounds(tree: &Doctree, id: NodeId) -> (bool, bool) {
    let Some(parent) = tree.node(id).parent else {
        return (true, true);
    };
    let siblings = &tree.node(parent).children;
    let Some(index) = siblings.iter().position(|&sibling| sibling == id) else {
        return (true, true);
    };
    let is_citation =
        |sibling: &NodeId| matches!(tree.node(*sibling).kind, NodeKind::Citation { .. });
    let first = index == 0 || !is_citation(&siblings[index - 1]);
    let last = index + 1 == siblings.len() || !is_citation(&siblings[index + 1]);
    (first, last)
}

/// Write `id`'s own opening markup (if any) immediately to `out`, then
/// schedule its closing markup and children as `tasks` rather than
/// recursing — see the module doc comment.
fn emit_enter(
    tree: &Doctree,
    id: NodeId,
    out: &mut String,
    options: &crate::cli::Html5Options,
    toc_link_ids: &mut TocLinkIds,
    tasks: &mut Vec<Task>,
) {
    let node = tree.node(id);
    match &node.kind {
        NodeKind::Emphasis => wrap(node, "em", out, tasks),
        NodeKind::Strong => wrap(node, "strong", out, tasks),
        NodeKind::Literal => {
            if !options.docutils_compat || options.sphinx_compat {
                out.push_str("<code class=\"docutils literal notranslate\"><span class=\"pre\">");
                schedule(node, "</span></code>", tasks);
            } else {
                out.push_str("<span class=\"docutils literal\">");
                schedule(node, "</span>", tasks);
            }
        }
        NodeKind::Abbreviation { explanation } => {
            if explanation.is_empty() {
                out.push_str("<abbr>");
            } else {
                let _ = write!(out, "<abbr title=\"{}\">", escape(explanation));
            }
            schedule(node, "</abbr>", tasks);
        }
        NodeKind::Attribution => {
            out.push_str("<p class=\"attribution\">— ");
            schedule(node, "</p>", tasks);
        }
        NodeKind::Admonition { kind } => {
            // Mirrors docutils' HTML5 writer: a fixed-kind admonition
            // (`.. note::`, `.. seealso::`, ...) renders as
            // `<div class="admonition {kind}"><p class="admonition-title">
            // {Title}</p>{body}</div>` — real Sphinx builds never use
            // `<aside>` for these.
            let title = match *kind {
                "attention" => "Attention",
                "caution" => "Caution",
                "danger" => "Danger",
                "error" => "Error",
                "hint" => "Hint",
                "important" => "Important",
                "note" => "Note",
                "seealso" => "See also",
                "tip" => "Tip",
                "warning" => "Warning",
                _ => kind,
            };
            let _ = writeln!(out, "<div class=\"admonition {kind}\">");
            let _ = writeln!(out, "<p class=\"admonition-title\">{}</p>", escape(title));
            schedule(node, "</div>\n", tasks);
        }
        NodeKind::Bibliographic { tag } => {
            let _ = write!(out, "<dt>{tag}</dt><dd>");
            schedule(node, "</dd>", tasks);
        }
        NodeKind::BlockQuote => wrap(node, "blockquote", out, tasks),
        NodeKind::BulletList { .. } => {
            if toctree_level(tree, id).is_some() {
                out.push_str("<ul>\n");
                schedule(node, "</ul>\n", tasks);
            } else {
                if is_compactable(tree, id, options, false) {
                    out.push_str("<ul class=\"simple\">\n");
                } else {
                    out.push_str("<ul>\n");
                }
                schedule(node, "</ul>\n", tasks);
            }
        }
        NodeKind::Caption => {
            let is_figure_caption = node
                .parent
                .is_some_and(|parent| matches!(tree.node(parent).kind, NodeKind::Figure { .. }));
            if is_figure_caption {
                out.push_str("<figcaption>\n<p><span class=\"caption-text\">");
                let close = node
                    .parent
                    .and_then(|parent| match &tree.node(parent).kind {
                        NodeKind::Figure { ids, .. } if !ids.is_empty() => Some(format!(
                            "</span><a class=\"headerlink\" href=\"#{}\" title=\"Link to this image\">¶</a></p>\n</figcaption>\n",
                            escape(ids)
                        )),
                        _ => None,
                    })
                    .unwrap_or_else(|| "</span></p>\n</figcaption>\n".to_string());
                schedule(node, close, tasks);
            } else if node.parent.is_some_and(|parent| {
                matches!(
                    &tree.node(parent).kind,
                    NodeKind::Container { classes } if classes == "toctree-wrapper compound"
                )
            }) {
                out.push_str("<p class=\"caption\" role=\"heading\">");
                schedule(node, "</p>\n", tasks);
            } else {
                wrap(node, "figcaption", out, tasks);
            }
        }
        NodeKind::Citation { ids, .. } => {
            let (first, last) = citation_group_bounds(tree, id);
            if first {
                out.push_str("<div role=\"list\" class=\"citation-list\">\n");
            }
            let _ = writeln!(
                out,
                "<div class=\"citation\" id=\"{}\" role=\"doc-biblioentry\">",
                escape(ids)
            );
            schedule(
                node,
                if last { "</div>\n</div>\n" } else { "</div>\n" },
                tasks,
            );
        }
        NodeKind::CitationReference { refid, .. } => {
            let _ = write!(out, "<a class=\"citation-reference\" href=\"#{refid}\">");
            schedule(node, "</a>", tasks);
        }
        NodeKind::Classifier => wrap_with_class(node, "span", "classifier", out, tasks),
        NodeKind::Comment => {}
        NodeKind::Container { classes } => {
            // `.. container:: classes` — real docutils/Sphinx markup:
            // `<div class="{classes} docutils container">`.
            if classes.split_whitespace().any(|class| class == "contents") {
                out.push_str(&render_contents(tree, id, classes, toc_link_ids, false));
            } else if classes == "c-alias-list" {
                out.push_str("<dl>");
                schedule(node, "</dl>", tasks);
            } else if classes == "cpp-alias-list" {
                out.push_str("<dl>");
                schedule(node, "<dd></dd></dl>", tasks);
            } else if classes == "toctree-wrapper compound" {
                let _ = writeln!(out, "<div class=\"{classes}\">");
                schedule(node, "</div>\n", tasks);
            } else {
                if classes.is_empty() {
                    out.push_str("<div class=\"docutils container\">");
                } else {
                    let _ = write!(out, "<div class=\"{classes} docutils container\">");
                }
                out.push('\n');
                schedule(node, "</div>\n", tasks);
            }
        }
        NodeKind::Definition => {
            out.push_str("<dd>");
            schedule(node, "</dd>\n", tasks);
        }
        NodeKind::DefinitionList => {
            if is_compactable(tree, id, options, false) {
                out.push_str("<dl class=\"simple\">\n");
            } else {
                out.push_str("<dl>\n");
            }
            schedule(node, "</dl>\n", tasks);
        }
        NodeKind::DefinitionListItem => {
            for &c in node.children.iter().rev() {
                tasks.push(Task::Enter(c));
            }
        }
        NodeKind::Docinfo => wrap(node, "dl", out, tasks),
        NodeKind::Document { .. } => {
            for &c in node.children.iter().rev() {
                tasks.push(Task::Enter(c));
            }
        }
        NodeKind::EnumeratedList { .. } => {
            if is_compactable(tree, id, options, false) {
                out.push_str("<ol class=\"simple\">\n");
            } else {
                out.push_str("<ol>\n");
            }
            schedule(node, "</ol>\n", tasks);
        }
        NodeKind::Epigraph { classes } => {
            if classes.is_empty() {
                out.push_str("<blockquote class=\"epigraph\">\n<div>");
            } else {
                let _ = write!(out, "<blockquote class=\"epigraph {classes}\">\n<div>");
            }
            schedule(node, "</div></blockquote>\n", tasks);
        }
        NodeKind::Extension { class_name, attrs } => {
            let visit = crate::plugins::invoke_node_visit(class_name, "html", attrs);
            if let Some(open) = &visit {
                out.push_str(open);
            }
            let close = if visit.is_some() {
                crate::plugins::invoke_node_depart(class_name, "html", attrs)
            } else {
                None
            };
            schedule(node, close.unwrap_or_default(), tasks);
        }
        NodeKind::Field => {
            for &c in node.children.iter().rev() {
                tasks.push(Task::Enter(c));
            }
        }
        NodeKind::FieldBody => wrap(node, "dd", out, tasks),
        NodeKind::FieldList => {
            if is_compactable(tree, id, options, true) {
                wrap_with_class(node, "dl", "field-list simple", out, tasks)
            } else {
                wrap_with_class(node, "dl", "field-list", out, tasks)
            }
        }
        NodeKind::FieldName => wrap(node, "dt", out, tasks),
        NodeKind::Figure { ids, classes } => {
            let class_attr = if classes.is_empty() {
                String::new()
            } else {
                format!(" class=\"{}\"", escape(classes))
            };
            let id_attr = if ids.is_empty() {
                String::new()
            } else {
                format!(" id=\"{}\"", escape(ids))
            };
            let _ = writeln!(out, "<figure{class_attr}{id_attr}>");
            schedule(node, "</figure>\n", tasks);
        }
        NodeKind::Footnote { ids, .. } => {
            let _ = write!(out, "<aside class=\"footnote\" id=\"{ids}\">");
            schedule(node, "</aside>", tasks);
        }
        NodeKind::FootnoteReference { ids, refid, .. } => {
            let style = options.footnote_references.as_deref().unwrap_or("brackets");
            let _ = write!(
                out,
                "<a class=\"{style}\" href=\"#{refid}\" id=\"{ids}\" role=\"doc-noteref\">"
            );
            if style == "brackets" {
                out.push_str("<span class=\"fn-bracket\">[</span>");
                schedule(node, "<span class=\"fn-bracket\">]</span></a>", tasks);
            } else {
                schedule(node, "</a>", tasks);
            }
        }
        NodeKind::GenericAdmonition { title, classes } => {
            // `.. admonition:: Title` (optionally `:class: extra`) — real
            // markup reverses the class order vs. fixed-kind admonitions:
            // `<div class="{classes or 'admonition'} admonition">`.
            if classes.is_empty() {
                out.push_str("<div class=\"admonition\">\n");
            } else {
                let _ = writeln!(out, "<div class=\"{classes} admonition\">");
            }
            let _ = writeln!(out, "<p class=\"admonition-title\">{}</p>", escape(title));
            schedule(node, "</div>\n", tasks);
        }
        NodeKind::Image {
            uri,
            alt,
            width,
            height,
            classes,
        } => {
            let in_figure = node.parent.is_some_and(|parent| {
                matches!(tree.node(parent).kind, NodeKind::Figure { .. })
                    || (matches!(tree.node(parent).kind, NodeKind::Reference { .. })
                        && tree.node(parent).parent.is_some_and(|grandparent| {
                            matches!(tree.node(grandparent).kind, NodeKind::Figure { .. })
                        }))
            });
            let in_reference = node
                .parent
                .is_some_and(|parent| matches!(tree.node(parent).kind, NodeKind::Reference { .. }));
            let link_figure_image = in_figure
                && !in_reference
                && !classes
                    .split_whitespace()
                    .any(|class| class == "no-scaled-link");
            let image_alt = alt.as_deref().unwrap_or(uri);
            if in_figure {
                if link_figure_image {
                    let _ = write!(
                        out,
                        "<a class=\"reference internal image-reference\" href=\"{}\">",
                        escape(uri)
                    );
                }
                out.push_str("<img");
                let _ = write!(out, " alt=\"{}\"", escape(image_alt));
                if !classes.is_empty() {
                    let _ = write!(out, " class=\"{}\"", escape(classes));
                }
                let _ = write!(out, " src=\"{}\"", escape(uri));
                let mut styles = Vec::new();
                if let Some(width) = width {
                    styles.push(format!("width: {};", escape(&css_dimension(width))));
                }
                if let Some(height) = height {
                    styles.push(format!("height: {};", escape(&css_dimension(height))));
                }
                if !styles.is_empty() {
                    let _ = write!(out, " style=\"{}\"", styles.join(" "));
                }
                out.push_str(" />\n");
                if link_figure_image {
                    out.push_str("</a>\n");
                }
            } else {
                let linked = !in_reference
                    && (width.is_some() || height.is_some())
                    && !classes
                        .split_whitespace()
                        .any(|class| class == "no-scaled-link");
                if linked {
                    let _ = write!(
                        out,
                        "<a class=\"reference internal image-reference\" href=\"{}\">",
                        escape(uri)
                    );
                }
                out.push_str("<img");
                let _ = write!(out, " alt=\"{}\"", escape(image_alt));
                if !classes.is_empty() {
                    let _ = write!(out, " class=\"{}\"", escape(classes));
                }
                let _ = write!(out, " src=\"{}\"", escape(uri));
                let mut styles = Vec::new();
                if let Some(width) = width {
                    styles.push(format!("width: {};", escape(&css_dimension(width))));
                }
                if let Some(height) = height {
                    styles.push(format!("height: {};", escape(&css_dimension(height))));
                }
                if !styles.is_empty() {
                    let _ = write!(out, " style=\"{}\"", styles.join(" "));
                }
                out.push_str(" />\n");
                if linked {
                    out.push_str("</a>\n");
                }
            }
        }
        NodeKind::Inline { classes } => {
            let class_tokens = classes.split_whitespace().collect::<Vec<_>>();
            if class_tokens.contains(&"docutils") && class_tokens.contains(&"literal") {
                let _ = write!(
                    out,
                    "<code class=\"{}\"><span class=\"pre\">",
                    escape(classes)
                );
                schedule(node, "</span></code>", tasks);
            } else if classes == "command" {
                out.push_str("<strong class=\"command\">");
                schedule(node, "</strong>", tasks);
            } else if classes.is_empty() {
                out.push_str("<span>");
                schedule(node, "</span>", tasks);
            } else {
                let _ = write!(out, "<span class=\"{classes}\">");
                schedule(node, "</span>", tasks);
            }
        }
        NodeKind::Keyboard => wrap_with_class(node, "kbd", "kbd", out, tasks),
        NodeKind::Label
            if node.parent.is_some_and(|parent| {
                matches!(tree.node(parent).kind, NodeKind::Citation { .. })
            }) =>
        {
            out.push_str("<span class=\"label\"><span class=\"fn-bracket\">[</span>");
            schedule(node, "<span class=\"fn-bracket\">]</span></span>\n", tasks);
        }
        NodeKind::Label
            if node.parent.is_some_and(|parent| {
                matches!(
                    &tree.node(parent).kind,
                    NodeKind::Footnote { backrefs, .. } if !backrefs.is_empty()
                )
            }) =>
        {
            let backref = node
                .parent
                .and_then(|parent| match &tree.node(parent).kind {
                    NodeKind::Footnote { backrefs, .. } => backrefs.split_whitespace().next(),
                    _ => None,
                })
                .expect("footnote label guard requires a back-reference");
            let style = options.footnote_references.as_deref().unwrap_or("brackets");
            out.push_str("<span class=\"label\">");
            if style == "brackets" {
                out.push_str("<span class=\"fn-bracket\">[</span>");
            }
            let _ = write!(
                out,
                "<a role=\"doc-backlink\" href=\"#{}\">",
                escape(backref)
            );
            let close = if style == "brackets" {
                "</a><span class=\"fn-bracket\">]</span></span>\n"
            } else {
                "</a></span>\n"
            };
            schedule(node, close, tasks);
        }
        NodeKind::Label => wrap_with_class(node, "span", "label", out, tasks),
        NodeKind::Legend => wrap_with_class(node, "div", "legend", out, tasks),
        NodeKind::ListItem => {
            if let Some(level) = toctree_level(tree, id) {
                let _ = write!(out, "<li class=\"toctree-l{level}\">");
                schedule(node, "</li>\n", tasks);
            } else {
                out.push_str("<li>");
                schedule(node, "</li>\n", tasks);
            }
        }
        NodeKind::LiteralBlock {
            ids,
            classes,
            caption,
            ..
        } => {
            let language = classes.split_whitespace().nth(1).unwrap_or("text");
            let line_numbers = classes.split_whitespace().any(|class| class == "linenos");
            if classes.split_whitespace().next() == Some("code") {
                if caption.is_some() {
                    if let Some(id) = ids {
                        let _ = write!(
                            out,
                            "<div class=\"literal-block-wrapper docutils container\" id=\"{}\">",
                            escape(id)
                        );
                    } else {
                        out.push_str("<div class=\"literal-block-wrapper docutils container\">");
                    }
                    let caption = caption.as_deref().unwrap_or_default();
                    if let Some(id) = ids {
                        let _ = write!(
                            out,
                            "<div class=\"code-block-caption\"><span class=\"caption-text\">{}</span><a class=\"headerlink\" href=\"#{}\" title=\"Link to this code\">¶</a></div>",
                            escape(caption),
                            escape(id)
                        );
                    } else {
                        let _ = write!(
                            out,
                            "<div class=\"code-block-caption\"><span class=\"caption-text\">{}</span></div>",
                            escape(caption)
                        );
                    }
                }
                if line_numbers {
                    out.push_str(
                        "<table class=\"highlighttable\"><tr><td class=\"linenos\"><div class=\"linenodiv\"><pre>",
                    );
                    for number in 1..=literal_block_line_count(tree, id) {
                        let _ = writeln!(out, "<span class=\"normal\">{number}</span>");
                    }
                    out.push_str("</pre></div></td><td class=\"code\">");
                }
                let _ = write!(
                    out,
                    "<div class=\"highlight-{language} notranslate\"><div class=\"highlight\"><pre>"
                );
                out.push_str("<span></span>");
                let mut close = if line_numbers {
                    "</pre></div></div></td></tr></table>".to_string()
                } else {
                    "\n</pre></div>\n</div>\n".to_string()
                };
                if caption.is_some() {
                    close.push_str("</div>");
                }
                schedule(node, close, tasks);
            } else if classes.is_empty() {
                out.push_str("<pre>");
                schedule(node, "</pre>", tasks);
            } else {
                let _ = write!(out, "<pre class=\"{classes}\">");
                schedule(node, "</pre>", tasks);
            }
        }
        NodeKind::Math { latex } => {
            let backend = get_math_backend(options);
            out.push_str(&mathrenderrs::render(
                backend,
                mathrenderrs::MathDisplay::Inline,
                latex,
            ));
        }
        NodeKind::MathBlock { latex } => {
            let backend = get_math_backend(options);
            out.push_str(&mathrenderrs::render(
                backend,
                mathrenderrs::MathDisplay::Block,
                latex,
            ));
        }
        NodeKind::ObjectDescription {
            classes,
            ids,
            sig_text,
            signature_references,
            source_link,
            ..
        } => {
            let object_id = toc_link_ids
                .python_object_ids
                .get(&id)
                .map(String::as_str)
                .unwrap_or(ids);
            let object_type = classes.split_whitespace().last().unwrap_or_default();
            let is_namespace_control = matches!(object_type, "namespace-push" | "namespace-pop")
                && classes
                    .split_whitespace()
                    .any(|class| matches!(class, "c" | "cpp"));
            let is_python_module_context = object_type == "module"
                && classes.split_whitespace().any(|class| class == "py");
            if options.sphinx_compat && is_python_module_context {
                return;
            }
            if is_namespace_control {
                schedule(node, "", tasks);
            } else if classes == "c-alias-signature" {
                out.push_str("<dt class=\"sig sig-object c\">");
                if signature_references.is_empty() {
                    out.push_str(&escape(sig_text));
                } else {
                    write_signature_text(out, sig_text, signature_references);
                }
                out.push_str("<br />");
                schedule(node, "</dt>", tasks);
            } else if classes == "cpp-alias-signature" {
                out.push_str("<dt class=\"sig sig-object cpp\">");
                if signature_references.is_empty() {
                    out.push_str(&escape(sig_text));
                } else {
                    write_signature_text(out, sig_text, signature_references);
                }
                out.push_str("<br />");
                schedule(node, "</dt>", tasks);
            } else {
                let signature_domain = classes
                    .split_whitespace()
                    .find(|class| matches!(*class, "c" | "cpp"));
                let is_cpp = signature_domain == Some("cpp");
                let is_c = signature_domain == Some("c");
                let rendered_classes = if is_cpp || is_c {
                    let mut unique = Vec::new();
                    for class in classes.split_whitespace() {
                        if !unique.contains(&class) {
                            unique.push(class);
                        }
                    }
                    unique.join(" ")
                } else {
                    classes.to_string()
                };
                let signature_display = if is_cpp || is_c {
                    domain_signature_text(sig_text)
                } else if options.sphinx_compat
                    && classes.split_whitespace().any(|class| class == "py")
                {
                    python_signature_display(tree, id, classes, ids, sig_text)
                } else {
                    SignatureDisplay {
                        text: sig_text.clone(),
                        removed_prefix: 0,
                        insertion_point: 0,
                        inserted_len: 0,
                        replacements: Vec::new(),
                    }
                };
                let visible_signature = &signature_display.text;
                let visible_references =
                    signature_references_after_display(signature_references, &signature_display);
                if classes.is_empty() {
                    out.push_str("<dl>");
                } else {
                    let _ = write!(out, "<dl class=\"{}\">", escape(&rendered_classes));
                }
                if classes.split_whitespace().any(|class| class == "py") {
                    if object_id.is_empty() {
                        out.push_str("<dt class=\"sig sig-object py\">");
                    } else {
                        let _ = write!(
                            out,
                            "<dt class=\"sig sig-object py\" id=\"{}\">",
                            escape(object_id)
                        );
                    }
                } else if is_cpp || is_c {
                    let domain = signature_domain.unwrap_or_default();
                    if object_id.is_empty() {
                        let _ = write!(out, "<dt class=\"sig sig-object {domain}\">");
                    } else {
                        let _ = write!(
                            out,
                            "<dt class=\"sig sig-object {domain}\" id=\"{}\">",
                            escape(object_id)
                        );
                    }
                } else {
                    if object_id.is_empty() {
                        out.push_str("<dt>");
                    } else {
                        let _ = write!(out, "<dt id=\"{}\">", escape(object_id));
                    }
                }
                if !visible_references.is_empty() || visible_signature.contains('\n') {
                    if classes.split_whitespace().any(|class| class == "py") {
                        write_python_signature_text(out, visible_signature, &visible_references);
                    } else {
                        write_signature_text(out, visible_signature, &visible_references);
                    }
                } else if options.highlight_object_signatures
                    && classes
                        .split_whitespace()
                        .any(|class| matches!(class, "rust" | "lean"))
                {
                    let lexer_name = if classes.split_whitespace().any(|class| class == "lean") {
                        "lean4"
                    } else {
                        "rust"
                    };
                    #[cfg(feature = "syntax-highlighting")]
                    if let Some(highlighted) = highlight_object_signature(lexer_name, visible_signature) {
                        out.push_str(&highlighted);
                    } else {
                        out.push_str(&escape(visible_signature));
                    }
                    #[cfg(not(feature = "syntax-highlighting"))]
                    out.push_str(&escape(visible_signature));
                } else {
                    out.push_str(&escape(visible_signature));
                }
                if let Some(source_link) = source_link {
                    let _ = write!(
                        out,
                        "<a class=\"reference internal\" href=\"{}\"><span class=\"viewcode-link\">[source]</span></a>",
                        escape(source_link)
                    );
                }
                if !object_id.is_empty() {
                    let escaped_id = escape(object_id);
                    let _ = write!(
                        out,
                        "<a class=\"headerlink\" href=\"#{escaped_id}\" title=\"Link to this definition\">¶</a>"
                    );
                }
                out.push_str("</dt><dd>");
                schedule(node, "</dd></dl>", tasks);
            }
        }
        NodeKind::Paragraph => {
            if node
                .parent
                .is_some_and(|parent| matches!(tree.node(parent).kind, NodeKind::ListItem))
            {
                wrap(node, "p", out, tasks);
            } else {
                wrap_block(node, "p", out, tasks);
            }
        }
        NodeKind::PendingXref {
            reftype, refdomain, ..
        } => {
            let role_class = if refdomain.is_empty() {
                escape(reftype)
            } else {
                format!(
                    "{} {}-{}",
                    escape(refdomain),
                    escape(refdomain),
                    escape(reftype)
                )
            };
            wrap_with_class(node, "span", &format!("xref {role_class}"), out, tasks)
        }
        NodeKind::Problematic { refid, ids } => {
            let _ = write!(
                out,
                "<a href=\"#{refid}\"><span class=\"problematic\" id=\"{ids}\">"
            );
            schedule(node, "</span></a>", tasks);
        }
        NodeKind::Raw { format } => {
            if format == "html" {
                // Raw HTML passes through.
                for &c in &node.children {
                    if let NodeKind::Text(s) = &tree.node(c).kind {
                        out.push_str(s);
                    }
                }
            }
        }
        NodeKind::Reference {
            refuri, classes, ..
        } => {
            let is_mailto = refuri.starts_with("mailto:");
            let should_cloak = is_mailto && options.cloak_email_addresses.is_some();
            let mut uri = escape(refuri);
            if should_cloak {
                uri = uri.replace("@", "&#37;&#52;&#48;").replace(".", "&#46;");
            }
            let has_internal_class = classes.split_whitespace().any(|class| class == "internal");
            let has_external_class = classes.split_whitespace().any(|class| class == "external");
            let download_attr = if classes.split_whitespace().any(|class| class == "download") {
                " download=\"\""
            } else {
                ""
            };
            let add_external_link_class = if options.sphinx_compat {
                options.add_external_link_class
            } else {
                options.docutils_compat || options.add_external_link_class
            };
            let link_classes = if !add_external_link_class
                || has_internal_class
                || has_external_class
                || refuri.is_empty()
                || refuri.starts_with('#')
            {
                classes.clone()
            } else if classes.is_empty() {
                "reference external".to_string()
            } else {
                format!("{classes} external")
            };
            if link_classes.is_empty() {
                let _ = write!(out, "<a href=\"{}\"{}>", uri, download_attr);
            } else {
                let _ = write!(
                    out,
                    "<a class=\"{}\" href=\"{}\"{}>",
                    escape(&link_classes),
                    uri,
                    download_attr
                );
            }
            let image_reference = classes
                .split_whitespace()
                .any(|class| class == "image-reference")
                && node
                    .children
                    .iter()
                    .any(|child| matches!(tree.node(*child).kind, NodeKind::Image { .. }));
            tasks.push(Task::Append(if image_reference {
                "</a>\n".to_string()
            } else {
                "</a>".to_string()
            }));
            for &c in node.children.iter().rev() {
                if should_cloak {
                    if let NodeKind::Text(s) = &tree.node(c).kind {
                        let mut cloaked = escape(s);
                        cloaked = cloaked.replace("@", "&#64;").replace(".", "&#46;");
                        tasks.push(Task::Append(cloaked));
                        continue;
                    }
                }
                tasks.push(Task::Enter(c));
            }
        }
        NodeKind::Rubric => wrap_with_class(node, "p", "rubric", out, tasks),
        NodeKind::Section { ids, classes, .. } => {
            let original_id = ids.split_whitespace().next().unwrap_or(ids);
            let section_id = toc_link_ids
                .module_section_ids
                .get(&id)
                .map(String::as_str)
                .unwrap_or(original_id);
            if classes.is_empty() {
                let _ = writeln!(out, "<section id=\"{}\">", escape(section_id));
            } else {
                let _ = writeln!(
                    out,
                    "<section class=\"{}\" id=\"{}\">",
                    escape(classes),
                    escape(section_id)
                );
            }
            if section_id != original_id {
                let _ = write!(out, "<span id=\"{}\"></span>", escape(original_id));
            }
            schedule(node, "</section>\n", tasks);
        }
        NodeKind::SubstitutionDefinition { .. } => {}
        NodeKind::SubstitutionReference { refname } => {
            let _ = write!(out, "{}", escape(refname));
        }
        NodeKind::Subtitle { .. } => wrap_with_class(node, "p", "subtitle", out, tasks),
        NodeKind::Table => {
            let mut classes = vec![];
            if let Some(style) = &options.table_style {
                classes.extend(style.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()));
            }
            if classes.is_empty() {
                wrap(node, "table", out, tasks)
            } else {
                let _ = write!(out, "<table class=\"{}\">", classes.join(" "));
                schedule(node, "</table>", tasks);
            }
        }
        NodeKind::Colspec { .. } => {}
        NodeKind::Row => wrap(node, "tr", out, tasks),
        NodeKind::Tbody => wrap(node, "tbody", out, tasks),
        NodeKind::Tgroup { .. } => {
            for &c in node.children.iter().rev() {
                tasks.push(Task::Enter(c));
            }
        }
        NodeKind::Thead => wrap(node, "thead", out, tasks),
        NodeKind::Entry {
            morecols,
            morerows,
            classes,
        } => {
            let mut tag = String::from("<td");
            if *morecols > 0 {
                let _ = write!(tag, " colspan=\"{}\"", morecols + 1);
            }
            if *morerows > 0 {
                let _ = write!(tag, " rowspan=\"{}\"", morerows + 1);
            }
            if !classes.is_empty() {
                let _ = write!(tag, " class=\"{}\"", escape(classes));
            }
            tag.push('>');
            out.push_str(&tag);
            schedule(node, "</td>", tasks);
        }
        NodeKind::Target { ids, refuri, .. } => {
            if refuri.is_empty() && !ids.is_empty() {
                let _ = write!(out, "<span id=\"{}\"></span>", escape(ids));
            }
        }
        NodeKind::Term => {
            if let Some(id) = glossary_term_id(tree, id) {
                let _ = write!(out, "<dt id=\"{}\">", escape(&id));
                schedule(
                    node,
                    format!(
                        "<a class=\"headerlink\" href=\"#{}\" title=\"Link to this term\">¶</a></dt>",
                        escape(&id)
                    ),
                    tasks,
                );
            } else {
                out.push_str("<dt>");
                schedule(node, "</dt>", tasks);
            }
        }
        NodeKind::Text(s) => {
            let is_literal = node
                .parent
                .is_some_and(|parent| matches!(tree.node(parent).kind, NodeKind::Literal));
            if is_literal {
                let text = escape(s);
                if !options.docutils_compat || options.sphinx_compat {
                    out.push_str(&text.replace('@', "&#64;"));
                } else {
                    out.push_str(&text);
                }
            } else {
                out.push_str(&escape(s));
            }
        }
        NodeKind::Title => {
            let level = heading_level(tree, id);
            let tag = format!("h{level}");
            let section_id = tree.node(id).parent.and_then(|parent| {
                match &tree.node(parent).kind {
                    NodeKind::Section { ids, .. } => Some(
                        toc_link_ids
                            .module_section_ids
                            .get(&parent)
                            .map(String::as_str)
                            .unwrap_or_else(|| ids.split_whitespace().next().unwrap_or(ids)),
                    ),
                    _ => None,
                }
            });
            let toc_backref = section_id.and_then(|target| toc_link_ids.backrefs.get(target));
            let _ = write!(out, "<{tag}>");
            let mut close = String::new();
            if let Some(toc_backref) = toc_backref {
                let _ = write!(
                    out,
                    "<a class=\"toc-backref\" href=\"#{}\" role=\"doc-backlink\">",
                    escape(toc_backref)
                );
                close.push_str("</a>");
            }
            if options.no_section_self_link.is_none()
                && let Some(section_id) = section_id
            {
                let _ = write!(
                    close,
                    "<a class=\"headerlink\" href=\"#{}\" title=\"Link to this heading\">¶</a>",
                    escape(section_id)
                );
            }
            let _ = writeln!(close, "</{tag}>");
            schedule(node, close, tasks);
        }
        NodeKind::TitleReference => wrap(node, "cite", out, tasks),
        NodeKind::Toctree { .. } => {
            // Standalone docutilsrs has no notion of a multi-document
            // project to expand this into; `sphinxdocrs` resolves it
            // into a real subtree before this writer ever sees it (see
            // `BuildEnvironment::resolve_toctree_nodes`). Renders nothing
            // here, matching a `:hidden:` toctree's real behavior.
        }
        NodeKind::Transition => out.push_str("<hr class=\"docutils\" />\n"),
        NodeKind::Subscript => wrap(node, "sub", out, tasks),
        NodeKind::Superscript => wrap(node, "sup", out, tasks),
        NodeKind::SystemMessage { level, ty, .. } => {
            if !options.suppress_system_messages {
                let _ = write!(
                    out,
                    "<aside class=\"system-message level-{level} type-{ty}\">"
                );
                schedule(node, "</aside>", tasks);
            }
        }
        NodeKind::VersionModified { kind, version } => {
            if options.epub_compat
                && let Some(paragraph_id) = node
                    .children
                    .first()
                    .copied()
                    .filter(|child| matches!(tree.node(*child).kind, NodeKind::Paragraph))
            {
                let prefix = match *kind {
                    "added" => "Added in version",
                    "changed" => "Changed in version",
                    "deprecated" => "Deprecated since version",
                    _ => "Modified in version",
                };
                let _ = write!(
                    out,
                    "<div class=\"version{kind}\">\n<p><span class=\"versionmodified {kind}\">{} {}: </span>",
                    prefix,
                    escape(version)
                );
                tasks.push(Task::Append("</div>\n".to_string()));
                for &child in node.children.iter().skip(1).rev() {
                    tasks.push(Task::Enter(child));
                }
                tasks.push(Task::Append("</p>\n".to_string()));
                for &child in tree.node(paragraph_id).children.iter().rev() {
                    tasks.push(Task::Enter(child));
                }
                return;
            }
            let _ = write!(
                out,
                "<div class=\"versionmodified {kind}\"><span class=\"versionmodified\">"
            );
            let prefix = match *kind {
                "added" => "Added in version",
                "changed" => "Changed in version",
                "deprecated" => "Deprecated since version",
                _ => "Modified in version",
            };
            let _ = write!(out, "{} {}", prefix, escape(version));
            if !node.children.is_empty() {
                out.push_str(": </span>");
                schedule(node, "</div>", tasks);
            } else {
                out.push_str(".</span>");
                out.push_str("</div>");
            }
        }
    }
}

#[cfg(feature = "syntax-highlighting")]
fn highlight_object_signature(lexer: &str, signature: &str) -> Option<String> {
    let tokens = pygmentsrs::lex(lexer, signature)?;
    let mut output = format!("<span class=\"highlight highlight-{lexer}\">");
    for (token, text) in tokens {
        let class = pygmentsrs::token::short_name_for_dotted(&token);
        if class.is_empty() {
            output.push_str(&escape(&text));
        } else {
            let _ = write!(output, "<span class=\"{class}\">{}</span>", escape(&text));
        }
    }
    output.push_str("</span>");
    Some(output)
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn css_dimension(value: &str) -> String {
    if value
        .chars()
        .all(|character| character.is_ascii_digit() || character == '.')
    {
        format!("{value}px")
    } else {
        value.to_string()
    }
}

fn get_math_backend(options: &crate::cli::Html5Options) -> mathrenderrs::MathBackend {
    if let Some(format) = &options.math_output {
        let fmt = format
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_lowercase();
        match fmt.as_str() {
            "mathjax" => mathrenderrs::MathBackend::MathJax,
            "html" | "mathml" => mathrenderrs::MathBackend::Ratex, // Fallback since MathML isn't natively MathML here in our backend yet.
            _ => mathrenderrs::MathBackend::default(),
        }
    } else {
        mathrenderrs::MathBackend::default()
    }
}

fn is_compactable(
    tree: &crate::doctree::Doctree,
    node_id: crate::doctree::NodeId,
    options: &crate::cli::Html5Options,
    is_field_list: bool,
) -> bool {
    use crate::doctree::NodeKind;
    let node = tree.node(node_id);

    if is_field_list {
        if options.no_compact_field_lists.is_some() {
            return false;
        }
    } else {
        if options.no_compact_lists.is_some() {
            return false;
        }
    }

    for &child_id in &node.children {
        let child = tree.node(child_id);
        let mut child_content: Vec<crate::doctree::NodeId> = vec![];

        match child.kind {
            NodeKind::Field => {
                if child.children.len() >= 2 {
                    let field_body = tree.node(child.children[1]);
                    child_content = field_body.children.clone();
                }
            }
            NodeKind::DefinitionListItem => {
                if let Some(&def_id) = child.children.last() {
                    let definition = tree.node(def_id);
                    if let NodeKind::Definition = definition.kind {
                        child_content = definition.children.clone();
                    }
                }
            }
            _ => {
                child_content = child.children.clone();
            }
        }

        if !child_content.is_empty() {
            let last_child_id = *child_content.last().unwrap();
            let last_child = tree.node(last_child_id);
            match last_child.kind {
                NodeKind::BulletList { .. }
                | NodeKind::EnumeratedList { .. }
                | NodeKind::FieldList => {
                    child_content.pop();
                }
                _ => {}
            }
        }

        if child_content.len() > 1 {
            return false;
        }
    }

    true
}

fn get_datestamp(common: &crate::cli::CommonOptions) -> Option<String> {
    if common.no_datestamp.is_some() {
        return None;
    }
    if common.time.is_some() {
        let utc = chrono::Utc::now();
        Some(utc.format("%Y-%m-%d %H:%M UTC").to_string())
    } else if common.date.is_some() {
        let utc = chrono::Utc::now();
        Some(utc.format("%Y-%m-%d").to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctree::Doctree;

    #[test]
    fn deeply_nested_html5_does_not_use_call_stack() {
        let mut tree = Doctree::new_document("deep.html");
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

        let options = crate::cli::Html5Options::default();
        let common = crate::cli::CommonOptions::default();
        let rendered = html5(&tree, &options, &common);
        assert_eq!(
            rendered
                .matches("<div class=\"docutils container\">")
                .count(),
            10_000
        );
        assert_eq!(rendered.matches("</div>").count(), 10_000);
        assert!(rendered.contains("deep"));
    }

    #[test]
    fn code_block_caption_and_section_heading_match_sphinx_shape() {
        let tree = crate::parse_rst_with_source(
            "Title\n=====\n\nIntro.\n\nSection\n-------\n\n.. code-block:: python\n   :caption: example.py\n\n   class Colors:\n       \"\"\"Colors enumerator\"\"\"\n",
            "example.rst",
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(
            rendered.contains(
                "<section id=\"section\">\n<h1>Section<a class=\"headerlink\" href=\"#section\" title=\"Link to this heading\">¶</a></h1>\n"
            )
        );
        assert!(
            rendered.contains(
                "<div class=\"literal-block-wrapper docutils container\" id=\"id1\"><div class=\"code-block-caption\"><span class=\"caption-text\">example.py</span><a class=\"headerlink\" href=\"#id1\" title=\"Link to this code\">¶</a></div>"
            ),
            "{rendered}"
        );
        assert!(!rendered.contains("<span class=\"n\">caption</span>"));
        assert!(rendered.contains(
            "<div class=\"highlight-python notranslate\"><div class=\"highlight\"><pre>"
        ));
        assert!(rendered.contains(
            "<span class=\"sd\">&quot;&quot;&quot;Colors enumerator&quot;&quot;&quot;</span>"
        ));
    }

    #[test]
    fn code_block_line_numbers_render_in_a_separate_column() {
        let tree = crate::parse_rst_with_options(
            ".. code-block:: text\n   :linenos:\n\n   first\n   second\n",
            "example.rst",
            crate::TitlePromotion::Preserve,
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains("<td class=\"linenos\">"));
        assert!(rendered.contains("<span class=\"normal\">1</span>"));
        assert!(rendered.contains("<span class=\"normal\">2</span>"));
        assert!(rendered.contains("<td class=\"code\">"));
    }

    #[test]
    fn glossary_terms_receive_standard_domain_anchors() {
        let glossary = crate::parse_rst_with_options(
            ".. glossary::\n\n   builder\n      A class that builds output.\n",
            "glossary",
            crate::TitlePromotion::Preserve,
        );
        let rendered = html5(
            &glossary,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "<dt id=\"term-builder\">builder<a class=\"headerlink\" href=\"#term-builder\" title=\"Link to this term\">¶</a></dt>"
        ));
    }

    #[test]
    fn glossary_term_anchors_preserve_source_case() {
        let tree = crate::parse_rst_with_options(
            ".. glossary::\n\n   RemoveInSphinxXXXWarning\n      A warning.\n\n   reStructuredText\n      A markup language.\n",
            "glossary",
            crate::TitlePromotion::Preserve,
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "<dt id=\"term-RemoveInSphinxXXXWarning\">RemoveInSphinxXXXWarning<a class=\"headerlink\" href=\"#term-RemoveInSphinxXXXWarning\" title=\"Link to this term\">¶</a></dt>"
        ));
        assert!(rendered.contains(
            "<dt id=\"term-reStructuredText\">reStructuredText<a class=\"headerlink\" href=\"#term-reStructuredText\" title=\"Link to this term\">¶</a></dt>"
        ));
    }

    #[test]
    fn preserved_top_level_section_matches_sphinx_heading_shape() {
        let tree = crate::parse_rst_with_options(
            ".. source comment\n\nTitle\n=====\n\nBody.\n",
            "index.rst",
            crate::TitlePromotion::Preserve,
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(!rendered.contains("source comment"));
        assert!(rendered.contains(
            "<section id=\"title\">\n<h1>Title<a class=\"headerlink\" href=\"#title\" title=\"Link to this heading\">¶</a></h1>\n"
        ));
    }

    #[test]
    fn signature_writer_skips_overlapping_and_out_of_bounds_references() {
        let references = [
            SignatureReference {
                start: 0,
                end: 1,
                uri: "#valid".into(),
                classes: "reference".into(),
            },
            SignatureReference {
                start: 0,
                end: 1,
                uri: "#overlap".into(),
                classes: "reference".into(),
            },
            SignatureReference {
                start: 1,
                end: 4,
                uri: "#outside".into(),
                classes: "reference".into(),
            },
            SignatureReference {
                start: 2,
                end: 2,
                uri: "#empty".into(),
                classes: "reference".into(),
            },
        ];
        let mut output = String::new();

        write_signature_text(&mut output, "abc", &references);

        assert_eq!(
            output,
            "<a class=\"reference\" href=\"#valid\">a</a>bc"
        );
    }

    #[test]
    fn signature_positions_follow_replacement_boundaries() {
        let replacements = [SignatureReplacement {
            start: 2,
            end: 5,
            replacement_len: 4,
        }];

        assert_eq!(
            signature_position_after_replacements(1, false, &replacements),
            1
        );
        assert_eq!(
            signature_position_after_replacements(2, true, &replacements),
            2
        );
        assert_eq!(
            signature_position_after_replacements(3, false, &replacements),
            2
        );
        assert_eq!(
            signature_position_after_replacements(3, true, &replacements),
            6
        );
        assert_eq!(
            signature_position_after_replacements(5, true, &replacements),
            6
        );
        assert_eq!(
            signature_position_after_replacements(7, false, &replacements),
            8
        );
    }

    #[test]
    fn compact_list_options_disable_compaction() {
        let tree = Doctree::new_document("compact.rst");
        let no_compact_lists = crate::cli::Html5Options {
            no_compact_lists: Some(String::new()),
            ..Default::default()
        };
        assert!(!is_compactable(
            &tree,
            tree.root(),
            &no_compact_lists,
            false
        ));

        let no_compact_field_lists = crate::cli::Html5Options {
            no_compact_field_lists: Some(String::new()),
            ..Default::default()
        };
        assert!(!is_compactable(
            &tree,
            tree.root(),
            &no_compact_field_lists,
            true
        ));
        assert!(is_compactable(
            &tree,
            tree.root(),
            &crate::cli::Html5Options::default(),
            true
        ));
    }

    #[test]
    fn compactability_handles_field_definition_and_nested_list_contents() {
        let mut field_tree = Doctree::new_document("field.rst");
        field_tree.append(field_tree.root(), NodeKind::Field);
        assert!(is_compactable(
            &field_tree,
            field_tree.root(),
            &crate::cli::Html5Options::default(),
            true
        ));

        let mut field_tree = Doctree::new_document("field.rst");
        let field = field_tree.append(field_tree.root(), NodeKind::Field);
        field_tree.append(field, NodeKind::FieldName);
        let body = field_tree.append(field, NodeKind::FieldBody);
        field_tree.append(body, NodeKind::Text("one".into()));
        field_tree.append(body, NodeKind::Text("two".into()));
        assert!(!is_compactable(
            &field_tree,
            field_tree.root(),
            &crate::cli::Html5Options::default(),
            true
        ));

        let mut definition_tree = Doctree::new_document("definition.rst");
        let item = definition_tree.append(definition_tree.root(), NodeKind::DefinitionListItem);
        let definition = definition_tree.append(item, NodeKind::Definition);
        definition_tree.append(definition, NodeKind::Text("definition".into()));
        assert!(is_compactable(
            &definition_tree,
            definition_tree.root(),
            &crate::cli::Html5Options::default(),
            false
        ));

        let mut empty_item_tree = Doctree::new_document("definition.rst");
        empty_item_tree.append(empty_item_tree.root(), NodeKind::DefinitionListItem);
        assert!(is_compactable(
            &empty_item_tree,
            empty_item_tree.root(),
            &crate::cli::Html5Options::default(),
            false
        ));

        let mut non_definition_tree = Doctree::new_document("definition.rst");
        let item =
            non_definition_tree.append(non_definition_tree.root(), NodeKind::DefinitionListItem);
        non_definition_tree.append(item, NodeKind::Paragraph);
        assert!(is_compactable(
            &non_definition_tree,
            non_definition_tree.root(),
            &crate::cli::Html5Options::default(),
            false
        ));

        let mut paragraph_tree = Doctree::new_document("paragraph.rst");
        let paragraph = paragraph_tree.append(paragraph_tree.root(), NodeKind::Paragraph);
        paragraph_tree.append(paragraph, NodeKind::Text("one".into()));
        paragraph_tree.append(paragraph, NodeKind::Text("two".into()));
        assert!(!is_compactable(
            &paragraph_tree,
            paragraph_tree.root(),
            &crate::cli::Html5Options::default(),
            false
        ));

        for nested_list in [
            NodeKind::BulletList { bullet: '*' },
            NodeKind::EnumeratedList {
                enumtype: "arabic",
                prefix: String::new(),
                suffix: ".".into(),
                start: None,
            },
            NodeKind::FieldList,
        ] {
            let mut definition_tree = Doctree::new_document("definition.rst");
            let item = definition_tree.append(definition_tree.root(), NodeKind::DefinitionListItem);
            let definition = definition_tree.append(item, NodeKind::Definition);
            definition_tree.append(definition, NodeKind::Text("definition".into()));
            definition_tree.append(definition, nested_list);
            assert!(is_compactable(
                &definition_tree,
                definition_tree.root(),
                &crate::cli::Html5Options::default(),
                false
            ));
        }
    }

    #[test]
    fn math_backend_options_accept_aliases_and_fallbacks() {
        let mut options = crate::cli::Html5Options::default();
        assert_eq!(
            get_math_backend(&options),
            mathrenderrs::MathBackend::default()
        );

        options.math_output = Some("MathJax options".into());
        assert_eq!(
            get_math_backend(&options),
            mathrenderrs::MathBackend::MathJax
        );

        options.math_output = Some("html".into());
        assert_eq!(get_math_backend(&options), mathrenderrs::MathBackend::Ratex);

        options.math_output = Some("mathml".into());
        assert_eq!(get_math_backend(&options), mathrenderrs::MathBackend::Ratex);

        options.math_output = Some("unknown".into());
        assert_eq!(
            get_math_backend(&options),
            mathrenderrs::MathBackend::default()
        );

        options.math_output = Some("  ".into());
        assert_eq!(
            get_math_backend(&options),
            mathrenderrs::MathBackend::default()
        );
    }

    #[test]
    fn inline_variants_render_literal_plain_and_command_markup() {
        let mut tree = Doctree::new_document("inline.rst");

        let literal = tree.append(
            tree.root(),
            NodeKind::Inline {
                classes: "docutils literal".into(),
            },
        );
        tree.append(literal, NodeKind::Text("literal".into()));

        let plain = tree.append(
            tree.root(),
            NodeKind::Inline {
                classes: String::new(),
            },
        );
        tree.append(plain, NodeKind::Text("plain".into()));

        let command = tree.append(
            tree.root(),
            NodeKind::Inline {
                classes: "command".into(),
            },
        );
        tree.append(command, NodeKind::Text("command".into()));

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );
        assert!(rendered.contains(
            "<code class=\"docutils literal\"><span class=\"pre\">literal</span></code>"
        ));
        assert!(rendered.contains("<span>plain</span>"));
        assert!(rendered.contains("<strong class=\"command\">command</strong>"));
    }

    #[test]
    fn local_contents_adds_link_ids_and_heading_backrefs() {
        let tree = crate::parse_rst_for_sphinx(
            "Guide\n=====\n\n.. contents::\n   :local:\n\nSection\n-------\n\nBody.\n",
            "index",
            crate::parser::TitlePromotion::Preserve,
            true,
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "<a class=\"reference internal\" href=\"#section\" id=\"id1\">Section</a>"
        ));
        assert!(rendered.contains(
            "<a class=\"toc-backref\" href=\"#id1\" role=\"doc-backlink\">Section</a>"
        ));
    }

    #[test]
    fn local_contents_respects_disabled_backlinks() {
        let tree = crate::parse_rst_for_sphinx(
            "Guide\n=====\n\n.. contents::\n   :local:\n   :backlinks: none\n\nSection\n-------\n\nBody.\n",
            "index",
            crate::parser::TitlePromotion::Preserve,
            true,
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "<a class=\"reference internal\" href=\"#section\" id=\"id1\">Section</a>"
        ));
        assert!(!rendered.contains("class=\"toc-backref\""), "{rendered}");
    }

    #[test]
    fn sphinx_python_module_directive_does_not_render_an_object_description() {
        let tree = crate::parse_rst_for_sphinx(
            ".. py:module:: pkg.mod\n   :synopsis: A module.\n\nDescription.\n",
            "api",
            crate::parser::TitlePromotion::Preserve,
            true,
        );
        let options = crate::cli::Html5Options {
            sphinx_compat: true,
            ..Default::default()
        };
        let rendered = html5(&tree, &options, &crate::cli::CommonOptions::default());

        assert!(!rendered.contains("<dl class=\"py py module\">"), "{rendered}");
        assert!(!rendered.contains("A module."), "{rendered}");
        assert!(rendered.contains("Description."), "{rendered}");
    }

    #[test]
    fn sphinx_python_module_target_anchors_its_containing_section() {
        let tree = crate::parse_rst_for_sphinx(
            "Guide\n=====\n\nModule section\n--------------\n\n.. py:module:: pkg.mod\n   :synopsis: A module.\n\nDescription.\n",
            "api",
            crate::parser::TitlePromotion::Preserve,
            true,
        );
        let options = crate::cli::Html5Options {
            sphinx_compat: true,
            ..Default::default()
        };
        let rendered = html5(&tree, &options, &crate::cli::CommonOptions::default());

        assert!(
            rendered.contains("<section id=\"module-pkg.mod\">"),
            "{rendered}"
        );
        assert!(
            rendered.contains("<span id=\"module-section\"></span>"),
            "{rendered}"
        );
    }

    #[test]
    fn sphinx_python_module_target_does_not_replace_section_id_before_object() {
        let tree = crate::parse_rst_for_sphinx(
            "Application API\n===============\n\nExceptions\n----------\n\n.. module:: sphinx.errors\n\n.. py:class:: sphinx.errors.SphinxError\n\n   Base error.\n",
            "extdev/appapi",
            crate::parser::TitlePromotion::Preserve,
            true,
        );
        let options = crate::cli::Html5Options {
            sphinx_compat: true,
            ..Default::default()
        };
        let rendered = html5(&tree, &options, &crate::cli::CommonOptions::default());

        assert!(
            rendered.contains("<section id=\"exceptions\">"),
            "{rendered}\n{}",
            crate::pseudo_xml(&tree)
        );
        assert!(rendered.contains("id=\"module-sphinx.errors\""), "{rendered}");
    }

    #[test]
    fn document_title_module_target_replaces_the_title_section_anchor() {
        let tree = crate::parse_rst_for_sphinx(
            ".. _domain-api:\n\nDomain API\n==========\n\n.. module:: sphinx.domains\n\n.. py:class:: Domain\n",
            "extdev/domainapi",
            crate::parser::TitlePromotion::Preserve,
            true,
        );
        let options = crate::cli::Html5Options {
            sphinx_compat: true,
            ..Default::default()
        };
        let rendered = html5(&tree, &options, &crate::cli::CommonOptions::default());

        assert!(rendered.contains("<section id=\"module-sphinx.domains\">"), "{rendered}");
        assert!(rendered.contains("<span id=\"domain-api\"></span>"), "{rendered}");
        assert!(
            rendered.contains("href=\"#module-sphinx.domains\" title=\"Link to this heading\""),
            "{rendered}"
        );
    }

    #[test]
    fn sphinx_module_target_anchors_its_containing_section() {
        let tree = crate::parse_rst_for_sphinx(
            "Guide\n=====\n\nModule section\n--------------\n\n.. module:: pkg.mod\n\nDescription.\n",
            "api",
            crate::parser::TitlePromotion::Preserve,
            true,
        );
        let options = crate::cli::Html5Options {
            sphinx_compat: true,
            ..Default::default()
        };
        let rendered = html5(&tree, &options, &crate::cli::CommonOptions::default());

        assert!(
            rendered.contains("<section id=\"module-pkg.mod\">"),
            "{rendered}"
        );
        assert!(
            rendered.contains("<span id=\"module-section\"></span>"),
            "{rendered}"
        );
    }

    #[test]
    fn nested_python_methods_use_qualified_class_anchors() {
        let tree = crate::parse_rst_for_sphinx(
            ".. py:class:: pkg.Widget\n   :no-index:\n\n   .. py:method:: run()\n\n      Method docs.\n\n   .. py:method:: Widget.close()\n",
            "api",
            crate::parser::TitlePromotion::Preserve,
            true,
        );
        let options = crate::cli::Html5Options {
            sphinx_compat: true,
            ..Default::default()
        };
        let rendered = html5(&tree, &options, &crate::cli::CommonOptions::default());

        assert!(
            rendered.contains("<dt class=\"sig sig-object py\" id=\"pkg.Widget.run\">"),
            "{rendered}"
        );
        assert!(
            rendered.contains("<dt class=\"sig sig-object py\" id=\"pkg.Widget.close\">"),
            "{rendered}"
        );
    }

    #[test]
    fn unknown_fixed_admonition_kind_uses_its_name_as_title() {
        let mut tree = Doctree::new_document("admonition.rst");
        tree.append(tree.root(), NodeKind::Admonition { kind: "custom" });

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );
        assert!(rendered.contains("<p class=\"admonition-title\">custom</p>"));
    }

    #[test]
    fn wrapper_options_cover_empty_and_populated_attributes() {
        let mut tree = Doctree::new_document("wrappers.rst");

        let abbreviation = tree.append(
            tree.root(),
            NodeKind::Abbreviation {
                explanation: String::new(),
            },
        );
        tree.append(abbreviation, NodeKind::Text("abbr".into()));

        let explained_abbreviation = tree.append(
            tree.root(),
            NodeKind::Abbreviation {
                explanation: "explanation".into(),
            },
        );
        tree.append(explained_abbreviation, NodeKind::Text("explained".into()));

        let epigraph = tree.append(
            tree.root(),
            NodeKind::Epigraph {
                classes: String::new(),
            },
        );
        tree.append(epigraph, NodeKind::Text("quote".into()));

        let styled_epigraph = tree.append(
            tree.root(),
            NodeKind::Epigraph {
                classes: "featured".into(),
            },
        );
        tree.append(styled_epigraph, NodeKind::Text("styled quote".into()));

        tree.append(
            tree.root(),
            NodeKind::GenericAdmonition {
                title: "Details".into(),
                classes: String::new(),
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );
        assert!(rendered.contains("<abbr>abbr</abbr>"));
        assert!(rendered.contains("<abbr title=\"explanation\">explained</abbr>"));
        assert!(rendered.contains("<blockquote class=\"epigraph\">\n<div>quote"));
        assert!(rendered.contains("<blockquote class=\"epigraph featured\">\n<div>styled quote"));
        assert!(
            rendered
                .contains("<div class=\"admonition\">\n<p class=\"admonition-title\">Details</p>")
        );
    }

    #[test]
    fn object_description_renders_a_sphinx_permalink_to_escaped_id() {
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "rust rust struct".into(),
                ids: "rust-type-<report>".into(),
                sig_text: "rust:struct <Report>".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "<dl class=\"rust rust struct\"><dt id=\"rust-type-&lt;report&gt;\">rust:struct &lt;Report&gt;<a class=\"headerlink\" href=\"#rust-type-&lt;report&gt;\" title=\"Link to this definition\">¶</a></dt><dd></dd></dl>"
        ));
    }

    #[test]
    fn cpp_object_description_renders_domain_signature_and_references() {
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "cpp cpp class".into(),
                ids: "_CPPv4NSt8IteratorE".into(),
                sig_text: "cpp:class std::Iterator".into(),
                signature_references: vec![SignatureReference {
                    start: 10,
                    end: 23,
                    uri: "#_CPPv4NSt8IteratorE".into(),
                    classes: "reference internal".into(),
                }],
                no_contents_entry: false,
                source_link: None,
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "<dl class=\"cpp class\"><dt class=\"sig sig-object cpp\" id=\"_CPPv4NSt8IteratorE\">class "
        ));
        assert!(rendered.contains(
            "<a class=\"reference internal\" href=\"#_CPPv4NSt8IteratorE\">std::Iterator</a>"
        ));
        assert!(!rendered.contains("cpp:class"));
    }

    #[test]
    fn cpp_concept_signature_places_keyword_after_template_parameters() {
        let signature = "cpp:concept template<typename It> std::Iterator";
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "cpp cpp concept".into(),
                ids: "_CPPv4I0ENSt8IteratorE".into(),
                sig_text: signature.into(),
                signature_references: vec![
                    SignatureReference {
                        start: signature.find("It").unwrap(),
                        end: signature.find("It").unwrap() + "It".len(),
                        uri: "#concept-param".into(),
                        classes: "reference internal".into(),
                    },
                    SignatureReference {
                        start: signature.find("std::Iterator").unwrap(),
                        end: signature.find("std::Iterator").unwrap() + "std::Iterator".len(),
                        uri: "#iterator-concept".into(),
                        classes: "reference internal".into(),
                    },
                ],
                no_contents_entry: false,
                source_link: None,
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "template&lt;typename <a class=\"reference internal\" href=\"#concept-param\">It</a>&gt; concept <a class=\"reference internal\" href=\"#iterator-concept\">std::Iterator</a>"
        ));
    }

    #[test]
    fn cpp_class_template_signature_places_class_after_template_parameters() {
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "cpp cpp class".into(),
                ids: "_CPPv4I0E5OuterIiE".into(),
                sig_text: "cpp:class template<typename T> Outer<T*>".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains("template&lt;typename T&gt; class Outer&lt;T*&gt;"));
        assert!(!rendered.contains("class template"));
    }

    #[test]
    fn cpp_type_alias_signatures_render_typedef_using_and_type_keywords() {
        let mut tree = Doctree::new_document("api.rst");
        for (id, sig_text) in [
            ("list", "cpp:type std::vector<int> MyList"),
            ("iterator", "cpp:type MyContainer::const_iterator"),
            (
                "map",
                "cpp:type MyType = std::unordered_map<int, std::string>",
            ),
            (
                "template",
                "cpp:type template<typename T> MyContainer = std::vector<T>",
            ),
        ] {
            tree.append(
                tree.root(),
                NodeKind::ObjectDescription {
                    classes: "cpp cpp type".into(),
                    ids: id.into(),
                    sig_text: sig_text.into(),
                    signature_references: Vec::new(),
                    no_contents_entry: false,
                    source_link: None,
                },
            );
        }

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains("typedef std::vector&lt;int&gt; MyList"));
        assert!(rendered.contains("type MyContainer::const_iterator"));
        assert!(rendered.contains("using MyType = std::unordered_map"));
        assert!(rendered.contains("template&lt;typename T&gt; using MyContainer"));
    }

    #[test]
    fn cpp_anonymous_union_signature_uses_anonymous_label() {
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "cpp cpp union".into(),
                ids: "_CPPv4N4DataUt4_dataE".into(),
                sig_text: "cpp:union @data".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains("union [anonymous]"));
        assert!(!rendered.contains("union @data"));
        assert!(rendered.contains("id=\"_CPPv4N4DataUt4_dataE\""));
    }

    #[test]
    fn cpp_anonymous_signature_reference_tracks_display_replacement() {
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "cpp cpp class".into(),
                ids: "_CPPv4NUt1_a1AE".into(),
                sig_text: "cpp:class @a::A".into(),
                signature_references: vec![SignatureReference {
                    start: "cpp:class ".len(),
                    end: "cpp:class @a".len(),
                    uri: "#anonymous-scope".into(),
                    classes: "reference internal".into(),
                }],
                no_contents_entry: false,
                source_link: None,
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(
            rendered.contains("href=\"#anonymous-scope\">[anonymous]</a>::A"),
            "{rendered}"
        );
    }

    #[test]
    fn object_signature_renders_only_the_linked_type_span() {
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py function".into(),
                ids: "pkg.function".into(),
                sig_text: "function(value: str)".into(),
                signature_references: vec![crate::doctree::SignatureReference {
                    start: 16,
                    end: 19,
                    uri: "https://docs.python.org/3/library/stdtypes.html#str".into(),
                    classes: "reference external".into(),
                }],
                no_contents_entry: false,
                source_link: None,
            },
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "<dt class=\"sig sig-object py\" id=\"pkg.function\">function(value:"
        ));
        assert!(rendered.contains(
            "function(value: <a class=\"reference external\" href=\"https://docs.python.org/3/library/stdtypes.html#str\">str</a>)"
        ));
    }

    #[test]
    fn nested_python_method_signatures_hide_receivers_and_keep_type_links() {
        let mut tree = Doctree::new_document("api.rst");
        let class = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py class".into(),
                ids: "pkg.Widget".into(),
                sig_text: "class Widget".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );
        let signature = "get(self, value: str)";
        let start = signature.find("str").unwrap();
        tree.append(
            class,
            NodeKind::ObjectDescription {
                classes: "py py method".into(),
                ids: "pkg.Widget.get".into(),
                sig_text: signature.into(),
                signature_references: vec![crate::doctree::SignatureReference {
                    start,
                    end: start + "str".len(),
                    uri: "https://docs.python.org/3/library/stdtypes.html#str".into(),
                    classes: "reference external".into(),
                }],
                no_contents_entry: false,
                source_link: None,
            },
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options {
                sphinx_compat: true,
                ..Default::default()
            },
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "get(value: <a class=\"reference external\" href=\"https://docs.python.org/3/library/stdtypes.html#str\">str</a>)"
        ));
        assert!(!rendered.contains("get(self"));
    }

    #[test]
    fn python_signature_tilde_shortens_linked_qualified_types() {
        let mut tree = Doctree::new_document("api.rst");
        let signature = "function(value: ~typing.Any)";
        let start = signature.find("typing.Any").unwrap();
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py function".into(),
                ids: "pkg.function".into(),
                sig_text: signature.into(),
                signature_references: vec![crate::doctree::SignatureReference {
                    start,
                    end: start + "typing.Any".len(),
                    uri: "https://docs.python.org/3/library/typing.html#typing.Any".into(),
                    classes: "reference external".into(),
                }],
                no_contents_entry: false,
                source_link: None,
            },
        );
        let rendered = html5(
            &tree,
            &crate::cli::Html5Options {
                sphinx_compat: true,
                ..Default::default()
            },
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "function(value: <a class=\"reference external\" href=\"https://docs.python.org/3/library/typing.html#typing.Any\">Any</a>)"
        ));
        assert!(!rendered.contains("~typing.Any"));
    }

    #[test]
    fn python_signatures_keep_class_module_prefixes_and_mark_properties() {
        let mut tree = Doctree::new_document("api.rst");
        let method_signature = "sphinx.application.Sphinx.connect(event: str) -> int";
        let str_start = method_signature.find("str").unwrap();
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py method".into(),
                ids: "sphinx.application.Sphinx.connect".into(),
                sig_text: method_signature.into(),
                signature_references: vec![crate::doctree::SignatureReference {
                    start: str_start,
                    end: str_start + "str".len(),
                    uri: "https://docs.python.org/3/library/stdtypes.html#str".into(),
                    classes: "reference external".into(),
                }],
                no_contents_entry: false,
                source_link: None,
            },
        );
        let class = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py class".into(),
                ids: "sphinx.transforms.SphinxTransform".into(),
                sig_text: "class SphinxTransform".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );
        tree.append(
            class,
            NodeKind::ObjectDescription {
                classes: "py py property".into(),
                ids: "sphinx.transforms.SphinxTransform.app".into(),
                sig_text: "sphinx.transforms.SphinxTransform.app: Sphinx".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py exception".into(),
                ids: "sphinx.application.ExtensionError".into(),
                sig_text: "ExtensionError".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options {
                sphinx_compat: true,
                ..Default::default()
            },
            &crate::cli::CommonOptions::default(),
        );

        assert!(
            rendered.contains("Sphinx.connect(event: <a class=\"reference external\""),
            "{rendered}"
        );
        assert!(
            rendered.contains("property app: Sphinx"),
            "{rendered}"
        );
        assert!(
            rendered.contains("class sphinx.transforms.SphinxTransform"),
            "{rendered}"
        );
        assert!(
            rendered.contains("exception sphinx.application.ExtensionError"),
            "{rendered}"
        );
        assert!(
            !rendered.contains(">sphinx.application.Sphinx.connect("),
            "{rendered}"
        );
        assert!(
            !rendered.contains(">sphinx.transforms.SphinxTransform.app:"),
            "{rendered}"
        );
    }

    #[test]
    fn object_description_renders_viewcode_source_link() {
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py method".into(),
                ids: "pkg.Widget.run".into(),
                sig_text: "run()".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: Some("../_modules/pkg.html#Widget.run".into()),
            },
        );

        let rendered = html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );

        assert!(rendered.contains(
            "<a class=\"reference internal\" href=\"../_modules/pkg.html#Widget.run\"><span class=\"viewcode-link\">[source]</span></a>"
        ));
    }

    #[cfg(feature = "syntax-highlighting")]
    #[test]
    fn rust_object_signature_highlighting_is_opt_in_and_uses_pygmentsrs() {
        let mut tree = Doctree::new_document("api.rst");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "rust rust function".into(),
                ids: "rust-function-answer".into(),
                sig_text: "rust:function fn answer() -> i32".into(),
                signature_references: Vec::new(),
                no_contents_entry: false,
                source_link: None,
            },
        );
        let common = crate::cli::CommonOptions::default();
        let plain = html5(&tree, &crate::cli::Html5Options::default(), &common);
        assert!(!plain.contains("highlight-rust"));

        let options = crate::cli::Html5Options {
            highlight_object_signatures: true,
            ..Default::default()
        };
        let highlighted = html5(&tree, &options, &common);
        assert!(highlighted.contains("class=\"highlight highlight-rust\""));
        assert!(highlighted.contains("<span class=\"k\">fn</span>"));
        assert!(highlighted.contains("title=\"Link to this definition\""));
    }
}
