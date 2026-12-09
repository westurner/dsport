//! Lean blueprint status state machine, color palette, `lean_decls` export,
//! and SVG + accessible dependency-graph HTML rendering.
//!
//! Mirrors `src/leanblueprint/leanblueprint/Packages/blueprint.py` exactly for
//! `can_state`, `can_prove`, `proved`, `fully_proved`, border/fill colors, and
//! legend entries.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::schema::{BlueprintNode, BlueprintSnapshot};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintColors {
    pub mathlib: (String, String),
    pub stated: (String, String),
    pub can_state: (String, String),
    pub not_ready: (String, String),
    pub proved: (String, String),
    pub can_prove: (String, String),
    pub defined: (String, String),
    pub fully_proved: (String, String),
}

impl Default for BlueprintColors {
    fn default() -> Self {
        Self {
            mathlib: ("darkgreen".into(), "Dark green".into()),
            stated: ("green".into(), "Green".into()),
            can_state: ("blue".into(), "Blue".into()),
            not_ready: ("#FFAA33".into(), "Orange".into()),
            proved: ("#9CEC8B".into(), "Green".into()),
            can_prove: ("#A3D6FF".into(), "Blue".into()),
            defined: ("#B0ECA3".into(), "Light green".into()),
            fully_proved: ("#1CAC78".into(), "Dark green".into()),
        }
    }
}

