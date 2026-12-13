//! TeX-to-PDF compilation backends (`latexmk`, `ratex`, `tectonic`) shared across
//! `docutilsrs`, `leanblueprintrs`, and `sphinxdocrs`.

use std::path::Path;
#[cfg(feature = "tectonic")]
use std::path::PathBuf;
use std::process::Command;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfError {
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PDF build failed at {}: {}", self.path, self.message)
    }
}

impl std::error::Error for PdfError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PdfBackend {
    #[default]
    Latexmk,
    Ratex,
    Tectonic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RatexPreflightReport {
    pub packages_detected: Vec<String>,
    pub has_local_macros: bool,
    pub compatible_candidate: bool,
}

/// Inspect a `.tex` entrypoint (e.g. `print.tex`) for LaTeX packages
/// (`unicode-math`, `expl3`, `mathtools`, `hyperref`, `geometry`) and local
/// `\input{...}` / `macros/` macros prior to running `ratex`.
pub fn preflight_tex_for_ratex(tex_path: &Path) -> Result<RatexPreflightReport, PdfError> {
    let text = std::fs::read_to_string(tex_path).map_err(|e| PdfError {
        path: tex_path.display().to_string(),
        message: e.to_string(),
    })?;
    let mut packages = Vec::new();
    for pkg in ["unicode-math", "expl3", "mathtools", "hyperref", "geometry"] {
        if text.contains(pkg) {
            packages.push(pkg.to_string());
        }
    }
    let has_local_macros = text.contains("\\input{") || text.contains("macros/");
    let compatible_candidate = !text.contains("\\write18");
    Ok(RatexPreflightReport {
        packages_detected: packages,
        has_local_macros,
        compatible_candidate,
    })
}

pub trait TexProcessRunner {
    fn run(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<String, PdfError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemTexRunner;

impl TexProcessRunner for SystemTexRunner {
    fn run(&self, program: &str, args: &[String], cwd: Option<&Path>) -> Result<String, PdfError> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let output = cmd.output().map_err(|e| PdfError {
            path: cwd
                .unwrap_or_else(|| Path::new(program))
                .display()
                .to_string(),
            message: format!("failed to run {program}: {e}"),
        })?;
        if !output.status.success() {
            return Err(PdfError {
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

#[cfg(feature = "tectonic")]
pub fn in_tree_tectonic_manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tectonic/Cargo.toml")
}

/// Compile a `.tex` file to PDF using the selected [`PdfBackend`] and system runner.
pub fn compile_tex_to_pdf(
    tex_path: &Path,
    outdir: &Path,
    backend: PdfBackend,
) -> Result<String, PdfError> {
    compile_tex_to_pdf_with_runner(tex_path, outdir, backend, &SystemTexRunner)
}

/// Compile a `.tex` file to PDF using an explicit [`TexProcessRunner`].
pub fn compile_tex_to_pdf_with_runner(
    tex_path: &Path,
    outdir: &Path,
    backend: PdfBackend,
    runner: &dyn TexProcessRunner,
) -> Result<String, PdfError> {
    match backend {
        PdfBackend::Latexmk => {
            runner.run(
                "latexmk",
                &[
                    "-xelatex".into(),
                    format!("-outdir={}", outdir.display()),
                    tex_path.to_string_lossy().into_owned(),
                ],
                None,
            )?;
            Ok(format!("built PDF with latexmk in {}", outdir.display()))
        }
        PdfBackend::Ratex => {
            let preflight = preflight_tex_for_ratex(tex_path)?;
            if !preflight.compatible_candidate {
                return Err(PdfError {
                    path: tex_path.display().to_string(),
                    message: "tex source uses \\write18 which is unsupported by Ratex".into(),
                });
            }
            runner.run(
                "ratex",
                &[
                    "--engine".into(),
                    "xelatex".into(),
                    "--outdir".into(),
                    outdir.to_string_lossy().into_owned(),
                    tex_path.to_string_lossy().into_owned(),
                ],
                None,
            )?;
            Ok(format!(
                "built PDF with ratex in {} (packages: {})",
                outdir.display(),
                preflight.packages_detected.join(", ")
            ))
        }
        PdfBackend::Tectonic => run_tectonic_pdf(tex_path, outdir, runner),
    }
}

#[cfg(any(feature = "tectonic", feature = "tectonic_cli"))]
fn run_tectonic_pdf(
    tex_path: &Path,
    outdir: &Path,
    runner: &dyn TexProcessRunner,
) -> Result<String, PdfError> {
    let args = vec![
        "-X".into(),
        "compile".into(),
        tex_path.to_string_lossy().into_owned(),
        "--outdir".into(),
        outdir.to_string_lossy().into_owned(),
    ];
    match runner.run("tectonic", &args, None) {
        Ok(_) => Ok(format!("built PDF with tectonic in {}", outdir.display())),
        Err(first_err) => {
            #[cfg(feature = "tectonic")]
            {
                return run_tectonic_fallback(
                    outdir,
                    args,
                    runner,
                    first_err,
                    &in_tree_tectonic_manifest(),
                );
            }
            #[cfg(not(feature = "tectonic"))]
            {
                Err(first_err)
            }
        }
    }
}

#[cfg(feature = "tectonic")]
fn run_tectonic_fallback(
    outdir: &Path,
    args: Vec<String>,
    runner: &dyn TexProcessRunner,
    first_err: PdfError,
    manifest: &Path,
) -> Result<String, PdfError> {
    if manifest.is_file() {
        let mut cargo_args = vec![
            "run".into(),
            "--manifest-path".into(),
            manifest.to_string_lossy().into_owned(),
            "--".into(),
        ];
        cargo_args.extend(args);
        runner.run("cargo", &cargo_args, None)?;
        return Ok(format!(
            "built PDF with src/tectonic in {}",
            outdir.display()
        ));
    }
    Err(first_err)
}

#[cfg(not(any(feature = "tectonic", feature = "tectonic_cli")))]
fn run_tectonic_pdf(
    tex_path: &Path,
    _outdir: &Path,
    _runner: &dyn TexProcessRunner,
) -> Result<String, PdfError> {
    Err(PdfError {
        path: tex_path.display().to_string(),
        message: "tectonic PDF backend requires compiling docutilsrs with `--features tectonic_cli` or `--features tectonic`"
            .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct RecordingRunner {
        calls: RefCell<Vec<(String, Vec<String>)>>,
    }

    impl TexProcessRunner for RecordingRunner {
        fn run(
            &self,
            program: &str,
            args: &[String],
            _cwd: Option<&Path>,
        ) -> Result<String, PdfError> {
            self.calls
                .borrow_mut()
                .push((program.to_string(), args.to_vec()));
            Ok("ok".into())
        }
    }

    #[test]
    fn pdf_backends_cover_latexmk_ratex_and_tectonic_with_preflight_and_errors() {
        let tmp = std::env::temp_dir().join(format!("docutilsrs_pdf_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let tex = tmp.join("print.tex");
        std::fs::write(
            &tex,
            "\\usepackage{unicode-math}\n\\usepackage{expl3}\n\\usepackage{mathtools}\n\\usepackage{hyperref}\n\\usepackage{geometry}\n\\input{macros/print.tex}\n",
        )
        .unwrap();

        let preflight = preflight_tex_for_ratex(&tex).unwrap();
        assert_eq!(
            preflight.packages_detected,
            vec!["unicode-math", "expl3", "mathtools", "hyperref", "geometry"]
        );
        assert!(preflight.has_local_macros);
        assert!(preflight.compatible_candidate);

        let plain_tex = tmp.join("plain.tex");
        std::fs::write(&plain_tex, "\\documentclass{article}\n").unwrap();
        let plain_pf = preflight_tex_for_ratex(&plain_tex).unwrap();
        assert!(plain_pf.packages_detected.is_empty());
        assert!(!plain_pf.has_local_macros);

        let macros_tex = tmp.join("macros_only.tex");
        std::fs::write(&macros_tex, "% uses macros/common.tex\n").unwrap();
        assert!(
            preflight_tex_for_ratex(&macros_tex)
                .unwrap()
                .has_local_macros
        );

        assert!(preflight_tex_for_ratex(&tmp.join("missing.tex")).is_err());

        let unsafe_tex = tmp.join("unsafe.tex");
        std::fs::write(&unsafe_tex, "\\write18{id}\n").unwrap();
        let runner = RecordingRunner {
            calls: RefCell::new(Vec::new()),
        };

        assert_eq!(PdfBackend::default(), PdfBackend::Latexmk);
        assert!(
            compile_tex_to_pdf_with_runner(&tex, &tmp, PdfBackend::Latexmk, &runner)
                .unwrap()
                .contains("latexmk")
        );
        assert!(
            compile_tex_to_pdf_with_runner(&tex, &tmp, PdfBackend::Ratex, &runner)
                .unwrap()
                .contains("ratex")
        );
        assert!(
            compile_tex_to_pdf_with_runner(&unsafe_tex, &tmp, PdfBackend::Ratex, &runner).is_err()
        );
        assert!(
            compile_tex_to_pdf_with_runner(
                &tmp.join("missing.tex"),
                &tmp,
                PdfBackend::Ratex,
                &runner
            )
            .is_err()
        );

        let tectonic_res =
            compile_tex_to_pdf_with_runner(&tex, &tmp, PdfBackend::Tectonic, &runner);
        #[cfg(any(feature = "tectonic", feature = "tectonic_cli"))]
        {
            assert!(tectonic_res.unwrap().contains("tectonic"));

            #[cfg(feature = "tectonic")]
            struct FallbackRunner;
            #[cfg(feature = "tectonic")]
            impl TexProcessRunner for FallbackRunner {
                fn run(
                    &self,
                    program: &str,
                    _args: &[String],
                    _cwd: Option<&Path>,
                ) -> Result<String, PdfError> {
                    if program == "tectonic" {
                        Err(PdfError {
                            path: "tectonic".into(),
                            message: "missing binary".into(),
                        })
                    } else {
                        Ok("ok".into())
                    }
                }
            }
            #[cfg(feature = "tectonic")]
            let fallback_res =
                compile_tex_to_pdf_with_runner(&tex, &tmp, PdfBackend::Tectonic, &FallbackRunner);
            #[cfg(feature = "tectonic")]
            assert!(fallback_res.unwrap().contains("src/tectonic"));
            #[cfg(feature = "tectonic")]
            {
                let first_err = PdfError {
                    path: "tectonic".into(),
                    message: "missing binary".into(),
                };
                let missing_manifest = tmp.join("missing/Cargo.toml");
                let fallback_err = run_tectonic_fallback(
                    &tmp,
                    Vec::new(),
                    &runner,
                    first_err.clone(),
                    &missing_manifest,
                )
                .unwrap_err();
                assert_eq!(fallback_err, first_err);
            }
            #[cfg(all(feature = "tectonic_cli", not(feature = "tectonic")))]
            {
                struct FailingRunner;
                impl TexProcessRunner for FailingRunner {
                    fn run(
                        &self,
                        _program: &str,
                        _args: &[String],
                        _cwd: Option<&Path>,
                    ) -> Result<String, PdfError> {
                        Err(PdfError {
                            path: "tectonic".into(),
                            message: "missing binary".into(),
                        })
                    }
                }
                let fallback_res = compile_tex_to_pdf_with_runner(
                    &tex,
                    &tmp,
                    PdfBackend::Tectonic,
                    &FailingRunner,
                );
                assert!(fallback_res.is_err());
            }
        }
        #[cfg(not(any(feature = "tectonic", feature = "tectonic_cli")))]
        {
            assert!(tectonic_res.is_err());
        }

        // Exercise SystemTexRunner success, non-zero exit, missing executable, and PdfError Display.
        assert!(SystemTexRunner.run("true", &[], None).is_ok());
        assert!(SystemTexRunner.run("false", &[], Some(&tmp)).is_err());
        let missing_err = SystemTexRunner
            .run("/definitely/missing/tex-engine", &[], None)
            .unwrap_err();
        assert!(missing_err.to_string().contains("PDF build failed"));

        // Exercise public compile_tex_to_pdf wrapper (fails cleanly if latexmk absent in container).
        let _ = compile_tex_to_pdf(&tex, &tmp, PdfBackend::Latexmk);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
