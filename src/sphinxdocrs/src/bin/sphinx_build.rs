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
    HashScope, capture_requested, comment_stat, finish_build_diff, format_outdated_sources,
    format_source_diffs, format_source_hashes, format_source_stat, parse_diff_args,
    render_build_output, resolve_doctree_dir, resolve_output_dir, resolve_source_dir,
    snapshot_before_build, write_report,
};
use sphinxdocrs::build::{BuildArgs, parse_args};
use sphinxdocrs::cli::io::{py_fallback_requested, run_python_impl};
use sphinxdocrs::config::SphinxConfig;
use sphinxdocrs::scan::scan_requirements;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let command = std::env::args().collect::<Vec<_>>().join(" ");

    if argv.first().map(String::as_str) == Some("diff") {
        std::process::exit(run_diff_command(&argv[1..]));
    }

    // Global fallback.
    if py_fallback_requested(&argv) {
        if argv
            .iter()
            .any(|arg| arg == "--plugin" || arg.starts_with("--plugin="))
        {
            eprintln!(
                "sphinx-build-rs: --plugin requires a native builder; add the extension to conf.py before using the Python fallback"
            );
            std::process::exit(2);
        }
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

    if parsed.list_themes || parsed.list_entry_points {
        std::process::exit(list_discovery(&parsed));
    }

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
        let overrides = confoverrides(&parsed);

        // H8c: -q/-Q/-w FILE resolved once, consulted for every status/
        // warning line and the final warn-file write below.
        let logging = parse_logging(
            parsed.quiet,
            parsed.really_quiet,
            parsed.warnfile.clone(),
            parsed.verbosity,
            &parsed.color,
        );

        match SphinxApp::new_with_plugins(
            &srcdir,
            &outdir,
            &doctreedir,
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
    if reject_plugins_with_python_fallback(&parsed) {
        std::process::exit(2);
    }
    eprintln!("sphinxdocrs: no rust builder found. running python: sphinx.cmd.build");
    run_python_impl("sphinx.cmd.build", &argv);
}

fn confoverrides(parsed: &BuildArgs) -> HashMap<String, String> {
    let mut overrides = parsed
        .confoverrides
        .iter()
        .map(|(key, value)| (key.clone(), value.to_string()))
        .collect::<HashMap<_, _>>();
    if let Some(format) = &parsed.nb_markdown_format {
        overrides.insert("nb_markdown_format".into(), format.clone());
    }
    if let Some(cell_split) = &parsed.nb_cell_split {
        overrides.insert("nb_cell_split".into(), cell_split.clone());
    }
    overrides
}

fn list_discovery(parsed: &sphinxdocrs::build::BuildArgs) -> i32 {
    if parsed.list_entry_points {
        match sphinxdocrs::plugin_discovery::list_discovered_entry_points() {
            Ok(entries) => {
                println!("GROUP\tNAME\tVALUE\tDISTRIBUTION");
                for entry in entries {
                    println!(
                        "{}\t{}\t{}\t{}",
                        entry.group,
                        entry.name,
                        entry.value,
                        entry.distribution.as_deref().unwrap_or("")
                    );
                }
            }
            Err(error) => {
                eprintln!("sphinx-build-rs: cannot discover plugin entry points: {error}");
                return 1;
            }
        }
    }
    if parsed.list_themes {
        list_themes(parsed)
    } else {
        0
    }
}

fn reject_plugins_with_python_fallback(parsed: &BuildArgs) -> bool {
    if parsed.plugins.is_empty() {
        return false;
    }
    eprintln!(
        "sphinx-build-rs: --plugin requires a native builder; add the extension to conf.py before using the Python fallback"
    );
    true
}

fn list_themes(parsed: &sphinxdocrs::build::BuildArgs) -> i32 {
    let confdir = parsed.confdir.as_deref();
    if confdir.is_none() && parsed.plugins.is_empty() {
        let config = SphinxConfig::new(HashMap::new(), confoverrides(parsed));
        return print_themes(sphinxdocrs::theme_static::list_available_themes(
            Some(&config),
            &[],
            None,
        ));
    }

    let temp_root = match tempfile::Builder::new()
        .prefix("sphinxdocrs-list-themes-")
        .tempdir()
    {
        Ok(directory) => directory,
        Err(error) => {
            eprintln!("sphinx-build-rs: cannot create theme-listing directory: {error}");
            return 1;
        }
    };
    let sourcedir = confdir.unwrap_or(temp_root.path());
    let outputdir = temp_root.path().join("out");
    let doctreedir = temp_root.path().join("doctrees");
    let overrides = confoverrides(parsed);
    let app = match SphinxApp::new_with_plugins(
        sourcedir,
        &outputdir,
        &doctreedir,
        "html",
        overrides,
        &parsed.plugins,
    ) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("sphinx-build-rs: cannot load theme-listing configuration: {error}");
            return 1;
        }
    };
    let registered = app.registry.borrow().get_html_themes();
    let themes = sphinxdocrs::theme_static::list_available_themes(
        Some(&app.config),
        &registered,
        Some(sourcedir),
    );
    drop(app);
    let status = print_themes(themes);
    if let Err(error) = temp_root.close() {
        eprintln!("sphinx-build-rs: cannot remove temporary theme-listing directory: {error}");
        return 1;
    }
    status
}

