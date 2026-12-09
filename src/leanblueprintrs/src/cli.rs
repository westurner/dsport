//! `leanblueprint-rs` CLI command model and execution handlers.

use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Parser, Subcommand};

use crate::cache::{BuildRequest, build_blueprint_site};
use crate::schema::{BlueprintError, Severity, import_leanarchitect_dir, validate_snapshot};
use crate::status::export_lean_decls;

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
    /// Build PDF via `latexmk` (TeX Live default; Ratex spike deferred).
    Pdf {
        #[arg(long, default_value = "blueprint/src/print.tex")]
        print_tex: PathBuf,
        #[arg(long, default_value = "blueprint/print")]
        outdir: PathBuf,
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
}

pub fn run_cli(cli: Cli) -> Result<String, BlueprintError> {
    match cli.command {
        Commands::Extract { project } => run_lake(&project, &["build", ":blueprintJson"]),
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
                run_lake(&project, &["exe", "checkdecls"])?;
            }
            Ok(format!(
                "wrote {} declarations to {}",
                text.lines().count(),
                out.display()
            ))
        }
        Commands::Pdf { print_tex, outdir } => run_latexmk(&print_tex, &outdir),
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
                run_lake(&project, &["build", ":blueprintJson"])?;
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
    }
}

fn run_lake(project: &Path, args: &[&str]) -> Result<String, BlueprintError> {
    let output = Command::new("lake")
        .args(args)
        .current_dir(project)
        .output()
        .map_err(|e| BlueprintError::Io {
            path: project.display().to_string(),
            message: format!("failed to run lake: {e}"),
        })?;
    if !output.status.success() {
        return Err(BlueprintError::Io {
            path: project.display().to_string(),
            message: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn run_latexmk(print_tex: &Path, outdir: &Path) -> Result<String, BlueprintError> {
    let output = Command::new("latexmk")
        .arg("-xelatex")
        .arg(format!("-outdir={}", outdir.display()))
        .arg(print_tex)
        .output()
        .map_err(|e| BlueprintError::Io {
            path: print_tex.display().to_string(),
            message: format!("failed to run latexmk: {e}"),
        })?;
    if !output.status.success() {
        return Err(BlueprintError::Io {
            path: print_tex.display().to_string(),
            message: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(format!("built PDF in {}", outdir.display()))
}
