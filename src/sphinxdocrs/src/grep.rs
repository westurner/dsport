//! `sphinxgrep` (`sg`) — Sphinx `conf.py`-aware `grep` and `ripgrep` runner,
//! `--save` RST table-header generator, and `.. sphinxgrep::` directive backend.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::{Args, Parser, Subcommand};

use crate::config::{SphinxConfig, raw_config_from_conf_py};

#[derive(Debug)]
pub enum GrepError {
    ToolNotInstalled { tool: String },
    Io { path: String, message: String },
    Sandbox(String),
    Message(String),
}

impl fmt::Display for GrepError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GrepError::ToolNotInstalled { tool } => {
                write!(f, "required search tool '{tool}' is not installed or not in PATH")
            }
            GrepError::Io { path, message } => write!(f, "{path}: {message}"),
            GrepError::Sandbox(msg) => write!(f, "sandbox error: {msg}"),
            GrepError::Message(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for GrepError {}

/// Sandbox mode for external `grep` / `ripgrep` subprocesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GrepSandboxMode {
    /// Use the MXC sandbox when compiled with `grep-sandbox` on Linux/macOS
    /// (and `SPHINXDOCRS_SANDBOXING` is not `off`); otherwise run directly.
    #[default]
    Auto,
    /// Require the MXC sandbox (`mxc-sdk`) unless `SPHINXDOCRS_SANDBOXING=off`.
    Mxc,
    /// Require the AI-Sandbox (`ai-sandbox`) backend unless `SPHINXDOCRS_SANDBOXING=off`.
    AiSandbox,
    /// Disable sandboxing and run `grep` / `ripgrep` directly.
    Off,
}

impl GrepSandboxMode {
    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "mxc" | "protected" => Some(Self::Mxc),
            "ai-sandbox" | "aisandbox" | "ai_sandbox" => Some(Self::AiSandbox),
            "off" | "none" | "disabled" | "false" => Some(Self::Off),
            _ => None,
        }
    }
}

/// Containment backend for sandboxed `sphinxgrep` subprocesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GrepSandboxContainment {
    #[default]
    Process,
    Bubblewrap,
    Seatbelt,
}

impl GrepSandboxContainment {
    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "process" => Some(Self::Process),
            "bubblewrap" | "bwrap" => Some(Self::Bubblewrap),
            "seatbelt" => Some(Self::Seatbelt),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchTool {
    Grep,
    Ripgrep,
    SearchIndex,
    #[cfg(feature = "docindex-search")]
    DocIndex,
}

impl SearchTool {
    pub fn bin_name(self) -> &'static str {
        match self {
            Self::Grep => "grep",
            Self::Ripgrep => "rg",
            Self::SearchIndex => "searchindex",
            #[cfg(feature = "docindex-search")]
            Self::DocIndex => "docindex",
        }
    }