fn print_themes(themes: Result<Vec<sphinxdocrs::theme_static::ThemeInfo>, String>) -> i32 {
    let themes = match themes {
        Ok(themes) => themes,
        Err(error) => {
            eprintln!("sphinx-build-rs: cannot discover themes: {error}");
            return 1;
        }
    };
    for theme in themes {
        println!("{}\t{}", theme.name, theme.source);
    }
    0
}

fn run_diff_command(arguments: &[String]) -> i32 {
    let args = match parse_diff_args(arguments) {
        Ok(args) => args,
        Err(error) => {
            let help_or_version = matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            );
            let _ = error.print();
            return if help_or_version { 0 } else { 2 };
        }
    };

    let report = if let Some(patch_path) = &args.read_diff {
        let patch = match std::fs::read_to_string(patch_path) {
            Ok(patch) => patch,
            Err(error) => {
                eprintln!(
                    "sphinxdocrs: cannot read diff {}: {error}",
                    patch_path.display()
                );
                return 2;
            }
        };
        if args.stat {
            diffstat::format_stat(&diffstat::parse(&patch))
        } else {
            patch
        }
    } else {
        let source_dir = resolve_source_dir(&args);
        let output_dir = resolve_output_dir(&args);
        let doctree_dir = resolve_doctree_dir(&args);
        let mut app = match SphinxApp::new(
            &source_dir,
            &output_dir,
            &doctree_dir,
            &args.builder,
            HashMap::new(),
        ) {
            Ok(app) => app,
            Err(error) => {
                eprintln!("sphinxdocrs: cannot inspect source tree: {error}");
                return 1;
            }
        };
        let source_files = match app.outdated_source_files() {
            Ok(files) => files,
            Err(error) => {
                eprintln!("sphinxdocrs: cannot determine outdated sources: {error}");
                return 1;
            }
        };
        let report = if args.unified_diff {
            let source_suffixes = app.config.source_suffix().into_keys().collect::<Vec<_>>();
            let link_suffix = app.config.html_sourcelink_suffix();
            let patch = format_source_diffs(
                &app.srcdir,
                &output_dir,
                &source_files,
                &source_suffixes,
                &link_suffix,
            );
            if args.stat {
                patch.and_then(|patch| {
                    if patch == "No source content changes.\n" {
                        Ok(patch)
                    } else {
                        let stat = diffstat::format_stat(&diffstat::parse(&patch));
                        Ok(comment_stat(&stat) + patch.as_str())
                    }
                })
            } else {
                patch
            }
        } else if args.stat {
            let source_suffixes = app.config.source_suffix().into_keys().collect::<Vec<_>>();
            format_source_stat(
                &app.srcdir,
                &output_dir,
                &source_files,
                &source_suffixes,
                &app.config.html_sourcelink_suffix(),
            )
        } else if let Some(scope) = args.hashes {
            let files = match scope {
                HashScope::Changed => source_files,
                HashScope::All => {
                    let env = app.env.borrow();
                    env.found_docs()
                        .iter()
                        .map(|docname| env.doc2path(docname))
                        .collect()
                }
            };
            format_source_hashes(&app.srcdir, &files)
        } else {
            Ok(format_outdated_sources(
                &app.srcdir,
                &source_files,
                args.count,
            ))
        };
        match report {
            Ok(report) => report,
            Err(error) => {
                eprintln!("sphinxdocrs: cannot generate source report: {error}");
                return 1;
            }
        }
    };

    if let Some(output_path) = &args.output {
        if let Err(error) = write_report(output_path, &report) {
            eprintln!(
                "sphinxdocrs: cannot write report {}: {error}",
                output_path.display()
            );
            return 1;
        }
    }
    print!("{report}");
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

