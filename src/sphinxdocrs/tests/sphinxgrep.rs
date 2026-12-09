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