    pub fn subcommand_name(self) -> &'static str {
        match self {
            Self::Grep => "grep",
            Self::Ripgrep => "ripgrep",
            Self::SearchIndex => "searchindex",
            #[cfg(feature = "docindex-search")]
            Self::DocIndex => "docindex",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "grep" => Some(Self::Grep),
            "rg" | "ripgrep" => Some(Self::Ripgrep),
            "searchindex" | "searchtools" | "index" => Some(Self::SearchIndex),
            #[cfg(feature = "docindex-search")]
            "docindex" | "docindexrs" => Some(Self::DocIndex),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GrepDirectiveFormat {
    #[default]
    Text,
    Table,
}

impl GrepDirectiveFormat {
    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "text" | "code" | "raw" => Some(Self::Text),
            "table" | "list-table" | "grid" => Some(Self::Table),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GrepCommandConfig {
    pub tool: SearchTool,
    pub conf: Option<PathBuf>,
    pub srcdir: Option<PathBuf>,
    pub doctreedir: Option<PathBuf>,
    pub include_build: bool,
    pub include_downloads: bool,
    pub include_drafts: bool,
    pub include_static: bool,
    pub passthrough_args: Vec<String>,
    pub executable_override: Option<PathBuf>,
    /// Force machine-parseable `file:line:text` flags (used by `--save` and directives).
    pub machine_format: bool,
    /// Also search the Sphinx searchtools index (`searchindex.js` / `searchindex.json`) if present.
    pub search_index: bool,
    /// Explicit path to `searchindex.js` / `searchindex.json` (or `docindex.json` for `DocIndex`).
    pub index_path: Option<PathBuf>,
    /// Stemmer language for searchindex queries (defaults to `conf.py` `language` or `"en"`).
    pub index_language: Option<String>,
    /// Optional cap on index query hits.
    pub index_limit: Option<usize>,
    /// Also search a built DocIndex artifact (`_static/docindex.json`) if present.
    #[cfg(feature = "docindex-search")]
    pub docindex: bool,
    /// Explicit path to a DocIndex artifact (`_static/docindex.json`).
    #[cfg(feature = "docindex-search")]
    pub docindex_path: Option<PathBuf>,
    /// Optional DocIndex document type filter.
    #[cfg(feature = "docindex-search")]
    pub docindex_type: Option<String>,
    /// Sandbox mode (`Auto` = enabled by default when compiled with `grep-sandbox`).
    pub sandbox: GrepSandboxMode,
    /// Containment backend used when sandboxed.
    pub sandbox_containment: GrepSandboxContainment,
    /// Timeout in milliseconds for sandboxed execution.
    pub sandbox_timeout_ms: u32,
    /// Additional read-only roots granted inside the sandbox.
    pub sandbox_read_only_roots: Vec<PathBuf>,
    /// Extra environment variables allowlisted into the sandbox (`KEY=VALUE`).
    pub sandbox_environment: Vec<(String, String)>,
}

impl Default for GrepCommandConfig {
    fn default() -> Self {
        Self {
            tool: SearchTool::Ripgrep,
            conf: None,
            srcdir: None,
            doctreedir: None,
            include_static: false,
            include_build: false,
            include_drafts: false,
            include_downloads: false,
            passthrough_args: Vec::new(),
            executable_override: None,
            machine_format: false,
            search_index: false,
            index_path: None,
            index_language: None,
            index_limit: None,
            #[cfg(feature = "docindex-search")]
            docindex: false,
            #[cfg(feature = "docindex-search")]
            docindex_path: None,
            #[cfg(feature = "docindex-search")]
            docindex_type: None,
            sandbox: GrepSandboxMode::Auto,
            sandbox_containment: GrepSandboxContainment::Process,
            sandbox_timeout_ms: 30_000,
            sandbox_read_only_roots: Vec::new(),
            sandbox_environment: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepMatch {
    pub file: String,
    pub line: Option<usize>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct GrepExecution {
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub matches: Vec<GrepMatch>,
}

/// Resolve `tool` on `PATH` (or verify an explicit override), returning
/// [`GrepError::ToolNotInstalled`] if missing.
pub fn resolve_tool(tool: SearchTool, override_path: Option<&Path>) -> Result<PathBuf, GrepError> {
    if let Some(explicit) = override_path {
        if explicit.is_file() {
            return Ok(explicit.to_path_buf());
        }
        return Err(GrepError::ToolNotInstalled {
            tool: explicit.display().to_string(),
        });
    }
    let name = tool.bin_name();
    find_in_path(name).ok_or_else(|| GrepError::ToolNotInstalled {
        tool: name.to_string(),
    })
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if is_executable_file(&exe) {
                return Some(exe);
            }
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

struct ConfContext {
    conf_path: Option<PathBuf>,
    srcdir: PathBuf,
    language: String,
    #[cfg(feature = "docindex-search")]
    docindex_artifact_path: Option<String>,
    exclude_patterns: Vec<String>,
    static_dirs: Vec<String>,
    download_dirs: Vec<String>,
}

fn load_conf_context(cfg: &GrepCommandConfig) -> Result<ConfContext, GrepError> {
    let explicit_conf = if let Some(conf) = cfg.conf.as_ref() {
        let p = if conf.is_dir() {
            conf.join("conf.py")
        } else {
            conf.clone()
        };
        if !p.is_file() {
            return Err(GrepError::Io {
                path: p.display().to_string(),
                message: "conf.py not found".to_string(),
            });
        }
        Some(p)
    } else {
        None
    };

    let mut candidate_dirs = Vec::new();
    if let Some(src) = cfg.srcdir.as_ref() {
        candidate_dirs.push(src.clone());
    }
    for path_arg in extract_positional_paths(cfg.tool, &cfg.passthrough_args) {
        let p = Path::new(&path_arg);
        if p.is_dir() {
            candidate_dirs.push(p.to_path_buf());
        } else if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            candidate_dirs.push(parent.to_path_buf());
        }
    }
    candidate_dirs.push(PathBuf::from("."));
    candidate_dirs.push(PathBuf::from("docs"));

    let conf_path = explicit_conf.or_else(|| {
        candidate_dirs
            .iter()
            .map(|d| d.join("conf.py"))
            .find(|p| p.is_file())
    });

    let srcdir = cfg
        .srcdir
        .clone()
        .or_else(|| {
            conf_path
                .as_ref()
                .and_then(|p| p.parent())
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| PathBuf::from("."));

    let mut exclude_patterns = Vec::new();
    let mut static_dirs = vec!["_static".to_string()];
    let mut download_dirs = vec!["_downloads".to_string()];
    let mut language = "en".to_string();
    #[cfg(feature = "docindex-search")]
    let mut docindex_artifact_path: Option<String> = None;

    if let Some(conf) = conf_path.as_ref()
        && let Ok(raw) = raw_config_from_conf_py(conf)
    {
        let sphinx_cfg = SphinxConfig::new(raw, Default::default());
        language = sphinx_cfg.language();
        #[cfg(feature = "docindex-search")]
        {
            docindex_artifact_path = sphinx_cfg
                .get("docindex_artifact_path")
                .and_then(|v| v.as_str().map(str::to_string));
        }
        exclude_patterns = sphinx_cfg.exclude_patterns();
        if let Some(val) = sphinx_cfg.get("html_static_path")
            && let Some(paths) = val.as_list()
        {
            for item in paths {
                if let Some(s) = item.as_str() {
                    let clean = s.trim().trim_matches('/');
                    if !clean.is_empty() && !static_dirs.iter().any(|existing| existing == clean) {
                        static_dirs.push(clean.to_string());
                    }
                }
            }
        }
        for key in ["html_downloads_path", "downloads_path", "download_dir"] {
            if let Some(val) = sphinx_cfg
                .get(key)
                .or_else(|| sphinx_cfg.raw_config().get(key).cloned())
            {
                if let Some(paths) = val.as_list() {
                    for item in paths {
                        if let Some(s) = item.as_str() {
                            let clean = s.trim().trim_matches('/');
                            if !clean.is_empty()
                                && !download_dirs.iter().any(|existing| existing == clean)
                            {
                                download_dirs.push(clean.to_string());
                            }
                        }
                    }
                } else if let Some(s) = val.as_str() {
                    let clean = s.trim().trim_matches('/');
                    if !clean.is_empty()
                        && !download_dirs.iter().any(|existing| existing == clean)
                    {
                        download_dirs.push(clean.to_string());
                    }
                }
            }
        }
    }

    Ok(ConfContext {
        conf_path,
        srcdir,
        language,
        #[cfg(feature = "docindex-search")]
        docindex_artifact_path,
        exclude_patterns,
        static_dirs,
        download_dirs,
    })
}

/// Build the full search tool argument vector incorporating `conf.py`,
/// `_static`/`_build` inclusion/exclusion flags, and user passthrough arguments.
pub fn build_tool_args(cfg: &GrepCommandConfig) -> Result<(PathBuf, Vec<String>), GrepError> {
    if matches!(cfg.tool, SearchTool::SearchIndex) {
        return Ok((PathBuf::from("searchindex"), cfg.passthrough_args.clone()));
    }
    #[cfg(feature = "docindex-search")]
    if matches!(cfg.tool, SearchTool::DocIndex) {
        return Ok((PathBuf::from("docindex"), cfg.passthrough_args.clone()));
    }
    let exe = resolve_tool(cfg.tool, cfg.executable_override.as_deref())?;
    let ctx = load_conf_context(cfg)?;

    let mut args = Vec::new();
    let user_positionals = extract_positional_paths(cfg.tool, &cfg.passthrough_args);
    let has_explicit_expr = has_explicit_expression_flag(&cfg.passthrough_args);
    let search_paths_provided = if has_explicit_expr {
        !user_positionals.is_empty()
    } else {
        user_positionals.len() >= 2
    };
    let help_or_version = cfg
        .passthrough_args
        .iter()
        .any(|a| matches!(a.as_str(), "--help" | "-h" | "--version" | "-V"));

    match cfg.tool {
        SearchTool::Ripgrep => {
            if cfg.machine_format {
                args.extend([
                    "--line-number".to_string(),
                    "--with-filename".to_string(),
                    "--no-heading".to_string(),
                    "--color=never".to_string(),
                ]);
            }
            if !cfg.include_build {
                args.push("--glob".into());
                args.push("!_build".into());
                args.push("--glob".into());
                args.push("!**/_build/**".into());
            }
            if !cfg.include_static {
                for dir in &ctx.static_dirs {
                    args.push("--glob".into());
                    args.push(format!("!{dir}"));
                    args.push("--glob".into());
                    args.push(format!("!**/{dir}/**"));
                }
            }
            if !cfg.include_downloads {
                for dir in &ctx.download_dirs {
                    args.push("--glob".into());
                    args.push(format!("!{dir}"));
                    args.push("--glob".into());
                    args.push(format!("!**/{dir}/**"));
                }
            }
            if !cfg.include_drafts {
                for dir in ["drafts", "_drafts"] {
                    args.push("--glob".into());
                    args.push(format!("!{dir}"));
                    args.push("--glob".into());
                    args.push(format!("!**/{dir}/**"));
                }
            }
            for pat in &ctx.exclude_patterns {
                let clean = pat.trim().trim_start_matches("./");
                if clean.is_empty() {
                    continue;
                }
                if clean == "_build" || clean.starts_with("_build/") {
                    continue;
                }
                if ctx
                    .static_dirs
                    .iter()
                    .any(|s| clean == s || clean.starts_with(&format!("{s}/")))
                {
                    continue;
                }
                if ctx
                    .download_dirs
                    .iter()
                    .any(|d| clean == d || clean.starts_with(&format!("{d}/")))
                {
                    continue;
                }
                if ["drafts", "_drafts"]
                    .iter()
                    .any(|d| clean == *d || clean.starts_with(&format!("{d}/")))
                {
                    continue;
                }
                args.push("--glob".into());
                if clean.contains('/') && !clean.starts_with("**/") {
                    args.push(format!("!**/{clean}"));
                } else {
                    args.push(format!("!{clean}"));
                }
                if !clean.contains('*') && !clean.contains('.') {
                    args.push("--glob".into());
                    args.push(format!("!**/{clean}/**"));
                }
            }
        }
        SearchTool::Grep => {
            if cfg.machine_format {
                args.extend(["-r".into(), "-n".into(), "-H".into()]);
            } else if !help_or_version
                && !cfg
                    .passthrough_args
                    .iter()
                    .any(|a| matches!(a.as_str(), "-r" | "-R" | "--recursive" | "--dereference-recursive" | "-d"))
            {
                args.push("-r".into());
                if !cfg
                    .passthrough_args
                    .iter()
                    .any(|a| matches!(a.as_str(), "-n" | "--line-number" | "-c" | "-l" | "-L" | "-q"))
                {
                    args.push("-n".into());
                }
            }
            if !cfg.include_build {
                args.push("--exclude-dir=_build".into());
            }
            if !cfg.include_static {
                for dir in &ctx.static_dirs {
                    args.push(format!("--exclude-dir={dir}"));
                }
            }
            if !cfg.include_downloads {
                for dir in &ctx.download_dirs {
                    args.push(format!("--exclude-dir={dir}"));
                }
            }
            if !cfg.include_drafts {
                for dir in ["drafts", "_drafts"] {
                    args.push(format!("--exclude-dir={dir}"));
                }
            }
            for pat in &ctx.exclude_patterns {
                let clean = pat.trim().trim_end_matches("/**").trim_end_matches('/');
                if clean.is_empty()
                    || clean == "_build"
                    || clean == "drafts"
                    || clean == "_drafts"
                    || ctx.static_dirs.iter().any(|s| s == clean)
                    || ctx.download_dirs.iter().any(|d| d == clean)
                {
                    continue;
                }
                if clean.contains('*') || clean.contains('.') {
                    args.push(format!("--exclude={clean}"));
                } else {
                    args.push(format!("--exclude-dir={clean}"));
                }
            }
        }
        SearchTool::SearchIndex => {}
        #[cfg(feature = "docindex-search")]
        SearchTool::DocIndex => {}
    }

    args.extend(cfg.passthrough_args.iter().cloned());

    if !help_or_version && !search_paths_provided {
        let target = if let Some(src) = cfg.srcdir.as_ref() {
            src.to_string_lossy().into_owned()
        } else if ctx.conf_path.is_some() {
            ctx.srcdir.to_string_lossy().into_owned()
        } else {
            ".".to_string()
        };
        args.push(target);
    }

    Ok((exe, args))
}

fn has_explicit_expression_flag(args: &[String]) -> bool {
    args.iter().any(|a| {
        a == "-e"
            || a == "--regexp"
            || a.starts_with("--regexp=")
            || a == "-f"
            || a == "--file"
            || a.starts_with("--file=")
    })
}

fn extract_positional_paths(tool: SearchTool, args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut after_double_dash = false;
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if after_double_dash {
            out.push(arg.clone());
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            let takes_value = match tool {
                SearchTool::Ripgrep => matches!(
                    arg.as_str(),
                    "-e" | "--regexp"
                        | "-f"
                        | "--file"
                        | "-g"
                        | "--glob"
                        | "-t"
                        | "--type"
                        | "-T"
                        | "--type-not"
                        | "-A"
                        | "--after-context"
                        | "-B"
                        | "--before-context"
                        | "-C"
                        | "--context"
                        | "-m"
                        | "--max-count"
                        | "--max-depth"
                        | "-j"
                        | "--threads"
                        | "--color"
                        | "--encoding"
                        | "-E"
                        | "--replace"
                        | "-r"
                ),
                SearchTool::Grep => matches!(
                    arg.as_str(),
                    "-e" | "--regexp"
                        | "-f"
                        | "--file"
                        | "-m"
                        | "--max-count"
                        | "-A"
                        | "--after-context"
                        | "-B"
                        | "--before-context"
                        | "-C"
                        | "--context"
                        | "-d"
                        | "--directories"
                        | "-D"
                        | "--devices"
                        | "--exclude"
                        | "--exclude-dir"
                        | "--include"
                        | "--label"
                        | "--color"
                        | "--colour"
                ),
                SearchTool::SearchIndex => matches!(arg.as_str(), "-e" | "--regexp"),
                #[cfg(feature = "docindex-search")]
                SearchTool::DocIndex => matches!(arg.as_str(), "-e" | "--regexp"),
            };
            if takes_value {
                skip_next = true;
            }
            continue;
        }
        out.push(arg.clone());
    }
    out
}

fn extract_search_query(tool: SearchTool, passthrough: &[String]) -> String {
    let mut iter = passthrough.iter();
    while let Some(arg) = iter.next() {
        if arg == "-e" || arg == "--regexp" {
            if let Some(val) = iter.next() {
                return val.clone();
            }
        } else if let Some(val) = arg.strip_prefix("--regexp=") {
            return val.to_string();
        }
    }
    let positionals = extract_positional_paths(tool, passthrough);
    if matches!(tool, SearchTool::Grep | SearchTool::Ripgrep) {
        positionals.first().cloned().unwrap_or_default()
    } else {
        positionals.join(" ")
    }
}

fn format_searchtools_match(hit: &crate::search::SearchToolsHit) -> (GrepMatch, String) {
    let anchor_suffix = hit
        .anchor
        .as_deref()
        .map(|a| format!("#{a}"))
        .unwrap_or_default();
    let text = format!(
        "[searchindex:{}] {}{} — {}",
        hit.kind, hit.title, anchor_suffix, hit.detail
    );
    let line_str = format!("{}:1:{}", hit.filename, text);
    let m = GrepMatch {
        file: hit.filename.clone(),
        line: Some(1),
        text,
    };
    (m, line_str)
}

#[cfg(feature = "docindex-search")]
fn format_docindex_match(hit: &crate::extensions::docindex::DocIndexHit) -> (GrepMatch, String) {
    let file = hit
        .source_uri
        .as_deref()
        .or(hit.url.as_deref())
        .unwrap_or(&hit.id)
        .to_string();
    let snippet = hit
        .content_snippet
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let text = if snippet.is_empty() {
        format!("[docindex:{}] {}", hit.document_type, hit.title)
    } else {
        format!("[docindex:{}] {} — {}", hit.document_type, hit.title, snippet)
    };
    let line_str = format!("{file}:1:{text}");
    let m = GrepMatch {
        file,
        line: Some(1),
        text,
    };
    (m, line_str)
}

fn run_index_queries(
    cfg: &GrepCommandConfig,
    ctx: &ConfContext,
    query: &str,
    include_searchindex: bool,
    include_docindex: bool,
) -> Result<(Vec<GrepMatch>, String, String, bool), GrepError> {
    let mut matches = Vec::new();
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut any_index_found = false;

    if include_searchindex {
        let index_path = crate::search::discover_searchtools_index(
            cfg.index_path.as_deref(),
            Some(&ctx.srcdir),
            cfg.doctreedir.as_deref(),
        )
        .map_err(GrepError::Message)?;
        if let Some(path) = index_path {
            any_index_found = true;
            let lang = cfg
                .index_language
                .as_deref()
                .unwrap_or(&ctx.language);
            let hits = crate::search::search_searchtools_index(
                &path,
                query,
                lang,
                cfg.index_limit,
            )
            .map_err(GrepError::Message)?;
            for hit in &hits {
                let (m, line) = format_searchtools_match(hit);
                matches.push(m);
                stdout.push_str(&line);
                stdout.push('\n');
            }
        } else if cfg.tool == SearchTool::SearchIndex && !include_docindex {
            stderr.push_str(
                "sphinxgrep: no Sphinx searchtools index (searchindex.js/searchindex.json) found\n",
            );
        }
    }

    #[cfg(feature = "docindex-search")]
    if include_docindex {
        let explicit = cfg
            .docindex_path
            .as_deref()
            .or_else(|| {
                (cfg.tool == SearchTool::DocIndex)
                    .then_some(cfg.index_path.as_deref())
                    .flatten()
            });
        let artifact = crate::extensions::docindex::discover_docindex_artifact(
            explicit,
            Some(&ctx.srcdir),
            cfg.doctreedir.as_deref(),
            ctx.docindex_artifact_path.as_deref(),
        )
        .map_err(GrepError::Message)?;
        if let Some(path) = artifact {
            any_index_found = true;
            let doc_type = cfg
                .docindex_type
                .as_deref()
                .map(crate::extensions::docindex::parse_docindex_document_type)
                .transpose()
                .map_err(GrepError::Message)?;
            let hits = crate::extensions::docindex::search_docindex_artifact(
                &path,
                query,
                doc_type,
                cfg.index_limit.unwrap_or(20),
            )
            .map_err(GrepError::Message)?;
            for hit in &hits {
                let (m, line) = format_docindex_match(hit);
                matches.push(m);
                stdout.push_str(&line);
                stdout.push('\n');
            }
        } else if cfg.tool == SearchTool::DocIndex {
            stderr.push_str("sphinxgrep: no docindex.json artifact found\n");
        }
    }
    #[cfg(not(feature = "docindex-search"))]
    let _ = include_docindex;

    Ok((matches, stdout, stderr, any_index_found))
}

/// Execute the configured search tool and parse matches.
pub fn run_grep(cfg: &GrepCommandConfig) -> Result<GrepExecution, GrepError> {
    #[cfg(feature = "docindex-search")]
    let docindex_requested = cfg.docindex
        || cfg.docindex_path.is_some()
        || matches!(cfg.tool, SearchTool::DocIndex);
    #[cfg(not(feature = "docindex-search"))]
    let docindex_requested = false;

    if matches!(cfg.tool, SearchTool::SearchIndex) {
        let ctx = load_conf_context(cfg)?;
        let query = extract_search_query(cfg.tool, &cfg.passthrough_args);
        let (matches, stdout, stderr, _found) =
            run_index_queries(cfg, &ctx, &query, true, docindex_requested)?;
        let exit_code = if matches.is_empty() { 1 } else { 0 };
        return Ok(GrepExecution {
            executable: PathBuf::from("searchindex"),
            args: cfg.passthrough_args.clone(),
            exit_code,
            stdout,
            stderr,
            matches,
        });
    }

    #[cfg(feature = "docindex-search")]
    if matches!(cfg.tool, SearchTool::DocIndex) {
        let ctx = load_conf_context(cfg)?;
        let query = extract_search_query(cfg.tool, &cfg.passthrough_args);
        let (matches, stdout, stderr, _found) =
            run_index_queries(cfg, &ctx, &query, cfg.search_index, true)?;
        let exit_code = if matches.is_empty() { 1 } else { 0 };
        return Ok(GrepExecution {
            executable: PathBuf::from("docindex"),
            args: cfg.passthrough_args.clone(),
            exit_code,
            stdout,
            stderr,
            matches,
        });
    }

    let (exe, args) = build_tool_args(cfg)?;
    if !is_executable_file(&exe) {
        return Err(GrepError::Io {
            path: exe.display().to_string(),
            message: "permission denied (not executable)".to_string(),
        });
    }
    let ctx = load_conf_context(cfg)?;
    let (mut exit_code, mut stdout, mut stderr) = execute_tool_with_sandbox(cfg, &ctx, &exe, &args)?;
    let mut matches = parse_grep_output(&stdout);

    let searchindex_requested = cfg.search_index || cfg.index_path.is_some();
    if exit_code <= 1 && (searchindex_requested || docindex_requested) {
        let query = extract_search_query(cfg.tool, &cfg.passthrough_args);
        let (idx_matches, idx_stdout, idx_stderr, _found) = run_index_queries(
            cfg,
            &ctx,
            &query,
            searchindex_requested,
            docindex_requested,
        )?;
        if !idx_matches.is_empty() {
            if !stdout.is_empty() && !stdout.ends_with('\n') {
                stdout.push('\n');
            }
            stdout.push_str(&idx_stdout);
            matches.extend(idx_matches);
            if exit_code == 1 {
                exit_code = 0;
            }
        }
        if !idx_stderr.is_empty() {
            stderr.push_str(&idx_stderr);
        }
    }

    Ok(GrepExecution {
        executable: exe,
        args,
        exit_code,
        stdout,
        stderr,
        matches,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveGrepSandbox {
    Mxc,
    AiSandbox,
}

fn resolve_active_sandbox(mode: GrepSandboxMode) -> Result<Option<ActiveGrepSandbox>, GrepError> {
    if crate::source_docs::config::sandboxing_disabled_by_env() {
        return Ok(None);
    }
    match mode {
        GrepSandboxMode::Off => Ok(None),
        GrepSandboxMode::Auto => {
            if cfg!(all(
                feature = "grep-sandbox",
                any(target_os = "linux", target_os = "macos")
            )) {
                Ok(Some(ActiveGrepSandbox::Mxc))
            } else {
                Ok(None)
            }
        }
        GrepSandboxMode::Mxc => {
            if cfg!(all(
                feature = "grep-sandbox",
                any(target_os = "linux", target_os = "macos")
            )) {
                Ok(Some(ActiveGrepSandbox::Mxc))
            } else {
                Err(GrepError::Sandbox(
                    "sphinxgrep MXC sandbox requires the optional `grep-sandbox` / `sandbox` feature on Linux or macOS"
                        .to_string(),
                ))
            }
        }
        GrepSandboxMode::AiSandbox => {
            if cfg!(all(
                feature = "grep-sandbox",
                any(target_os = "linux", target_os = "macos")
            )) {
                Ok(Some(ActiveGrepSandbox::AiSandbox))
            } else {
                Err(GrepError::Sandbox(
                    "sphinxgrep ai-sandbox requires the optional `grep-sandbox` / `sandbox` feature on Linux or macOS"
                        .to_string(),
                ))
            }
        }
    }
}

fn execute_tool_with_sandbox(
    cfg: &GrepCommandConfig,
    ctx: &ConfContext,
    exe: &Path,
    args: &[String],
) -> Result<(i32, String, String), GrepError> {
    let Some(engine) = resolve_active_sandbox(cfg.sandbox)? else {
        let output = Command::new(exe).args(args).output().map_err(|e| GrepError::Io {
            path: exe.display().to_string(),
            message: e.to_string(),
        })?;
        return Ok((
            output.status.code().unwrap_or(2),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    };

    #[cfg(all(
        feature = "grep-sandbox",
        any(target_os = "linux", target_os = "macos")
    ))]
    {
        run_sandboxed_unix(cfg, ctx, exe, args, engine)
    }
    #[cfg(not(all(
        feature = "grep-sandbox",
        any(target_os = "linux", target_os = "macos")
    )))]
    {
        let _ = (ctx, engine);
        unreachable!("resolve_active_sandbox checked feature and target_os")
    }
}

#[cfg(all(
    feature = "grep-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn collect_sandbox_readonly_paths(
    cfg: &GrepCommandConfig,
    ctx: &ConfContext,
    exe: &Path,
) -> Result<(PathBuf, Vec<PathBuf>), GrepError> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| ctx.srcdir.clone());
    let cwd_canon = cwd.canonicalize().unwrap_or(cwd);

    let mut roots = vec![cwd_canon.clone()];
    if ctx.srcdir.exists()
        && let Ok(c) = ctx.srcdir.canonicalize()
    {
        roots.push(c);
    }
    if let Some(conf_dir) = ctx.conf_path.as_ref().and_then(|p| p.parent())
        && conf_dir.exists()
        && let Ok(c) = conf_dir.canonicalize()
    {
        roots.push(c);
    }
    if let Some(exe_dir) = exe.parent()
        && exe_dir.exists()
        && let Ok(c) = exe_dir.canonicalize()
    {
        roots.push(c);
    }
    for pos in extract_positional_paths(cfg.tool, &cfg.passthrough_args) {
        let p = Path::new(&pos);
        if p.exists()
            && let Ok(c) = p.canonicalize()
        {
            roots.push(c);
        } else if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty() && d.exists())
            && let Ok(c) = parent.canonicalize()
        {
            roots.push(c);
        }
    }
    for explicit in &cfg.sandbox_read_only_roots {
        if explicit.as_os_str().is_empty() || !explicit.exists() {
            return Err(GrepError::Sandbox(format!(
                "sandbox read-only root does not exist: {}",
                explicit.display()
            )));
        }
        let c = explicit.canonicalize().map_err(|e| {
            GrepError::Sandbox(format!(
                "failed to canonicalize sandbox read-only root {}: {e}",
                explicit.display()
            ))
        })?;
        roots.push(c);
    }
    roots.sort();
    roots.dedup();
    Ok((cwd_canon, roots))
}

#[cfg(all(
    feature = "grep-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn collect_sandbox_environment(
    cfg: &GrepCommandConfig,
) -> Result<std::collections::BTreeMap<String, String>, GrepError> {
    let mut env = std::collections::BTreeMap::new();
    for key in ["PATH", "LANG", "LC_ALL", "LC_CTYPE", "TERM"] {
        if let Ok(val) = std::env::var(key) {
            env.insert(key.to_string(), val);
        }
    }
    for (k, v) in &cfg.sandbox_environment {
        if k.is_empty() || k.contains('=') {
            return Err(GrepError::Sandbox(format!(
                "invalid sandbox environment key {k:?}"
            )));
        }
        env.insert(k.clone(), v.clone());
    }
    Ok(env)
}

