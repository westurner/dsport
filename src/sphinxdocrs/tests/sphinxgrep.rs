use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use sphinxdocrs::application::SphinxApp;
use sphinxdocrs::grep::{
    GrepCommandConfig, GrepError, SearchTool, build_tool_args, resolve_tool, run_grep,
};
use tempfile::tempdir;

fn setup_docs_tree() -> tempfile::TempDir {
    let tmp = tempdir().unwrap();
    let docs = tmp.path().join("docs");
    fs::create_dir_all(docs.join("_static")).unwrap();
    fs::create_dir_all(docs.join("_downloads")).unwrap();
    fs::create_dir_all(docs.join("custom_downloads")).unwrap();
    fs::create_dir_all(docs.join("_build/html")).unwrap();
    fs::create_dir_all(docs.join("drafts")).unwrap();

    fs::write(
        docs.join("conf.py"),
        "project = 'GrepDemo'\nexclude_patterns = ['drafts/**']\nhtml_static_path = ['_static', 'custom_static']\ndownloads_path = ['custom_downloads']\n",
    )
    .unwrap();
    fs::create_dir_all(docs.join("custom_static")).unwrap();

    fs::write(
        docs.join("index.rst"),
        "Grep Demo\n=========\n\n.. toctree::\n\n   notes\n\nNEEDLE_TOKEN in index\n",
    )
    .unwrap();
    fs::write(
        docs.join("notes.rst"),
        "Notes\n=====\n\nSecond NEEDLE_TOKEN in notes\nThird NEEDLE_TOKEN in notes\n",
    )
    .unwrap();
    fs::write(
        docs.join("drafts/wip.rst"),
        "WIP\n===\n\nNEEDLE_TOKEN in drafts\n",
    )
    .unwrap();
    fs::write(
        docs.join("_static/app.js"),
        "// NEEDLE_TOKEN in _static\n",
    )
    .unwrap();
    fs::write(
        docs.join("_downloads/bundle.txt"),
        "NEEDLE_TOKEN in _downloads\n",
    )
    .unwrap();
    fs::write(
        docs.join("custom_downloads/archive.txt"),
        "NEEDLE_TOKEN in custom_downloads\n",
    )
    .unwrap();
    fs::write(
        docs.join("custom_static/theme.css"),
        "/* NEEDLE_TOKEN in custom_static */\n",
    )
    .unwrap();
    fs::write(
        docs.join("_build/html/index.html"),
        "<!-- NEEDLE_TOKEN in _build -->\n",
    )
    .unwrap();
    tmp
}

#[test]
fn sphinxgrep_and_sg_respect_conf_py_static_build_and_passthrough_flags() {
    let tmp = setup_docs_tree();
    let docs = tmp.path().join("docs");
    let sg_bin = env!("CARGO_BIN_EXE_sg");
    let sphinxgrep_bin = env!("CARGO_BIN_EXE_sphinxgrep");

    // 1. Default excludes _static, custom_static, _build, and conf.py exclude_patterns (drafts/**).
    for (bin, sub) in [(sphinxgrep_bin, "ripgrep"), (sg_bin, "grep")] {
        let out = Command::new(bin)
            .arg(sub)
            .args(["--conf"])
            .arg(docs.join("conf.py"))
            .args(["-i", "needle_token"])
            .arg(&docs)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{sub} stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("index.rst"), "stdout:\n{stdout}");
        assert!(stdout.contains("notes.rst"), "stdout:\n{stdout}");
        assert!(!stdout.contains("drafts"), "stdout:\n{stdout}");
        assert!(!stdout.contains("_static"), "stdout:\n{stdout}");
        assert!(!stdout.contains("custom_static"), "stdout:\n{stdout}");
        assert!(!stdout.contains("_downloads"), "stdout:\n{stdout}");
        assert!(!stdout.contains("custom_downloads"), "stdout:\n{stdout}");
        assert!(!stdout.contains("_build"), "stdout:\n{stdout}");
    }

    // 2. --include-static and --include-build override default exclusions; drafts/downloads stay excluded.
    let out_inc = Command::new(sphinxgrep_bin)
        .args(["grep", "--conf"])
        .arg(docs.join("conf.py"))
        .args(["--include-static", "--include-build", "NEEDLE_TOKEN"])
        .arg(&docs)
        .output()
        .unwrap();
    assert!(out_inc.status.success());
    let stdout_inc = String::from_utf8_lossy(&out_inc.stdout);
    assert!(stdout_inc.contains("_static/app.js"), "stdout:\n{stdout_inc}");
    assert!(stdout_inc.contains("custom_static/theme.css"), "stdout:\n{stdout_inc}");
    assert!(stdout_inc.contains("_build/html/index.html"), "stdout:\n{stdout_inc}");
    assert!(!stdout_inc.contains("drafts"), "stdout:\n{stdout_inc}");
    assert!(!stdout_inc.contains("_downloads"), "stdout:\n{stdout_inc}");

    // 2b. --include-drafts includes drafts/ (even when conf.py lists drafts/** in exclude_patterns).
    let out_drafts = Command::new(sphinxgrep_bin)
        .args(["ripgrep", "--conf"])
        .arg(docs.join("conf.py"))
        .args(["--include-drafts", "NEEDLE_TOKEN"])
        .arg(&docs)
        .output()
        .unwrap();
    assert!(out_drafts.status.success());
    let stdout_drafts = String::from_utf8_lossy(&out_drafts.stdout);
    assert!(stdout_drafts.contains("drafts/wip.rst"), "stdout:\n{stdout_drafts}");
    assert!(!stdout_drafts.contains("_static"), "stdout:\n{stdout_drafts}");
    assert!(!stdout_drafts.contains("_build"), "stdout:\n{stdout_drafts}");
    assert!(!stdout_drafts.contains("_downloads"), "stdout:\n{stdout_drafts}");

    // 2c. --include-downloads includes _downloads and conf.py downloads_path.
    let out_dl = Command::new(sphinxgrep_bin)
        .args(["ripgrep", "--conf"])
        .arg(docs.join("conf.py"))
        .args(["--include-downloads", "NEEDLE_TOKEN"])
        .arg(&docs)
        .output()
        .unwrap();
    assert!(out_dl.status.success());
    let stdout_dl = String::from_utf8_lossy(&out_dl.stdout);
    assert!(stdout_dl.contains("_downloads/bundle.txt"), "stdout:\n{stdout_dl}");
    assert!(stdout_dl.contains("custom_downloads/archive.txt"), "stdout:\n{stdout_dl}");
    assert!(!stdout_dl.contains("_static"), "stdout:\n{stdout_dl}");
    assert!(!stdout_dl.contains("_build"), "stdout:\n{stdout_dl}");

    // 3. Explicit --exclude-static / --exclude-build / --exclude-downloads flags build exclusion args cleanly.
    let (_exe, rg_args) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Ripgrep,
        conf: Some(docs.join("conf.py")),
        include_static: false,
        include_build: false,
        include_downloads: false,
        passthrough_args: vec!["NEEDLE_TOKEN".into()],
        ..Default::default()
    })
    .unwrap();
    assert!(rg_args.iter().any(|a| a == "!_build"));
    assert!(rg_args.iter().any(|a| a == "!_static"));
    assert!(rg_args.iter().any(|a| a == "!_downloads"));
    assert!(rg_args.iter().any(|a| a == "!custom_downloads"));
}

