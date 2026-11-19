//! `sphinx-build-rs` — native Rust entry point.
//!
//! Make mode (`-M target src out [opts]`) is dispatched natively via
//! [`NativeMakeRunner`], which calls the Rust [`SphinxApp`] directly for
//! native builders (html / latex / man) and falls back to Python for others.
//!
//! Direct build mode (`-b builder src out`) uses [`SphinxApp`] directly when
//! `builder` is in [`NATIVE_BUILDERS`].
//!
//! Falls back entirely to Python when `--use-python-impl` /
//! `SPHINXDOCRS_PY_FALLBACK=1` is set.

use std::collections::HashMap;
use std::path::Path;

use sphinxdocrs::application::{SphinxApp, is_native_builder};
use sphinxdocrs::build::NativeMakeRunner;
use sphinxdocrs::build::logging::{finish_build, parse_logging};
use sphinxdocrs::build::make_mode::run_make_mode;
use sphinxdocrs::build::output_diff::{
    capture_requested, finish_build_diff, parse_diff_args, render_build_output,
    snapshot_before_build,
};
use sphinxdocrs::build::parse_args;
use sphinxdocrs::cli::io::{py_fallback_requested, run_python_impl};
use sphinxdocrs::scan::scan_requirements;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let command = std::env::args().collect::<Vec<_>>().join(" ");

    if argv.first().map(String::as_str) == Some("diff") {
        std::process::exit(run_diff_command(&argv[1..]));
    }

    // Global fallback.
    if py_fallback_requested(&argv) {
        if argv.iter().any(|arg| {
            arg == "--stat"
                || arg == "--diff"
                || arg == "--diff-output"
                || arg.starts_with("--diff-output=")
        }) {
            eprintln!("sphinxdocrs: --stat/--diff require a native builder");
            std::process::exit(2);
        }
        eprintln!("sphinxdocrs: running python: sphinx.cmd.build");
        run_python_impl("sphinx.cmd.build", &argv);
    }

    // Make-mode: `sphinx-build -M target src out [opts...]`
    //
    // Uses NativeMakeRunner so native builders (html/latex/man) run the Rust
    // SphinxApp directly instead of re-spawning the Python sphinx-build.
    if argv.first().map(|s| s.as_str()) == Some("-M") {
        let make_args = argv[1..].to_vec();
        let py_fallback = py_fallback_requested(&argv);
        let runner = NativeMakeRunner::new(py_fallback);
        let code = run_make_mode(&make_args, &runner);
        std::process::exit(code);
    }

    // Direct mode: validate args natively.
    let parsed = match parse_args(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };

    // --scan-requirements: inspect conf.py and exit before doing any build.
    if parsed.scan_requirements {
        let conf_root = parsed.confdir.as_deref().unwrap_or(&parsed.sourcedir);
        // Use sourcedir's parent as the project root so requirement files in
        // the project tree are found.
        let project_root = parsed
            .sourcedir
            .parent()
            .unwrap_or(&parsed.sourcedir)
            .to_path_buf();
        let result = scan_requirements(conf_root, &project_root);
        print!("{}", result.report());
        std::process::exit(if result.all_present() { 0 } else { 1 });
    }

    // If the builder has a native Rust implementation, use SphinxApp.
    if is_native_builder(&parsed.builder) && !py_fallback_requested(&argv) {
        let srcdir = parsed.sourcedir.clone();
        let outdir = parsed.outputdir.clone();
        let doctreedir = parsed.doctreedir.clone();
        let diff_before = match snapshot_before_build(&parsed, &outdir) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                eprintln!("sphinxdocrs: failed to snapshot output directory: {error}");
                std::process::exit(1);
            }
        };

        // Collect -D overrides (convert ConfValue to String).
        let overrides: HashMap<String, String> = parsed
            .confoverrides
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect();

        // H8c: -q/-Q/-w FILE resolved once, consulted for every status/
        // warning line and the final warn-file write below.
        let logging = parse_logging(
            parsed.quiet,
            parsed.really_quiet,
            parsed.warnfile.clone(),
            parsed.verbosity,
            &parsed.color,
        );

        match SphinxApp::new(&srcdir, &outdir, &doctreedir, &parsed.builder, overrides) {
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
                std::process::exit(1);
            }
            Ok(mut app) => {
                if sphinxdocrs::source_docs::config::sandboxing_requested(&app.config) {
                    eprintln!(
                        "{}",
                        sphinxdocrs::source_docs::config::sandboxing_config_summary(&app.config)
                    );
                }
                // H8a: -E/--fresh-env and -a/--write-all.
                app.set_incremental_options(parsed.freshenv, parsed.force_all);
                let build_result = app.build();
                let output_diff = match finish_build_diff(&parsed, &outdir, diff_before) {
                    Ok(output_diff) => output_diff,
                    Err(error) => {
                        eprintln!("sphinxdocrs: failed to generate output diff: {error}");
                        std::process::exit(1);
                    }
                };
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
                sphinxdocrs::build::logging::emit_info_messages(&info_messages, &logging);
                sphinxdocrs::build::logging::emit_debug_messages(app.debug_messages(), &logging);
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
                            let summary = sphinxdocrs::build::logging::format_build_summary(
                                app.warnings.len(),
                                parsed.warningiserror,
                            );
                            println!(
                                "{}",
                                sphinxdocrs::build::logging::format_status_message(
                                    &summary,
                                    logging.color,
                                )
                            );
                            if let Some(epilog) = sphinxdocrs::build::logging::format_build_epilog(
                                &parsed.builder,
                                &app.outdir,
                            ) {
                                println!("{epilog}");
                            }
                        }
                        let code = finish_build(&app.warnings, &logging, parsed.warningiserror);
                        std::process::exit(code);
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
                        std::process::exit(1);
                    }
                }
            }
        }
    }

    // Fall back to Python for all other builders.
    if capture_requested(&parsed) {
        eprintln!("sphinxdocrs: --stat/--diff require a native builder");
        std::process::exit(2);
    }
    eprintln!("sphinxdocrs: no rust builder found. running python: sphinx.cmd.build");
    run_python_impl("sphinx.cmd.build", &argv);
}

fn run_diff_command(arguments: &[String]) -> i32 {
    let args = match parse_diff_args(arguments) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    let patch = match std::fs::read_to_string(&args.patch) {
        Ok(patch) => patch,
        Err(error) => {
            eprintln!(
                "sphinxdocrs: cannot read diff {}: {error}",
                args.patch.display()
            );
            return 2;
        }
    };
    if args.stat {
        print!("{}", diffstat::format_stat(&diffstat::parse(&patch)));
    } else {
        print!("{patch}");
    }
    0
}

fn record_error_log(
    parsed: &sphinxdocrs::build::BuildArgs,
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
        if let Err(error) = sphinxdocrs::error_log::record_native_build(
            database,
            command,
            logpath,
            warnings,
            build_error,
        ) {
            eprintln!("sphinxdocrs: failed to record build diagnostics: {error}");
        }
    }
    #[cfg(not(feature = "sqlite-error-db"))]
    {
        let _ = (parsed, command, logpath, warnings, build_error);
    }
}