#[cfg(all(
    feature = "grep-sandbox",
    any(target_os = "linux", target_os = "macos")
))]
fn run_sandboxed_unix(
    cfg: &GrepCommandConfig,
    ctx: &ConfContext,
    exe: &Path,
    args: &[String],
    engine: ActiveGrepSandbox,
) -> Result<(i32, String, String), GrepError> {
    let (cwd, readonly_paths) = collect_sandbox_readonly_paths(cfg, ctx, exe)?;
    let child_env = collect_sandbox_environment(cfg)?;
    let timeout_ms = cfg.sandbox_timeout_ms.clamp(1, 5 * 60 * 1000);

    match engine {
        ActiveGrepSandbox::Mxc => {
            use mxc_sdk::v1::policy::{
                FilesystemPolicy, NetworkEgressPolicy, NetworkIngressPolicy, NetworkPolicy,
            };
            use mxc_sdk::v1::{Containment, NetworkAction, ProcfsPolicy, RunOptions, UiPolicy};

            let containment = match cfg.sandbox_containment {
                GrepSandboxContainment::Process => Containment::Process,
                GrepSandboxContainment::Bubblewrap if cfg!(target_os = "linux") => {
                    Containment::Bubblewrap
                }
                GrepSandboxContainment::Seatbelt if cfg!(target_os = "macos") => {
                    Containment::Seatbelt(Default::default())
                }
                GrepSandboxContainment::Bubblewrap => {
                    return Err(GrepError::Sandbox(
                        "bubblewrap containment is only available on Linux".to_string(),
                    ));
                }
                GrepSandboxContainment::Seatbelt => {
                    return Err(GrepError::Sandbox(
                        "seatbelt containment is only available on macOS".to_string(),
                    ));
                }
            };
            let backend = match cfg.sandbox_containment {
                GrepSandboxContainment::Process if cfg!(target_os = "linux") => {
                    mxc_sdk::mxc_common::models::ContainmentBackend::Bubblewrap
                }
                GrepSandboxContainment::Process => {
                    mxc_sdk::mxc_common::models::ContainmentBackend::Seatbelt
                }
                GrepSandboxContainment::Bubblewrap => {
                    mxc_sdk::mxc_common::models::ContainmentBackend::Bubblewrap
                }
                GrepSandboxContainment::Seatbelt => {
                    mxc_sdk::mxc_common::models::ContainmentBackend::Seatbelt
                }
            };
            let argv = std::iter::once(exe.to_string_lossy().into_owned())
                .chain(args.iter().cloned())
                .collect::<Vec<_>>();
            let command = mxc_sdk::mxc_common::cmdline::cmdline_from_argv_for_context(
                &argv,
                mxc_sdk::mxc_common::cmdline::CommandLineContext::for_backend(&backend),
            )
            .map_err(|e| GrepError::Sandbox(e.to_string()))?;

            let request = mxc_sdk::v1::ContainerRequest {
                command,
                containment,
                filesystem: Some(FilesystemPolicy {
                    readwrite_paths: Vec::new(),
                    readonly_paths: readonly_paths
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                    denied_paths: Vec::new(),
                    clear_policy_on_exit: Some(true),
                }),
                network: Some(NetworkPolicy {
                    egress: Some(NetworkEgressPolicy {
                        default: Some(NetworkAction::Deny),
                        ..Default::default()
                    }),
                    ingress: Some(NetworkIngressPolicy {
                        default: Some(NetworkAction::Deny),
                        host_loopback: Some(NetworkAction::Deny),
                    }),
                    runtime_config: None,
                }),
                ui: Some(UiPolicy::default()),
                timeout_ms: Some(timeout_ms),
                working_directory: Some(cwd.to_string_lossy().into_owned()),
                environment: Some(child_env.into_iter().collect()),
                inherit_default_environment: Some(false),
                ..mxc_sdk::v1::ContainerRequest::new(String::new())
            };
            let res = mxc_sdk::v1::run_with_procfs_policy(
                request,
                ProcfsPolicy::Omit,
                RunOptions::default(),
            )
            .map_err(|e| GrepError::Sandbox(e.to_string()))?;
            let exit_code = match res.outcome {
                mxc_sdk::v1::WaitResult::Exited(code) => code,
                mxc_sdk::v1::WaitResult::TimedOut => {
                    return Err(GrepError::Sandbox(
                        "sandboxed search command timed out".to_string(),
                    ));
                }
            };
            Ok((
                exit_code,
                String::from_utf8_lossy(&res.stdout).into_owned(),
                String::from_utf8_lossy(&res.stderr).into_owned(),
            ))
        }
        ActiveGrepSandbox::AiSandbox => {
            let containment = match cfg.sandbox_containment {
                GrepSandboxContainment::Process => "process",
                GrepSandboxContainment::Bubblewrap => "bubblewrap",
                GrepSandboxContainment::Seatbelt => "seatbelt",
            };
            let policy_json = serde_json::json!({
                "containment": containment,
                "filesystem": {
                    "mount_procfs": false,
                    "readonly_paths": readonly_paths
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    "readwrite_paths": [],
                    "denied_paths": [],
                },
                "network": {
                    "egress": { "default": "deny" },
                    "ingress": { "default": "deny", "host_loopback": "deny" },
                },
                "timeout_ms": timeout_ms,
            })
            .to_string();
            let command = ai_sandbox::SandboxCommand {
                program: exe.as_os_str().to_os_string(),
                args: args.to_vec(),
                cwd,
                env: child_env.into_iter().collect(),
            };
            let req = ai_sandbox::SandboxManager::new()
                .create_exec_request_from_mxc_json(command, &policy_json)
                .map_err(|e| GrepError::Sandbox(e.to_string()))?;
            let mut child = req
                .spawn_with_stdio_in_process_group()
                .map_err(|e| GrepError::Sandbox(e.to_string()))?;
            drop(child.stdin.take());
            let output = child
                .wait_with_output()
                .map_err(|e| GrepError::Io {
                    path: exe.display().to_string(),
                    message: e.to_string(),
                })?;
            Ok((
                output.status.code().unwrap_or(2),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ))
        }
    }
}