#[test]
fn sphinxgrep_errors_when_tool_is_not_installed() {
    let err = resolve_tool(
        SearchTool::Ripgrep,
        Some(PathBuf::from("/nonexistent/bin/missing-rg").as_path()),
    )
    .unwrap_err();
    assert!(matches!(err, GrepError::ToolNotInstalled { .. }));
    assert!(err.to_string().contains("not installed"));

    let run_err = run_grep(&GrepCommandConfig {
        tool: SearchTool::Grep,
        executable_override: Some(PathBuf::from("/nonexistent/bin/missing-grep")),
        passthrough_args: vec!["x".into()],
        ..Default::default()
    })
    .unwrap_err();
    assert!(matches!(run_err, GrepError::ToolNotInstalled { .. }));

    // Also test CLI with empty PATH to verify user-facing error exit code.
    let sphinxgrep_bin = env!("CARGO_BIN_EXE_sphinxgrep");
    let out = Command::new(sphinxgrep_bin)
        .env("PATH", "")
        .args(["ripgrep", "anything"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("not installed"), "stderr:\n{stderr}");
}

#[test]
fn sphinxgrep_save_generates_table_header_rows_and_continuation_replaced_by_directive() {
    let tmp = setup_docs_tree();
    let docs = tmp.path().join("docs");
    let saved_rst = docs.join("search_results.rst");
    fs::write(&saved_rst, "Search Results\n==============\n\n").unwrap();

    let sphinxgrep_bin = env!("CARGO_BIN_EXE_sphinxgrep");
    let out = Command::new(sphinxgrep_bin)
        .args(["ripgrep", "--conf"])
        .arg(docs.join("conf.py"))
        .args(["--save"])
        .arg(&saved_rst)
        .args(["--header-rows", "2", "NEEDLE_TOKEN"])
        .arg(&docs)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let saved_content = fs::read_to_string(&saved_rst).unwrap();
    assert!(saved_content.contains(".. sphinxgrep:: NEEDLE_TOKEN"), "saved:\n{saved_content}");
    assert!(saved_content.contains(":format: table"), "saved:\n{saved_content}");
    assert!(saved_content.contains(":header-rows: 2"), "saved:\n{saved_content}");
    assert!(saved_content.contains("| File"), "saved:\n{saved_content}");
    assert!(saved_content.contains("+======"), "saved:\n{saved_content}");
    assert!(saved_content.contains("| ..."), "saved:\n{saved_content}");

    // Append another `.. sg::` text directive and verify Sphinx build replaces both:
    // - the saved table + continuation row becomes a full HTML <table> with all 3 matches
    // - the text directive becomes a code block
    let mut full_rst = saved_content;
    full_rst.push_str("\n.. sg:: NEEDLE_TOKEN\n   :tool: grep\n   :include-downloads:\n   :limit: 4\n");
    fs::write(&saved_rst, full_rst).unwrap();
    fs::write(
        docs.join("index.rst"),
        "Grep Demo\n=========\n\n.. toctree::\n\n   notes\n   search_results\n\nNEEDLE_TOKEN in index\n",
    )
    .unwrap();

    let outdir = tmp.path().join("out_html");
    let doctrees = tmp.path().join("doctrees");
    let mut app = SphinxApp::new(&docs, &outdir, &doctrees, "html", HashMap::new()).unwrap();
    app.build().unwrap();

    let html = fs::read_to_string(outdir.join("search_results.html")).unwrap();
    assert!(html.contains("<table"), "html:\n{html}");
    assert!(html.contains("NEEDLE_TOKEN in index"), "html:\n{html}");
    assert!(html.contains("Second NEEDLE_TOKEN in notes"), "html:\n{html}");
    assert!(html.contains("Third NEEDLE_TOKEN in notes"), "html:\n{html}");
    // Continuation row `...` must be replaced when the directive runs.
    assert!(!html.contains("<td>...</td>"), "html:\n{html}");
}

#[test]
fn grep_module_and_directive_cover_remaining_edge_branches() {
    use sphinxdocrs::grep::{
        GrepDirectiveFormat, GrepMatch, SaveDirectiveSpec, format_directive_expansion,
        format_saved_directive, parse_grep_output, run_cli_with_args,
    };

    assert_eq!(SearchTool::from_str_lossy("grep"), Some(SearchTool::Grep));
    assert_eq!(SearchTool::from_str_lossy("rg"), Some(SearchTool::Ripgrep));
    assert_eq!(SearchTool::from_str_lossy("unknown"), None);
    assert_eq!(
        GrepDirectiveFormat::from_str_lossy("table"),
        Some(GrepDirectiveFormat::Table)
    );
    assert_eq!(
        GrepDirectiveFormat::from_str_lossy("text"),
        Some(GrepDirectiveFormat::Text)
    );
    assert_eq!(GrepDirectiveFormat::from_str_lossy("unknown"), None);
    assert!(
        GrepError::Io {
            path: "a".into(),
            message: "b".into()
        }
        .to_string()
        .contains("a: b")
    );
    assert_eq!(GrepError::Message("msg".into()).to_string(), "msg");

    let tmp = tempdir().unwrap();
    let docs = tmp.path().join("docs");
    fs::create_dir_all(docs.join("ignored_dir")).unwrap();
    fs::create_dir_all(docs.join("dl_str")).unwrap();
    fs::write(
        docs.join("conf.py"),
        "exclude_patterns = ['', './drafts', '_build/foo', '_static/bar', '_downloads/baz', 'ignored_dir', '*.tmp']\nhtml_static_path = ['']\ndownload_dir = 'dl_str'\n",
    )
    .unwrap();
    fs::write(docs.join("sample.rst"), "alpha beta\n").unwrap();
    fs::write(docs.join("ignored_dir/skip.rst"), "alpha\n").unwrap();
    fs::write(docs.join("skip.tmp"), "alpha\n").unwrap();

    // Missing explicit --conf errors.
    assert!(matches!(
        build_tool_args(&GrepCommandConfig {
            tool: SearchTool::Ripgrep,
            conf: Some(tmp.path().join("missing.conf.py")),
            passthrough_args: vec!["alpha".into()],
            ..Default::default()
        }),
        Err(GrepError::Io { .. })
    ));

    // Directory --conf, file passthrough path, explicit -e, --glob=*.rst, --, and --help.
    let (_exe, args_dir_conf) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Ripgrep,
        conf: Some(docs.clone()),
        srcdir: Some(docs.clone()),
        passthrough_args: vec![
            "-g".into(),
            "*.rst".into(),
            "--glob=*.rst".into(),
            "-e".into(),
            "alpha".into(),
        ],
        ..Default::default()
    })
    .unwrap();
    assert!(args_dir_conf.iter().any(|a| a == "!**/ignored_dir/**"));
    assert!(args_dir_conf.iter().any(|a| a == "!*.tmp"));

    let (_exe, args_grep_flags) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Grep,
        passthrough_args: vec![
            "-r".into(),
            "-n".into(),
            "-m".into(),
            "5".into(),
            "--".into(),
            "alpha".into(),
            docs.join("sample.rst").to_string_lossy().into_owned(),
        ],
        ..Default::default()
    })
    .unwrap();
    assert!(args_grep_flags.contains(&"-r".to_string()));

    let (_exe, args_help) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Ripgrep,
        passthrough_args: vec!["--help".into()],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(args_help.last().map(String::as_str), Some("--help"));

    // Explicit -e with a positional file path -> search_paths_provided = true.
    let (_exe, args_e_path) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Grep,
        passthrough_args: vec![
            "-e".into(),
            "alpha".into(),
            "-".into(),
        ],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(args_e_path.last().map(String::as_str), Some("-"));

    // parse_grep_output edge cases: blank lines, Windows drive letter, no-line colon, plain text.
    let parsed = parse_grep_output(
        "\nC:\\docs\\a.rst:12:hit\nplain_file:no_line\njust_text\n",
    );
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[0].file, "C:\\docs\\a.rst");
    assert_eq!(parsed[0].line, Some(12));
    assert_eq!(parsed[1].line, None);
    assert_eq!(parsed[2].file, "");

    // format_saved_directive: placeholder rows, truncation > 80 chars, pipe escaping, all flags.
    let long_match = GrepMatch {
        file: "a.rst".into(),
        line: None,
        text: format!("{} | {}", "x".repeat(85), "tail"),
    };
    let saved = format_saved_directive(&SaveDirectiveSpec {
        pattern: "pat",
        tool: SearchTool::Grep,
        conf: Some(&docs.join("conf.py")),
        path: Some(&docs),
        include_static: true,
        include_build: true,
        include_drafts: true,
        include_downloads: true,
        extra_args: &["-i".into()],
        header_rows: 3,
        matches: &[long_match],
    });
    assert!(saved.contains(":include-static:"));
    assert!(saved.contains(":include-build:"));
    assert!(saved.contains(":include-drafts:"));
    assert!(saved.contains(":include-downloads:"));
    assert!(saved.contains(":args: -i"));
    assert!(saved.contains("<file>"));
    assert!(saved.contains("..."));

    // format_directive_expansion empty + empty-fields + blank-line text branches.
    let empty_tbl = format_directive_expansion(&[], "", GrepDirectiveFormat::Table, None);
    assert!(empty_tbl.contains("(no matches)"));
    let blank_match_tbl = format_directive_expansion(
        &[GrepMatch {
            file: String::new(),
            line: None,
            text: "   ".into(),
        }],
        "",
        GrepDirectiveFormat::Table,
        Some(1),
    );
    assert!(blank_match_tbl.contains("* - -"));
    let empty_txt = format_directive_expansion(&[], "", GrepDirectiveFormat::Text, None);
    assert!(empty_txt.contains("(no matches)"));
    let blank_line_txt = format_directive_expansion(&[], "a\n\nb\n", GrepDirectiveFormat::Text, None);
    assert!(blank_line_txt.contains("   a\n\n   b\n"));

    // CLI edge cases: --help, invalid arg, --save with 0 matches, --overwrite, invalid regex, write error.
    assert_eq!(
        run_cli_with_args(&["sphinxgrep".into(), "--help".into()]),
        std::process::ExitCode::SUCCESS
    );
    assert_eq!(
        run_cli_with_args(&["sphinxgrep".into(), "--bad-flag".into()]),
        std::process::ExitCode::from(2)
    );
    let save_file = tmp.path().join("sub/saved_zero.rst");
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--save".into(),
            save_file.to_string_lossy().into_owned(),
            "--header-rows".into(),
            "1".into(),
            "ZZZ_NEVER_MATCHES_ZZZ".into(),
            docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::SUCCESS
    );
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--save".into(),
            save_file.to_string_lossy().into_owned(),
            "--overwrite".into(),
            "alpha".into(),
            docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::SUCCESS
    );
    // Invalid regex exit_code > 1 in --save mode.
    assert_ne!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--save".into(),
            save_file.to_string_lossy().into_owned(),
            "[unclosed".into(),
            docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::SUCCESS
    );
    // Write failure when save_path is under an existing file or `/`.
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--save".into(),
            "/".into(),
            "alpha".into(),
            docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::from(2)
    );
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--save".into(),
            docs.join("sample.rst/child.rst").to_string_lossy().into_owned(),
            "alpha".into(),
            docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::from(2)
    );

    // Build directives exercising all remaining expand_sphinxgrep_directives options + errors.
    let dir_src = tmp.path().join("dir_src");
    fs::create_dir_all(&dir_src).unwrap();
    fs::write(dir_src.join("conf.py"), "project = 'DirGrep'\n").unwrap();
    fs::write(dir_src.join("target.txt"), "HIT_ME\n").unwrap();
    fs::write(
        dir_src.join("index.rst"),
        "Title\n=====\n\n.. sphinxgrep:: HIT_ME\n   :tool: ripgrep\n   :table:\n   :conf: conf.py\n   :path: target.txt\n   :include-static:\n   :exclude-static:\n   :include-build:\n   :exclude-build:\n   :include-drafts:\n   :exclude-drafts:\n   :include-downloads:\n   :exclude-downloads:\n   :args: -i\n   :limit: 5\n\n   ignored prose\n",
    )
    .unwrap();
    let mut app = SphinxApp::new(
        &dir_src,
        tmp.path().join("dir_out"),
        tmp.path().join("dir_dt"),
        "html",
        HashMap::new(),
    )
    .unwrap();
    app.build().unwrap();
    let dir_html = fs::read_to_string(tmp.path().join("dir_out/index.html")).unwrap();
    assert!(dir_html.contains("HIT_ME"));

    // Error paths in expand_sphinxgrep_directives: unknown :format: and unknown :tool:.
    for bad_rst in [
        ".. sphinxgrep:: HIT_ME\n   :format: nope\n",
        ".. sphinxgrep:: HIT_ME\n   :tool: nope\n",
        ".. sphinxgrep:: [unclosed\n   :tool: rg\n",
    ] {
        let bad_src = tmp.path().join("bad_src");
        let _ = fs::remove_dir_all(&bad_src);
        fs::create_dir_all(&bad_src).unwrap();
        fs::write(bad_src.join("conf.py"), "project = 'Bad'\n").unwrap();
        fs::write(bad_src.join("index.rst"), bad_rst).unwrap();
        let mut bad_app = SphinxApp::new(
            &bad_src,
            tmp.path().join("bad_out"),
            tmp.path().join("bad_dt"),
            "html",
            HashMap::new(),
        )
        .unwrap();
        assert!(bad_app.build().is_err(), "expected err for:\n{bad_rst}");
    }

    // Cover remaining grep.rs branches:
    // - explicit override file (`resolve_tool`) & missing / permission-denied executable (`run_grep`)
    // - conf.py discovered from file passthrough parent dir, missing html_static_path/downloads_path,
    //   non-str list entries, duplicate download dirs, and subpaths `_static/sub`, `_downloads/sub`, `sub/nested`
    // - grep with `--exclude-dir=foo`, `-f patfile`, `--regexp=pat`, `--file=patfile`, `-e`, `_drafts`/`_static`/`_downloads`
    // - `--save` appending to file WITHOUT trailing newline and without positional pattern (`-e`), plus non-save stderr print
    // - `expand_sphinxgrep_directives` with `* -` body, empty `:tool:`, empty pattern, and `"sg::"` in prose.
    let rg_exe = sphinxdocrs::grep::resolve_tool(SearchTool::Ripgrep, None).unwrap();
    assert_eq!(
        sphinxdocrs::grep::resolve_tool(SearchTool::Ripgrep, Some(&rg_exe)).unwrap(),
        rg_exe
    );
    assert!(matches!(
        run_grep(&GrepCommandConfig {
            tool: SearchTool::Ripgrep,
            executable_override: Some(tmp.path().join("definitely-missing-rg")),
            passthrough_args: vec!["x".into()],
            ..Default::default()
        }),
        Err(GrepError::ToolNotInstalled { .. })
    ));
    let non_exec = tmp.path().join("not_executable.txt");
    fs::write(&non_exec, "not a binary").unwrap();
    assert!(matches!(
        run_grep(&GrepCommandConfig {
            tool: SearchTool::Ripgrep,
            executable_override: Some(non_exec),
            passthrough_args: vec!["x".into()],
            ..Default::default()
        }),
        Err(GrepError::Io { .. })
    ));

    let sub_docs = tmp.path().join("sub_docs");
    fs::create_dir_all(sub_docs.join("sub/nested")).unwrap();
    fs::write(
        sub_docs.join("conf.py"),
        "exclude_patterns = ['_static/sub', '_downloads/sub', 'sub/nested', '_drafts', '_static', '_downloads']\nhtml_static_path = [123]\ndownloads_path = ['dl', 'dl']\ndownload_dir = 'dl'\n",
    )
    .unwrap();
    fs::write(sub_docs.join("page.rst"), "needle\n").unwrap();
    let patfile = tmp.path().join("pats.txt");
    fs::write(&patfile, "needle\n").unwrap();

    // File passthrough infers conf.py from parent directory!
    let (_exe, file_args) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Ripgrep,
        passthrough_args: vec![
            "needle".into(),
            sub_docs.join("page.rst").to_string_lossy().into_owned(),
        ],
        ..Default::default()
    })
    .unwrap();
    assert!(file_args.iter().any(|a| a == "!**/sub/nested/**"));

    // Grep with --exclude-dir=foo (contains '='), --regexp=needle, -f patfile, --file=patfile.
    let (_exe, g_args1) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Grep,
        conf: Some(sub_docs.join("conf.py")),
        passthrough_args: vec![
            "--exclude-dir=foo".into(),
            "--regexp=needle".into(),
            sub_docs.to_string_lossy().into_owned(),
        ],
        ..Default::default()
    })
    .unwrap();
    assert!(g_args1.iter().any(|a| a == "--exclude-dir=_drafts"));
    let (_exe, g_args2) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Grep,
        passthrough_args: vec!["-f".into(), patfile.to_string_lossy().into_owned()],
        ..Default::default()
    })
    .unwrap();
    assert!(g_args2.contains(&"-f".to_string()));
    let (_exe, g_args3) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Grep,
        passthrough_args: vec![
            format!("--file={}", patfile.display()),
            "--regexp".into(),
            "needle".into(),
        ],
        ..Default::default()
    })
    .unwrap();
    assert!(g_args3.contains(&"--regexp".to_string()));

    // --save appending to existing file without trailing newline + no positional pattern (-e needle).
    let no_nl = tmp.path().join("no_nl.rst");
    fs::write(&no_nl, "Existing heading without newline").unwrap();
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--save".into(),
            no_nl.to_string_lossy().into_owned(),
            "-e".into(),
            "needle".into(),
            sub_docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::SUCCESS
    );
    let saved_no_nl = fs::read_to_string(&no_nl).unwrap();
    assert!(saved_no_nl.contains("Existing heading without newline\n\n.. sphinxgrep::"));

    // Non-save invalid regex prints stderr and returns > 0.
    assert_ne!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "[unclosed".into(),
            sub_docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::SUCCESS
    );

    // Directive expansion: `* -` body, empty :tool:, empty pattern, and "sg::" inside prose.
    let sg_src = tmp.path().join("sg_src");
    fs::create_dir_all(&sg_src).unwrap();
    fs::write(sg_src.join("conf.py"), "project = 'SgEdge'\n").unwrap();
    fs::write(sg_src.join("notes.txt"), "SG_HIT_TOKEN\n").unwrap();
    fs::write(
        sg_src.join("prose_only.rst"),
        "Prose\n=====\n\nThis mentions sg:: in passing.\n",
    )
    .unwrap();
    fs::write(
        sg_src.join("index.rst"),
        "Index\n=====\n\n.. toctree::\n\n   prose_only\n\n.. sg:: SG_HIT_TOKEN\n   :tool:\n\n   * - File\n     - Line\n     - Match\n   * - ...\n     - ...\n     - ...\n\n.. sg::\n   :args: -e SG_HIT_TOKEN\n   :path: notes.txt\n",
    )
    .unwrap();
    let mut sg_app = SphinxApp::new(
        &sg_src,
        tmp.path().join("sg_out"),
        tmp.path().join("sg_dt"),
        "html",
        HashMap::new(),
    )
    .unwrap();
    sg_app.build().unwrap();
    let sg_html = fs::read_to_string(tmp.path().join("sg_out/index.html")).unwrap();
    assert!(sg_html.contains("SG_HIT_TOKEN"));

    // Additional grep.rs branches:
    // - no conf.py anywhere (falls back to "."), no html_static_path/downloads_path, non-str/empty values
    // - include_build/include_static/include_drafts/include_downloads all true for both Ripgrep and Grep
    // - `**/already_star` in exclude_patterns, `--help` with conf_path, `--regexp` and `--file` flags
    // - `parse_grep_output` with non-numeric middle segment (`a:abc:def`)
    // - `--save` failing with empty stderr (`grep -s -E [unclosed`)
    let bare_dir = tmp.path().join("bare_dir");
    fs::create_dir_all(&bare_dir).unwrap();
    fs::write(bare_dir.join("bare.txt"), "bare\n").unwrap();
    let (_exe, bare_args) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Ripgrep,
        passthrough_args: vec!["--regexp".into(), "bare".into()],
        ..Default::default()
    })
    .unwrap();
    assert!(bare_args.last().is_some());

    let (_exe, file_flag_args) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Grep,
        passthrough_args: vec!["--file".into(), patfile.to_string_lossy().into_owned()],
        ..Default::default()
    })
    .unwrap();
    assert!(file_flag_args.contains(&"--file".to_string()));

    let conf_star = tmp.path().join("conf_star_dir");
    fs::create_dir_all(&conf_star).unwrap();
    fs::write(
        conf_star.join("conf.py"),
        "exclude_patterns = ['**/already_star']\nhtml_static_path = 'not_a_list'\ndownloads_path = ['', 123]\ndownload_dir = ''\n",
    )
    .unwrap();
    for tool in [SearchTool::Ripgrep, SearchTool::Grep] {
        let (_exe, all_inc) = build_tool_args(&GrepCommandConfig {
            tool,
            conf: Some(conf_star.join("conf.py")),
            include_static: true,
            include_build: true,
            include_drafts: true,
            include_downloads: true,
            passthrough_args: vec!["needle".into()],
            ..Default::default()
        })
        .unwrap();
        assert!(!all_inc.iter().any(|a| a.contains("_build")));

        let (_exe, help_args) = build_tool_args(&GrepCommandConfig {
            tool,
            conf: Some(conf_star.join("conf.py")),
            passthrough_args: vec!["--help".into()],
            ..Default::default()
        })
        .unwrap();
        assert!(help_args.contains(&"--help".to_string()));
    }

    let parsed_non_num = parse_grep_output("file.rst:not_a_num:body\n");
    assert_eq!(parsed_non_num[0].file, "file.rst");
    assert_eq!(parsed_non_num[0].line, None);
    assert_eq!(parsed_non_num[0].text, "not_a_num:body");

    // Silent grep syntax failure (exit 2, empty stderr) in --save mode.
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "grep".into(),
            "--save".into(),
            tmp.path().join("never.rst").to_string_lossy().into_owned(),
            "-s".into(),
            "-E".into(),
            "[unclosed".into(),
            bare_dir.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::from(2)
    );

    // `expand_sphinxgrep_directives` with missing relative :path: falling back to srcdir.
    let rel_src = tmp.path().join("rel_sg");
    fs::create_dir_all(rel_src.join("sub")).unwrap();
    fs::write(rel_src.join("conf.py"), "project = 'RelSg'\n").unwrap();
    fs::write(rel_src.join("top.txt"), "REL_NEEDLE\n").unwrap();
    fs::write(rel_src.join("index.rst"), "Top\n===\n\n.. toctree::\n\n   sub/page\n").unwrap();
    fs::write(
        rel_src.join("sub/page.rst"),
        "Sub\n===\n\n.. sphinxgrep:: REL_NEEDLE\n   :path: top.txt\n",
    )
    .unwrap();
    let mut rel_app = SphinxApp::new(
        &rel_src,
        tmp.path().join("rel_sg_out"),
        tmp.path().join("rel_sg_dt"),
        "html",
        HashMap::new(),
    )
    .unwrap();
    rel_app.build().unwrap();

    // Final grep.rs edge branches:
    // - `SearchTool::Grep` with `-l` (without `-r`) -> skips `-n`, enters `411` false branch
    // - `srcdir: Some(bare_dir)` with no `conf.py` -> `conf_path` is `None` (`248` false)
    // - `passthrough_args: vec!["needle", "/"]` -> `p.parent()` is `None` (`216` false)
    // - `grep -s pat /no/such/file` in `--save` -> exit_code 2 with empty stderr (`925` false)
    // - `--save` appending to an EXISTING EMPTY file -> `existing.is_empty()` (`966`, `969` false)
    let (_exe, grep_l_args) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Grep,
        srcdir: Some(bare_dir.clone()),
        passthrough_args: vec!["-l".into(), "bare".into()],
        ..Default::default()
    })
    .unwrap();
    assert!(!grep_l_args.contains(&"-n".to_string()));

    let (_exe, root_slash_args) = build_tool_args(&GrepCommandConfig {
        tool: SearchTool::Ripgrep,
        passthrough_args: vec!["needle".into(), "/".into()],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(root_slash_args.last().map(String::as_str), Some("/"));

    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "grep".into(),
            "--save".into(),
            tmp.path().join("never_silent.rst").to_string_lossy().into_owned(),
            "-s".into(),
            "bare".into(),
            tmp.path().join("missing_target_file.rst").to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::from(2)
    );

    let empty_save = tmp.path().join("empty_existing.rst");
    fs::write(&empty_save, "").unwrap();
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--save".into(),
            empty_save.to_string_lossy().into_owned(),
            "bare".into(),
            bare_dir.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::SUCCESS
    );
}