impl BlueprintColors {
    /// Apply `\graphcolor{node_type}{color}{descr}` overrides.
    pub fn set_override(&mut self, node_type: &str, color: &str, descr: &str) -> bool {
        let pair = (color.trim().to_string(), descr.trim().to_string());
        match node_type.trim() {
            "mathlib" => self.mathlib = pair,
            "stated" => self.stated = pair,
            "can_state" => self.can_state = pair,
            "not_ready" => self.not_ready = pair,
            "proved" => self.proved = pair,
            "can_prove" => self.can_prove = pair,
            "defined" => self.defined = pair,
            "fully_proved" => self.fully_proved = pair,
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeStatus {
    pub label: String,
    pub stated: bool,
    pub can_state: bool,
    pub can_prove: bool,
    pub proved: bool,
    pub fully_proved: bool,
    pub mathlibok: bool,
    pub notready: bool,
    pub border_color: String,
    pub fill_color: String,
}

fn node_is_proved(node: &BlueprintNode) -> bool {
    if node.has_sorry {
        return false;
    }
    if let Some(proof_ok) = node.proof_leanok {
        return proof_ok;
    }
    if node.proof.is_some() {
        return node.leanok;
    }
    !node.kind.is_definition_like() && node.leanok
}

/// Compute `can_state`, `can_prove`, `proved`, `fully_proved`, border color,
/// and fill color for every node in `snapshot`.
pub fn compute_statuses(
    snapshot: &BlueprintSnapshot,
    colors: &BlueprintColors,
) -> BTreeMap<String, NodeStatus> {
    let mut base: BTreeMap<String, (bool, bool, bool, bool)> = BTreeMap::new();
    for (label, node) in &snapshot.nodes {
        let stated = node.leanok;
        let can_state = !node.notready
            && node
                .uses
                .iter()
                .all(|dep| snapshot.nodes.get(dep).is_some_and(|d| d.leanok));
        let has_proof = node.proof.is_some()
            || node.proof_leanok.is_some()
            || (!node.kind.is_definition_like() && node.leanok);
        let can_prove = has_proof
            && !node.notready
            && node
                .uses
                .iter()
                .chain(&node.proof_uses)
                .all(|dep| snapshot.nodes.get(dep).is_some_and(|d| d.leanok));
        let proved = node_is_proved(node);
        base.insert(label.clone(), (stated, can_state, can_prove, proved));
    }

    let mut out = BTreeMap::new();
    for (label, node) in &snapshot.nodes {
        let (stated, can_state, can_prove, proved) = base[label];
        let ancestors = collect_ancestors(label, snapshot);
        let fully_proved = ancestors.iter().all(|anc| {
            snapshot.nodes.get(anc).is_some_and(|n| {
                n.kind.is_definition_like() || base.get(anc).is_some_and(|(_, _, _, p)| *p)
            })
        });

        let border_color = if node.mathlibok {
            colors.mathlib.0.clone()
        } else if stated {
            colors.stated.0.clone()
        } else if can_state {
            colors.can_state.0.clone()
        } else if node.notready {
            colors.not_ready.0.clone()
        } else {
            String::new()
        };

        let mut fill_color = if proved {
            colors.proved.0.clone()
        } else if can_prove {
            colors.can_prove.0.clone()
        } else {
            String::new()
        };
        if node.kind.is_definition_like() {
            if stated {
                fill_color = colors.defined.0.clone();
            } else if can_state {
                fill_color = colors.can_prove.0.clone();
            }
        } else if fully_proved {
            fill_color = colors.fully_proved.0.clone();
        }

        out.insert(
            label.clone(),
            NodeStatus {
                label: label.clone(),
                stated,
                can_state,
                can_prove,
                proved,
                fully_proved,
                mathlibok: node.mathlibok,
                notready: node.notready,
                border_color,
                fill_color,
            },
        );
    }
    out
}

fn collect_ancestors(root: &str, snapshot: &BlueprintSnapshot) -> BTreeSet<String> {
    let mut visited = BTreeSet::new();
    let mut stack = vec![root.to_string()];
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur.clone()) {
            continue;
        }
        if let Some(node) = snapshot.nodes.get(&cur) {
            for dep in node.uses.iter().chain(&node.proof_uses) {
                if !visited.contains(dep) {
                    stack.push(dep.clone());
                }
            }
        }
    }
    visited
}

/// Export newline-delimited Lean declaration names for `lake exe checkdecls`.
pub fn export_lean_decls(snapshot: &BlueprintSnapshot) -> String {
    let mut decls = BTreeSet::new();
    for node in snapshot.nodes.values() {
        for decl in &node.leandecls {
            let trimmed = decl.trim();
            if !trimmed.is_empty() {
                decls.insert(trimmed.to_string());
            }
        }
    }
    let mut out = decls.into_iter().collect::<Vec<_>>().join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Render the dependency graph legend matching `blueprint.py::make_legend`.
pub fn render_legend_html(colors: &BlueprintColors) -> String {
    let entries = [
        (
            format!("{} border", colors.can_state.1),
            "the <em>statement</em> of this result is ready to be formalized; all prerequisites are done",
        ),
        (
            format!("{} border", colors.not_ready.1),
            "the <em>statement</em> of this result is not ready to be formalized; the blueprint needs more work",
        ),
        (
            format!("{} background", colors.can_state.1),
            "the <em>proof</em> of this result is ready to be formalized; all prerequisites are done",
        ),
        (
            format!("{} border", colors.proved.1),
            "the <em>statement</em> of this result is formalized",
        ),
        (
            format!("{} background", colors.proved.1),
            "the <em>proof</em> of this result is formalized",
        ),
        (
            format!("{} background", colors.fully_proved.1),
            "the <em>proof</em> of this result and all its ancestors are formalized",
        ),
        (
            format!("{} border", colors.mathlib.1),
            "this is in Mathlib",
        ),
    ];
    let mut html = String::from("<dl class=\"dep-legend\">\n");
    for (term, desc) in entries {
        let _ = writeln!(html, "  <dt>{}</dt><dd>{desc}</dd>", escape_html(&term));
    }
    html.push_str("</dl>\n");
    html
}

/// Render an interactive SVG dependency graph plus an accessible textual
/// dependency list and legend.
pub fn render_dep_graph_html<F>(
    snapshot: &BlueprintSnapshot,
    statuses: &BTreeMap<String, NodeStatus>,
    colors: &BlueprintColors,
    resolve_decl_url: F,
) -> String
where
    F: Fn(&str) -> Option<String>,
{
    render_dep_graph_html_dyn(snapshot, statuses, colors, &resolve_decl_url)
}

fn render_dep_graph_html_dyn(
    snapshot: &BlueprintSnapshot,
    statuses: &BTreeMap<String, NodeStatus>,
    colors: &BlueprintColors,
    resolve_decl_url: &dyn Fn(&str) -> Option<String>,
) -> String {
    let levels = topological_levels(snapshot);
    let mut by_level: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (label, lvl) in &levels {
        by_level.entry(*lvl).or_default().push(label.clone());
    }
    for nodes in by_level.values_mut() {
        nodes.sort();
    }

    let col_width = 230usize;
    let row_height = 76usize;
    let node_w = 180usize;
    let node_h = 44usize;
    let max_rows = by_level.values().map(Vec::len).max().unwrap_or(1).max(1);
    let num_levels = by_level.len().max(1);
    let svg_w = num_levels * col_width + 40;
    let svg_h = max_rows * row_height + 40;

    let mut coords: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (lvl, labels) in &by_level {
        for (row, label) in labels.iter().enumerate() {
            let x = 20 + lvl * col_width;
            let y = 20 + row * row_height;
            coords.insert(label.clone(), (x, y));
        }
    }

    let mut out = String::new();
    let _ = writeln!(
        out,
        "<div class=\"blueprint-depgraph\">\n<svg viewBox=\"0 0 {svg_w} {svg_h}\" width=\"{svg_w}\" height=\"{svg_h}\" role=\"img\" aria-label=\"Blueprint dependency graph\">"
    );
    for edge in &snapshot.edges {
        if let (Some(&(x1, y1)), Some(&(x2, y2))) = (coords.get(&edge.from), coords.get(&edge.to)) {
            let sx = x1 + node_w;
            let sy = y1 + node_h / 2;
            let ex = x2;
            let ey = y2 + node_h / 2;
            let dash = match edge.kind {
                crate::schema::EdgeKind::StatementUses => "",
                crate::schema::EdgeKind::ProofUses => " stroke-dasharray=\"5,3\"",
            };
            let _ = writeln!(
                out,
                "  <line x1=\"{sx}\" y1=\"{sy}\" x2=\"{ex}\" y2=\"{ey}\" stroke=\"#666\" stroke-width=\"1.5\"{dash} />"
            );
        }
    }
    for (label, (x, y)) in &coords {
        let node = &snapshot.nodes[label];
        let status = &statuses[label];
        let stroke = if status.border_color.is_empty() {
            "#888888"
        } else {
            status.border_color.as_str()
        };
        let fill = if status.fill_color.is_empty() {
            "#ffffff"
        } else {
            status.fill_color.as_str()
        };
        let shape_rx = if node.kind.is_definition_like() {
            "4"
        } else {
            "16"
        };
        let display_title = node
            .title
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(label);
        let anchor_id = sanitize_anchor(label);
        let _ = writeln!(
            out,
            "  <a href=\"sect0001.html#{anchor_id}\"><g data-node-label=\"{}\"><rect x=\"{x}\" y=\"{y}\" width=\"{node_w}\" height=\"{node_h}\" rx=\"{shape_rx}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"2.5\" /><text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"12\" fill=\"#111\">{}</text></g></a>",
            escape_html(label),
            escape_html(fill),
            escape_html(stroke),
            x + node_w / 2,
            y + node_h / 2 + 4,
            escape_html(display_title),
        );
    }
    out.push_str("</svg>\n");
    out.push_str(&render_legend_html(colors));

    out.push_str("<ul class=\"blueprint-dep-list\">\n");
    for (label, node) in &snapshot.nodes {
        let status = &statuses[label];
        let anchor_id = sanitize_anchor(label);
        let _ = write!(
            out,
            "  <li id=\"dep-{anchor_id}\"><a href=\"sect0001.html#{anchor_id}\">{}</a> ({})",
            escape_html(node.title.as_deref().unwrap_or(label)),
            node.kind.display_name(),
        );
        if status.proved {
            out.push_str(" ✓");
        }
        if !node.uses.is_empty() || !node.proof_uses.is_empty() {
            let deps = node
                .uses
                .iter()
                .chain(&node.proof_uses)
                .map(|d| escape_html(d))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(out, " — depends on: {deps}");
        }
        if !node.leandecls.is_empty() {
            let links = node
                .leandecls
                .iter()
                .map(|decl| match resolve_decl_url(decl) {
                    Some(url) => format!(
                        "<a class=\"lean_decl\" href=\"{}\">{}</a>",
                        escape_html(&url),
                        escape_html(decl)
                    ),
                    None => format!("<span class=\"lean_decl\">{}</span>", escape_html(decl)),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(out, " [Lean: {links}]");
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ul>\n</div>\n");
    out
}

fn topological_levels(snapshot: &BlueprintSnapshot) -> BTreeMap<String, usize> {
    let mut memo: BTreeMap<String, usize> = BTreeMap::new();
    let mut visiting = BTreeSet::new();

    fn level_of(
        label: &str,
        snapshot: &BlueprintSnapshot,
        memo: &mut BTreeMap<String, usize>,
        visiting: &mut BTreeSet<String>,
    ) -> usize {
        if let Some(&lvl) = memo.get(label) {
            return lvl;
        }
        if !visiting.insert(label.to_string()) {
            return 0;
        }
        let max_dep = snapshot
            .nodes
            .get(label)
            .map(|n| {
                n.uses
                    .iter()
                    .chain(&n.proof_uses)
                    .filter(|d| snapshot.nodes.contains_key(d.as_str()))
                    .map(|d| level_of(d, snapshot, memo, visiting) + 1)
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        visiting.remove(label);
        memo.insert(label.to_string(), max_dep);
        max_dep
    }

    for label in snapshot.nodes.keys() {
        level_of(label, snapshot, &mut memo, &mut visiting);
    }
    memo
}

pub fn sanitize_anchor(label: &str) -> String {
    label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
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