pub fn parse_grep_output(stdout: &str) -> Vec<GrepMatch> {
    let mut out = Vec::new();
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((file, rest)) = split_match_prefix(trimmed) {
            if let Some((line_str, text)) = rest.split_once(':')
                && let Ok(line) = line_str.parse::<usize>()
            {
                out.push(GrepMatch {
                    file: file.to_string(),
                    line: Some(line),
                    text: text.to_string(),
                });
                continue;
            }
            out.push(GrepMatch {
                file: file.to_string(),
                line: None,
                text: rest.to_string(),
            });
        } else {
            out.push(GrepMatch {
                file: String::new(),
                line: None,
                text: trimmed.to_string(),
            });
        }
    }
    out
}

fn split_match_prefix(line: &str) -> Option<(&str, &str)> {
    // Handle Windows drive letter prefix like `C:\foo:10:bar`.
    let search_start = if line.as_bytes().get(1) == Some(&b':') {
        2
    } else {
        0
    };
    let rel_idx = line[search_start..].find(':')?;
    let idx = search_start + rel_idx;
    Some((&line[..idx], &line[idx + 1..]))
}

// ── `--save` RST directive + table header generator ───────────────────────────

pub struct SaveDirectiveSpec<'a> {
    pub pattern: &'a str,
    pub tool: SearchTool,
    pub conf: Option<&'a Path>,
    pub path: Option<&'a Path>,
    pub include_static: bool,
    pub include_build: bool,
    pub include_drafts: bool,
    pub include_downloads: bool,
    pub extra_args: &'a [String],
    pub header_rows: usize,
    pub matches: &'a [GrepMatch],
}

