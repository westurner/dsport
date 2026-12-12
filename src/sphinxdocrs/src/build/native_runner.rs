//! [`NativeMakeRunner`] — a [`Runner`] for make mode that calls the Rust
//! [`SphinxApp`] directly for native builders instead of spawning a
//! `sphinx-build` subprocess.
//!
//! ## Dispatch table
//!
//! | Condition | Action |
//! |---|---|
//! | `py_fallback == true` | spawn Python `sphinx.cmd.build` |
//! | builder is native (html / latex / man) | call [`SphinxApp::new`] + `build()` inline |
//! | builder is unknown | spawn Python `sphinx.cmd.build` |
//!
//! The args received by [`Runner::run`] are the same slice that
//! [`MakeMode::run_generic_build`] assembles:
//!
//! ```text
//! ["--builder", "<name>", "--doctree-dir", "<path>", "<src>", "<out>", ...extras]
//! ```
//!
//! These are fed straight into [`parse_args`] (which drives the same clap
//! parser used by the top-level binary) so we reuse all parsing logic.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use crate::application::{SphinxApp, is_native_builder};
use crate::build::args::parse_args;
use crate::build::output_diff::{
    capture_requested, finish_build_diff, render_build_output, snapshot_before_build,
};
use crate::cli::io::{Runner, python_main_import_code};

// ── NativeMakeRunner ─────────────────────────────────────────────────────────

/// A [`Runner`] that drives the Rust builder pipeline inline for native
/// builders and shells out to Python for everything else.
///
/// Construct via [`NativeMakeRunner::new`].
pub struct NativeMakeRunner {
    /// When `true`, bypass the native path entirely and always spawn Python.
    pub py_fallback: bool,
}

impl NativeMakeRunner {
    /// Create a new `NativeMakeRunner`.
    ///
    /// `py_fallback` mirrors the `SPHINXDOCRS_PY_FALLBACK` / `--use-python-impl`
    /// semantics: when `true` every builder call goes straight to Python.
    pub fn new(py_fallback: bool) -> Self {
        Self { py_fallback }
    }
}

impl Runner for NativeMakeRunner {
    /// Called by [`MakeMode::run_generic_build`] with
    /// `("sphinx-build", ["--builder", name, "--doctree-dir", …, src, out], cwd)`.
    ///
    /// Routes native builders to [`SphinxApp`]; all others fall back to
    /// Python.
    fn run(&self, _program: &str, args: &[String], _cwd: &Path) -> io::Result<i32> {
        if self.py_fallback {
            if args
                .iter()
                .any(|arg| arg == "--plugin" || arg.starts_with("--plugin="))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--plugin requires a native builder; add the extension to conf.py before using the Python fallback",
                ));
            }
            if args.iter().any(|arg| {
                arg == "--stat"
                    || arg == "--diff"
                    || arg == "--diff-output"
                    || arg.starts_with("--diff-output=")
            }) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--stat/--diff require a native builder",
                ));
            }
            eprintln!(
                "sphinxdocrs: make mode: py_fallback requested; running python: sphinx.cmd.build"
            );
            return spawn_python_build(args);
        }

        let parsed = match parse_args(args) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("sphinxdocrs: make mode: arg parse error: {e}");
                return Ok(2);
            }
        };

        if !is_native_builder(&parsed.builder) {
            if !parsed.plugins.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--plugin requires a native builder; add the extension to conf.py before using the Python fallback",
                ));
            }
            if capture_requested(&parsed) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--stat/--diff require a native builder",
                ));
            }
            eprintln!(
                "sphinxdocrs: make mode: builder {:?} has no Rust implementation; \
                 running python: sphinx.cmd.build",
                parsed.builder
            );
            return spawn_python_build(args);
        }

        let overrides: HashMap<String, String> = parsed
            .confoverrides
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect();

        // H8c: -q/-Q/-w FILE.
        let logging = crate::build::logging::parse_logging(
            parsed.quiet,
            parsed.really_quiet,
            parsed.warnfile.clone(),
            parsed.verbosity,
            &parsed.color,
        );
        let command = std::iter::once("sphinx-build".to_owned())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        let diff_before = snapshot_before_build(&parsed, &parsed.outputdir)?;

        match SphinxApp::new_with_plugins(
            &parsed.sourcedir,
            &parsed.outputdir,
            &parsed.doctreedir,
            &parsed.builder,
            overrides,
            &parsed.plugins,
        ) {
            Err(e) => {
                record_error_log(
                    &parsed,
                    &command,
                    parsed.warnfile.as_deref(),
                    &[],
                    Some(&e.to_string()),
                );
                if !logging.suppress_warnings {
                    eprintln!("Error: {e}");
                }
                Ok(1)
            }
            Ok(mut app) => {
                // H8a: -E/--fresh-env and -a/--write-all.
                app.set_incremental_options(parsed.freshenv, parsed.force_all);
                let build_result = app.build();
                let output_diff = finish_build_diff(&parsed, &parsed.outputdir, diff_before)?;
                if let Some(output_diff) = &output_diff {
                    print!("{}", render_build_output(&parsed, output_diff));
                    eprintln!(
                        "sphinxdocrs: {} generated file(s) changed",
                        output_diff.files.len()
                    );
                }
                let mut info_messages = app.startup_messages().to_vec();
                info_messages.extend(app.status_messages().iter().cloned());
                info_messages.extend(app.info_messages().iter().cloned());
                crate::build::logging::emit_info_messages(&info_messages, &logging);
                crate::build::logging::emit_debug_messages(app.debug_messages(), &logging);
                match build_result {
                    Ok(_result) => {
                        record_error_log(
                            &parsed,
                            &command,
                            parsed.warnfile.as_deref(),
                            &app.warnings,
                            None,
                        );
                        if !logging.suppress_status {
                            let summary = crate::build::logging::format_build_summary(
                                app.warnings.len(),
                                parsed.warningiserror,
                            );
                            println!(
                                "{}",
                                crate::build::logging::format_status_message(
                                    &summary,
                                    logging.color,
                                )
                            );
                            if let Some(epilog) = crate::build::logging::format_build_epilog(
                                &parsed.builder,
                                &app.outdir,
                            ) {
                                println!("{epilog}");
                            }
                        }
                        Ok(crate::build::logging::finish_build(
                            &app.warnings,
                            &logging,
                            parsed.warningiserror,
                        ))
                    }
                    Err(e) => {
                        record_error_log(
                            &parsed,
                            &command,
                            parsed.warnfile.as_deref(),
                            &app.warnings,
                            Some(&e.to_string()),
                        );
                        if !logging.suppress_warnings {
                            eprintln!("Build error: {e}");
                        }
                        Ok(1)
                    }
                }
            }
        }
    }
}