#[test]
fn sphinxgrep_searches_sphinx_searchtools_index_and_respects_docindex_feature_gate() {
    use sphinxdocrs::grep::run_cli_with_args;
    use sphinxdocrs::search::{discover_searchtools_index, search_searchtools_index};

    let tmp = tempdir().unwrap();
    let srcdir = tmp.path().join("docs");
    let outdir = srcdir.join("_build/html");
    let jsondir = srcdir.join("_build/json");
    let doctreedir = srcdir.join("_build/doctrees");
    fs::create_dir_all(&srcdir).unwrap();

    #[cfg(feature = "docindex-search")]
    let conf_py = "project = 'SearchToolsDemo'\nextensions = ['sphinxdocrs::extensions::docindex']\n";
    #[cfg(not(feature = "docindex-search"))]
    let conf_py = "project = 'SearchToolsDemo'\n";
    fs::write(srcdir.join("conf.py"), conf_py).unwrap();

    fs::write(
        srcdir.join("index.rst"),
        "Home\n====\n\n.. toctree::\n\n   widgets\n\nWelcome to the overview.\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("widgets.rst"),
        "Widget Guide\n============\n\n.. index:: rendering pipeline\n\n.. py:function:: render_widget(width)\n\n   Renders configurable widgets cleanly.\n\nAdvanced Customization\n----------------------\n\nDetails about customizable layouts.\n",
    )
    .unwrap();

    // Before building, auto-discovery returns Ok(None) cleanly ("if there is one").
    assert_eq!(
        discover_searchtools_index(None, Some(&srcdir), Some(&doctreedir)).unwrap(),
        None
    );
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "searchindex".into(),
            "--srcdir".into(),
            srcdir.to_string_lossy().into_owned(),
            "render_widget".into(),
        ]),
        std::process::ExitCode::from(1)
    );

    // Build HTML (`searchindex.js` + optional `_static/docindex.json`) and JSON (`searchindex.json`).
    SphinxApp::new(&srcdir, &outdir, &doctreedir, "html", HashMap::new())
        .unwrap()
        .build()
        .unwrap();
    SphinxApp::new(&srcdir, &jsondir, &doctreedir, "json", HashMap::new())
        .unwrap()
        .build()
        .unwrap();

    assert!(outdir.join("searchindex.js").is_file());
    assert!(jsondir.join("searchindex.json").is_file());

    let discovered = discover_searchtools_index(None, Some(&srcdir), Some(&doctreedir))
        .unwrap()
        .expect("should auto-discover _build/html/searchindex.js");
    assert_eq!(discovered, outdir.join("searchindex.js"));

    // Query object, section heading, index entry, and stemmed body term on both JS & JSON.
    for idx_path in [outdir.join("searchindex.js"), jsondir.join("searchindex.json")] {
        let obj_hits = search_searchtools_index(&idx_path, "render_widget", "en", None).unwrap();
        assert!(
            obj_hits.iter().any(|h| h.kind == "object" && h.docname == "widgets"),
            "obj_hits: {obj_hits:?}"
        );
        let sec_hits = search_searchtools_index(&idx_path, "Advanced Customization", "en", None).unwrap();
        assert!(
            sec_hits.iter().any(|h| h.kind == "section" && h.docname == "widgets"),
            "sec_hits: {sec_hits:?}"
        );
        let idx_hits = search_searchtools_index(&idx_path, "rendering pipeline", "en", None).unwrap();
        assert!(
            idx_hits.iter().any(|h| h.kind == "index" && h.docname == "widgets"),
            "idx_hits: {idx_hits:?}"
        );
        // Stemmed query (`customizing` -> `custom`) matches `customizable` in `widgets.rst`!
        let query_word = if cfg!(feature = "search-stemming") {
            "customizing"
        } else {
            "customizable"
        };
        let stem_hits = search_searchtools_index(&idx_path, query_word, "en", Some(5)).unwrap();
        assert!(
            stem_hits.iter().any(|h| h.docname == "widgets"),
            "stem_hits: {stem_hits:?}"
        );
    }

    // Explicit missing --index errors with exit code 2.
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "searchindex".into(),
            "--index".into(),
            tmp.path().join("missing.js").to_string_lossy().into_owned(),
            "render_widget".into(),
        ]),
        std::process::ExitCode::from(2)
    );

    // `sphinxgrep searchindex --save` + `--json` + `rg --search-index`.
    let saved_idx_rst = tmp.path().join("saved_searchindex.rst");
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "searchindex".into(),
            "--srcdir".into(),
            srcdir.to_string_lossy().into_owned(),
            "--doctreedir".into(),
            doctreedir.to_string_lossy().into_owned(),
            "--save".into(),
            saved_idx_rst.to_string_lossy().into_owned(),
            "render_widget".into(),
        ]),
        std::process::ExitCode::SUCCESS
    );
    let saved_rst_text = fs::read_to_string(&saved_idx_rst).unwrap();
    assert!(saved_rst_text.contains(".. sphinxgrep:: render_widget"));
    assert!(saved_rst_text.contains(":tool: searchindex"));
    assert!(saved_rst_text.contains("searchindex:object"));

    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "searchindex".into(),
            "--index".into(),
            jsondir.join("searchindex.json").to_string_lossy().into_owned(),
            "--json".into(),
            "render_widget".into(),
        ]),
        std::process::ExitCode::SUCCESS
    );

    // `rg --search-index` finds stemmed searchindex hit even when literal `"customizing"` is not in `.rst`.
    let rg_query = if cfg!(feature = "search-stemming") {
        "customizing"
    } else {
        "customizable"
    };
    let rg_with_idx = run_grep(&GrepCommandConfig {
        tool: SearchTool::Ripgrep,
        srcdir: Some(srcdir.clone()),
        doctreedir: Some(doctreedir.clone()),
        search_index: true,
        passthrough_args: vec![rg_query.into()],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(rg_with_idx.exit_code, 0);
    assert!(
        rg_with_idx
            .matches
            .iter()
            .any(|m| m.text.contains("[searchindex:")),
        "matches: {:?}",
        rg_with_idx.matches
    );

    // `.. sphinxgrep::` directive with `:tool: searchindex` and `:search-index:` expansion.
    let dir_src = tmp.path().join("dir_idx_src");
    fs::create_dir_all(&dir_src).unwrap();
    fs::write(dir_src.join("conf.py"), "project = 'DirIdx'\n").unwrap();
    fs::write(
        dir_src.join("index.rst"),
        format!(
            "DirIdx\n======\n\n.. sphinxgrep:: render_widget\n   :tool: searchindex\n   :table:\n   :index: {}\n   :language: en\n   :limit: 3\n\n.. sphinxgrep:: {rg_query}\n   :search-index:\n   :index: {}\n",
            outdir.join("searchindex.js").display(),
            jsondir.join("searchindex.json").display(),
        ),
    )
    .unwrap();
    let dir_out = tmp.path().join("dir_idx_out");
    let dir_dt = tmp.path().join("dir_idx_dt");
    SphinxApp::new(&dir_src, &dir_out, &dir_dt, "html", HashMap::new())
        .unwrap()
        .build()
        .unwrap();
    let dir_html = fs::read_to_string(dir_out.join("index.html")).unwrap();
    assert!(dir_html.contains("searchindex:object"), "{dir_html}");
    assert!(dir_html.contains("searchindex:term"), "{dir_html}");

    #[cfg(feature = "docindex-search")]
    {
        assert!(outdir.join("_static/docindex.json").is_file());
        assert_eq!(
            run_cli_with_args(&[
                "sphinxgrep".into(),
                "docindex".into(),
                "--srcdir".into(),
                srcdir.to_string_lossy().into_owned(),
                "--doctreedir".into(),
                doctreedir.to_string_lossy().into_owned(),
                "--type".into(),
                "sphinx_html".into(),
                "--json".into(),
                "configurable widgets".into(),
            ]),
            std::process::ExitCode::SUCCESS
        );
        let docidx_save = tmp.path().join("saved_docindex.rst");
        assert_eq!(
            run_cli_with_args(&[
                "sphinxgrep".into(),
                "docindex".into(),
                "--index".into(),
                outdir.join("_static/docindex.json").to_string_lossy().into_owned(),
                "--save".into(),
                docidx_save.to_string_lossy().into_owned(),
                "configurable".into(),
            ]),
            std::process::ExitCode::SUCCESS
        );
        let docidx_saved_txt = fs::read_to_string(&docidx_save).unwrap();
        assert!(docidx_saved_txt.contains(":tool: docindex"));
        assert!(docidx_saved_txt.contains("docindex:sphinx_html"));

        let rg_with_docidx = run_grep(&GrepCommandConfig {
            tool: SearchTool::Ripgrep,
            srcdir: Some(srcdir.clone()),
            doctreedir: Some(doctreedir.clone()),
            docindex: true,
            passthrough_args: vec!["configurable".into()],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(rg_with_docidx.exit_code, 0);
        assert!(
            rg_with_docidx
                .matches
                .iter()
                .any(|m| m.text.contains("[docindex:")),
            "matches: {:?}",
            rg_with_docidx.matches
        );

        let docidx_dir_src = tmp.path().join("docidx_dir_src");
        fs::create_dir_all(&docidx_dir_src).unwrap();
        fs::write(docidx_dir_src.join("conf.py"), "project = 'DocIdxDir'\n").unwrap();
        fs::write(
            docidx_dir_src.join("index.rst"),
            format!(
                "DocIdxDir\n=========\n\n.. sphinxgrep:: configurable\n   :tool: docindex\n   :table:\n   :docindex-path: {}\n   :docindex-type: sphinx_html\n",
                outdir.join("_static/docindex.json").display(),
            ),
        )
        .unwrap();
        let docidx_dir_out = tmp.path().join("docidx_dir_out");
        SphinxApp::new(
            &docidx_dir_src,
            &docidx_dir_out,
            tmp.path().join("docidx_dir_dt"),
            "html",
            HashMap::new(),
        )
        .unwrap()
        .build()
        .unwrap();
        let docidx_html = fs::read_to_string(docidx_dir_out.join("index.html")).unwrap();
        assert!(docidx_html.contains("docindex:sphinx_html"), "{docidx_html}");
    }

    #[cfg(not(feature = "docindex-search"))]
    {
        // Feature-gated out: `docindex` CLI subcommand is rejected, and `:tool: docindex` errors clearly.
        assert_eq!(
            run_cli_with_args(&["sphinxgrep".into(), "docindex".into(), "widget".into()]),
            std::process::ExitCode::from(2)
        );
        let gated_src = tmp.path().join("gated_src");
        fs::create_dir_all(&gated_src).unwrap();
        fs::write(gated_src.join("conf.py"), "project = 'Gated'\n").unwrap();
        fs::write(
            gated_src.join("index.rst"),
            "Gated\n=====\n\n.. sphinxgrep:: widget\n   :tool: docindex\n",
        )
        .unwrap();
        let err = SphinxApp::new(
            &gated_src,
            tmp.path().join("gated_out"),
            tmp.path().join("gated_dt"),
            "html",
            HashMap::new(),
        )
        .unwrap()
        .build()
        .unwrap_err();
        assert!(err.to_string().contains("docindex-search"), "{err}");
    }
}

#[test]
fn sphinxgrep_sandbox_is_on_by_default_and_configurable() {
    use sphinxdocrs::grep::{
        GrepSandboxContainment, GrepSandboxMode, run_cli_with_args,
    };

    assert_eq!(GrepCommandConfig::default().sandbox, GrepSandboxMode::Auto);
    assert_eq!(
        GrepSandboxMode::from_str_lossy("mxc"),
        Some(GrepSandboxMode::Mxc)
    );
    assert_eq!(
        GrepSandboxMode::from_str_lossy("ai-sandbox"),
        Some(GrepSandboxMode::AiSandbox)
    );
    assert_eq!(
        GrepSandboxMode::from_str_lossy("off"),
        Some(GrepSandboxMode::Off)
    );
    assert_eq!(
        GrepSandboxContainment::from_str_lossy("bubblewrap"),
        Some(GrepSandboxContainment::Bubblewrap)
    );

    let tmp = tempdir().unwrap();
    let docs = tmp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("conf.py"), "project = 'SandboxGrep'\n").unwrap();
    fs::write(docs.join("page.rst"), "SANDBOX_NEEDLE\n").unwrap();

    // Unsandboxed explicit `--no-sandbox` / `--sandbox off` always works.
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--no-sandbox".into(),
            "--conf".into(),
            docs.join("conf.py").to_string_lossy().into_owned(),
            "SANDBOX_NEEDLE".into(),
            docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::SUCCESS
    );

    // Invalid `--sandbox-env` fails cleanly with exit 2.
    assert_eq!(
        run_cli_with_args(&[
            "sphinxgrep".into(),
            "rg".into(),
            "--sandbox-env".into(),
            "BAD_ENV".into(),
            "SANDBOX_NEEDLE".into(),
            docs.to_string_lossy().into_owned(),
        ]),
        std::process::ExitCode::from(2)
    );

    // Directive `:sandbox: off`, `:no-sandbox:`, and invalid `:sandbox: invalid`.
    let dir_src = tmp.path().join("dir_sb_src");
    fs::create_dir_all(&dir_src).unwrap();
    fs::write(dir_src.join("conf.py"), "project = 'DirSb'\n").unwrap();
    fs::write(dir_src.join("hit.txt"), "DIRECTIVE_SB_HIT\n").unwrap();
    fs::write(
        dir_src.join("index.rst"),
        "DirSb\n=====\n\n.. sphinxgrep:: DIRECTIVE_SB_HIT\n   :sandbox: off\n   :path: hit.txt\n\n.. sphinxgrep:: DIRECTIVE_SB_HIT\n   :no-sandbox:\n   :path: hit.txt\n",
    )
    .unwrap();
    let dir_out = tmp.path().join("dir_sb_out");
    SphinxApp::new(
        &dir_src,
        &dir_out,
        tmp.path().join("dir_sb_dt"),
        "html",
        HashMap::new(),
    )
    .unwrap()
    .build()
    .unwrap();
    assert!(
        fs::read_to_string(dir_out.join("index.html"))
            .unwrap()
            .contains("DIRECTIVE_SB_HIT")
    );

    let bad_sb_src = tmp.path().join("bad_sb_src");
    fs::create_dir_all(&bad_sb_src).unwrap();
    fs::write(bad_sb_src.join("conf.py"), "project = 'BadSb'\n").unwrap();
    fs::write(
        bad_sb_src.join("index.rst"),
        ".. sphinxgrep:: x\n   :sandbox: unknown_sb\n",
    )
    .unwrap();
    assert!(
        SphinxApp::new(
            &bad_sb_src,
            tmp.path().join("bad_sb_out"),
            tmp.path().join("bad_sb_dt"),
            "html",
            HashMap::new(),
        )
        .unwrap()
        .build()
        .is_err()
    );

    #[cfg(all(feature = "grep-sandbox", any(target_os = "linux", target_os = "macos")))]
    {
        for mode in [GrepSandboxMode::Auto, GrepSandboxMode::Mxc, GrepSandboxMode::AiSandbox] {
            let res = run_grep(&GrepCommandConfig {
                tool: SearchTool::Ripgrep,
                conf: Some(docs.join("conf.py")),
                sandbox: mode,
                sandbox_environment: vec![("ALLOWLIST_TEST".into(), "1".into())],
                passthrough_args: vec![
                    "SANDBOX_NEEDLE".into(),
                    docs.to_string_lossy().into_owned(),
                ],
                ..Default::default()
            })
            .unwrap();
            assert_eq!(res.exit_code, 0, "mode={mode:?}");
            assert_eq!(res.matches.len(), 1);
        }

        // CLI `--sandbox ai-sandbox` and `--sandbox-read-only-root /nonexistent` error.
        assert_eq!(
            run_cli_with_args(&[
                "sphinxgrep".into(),
                "grep".into(),
                "--sandbox".into(),
                "ai-sandbox".into(),
                "--conf".into(),
                docs.join("conf.py").to_string_lossy().into_owned(),
                "SANDBOX_NEEDLE".into(),
                docs.to_string_lossy().into_owned(),
            ]),
            std::process::ExitCode::SUCCESS
        );
        assert_eq!(
            run_cli_with_args(&[
                "sphinxgrep".into(),
                "rg".into(),
                "--sandbox-read-only-root".into(),
                tmp.path().join("missing_ro_root").to_string_lossy().into_owned(),
                "SANDBOX_NEEDLE".into(),
                docs.to_string_lossy().into_owned(),
            ]),
            std::process::ExitCode::from(2)
        );
    }

    #[cfg(not(all(feature = "grep-sandbox", any(target_os = "linux", target_os = "macos"))))]
    {
        for mode in [GrepSandboxMode::Mxc, GrepSandboxMode::AiSandbox] {
            let err = run_grep(&GrepCommandConfig {
                tool: SearchTool::Ripgrep,
                conf: Some(docs.join("conf.py")),
                sandbox: mode,
                passthrough_args: vec![
                    "SANDBOX_NEEDLE".into(),
                    docs.to_string_lossy().into_owned(),
                ],
                ..Default::default()
            })
            .unwrap_err();
            assert!(matches!(err, GrepError::Sandbox(_)), "{err}");
        }
    }
}