/// Generate a `.. sphinxgrep::` directive block containing an RST grid table
/// header, `header_rows` sample/header rows, and a `...` continuation row that
/// is replaced when the Sphinx directive runs.
pub fn format_saved_directive(spec: &SaveDirectiveSpec<'_>) -> String {
    let mut out = format!(".. sphinxgrep:: {}\n", spec.pattern);
    out.push_str(&format!("   :tool: {}\n", spec.tool.subcommand_name()));
    out.push_str("   :format: table\n");
    if let Some(conf) = spec.conf {
        out.push_str(&format!("   :conf: {}\n", conf.to_string_lossy().replace('\\', "/")));
    }
    if let Some(path) = spec.path {
        out.push_str(&format!("   :path: {}\n", path.to_string_lossy().replace('\\', "/")));
    }
    if spec.include_static {
        out.push_str("   :include-static:\n");
    }
    if spec.include_build {
        out.push_str("   :include-build:\n");
    }
    if spec.include_drafts {
        out.push_str("   :include-drafts:\n");
    }
    if spec.include_downloads {
        out.push_str("   :include-downloads:\n");
    }
    if !spec.extra_args.is_empty() {
        out.push_str(&format!("   :args: {}\n", spec.extra_args.join(" ")));
    }
    out.push_str(&format!("   :header-rows: {}\n", spec.header_rows));
    out.push('\n');

    // Build table header + `header_rows` rows + continuation row.
    let mut rows: Vec<[String; 3]> = Vec::new();
    for m in spec.matches.iter().take(spec.header_rows) {
        rows.push([
            sanitize_grid_cell(&m.file),
            m.line.map_or_else(|| "-".into(), |l| l.to_string()),
            sanitize_grid_cell(&m.text),
        ]);
    }
    while rows.len() < spec.header_rows {
        rows.push(["<file>".into(), "<line>".into(), "<match>".into()]);
    }
    rows.push(["...".into(), "...".into(), "...".into()]);

    let mut w0 = "File".len();
    let mut w1 = "Line".len();
    let mut w2 = "Match".len();
    for row in &rows {
        w0 = w0.max(row[0].chars().count());
        w1 = w1.max(row[1].chars().count());
        w2 = w2.max(row[2].chars().count());
    }

    let dash_rule = format!(
        "   +{}+{}+{}+\n",
        "-".repeat(w0 + 2),
        "-".repeat(w1 + 2),
        "-".repeat(w2 + 2)
    );
    let eq_rule = format!(
        "   +{}+{}+{}+\n",
        "=".repeat(w0 + 2),
        "=".repeat(w1 + 2),
        "=".repeat(w2 + 2)
    );

    out.push_str(&dash_rule);
    out.push_str(&format!(
        "   | {:<w0$} | {:<w1$} | {:<w2$} |\n",
        "File", "Line", "Match"
    ));
    out.push_str(&eq_rule);
    for row in &rows {
        out.push_str(&format!(
            "   | {:<w0$} | {:<w1$} | {:<w2$} |\n",
            row[0], row[1], row[2]
        ));
        out.push_str(&dash_rule);
    }
    out
}

