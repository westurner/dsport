//! Versioned blueprint schema, LeanArchitect `:blueprintJson` importer,
//! and graph/reference validator.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const BLUEPRINT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum BlueprintError {
    #[error("blueprint I/O failed at {path}: {message}")]
    Io { path: String, message: String },
    #[error("unsupported blueprint schema version {found} (expected {expected})")]
    UnsupportedSchemaVersion { found: u32, expected: u32 },
    #[error("failed to parse blueprint JSON at {path}: {message}")]
    Parse { path: String, message: String },
    #[error("blueprint validation failed with {0} error(s)")]
    Validation(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlueprintNodeKind {
    Definition,
    Theorem,
    Lemma,
    Proposition,
    Corollary,
    Example,
    Remark,
    Axiom,
    Structure,
    Class,
    Inductive,
    #[serde(other)]
    Other,
}

impl BlueprintNodeKind {
    pub fn from_env_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "definition" | "def" => Self::Definition,
            "theorem" | "thm" => Self::Theorem,
            "lemma" | "lem" => Self::Lemma,
            "proposition" | "prop" => Self::Proposition,
            "corollary" | "cor" => Self::Corollary,
            "example" => Self::Example,
            "remark" => Self::Remark,
            "axiom" => Self::Axiom,
            "structure" => Self::Structure,
            "class" => Self::Class,
            "inductive" => Self::Inductive,
            _ => Self::Other,
        }
    }

    pub fn is_definition_like(&self) -> bool {
        matches!(
            self,
            Self::Definition | Self::Structure | Self::Class | Self::Inductive | Self::Axiom
        )
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Definition => "Definition",
            Self::Theorem => "Theorem",
            Self::Lemma => "Lemma",
            Self::Proposition => "Proposition",
            Self::Corollary => "Corollary",
            Self::Example => "Example",
            Self::Remark => "Remark",
            Self::Axiom => "Axiom",
            Self::Structure => "Structure",
            Self::Class => "Class",
            Self::Inductive => "Inductive",
            Self::Other => "Result",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintSourceSpan {
    pub path: String,
    pub start_line: usize,
    pub end_line: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintNode {
    pub label: String,
    pub kind: BlueprintNodeKind,
    pub title: Option<String>,
    pub statement: String,
    pub proof: Option<String>,
    #[serde(default)]
    pub uses: Vec<String>,
    #[serde(default)]
    pub proof_uses: Vec<String>,
    #[serde(default)]
    pub leanok: bool,
    #[serde(default)]
    pub proof_leanok: Option<bool>,
    #[serde(default)]
    pub notready: bool,
    #[serde(default)]
    pub mathlibok: bool,
    #[serde(default)]
    pub has_sorry: bool,
    pub discussion: Option<String>,
    #[serde(default)]
    pub leandecls: Vec<String>,
    pub module: Option<String>,
    pub source_span: Option<BlueprintSourceSpan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    StatementUses,
    ProofUses,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BlueprintEdge {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintDiagnostic {
    pub severity: Severity,
    pub node_label: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintSnapshot {
    pub schema_version: u32,
    pub toolchain: Option<String>,
    pub backend: String,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    pub nodes: BTreeMap<String, BlueprintNode>,
    pub edges: Vec<BlueprintEdge>,
    #[serde(default)]
    pub diagnostics: Vec<BlueprintDiagnostic>,
}

impl BlueprintSnapshot {
    pub fn new(backend: impl Into<String>, toolchain: Option<String>) -> Self {
        Self {
            schema_version: BLUEPRINT_SCHEMA_VERSION,
            toolchain,
            backend: backend.into(),
            metadata: BTreeMap::new(),
            nodes: BTreeMap::new(),
            edges: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    /// Rebuild normalized dependency edges deterministically from `nodes`.
    pub fn rebuild_edges(&mut self) {
        let mut edges = Vec::new();
        for node in self.nodes.values() {
            for dep in &node.uses {
                edges.push(BlueprintEdge {
                    from: dep.clone(),
                    to: node.label.clone(),
                    kind: EdgeKind::StatementUses,
                });
            }
            for dep in &node.proof_uses {
                edges.push(BlueprintEdge {
                    from: dep.clone(),
                    to: node.label.clone(),
                    kind: EdgeKind::ProofUses,
                });
            }
        }
        edges.sort();
        edges.dedup();
        self.edges = edges;
    }

    pub fn to_json_pretty(&self) -> Result<String, BlueprintError> {
        serde_json::to_string_pretty(self).map_err(|e| BlueprintError::Parse {
            path: "<memory>".to_string(),
            message: e.to_string(),
        })
    }

    pub fn from_json_str(json_text: &str) -> Result<Self, BlueprintError> {
        let value: serde_json::Value =
            serde_json::from_str(json_text).map_err(|e| BlueprintError::Parse {
                path: "<memory>".to_string(),
                message: e.to_string(),
            })?;
        if let Some(version) = value.get("schema_version").and_then(|v| v.as_u64())
            && version != u64::from(BLUEPRINT_SCHEMA_VERSION)
        {
            return Err(BlueprintError::UnsupportedSchemaVersion {
                found: version as u32,
                expected: BLUEPRINT_SCHEMA_VERSION,
            });
        }
        let mut snapshot: Self =
            serde_json::from_value(value).map_err(|e| BlueprintError::Parse {
                path: "<memory>".to_string(),
                message: e.to_string(),
            })?;
        snapshot.rebuild_edges();
        Ok(snapshot)
    }
}

/// Raw LeanArchitect JSON node shape accepted by the importer.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawArchitectNode {
    #[serde(default)]
    label: Option<String>,
    #[serde(default, alias = "latexLabel")]
    id: Option<String>,
    #[serde(default, alias = "latexEnv", alias = "env")]
    kind: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default, alias = "statementText")]
    statement: Option<String>,
    #[serde(default, alias = "proofText")]
    proof: Option<String>,
    #[serde(default)]
    uses: Vec<String>,
    #[serde(default, alias = "proof_uses")]
    proof_uses: Vec<String>,
    #[serde(default)]
    leanok: Option<bool>,
    #[serde(default, alias = "proof_leanok")]
    proof_leanok: Option<bool>,
    #[serde(default)]
    notready: Option<bool>,
    #[serde(default)]
    mathlibok: Option<bool>,
    #[serde(default, alias = "has_sorry")]
    has_sorry: Option<bool>,
    #[serde(default)]
    discussion: Option<String>,
    #[serde(default, alias = "leanDecls", alias = "decls")]
    leandecls: Vec<String>,
    #[serde(default, alias = "lean_decl")]
    lean_decl: Option<String>,
    #[serde(default)]
    module: Option<String>,
    #[serde(default)]
    file: Option<String>,
    #[serde(default, alias = "start_line")]
    start_line: Option<usize>,
    #[serde(default, alias = "end_line")]
    end_line: Option<usize>,
}

/// Import one LeanArchitect JSON file (supporting either a versioned
/// `BlueprintSnapshot`, a `{ "nodes": [...] | {...} }` wrapper, a JSON array of
/// nodes, or a single raw node object).
pub fn import_leanarchitect_file(path: &Path) -> Result<BlueprintSnapshot, BlueprintError> {
    let text = fs::read_to_string(path).map_err(|e| BlueprintError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| BlueprintError::Parse {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;

    if let Some(version) = value.get("schema_version").and_then(|v| v.as_u64()) {
        if version != u64::from(BLUEPRINT_SCHEMA_VERSION) {
            return Err(BlueprintError::UnsupportedSchemaVersion {
                found: version as u32,
                expected: BLUEPRINT_SCHEMA_VERSION,
            });
        }
        return BlueprintSnapshot::from_json_str(&text);
    }

    let mut snapshot = BlueprintSnapshot::new("leanarchitect-json", None);
    let default_module = module_name_hint(path);

    let raw_nodes: Vec<(Option<String>, RawArchitectNode)> = match &value {
        serde_json::Value::Array(arr) => arr
            .iter()
            .map(|item| {
                serde_json::from_value::<RawArchitectNode>(item.clone())
                    .map(|node| (None, node))
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| BlueprintError::Parse {
                path: path.display().to_string(),
                message: e.to_string(),
            })?,
        serde_json::Value::Object(map) => {
            if let Some(nodes_val) = map.get("nodes") {
                if let Some(arr) = nodes_val.as_array() {
                    arr.iter()
                        .map(|item| {
                            serde_json::from_value::<RawArchitectNode>(item.clone())
                                .map(|node| (None, node))
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| BlueprintError::Parse {
                            path: path.display().to_string(),
                            message: e.to_string(),
                        })?
                } else if let Some(obj) = nodes_val.as_object() {
                    obj.iter()
                        .map(|(k, v)| {
                            serde_json::from_value::<RawArchitectNode>(v.clone())
                                .map(|node| (Some(k.clone()), node))
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| BlueprintError::Parse {
                            path: path.display().to_string(),
                            message: e.to_string(),
                        })?
                } else {
                    return Err(BlueprintError::Parse {
                        path: path.display().to_string(),
                        message: "`nodes` must be an array or object".to_string(),
                    });
                }
            } else if map.contains_key("label")
                || map.contains_key("id")
                || map.contains_key("statement")
                || map.contains_key("kind")
            {
                let single: RawArchitectNode =
                    serde_json::from_value(value.clone()).map_err(|e| BlueprintError::Parse {
                        path: path.display().to_string(),
                        message: e.to_string(),
                    })?;
                vec![(None, single)]
            } else {
                map.iter()
                    .map(|(k, v)| {
                        serde_json::from_value::<RawArchitectNode>(v.clone())
                            .map(|node| (Some(k.clone()), node))
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| BlueprintError::Parse {
                        path: path.display().to_string(),
                        message: e.to_string(),
                    })?
            }
        }
        _ => {
            return Err(BlueprintError::Parse {
                path: path.display().to_string(),
                message: "expected JSON object or array".to_string(),
            });
        }
    };

    for (key_hint, raw) in raw_nodes {
        let label = raw
            .label
            .or(raw.id)
            .or(key_hint)
            .unwrap_or_default()
            .trim()
            .to_string();
        if label.is_empty() {
            snapshot.diagnostics.push(BlueprintDiagnostic {
                severity: Severity::Error,
                node_label: None,
                message: format!("blueprint node in {} is missing a label", path.display()),
            });
            continue;
        }
        let mut leandecls = raw.leandecls;
        if let Some(single_decl) = raw.lean_decl
            && !single_decl.is_empty()
            && !leandecls.contains(&single_decl)
        {
            leandecls.push(single_decl);
        }
        let source_span = raw.file.map(|file| BlueprintSourceSpan {
            path: file,
            start_line: raw.start_line.unwrap_or(1),
            end_line: raw.end_line,
        });
        let node = BlueprintNode {
            label: label.clone(),
            kind: BlueprintNodeKind::from_env_str(raw.kind.as_deref().unwrap_or("theorem")),
            title: raw.title,
            statement: raw.statement.unwrap_or_default(),
            proof: raw.proof,
            uses: raw.uses,
            proof_uses: raw.proof_uses,
            leanok: raw.leanok.unwrap_or(false),
            proof_leanok: raw.proof_leanok,
            notready: raw.notready.unwrap_or(false),
            mathlibok: raw.mathlibok.unwrap_or(false),
            has_sorry: raw.has_sorry.unwrap_or(false),
            discussion: raw
                .discussion
                .map(|d| d.trim_start_matches('#').trim().to_string()),
            leandecls,
            module: raw.module.or_else(|| default_module.clone()),
            source_span,
        };
        if snapshot.nodes.insert(label.clone(), node).is_some() {
            snapshot.diagnostics.push(BlueprintDiagnostic {
                severity: Severity::Error,
                node_label: Some(label),
                message: format!("duplicate blueprint label in {}", path.display()),
            });
        }
    }

    snapshot.rebuild_edges();
    Ok(snapshot)
}

/// Recursively import all `.json` files under a LeanArchitect `:blueprintJson`
/// output directory (e.g. `.lake/build/blueprint/module`).
pub fn import_leanarchitect_dir(
    dir: &Path,
    toolchain: Option<String>,
) -> Result<BlueprintSnapshot, BlueprintError> {
    if !dir.exists() {
        return Err(BlueprintError::Io {
            path: dir.display().to_string(),
            message: "blueprintJson directory does not exist".to_string(),
        });
    }
    let mut json_files = Vec::new();
    collect_json_files(dir, &mut json_files)?;
    json_files.sort();

    let mut merged = BlueprintSnapshot::new("leanarchitect-json", toolchain);
    for file in json_files {
        let partial = import_leanarchitect_file(&file)?;
        merged.diagnostics.extend(partial.diagnostics);
        for (label, node) in partial.nodes {
            if merged.nodes.insert(label.clone(), node).is_some() {
                merged.diagnostics.push(BlueprintDiagnostic {
                    severity: Severity::Error,
                    node_label: Some(label),
                    message: format!("duplicate blueprint label across files ({})", file.display()),
                });
            }
        }
    }
    merged.rebuild_edges();
    Ok(merged)
}

fn collect_json_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> Result<(), BlueprintError> {
    let entries = fs::read_dir(dir).map_err(|e| BlueprintError::Io {
        path: dir.display().to_string(),
        message: e.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| BlueprintError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        let path = entry.path();
        if path.is_dir() {
            collect_json_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "json") {
            out.push(path);
        }
    }
    Ok(())
}

fn module_name_hint(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    Some(stem.to_string())
}

/// Validate a `BlueprintSnapshot`: checks dangling `uses`/`proof_uses` edges,
/// dependency cycles, empty labels, and `leanok` + `has_sorry` contradictions.
pub fn validate_snapshot(snapshot: &mut BlueprintSnapshot) -> Vec<BlueprintDiagnostic> {
    let mut diags = snapshot.diagnostics.clone();

    for (label, node) in &snapshot.nodes {
        if label.trim().is_empty() {
            diags.push(BlueprintDiagnostic {
                severity: Severity::Error,
                node_label: None,
                message: "empty blueprint node label".to_string(),
            });
        }
        if node.leanok && node.has_sorry {
            diags.push(BlueprintDiagnostic {
                severity: Severity::Warning,
                node_label: Some(label.clone()),
                message: format!("node `{label}` is marked leanok=true but has_sorry=true"),
            });
        }
        for dep in node.uses.iter().chain(&node.proof_uses) {
            if dep == label {
                diags.push(BlueprintDiagnostic {
                    severity: Severity::Error,
                    node_label: Some(label.clone()),
                    message: format!("node `{label}` depends on itself"),
                });
            } else if !snapshot.nodes.contains_key(dep) {
                diags.push(BlueprintDiagnostic {
                    severity: Severity::Error,
                    node_label: Some(label.clone()),
                    message: format!("node `{label}` references missing dependency `{dep}`"),
                });
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Color {
        Unvisited,
        Visiting,
        Visited,
    }
    let mut color: BTreeMap<&str, Color> = snapshot
        .nodes
        .keys()
        .map(|k| (k.as_str(), Color::Unvisited))
        .collect();
    let mut reported_cycles = BTreeSet::new();

    fn dfs<'a>(
        label: &'a str,
        nodes: &'a BTreeMap<String, BlueprintNode>,
        color: &mut BTreeMap<&'a str, Color>,
        reported_cycles: &mut BTreeSet<String>,
        diags: &mut Vec<BlueprintDiagnostic>,
    ) {
        color.insert(label, Color::Visiting);
        if let Some(node) = nodes.get(label) {
            for dep in node.uses.iter().chain(&node.proof_uses) {
                if dep == label || !nodes.contains_key(dep.as_str()) {
                    continue;
                }
                match color.get(dep.as_str()).copied() {
                    Some(Color::Visiting) => {
                        if reported_cycles.insert(format!("{label}->{dep}")) {
                            diags.push(BlueprintDiagnostic {
                                severity: Severity::Error,
                                node_label: Some(label.to_string()),
                                message: format!(
                                    "dependency cycle detected involving `{label}` -> `{dep}`"
                                ),
                            });
                        }
                    }
                    Some(Color::Unvisited) => {
                        dfs(dep.as_str(), nodes, color, reported_cycles, diags);
                    }
                    _ => {}
                }
            }
        }
        color.insert(label, Color::Visited);
    }

    for label in snapshot.nodes.keys() {
        if color.get(label.as_str()) == Some(&Color::Unvisited) {
            dfs(
                label.as_str(),
                &snapshot.nodes,
                &mut color,
                &mut reported_cycles,
                &mut diags,
            );
        }
    }

    snapshot.diagnostics = diags.clone();
    diags
}

/// Elaborated Lean declaration semantics returned by an optional `$/lean/rpc/*`
/// probe, kept separate from `:blueprintJson` until verified field-for-field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcDeclarationSemantics {
    pub decl_name: String,
    pub has_sorry: bool,
    pub used_constants: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcParityReport {
    pub checked_nodes: usize,
    pub mismatches: Vec<String>,
}

impl RpcParityReport {
    pub fn is_exact_parity(&self) -> bool {
        self.mismatches.is_empty()
    }
}

/// Compare `$/lean/rpc/*` declaration semantics field-for-field against an
/// authoritative LeanArchitect `:blueprintJson` snapshot.
pub fn compare_rpc_with_blueprint_snapshot(
    snapshot: &BlueprintSnapshot,
    rpc_decls: &[RpcDeclarationSemantics],
) -> RpcParityReport {
    let rpc_by_name: BTreeMap<&str, &RpcDeclarationSemantics> = rpc_decls
        .iter()
        .map(|item| (item.decl_name.as_str(), item))
        .collect();
    let decl_to_label: BTreeMap<&str, &str> = snapshot
        .nodes
        .iter()
        .flat_map(|(label, node)| {
            node.leandecls
                .iter()
                .map(move |decl| (decl.as_str(), label.as_str()))
        })
        .collect();

    let mut checked_nodes = 0usize;
    let mut mismatches = Vec::new();
    for (label, node) in &snapshot.nodes {
        if node.leandecls.is_empty() {
            continue;
        }
        let mut matched_any = false;
        let mut rpc_has_sorry = false;
        let mut rpc_dep_labels = BTreeSet::new();
        for decl in &node.leandecls {
            if let Some(rpc) = rpc_by_name.get(decl.as_str()) {
                matched_any = true;
                rpc_has_sorry |= rpc.has_sorry;
                for constant in &rpc.used_constants {
                    if let Some(&dep_label) = decl_to_label.get(constant.as_str())
                        && dep_label != label
                    {
                        rpc_dep_labels.insert(dep_label.to_string());
                    }
                }
            }
        }
        if !matched_any {
            continue;
        }
        checked_nodes += 1;
        if node.has_sorry != rpc_has_sorry {
            mismatches.push(format!(
                "{label}: has_sorry mismatch (blueprintJson={}, rpc={rpc_has_sorry})",
                node.has_sorry
            ));
        }
        let json_deps: BTreeSet<String> = node
            .uses
            .iter()
            .chain(&node.proof_uses)
            .cloned()
            .collect();
        if json_deps != rpc_dep_labels {
            mismatches.push(format!(
                "{label}: dependency mismatch (blueprintJson={json_deps:?}, rpc={rpc_dep_labels:?})"
            ));
        }
    }

    RpcParityReport {
        checked_nodes,
        mismatches,
    }
}
