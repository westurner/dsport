//! `leanblueprint-rs` CLI command model and execution handlers.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Parser, Subcommand};

pub use docutilsrs::pdf::{
    PdfBackend, RatexPreflightReport, TexProcessRunner,
    preflight_tex_for_ratex as preflight_print_tex_for_ratex,
};

use crate::cache::{BuildRequest, build_blueprint_site};
use crate::schema::{BlueprintError, Severity, import_leanarchitect_dir, validate_snapshot};
use crate::status::export_lean_decls;

pub trait ProcessRunner {
    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<String, BlueprintError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemProcessRunner;

impl ProcessRunner for SystemProcessRunner {
    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<String, BlueprintError> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let output = cmd.output().map_err(|e| BlueprintError::Io {
            path: cwd
                .unwrap_or_else(|| Path::new(program))
                .display()
                .to_string(),
            message: format!("failed to run {program}: {e}"),
        })?;
        if !output.status.success() {
            return Err(BlueprintError::Io {
                path: cwd
                    .unwrap_or_else(|| Path::new(program))
                    .display()
                    .to_string(),
                message: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

struct TexRunnerAdapter<'a>(&'a dyn ProcessRunner);

impl TexProcessRunner for TexRunnerAdapter<'_> {
    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<String, docutilsrs::pdf::PdfError> {
        self.0
            .run(program, args, cwd)
            .map_err(|e| docutilsrs::pdf::PdfError {
                path: program.to_string(),
                message: e.to_string(),
            })
    }
}

#[derive(Debug, Parser)]
#[command(name = "leanblueprint-rs", about = "Lean 4 blueprint builder in Rust")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Run `lake build :blueprintJson` in a Lake workspace.
    Extract {
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Validate LeanArchitect `:blueprintJson` files for cycles and missing dependencies.
    Validate {
        #[arg(long, default_value = ".lake/build/blueprint/module")]
        json_dir: PathBuf,
    },
    /// Build incremental blueprint HTML, dependency graph, and optional doc-gen4 API pages.
    Web {
        #[arg(long, default_value = ".lake/build/blueprint/module")]
        json_dir: PathBuf,
        #[arg(long)]
        content_tex: Option<PathBuf>,
        #[arg(long)]
        docgen_sqlite: Option<PathBuf>,
        #[arg(long, default_value = "blueprint/web")]
        outdir: PathBuf,
        #[arg(long, default_value = ".lake/build/leanblueprintrs-cache.json")]
        cache_manifest: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// Export `lean_decls` and optionally invoke `lake exe checkdecls`.
    Checkdecls {
        #[arg(long, default_value = ".lake/build/blueprint/module")]
        json_dir: PathBuf,
        #[arg(long, default_value = "lean_decls")]
        out: PathBuf,
        #[arg(long)]
        run_lake: bool,
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Build PDF via `latexmk` (TeX Live default), `ratex`, or `tectonic`.
    Pdf {
        #[arg(long, default_value = "blueprint/src/print.tex")]
        print_tex: PathBuf,
        #[arg(long, default_value = "blueprint/print")]
        outdir: PathBuf,
        #[arg(long, value_enum, default_value_t = PdfBackend::Latexmk)]
        pdf_backend: PdfBackend,
    },
    /// Run validate + web (and optional extract).
    All {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long, default_value = ".lake/build/blueprint/module")]
        json_dir: PathBuf,
        #[arg(long)]
        content_tex: Option<PathBuf>,
        #[arg(long)]
        docgen_sqlite: Option<PathBuf>,
        #[arg(long, default_value = "blueprint/web")]
        outdir: PathBuf,
        #[arg(long, default_value = ".lake/build/leanblueprintrs-cache.json")]
        cache_manifest: PathBuf,
        #[arg(long)]
        extract: bool,
    },
    /// Serve a generated blueprint web directory over HTTP.
    Serve {
        #[arg(long, default_value = "blueprint/web")]
        dir: PathBuf,
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 8000)]
        port: u16,
        /// Optional bounded request count (useful for automated tests).
        #[arg(long)]
        max_requests: Option<usize>,
    },
}

pub fn run_cli(cli: Cli) -> Result<String, BlueprintError> {
    run_cli_with_runner(cli, &SystemProcessRunner)
}

pub fn run_cli_with_runner(cli: Cli, runner: &dyn ProcessRunner) -> Result<String, BlueprintError> {
    match cli.command {
        Commands::Extract { project } => {
            runner.run("lake", &["build".into(), ":blueprintJson".into()], Some(&project))
        }
        Commands::Validate { json_dir } => {
            let mut snapshot = import_leanarchitect_dir(&json_dir, None)?;
            let diags = validate_snapshot(&mut snapshot);
            let errors = diags
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count();
            if errors > 0 {
                return Err(BlueprintError::Validation(errors));
            }
            Ok(format!(
                "validated {} blueprint nodes ({} warnings/info)",
                snapshot.nodes.len(),
                diags.len()
            ))
        }
        Commands::Web {
            json_dir,
            content_tex,
            docgen_sqlite,
            outdir,
            cache_manifest,
            force,
        } => {
            let report = build_blueprint_site(&BuildRequest {
                blueprint_json_dir: json_dir,
                content_tex,
                docgen_sqlite,
                outdir,
                cache_manifest,
                toolchain: None,
                force_rebuild: force,
            })?;
            Ok(format!(
                "built {} nodes (rebuilt {}, cached {}, cache_hit={})",
                report.snapshot.nodes.len(),
                report.stats.rebuilt_modules,
                report.stats.cached_modules,
                report.stats.hit
            ))
        }
        Commands::Checkdecls {
            json_dir,
            out,
            run_lake: invoke_lake,
            project,
        } => {
            let snapshot = import_leanarchitect_dir(&json_dir, None)?;
            let text = export_lean_decls(&snapshot);
            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(|e| BlueprintError::Io {
                    path: parent.display().to_string(),
                    message: e.to_string(),
                })?;
            }
            std::fs::write(&out, &text).map_err(|e| BlueprintError::Io {
                path: out.display().to_string(),
                message: e.to_string(),
            })?;
            if invoke_lake {
                runner.run("lake", &["exe".into(), "checkdecls".into()], Some(&project))?;
            }
            Ok(format!(
                "wrote {} declarations to {}",
                text.lines().count(),
                out.display()
            ))
        }
        Commands::Pdf {
            print_tex,
            outdir,
            pdf_backend,
        } => {
            let adapter = TexRunnerAdapter(runner);
            docutilsrs::pdf::compile_tex_to_pdf_with_runner(
                &print_tex,
                &outdir,
                pdf_backend,
                &adapter,
            )
            .map_err(|e| BlueprintError::Io {
                path: e.path,
                message: e.message,
            })
        }
        Commands::All {
            project,
            json_dir,
            content_tex,
            docgen_sqlite,
            outdir,
            cache_manifest,
            extract,
        } => {
            if extract {
                runner.run("lake", &["build".into(), ":blueprintJson".into()], Some(&project))?;
            }
            let report = build_blueprint_site(&BuildRequest {
                blueprint_json_dir: json_dir,
                content_tex,
                docgen_sqlite,
                outdir,
                cache_manifest,
                toolchain: None,
                force_rebuild: false,
            })?;
            let error_count = report
                .snapshot
                .diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count();
            if error_count > 0 {
                return Err(BlueprintError::Validation(error_count));
            }
            Ok(format!(
                "validated and built {} nodes",
                report.snapshot.nodes.len()
            ))
        }
        Commands::Serve {
            dir,
            host,
            port,
            max_requests,
        } => {
            let addr = format!("{host}:{port}");
            let bound = serve_directory(&dir, &addr, max_requests, |_| {})?;
            Ok(format!("served {} on http://{bound}", dir.display()))
        }
    }
}