fn sanitize_grid_cell(raw: &str) -> String {
    let collapsed: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "\\|");
    if collapsed.chars().count() > 80 {
        let prefix: String = collapsed.chars().take(77).collect();
        format!("{prefix}...")
    } else {
        collapsed
    }
}

/// Format live search matches for Sphinx directive expansion (`.. sphinxgrep::`).
pub fn format_directive_expansion(
    matches: &[GrepMatch],
    raw_stdout: &str,
    format: GrepDirectiveFormat,
    limit: Option<usize>,
) -> String {
    match format {
        GrepDirectiveFormat::Table => {
            let mut out = String::from(".. list-table::\n   :header-rows: 1\n\n");
            out.push_str("   * - File\n     - Line\n     - Match\n");
            let selected: Vec<&GrepMatch> = match limit {
                Some(n) => matches.iter().take(n).collect(),
                None => matches.iter().collect(),
            };
            if selected.is_empty() {
                out.push_str("   * - (no matches)\n     - -\n     - -\n");
            } else {
                for m in selected {
                    let file = if m.file.is_empty() { "-" } else { &m.file };
                    let line = m.line.map_or_else(|| "-".into(), |l| l.to_string());
                    let text = m.text.trim();
                    let text = if text.is_empty() { "-" } else { text };
                    out.push_str(&format!(
                        "   * - {}\n     - {}\n     - {}\n",
                        file, line, text
                    ));
                }
            }
            out.push('\n');
            out
        }
        GrepDirectiveFormat::Text => {
            let mut out = String::from(".. code-block:: text\n\n");
            let lines: Vec<&str> = raw_stdout.lines().collect();
            let capped = match limit {
                Some(n) => &lines[..lines.len().min(n)],
                None => &lines[..],
            };
            if capped.is_empty() {
                out.push_str("   (no matches)\n");
            } else {
                for line in capped {
                    if line.is_empty() {
                        out.push('\n');
                    } else {
                        out.push_str("   ");
                        out.push_str(line);
                        out.push('\n');
                    }
                }
            }
            out.push('\n');
            out
        }
    }
}

// ── CLI entry point (`sphinxgrep` / `sg` / `sphinx-outline-rs {sg,rg,grep}`) ──

#[derive(Debug, Parser)]
#[command(
    name = "sphinxgrep",
    about = "Search Sphinx documentation with conf.py exclusions and grep/ripgrep passthrough"
)]
struct Cli {
    #[command(subcommand)]
    command: CliSubcommand,
}

#[derive(Debug, Subcommand)]
enum CliSubcommand {
    /// Search using GNU/POSIX `grep` with Sphinx conf.py exclusions.
    Grep(ToolArgs),
    /// Search using `ripgrep` (`rg`) with Sphinx conf.py exclusions.
    #[command(alias = "rg")]
    Ripgrep(ToolArgs),
    /// Search the built Sphinx searchtools index (`searchindex.js` / `searchindex.json`) if present.
    #[command(aliases = ["searchtools", "index"])]
    Searchindex(IndexSearchArgs),
    /// Search a built DocIndex artifact (`_static/docindex.json`) via docindexrs.
    #[cfg(feature = "docindex-search")]
    #[command(alias = "docindexrs")]
    Docindex(DocIndexArgs),
}

#[derive(Debug, Args)]
struct ToolArgs {
    /// Path to Sphinx conf.py (or directory containing it).
    #[arg(short = 'c', long = "conf")]
    conf: Option<PathBuf>,
    /// Sphinx documentation source directory.
    #[arg(long = "srcdir")]
    srcdir: Option<PathBuf>,
    /// Sphinx doctrees directory (helps auto-discover built searchindex / docindex).
    #[arg(long = "doctreedir")]
    doctreedir: Option<PathBuf>,
    /// Also search the built Sphinx searchtools index (`searchindex.js` / `searchindex.json`) if present.
    #[arg(long = "search-index")]
    search_index: bool,
    /// Explicit path to `searchindex.js` or `searchindex.json` (implies --search-index).
    #[arg(long = "index", value_name = "PATH")]
    index_path: Option<PathBuf>,
    /// Stemmer language for searchindex queries (defaults to conf.py language or "en").
    #[arg(long = "language")]
    language: Option<String>,
    /// Maximum hits returned per index query.
    #[arg(long = "limit")]
    limit: Option<usize>,
    /// Also search a built DocIndex artifact (`_static/docindex.json`) if present.
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex")]
    docindex: bool,
    /// Explicit path to `docindex.json` (implies --docindex).
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex-path", value_name = "PATH")]
    docindex_path: Option<PathBuf>,
    /// Optional DocIndex document type filter (e.g. sphinx_html, bibliography_entry).
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex-type")]
    docindex_type: Option<String>,
    /// Include _static (and html_static_path) directories in search.
    #[arg(long = "include-static", conflicts_with = "exclude_static")]
    include_static: bool,
    /// Exclude _static (and html_static_path) directories (default).
    #[arg(long = "exclude-static")]
    exclude_static: bool,
    /// Include _build directory in search.
    #[arg(long = "include-build", conflicts_with = "exclude_build")]
    include_build: bool,
    /// Exclude _build directory (default).
    #[arg(long = "exclude-build")]
    exclude_build: bool,
    /// Include drafts / _drafts directories in search (overrides conf.py drafts exclusions).
    #[arg(long = "include-drafts", conflicts_with = "exclude_drafts")]
    include_drafts: bool,
    /// Exclude drafts / _drafts directories (default).
    #[arg(long = "exclude-drafts")]
    exclude_drafts: bool,
    /// Include _downloads (and conf.py downloads path) directories in search.
    #[arg(long = "include-downloads", conflicts_with = "exclude_downloads")]
    include_downloads: bool,
    /// Exclude _downloads (and conf.py downloads path) directories (default).
    #[arg(long = "exclude-downloads")]
    exclude_downloads: bool,
    /// Sandbox mode for external grep/ripgrep execution (auto = on by default via MXC).
    #[arg(long = "sandbox", value_enum, default_value_t = CliGrepSandbox::Auto, conflicts_with = "no_sandbox")]
    sandbox: CliGrepSandbox,
    /// Disable sandboxing for external grep/ripgrep execution.
    #[arg(long = "no-sandbox")]
    no_sandbox: bool,
    /// Sandbox containment backend (`process`, `bubblewrap`, or `seatbelt`).
    #[arg(long = "sandbox-containment", value_enum, default_value_t = CliGrepContainment::Process)]
    sandbox_containment: CliGrepContainment,
    /// Timeout in milliseconds for sandboxed execution.
    #[arg(long = "sandbox-timeout", default_value_t = 30_000)]
    sandbox_timeout: u32,
    /// Additional read-only root allowed inside the sandbox; repeatable.
    #[arg(long = "sandbox-read-only-root", action = clap::ArgAction::Append)]
    sandbox_read_only_roots: Vec<PathBuf>,
    /// Extra environment variable allowlisted into the sandbox (`KEY=VALUE`); repeatable.
    #[arg(long = "sandbox-env", action = clap::ArgAction::Append)]
    sandbox_env: Vec<String>,
    /// Save a `.. sphinxgrep::` directive block with table header + N rows + continuation row to FILE.
    #[arg(long = "save", value_name = "RST_FILE")]
    save: Option<PathBuf>,
    /// Overwrite --save destination instead of appending.
    #[arg(long = "overwrite", requires = "save")]
    overwrite: bool,
    /// Number of preview/header rows before the continuation line when --save is used.
    #[arg(long = "header-rows", default_value_t = 1)]
    header_rows: usize,
    /// Arguments passed through to `grep` / `rg` (flags, pattern, paths).
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    passthrough: Vec<String>,
}