#[cfg(test)]
mod tests {
    use super::confoverrides;
    use sphinxdocrs::build::parse_args;

    #[test]
    fn notebook_cli_flags_override_define_values() {
        let parsed = parse_args(&[
            "docs".into(),
            "build".into(),
            "-D".into(),
            "nb_markdown_format=myst".into(),
            "-D".into(),
            "nb_cell_split=old".into(),
            "--nb-markdown-format".into(),
            "txt".into(),
            "--nb-cell-split".into(),
            "m1".into(),
        ])
        .unwrap();
        let overrides = confoverrides(&parsed);
        assert_eq!(overrides["nb_markdown_format"], "txt");
        assert_eq!(overrides["nb_cell_split"], "m1");
    }

    #[test]
    fn diff_command_and_list_themes_cover_cli_branches() {
        assert_eq!(super::run_diff_command(&["--help".into()]), 0);
        assert_eq!(super::run_diff_command(&["--unknown-flag".into()]), 2);

        let dir = tempfile::tempdir().unwrap();
        let missing_diff = dir.path().join("missing.diff");
        assert_eq!(
            super::run_diff_command(&[
                "--read-diff".into(),
                missing_diff.to_str().unwrap().into()
            ]),
            2
        );

        let patch_path = dir.path().join("sample.diff");
        std::fs::write(
            &patch_path,
            "diff --git a/a.rst b/a.rst\n--- a/a.rst\n+++ b/a.rst\n@@ -1 +1 @@\n-old\n+new\n",
        )
        .unwrap();
        assert_eq!(
            super::run_diff_command(&[
                "--read-diff".into(),
                patch_path.to_str().unwrap().into(),
                "--stat".into(),
            ]),
            0
        );
        assert_eq!(
            super::run_diff_command(&[
                "--read-diff".into(),
                patch_path.to_str().unwrap().into(),
            ]),
            0
        );

        let src = dir.path().join("src");
        let build = dir.path().join("_build");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("index.rst"), "Hi\n==\n").unwrap();
        std::fs::write(src.join("conf.py"), "").unwrap();

        assert_eq!(
            super::run_diff_command(&[
                src.to_str().unwrap().into(),
                "--build-dir".into(),
                build.to_str().unwrap().into(),
                "--diff".into(),
                "--stat".into(),
            ]),
            0
        );
        assert_eq!(
            super::run_diff_command(&[
                src.to_str().unwrap().into(),
                "--build-dir".into(),
                build.to_str().unwrap().into(),
                "--hashes".into(),
                "all".into(),
            ]),
            0
        );

        let theme_args = parse_args(&[
            "--list-themes".into(),
            "-c".into(),
            src.to_str().unwrap().into(),
        ])
        .unwrap();
        assert_eq!(super::list_themes(&theme_args), 0);
    }
}
