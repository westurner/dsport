//! Graph outline extraction and formatting for Sphinx builds, autodoc/apidoc
//! source hierarchies, and LSP `DocumentSymbol` trees.
//!
//! Exposed via the `sphinx-outline-rs` CLI binary and the `.. outline::` /
//! `.. sphinx-outline::` / `.. graph-outline::` Sphinx directives.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use docutilsrs::Doctree;
use docutilsrs::doctree::NodeKind;
use ruff_python_ast::{Expr, Stmt, StmtClassDef, StmtFunctionDef};
use ruff_python_parser::parse_module;
use ruff_text_size::Ranged;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::apidoc::generate::discover_lake_manifest;
use crate::config::{SphinxConfig, raw_config_from_conf_py};
use crate::environment::{BuildEnvironment, EnvPersisted, scan_toctree_entries_with_visibility};
use crate::source_analysis::{
    AnalysisSnapshot, SourceAnalysisRequest, SourceAnalyzer, SourceDeclaration, SourceLanguage,
};
use crate::source_docs::config::{MxcLspContainment, SourceSandboxEngine, SourceSandboxMode};
use crate::source_docs::embedded_lsp::{
    declarations_to_document_symbols, lean_document_symbols, python_document_symbols,
    rust_document_symbols,
};

#[derive(Debug)]
pub enum OutlineError {
    Io { path: String, message: String },
    Message(String),
}

impl fmt::Display for OutlineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OutlineError::Io { path, message } => write!(f, "{path}: {message}"),
            OutlineError::Message(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for OutlineError {}

/// Which sections of the documentation/source graph to include.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutlineKind {
    #[default]
    All,
    Doctrees,
    Autodoc,
    Lsp,
}

impl OutlineKind {
    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "doctree" | "doctrees" => Some(Self::Doctrees),
            "autodoc" | "apidoc" | "source" => Some(Self::Autodoc),
            "lsp" | "symbols" => Some(Self::Lsp),
            _ => None,
        }
    }
}

/// Output format for [`format_outline`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutlineFormat {
    #[default]
    Tree,
    Grep,
    Json,
    Yaml,
    Markdown,
    Rst,
}

impl OutlineFormat {
    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tree" | "ascii" | "text" => Some(Self::Tree),
            "grep" | "rg" | "ripgrep" => Some(Self::Grep),
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            "md" | "markdown" => Some(Self::Markdown),
            "rst" | "restructuredtext" => Some(Self::Rst),
            _ => None,
        }
    }

    pub fn infer_from_path(path: &Path) -> Option<Self> {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("json") => Some(Self::Json),
            Some("yaml" | "yml") => Some(Self::Yaml),
            Some("md" | "markdown") => Some(Self::Markdown),
            Some("rst") => Some(Self::Rst),
            Some("grep" | "rg") => Some(Self::Grep),
            _ => None,
        }
    }
}

/// Default LSP sandbox mode for `sphinx-outline-rs` (`ProtectedLsp` when
/// compiled with `source-sandbox` on Linux/macOS and `SPHINXDOCRS_SANDBOXING`
/// is not `off`; otherwise `Off`).
pub fn default_lsp_sandbox_mode() -> SourceSandboxMode {
    if cfg!(all(
        feature = "source-sandbox",
        any(target_os = "linux", target_os = "macos")
    )) && !crate::source_docs::config::sandboxing_disabled_by_env()
    {
        SourceSandboxMode::ProtectedLsp
    } else {
        SourceSandboxMode::Off
    }
}

/// Configuration for generating a combined doctree + autodoc/apidoc + LSP graph outline.
#[derive(Debug, Clone)]
pub struct OutlineRequest {
    pub kind: OutlineKind,
    pub srcdir: Option<PathBuf>,
    pub doctreedir: Option<PathBuf>,
    pub source_root: Option<PathBuf>,
    pub language: Option<SourceLanguage>,
    pub max_depth: Option<usize>,
    pub include_hidden: bool,
    pub include_private: bool,
    pub filter: Option<String>,
    pub lsp_server: Option<Vec<String>>,
    pub lsp_sandbox: SourceSandboxMode,
    pub lsp_sandbox_engine: SourceSandboxEngine,
    pub lsp_sandbox_containment: MxcLspContainment,
    pub lsp_timeout_ms: u64,
    pub lsp_read_only_roots: Vec<PathBuf>,
    pub lsp_sandbox_environment: Vec<(String, String)>,
}