#[derive(Debug, Args)]
struct IndexSearchArgs {
    /// Path to Sphinx conf.py (or directory containing it).
    #[arg(short = 'c', long = "conf")]
    conf: Option<PathBuf>,
    /// Sphinx documentation source directory.
    #[arg(long = "srcdir")]
    srcdir: Option<PathBuf>,
    /// Sphinx doctrees directory.
    #[arg(long = "doctreedir")]
    doctreedir: Option<PathBuf>,
    /// Explicit path to `searchindex.js`, `searchindex.json`, or build directory.
    #[arg(long = "index", value_name = "PATH")]
    index_path: Option<PathBuf>,
    /// Stemmer language for searchindex queries (defaults to conf.py language or "en").
    #[arg(long = "language")]
    language: Option<String>,
    /// Maximum hits to return.
    #[arg(long = "limit")]
    limit: Option<usize>,
    /// Emit hits as JSON instead of `file:line:text`.
    #[arg(long = "json")]
    json: bool,
    /// Also search a built DocIndex artifact (`_static/docindex.json`) if present.
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex")]
    docindex: bool,
    /// Explicit path to `docindex.json` (implies --docindex).
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex-path", value_name = "PATH")]
    docindex_path: Option<PathBuf>,
    /// Optional DocIndex document type filter.
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex-type")]
    docindex_type: Option<String>,
    /// Save a `.. sphinxgrep::` directive block to FILE.
    #[arg(long = "save", value_name = "RST_FILE")]
    save: Option<PathBuf>,
    /// Overwrite --save destination instead of appending.
    #[arg(long = "overwrite", requires = "save")]
    overwrite: bool,
    /// Number of preview/header rows before the continuation line when --save is used.
    #[arg(long = "header-rows", default_value_t = 1)]
    header_rows: usize,
    /// Search query terms.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    query: Vec<String>,
}

#[cfg(feature = "docindex-search")]
#[derive(Debug, Args)]
struct DocIndexArgs {
    /// Path to Sphinx conf.py (or directory containing it).
    #[arg(short = 'c', long = "conf")]
    conf: Option<PathBuf>,
    /// Sphinx documentation source directory.
    #[arg(long = "srcdir")]
    srcdir: Option<PathBuf>,
    /// Sphinx doctrees directory.
    #[arg(long = "doctreedir")]
    doctreedir: Option<PathBuf>,
    /// Explicit path to `_static/docindex.json` or build directory.
    #[arg(long = "index", alias = "docindex-path", value_name = "PATH")]
    index_path: Option<PathBuf>,
    /// Filter by document type (e.g. sphinx_html, sphinx_rst, bibliography_entry).
    #[arg(long = "type", alias = "docindex-type")]
    doc_type: Option<String>,
    /// Maximum hits to return.
    #[arg(long = "limit", default_value_t = 20)]
    limit: usize,
    /// Emit hits as JSON instead of `file:line:text`.
    #[arg(long = "json")]
    json: bool,
    /// Save a `.. sphinxgrep::` directive block to FILE.
    #[arg(long = "save", value_name = "RST_FILE")]
    save: Option<PathBuf>,
    /// Overwrite --save destination instead of appending.
    #[arg(long = "overwrite", requires = "save")]
    overwrite: bool,
    /// Number of preview/header rows before the continuation line when --save is used.
    #[arg(long = "header-rows", default_value_t = 1)]
    header_rows: usize,
    /// Search query terms.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    query: Vec<String>,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum, Default)]
enum CliGrepSandbox {
    #[default]
    Auto,
    Mxc,
    #[value(alias = "ai_sandbox")]
    AiSandbox,
    Off,
}

impl From<CliGrepSandbox> for GrepSandboxMode {
    fn from(value: CliGrepSandbox) -> Self {
        match value {
            CliGrepSandbox::Auto => Self::Auto,
            CliGrepSandbox::Mxc => Self::Mxc,
            CliGrepSandbox::AiSandbox => Self::AiSandbox,
            CliGrepSandbox::Off => Self::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum, Default)]
enum CliGrepContainment {
    #[default]
    Process,
    Bubblewrap,
    Seatbelt,
}

impl From<CliGrepContainment> for GrepSandboxContainment {
    fn from(value: CliGrepContainment) -> Self {
        match value {
            CliGrepContainment::Process => Self::Process,
            CliGrepContainment::Bubblewrap => Self::Bubblewrap,
            CliGrepContainment::Seatbelt => Self::Seatbelt,
        }
    }
}

pub fn run_cli_from_env() -> ExitCode {
    let argv: Vec<String> = std::env::args().collect();
    run_cli_with_args(&argv)
}

pub fn run_cli_with_args(argv: &[String]) -> ExitCode {
    let cli = match Cli::try_parse_from(argv) {
        Ok(cli) => cli,
        Err(err) => {
            let ok = matches!(
                err.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            );
            let _ = err.print();
            return if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            };
        }
    };

    let (
        tool,
        conf,
        srcdir,
        save,
        overwrite,
        header_rows,
        passthrough,
        json_out,
        cfg,
    ) = match cli.command {
        CliSubcommand::Grep(a) => {
            let mut sandbox_env = Vec::new();
            for entry in &a.sandbox_env {
                let Some((k, v)) = entry.split_once('=') else {
                    eprintln!("sphinxgrep: invalid --sandbox-env {entry:?}; expected KEY=VALUE");
                    return ExitCode::from(2);
                };
                sandbox_env.push((k.to_string(), v.to_string()));
            }
            let save_mode = a.save.is_some();
            let cfg = GrepCommandConfig {
                tool: SearchTool::Grep,
                conf: a.conf.clone(),
                srcdir: a.srcdir.clone(),
                doctreedir: a.doctreedir.clone(),
                include_static: a.include_static && !a.exclude_static,
                include_build: a.include_build && !a.exclude_build,
                include_drafts: a.include_drafts && !a.exclude_drafts,
                include_downloads: a.include_downloads && !a.exclude_downloads,
                passthrough_args: a.passthrough.clone(),
                executable_override: None,
                machine_format: save_mode,
                search_index: a.search_index || a.index_path.is_some(),
                index_path: a.index_path.clone(),
                index_language: a.language.clone(),
                index_limit: a.limit,
                #[cfg(feature = "docindex-search")]
                docindex: a.docindex || a.docindex_path.is_some(),
                #[cfg(feature = "docindex-search")]
                docindex_path: a.docindex_path.clone(),
                #[cfg(feature = "docindex-search")]
                docindex_type: a.docindex_type.clone(),
                sandbox: if a.no_sandbox {
                    GrepSandboxMode::Off
                } else {
                    a.sandbox.into()
                },
                sandbox_containment: a.sandbox_containment.into(),
                sandbox_timeout_ms: a.sandbox_timeout,
                sandbox_read_only_roots: a.sandbox_read_only_roots.clone(),
                sandbox_environment: sandbox_env,
            };
            (
                SearchTool::Grep,
                a.conf,
                a.srcdir,
                a.save,
                a.overwrite,
                a.header_rows,
                a.passthrough,
                false,
                cfg,
            )
        }
        CliSubcommand::Ripgrep(a) => {
            let mut sandbox_env = Vec::new();
            for entry in &a.sandbox_env {
                let Some((k, v)) = entry.split_once('=') else {
                    eprintln!("sphinxgrep: invalid --sandbox-env {entry:?}; expected KEY=VALUE");
                    return ExitCode::from(2);
                };
                sandbox_env.push((k.to_string(), v.to_string()));
            }
            let save_mode = a.save.is_some();
            let cfg = GrepCommandConfig {
                tool: SearchTool::Ripgrep,
                conf: a.conf.clone(),
                srcdir: a.srcdir.clone(),
                doctreedir: a.doctreedir.clone(),
                include_static: a.include_static && !a.exclude_static,
                include_build: a.include_build && !a.exclude_build,
                include_drafts: a.include_drafts && !a.exclude_drafts,
                include_downloads: a.include_downloads && !a.exclude_downloads,
                passthrough_args: a.passthrough.clone(),
                executable_override: None,
                machine_format: save_mode,
                search_index: a.search_index || a.index_path.is_some(),
                index_path: a.index_path.clone(),
                index_language: a.language.clone(),
                index_limit: a.limit,
                #[cfg(feature = "docindex-search")]
                docindex: a.docindex || a.docindex_path.is_some(),
                #[cfg(feature = "docindex-search")]
                docindex_path: a.docindex_path.clone(),
                #[cfg(feature = "docindex-search")]
                docindex_type: a.docindex_type.clone(),
                sandbox: if a.no_sandbox {
                    GrepSandboxMode::Off
                } else {
                    a.sandbox.into()
                },
                sandbox_containment: a.sandbox_containment.into(),
                sandbox_timeout_ms: a.sandbox_timeout,
                sandbox_read_only_roots: a.sandbox_read_only_roots.clone(),
                sandbox_environment: sandbox_env,
            };
            (
                SearchTool::Ripgrep,
                a.conf,
                a.srcdir,
                a.save,
                a.overwrite,
                a.header_rows,
                a.passthrough,
                false,
                cfg,
            )
        }
        CliSubcommand::Searchindex(a) => {
            let cfg = GrepCommandConfig {
                tool: SearchTool::SearchIndex,
                conf: a.conf.clone(),
                srcdir: a.srcdir.clone(),
                doctreedir: a.doctreedir.clone(),
                passthrough_args: a.query.clone(),
                machine_format: true,
                search_index: true,
                index_path: a.index_path.clone(),
                index_language: a.language.clone(),
                index_limit: a.limit,
                #[cfg(feature = "docindex-search")]
                docindex: a.docindex || a.docindex_path.is_some(),
                #[cfg(feature = "docindex-search")]
                docindex_path: a.docindex_path.clone(),
                #[cfg(feature = "docindex-search")]
                docindex_type: a.docindex_type.clone(),
                ..Default::default()
            };
            (
                SearchTool::SearchIndex,
                a.conf,
                a.srcdir,
                a.save,
                a.overwrite,
                a.header_rows,
                a.query,
                a.json,
                cfg,
            )
        }
        #[cfg(feature = "docindex-search")]
        CliSubcommand::Docindex(a) => {
            let cfg = GrepCommandConfig {
                tool: SearchTool::DocIndex,
                conf: a.conf.clone(),
                srcdir: a.srcdir.clone(),
                doctreedir: a.doctreedir.clone(),
                passthrough_args: a.query.clone(),
                machine_format: true,
                index_path: a.index_path.clone(),
                index_limit: Some(a.limit),
                docindex: true,
                docindex_path: a.index_path.clone(),
                docindex_type: a.doc_type.clone(),
                ..Default::default()
            };
            (
                SearchTool::DocIndex,
                a.conf,
                a.srcdir,
                a.save,
                a.overwrite,
                a.header_rows,
                a.query,
                a.json,
                cfg,
            )
        }
    };

