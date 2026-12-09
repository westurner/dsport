//! `sphinx-outline-rs` — CLI utility to dump graph outlines of Sphinx
//! doctree filenames, autodoc/apidoc source trees, and LSP `DocumentSymbol`
//! hierarchies (to stdout, grep/rg-style output, or a report on disk).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use sphinxdocrs::outline::{
    OutlineFormat, OutlineKind, OutlineRequest, format_outline, generate_outline,
    write_outline_report,
};
use sphinxdocrs::source_analysis::SourceLanguage;
use sphinxdocrs::source_docs::config::SourceSandboxMode;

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

#[derive(Debug, Clone, Copy, ValueEnum, Default)]
enum CliSandbox {
    #[default]
    Off,
    TrustedLocal,
    ProtectedLsp,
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

#[derive(Debug, Parser)]
#[command(
    name = "sphinx-outline-rs",
    about = "Dump Sphinx doctree filenames, autodoc/apidoc source graphs, and LSP symbol trees"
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
    /// Optional external language server executable for live LSP symbol trees.
    #[arg(long = "lsp-server")]
    lsp_server: Option<String>,
    /// Literal argument token passed to --lsp-server; repeat as needed.
    #[arg(long = "lsp-arg", action = clap::ArgAction::Append)]
    lsp_args: Vec<String>,
    /// Sandbox mode for --lsp-server.
    #[arg(long = "lsp-sandbox", value_enum, default_value_t = CliSandbox::Off)]
    lsp_sandbox: CliSandbox,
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
        lsp_sandbox: args.lsp_sandbox.into(),
        lsp_timeout_ms: args.lsp_timeout,
        lsp_read_only_roots: args.lsp_read_only_roots,
        lsp_sandbox_environment,
    };

    let format = args
        .format
        .map(OutlineFormat::from)
        .or_else(|| args.output.as_deref().and_then(OutlineFormat::infer_from_path))
        .unwrap_or(OutlineFormat::Tree);

    let report = generate_outline(&request).map_err(|e| e.to_string())?;
    if let Some(output_path) = args.output.as_deref() {
        write_outline_report(&report, format, output_path).map_err(|e| e.to_string())?;
    }
    if !(args.quiet && args.output.is_some()) {
        let rendered = format_outline(&report, format).map_err(|e| e.to_string())?;
        print!("{rendered}");
    }
    Ok(())
}