impl Default for OutlineRequest {
    fn default() -> Self {
        Self {
            kind: OutlineKind::All,
            srcdir: None,
            doctreedir: None,
            source_root: None,
            language: None,
            max_depth: None,
            include_hidden: false,
            include_private: false,
            filter: None,
            lsp_server: None,
            lsp_sandbox: default_lsp_sandbox_mode(),
            lsp_sandbox_engine: SourceSandboxEngine::Mxc,
            lsp_sandbox_containment: MxcLspContainment::Process,
            lsp_timeout_ms: 30_000,
            lsp_read_only_roots: Vec::new(),
            lsp_sandbox_environment: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutlineReport {
    pub doctrees: Option<DoctreeOutline>,
    pub autodoc: Option<AutodocOutline>,
    pub lsp: Option<LspOutline>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctreeOutline {
    pub doctreedir: Option<String>,
    pub srcdir: Option<String>,
    pub root_doc: String,
    pub total_doctree_files: usize,
    pub roots: Vec<DoctreeNode>,
    pub orphans: Vec<DoctreeNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctreeNode {
    pub docname: String,
    pub title: String,
    pub doctree_path: String,
    pub exists: bool,
    pub size_bytes: Option<u64>,
    pub source_path: Option<String>,
    pub hidden: bool,
    pub cycle: bool,
    pub missing: bool,
    pub children: Vec<DoctreeNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutodocOutline {
    pub source_root: String,
    pub directives: Vec<AutodocDirectiveRef>,
    pub roots: Vec<AutodocNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutodocDirectiveRef {
    pub docname: String,
    pub source_file: String,
    pub line: usize,
    pub directive: String,
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutodocNode {
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub detail: Option<String>,
    pub children: Vec<AutodocNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspOutline {
    pub source_root: String,
    pub backend: String,
    pub files: Vec<LspFileTree>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspFileTree {
    pub file: String,
    pub language: SourceLanguage,
    pub server_identity: Option<String>,
    pub symbols: Vec<LspSymbolNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspSymbolNode {
    pub name: String,
    pub qualified_name: String,
    pub kind_name: String,
    pub lsp_kind: u64,
    pub detail: Option<String>,
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub is_test: bool,
    pub children: Vec<LspSymbolNode>,
}

pub const OUTLINE_BASELINE_FILENAME: &str = ".sphinxdocrs-outline.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutlineDiffReport {
    pub baseline_source: String,
    pub patch: String,
    pub stat: String,
    pub has_changes: bool,
    pub outdated_sources: Vec<String>,
}

/// Save `report` as a JSON outline baseline on disk for future `--diff` / `diff` runs.
pub fn save_outline_baseline(report: &OutlineReport, path: &Path) -> Result<(), OutlineError> {
    write_outline_report(report, OutlineFormat::Json, path)
}

/// Resolve the default baseline path inside `doctreedir` (or `source_root`).
pub fn default_baseline_path(request: &OutlineRequest) -> PathBuf {
    let resolved = resolve_paths(request, None);
    if let Some(dir) = resolved.doctreedir {
        dir.join(OUTLINE_BASELINE_FILENAME)
    } else if let Some(src) = resolved.srcdir {
        src.join(OUTLINE_BASELINE_FILENAME)
    } else {
        resolved.source_root.join(OUTLINE_BASELINE_FILENAME)
    }
}

/// Compute a diff between the previous build's outline (either an explicit/saved
/// baseline file or reconstructed from `<doctreedir>/environment.json`) and the
/// current on-disk tree.
pub fn diff_outline_since_last_build(
    request: &OutlineRequest,
    format: OutlineFormat,
    baseline_override: Option<&Path>,
) -> Result<OutlineDiffReport, OutlineError> {
    let resolved = resolve_paths(request, None);
    let baseline_candidate = baseline_override
        .map(Path::to_path_buf)
        .or_else(|| {
            resolved
                .doctreedir
                .as_ref()
                .map(|d| d.join(OUTLINE_BASELINE_FILENAME))
        });

    let (baseline_source, previous_report) = if let Some(path) = baseline_candidate.as_ref()
        && path.is_file()
    {
        let bytes = fs::read(path).map_err(|e| OutlineError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let parsed: OutlineReport = serde_json::from_slice(&bytes).map_err(|e| {
            OutlineError::Message(format!("invalid outline baseline {}: {e}", path.display()))
        })?;
        (normalize_display_path(path), parsed)
    } else if let Some(persisted) = resolved.persisted_env.as_ref() {
        let env_path = resolved
            .doctreedir
            .as_ref()
            .map(|d| normalize_display_path(&d.join("environment.json")))
            .unwrap_or_else(|| "environment.json".to_string());
        let prev = build_report_from_persisted(request, &resolved, persisted)?;
        (env_path, prev)
    } else {
        return Err(OutlineError::Message(
            "no previous build found (expected .sphinxdocrs-outline.json or environment.json in doctreedir)".to_string(),
        ));
    };

    // Build current report with live srcdir toctree rescan so edited/new files appear even when
    // old *.doctree files are still present in doctreedir.
    let current_report = generate_outline_rescanning_srcdir(request, &resolved)?;
    let outdated_sources = collect_outdated_source_names(&resolved);

    let prev_rendered = format_outline(&previous_report, format)?;
    let curr_rendered = format_outline(&current_report, format)?;
    let patch = diffstat::unified_diff(
        "outline",
        Some(prev_rendered.as_bytes()),
        Some(curr_rendered.as_bytes()),
    );
    let has_changes = !patch.is_empty() || !outdated_sources.is_empty();
    let stat = if patch.is_empty() {
        String::new()
    } else {
        diffstat::format_stat(&diffstat::parse(&patch))
    };

    Ok(OutlineDiffReport {
        baseline_source,
        patch,
        stat,
        has_changes,
        outdated_sources,
    })
}

fn build_report_from_persisted(
    request: &OutlineRequest,
    resolved: &ResolvedPaths,
    persisted: &EnvPersisted,
) -> Result<OutlineReport, OutlineError> {
    let doctrees = if matches!(request.kind, OutlineKind::All | OutlineKind::Doctrees) {
        let mut data = DoctreeGraphData {
            root_doc: resolved
                .sphinx_config
                .as_ref()
                .map(SphinxConfig::root_doc)
                .unwrap_or_else(|| "index".to_string()),
            all_docs: BTreeSet::new(),
            titles: HashMap::new(),
            toctree_includes: HashMap::new(),
            hidden_toctree_includes: HashMap::new(),
            doc_sources: HashMap::new(),
            disk_doctrees: BTreeMap::new(),
        };
        if let Some(doctreedir) = resolved.doctreedir.as_ref()
            && doctreedir.is_dir()
        {
            collect_disk_doctrees(doctreedir, doctreedir, &mut data.disk_doctrees)?;
        }
        absorb_persisted(persisted, &mut data);
        Some(finalize_doctree_outline(request, resolved, &data))
    } else {
        None
    };

    let lsp = if matches!(request.kind, OutlineKind::All | OutlineKind::Lsp)
        && !persisted.source_snapshots.is_empty()
    {
        let mut files = Vec::new();
        for snap in persisted.source_snapshots.values() {
            let sep = match snap.language {
                SourceLanguage::Rust => "::",
                _ => ".",
            };
            let mut by_file: BTreeMap<String, Vec<SourceDeclaration>> = BTreeMap::new();
            for decl in &snap.declarations {
                by_file
                    .entry(decl.source.path.clone())
                    .or_default()
                    .push(decl.clone());
            }
            for (file, decls) in by_file {
                let raw = declarations_to_document_symbols(&decls, sep);
                let mut symbols = lsp_values_to_symbol_nodes(&file, "", sep, &raw);
                apply_lsp_limits(&mut symbols, request);
                if !symbols.is_empty() || request.filter.is_none() {
                    files.push(LspFileTree {
                        file,
                        language: snap.language,
                        server_identity: Some(snap.backend.clone()),
                        symbols,
                    });
                }
            }
        }
        Some(LspOutline {
            source_root: normalize_display_path(&resolved.source_root),
            backend: "persisted-snapshot".to_string(),
            files,
        })
    } else {
        None
    };

    Ok(OutlineReport {
        doctrees,
        autodoc: None,
        lsp,
    })
}

fn generate_outline_rescanning_srcdir(
    request: &OutlineRequest,
    resolved: &ResolvedPaths,
) -> Result<OutlineReport, OutlineError> {
    let mut report = generate_outline(request)?;
    if let (Some(dt), Some(srcdir)) = (report.doctrees.as_mut(), resolved.srcdir.as_ref())
        && srcdir.is_dir()
    {
        let mut data = DoctreeGraphData {
            root_doc: dt.root_doc.clone(),
            all_docs: BTreeSet::new(),
            titles: HashMap::new(),
            toctree_includes: HashMap::new(),
            hidden_toctree_includes: HashMap::new(),
            doc_sources: HashMap::new(),
            disk_doctrees: BTreeMap::new(),
        };
        if let Some(doctreedir) = resolved.doctreedir.as_ref()
            && doctreedir.is_dir()
        {
            collect_disk_doctrees(doctreedir, doctreedir, &mut data.disk_doctrees)?;
        }
        enrich_from_srcdir_live(
            srcdir,
            resolved.doctreedir.as_deref(),
            resolved.sphinx_config.as_ref(),
            &mut data,
        );
        *dt = finalize_doctree_outline(request, resolved, &data);
    }
    Ok(report)
}

fn enrich_from_srcdir_live(
    srcdir: &Path,
    doctreedir: Option<&Path>,
    config: Option<&SphinxConfig>,
    data: &mut DoctreeGraphData,
) {
    let cfg = config.cloned().unwrap_or_else(SphinxConfig::new_defaults);
    let tmp_doctrees = doctreedir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| srcdir.join("_build/doctrees"));
    let mut env = BuildEnvironment::new(
        cfg,
        crate::environment::EnvProject::new(srcdir, &[(".rst", "restructuredtext")]),
        srcdir,
        tmp_doctrees,
    );
    if env.find_files().is_err() {
        return;
    }
    let discovered: Vec<(String, String)> = env
        .project
        .docname_to_path
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (docname, rel) in discovered {
        let abs = srcdir.join(&rel);
        data.doc_sources
            .insert(docname.clone(), normalize_display_path(&abs));
        data.all_docs.insert(docname.clone());
        if let Ok(source) = fs::read_to_string(&abs) {
            let visible: Vec<String> = scan_toctree_entries_with_visibility(&source, true, false)
                .into_iter()
                .map(|(entry, _)| entry)
                .collect();
            let hidden: Vec<String> = scan_toctree_entries_with_visibility(&source, true, true)
                .into_iter()
                .map(|(entry, _)| entry)
                .collect();
            if !visible.is_empty() {
                data.toctree_includes.insert(docname.clone(), visible);
            }
            if !hidden.is_empty() {
                data.hidden_toctree_includes.insert(docname.clone(), hidden);
            }
            let tree = docutilsrs::parse_rst_for_sphinx(
                &source,
                &docname,
                docutilsrs::TitlePromotion::Preserve,
                false,
            );
            if let Some(title) = extract_title_from_doctree(&tree) {
                data.titles.insert(docname, title);
            }
        }
    }
}

fn collect_outdated_source_names(resolved: &ResolvedPaths) -> Vec<String> {
    let (Some(srcdir), Some(doctreedir)) = (resolved.srcdir.as_ref(), resolved.doctreedir.as_ref())
    else {
        return Vec::new();
    };
    if !srcdir.is_dir() {
        return Vec::new();
    }
    let outdir = doctreedir
        .parent()
        .map(|p| p.join("html"))
        .unwrap_or_else(|| doctreedir.to_path_buf());
    let Ok(mut app) = crate::application::SphinxApp::new(
        srcdir,
        outdir,
        doctreedir,
        "html",
        HashMap::new(),
    ) else {
        return Vec::new();
    };
    app.outdated_source_files()
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            p.strip_prefix(srcdir)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

/// Generate the requested outline report from disk / configuration.
pub fn generate_outline(request: &OutlineRequest) -> Result<OutlineReport, OutlineError> {
    generate_outline_with_env(request, None)
}

/// Generate the requested outline report, optionally reusing a live in-memory
/// [`BuildEnvironment`] (used by the `.. outline::` Sphinx directive).
pub fn generate_outline_with_env(
    request: &OutlineRequest,
    live_env: Option<&BuildEnvironment>,
) -> Result<OutlineReport, OutlineError> {
    let resolved = resolve_paths(request, live_env);
    let need_source_walk = matches!(
        request.kind,
        OutlineKind::All | OutlineKind::Autodoc | OutlineKind::Lsp
    );
    let workspace = if need_source_walk {
        WorkspaceDiscovery::scan(&resolved.source_root, request.include_private)?
    } else {
        WorkspaceDiscovery::default()
    };
    let mut cache = SourceCache::default();

    let doctrees = if matches!(request.kind, OutlineKind::All | OutlineKind::Doctrees) {
        Some(build_doctree_outline(request, &resolved, live_env)?)
    } else {
        None
    };

    let autodoc = if matches!(request.kind, OutlineKind::All | OutlineKind::Autodoc) {
        Some(build_autodoc_outline(
            request,
            &resolved,
            live_env,
            &workspace,
            &mut cache,
        )?)
    } else {
        None
    };

    let lsp = if matches!(request.kind, OutlineKind::All | OutlineKind::Lsp) {
        Some(build_lsp_outline(
            request,
            &resolved,
            live_env,
            &workspace,
            &mut cache,
        )?)
    } else {
        None
    };

    Ok(OutlineReport {
        doctrees,
        autodoc,
        lsp,
    })
}

struct ResolvedPaths {
    srcdir: Option<PathBuf>,
    doctreedir: Option<PathBuf>,
    source_root: PathBuf,
    sphinx_config: Option<SphinxConfig>,
    persisted_env: Option<EnvPersisted>,
}

#[derive(Default)]
struct WorkspaceDiscovery {
    py_files: Vec<PathBuf>,
    rs_files: Vec<PathBuf>,
    lean_files: Vec<PathBuf>,
    cargo_subprojects: Vec<PathBuf>,
    lake_subprojects: Vec<PathBuf>,
    has_root_lake: bool,
    has_root_cargo: bool,
}

impl WorkspaceDiscovery {
    fn scan(root: &Path, include_private: bool) -> Result<Self, OutlineError> {
        let mut out = Self::default();
        if root.is_file() {
            match root.extension().and_then(|e| e.to_str()) {
                Some("py") => out.py_files.push(root.to_path_buf()),
                Some("rs") => out.rs_files.push(root.to_path_buf()),
                Some("lean") => out.lean_files.push(root.to_path_buf()),
                _ => {}
            }
            return Ok(out);
        }
        if !root.is_dir() {
            return Ok(out);
        }
        out.has_root_lake =
            root.join("lakefile.toml").is_file() || root.join("lakefile.lean").is_file();
        out.has_root_cargo = root.join("Cargo.toml").is_file();
        Self::walk_dir(root, root, 0, include_private, &mut out)?;
        out.py_files.sort();
        out.rs_files.sort();
        out.lean_files.sort();
        out.cargo_subprojects.sort();
        out.lake_subprojects.sort();
        Ok(out)
    }

    fn walk_dir(
        root: &Path,
        dir: &Path,
        depth: usize,
        include_private: bool,
        out: &mut Self,
    ) -> Result<(), OutlineError> {
        let entries = fs::read_dir(dir).map_err(|e| OutlineError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        for entry in entries {
            let entry = entry.map_err(|e| OutlineError::Io {
                path: dir.display().to_string(),
                message: e.to_string(),
            })?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name.starts_with('.')
                    || matches!(
                        name.as_str(),
                        "target" | "_build" | "__pycache__" | "node_modules"
                    )
                {
                    continue;
                }
                if depth < 2 && !out.has_root_cargo && path.join("Cargo.toml").is_file() {
                    out.cargo_subprojects.push(path.clone());
                }
                if depth < 2
                    && !out.has_root_lake
                    && (path.join("lakefile.toml").is_file() || path.join("lakefile.lean").is_file())
                {
                    out.lake_subprojects.push(path.clone());
                }
                Self::walk_dir(root, &path, depth + 1, include_private, out)?;
            } else {
                match path.extension().and_then(|e| e.to_str()) {
                    Some("py") => {
                        let in_private_py_dir = path
                            .strip_prefix(root)
                            .ok()
                            .and_then(|rel| rel.parent())
                            .is_some_and(|parent| {
                                parent.components().any(|c| {
                                    c.as_os_str()
                                        .to_str()
                                        .is_some_and(|s| s.starts_with('_'))
                                })
                            });
                        if include_private || !in_private_py_dir {
                            out.py_files.push(path);
                        }
                    }
                    Some("rs") => out.rs_files.push(path),
                    Some("lean") if !(name == "lakefile.lean" && dir == root) => {
                        out.lean_files.push(path);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn languages(&self, explicit: Option<SourceLanguage>) -> Vec<SourceLanguage> {
        if let Some(lang) = explicit {
            return vec![lang];
        }
        let mut found = Vec::new();
        if !self.py_files.is_empty() {
            found.push(SourceLanguage::Python);
        }
        if !self.lean_files.is_empty() || self.has_root_lake || !self.lake_subprojects.is_empty() {
            found.push(SourceLanguage::Lean);
        }
        if !self.rs_files.is_empty() || self.has_root_cargo || !self.cargo_subprojects.is_empty() {
            found.push(SourceLanguage::Rust);
        }
        found
    }
}

#[derive(Default)]
struct SourceCache {
    texts: HashMap<PathBuf, String>,
    rust_symbols: HashMap<PathBuf, Vec<Value>>,
    lean_snapshots: HashMap<PathBuf, AnalysisSnapshot>,
}

impl SourceCache {
    fn read_text(&mut self, path: &Path) -> Option<&str> {
        if !self.texts.contains_key(path) {
            let text = fs::read_to_string(path).ok()?;
            self.texts.insert(path.to_path_buf(), text);
        }
        self.texts.get(path).map(String::as_str)
    }

    fn rust_symbols(&mut self, path: &Path) -> Option<&[Value]> {
        if !self.rust_symbols.contains_key(path) {
            let src = self.read_text(path)?;
            let syms = rust_document_symbols(src);
            self.rust_symbols.insert(path.to_path_buf(), syms);
        }
        self.rust_symbols.get(path).map(Vec::as_slice)
    }

    fn analyze_lean(&mut self, root: &Path, include_private: bool) -> Option<&AnalysisSnapshot> {
        if !self.lean_snapshots.contains_key(root) {
            let mut req = SourceAnalysisRequest::new(root);
            req.include_private = include_private;
            #[cfg(feature = "lean-source-analysis")]
            let res = crate::source_analysis::lean::ArboriumLeanAnalyzer.analyze(&req);
            #[cfg(not(feature = "lean-source-analysis"))]
            let res = crate::source_analysis::lean_lexer::PygmentsLeanAnalyzer.analyze(&req);
            if let Ok(snap) = res {
                self.lean_snapshots.insert(root.to_path_buf(), snap);
            }
        }
        self.lean_snapshots.get(root)
    }
}

fn resolve_paths(request: &OutlineRequest, live_env: Option<&BuildEnvironment>) -> ResolvedPaths {
    let srcdir = request
        .srcdir
        .clone()
        .or_else(|| live_env.map(|env| env.srcdir.clone()))
        .or_else(|| {
            request
                .source_root
                .as_ref()
                .filter(|p| p.join("conf.py").is_file() || p.join("index.rst").is_file())
                .cloned()
        });

    let doctreedir = request
        .doctreedir
        .clone()
        .or_else(|| live_env.map(|env| env.doctreedir.clone()))
        .or_else(|| {
            srcdir.as_ref().and_then(|src| {
                [
                    src.join("_build/doctrees"),
                    src.join("build/doctrees"),
                    src.join(".doctrees"),
                    src.parent()
                        .map(|p| p.join("_build/doctrees"))
                        .unwrap_or_default(),
                ]
                .into_iter()
                .find(|candidate| candidate.is_dir())
            })
        });

    let source_root = request
        .source_root
        .clone()
        .or_else(|| srcdir.clone())
        .or_else(|| doctreedir.clone())
        .unwrap_or_else(|| PathBuf::from("."));

    let sphinx_config = live_env
        .map(|env| env.config.clone())
        .or_else(|| {
            srcdir
                .as_ref()
                .map(|src| src.join("conf.py"))
                .filter(|conf| conf.is_file())
                .and_then(|conf| raw_config_from_conf_py(&conf).ok())
                .map(|raw| SphinxConfig::new(raw, HashMap::new()))
        });

    let persisted_env = if live_env.is_none() {
        doctreedir
            .as_ref()
            .map(|dir| dir.join("environment.json"))
            .filter(|path| path.is_file())
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<EnvPersisted>(&bytes).ok())
    } else {
        None
    };

    ResolvedPaths {
        srcdir,
        doctreedir,
        source_root,
        sphinx_config,
        persisted_env,
    }
}

// ── 1. Doctrees Outline ───────────────────────────────────────────────────────

struct DoctreeGraphData {
    root_doc: String,
    all_docs: BTreeSet<String>,
    titles: HashMap<String, String>,
    toctree_includes: HashMap<String, Vec<String>>,
    hidden_toctree_includes: HashMap<String, Vec<String>>,
    doc_sources: HashMap<String, String>,
    disk_doctrees: BTreeMap<String, (PathBuf, u64)>,
}

fn build_doctree_outline(
    request: &OutlineRequest,
    resolved: &ResolvedPaths,
    live_env: Option<&BuildEnvironment>,
) -> Result<DoctreeOutline, OutlineError> {
    let mut data = DoctreeGraphData {
        root_doc: resolved
            .sphinx_config
            .as_ref()
            .map(SphinxConfig::root_doc)
            .unwrap_or_else(|| "index".to_string()),
        all_docs: BTreeSet::new(),
        titles: HashMap::new(),
        toctree_includes: HashMap::new(),
        hidden_toctree_includes: HashMap::new(),
        doc_sources: HashMap::new(),
        disk_doctrees: BTreeMap::new(),
    };

    // 1. Scan on-disk *.doctree files if doctreedir exists, and absorb preloaded persisted env.
    if let Some(doctreedir) = resolved.doctreedir.as_ref()
        && doctreedir.is_dir()
    {
        collect_disk_doctrees(doctreedir, doctreedir, &mut data.disk_doctrees)?;
    }
    if let Some(persisted) = resolved.persisted_env.as_ref() {
        absorb_persisted(persisted, &mut data);
    }

    // 2. Merge live BuildEnvironment if available (e.g. inside `.. outline::`).
    if let Some(env) = live_env {
        for docname in env.all_docs.keys() {
            data.all_docs.insert(docname.clone());
        }
        for docname in &env.project.docnames {
            data.all_docs.insert(docname.clone());
        }
        for (docname, title) in &env.titles {
            data.titles.entry(docname.clone()).or_insert_with(|| title.clone());
        }
        for (docname, children) in &env.toctree_includes {
            data.toctree_includes.insert(docname.clone(), children.clone());
        }
        for (docname, children) in &env.hidden_toctree_includes {
            data.hidden_toctree_includes
                .insert(docname.clone(), children.clone());
        }
        for (docname, rel) in &env.project.docname_to_path {
            data.doc_sources
                .insert(docname.clone(), normalize_display_path(&env.srcdir.join(rel)));
        }
    } else if let Some(srcdir) = resolved.srcdir.as_ref()
        && srcdir.is_dir()
    {
        // 3. Only walk srcdir when no live BuildEnvironment is active.
        enrich_from_srcdir(srcdir, resolved.doctreedir.as_deref(), resolved.sphinx_config.as_ref(), &mut data);
    }

    // 4. For any on-disk .doctree missing a title, decode Doctree::from_bytes to extract title.
    for (docname, (path, _size)) in &data.disk_doctrees {
        data.all_docs.insert(docname.clone());
        if !data.titles.contains_key(docname)
            && let Ok(bytes) = fs::read(path)
            && let Ok(tree) = Doctree::from_bytes(&bytes)
            && let Some(title) = extract_title_from_doctree(&tree)
        {
            data.titles.insert(docname.clone(), title);
        }
    }

    Ok(finalize_doctree_outline(request, resolved, &data))
}

fn finalize_doctree_outline(
    request: &OutlineRequest,
    resolved: &ResolvedPaths,
    data: &DoctreeGraphData,
) -> DoctreeOutline {
    let filter_lower = request
        .filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    // Choose roots.
    let mut visited = HashSet::new();
    let mut roots = Vec::new();
    if data.all_docs.contains(&data.root_doc) || data.toctree_includes.contains_key(&data.root_doc) {
        let mut stack = HashSet::new();
        let node = build_doctree_node(
            &data.root_doc,
            false,
            0,
            request,
            resolved.doctreedir.as_deref(),
            data,
            &mut stack,
            &mut visited,
        );
        if matches_filter_doctree(&node, filter_lower.as_deref()) {
            roots.push(node);
        }
    } else {
        // No single root_doc found: promote docs that aren't included by any other doc.
        let mut child_set = HashSet::new();
        for children in data.toctree_includes.values() {
            child_set.extend(children.iter().cloned());
        }
        if request.include_hidden {
            for children in data.hidden_toctree_includes.values() {
                child_set.extend(children.iter().cloned());
            }
        }
        let top_docs: Vec<String> = data
            .all_docs
            .iter()
            .filter(|doc| !child_set.contains(*doc))
            .cloned()
            .collect();
        let seed_docs = if top_docs.is_empty() {
            data.all_docs.iter().cloned().collect::<Vec<_>>()
        } else {
            top_docs
        };
        for docname in seed_docs {
            if visited.contains(&docname) {
                continue;
            }
            let mut stack = HashSet::new();
            let node = build_doctree_node(
                &docname,
                false,
                0,
                request,
                resolved.doctreedir.as_deref(),
                data,
                &mut stack,
                &mut visited,
            );
            if matches_filter_doctree(&node, filter_lower.as_deref()) {
                roots.push(node);
            }
        }
    }

    // Collect orphan .doctree files / unlinked docs not reached from roots.
    let mut orphans = Vec::new();
    for docname in &data.all_docs {
        if visited.contains(docname) {
            continue;
        }
        let mut stack = HashSet::new();
        let node = build_doctree_node(
            docname,
            false,
            0,
            request,
            resolved.doctreedir.as_deref(),
            data,
            &mut stack,
            &mut visited,
        );
        if matches_filter_doctree(&node, filter_lower.as_deref()) {
            orphans.push(node);
        }
    }

    DoctreeOutline {
        doctreedir: resolved
            .doctreedir
            .as_ref()
            .map(|p| normalize_display_path(p)),
        srcdir: resolved.srcdir.as_ref().map(|p| normalize_display_path(p)),
        root_doc: data.root_doc.clone(),
        total_doctree_files: data.disk_doctrees.len(),
        roots,
        orphans,
    }
}

fn absorb_persisted(persisted: &EnvPersisted, data: &mut DoctreeGraphData) {
    for docname in persisted.all_docs.keys() {
        data.all_docs.insert(docname.clone());
    }
    for (docname, title) in &persisted.titles {
        data.titles.insert(docname.clone(), title.clone());
    }
    for (docname, children) in &persisted.toctree_includes {
        data.toctree_includes.insert(docname.clone(), children.clone());
    }
    for (docname, children) in &persisted.hidden_toctree_includes {
        data.hidden_toctree_includes
            .insert(docname.clone(), children.clone());
    }
}

fn enrich_from_srcdir(
    srcdir: &Path,
    doctreedir: Option<&Path>,
    config: Option<&SphinxConfig>,
    data: &mut DoctreeGraphData,
) {
    let cfg = config.cloned().unwrap_or_else(SphinxConfig::new_defaults);
    let tmp_doctrees = doctreedir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| srcdir.join("_build/doctrees"));
    let mut env = BuildEnvironment::new(
        cfg,
        crate::environment::EnvProject::new(srcdir, &[(".rst", "restructuredtext")]),
        srcdir,
        tmp_doctrees,
    );
    if env.find_files().is_err() {
        return;
    }
    let discovered: Vec<(String, String)> = env
        .project
        .docname_to_path
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let unbuilt_mode = data.disk_doctrees.is_empty() && data.toctree_includes.is_empty();
    for (docname, rel) in discovered {
        let abs = srcdir.join(&rel);
        data.doc_sources
            .entry(docname.clone())
            .or_insert_with(|| normalize_display_path(&abs));
        if unbuilt_mode {
            data.all_docs.insert(docname.clone());
            if let Ok(source) = fs::read_to_string(&abs) {
                let visible: Vec<String> =
                    scan_toctree_entries_with_visibility(&source, true, false)
                        .into_iter()
                        .map(|(entry, _)| entry)
                        .collect();
                let hidden: Vec<String> =
                    scan_toctree_entries_with_visibility(&source, true, true)
                        .into_iter()
                        .map(|(entry, _)| entry)
                        .collect();
                if !visible.is_empty() {
                    data.toctree_includes.entry(docname.clone()).or_insert(visible);
                }
                if !hidden.is_empty() {
                    data.hidden_toctree_includes
                        .entry(docname.clone())
                        .or_insert(hidden);
                }
                if let std::collections::hash_map::Entry::Vacant(entry) = data.titles.entry(docname)
                {
                    let tree = docutilsrs::parse_rst_for_sphinx(
                        &source,
                        entry.key(),
                        docutilsrs::TitlePromotion::Preserve,
                        false,
                    );
                    if let Some(title) = extract_title_from_doctree(&tree) {
                        entry.insert(title);
                    }
                }
            }
        }
    }
}

fn collect_disk_doctrees(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, (PathBuf, u64)>,
) -> Result<(), OutlineError> {
    let entries = fs::read_dir(dir).map_err(|e| OutlineError::Io {
        path: dir.display().to_string(),
        message: e.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|e| OutlineError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        let path = entry.path();
        if path.is_dir() {
            collect_disk_doctrees(root, &path, out)?;
        } else if path.extension().is_some_and(|e| e == "doctree") {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let docname = rel
                .to_string_lossy()
                .replace('\\', "/")
                .strip_suffix(".doctree")
                .unwrap_or_default()
                .to_string();
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if !docname.is_empty() {
                out.insert(docname, (path, size));
            }
        }
    }
    Ok(())
}

fn extract_title_from_doctree(tree: &Doctree) -> Option<String> {
    for id in 0..tree.nodes_len() {
        if matches!(tree.node(id).kind, NodeKind::Title) {
            let mut text = String::new();
            collect_node_text(tree, id, &mut text);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn collect_node_text(tree: &Doctree, id: usize, out: &mut String) {
    if let NodeKind::Text(t) = &tree.node(id).kind {
        out.push_str(t);
    }
    for child in &tree.node(id).children {
        collect_node_text(tree, *child, out);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_doctree_node(
    docname: &str,
    hidden: bool,
    depth: usize,
    request: &OutlineRequest,
    doctreedir: Option<&Path>,
    data: &DoctreeGraphData,
    stack: &mut HashSet<String>,
    visited: &mut HashSet<String>,
) -> DoctreeNode {
    let title = data
        .titles
        .get(docname)
        .cloned()
        .unwrap_or_else(|| docname.to_string());
    let (doctree_path, exists, size_bytes) = if let Some((path, size)) = data.disk_doctrees.get(docname)
    {
        (normalize_display_path(path), true, Some(*size))
    } else if let Some(dir) = doctreedir {
        let mut p = dir.to_path_buf();
        for comp in docname.split('/') {
            p.push(comp);
        }
        p.set_extension("doctree");
        (normalize_display_path(&p), false, None)
    } else {
        (format!("{docname}.doctree"), false, None)
    };
    let source_path = data.doc_sources.get(docname).cloned();

    if !stack.insert(docname.to_string()) {
        return DoctreeNode {
            docname: docname.to_string(),
            title,
            doctree_path,
            exists,
            size_bytes,
            source_path,
            hidden,
            cycle: true,
            missing: !exists && !data.all_docs.contains(docname),
            children: Vec::new(),
        };
    }
    visited.insert(docname.to_string());

    let mut children = Vec::new();
    let within_depth = request.max_depth.is_none_or(|max| depth < max);
    if within_depth {
        if let Some(vis) = data.toctree_includes.get(docname) {
            for child_doc in vis {
                children.push(build_doctree_node(
                    child_doc,
                    false,
                    depth + 1,
                    request,
                    doctreedir,
                    data,
                    stack,
                    visited,
                ));
            }
        }
        if request.include_hidden
            && let Some(hid) = data.hidden_toctree_includes.get(docname)
        {
            for child_doc in hid {
                children.push(build_doctree_node(
                    child_doc,
                    true,
                    depth + 1,
                    request,
                    doctreedir,
                    data,
                    stack,
                    visited,
                ));
            }
        }
    }

    stack.remove(docname);
    let missing = !exists && !data.all_docs.contains(docname);
    DoctreeNode {
        docname: docname.to_string(),
        title,
        doctree_path,
        exists,
        size_bytes,
        source_path,
        hidden,
        cycle: false,
        missing,
        children,
    }
}

fn matches_filter_doctree(node: &DoctreeNode, needle_lower: Option<&str>) -> bool {
    let Some(needle) = needle_lower else {
        return true;
    };
    node.docname.to_ascii_lowercase().contains(needle)
        || node.doctree_path.to_ascii_lowercase().contains(needle)
        || node.title.to_ascii_lowercase().contains(needle)
        || node
            .children
            .iter()
            .any(|child| matches_filter_doctree(child, Some(needle)))
}

// ── 2. Autodoc / Apidoc Source Graph Outline ──────────────────────────────────

fn build_autodoc_outline(
    request: &OutlineRequest,
    resolved: &ResolvedPaths,
    live_env: Option<&BuildEnvironment>,
    workspace: &WorkspaceDiscovery,
    cache: &mut SourceCache,
) -> Result<AutodocOutline, OutlineError> {
    let mut directives = Vec::new();
    if let Some(srcdir) = resolved.srcdir.as_ref()
        && srcdir.is_dir()
    {
        collect_autodoc_directives(srcdir, live_env, &mut directives)?;
    }

    let root = &resolved.source_root;
    let languages = workspace.languages(request.language);
    let mut roots = Vec::new();

    for lang in languages {
        match lang {
            SourceLanguage::Python => {
                roots.extend(collect_python_autodoc_nodes(root, request, workspace, cache)?);
            }
            SourceLanguage::Lean => {
                roots.extend(collect_lean_autodoc_nodes(root, request, workspace, cache)?);
            }
            SourceLanguage::Rust => {
                roots.extend(collect_rust_autodoc_nodes(root, request, workspace, cache)?);
            }
        }
    }

    if let Some(max) = request.max_depth {
        for node in &mut roots {
            truncate_autodoc_depth(node, 0, max);
        }
    }
    if let Some(filter) = request.filter.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        roots.retain_mut(|node| filter_autodoc_node(node, &filter.to_ascii_lowercase()));
    }

    Ok(AutodocOutline {
        source_root: normalize_display_path(root),
        directives,
        roots,
    })
}

fn collect_autodoc_directives(
    srcdir: &Path,
    live_env: Option<&BuildEnvironment>,
    out: &mut Vec<AutodocDirectiveRef>,
) -> Result<(), OutlineError> {
    let mut doc_files = Vec::new();
    if let Some(env) = live_env {
        for (docname, rel) in &env.project.docname_to_path {
            doc_files.push((docname.clone(), env.srcdir.join(rel)));
        }
    } else {
        collect_doc_files_for_directives(srcdir, srcdir, &mut doc_files)?;
    }
    doc_files.sort_by(|a, b| a.0.cmp(&b.0));

    const DIRECTIVES: &[&str] = &[
        "automodule",
        "autoclass",
        "autofunction",
        "automethod",
        "autodata",
        "autoattribute",
        "autoexception",
        "rust:module",
        "lean:module",
    ];

    for (docname, path) in doc_files {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let display = normalize_display_path(&path);
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim_start();
            let Some(rest) = trimmed.strip_prefix("..") else {
                continue;
            };
            let rest = rest.trim_start();
            let Some((name, args)) = rest.split_once("::") else {
                continue;
            };
            let name = name.trim();
            if DIRECTIVES.contains(&name) {
                out.push(AutodocDirectiveRef {
                    docname: docname.clone(),
                    source_file: display.clone(),
                    line: idx + 1,
                    directive: name.to_string(),
                    target: args.trim().to_string(),
                });
            }
        }
    }
    Ok(())
}

fn collect_doc_files_for_directives(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), OutlineError> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name.starts_with('.') || name == "_build" || name == "target" {
                continue;
            }
            collect_doc_files_for_directives(root, &path, out)?;
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e, "rst" | "md" | "txt"))
        {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let docname = rel
                .with_extension("")
                .to_string_lossy()
                .replace('\\', "/");
            out.push((docname, path));
        }
    }
    Ok(())
}

fn collect_python_autodoc_nodes(
    root: &Path,
    request: &OutlineRequest,
    workspace: &WorkspaceDiscovery,
    cache: &mut SourceCache,
) -> Result<Vec<AutodocNode>, OutlineError> {
    let mut files: Vec<(String, PathBuf)> = Vec::with_capacity(workspace.py_files.len());
    for path in &workspace.py_files {
        let mod_name = if root.is_file() {
            root.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("module")
                .to_string()
        } else {
            let rel_dir = path
                .parent()
                .and_then(|p| p.strip_prefix(root).ok())
                .unwrap_or(Path::new(""));
            let pkg_prefix = rel_dir
                .components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect::<Vec<_>>()
                .join(".");
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("module");
            if stem == "__init__" {
                if pkg_prefix.is_empty() {
                    root.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("package")
                        .to_string()
                } else {
                    pkg_prefix
                }
            } else if pkg_prefix.is_empty() {
                stem.to_string()
            } else {
                format!("{pkg_prefix}.{stem}")
            }
        };
        files.push((mod_name, path.clone()));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut modules = Vec::with_capacity(files.len());
    for (mod_name, path) in files {
        let Some(src) = cache.read_text(&path) else {
            continue;
        };
        let display = normalize_display_path(&path);
        let children = python_autodoc_children(&mod_name, &display, src, request.include_private);
        modules.push(AutodocNode {
            name: mod_name.rsplit('.').next().unwrap_or(&mod_name).to_string(),
            qualified_name: mod_name,
            kind: "py:module".to_string(),
            file: display,
            line: 1,
            col: 1,
            detail: None,
            children,
        });
    }
    Ok(modules)
}

fn python_autodoc_children(
    module_name: &str,
    file_display: &str,
    source: &str,
    include_private: bool,
) -> Vec<AutodocNode> {
    let Ok(parsed) = parse_module(source) else {
        return Vec::new();
    };
    let line_index = ByteLineCol::new(source);
    let mut out = Vec::new();
    for stmt in parsed.suite() {
        match stmt {
            Stmt::ClassDef(cls) => {
                if !include_private && cls.name.as_str().starts_with('_') {
                    continue;
                }
                out.push(python_class_to_autodoc(
                    module_name,
                    file_display,
                    cls,
                    &line_index,
                    include_private,
                ));
            }
            Stmt::FunctionDef(func) => {
                if !include_private && func.name.as_str().starts_with('_') {
                    continue;
                }
                out.push(python_func_to_autodoc(
                    module_name,
                    "py:function",
                    file_display,
                    func,
                    &line_index,
                ));
            }
            _ => {}
        }
    }
    out
}

fn python_class_to_autodoc(
    prefix: &str,
    file_display: &str,
    cls: &StmtClassDef,
    index: &ByteLineCol<'_>,
    include_private: bool,
) -> AutodocNode {
    let name = cls.name.as_str().to_string();
    let qual = format!("{prefix}.{name}");
    let (line, col) = index.line_col(cls.range().start().to_usize());
    let bases = cls
        .arguments
        .as_ref()
        .map(|args| {
            args.args
                .iter()
                .map(crate::autodoc::render_expr)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|s| !s.is_empty());
    let mut children = Vec::new();
    for stmt in &cls.body {
        match stmt {
            Stmt::FunctionDef(func) => {
                let fn_name = func.name.as_str();
                if !include_private && fn_name.starts_with('_') && !(fn_name.starts_with("__") && fn_name.ends_with("__")) {
                    continue;
                }
                children.push(python_func_to_autodoc(
                    &qual,
                    "py:method",
                    file_display,
                    func,
                    index,
                ));
            }
            Stmt::ClassDef(nested) => {
                if include_private || !nested.name.as_str().starts_with('_') {
                    children.push(python_class_to_autodoc(
                        &qual,
                        file_display,
                        nested,
                        index,
                        include_private,
                    ));
                }
            }
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    if let Expr::Name(n) = target {
                        let attr_name = n.id.as_str();
                        if !include_private && attr_name.starts_with('_') {
                            continue;
                        }
                        let (aline, acol) = index.line_col(assign.range().start().to_usize());
                        children.push(AutodocNode {
                            name: attr_name.to_string(),
                            qualified_name: format!("{qual}.{attr_name}"),
                            kind: "py:attribute".to_string(),
                            file: file_display.to_string(),
                            line: aline,
                            col: acol,
                            detail: None,
                            children: Vec::new(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    AutodocNode {
        name,
        qualified_name: qual,
        kind: "py:class".to_string(),
        file: file_display.to_string(),
        line,
        col,
        detail: bases.map(|b| format!("bases: {b}")),
        children,
    }
}

fn python_func_to_autodoc(
    prefix: &str,
    kind: &str,
    file_display: &str,
    func: &StmtFunctionDef,
    index: &ByteLineCol<'_>,
) -> AutodocNode {
    let name = func.name.as_str().to_string();
    let qual = format!("{prefix}.{name}");
    let (line, col) = index.line_col(func.range().start().to_usize());
    let sig = crate::autodoc::format_signature_with_hints(
        &func.parameters,
        crate::autodoc::TypeHints::Signature,
    );
    let prefix_kw = if func.is_async { "async def" } else { "def" };
    AutodocNode {
        name: name.clone(),
        qualified_name: qual,
        kind: kind.to_string(),
        file: file_display.to_string(),
        line,
        col,
        detail: Some(format!("{prefix_kw} {name}({sig})")),
        children: Vec::new(),
    }
}

fn collect_lean_autodoc_nodes(
    root: &Path,
    request: &OutlineRequest,
    workspace: &WorkspaceDiscovery,
    cache: &mut SourceCache,
) -> Result<Vec<AutodocNode>, OutlineError> {
    if let Some(lake) = discover_lake_manifest(root) {
        return Ok(collect_lean_lake_autodoc_nodes(&lake, request, cache));
    }

    if !workspace.lake_subprojects.is_empty() {
        let mut all = Vec::new();
        for sub in &workspace.lake_subprojects {
            if let Some(lake) = discover_lake_manifest(sub) {
                all.extend(collect_lean_lake_autodoc_nodes(&lake, request, cache));
            }
        }
        if !all.is_empty() {
            return Ok(all);
        }
    }

    let Some(snapshot) = cache.analyze_lean(root, request.include_private) else {
        return Ok(Vec::new());
    };

    let mut by_file: BTreeMap<String, Vec<&SourceDeclaration>> = BTreeMap::new();
    for decl in &snapshot.declarations {
        by_file
            .entry(decl.source.path.clone())
            .or_default()
            .push(decl);
    }

    let mut module_nodes = Vec::new();
    for (file_path, decls) in by_file {
        let mod_name = lean_module_name_for_path(root, Path::new(&file_path));
        let children = nest_source_declarations(&decls, ".", "lean");
        module_nodes.push(AutodocNode {
            name: mod_name.rsplit('.').next().unwrap_or(&mod_name).to_string(),
            qualified_name: mod_name,
            kind: "lean:module".to_string(),
            file: file_path,
            line: 1,
            col: 1,
            detail: None,
            children,
        });
    }
    Ok(module_nodes)
}

fn collect_lean_lake_autodoc_nodes(
    lake: &crate::apidoc::generate::LakeManifest,
    request: &OutlineRequest,
    cache: &mut SourceCache,
) -> Vec<AutodocNode> {
    let Some(snapshot) = cache.analyze_lean(&lake.root_dir, request.include_private) else {
        return Vec::new();
    };

    let mut by_file: BTreeMap<String, Vec<&SourceDeclaration>> = BTreeMap::new();
    for decl in &snapshot.declarations {
        by_file
            .entry(decl.source.path.clone())
            .or_default()
            .push(decl);
    }
    let canonical_files: Vec<(String, PathBuf, Vec<&SourceDeclaration>)> = by_file
        .into_iter()
        .map(|(file_path, decls)| {
            let p = Path::new(&file_path);
            let canonical_p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            (file_path, canonical_p, decls)
        })
        .collect();

    let mut lib_nodes = Vec::with_capacity(lake.libraries.len());
    for lib in &lake.libraries {
        let mut lib_children = Vec::new();
        let src_dir_norm = lib
            .src_dir
            .canonicalize()
            .unwrap_or_else(|_| lib.src_dir.clone());
        for (file_path, canonical_p, decls) in &canonical_files {
            if !canonical_p.starts_with(&src_dir_norm) {
                continue;
            }
            let mod_name = lean_module_name_for_path(&src_dir_norm, canonical_p);
            if lib
                .roots
                .iter()
                .any(|r| mod_name == *r || mod_name.starts_with(&format!("{r}.")))
            {
                let children = nest_source_declarations(decls, ".", "lean");
                lib_children.push(AutodocNode {
                    name: mod_name.rsplit('.').next().unwrap_or(&mod_name).to_string(),
                    qualified_name: mod_name,
                    kind: "lean:module".to_string(),
                    file: file_path.clone(),
                    line: 1,
                    col: 1,
                    detail: None,
                    children,
                });
            }
        }
        lib_nodes.push(AutodocNode {
            name: lib.name.clone(),
            qualified_name: lib.name.clone(),
            kind: "lean:lake_lib".to_string(),
            file: normalize_display_path(&lib.src_dir),
            line: 1,
            col: 1,
            detail: Some(format!("roots: {}", lib.roots.join(", "))),
            children: lib_children,
        });
    }
    lib_nodes
}

fn lean_module_name_for_path(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let mut parts: Vec<String> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .map(str::to_string)
        .collect();
    if let Some(last) = parts.last_mut() {
        *last = last.strip_suffix(".lean").unwrap_or(last).to_string();
    }
    if parts.is_empty() {
        "Main".to_string()
    } else {
        parts.join(".")
    }
}

fn collect_rust_autodoc_nodes(
    root: &Path,
    request: &OutlineRequest,
    workspace: &WorkspaceDiscovery,
    cache: &mut SourceCache,
) -> Result<Vec<AutodocNode>, OutlineError> {
    if !workspace.has_root_cargo && !workspace.cargo_subprojects.is_empty() {
        let mut all = Vec::new();
        for sub in &workspace.cargo_subprojects {
            let sub_files: Vec<PathBuf> = workspace
                .rs_files
                .iter()
                .filter(|p| p.starts_with(sub))
                .cloned()
                .collect();
            all.extend(collect_rust_crate_nodes(sub, &sub_files, request, cache));
        }
        if !all.is_empty() {
            return Ok(all);
        }
    }

    Ok(collect_rust_crate_nodes(
        root,
        &workspace.rs_files,
        request,
        cache,
    ))
}

fn collect_rust_crate_nodes(
    root: &Path,
    rs_files: &[PathBuf],
    request: &OutlineRequest,
    cache: &mut SourceCache,
) -> Vec<AutodocNode> {
    let crate_name = root
        .join("Cargo.toml")
        .is_file()
        .then(|| fs::read_to_string(root.join("Cargo.toml")).ok())
        .flatten()
        .and_then(|text| toml::from_str::<toml::Value>(&text).ok())
        .and_then(|doc| {
            doc.get("package")
                .and_then(|p| p.get("name"))
                .and_then(toml::Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| {
            root.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("crate")
                .to_string()
        });

    let mut nodes = Vec::with_capacity(rs_files.len());
    for path in rs_files {
        let Some(raw_syms) = cache.rust_symbols(path) else {
            continue;
        };
        let display = normalize_display_path(path);
        let mod_name = rust_module_name_for_path(root, path, &crate_name);
        let children =
            lsp_values_to_autodoc(&mod_name, &display, raw_syms, request.include_private);
        nodes.push(AutodocNode {
            name: mod_name.rsplit("::").next().unwrap_or(&mod_name).to_string(),
            qualified_name: mod_name,
            kind: "rust:module".to_string(),
            file: display,
            line: 1,
            col: 1,
            detail: None,
            children,
        });
    }
    nodes
}

fn rust_module_name_for_path(root: &Path, path: &Path, crate_name: &str) -> String {
    let base = if root.join("src").is_dir() && path.starts_with(root.join("src")) {
        root.join("src")
    } else {
        root.to_path_buf()
    };
    let rel = path.strip_prefix(&base).unwrap_or(path);
    let mut parts: Vec<String> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .map(str::to_string)
        .collect();
    if let Some(last) = parts.pop() {
        let stem = last.strip_suffix(".rs").unwrap_or(&last);
        if stem == "lib" || stem == "main" {
            parts.clear();
        } else if stem != "mod" {
            parts.push(stem.to_string());
        }
    }
    if parts.is_empty() {
        crate_name.to_string()
    } else {
        format!("{crate_name}::{}", parts.join("::"))
    }
}

fn lsp_values_to_autodoc(
    prefix: &str,
    file: &str,
    items: &[Value],
    include_private: bool,
) -> Vec<AutodocNode> {
    let mut out = Vec::new();
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        let detail = item
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_string);
        if !include_private
            && let Some(d) = detail.as_deref()
            && !d.starts_with("pub")
            && item.get("kind").and_then(Value::as_u64) != Some(2)
            && !d.starts_with("impl")
        {
            continue;
        }
        let kind_num = item.get("kind").and_then(Value::as_u64).unwrap_or(0);
        let kind = match kind_num {
            2 => "rust:module",
            5 => "rust:impl",
            6 => "rust:method",
            10 => "rust:enum",
            11 => "rust:trait",
            12 => "rust:function",
            23 => "rust:struct",
            _ => "rust:symbol",
        };
        let line = item
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize
            + 1;
        let col = item
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize
            + 1;
        let qual = format!("{prefix}::{name}");
        let children = item
            .get("children")
            .and_then(Value::as_array)
            .map(|c| lsp_values_to_autodoc(&qual, file, c, include_private))
            .unwrap_or_default();
        out.push(AutodocNode {
            name,
            qualified_name: qual,
            kind: kind.to_string(),
            file: file.to_string(),
            line,
            col,
            detail,
            children,
        });
    }
    out
}

fn nest_source_declarations(
    declarations: &[&SourceDeclaration],
    separator: &str,
    domain_prefix: &str,
) -> Vec<AutodocNode> {
    fn insert(roots: &mut Vec<AutodocNode>, item: AutodocNode, separator: &str) {
        if let Some(parent) = roots.iter_mut().rev().find(|candidate| {
            item.qualified_name
                .strip_prefix(&candidate.qualified_name)
                .is_some_and(|rest| rest.starts_with(separator))
        }) {
            insert(&mut parent.children, item, separator);
        } else {
            roots.push(item);
        }
    }

    let mut roots = Vec::new();
    for decl in declarations {
        let node = AutodocNode {
            name: decl.short_name.clone(),
            qualified_name: decl.qualified_name.clone(),
            kind: format!("{domain_prefix}:{}", decl.kind.as_str()),
            file: decl.source.path.clone(),
            line: decl.source.start.line.max(1),
            col: decl.source.start.column + 1,
            detail: decl.signature.clone().or_else(|| decl.type_text.clone()),
            children: Vec::new(),
        };
        insert(&mut roots, node, separator);
    }
    roots
}

fn truncate_autodoc_depth(node: &mut AutodocNode, depth: usize, max_depth: usize) {
    if depth >= max_depth {
        node.children.clear();
        return;
    }
    for child in &mut node.children {
        truncate_autodoc_depth(child, depth + 1, max_depth);
    }
}

fn filter_autodoc_node(node: &mut AutodocNode, needle_lower: &str) -> bool {
    let self_match = node.name.to_ascii_lowercase().contains(needle_lower)
        || node.qualified_name.to_ascii_lowercase().contains(needle_lower)
        || node.file.to_ascii_lowercase().contains(needle_lower)
        || node.kind.to_ascii_lowercase().contains(needle_lower);
    if self_match {
        return true;
    }
    node.children
        .retain_mut(|child| filter_autodoc_node(child, needle_lower));
    !node.children.is_empty()
}

// ── 3. LSP Tree Outline ───────────────────────────────────────────────────────

fn build_lsp_outline(
    request: &OutlineRequest,
    resolved: &ResolvedPaths,
    live_env: Option<&BuildEnvironment>,
    workspace: &WorkspaceDiscovery,
    cache: &mut SourceCache,
) -> Result<LspOutline, OutlineError> {
    let root = &resolved.source_root;
    let languages = workspace.languages(request.language);

    // 1. Live external LSP server if configured via CLI or conf.py (with lsp-source-analysis).
    #[cfg(feature = "lsp-source-analysis")]
    if let Some(outline) = try_live_lsp_outline(request, resolved, &languages)? {
        return Ok(outline);
    }
    #[cfg(not(feature = "lsp-source-analysis"))]
    if request.lsp_server.is_some() || request.lsp_sandbox == SourceSandboxMode::ProtectedLsp {
        return Err(OutlineError::Message(
            "live --lsp-server / protected-lsp requires the optional `lsp-source-analysis` and `source-sandbox` features"
                .to_string(),
        ));
    }

    // 2. Embedded LSP trees reusing the single-pass workspace file discovery and source cache.
    let mut files = Vec::new();
    let mut backend = "embedded-lsp".to_string();

    for lang in languages {
        let lang_files: &[PathBuf] = match lang {
            SourceLanguage::Python => &workspace.py_files,
            SourceLanguage::Rust => &workspace.rs_files,
            SourceLanguage::Lean => &workspace.lean_files,
        };
        let sep = match lang {
            SourceLanguage::Rust => "::",
            _ => ".",
        };
        for path in lang_files {
            let display = normalize_display_path(path);
            let raw_syms = match lang {
                SourceLanguage::Python => {
                    let Some(source) = cache.read_text(path) else {
                        continue;
                    };
                    python_document_symbols(source)
                }
                SourceLanguage::Rust => {
                    let Some(syms) = cache.rust_symbols(path) else {
                        continue;
                    };
                    syms.to_vec()
                }
                SourceLanguage::Lean => {
                    let Some(source) = cache.read_text(path) else {
                        continue;
                    };
                    lean_document_symbols(source)
                }
            };
            let mut symbols = lsp_values_to_symbol_nodes(&display, "", sep, &raw_syms);
            apply_lsp_limits(&mut symbols, request);
            if !symbols.is_empty() || request.filter.is_none() {
                files.push(LspFileTree {
                    file: display,
                    language: lang,
                    server_identity: Some(format!("sphinxdocrs-embedded-{lang}-lsp")),
                    symbols,
                });
            }
        }
    }

    // 3. Fallback from live_env or preloaded `environment.json` snapshots
    //    when no raw files were scanned (e.g. doctreedir-only inspection).
    if files.is_empty() {
        let persisted_snapshots: Vec<crate::source_analysis::AnalysisSnapshot> =
            if let Some(env) = live_env {
                env.source_snapshots.values().cloned().collect()
            } else if let Some(persisted) = resolved.persisted_env.as_ref() {
                persisted.source_snapshots.values().cloned().collect()
            } else {
                Vec::new()
            };

        if !persisted_snapshots.is_empty() {
            backend = "persisted-snapshot".to_string();
            for snap in persisted_snapshots {
                let sep = match snap.language {
                    SourceLanguage::Rust => "::",
                    _ => ".",
                };
                let mut by_file: BTreeMap<String, Vec<SourceDeclaration>> = BTreeMap::new();
                for decl in snap.declarations {
                    by_file
                        .entry(decl.source.path.clone())
                        .or_default()
                        .push(decl);
                }
                for (file, decls) in by_file {
                    let raw = declarations_to_document_symbols(&decls, sep);
                    let mut symbols = lsp_values_to_symbol_nodes(&file, "", sep, &raw);
                    apply_lsp_limits(&mut symbols, request);
                    if !symbols.is_empty() || request.filter.is_none() {
                        files.push(LspFileTree {
                            file,
                            language: snap.language,
                            server_identity: Some(snap.backend.clone()),
                            symbols,
                        });
                    }
                }
            }
        }
    }

    Ok(LspOutline {
        source_root: normalize_display_path(root),
        backend,
        files,
    })
}

#[cfg(feature = "lsp-source-analysis")]
fn try_live_lsp_outline(
    request: &OutlineRequest,
    resolved: &ResolvedPaths,
    languages: &[SourceLanguage],
) -> Result<Option<LspOutline>, OutlineError> {
    use crate::source_docs::config::SourceDocsSettings;
    use crate::source_docs::lsp_backend::{LspServerConfig, LspSnapshotProvider};

    let mut files = Vec::new();
    let mut used_live = false;

    for &lang in languages {
        let provider_opt = if let Some(cmd) = request.lsp_server.as_ref().filter(|c| !c.is_empty())
        {
            let workspace_root = resolved
                .source_root
                .canonicalize()
                .unwrap_or_else(|_| resolved.source_root.clone());
            let mut settings = SourceDocsSettings::default();
            settings.lsp_servers.insert(lang.to_string(), cmd.clone());
            settings.lsp_sandbox = request.lsp_sandbox;
            settings.lsp_sandbox_engine = request.lsp_sandbox_engine;
            settings.lsp_mxc_config.containment = request.lsp_sandbox_containment;
            settings.lsp_timeout_ms = request.lsp_timeout_ms;
            settings.lsp_read_only_roots = request.lsp_read_only_roots.clone();
            for (k, v) in &request.lsp_sandbox_environment {
                settings.lsp_sandbox_environment.insert(k.clone(), v.clone());
            }
            match LspSnapshotProvider::from_settings(&settings, lang, &workspace_root) {
                Ok(p) => Some(p),
                Err(_) if request.lsp_sandbox == SourceSandboxMode::TrustedLocal => {
                    Some(LspSnapshotProvider::new_trusted_local(LspServerConfig {
                        command: cmd.clone(),
                        workspace_root,
                        language: lang,
                        request_timeout: std::time::Duration::from_millis(
                            request.lsp_timeout_ms,
                        ),
                        allow_fallback: true,
                        environment: Vec::new(),
                        server_environment: Vec::new(),
                        max_message_bytes: 8 * 1024 * 1024,
                    }))
                }
                Err(_) if request.lsp_sandbox == SourceSandboxMode::Off => None,
                Err(err) => {
                    return Err(OutlineError::Message(format!("LSP sandbox setup failed: {err}")));
                }
            }
        } else if let Some(cfg) = resolved.sphinx_config.as_ref()
            && let Ok(settings) = SourceDocsSettings::from_sphinx_config(cfg)
            && settings.lsp_servers.contains_key(&lang.to_string())
            && settings.effective_lsp_sandbox_mode() != SourceSandboxMode::Off
        {
            LspSnapshotProvider::from_settings(&settings, lang, &resolved.source_root).ok()
        } else {
            None
        };

        let Some(provider) = provider_opt else {
            continue;
        };
        let req = SourceAnalysisRequest::new(&resolved.source_root);
        let trees = match provider.document_symbol_trees(&req) {
            Ok(trees) => trees,
            Err(err) => {
                if request.lsp_server.is_some() {
                    return Err(OutlineError::Message(format!("LSP server failed: {err}")));
                }
                continue;
            }
        };
        used_live = true;
        let sep = match lang {
            SourceLanguage::Rust => "::",
            _ => ".",
        };
        for tree in trees {
            let display = normalize_display_path(&tree.path);
            let mut symbols = lsp_values_to_symbol_nodes(&display, "", sep, &tree.symbols);
            apply_lsp_limits(&mut symbols, request);
            files.push(LspFileTree {
                file: display,
                language: lang,
                server_identity: tree.server_identity,
                symbols,
            });
        }
    }

    if used_live {
        Ok(Some(LspOutline {
            source_root: normalize_display_path(&resolved.source_root),
            backend: "lsp".to_string(),
            files,
        }))
    } else {
        Ok(None)
    }
}

fn lsp_values_to_symbol_nodes(
    file: &str,
    prefix: &str,
    sep: &str,
    items: &[Value],
) -> Vec<LspSymbolNode> {
    let mut out = Vec::new();
    for item in items {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let lsp_kind = item.get("kind").and_then(Value::as_u64).unwrap_or(0);
        let kind_name = lsp_symbol_kind_name(lsp_kind).to_string();
        let detail = item
            .get("detail")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let line = item
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize
            + 1;
        let col = item
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize
            + 1;
        let end_line = item
            .get("range")
            .and_then(|r| r.get("end"))
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .unwrap_or((line.saturating_sub(1)) as u64) as usize
            + 1;
        let end_col = item
            .get("range")
            .and_then(|r| r.get("end"))
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .unwrap_or((col.saturating_sub(1)) as u64) as usize
            + 1;
        let is_test = item
            .get("isTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let qualified_name = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}{sep}{name}")
        };
        let children = item
            .get("children")
            .and_then(Value::as_array)
            .map(|c| lsp_values_to_symbol_nodes(file, &qualified_name, sep, c))
            .unwrap_or_default();
        out.push(LspSymbolNode {
            name: name.to_string(),
            qualified_name,
            kind_name,
            lsp_kind,
            detail,
            file: file.to_string(),
            line,
            col,
            end_line,
            end_col,
            is_test,
            children,
        });
    }
    out
}

fn apply_lsp_limits(symbols: &mut Vec<LspSymbolNode>, request: &OutlineRequest) {
    if let Some(max) = request.max_depth {
        for sym in symbols.iter_mut() {
            truncate_lsp_depth(sym, 0, max);
        }
    }
    if let Some(filter) = request.filter.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let needle = filter.to_ascii_lowercase();
        symbols.retain_mut(|sym| filter_lsp_node(sym, &needle));
    }
}

fn truncate_lsp_depth(node: &mut LspSymbolNode, depth: usize, max_depth: usize) {
    if depth >= max_depth {
        node.children.clear();
        return;
    }
    for child in &mut node.children {
        truncate_lsp_depth(child, depth + 1, max_depth);
    }
}

fn filter_lsp_node(node: &mut LspSymbolNode, needle_lower: &str) -> bool {
    let self_match = node.name.to_ascii_lowercase().contains(needle_lower)
        || node.qualified_name.to_ascii_lowercase().contains(needle_lower)
        || node.file.to_ascii_lowercase().contains(needle_lower)
        || node.kind_name.to_ascii_lowercase().contains(needle_lower);
    if self_match {
        return true;
    }
    node.children
        .retain_mut(|child| filter_lsp_node(child, needle_lower));
    !node.children.is_empty()
}

pub fn lsp_symbol_kind_name(kind: u64) -> &'static str {
    match kind {
        1 => "File",
        2 => "Module",
        3 => "Namespace",
        4 => "Package",
        5 => "Class",
        6 => "Method",
        7 => "Property",
        8 => "Field",
        9 => "Constructor",
        10 => "Enum",
        11 => "Interface",
        12 => "Function",
        13 => "Variable",
        14 => "Constant",
        15 => "String",
        16 => "Number",
        17 => "Boolean",
        18 => "Array",
        19 => "Object",
        20 => "Key",
        21 => "Null",
        22 => "EnumMember",
        23 => "Struct",
        24 => "Event",
        25 => "Operator",
        26 => "TypeParameter",
        _ => "Symbol",
    }
}

// ── 4. Formatting & Disk Persistence ──────────────────────────────────────────

pub fn format_outline(
    report: &OutlineReport,
    format: OutlineFormat,
) -> Result<String, OutlineError> {
    match format {
        OutlineFormat::Tree => Ok(format_tree(report)),
        OutlineFormat::Grep => Ok(format_grep(report)),
        OutlineFormat::Json => serde_json::to_string_pretty(report)
            .map(|s| format!("{s}\n"))
            .map_err(|e| OutlineError::Message(format!("JSON serialization error: {e}"))),
        OutlineFormat::Yaml => serde_yaml::to_string(report)
            .map(|mut s| {
                if !s.ends_with('\n') {
                    s.push('\n');
                }
                s
            })
            .map_err(|e| OutlineError::Message(format!("YAML serialization error: {e}"))),
        OutlineFormat::Markdown => Ok(format_markdown(report)),
        OutlineFormat::Rst => Ok(format_rst(report)),
    }
}

pub fn write_outline_report(
    report: &OutlineReport,
    format: OutlineFormat,
    path: &Path,
) -> Result<(), OutlineError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| OutlineError::Io {
            path: parent.display().to_string(),
            message: e.to_string(),
        })?;
    }
    let body = format_outline(report, format)?;
    fs::write(path, body).map_err(|e| OutlineError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })
}

pub fn render_directive_rst(
    report: &OutlineReport,
    format: OutlineFormat,
) -> Result<String, OutlineError> {
    match format {
        OutlineFormat::Rst => Ok(format_rst(report)),
        OutlineFormat::Json => {
            let body = format_outline(report, OutlineFormat::Json)?;
            Ok(code_block_rst("json", &body))
        }
        OutlineFormat::Yaml => {
            let body = format_outline(report, OutlineFormat::Yaml)?;
            Ok(code_block_rst("yaml", &body))
        }
        OutlineFormat::Markdown => {
            let body = format_outline(report, OutlineFormat::Markdown)?;
            Ok(code_block_rst("markdown", &body))
        }
        OutlineFormat::Grep => {
            let body = format_outline(report, OutlineFormat::Grep)?;
            Ok(code_block_rst("text", &body))
        }
        OutlineFormat::Tree => {
            let body = format_outline(report, OutlineFormat::Tree)?;
            Ok(code_block_rst("text", &body))
        }
    }
}

fn code_block_rst(lang: &str, body: &str) -> String {
    let mut out = format!(".. code-block:: {lang}\n\n");
    for line in body.lines() {
        if line.is_empty() {
            out.push('\n');
        } else {
            out.push_str("   ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push('\n');
    out
}

fn format_tree(report: &OutlineReport) -> String {
    let mut out = String::new();
    if let Some(dt) = &report.doctrees {
        out.push_str(&format!(
            "=== Doctree Graph Outline (doctrees: {}, files: {}) ===\n",
            dt.doctreedir.as_deref().unwrap_or("<none>"),
            dt.total_doctree_files
        ));
        if dt.roots.is_empty() && dt.orphans.is_empty() {
            out.push_str("(no doctrees found)\n");
        }
        for (idx, root) in dt.roots.iter().enumerate() {
            let last = idx + 1 == dt.roots.len() && dt.orphans.is_empty();
            render_doctree_node_tree(root, "", true, last, &mut out);
        }
        if !dt.orphans.is_empty() {
            out.push_str("Orphan doctrees:\n");
            for (idx, orphan) in dt.orphans.iter().enumerate() {
                let last = idx + 1 == dt.orphans.len();
                render_doctree_node_tree(orphan, "", false, last, &mut out);
            }
        }
        out.push('\n');
    }

    if let Some(ad) = &report.autodoc {
        out.push_str(&format!(
            "=== Autodoc / Apidoc Source Graph Outline (root: {}) ===\n",
            ad.source_root
        ));
        if !ad.directives.is_empty() {
            out.push_str("Directives:\n");
            for d in &ad.directives {
                out.push_str(&format!(
                    "  .. {}:: {} ({}:{})\n",
                    d.directive, d.target, d.source_file, d.line
                ));
            }
        }
        if ad.roots.is_empty() {
            out.push_str("(no autodoc/apidoc symbols found)\n");
        } else {
            for (idx, root) in ad.roots.iter().enumerate() {
                let last = idx + 1 == ad.roots.len();
                render_autodoc_node_tree(root, "", true, last, &mut out);
            }
        }
        out.push('\n');
    }

    if let Some(lsp) = &report.lsp {
        out.push_str(&format!(
            "=== LSP Symbol Tree (root: {}, backend: {}) ===\n",
            lsp.source_root, lsp.backend
        ));
        if lsp.files.is_empty() {
            out.push_str("(no LSP symbols found)\n");
        } else {
            for (fidx, file) in lsp.files.iter().enumerate() {
                let branch = if fidx + 1 == lsp.files.len() { "└── " } else { "├── " };
                let child_prefix = if fidx + 1 == lsp.files.len() { "    " } else { "│   " };
                let server = file
                    .server_identity
                    .as_deref()
                    .map(|s| format!(" [{s}]"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "{branch}{} ({}){server}\n",
                    file.file, file.language
                ));
                for (sidx, sym) in file.symbols.iter().enumerate() {
                    let last = sidx + 1 == file.symbols.len();
                    render_lsp_symbol_tree(sym, child_prefix, last, &mut out);
                }
            }
        }
        out.push('\n');
    }

    out
}

fn render_doctree_node_tree(
    node: &DoctreeNode,
    prefix: &str,
    is_root: bool,
    is_last: bool,
    out: &mut String,
) {
    let connector = if is_root {
        ""
    } else if is_last {
        "└── "
    } else {
        "├── "
    };
    let mut tags = Vec::new();
    if node.hidden {
        tags.push("hidden");
    }
    if node.cycle {
        tags.push("cycle");
    }
    if node.missing {
        tags.push("missing");
    } else if !node.exists {
        tags.push("unbuilt");
    }
    let size = node
        .size_bytes
        .map(|b| format!(" ({b} B)"))
        .unwrap_or_default();
    let tag_str = if tags.is_empty() {
        String::new()
    } else {
        format!(" [{}]", tags.join(", "))
    };
    out.push_str(&format!(
        "{prefix}{connector}{} [{}] -> {}{size}{tag_str}\n",
        node.docname, node.title, node.doctree_path
    ));

    let next_prefix = if is_root {
        prefix.to_string()
    } else if is_last {
        format!("{prefix}    ")
    } else {
        format!("{prefix}│   ")
    };
    for (idx, child) in node.children.iter().enumerate() {
        let last = idx + 1 == node.children.len();
        render_doctree_node_tree(child, &next_prefix, false, last, out);
    }
}

fn single_line_detail(raw: &str) -> String {
    let first_line = raw.lines().next().unwrap_or("").trim();
    let mut collapsed = String::with_capacity(first_line.len().min(120));
    let mut prev_space = false;
    let mut char_count = 0usize;
    for ch in first_line.chars() {
        let is_ws = ch.is_whitespace();
        if is_ws {
            if !prev_space && !collapsed.is_empty() {
                if char_count >= 117 {
                    collapsed.push_str("...");
                    return collapsed;
                }
                collapsed.push(' ');
                char_count += 1;
            }
            prev_space = true;
        } else {
            if char_count >= 120 {
                // Trim back to 117 chars before appending ellipsis.
                let truncated: String = collapsed.chars().take(117).collect();
                return format!("{truncated}...");
            }
            collapsed.push(ch);
            char_count += 1;
            prev_space = false;
        }
    }
    collapsed
}

fn render_autodoc_node_tree(
    node: &AutodocNode,
    prefix: &str,
    is_root: bool,
    is_last: bool,
    out: &mut String,
) {
    let connector = if is_root {
        ""
    } else if is_last {
        "└── "
    } else {
        "├── "
    };
    let detail = node
        .detail
        .as_deref()
        .map(single_line_detail)
        .filter(|s| !s.is_empty())
        .map(|d| format!(" — {d}"))
        .unwrap_or_default();
    out.push_str(&format!(
        "{prefix}{connector}[{}] {} ({}:{}){detail}\n",
        node.kind, node.qualified_name, node.file, node.line
    ));
    let next_prefix = if is_root {
        prefix.to_string()
    } else if is_last {
        format!("{prefix}    ")
    } else {
        format!("{prefix}│   ")
    };
    for (idx, child) in node.children.iter().enumerate() {
        let last = idx + 1 == node.children.len();
        render_autodoc_node_tree(child, &next_prefix, false, last, out);
    }
}

fn render_lsp_symbol_tree(
    node: &LspSymbolNode,
    prefix: &str,
    is_last: bool,
    out: &mut String,
) {
    let connector = if is_last { "└── " } else { "├── " };
    let test_tag = if node.is_test { " [test]" } else { "" };
    let detail = node
        .detail
        .as_deref()
        .map(single_line_detail)
        .filter(|s| !s.is_empty())
        .map(|d| format!(" — {d}"))
        .unwrap_or_default();
    out.push_str(&format!(
        "{prefix}{connector}[{}] {} (L{}:{}-L{}:{}){test_tag}{detail}\n",
        node.kind_name, node.name, node.line, node.col, node.end_line, node.end_col
    ));
    let next_prefix = if is_last {
        format!("{prefix}    ")
    } else {
        format!("{prefix}│   ")
    };
    for (idx, child) in node.children.iter().enumerate() {
        let last = idx + 1 == node.children.len();
        render_lsp_symbol_tree(child, &next_prefix, last, out);
    }
}

fn format_grep(report: &OutlineReport) -> String {
    let mut out = String::new();
    if let Some(dt) = &report.doctrees {
        for root in &dt.roots {
            render_doctree_grep(root, None, &mut out);
        }
        for orphan in &dt.orphans {
            render_doctree_grep(orphan, Some("<orphan>"), &mut out);
        }
    }
    if let Some(ad) = &report.autodoc {
        for d in &ad.directives {
            out.push_str(&format!(
                "{}:{}:1:[autodoc:directive] .. {}:: {} (doc={})\n",
                d.source_file, d.line, d.directive, d.target, d.docname
            ));
        }
        for root in &ad.roots {
            render_autodoc_grep(root, None, &mut out);
        }
    }
    if let Some(lsp) = &report.lsp {
        for file in &lsp.files {
            for sym in &file.symbols {
                render_lsp_grep(sym, &mut out);
            }
        }
    }
    out
}

fn render_doctree_grep(node: &DoctreeNode, parent: Option<&str>, out: &mut String) {
    let parent_str = parent.unwrap_or("-");
    let child_names: Vec<&str> = node.children.iter().map(|c| c.docname.as_str()).collect();
    let status = if node.cycle {
        "cycle"
    } else if node.missing {
        "missing"
    } else if node.exists {
        "built"
    } else {
        "unbuilt"
    };
    out.push_str(&format!(
        "{}:1:1:[doctree:{}] {} title={:?} parent={} children=[{}]\n",
        node.doctree_path,
        status,
        node.docname,
        node.title,
        parent_str,
        child_names.join(",")
    ));
    for child in &node.children {
        render_doctree_grep(child, Some(&node.docname), out);
    }
}

fn render_autodoc_grep(node: &AutodocNode, parent: Option<&str>, out: &mut String) {
    let parent_str = parent.unwrap_or("-");
    let detail = node
        .detail
        .as_deref()
        .map(single_line_detail)
        .unwrap_or_default();
    out.push_str(&format!(
        "{}:{}:{}:[autodoc:{}] {} parent={} {}\n",
        node.file, node.line, node.col, node.kind, node.qualified_name, parent_str, detail
    ));
    for child in &node.children {
        render_autodoc_grep(child, Some(&node.qualified_name), out);
    }
}

fn render_lsp_grep(node: &LspSymbolNode, out: &mut String) {
    let test_flag = if node.is_test { " [test]" } else { "" };
    let detail = node
        .detail
        .as_deref()
        .map(single_line_detail)
        .unwrap_or_default();
    out.push_str(&format!(
        "{}:{}:{}:[lsp:{}] {}{} {}\n",
        node.file, node.line, node.col, node.kind_name, node.qualified_name, test_flag, detail
    ));
    for child in &node.children {
        render_lsp_grep(child, out);
    }
}

fn format_markdown(report: &OutlineReport) -> String {
    let mut out = String::from("# Sphinx Graph Outline\n\n");
    if let Some(dt) = &report.doctrees {
        out.push_str("## Doctree Filenames\n\n");
        out.push_str(&format!(
            "- Doctree dir: `{}`\n- Root doc: `{}`\n- Built `.doctree` files: `{}`\n\n```text\n",
            dt.doctreedir.as_deref().unwrap_or("<none>"),
            dt.root_doc,
            dt.total_doctree_files
        ));
        for (idx, root) in dt.roots.iter().enumerate() {
            let last = idx + 1 == dt.roots.len() && dt.orphans.is_empty();
            render_doctree_node_tree(root, "", true, last, &mut out);
        }
        for (idx, orphan) in dt.orphans.iter().enumerate() {
            let last = idx + 1 == dt.orphans.len();
            render_doctree_node_tree(orphan, "", false, last, &mut out);
        }
        out.push_str("```\n\n");
    }
    if let Some(ad) = &report.autodoc {
        out.push_str("## Autodoc / Apidoc Source Graph\n\n");
        out.push_str(&format!("- Source root: `{}`\n\n```text\n", ad.source_root));
        for (idx, root) in ad.roots.iter().enumerate() {
            render_autodoc_node_tree(root, "", true, idx + 1 == ad.roots.len(), &mut out);
        }
        out.push_str("```\n\n");
    }
    if let Some(lsp) = &report.lsp {
        out.push_str("## LSP Symbol Tree\n\n");
        out.push_str(&format!(
            "- Source root: `{}`\n- Backend: `{}`\n\n```text\n",
            lsp.source_root, lsp.backend
        ));
        for (fidx, file) in lsp.files.iter().enumerate() {
            let branch = if fidx + 1 == lsp.files.len() { "└── " } else { "├── " };
            let child_prefix = if fidx + 1 == lsp.files.len() { "    " } else { "│   " };
            out.push_str(&format!("{branch}{} ({})\n", file.file, file.language));
            for (sidx, sym) in file.symbols.iter().enumerate() {
                render_lsp_symbol_tree(sym, child_prefix, sidx + 1 == file.symbols.len(), &mut out);
            }
        }
        out.push_str("```\n");
    }
    out
}

fn format_rst(report: &OutlineReport) -> String {
    let mut out = String::new();
    if let Some(dt) = &report.doctrees {
        let mut block = String::new();
        for (idx, root) in dt.roots.iter().enumerate() {
            let last = idx + 1 == dt.roots.len() && dt.orphans.is_empty();
            render_doctree_node_tree(root, "", true, last, &mut block);
        }
        for (idx, orphan) in dt.orphans.iter().enumerate() {
            render_doctree_node_tree(orphan, "", false, idx + 1 == dt.orphans.len(), &mut block);
        }
        out.push_str("Doctree Graph Outline\n---------------------\n\n");
        out.push_str(&code_block_rst("text", &block));
    }
    if let Some(ad) = &report.autodoc {
        let mut block = String::new();
        for (idx, root) in ad.roots.iter().enumerate() {
            render_autodoc_node_tree(root, "", true, idx + 1 == ad.roots.len(), &mut block);
        }
        out.push_str("Autodoc / Apidoc Source Graph\n-----------------------------\n\n");
        out.push_str(&code_block_rst("text", &block));
    }
    if let Some(lsp) = &report.lsp {
        let mut block = String::new();
        for (fidx, file) in lsp.files.iter().enumerate() {
            let branch = if fidx + 1 == lsp.files.len() { "└── " } else { "├── " };
            let child_prefix = if fidx + 1 == lsp.files.len() { "    " } else { "│   " };
            block.push_str(&format!("{branch}{} ({})\n", file.file, file.language));
            for (sidx, sym) in file.symbols.iter().enumerate() {
                render_lsp_symbol_tree(sym, child_prefix, sidx + 1 == file.symbols.len(), &mut block);
            }
        }
        out.push_str("LSP Symbol Tree\n---------------\n\n");
        out.push_str(&code_block_rst("text", &block));
    }
    out
}

// ── Search across Sphinx searchtools index + optional docindexrs ────────────

#[derive(Debug, Clone, Default)]
pub struct OutlineSearchRequest {
    pub query: String,
    pub srcdir: Option<PathBuf>,
    pub doctreedir: Option<PathBuf>,
    pub index_path: Option<PathBuf>,
    pub language: Option<String>,
    pub limit: Option<usize>,
    /// Explicitly include/skip searchtools index (defaults to true: search if present).
    pub use_searchtools: bool,
    #[cfg(feature = "docindex-search")]
    pub use_docindex: bool,
    #[cfg(feature = "docindex-search")]
    pub docindex_path: Option<PathBuf>,
    #[cfg(feature = "docindex-search")]
    pub docindex_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutlineSearchReport {
    pub query: String,
    pub searchtools_index_path: Option<String>,
    pub searchtools_hits: Vec<crate::search::SearchToolsHit>,
    #[cfg(feature = "docindex-search")]
    pub docindex_artifact_path: Option<String>,
    #[cfg(feature = "docindex-search")]
    pub docindex_hits: Vec<crate::extensions::docindex::DocIndexHit>,
}

/// Query the Sphinx searchtools index (`searchindex.js` / `searchindex.json`) if
/// one exists (and, when compiled with `docindex-search`, the DocIndex artifact
/// `_static/docindex.json` if requested/present).
pub fn search_outline_indexes(
    request: &OutlineSearchRequest,
) -> Result<OutlineSearchReport, OutlineError> {
    let base_req = OutlineRequest {
        srcdir: request.srcdir.clone(),
        doctreedir: request.doctreedir.clone(),
        ..Default::default()
    };
    let resolved = resolve_paths(&base_req, None);
    let conf_lang = request
        .language
        .clone()
        .or_else(|| resolved.sphinx_config.as_ref().map(SphinxConfig::language))
        .unwrap_or_else(|| "en".to_string());

    let mut searchtools_index_path = None;
    let mut searchtools_hits = Vec::new();
    if request.use_searchtools || request.index_path.is_some() {
        let discovered = crate::search::discover_searchtools_index(
            request.index_path.as_deref(),
            resolved.srcdir.as_deref(),
            resolved.doctreedir.as_deref(),
        )
        .map_err(OutlineError::Message)?;
        if let Some(path) = discovered {
            searchtools_index_path = Some(normalize_display_path(&path));
            searchtools_hits = crate::search::search_searchtools_index(
                &path,
                &request.query,
                &conf_lang,
                request.limit,
            )
            .map_err(OutlineError::Message)?;
        }
    }

    #[cfg(feature = "docindex-search")]
    let (docindex_artifact_path, docindex_hits) = {
        let mut art_path = None;
        let mut hits = Vec::new();
        if request.use_docindex || request.docindex_path.is_some() {
            let configured_art = resolved
                .sphinx_config
                .as_ref()
                .and_then(|cfg| cfg.get("docindex_artifact_path"))
                .and_then(|v| v.as_str().map(str::to_string));
            let discovered = crate::extensions::docindex::discover_docindex_artifact(
                request.docindex_path.as_deref(),
                resolved.srcdir.as_deref(),
                resolved.doctreedir.as_deref(),
                configured_art.as_deref(),
            )
            .map_err(OutlineError::Message)?;
            if let Some(path) = discovered {
                art_path = Some(normalize_display_path(&path));
                let doc_type = request
                    .docindex_type
                    .as_deref()
                    .map(crate::extensions::docindex::parse_docindex_document_type)
                    .transpose()
                    .map_err(OutlineError::Message)?;
                hits = crate::extensions::docindex::search_docindex_artifact(
                    &path,
                    &request.query,
                    doc_type,
                    request.limit.unwrap_or(20),
                )
                .map_err(OutlineError::Message)?;
            }
        }
        (art_path, hits)
    };

    Ok(OutlineSearchReport {
        query: request.query.clone(),
        searchtools_index_path,
        searchtools_hits,
        #[cfg(feature = "docindex-search")]
        docindex_artifact_path,
        #[cfg(feature = "docindex-search")]
        docindex_hits,
    })
}

pub fn format_outline_search(
    report: &OutlineSearchReport,
    format: OutlineFormat,
) -> Result<String, OutlineError> {
    match format {
        OutlineFormat::Json => serde_json::to_string_pretty(report)
            .map(|s| format!("{s}\n"))
            .map_err(|e| OutlineError::Message(e.to_string())),
        OutlineFormat::Yaml => serde_yaml::to_string(report)
            .map_err(|e| OutlineError::Message(e.to_string())),
        OutlineFormat::Grep => {
            let mut out = String::new();
            for hit in &report.searchtools_hits {
                let anchor = hit
                    .anchor
                    .as_deref()
                    .map(|a| format!("#{a}"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "{}:1:[searchindex:{}] {}{} — {} (score={})\n",
                    hit.filename, hit.kind, hit.title, anchor, hit.detail, hit.score
                ));
            }
            #[cfg(feature = "docindex-search")]
            for hit in &report.docindex_hits {
                let file = hit
                    .source_uri
                    .as_deref()
                    .or(hit.url.as_deref())
                    .unwrap_or(&hit.id);
                let snippet = hit
                    .content_snippet
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push_str(&format!(
                    "{}:1:[docindex:{}] {} — {} (score={:.2})\n",
                    file, hit.document_type, hit.title, snippet, hit.relevance_score
                ));
            }
            Ok(out)
        }
        OutlineFormat::Markdown => {
            let mut out = format!("# Sphinx Index Search: `{}`\n\n", report.query);
            out.push_str("## Sphinx Searchtools Index\n\n");
            if let Some(p) = &report.searchtools_index_path {
                out.push_str(&format!("- Index: `{p}`\n\n"));
                if report.searchtools_hits.is_empty() {
                    out.push_str("(no matches)\n\n");
                } else {
                    for hit in &report.searchtools_hits {
                        let anchor = hit
                            .anchor
                            .as_deref()
                            .map(|a| format!("#{a}"))
                            .unwrap_or_default();
                        out.push_str(&format!(
                            "- `[{}]` **{}** (`{}{}`) — {}\n",
                            hit.kind, hit.title, hit.filename, anchor, hit.detail
                        ));
                    }
                    out.push('\n');
                }
            } else {
                out.push_str("(no searchindex.js / searchindex.json found)\n\n");
            }
            #[cfg(feature = "docindex-search")]
            {
                out.push_str("## DocIndex Artifact\n\n");
                if let Some(p) = &report.docindex_artifact_path {
                    out.push_str(&format!("- Artifact: `{p}`\n\n"));
                    if report.docindex_hits.is_empty() {
                        out.push_str("(no matches)\n");
                    } else {
                        for hit in &report.docindex_hits {
                            out.push_str(&format!(
                                "- `[{}]` **{}** (`{}`) — {}\n",
                                hit.document_type,
                                hit.title,
                                hit.source_uri.as_deref().unwrap_or(&hit.id),
                                hit.content_snippet.trim()
                            ));
                        }
                    }
                } else {
                    out.push_str("(no docindex.json found)\n");
                }
            }
            Ok(out)
        }
        OutlineFormat::Rst => {
            let text = format_outline_search(report, OutlineFormat::Tree)?;
            Ok(format!(
                "Sphinx Index Search\n-------------------\n\n{}",
                code_block_rst("text", &text)
            ))
        }
        OutlineFormat::Tree => {
            let mut out = String::new();
            let idx_label = report
                .searchtools_index_path
                .as_deref()
                .unwrap_or("<none>");
            out.push_str(&format!(
                "=== Sphinx Searchtools Index ({idx_label}, hits: {}) ===\n",
                report.searchtools_hits.len()
            ));
            if report.searchtools_index_path.is_none() {
                out.push_str("(no searchindex.js or searchindex.json found)\n");
            } else if report.searchtools_hits.is_empty() {
                out.push_str("(no matches)\n");
            } else {
                for (i, hit) in report.searchtools_hits.iter().enumerate() {
                    let conn = if i + 1 == report.searchtools_hits.len() {
                        "└── "
                    } else {
                        "├── "
                    };
                    let anchor = hit
                        .anchor
                        .as_deref()
                        .map(|a| format!("#{a}"))
                        .unwrap_or_default();
                    out.push_str(&format!(
                        "{conn}[{}] {} ({}{}) — {}\n",
                        hit.kind, hit.title, hit.filename, anchor, hit.detail
                    ));
                }
            }
            #[cfg(feature = "docindex-search")]
            {
                let art_label = report
                    .docindex_artifact_path
                    .as_deref()
                    .unwrap_or("<none>");
                out.push_str(&format!(
                    "\n=== DocIndex Search ({art_label}, hits: {}) ===\n",
                    report.docindex_hits.len()
                ));
                if report.docindex_artifact_path.is_none() {
                    out.push_str("(no docindex.json found)\n");
                } else if report.docindex_hits.is_empty() {
                    out.push_str("(no matches)\n");
                } else {
                    for (i, hit) in report.docindex_hits.iter().enumerate() {
                        let conn = if i + 1 == report.docindex_hits.len() {
                            "└── "
                        } else {
                            "├── "
                        };
                        let loc = hit
                            .source_uri
                            .as_deref()
                            .or(hit.url.as_deref())
                            .unwrap_or(&hit.id);
                        out.push_str(&format!(
                            "{conn}[{}] {} ({}) — {}\n",
                            hit.document_type,
                            hit.title,
                            loc,
                            hit.content_snippet.trim()
                        ));
                    }
                }
            }
            Ok(out)
        }
    }
}

pub fn write_outline_search_report(
    report: &OutlineSearchReport,
    format: OutlineFormat,
    path: &Path,
) -> Result<(), OutlineError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| OutlineError::Io {
            path: parent.display().to_string(),
            message: e.to_string(),
        })?;
    }
    let formatted = format_outline_search(report, format)?;
    fs::write(path, formatted).map_err(|e| OutlineError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })
}

#[allow(clippy::items_after_test_module)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_covers_subprojects_filters_missing_dirs_and_search_formats() {
        let dir = tempfile::tempdir().unwrap();
        // Root with Cargo.toml, lakefile.lean, subprojects, hidden dir, and Python private attrs.
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname='r'\n").unwrap();
        std::fs::write(dir.path().join("lakefile.lean"), "-- root\n").unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub fn pub_fn() {}\n").unwrap();

        std::fs::create_dir_all(dir.path().join("sub_rust/src")).unwrap();
        std::fs::write(
            dir.path().join("sub_rust/Cargo.toml"),
            "[package]\nname='sub'\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("sub_rust/src/lib.rs"), "pub fn sub_fn() {}\n").unwrap();

        std::fs::create_dir_all(dir.path().join("sub_lean")).unwrap();
        std::fs::write(dir.path().join("sub_lean/lakefile.toml"), "name = 'sub'\n").unwrap();
        std::fs::write(dir.path().join("sub_lean/Mod.lean"), "def subDef := 1\n").unwrap();

        std::fs::create_dir_all(dir.path().join(".hidden")).unwrap();
        std::fs::write(dir.path().join(".hidden/skip.py"), "def skip(): pass\n").unwrap();
        std::fs::create_dir_all(dir.path().join("pypkg")).unwrap();
        std::fs::write(
            dir.path().join("pypkg/mod.py"),
            "class C:\n    _priv = 1\n    pub_attr = 2\n    def f(self): pass\n",
        )
        .unwrap();

        let req = OutlineRequest {
            kind: OutlineKind::All,
            srcdir: Some(dir.path().join("missing_docs")),
            doctreedir: Some(dir.path().join("missing_dt")),
            source_root: Some(dir.path().to_path_buf()),
            include_private: false,
            filter: Some("pub".into()),
            ..Default::default()
        };
        let report = generate_outline(&req).unwrap();
        let md = format_outline(&report, OutlineFormat::Markdown).unwrap();
        assert!(md.contains("pub_fn"));
        assert!(!md.contains("_priv"));

        // Search report formatting with empty searchtools_hits and parent creation.
        let search_report = OutlineSearchReport {
            query: "missing".into(),
            searchtools_hits: vec![],
            searchtools_index_path: Some("searchindex.js".into()),
            #[cfg(feature = "docindex-search")]
            docindex_artifact_path: None,
            #[cfg(feature = "docindex-search")]
            docindex_hits: vec![],
        };
        let md_search = format_outline_search(&search_report, OutlineFormat::Markdown).unwrap();
        assert!(md_search.contains("(no matches)"));
        let rst_search = format_outline_search(&search_report, OutlineFormat::Rst).unwrap();
        assert!(rst_search.contains("(no matches)"));
        let out_file = dir.path().join("nested/search.json");
        write_outline_search_report(&search_report, OutlineFormat::Json, &out_file).unwrap();
        assert!(out_file.is_file());
    }
}

// ── Shared helpers ────────────────────────────────────────────────────────────

fn normalize_display_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

struct ByteLineCol<'a> {
    source: &'a str,
    starts: Vec<usize>,
}

impl<'a> ByteLineCol<'a> {
    fn new(source: &'a str) -> Self {
        let mut starts = vec![0];
        for (idx, b) in source.bytes().enumerate() {
            if b == b'\n' {
                starts.push(idx + 1);
            }
        }
        Self { source, starts }
    }

    fn line_col(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.source.len());
        let line_idx = match self.starts.binary_search(&offset) {
            Ok(idx) => idx,
            Err(idx) => idx.saturating_sub(1),
        };
        let line_start = self.starts[line_idx];
        let col = self
            .source
            .get(line_start..offset)
            .map_or(0, |s| s.chars().count());
        (line_idx + 1, col + 1)
    }
}