    let save_mode = save.is_some();
    let exec = match run_grep(&cfg) {
        Ok(res) => res,
        Err(err) => {
            eprintln!("sphinxgrep: {err}");
            return ExitCode::from(2);
        }
    };

    if let Some(save_path) = save.as_deref() {
        if exec.exit_code > 1 {
            if !exec.stderr.is_empty() {
                eprint!("{}", exec.stderr);
            }
            return ExitCode::from(exec.exit_code as u8);
        }
        let positionals = extract_positional_paths(tool, &passthrough);
        let pattern = if matches!(tool, SearchTool::Grep | SearchTool::Ripgrep) {
            positionals.first().cloned().unwrap_or_default()
        } else {
            positionals.join(" ")
        };
        let search_path = if matches!(tool, SearchTool::Grep | SearchTool::Ripgrep) {
            positionals.get(1).map(PathBuf::from)
        } else {
            None
        };
        let extra_args: Vec<String> = passthrough
            .iter()
            .filter(|a| a.starts_with('-') && *a != "-")
            .cloned()
            .collect();
        let block = format_saved_directive(&SaveDirectiveSpec {
            pattern: &pattern,
            tool,
            conf: conf.as_deref(),
            path: search_path.as_deref().or(srcdir.as_deref()),
            include_static: cfg.include_static,
            include_build: cfg.include_build,
            include_drafts: cfg.include_drafts,
            include_downloads: cfg.include_downloads,
            extra_args: &extra_args,
            header_rows,
            matches: &exec.matches,
        });
        if let Some(parent) = save_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            if let Err(err) = fs::create_dir_all(parent) {
                eprintln!("sphinxgrep: failed to create {}: {err}", parent.display());
                return ExitCode::from(2);
            }
        }
        let content = if !overwrite && save_path.is_file() {
            let mut existing = fs::read_to_string(save_path).unwrap_or_default();
            if !existing.is_empty() && !existing.ends_with('\n') {
                existing.push('\n');
            }
            if !existing.is_empty() {
                existing.push('\n');
            }
            existing.push_str(&block);
            existing
        } else {
            block
        };
        if let Err(err) = fs::write(save_path, content) {
            eprintln!("sphinxgrep: failed to write {}: {err}", save_path.display());
            return ExitCode::from(2);
        }
    }

    if json_out {
        let json_matches: Vec<serde_json::Value> = exec
            .matches
            .iter()
            .map(|m| {
                serde_json::json!({
                    "file": m.file,
                    "line": m.line,
                    "text": m.text,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json_matches).unwrap_or_else(|_| "[]".into())
        );
    } else if !exec.stdout.is_empty() {
        print!("{}", exec.stdout);
    }
    if !exec.stderr.is_empty() {
        eprint!("{}", exec.stderr);
    }

    if save_mode && exec.exit_code == 1 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(exec.exit_code.clamp(0, 255) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_search_query_handles_regexp_flags() {
        assert_eq!(
            extract_search_query(SearchTool::Grep, &["-e".into(), "foo".into()]),
            "foo"
        );
        assert_eq!(
            extract_search_query(SearchTool::Ripgrep, &["--regexp".into(), "bar".into()]),
            "bar"
        );
        assert_eq!(
            extract_search_query(SearchTool::Ripgrep, &["--regexp=baz".into()]),
            "baz"
        );
    }

    #[test]
    fn run_cli_covers_invalid_sandbox_env_no_sandbox_json_and_save_append() {
        assert_eq!(
            run_cli_with_args(&[
                "sg".into(),
                "grep".into(),
                "--sandbox-env".into(),
                "MISSING_EQ".into(),
                "q".into(),
            ]),
            ExitCode::from(2)
        );
        assert_eq!(
            run_cli_with_args(&[
                "sg".into(),
                "ripgrep".into(),
                "--sandbox-env".into(),
                "MISSING_EQ".into(),
                "q".into(),
            ]),
            ExitCode::from(2)
        );
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("docs");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("conf.py"),
            "html_static_path = 'static_str'\nhtml_extra_path = 'extra_str'\n",
        )
        .unwrap();
        std::fs::write(src.join("index.rst"), "Alpha\n=====\n\nhello_token\n").unwrap();

        assert_eq!(
            run_cli_with_args(&[
                "sg".into(),
                "grep".into(),
                "--no-sandbox".into(),
                "--srcdir".into(),
                src.to_str().unwrap().into(),
                "--exclude-drafts".into(),
                "--exclude-downloads".into(),
                "no_such_pattern_xyz".into(),
            ]),
            ExitCode::from(1)
        );

        // Missing searchindex with SearchIndex subcommand returns non-zero cleanly.
        let code = run_cli_with_args(&[
            "sg".into(),
            "searchindex".into(),
            "--srcdir".into(),
            src.to_str().unwrap().into(),
            "--json".into(),
            "hello".into(),
        ]);
        assert_ne!(code, ExitCode::SUCCESS);

        // Save append without trailing newline on existing file.
        let save_file = dir.path().join("saved/out.rst");
        std::fs::create_dir_all(save_file.parent().unwrap()).unwrap();
        std::fs::write(&save_file, "initial").unwrap();
        let _ = run_cli_with_args(&[
            "sg".into(),
            "grep".into(),
            "--no-sandbox".into(),
            "--srcdir".into(),
            src.to_str().unwrap().into(),
            "--save".into(),
            save_file.to_str().unwrap().into(),
            "hello_token".into(),
        ]);
        let saved_text = std::fs::read_to_string(&save_file).unwrap();
        assert!(saved_text.starts_with("initial\n"));
    }

    #[test]
    fn run_index_queries_and_resolve_executable_cover_missing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = GrepCommandConfig {
            tool: SearchTool::SearchIndex,
            srcdir: Some(dir.path().to_path_buf()),
            ..Default::default()
        };
        let ctx = ConfContext {
            srcdir: dir.path().to_path_buf(),
            conf_path: None,
            exclude_patterns: vec![],
            static_dirs: vec![],
            download_dirs: vec![],
            language: "en".into(),
        };
        let (_matches, _out, err, found) =
            run_index_queries(&cfg, &ctx, "q", true, false).unwrap();
        assert!(!found);
        assert!(err.contains("no Sphinx searchtools index"));

        let missing_exe = dir.path().join("missing-grep");
        assert!(resolve_tool(SearchTool::Grep, Some(&missing_exe)).is_err());
    }
}
