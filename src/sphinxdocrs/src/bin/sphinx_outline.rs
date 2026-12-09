//! `sphinx-outline-rs` — CLI utility to dump graph outlines of Sphinx
//! doctree filenames, autodoc/apidoc source trees, and LSP `DocumentSymbol`
//! hierarchies (to stdout, grep/rg-style output, or a report on disk).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use sphinxdocrs::outline::{
    OutlineFormat, OutlineKind, OutlineRequest, OutlineSearchRequest, default_baseline_path,
    default_lsp_sandbox_mode, diff_outline_since_last_build, format_outline,
    format_outline_search, generate_outline, save_outline_baseline, search_outline_indexes,
    write_outline_report, write_outline_search_report,
};
use sphinxdocrs::source_analysis::SourceLanguage;
use sphinxdocrs::source_docs::config::{
    MxcLspContainment, SourceSandboxEngine, SourceSandboxMode,
};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliKind {
    All,
    Doctrees,
    Autodoc,
    Apidoc,
    Lsp,
}

impl From<CliKind> for OutlineKind {
    fn from(value: CliKind) -> Self {
        match value {
            CliKind::All => Self::All,
            CliKind::Doctrees => Self::Doctrees,
            CliKind::Autodoc | CliKind::Apidoc => Self::Autodoc,
            CliKind::Lsp => Self::Lsp,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliFormat {
    Tree,
    Grep,
    Rg,
    Json,
    Yaml,
    Yml,
    Markdown,
    Rst,
}

impl From<CliFormat> for OutlineFormat {
    fn from(value: CliFormat) -> Self {
        match value {
            CliFormat::Tree => Self::Tree,
            CliFormat::Grep | CliFormat::Rg => Self::Grep,
            CliFormat::Json => Self::Json,
            CliFormat::Yaml | CliFormat::Yml => Self::Yaml,
            CliFormat::Markdown => Self::Markdown,
            CliFormat::Rst => Self::Rst,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliLanguage {
    Auto,
    Python,
    Rust,
    Lean,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliSandbox {
    Off,
    TrustedLocal,
    ProtectedLsp,
}

impl Default for CliSandbox {
    fn default() -> Self {
        match default_lsp_sandbox_mode() {
            SourceSandboxMode::Off => Self::Off,
            SourceSandboxMode::TrustedLocal => Self::TrustedLocal,
            SourceSandboxMode::ProtectedLsp => Self::ProtectedLsp,
        }
    }
}

impl From<CliSandbox> for SourceSandboxMode {
    fn from(value: CliSandbox) -> Self {
        match value {
            CliSandbox::Off => Self::Off,
            CliSandbox::TrustedLocal => Self::TrustedLocal,
            CliSandbox::ProtectedLsp => Self::ProtectedLsp,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum, Default)]
enum CliSandboxEngine {
    #[default]
    Mxc,
    #[value(alias = "ai_sandbox")]
    AiSandbox,
}

impl From<CliSandboxEngine> for SourceSandboxEngine {
    fn from(value: CliSandboxEngine) -> Self {
        match value {
            CliSandboxEngine::Mxc => Self::Mxc,
            CliSandboxEngine::AiSandbox => Self::AiSandbox,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum, Default)]
enum CliSandboxContainment {
    #[default]
    Process,
    Bubblewrap,
    Seatbelt,
}

impl From<CliSandboxContainment> for MxcLspContainment {
    fn from(value: CliSandboxContainment) -> Self {
        match value {
            CliSandboxContainment::Process => Self::Process,
            CliSandboxContainment::Bubblewrap => Self::Bubblewrap,
            CliSandboxContainment::Seatbelt => Self::Seatbelt,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "sphinx-outline-rs",
    about = "Dump Sphinx doctree filenames, autodoc/apidoc source graphs, and LSP symbol trees",
    after_help = "Subcommands:\n  diff [PATH] [OPTS]        Show outline changes since the last build (or saved baseline)\n  search <QUERY> [OPTS]     Search Sphinx searchtools index (and docindex when enabled)\n  searchindex [ARGS...]     Pass through to sphinxgrep searchindex\n  sg [ARGS...]              Pass through to sphinxgrep\n  rg [ARGS...]              Pass through to sphinxgrep ripgrep\n  grep [ARGS...]            Pass through to sphinxgrep grep"
)]
struct Args {
    /// Root path (docs srcdir, doctrees dir, or code root). Defaults to current directory.
    #[arg(value_name = "PATH")]
    path: Option<PathBuf>,
    /// Which outline(s) to dump: all, doctrees, autodoc (or apidoc), or lsp.
    #[arg(long, value_enum, default_value_t = CliKind::All)]
    kind: CliKind,
    /// Output format: tree, grep/rg, json, yaml/yml, markdown, or rst.
    #[arg(short = 'f', long, value_enum)]
    format: Option<CliFormat>,
    /// Search Sphinx searchtools index (searchindex.js/json) if present (and docindex with feature).
    #[arg(long = "search", value_name = "QUERY")]
    search: Option<String>,
    /// Explicit path to `searchindex.js` or `searchindex.json`.
    #[arg(long = "index", value_name = "PATH")]
    index_path: Option<PathBuf>,
    /// Stemmer language for searchtools queries (defaults to conf.py language or "en").
    #[arg(long = "search-language")]
    search_language: Option<String>,
    /// Maximum hits returned by --search.
    #[arg(long = "limit")]
    limit: Option<usize>,
    /// Also search a built DocIndex artifact (`_static/docindex.json`) if present.
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex")]
    docindex: bool,
    /// Explicit path to `_static/docindex.json` (implies --docindex).
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex-path", value_name = "PATH")]
    docindex_path: Option<PathBuf>,
    /// Optional DocIndex document type filter.
    #[cfg(feature = "docindex-search")]
    #[arg(long = "docindex-type")]
    docindex_type: Option<String>,
    /// Sphinx documentation source directory (containing conf.py / index.rst).
    #[arg(long)]
    srcdir: Option<PathBuf>,
    /// Sphinx doctrees directory (containing environment.json / *.doctree).
    #[arg(long)]
    doctreedir: Option<PathBuf>,
    /// Source code root for autodoc/apidoc and LSP symbol extraction.
    #[arg(long)]
    source_root: Option<PathBuf>,
    /// Language filter for autodoc/apidoc and LSP extraction.
    #[arg(long, value_enum, default_value_t = CliLanguage::Auto)]
    language: CliLanguage,
    /// Maximum traversal depth (0 = root only).
    #[arg(long)]
    max_depth: Option<usize>,
    /// Case-insensitive substring filter on docnames, paths, kinds, or symbols.
    #[arg(long)]
    filter: Option<String>,
    /// Include hidden toctree entries.
    #[arg(long)]
    include_hidden: bool,
    /// Include private declarations/modules.
    #[arg(long)]
    include_private: bool,
    /// Write the formatted report to disk at PATH.
    #[arg(short = 'o', long = "output", value_name = "PATH")]
    output: Option<PathBuf>,
    /// Suppress stdout when --output is given.
    #[arg(short = 'q', long)]
    quiet: bool,
    /// Compare the current outline against the last build (or --baseline).
    #[arg(long)]
    diff: bool,
    /// Include diffstat summary when --diff or `diff` is used.
    #[arg(long)]
    stat: bool,
    /// Explicit outline JSON baseline file for --diff (defaults to <doctreedir>/.sphinxdocrs-outline.json or environment.json).
    #[arg(long, value_name = "PATH")]
    baseline: Option<PathBuf>,
    /// Save the current outline JSON baseline to <doctreedir>/.sphinxdocrs-outline.json (or --baseline).
    #[arg(long = "save-baseline")]
    save_baseline: bool,
    /// Optional external language server executable for live LSP symbol trees.
    #[arg(long = "lsp-server")]
    lsp_server: Option<String>,
    /// Literal argument token passed to --lsp-server; repeat as needed.
    #[arg(long = "lsp-arg", action = clap::ArgAction::Append)]
    lsp_args: Vec<String>,
    /// Sandbox mode for --lsp-server (defaults to protected-lsp when `source-sandbox` is enabled).
    #[arg(long = "lsp-sandbox", value_enum, default_value_t = CliSandbox::default(), conflicts_with = "no_sandbox")]
    lsp_sandbox: CliSandbox,
    /// Disable sandboxing for --lsp-server.
    #[arg(long = "no-sandbox")]
    no_sandbox: bool,
    /// Sandbox engine for protected-lsp (`mxc` or `ai-sandbox`).
    #[arg(long = "lsp-sandbox-engine", value_enum, default_value_t = CliSandboxEngine::Mxc)]
    lsp_sandbox_engine: CliSandboxEngine,
    /// Sandbox containment backend for protected-lsp (`process`, `bubblewrap`, or `seatbelt`).
    #[arg(long = "lsp-sandbox-containment", value_enum, default_value_t = CliSandboxContainment::Process)]
    lsp_sandbox_containment: CliSandboxContainment,
    /// Timeout in milliseconds for --lsp-server requests.
    #[arg(long = "lsp-timeout", default_value_t = 30_000)]
    lsp_timeout: u64,
    /// Read-only root passed to protected-lsp; repeat as needed.
    #[arg(long = "lsp-read-only-root", action = clap::ArgAction::Append)]
    lsp_read_only_roots: Vec<PathBuf>,
    /// Environment allowlist entry for protected-lsp in KEY=VALUE form.
    #[arg(long = "lsp-sandbox-env", action = clap::ArgAction::Append)]
    lsp_sandbox_env: Vec<String>,
}

fn main() -> ExitCode {
    let raw_argv: Vec<String> = std::env::args().collect();
    if let Some(sub) = raw_argv.get(1).map(String::as_str) {
        match sub {
            "sg" => {
                let mut forwarded = Vec::with_capacity(raw_argv.len());
                forwarded.push("sphinxgrep".to_string());
                forwarded.extend(raw_argv.iter().skip(2).cloned());
                return sphinxdocrs::grep::run_cli_with_args(&forwarded);
            }
            "rg" => {
                let mut forwarded = Vec::with_capacity(raw_argv.len() + 1);
                forwarded.push("sphinxgrep".to_string());
                forwarded.push("ripgrep".to_string());
                forwarded.extend(raw_argv.iter().skip(2).cloned());
                return sphinxdocrs::grep::run_cli_with_args(&forwarded);
            }
            "grep" => {
                let mut forwarded = Vec::with_capacity(raw_argv.len() + 1);
                forwarded.push("sphinxgrep".to_string());
                forwarded.push("grep".to_string());
                forwarded.extend(raw_argv.iter().skip(2).cloned());
                return sphinxdocrs::grep::run_cli_with_args(&forwarded);
            }
            "searchindex" | "searchtools" => {
                let mut forwarded = Vec::with_capacity(raw_argv.len() + 1);
                forwarded.push("sphinxgrep".to_string());
                forwarded.push("searchindex".to_string());
                forwarded.extend(raw_argv.iter().skip(2).cloned());
                return sphinxdocrs::grep::run_cli_with_args(&forwarded);
            }
            #[cfg(feature = "docindex-search")]
            "docindex" | "docindexrs" => {
                let mut forwarded = Vec::with_capacity(raw_argv.len() + 1);
                forwarded.push("sphinxgrep".to_string());
                forwarded.push("docindex".to_string());
                forwarded.extend(raw_argv.iter().skip(2).cloned());
                return sphinxdocrs::grep::run_cli_with_args(&forwarded);
            }
            "search" => {
                let mut rewritten = Vec::with_capacity(raw_argv.len() + 1);
                rewritten.push(raw_argv[0].clone());
                if let Some(q) = raw_argv.get(2)
                    && !q.starts_with('-')
                {
                    rewritten.push("--search".to_string());
                    rewritten.push(q.clone());
                    rewritten.extend(raw_argv.iter().skip(3).cloned());
                } else {
                    rewritten.extend(raw_argv.iter().skip(2).cloned());
                }
                let args = match Args::try_parse_from(&rewritten) {
                    Ok(a) => a,
                    Err(err) => {
                        let ok = matches!(
                            err.kind(),
                            clap::error::ErrorKind::DisplayHelp
                                | clap::error::ErrorKind::DisplayVersion
                        );
                        let _ = err.print();
                        return if ok {
                            ExitCode::SUCCESS
                        } else {
                            ExitCode::from(2)
                        };
                    }
                };
                return match run(args) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(err) => {
                        eprintln!("sphinx-outline-rs: {err}");
                        ExitCode::FAILURE
                    }
                };
            }
            "diff" => {
                let mut rewritten = Vec::with_capacity(raw_argv.len() + 1);
                rewritten.push(raw_argv[0].clone());
                rewritten.push("--diff".to_string());
                rewritten.extend(raw_argv.iter().skip(2).cloned());
                let args = match Args::try_parse_from(&rewritten) {
                    Ok(a) => a,
                    Err(err) => {
                        let ok = matches!(
                            err.kind(),
                            clap::error::ErrorKind::DisplayHelp
                                | clap::error::ErrorKind::DisplayVersion
                        );
                        let _ = err.print();
                        return if ok {
                            ExitCode::SUCCESS
                        } else {
                            ExitCode::from(2)
                        };
                    }
                };
                return match run(args) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(err) => {
                        eprintln!("sphinx-outline-rs: {err}");
                        ExitCode::FAILURE
                    }
                };
            }
            _ => {}
        }
    }

    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("sphinx-outline-rs: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    let mut doctreedir = args.doctreedir;
    let mut srcdir = args.srcdir;
    let mut source_root = args.source_root;

    if let Some(root) = args.path {
        let is_doctree_dir = root.join("environment.json").is_file()
            || root
                .read_dir()
                .ok()
                .is_some_and(|mut rd| {
                    rd.any(|e| {
                        e.ok()
                            .is_some_and(|f| f.path().extension().is_some_and(|x| x == "doctree"))
                    })
                });
        if is_doctree_dir && doctreedir.is_none() {
            doctreedir = Some(root.clone());
        }
        if (root.join("conf.py").is_file() || root.join("index.rst").is_file()) && srcdir.is_none()
        {
            srcdir = Some(root.clone());
        }
        if source_root.is_none() {
            source_root = Some(root);
        }
    }

    let language = match args.language {
        CliLanguage::Auto => None,
        CliLanguage::Python => Some(SourceLanguage::Python),
        CliLanguage::Rust => Some(SourceLanguage::Rust),
        CliLanguage::Lean => Some(SourceLanguage::Lean),
    };

    let lsp_server = args.lsp_server.map(|exe| {
        let mut argv = vec![exe];
        argv.extend(args.lsp_args);
        argv
    });
    let mut lsp_sandbox_environment = Vec::new();
    for entry in args.lsp_sandbox_env {
        let (k, v) = entry
            .split_once('=')
            .ok_or_else(|| format!("invalid --lsp-sandbox-env {entry:?}; expected KEY=VALUE"))?;
        lsp_sandbox_environment.push((k.to_string(), v.to_string()));
    }

    let request = OutlineRequest {
        kind: args.kind.into(),
        srcdir,
        doctreedir,
        source_root,
        language,
        max_depth: args.max_depth,
        include_hidden: args.include_hidden,
        include_private: args.include_private,
        filter: args.filter,
        lsp_server,
        lsp_sandbox: if args.no_sandbox {
            SourceSandboxMode::Off
        } else {
            args.lsp_sandbox.into()
        },
        lsp_sandbox_engine: args.lsp_sandbox_engine.into(),
        lsp_sandbox_containment: args.lsp_sandbox_containment.into(),
        lsp_timeout_ms: args.lsp_timeout,
        lsp_read_only_roots: args.lsp_read_only_roots,
        lsp_sandbox_environment,
    };

    let format = args
        .format
        .map(OutlineFormat::from)
        .or_else(|| args.output.as_deref().and_then(OutlineFormat::infer_from_path))
        .unwrap_or(OutlineFormat::Tree);

    if let Some(query) = args.search {
        #[cfg(feature = "docindex-search")]
        let use_docindex = args.docindex || args.docindex_path.is_some();
        let search_req = OutlineSearchRequest {
            query,
            srcdir: request.srcdir.clone().or_else(|| request.source_root.clone()),
            doctreedir: request.doctreedir.clone(),
            index_path: args.index_path,
            language: args.search_language,
            limit: args.limit,
            use_searchtools: true,
            #[cfg(feature = "docindex-search")]
            use_docindex,
            #[cfg(feature = "docindex-search")]
            docindex_path: args.docindex_path,
            #[cfg(feature = "docindex-search")]
            docindex_type: args.docindex_type,
        };
        let search_report = search_outline_indexes(&search_req).map_err(|e| e.to_string())?;
        if let Some(output_path) = args.output.as_deref() {
            write_outline_search_report(&search_report, format, output_path)
                .map_err(|e| e.to_string())?;
        }
        if !(args.quiet && args.output.is_some()) {
            let rendered = format_outline_search(&search_report, format).map_err(|e| e.to_string())?;
            print!("{rendered}");
        }
        return Ok(());
    }

    if args.diff {
        let diff = diff_outline_since_last_build(&request, format, args.baseline.as_deref())
            .map_err(|e| e.to_string())?;
        let mut rendered = String::new();
        if args.stat && !diff.stat.is_empty() {
            rendered.push_str(&diff.stat);
        }
        if !diff.outdated_sources.is_empty() {
            rendered.push_str(&format!(
                "Outdated source file(s) since last build ({}): {}\n",
                diff.baseline_source,
                diff.outdated_sources.join(", ")
            ));
        }
        if diff.patch.is_empty() {
            if rendered.is_empty() {
                rendered.push_str("No outline changes since last build.\n");
            }
        } else {
            rendered.push_str(&diff.patch);
        }
        if let Some(output_path) = args.output.as_deref() {
            if let Some(parent) = output_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
            {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(output_path, &rendered).map_err(|e| e.to_string())?;
        }
        if !(args.quiet && args.output.is_some()) {
            print!("{rendered}");
        }
        if args.save_baseline {
            let current = generate_outline(&request).map_err(|e| e.to_string())?;
            let target = args
                .baseline
                .unwrap_or_else(|| default_baseline_path(&request));
            save_outline_baseline(&current, &target).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }

    let report = generate_outline(&request).map_err(|e| e.to_string())?;
    if args.save_baseline {
        let target = args
            .baseline
            .unwrap_or_else(|| default_baseline_path(&request));
        save_outline_baseline(&report, &target).map_err(|e| e.to_string())?;
    }
    if let Some(output_path) = args.output.as_deref() {
        write_outline_report(&report, format, output_path).map_err(|e| e.to_string())?;
    }
    if !(args.quiet && args.output.is_some()) {
        let rendered = format_outline(&report, format).map_err(|e| e.to_string())?;
        print!("{rendered}");
    }
    Ok(())
}