/// Start a minimal static HTTP server for a generated blueprint web directory.
/// When `max_requests` is `Some(n)`, stops cleanly after handling `n` HTTP
/// connections; `on_ready` receives the bound [`SocketAddr`] (supporting port 0).
pub fn serve_directory<F>(
    dir: &Path,
    bind_addr: &str,
    max_requests: Option<usize>,
    on_ready: F,
) -> Result<SocketAddr, BlueprintError>
where
    F: FnOnce(SocketAddr),
{
    serve_directory_boxed(dir, bind_addr, max_requests, Box::new(on_ready))
}

fn serve_directory_boxed(
    dir: &Path,
    bind_addr: &str,
    max_requests: Option<usize>,
    on_ready: Box<dyn FnOnce(SocketAddr) + '_>,
) -> Result<SocketAddr, BlueprintError> {
    let root = dir.canonicalize().map_err(|e| BlueprintError::Io {
        path: dir.display().to_string(),
        message: e.to_string(),
    })?;
    if !root.is_dir() {
        return Err(BlueprintError::Io {
            path: root.display().to_string(),
            message: "serve root is not a directory".to_string(),
        });
    }
    let listener = TcpListener::bind(bind_addr).map_err(|e| BlueprintError::Io {
        path: bind_addr.to_string(),
        message: e.to_string(),
    })?;
    let local_addr = listener.local_addr().map_err(|e| BlueprintError::Io {
        path: bind_addr.to_string(),
        message: e.to_string(),
    })?;
    on_ready(local_addr);

    let mut handled = 0usize;
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            break;
        };
        let mut reader = BufReader::new(stream.try_clone().map_err(|e| BlueprintError::Io {
            path: root.display().to_string(),
            message: e.to_string(),
        })?);
        let mut req_line = String::new();
        let _ = reader.read_line(&mut req_line);
        let raw_path = req_line.split_whitespace().nth(1).unwrap_or("/");
        let clean_rel = raw_path
            .split('?')
            .next()
            .unwrap_or("/")
            .trim_start_matches('/');
        let rel = if clean_rel.is_empty() {
            "index.html"
        } else {
            clean_rel
        };

        let response = if rel.contains("..") {
            http_error(400, "Bad Request")
        } else {
            let candidate = root.join(rel);
            match candidate.canonicalize() {
                Ok(canonical) if canonical.starts_with(&root) && canonical.is_file() => {
                    match std::fs::read(&canonical) {
                        Ok(body) => http_ok(content_type_for(&canonical), &body),
                        Err(_) => http_error(500, "Internal Server Error"),
                    }
                }
                _ => http_error(404, "Not Found"),
            }
        };
        let _ = stream.write_all(&response);
        let _ = stream.flush();

        handled += 1;
        if let Some(limit) = max_requests
            && handled >= limit
        {
            break;
        }
    }
    Ok(local_addr)
}

fn content_type_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some(
            "txt" | "py" | "lean" | "rs" | "tex" | "rst" | "md" | "toml" | "yaml" | "yml" | "sh"
            | "c" | "h" | "cpp" | "hpp",
        ) => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn http_ok(content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    head.extend_from_slice(body);
    head
}

fn http_error(code: u16, reason: &str) -> Vec<u8> {
    let body = format!("{code} {reason}\n");
    format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}