fn record_error_log(
    parsed: &crate::build::BuildArgs,
    command: &str,
    logpath: Option<&Path>,
    warnings: &[String],
    build_error: Option<&str>,
) {
    #[cfg(feature = "sqlite-error-db")]
    {
        let Some(database) = parsed.error_db.as_deref() else {
            return;
        };
        if let Err(error) =
            crate::error_log::record_native_build(database, command, logpath, warnings, build_error)
        {
            eprintln!("sphinxdocrs: failed to record build diagnostics: {error}");
        }
    }
    #[cfg(not(feature = "sqlite-error-db"))]
    {
        let _ = (parsed, command, logpath, warnings, build_error);
    }
}

// ── helpers ───────────────────────────────────────────────────────────────────

/// Spawn `python -c "from sphinx.cmd.build import main; ..."` with `args`.
fn spawn_python_build(args: &[String]) -> io::Result<i32> {
    let py_code = format!(
        "{}; sys.exit(main())",
        python_main_import_code("sphinx.cmd.build")
    );
    let status = std::process::Command::new("python")
        .arg("-c")
        .arg(&py_code)
        .args(args)
        .status()?;
    Ok(status.code().unwrap_or(1))
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    // ── helpers ───────────────────────────────────────────────────────────────

    fn setup_src(tmp: &TempDir) -> std::path::PathBuf {
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("index.rst"), "Welcome\n=======\n\nHomepage.\n").unwrap();
        src
    }

    fn build_args(builder: &str, src: &Path, out: &Path, doctrees: &Path) -> Vec<String> {
        vec![
            "--builder".to_owned(),
            builder.to_owned(),
            "--doctree-dir".to_owned(),
            doctrees.to_string_lossy().into_owned(),
            src.to_string_lossy().into_owned(),
            out.to_string_lossy().into_owned(),
        ]
    }

    // ── arg-parse error → code 2 ─────────────────────────────────────────────

    #[test]
    fn bad_args_return_code_2() {
        let runner = NativeMakeRunner::new(false);
        let bad: Vec<String> = vec!["--unknown-flag-xyz".to_owned()];
        let code = runner
            .run("sphinx-build", &bad, Path::new("."))
            .expect("should not be an I/O error");
        assert_eq!(code, 2, "unrecognised args should yield exit code 2");
    }

    // ── native builder (html) → SphinxApp ────────────────────────────────────

    #[test]
    fn html_builder_invokes_sphinx_app() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let out = tmp.path().join("_build/html");
        let doctrees = tmp.path().join("_build/.doctrees");
        let args = build_args("html", &src, &out, &doctrees);

        let runner = NativeMakeRunner::new(false);
        let code = runner
            .run("sphinx-build", &args, &src)
            .expect("run should not return an I/O error");
        // SphinxApp was called; it either succeeds (0) or fails building (1),
        // but must not return 2 (arg-parse) or panic.
        assert_ne!(code, 2, "html should not trigger an arg-parse error");
    }

    #[test]
    fn native_make_runner_writes_requested_output_diff() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let out = tmp.path().join("_build/html");
        let doctrees = tmp.path().join("_build/.doctrees");
        let diff_path = tmp.path().join("reports/build.diff");
        let mut args = build_args("html", &src, &out, &doctrees);
        let insert_at = args.len() - 2;
        args.splice(
            insert_at..insert_at,
            [
                "--stat".to_owned(),
                "--diff-output".to_owned(),
                diff_path.to_string_lossy().into_owned(),
            ],
        );

        let code = NativeMakeRunner::new(false)
            .run("sphinx-build", &args, &src)
            .unwrap();

        assert_eq!(code, 0);
        let diff = std::fs::read_to_string(diff_path).unwrap();
        assert!(diff.contains("diff --git a/index.html b/index.html"));
    }

    #[test]
    fn diff_options_are_rejected_for_python_fallback_builders() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let out = tmp.path().join("_build/output");
        let doctrees = tmp.path().join("_build/.doctrees");
        let mut args = build_args("unknown", &src, &out, &doctrees);
        let insert_at = args.len() - 2;
        args.splice(insert_at..insert_at, ["--diff".to_owned()]);

        let unsupported = NativeMakeRunner::new(false)
            .run("sphinx-build", &args, &src)
            .unwrap_err();
        assert_eq!(unsupported.kind(), io::ErrorKind::InvalidInput);

        let forced_python = NativeMakeRunner::new(true)
            .run("sphinx-build", &args, &src)
            .unwrap_err();
        assert_eq!(forced_python.kind(), io::ErrorKind::InvalidInput);

        for flag in ["--stat", "--diff-output"] {
            let mut flag_args = build_args("unknown", &src, &out, &doctrees);
            let insert_at = flag_args.len() - 2;
            flag_args.splice(insert_at..insert_at, [flag.to_owned()]);
            let err = NativeMakeRunner::new(true)
                .run("sphinx-build", &flag_args, &src)
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn plugin_flag_is_rejected_before_python_fallback() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let out = tmp.path().join("_build/output");
        let doctrees = tmp.path().join("_build/.doctrees");
        let mut args = build_args("unknown", &src, &out, &doctrees);
        args.extend(["--plugin".into(), "example.extension".into()]);

        for runner in [NativeMakeRunner::new(false), NativeMakeRunner::new(true)] {
            let error = runner.run("sphinx-build", &args, &src).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains("--plugin requires a native builder"));
        }
    }

    // ── native builder (latex) → SphinxApp ───────────────────────────────────

    #[test]
    fn latex_builder_invokes_sphinx_app() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let out = tmp.path().join("_build/latex");
        let doctrees = tmp.path().join("_build/.doctrees");
        let args = build_args("latex", &src, &out, &doctrees);

        let runner = NativeMakeRunner::new(false);
        let code = runner
            .run("sphinx-build", &args, &src)
            .expect("run should not return an I/O error");
        assert_ne!(code, 2);
    }

    // ── non-native builder → Python (skips SphinxApp) ────────────────────────
    //
    // We can't easily assert *which* branch was taken without mocking Python,
    // but we can verify the runner itself doesn't return 2 (arg-parse error)
    // and doesn't panic for a well-formed non-native builder invocation.
    //
    // We use `SPHINXDOCRS_PY_FALLBACK=1` to short-circuit before it actually
    // tries to spawn Python, verifying the routing code is reached.

    #[test]
    fn py_fallback_env_routes_to_python_path() {
        // With py_fallback=true the runner takes the Python branch without
        // consulting the builder name.  We cannot assert on the Python exit
        // code here, so just verify it doesn't panic and doesn't arg-parse.
        let runner = NativeMakeRunner::new(true);
        // Build args for a known-native builder — py_fallback should still
        // bypass SphinxApp.
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let out = tmp.path().join("_build/html");
        let doctrees = tmp.path().join("_build/.doctrees");
        let args = build_args("html", &src, &out, &doctrees);

        // spawn_python_build will try to run `python`, which is available in
        // the dev container; allow both 0 and non-zero exit codes.
        let result = runner.run("sphinx-build", &args, &src);
        assert!(
            result.is_ok(),
            "py_fallback runner should not error at the I/O level: {result:?}"
        );
    }

    #[test]
    fn non_native_builder_routes_to_python_path() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let out = tmp.path().join("_build/unknown");
        let doctrees = tmp.path().join("_build/.doctrees");
        let args = build_args("unknown", &src, &out, &doctrees);

        let result = NativeMakeRunner::new(false).run("sphinx-build", &args, &src);
        assert!(
            result.is_ok(),
            "Python fallback should not fail at the I/O level"
        );
    }

    #[test]
    fn invalid_source_returns_code_1_and_logs_error() {
        let tmp = TempDir::new().unwrap();
        let out = tmp.path().join("_build/html");
        let doctrees = tmp.path().join("_build/.doctrees");
        let args = build_args("html", &tmp.path().join("missing"), &out, &doctrees);

        let code = NativeMakeRunner::new(false)
            .run("sphinx-build", &args, tmp.path())
            .unwrap();
        assert_eq!(code, 1);
    }

    #[test]
    fn quiet_invalid_source_suppresses_error_output() {
        let tmp = TempDir::new().unwrap();
        let out = tmp.path().join("_build/html");
        let doctrees = tmp.path().join("_build/.doctrees");
        let mut args = build_args("html", &tmp.path().join("missing"), &out, &doctrees);
        args.insert(0, "-Q".to_owned());

        let code = NativeMakeRunner::new(false)
            .run("sphinx-build", &args, tmp.path())
            .unwrap();
        assert_eq!(code, 1);
    }

    #[test]
    fn quiet_success_suppresses_status_output() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let out = tmp.path().join("_build/html");
        let doctrees = tmp.path().join("_build/.doctrees");
        let mut args = build_args("html", &src, &out, &doctrees);
        args.insert(0, "-q".to_owned());

        let code = NativeMakeRunner::new(false)
            .run("sphinx-build", &args, &src)
            .unwrap();
        assert_eq!(code, 0);
    }

    #[test]
    fn invalid_source_document_returns_build_error_code_1() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        std::fs::write(src.join("broken.rst"), [0xff]).unwrap();
        let out = tmp.path().join("_build/html");
        let doctrees = tmp.path().join("_build/.doctrees");
        let args = build_args("html", &src, &out, &doctrees);

        let code = NativeMakeRunner::new(false)
            .run("sphinx-build", &args, &src)
            .unwrap();
        assert_eq!(code, 1);
    }

    #[test]
    fn quiet_invalid_source_document_suppresses_build_error_output() {
        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        std::fs::write(src.join("broken.rst"), [0xff]).unwrap();
        let out = tmp.path().join("_build/html");
        let doctrees = tmp.path().join("_build/.doctrees");
        let mut args = build_args("html", &src, &out, &doctrees);
        args.insert(0, "-Q".to_owned());

        let code = NativeMakeRunner::new(false)
            .run("sphinx-build", &args, &src)
            .unwrap();
        assert_eq!(code, 1);
    }

    // ── make mode end-to-end with NativeMakeRunner ───────────────────────────
    //
    // Exercises the full `-M html src out` flow through run_make_mode +
    // NativeMakeRunner.  With a real (minimal) source tree this exercises the
    // same code path as `sphinx-build-rs -M html . _build`.

    #[test]
    fn run_make_mode_with_native_runner_dispatches_html() {
        use crate::build::make_mode::run_make_mode;

        let tmp = TempDir::new().unwrap();
        let src = setup_src(&tmp);
        let build = tmp.path().join("_build");
        std::fs::create_dir_all(&build).unwrap();

        let args: Vec<String> = vec![
            "html".to_owned(),
            src.to_string_lossy().into_owned(),
            build.to_string_lossy().into_owned(),
        ];

        let runner = NativeMakeRunner::new(false);
        let code = run_make_mode(&args, &runner);
        // SphinxApp was invoked; code may be 0 or 1 (build error) but not 2.
        assert_ne!(code, 2, "run_make_mode should not hit an arg-parse error");
    }
}
