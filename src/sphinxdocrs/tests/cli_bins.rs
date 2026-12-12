//! CLI-boundary coverage for the native Sphinx binary entrypoints.
//!
//! These tests deliberately spawn Cargo's binary targets so coverage is
//! attributed to `src/bin/*.rs`, not only to the library helpers.

use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

use tempfile::TempDir;
const APIDOC_RS: &str = env!("CARGO_BIN_EXE_sphinx-apidoc-rs");
const AUTOGEN_RS: &str = env!("CARGO_BIN_EXE_sphinx-autogen-rs");
const BUILD_RS: &str = env!("CARGO_BIN_EXE_sphinx-build-rs");
const ERRORS_RS: &str = env!("CARGO_BIN_EXE_sphinx-errors-rs");

fn run(binary: &str, args: &[&str], cwd: &Path) -> Output {
    Command::new(binary)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap_or_else(|error| panic!("failed to run {binary}: {error}"))
}

fn assert_exit(output: &Output, expected: i32) {
    assert_eq!(
        output.status.code(),
        Some(expected),
        "unexpected exit status; stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn touch_forward(path: &Path) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(120))
        .unwrap();
}

fn write_package(root: &Path) -> std::path::PathBuf {
    let package = root.join("mypkg");
    std::fs::create_dir_all(package.join("sub")).unwrap();
    for relative in [
        "__init__.py",
        "core.py",
        "excluded.py",
        "sub/__init__.py",
        "sub/helper.py",
    ] {
        std::fs::write(package.join(relative), b"").unwrap();
    }
    package
}

#[test]
fn apidoc_covers_validation_generation_exclusion_and_remove_old() {
    let tmp = TempDir::new().unwrap();
    let package = write_package(tmp.path());
    let output_dir = tmp.path().join("apidoc");

    let invalid = run(
        APIDOC_RS,
        &["-o", output_dir.to_str().unwrap(), "missing"],
        tmp.path(),
    );
    assert_exit(&invalid, 1);
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("not a directory"));

    std::fs::create_dir_all(&output_dir).unwrap();
    std::fs::write(output_dir.join("stale.rst"), b"stale").unwrap();
    let generated = run(
        APIDOC_RS,
        &[
            "-o",
            output_dir.to_str().unwrap(),
            "--force",
            "--remove-old",
            package.to_str().unwrap(),
            "*/excluded.py",
            "excluded?.py",
            "module[abc].py",
        ],
        tmp.path(),
    );
    assert_exit(&generated, 0);
    assert!(output_dir.join("modules.rst").is_file());
    assert!(output_dir.join("mypkg.rst").is_file());
    assert!(!output_dir.join("stale.rst").exists());
    assert!(!output_dir.to_string_lossy().contains("excluded"));
    assert!(!output_dir.join("mypkg.excluded.rst").exists());
}

#[test]
fn apidoc_covers_dry_run_full_and_output_errors() {
    let tmp = TempDir::new().unwrap();
    let package = write_package(tmp.path());
    let dry_output = tmp.path().join("dry");

    let dry_run = run(
        APIDOC_RS,
        &[
            "--dry-run",
            "--no-toc",
            "-o",
            dry_output.to_str().unwrap(),
            package.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&dry_run, 0);
    assert!(!dry_output.exists());

    let full_output = tmp.path().join("full");
    let full = run(
        APIDOC_RS,
        &[
            "--full",
            "--doc-project",
            "Full Project",
            "--doc-author",
            "An Author",
            "-o",
            full_output.to_str().unwrap(),
            package.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&full, 0);
    assert!(full_output.join("conf.py").is_file());
    assert!(full_output.join("index.rst").is_file());
    assert!(full_output.join("Makefile").is_file());

    let output_file = tmp.path().join("not-a-directory");
    std::fs::write(&output_file, b"file").unwrap();
    let error = run(
        APIDOC_RS,
        &[
            "-o",
            output_file.to_str().unwrap(),
            package.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&error, 1);
    assert!(String::from_utf8_lossy(&error.stderr).contains("cannot create"));
}

#[cfg(all(feature = "lsp-source-analysis", feature = "rust-source-analysis"))]
#[test]
fn apidoc_lsp_generates_aggregate_api_page_and_toc_entry() {
    let python = Command::new("python3").arg("--version").output();
    if !python.is_ok_and(|output| output.status.success()) {
        eprintln!("skipping LSP apidoc integration: python3 is unavailable");
        return;
    }

    let tmp = TempDir::new().unwrap();
    let source_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/rust");
    let fake_server = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
    let conf_file = tmp.path().join("conf.py");
    let fake_server_literal = serde_json::to_string(&fake_server.to_string_lossy()).unwrap();
    std::fs::write(
        &conf_file,
        format!(
            "source_backend = 'lsp'\nsource_lsp_sandbox = 'trusted-local'\nsource_lsp_servers = {{'rust': ['python3', {fake_server_literal}, 'definition']}}\nsource_lsp_server_environment = {{'rust': {{'LANG': 'C'}}}}\nsource_lsp_definition_url_template = 'https://example.test/blob/main/{{path}}#L{{line}}-C{{column}}'\n"
        ),
    )
    .unwrap();
    let output_dir = tmp.path().join("apidoc");
    let source_root = source_root.to_string_lossy().into_owned();
    let conf_file = conf_file.to_string_lossy().into_owned();
    let output_dir_arg = output_dir.to_string_lossy().into_owned();

    let generated = run(
        APIDOC_RS,
        &[
            "-o",
            &output_dir_arg,
            "--force",
            "--source-mode",
            "rust",
            "--source-backend",
            "lsp",
            "--conf-file",
            &conf_file,
            &source_root,
        ],
        tmp.path(),
    );
    assert_exit(&generated, 0);

    let api_page = std::fs::read_to_string(output_dir.join("lsp-api.rst")).unwrap();
    assert!(
        api_page.contains("answer"),
        "generated API page:\n{api_page}"
    );
    assert!(
        api_page.contains("https://example.test/blob/main/"),
        "generated API page has no mapped definition link:\n{api_page}"
    );
    let toc = std::fs::read_to_string(output_dir.join("modules.rst")).unwrap();
    assert!(toc.contains("lsp-api"), "generated toctree:\n{toc}");

    std::fs::write(
        output_dir.join("conf.py"),
        "project = 'LSP apidoc integration'\nmaster_doc = 'modules'\nextensions = []\n",
    )
    .unwrap();
    let html_dir = tmp.path().join("html");
    let build = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-E",
            output_dir.to_str().unwrap(),
            html_dir.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&build, 0);
    let rendered_api = std::fs::read_to_string(html_dir.join("lsp-api.html")).unwrap();
    assert!(
        rendered_api.contains("answer"),
        "rendered LSP API page:\n{rendered_api}"
    );
    assert!(
        rendered_api.contains("href=\"https://example.test/blob/main/"),
        "rendered LSP API page has no definition link:\n{rendered_api}"
    );
}

#[test]
fn apidoc_parse_error_is_reported() {
    let tmp = TempDir::new().unwrap();
    let output = run(APIDOC_RS, &[], tmp.path());
    assert_exit(&output, 2);
    assert!(String::from_utf8_lossy(&output.stderr).contains("required"));
}

#[test]
fn apidoc_python_fallback_help_is_available() {
    let tmp = TempDir::new().unwrap();
    let output = run(APIDOC_RS, &["--use-python-impl", "--help"], tmp.path());
    assert_exit(&output, 0);
}

#[test]
fn autogen_covers_empty_entries_output_selection_and_remove_old() {
    let tmp = TempDir::new().unwrap();
    let empty_source = tmp.path().join("empty.rst");
    std::fs::write(&empty_source, "Plain text.\n").unwrap();
    let empty = run(AUTOGEN_RS, &[empty_source.to_str().unwrap()], tmp.path());
    assert_exit(&empty, 0);

    let source = tmp.path().join("autosummary.rst");
    std::fs::write(
        &source,
        ".. autosummary::\n   :toctree: api\n\n   mymod\n   mypkg.MyClass\n",
    )
    .unwrap();
    let output_dir = tmp.path().join("stubs");
    std::fs::create_dir_all(&output_dir).unwrap();
    std::fs::write(output_dir.join("stale.rst"), b"stale").unwrap();
    let generated = run(
        AUTOGEN_RS,
        &[
            "-o",
            output_dir.to_str().unwrap(),
            "--remove-old",
            source.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&generated, 0);
    assert!(output_dir.join("mymod.rst").is_file());
    assert!(output_dir.join("mypkg.MyClass.rst").is_file());
    assert!(!output_dir.join("stale.rst").exists());

    let fallback_source = tmp.path().join("fallback.rst");
    std::fs::write(
        &fallback_source,
        ".. autosummary::\n   :toctree: fallback\n\n   another_module\n",
    )
    .unwrap();
    let fallback = run(AUTOGEN_RS, &[fallback_source.to_str().unwrap()], tmp.path());
    assert_exit(&fallback, 0);
    assert!(tmp.path().join("fallback/another_module.rst").is_file());

    let no_tree_source = tmp.path().join("no-tree.rst");
    std::fs::write(&no_tree_source, ".. autosummary::\n\n   no_tree_module\n").unwrap();

    let missing_output = run(AUTOGEN_RS, &[no_tree_source.to_str().unwrap()], tmp.path());
    assert_exit(&missing_output, 1);
    assert!(String::from_utf8_lossy(&missing_output.stderr).contains("no output directory"));
}

#[test]
fn autogen_covers_empty_output_path_and_long_entry_list() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("many.rst");
    let entries = (0..21)
        .map(|index| format!("   module_{index}\n"))
        .collect::<String>();
    std::fs::write(&source, format!(".. autosummary::\n\n{entries}")).unwrap();

    let output = run(
        AUTOGEN_RS,
        &["-o", "", source.to_str().unwrap()],
        tmp.path(),
    );
    assert_exit(&output, 0);
    assert!(tmp.path().join("module_0.rst").is_file());
    assert!(tmp.path().join("module_20.rst").is_file());
    assert!(String::from_utf8_lossy(&output.stderr).contains("..."));
}

#[test]
fn build_covers_parse_scan_native_success_and_native_error() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("docs");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(
        source.join("conf.py"),
        "project = 'CLI coverage'\nmaster_doc = 'index'\nextensions = []\n",
    )
    .unwrap();
    std::fs::write(
        source.join("index.rst"),
        "CLI coverage\n===========\n\nText.\n",
    )
    .unwrap();

    let scan = run(
        BUILD_RS,
        &[
            "--scan-requirements",
            source.to_str().unwrap(),
            "unused-out",
        ],
        tmp.path(),
    );
    assert_exit(&scan, 0);

    let output_dir = tmp.path().join("html");
    let build = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-E",
            source.to_str().unwrap(),
            output_dir.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&build, 0);
    assert!(output_dir.join("index.html").is_file());

    let malformed = tmp.path().join("missing-source");
    let failed = run(
        BUILD_RS,
        &["-b", "html", malformed.to_str().unwrap(), "bad-out"],
        tmp.path(),
    );
    assert_exit(&failed, 1);

    let missing_requirement = tmp.path().join("missing-requirement");
    std::fs::create_dir_all(&missing_requirement).unwrap();
    std::fs::write(
        missing_requirement.join("conf.py"),
        "import package_that_is_not_installed_for_coverage\n",
    )
    .unwrap();
    let requirement_scan = run(
        BUILD_RS,
        &[
            "--scan-requirements",
            missing_requirement.to_str().unwrap(),
            "missing-requirement-out",
        ],
        tmp.path(),
    );
    assert_exit(&requirement_scan, 1);

    let invalid_source = tmp.path().join("invalid-source");
    std::fs::create_dir_all(&invalid_source).unwrap();
    std::fs::write(invalid_source.join("conf.py"), "project = 'Invalid'\n").unwrap();
    std::fs::write(invalid_source.join("index.rst"), [0xff, 0xfe, 0xfd]).unwrap();
    let invalid_build = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            invalid_source.to_str().unwrap(),
            "invalid-out",
        ],
        tmp.path(),
    );
    assert_exit(&invalid_build, 1);
}

#[test]
fn build_list_themes_avoids_cwd_conf_and_includes_explicitly_registered_themes() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("conf.py"),
        "raise AssertionError('CWD configuration must not run')\n",
    )
    .unwrap();
    let no_config = run(BUILD_RS, &["--list-themes"], tmp.path());
    assert_exit(&no_config, 0);
    assert!(
        String::from_utf8_lossy(&no_config.stdout).contains("sphinxdocrs_basic\tnative")
    );

    let local_theme = tmp.path().join("themes/cli-theme");
    std::fs::create_dir_all(&local_theme).unwrap();
    std::fs::write(local_theme.join("theme.toml"), "[theme]\n").unwrap();
    let overridden = run(
        BUILD_RS,
        &["--list-themes", "-D", "html_theme_path=themes"],
        tmp.path(),
    );
    assert_exit(&overridden, 0);
    assert!(
        String::from_utf8_lossy(&overridden.stdout).contains("cli-theme\thtml_theme_path"),
        "expected the -D theme path, stdout={} stderr={}",
        String::from_utf8_lossy(&overridden.stdout),
        String::from_utf8_lossy(&overridden.stderr)
    );

    let confdir = tmp.path().join("configured");
    std::fs::create_dir(&confdir).unwrap();
    std::fs::write(
        confdir.join("list_theme_extension.py"),
        "def setup(app):\n    app.add_html_theme('registered-theme', '/tmp/registered-theme')\n    return {'version': '1'}\n",
    )
    .unwrap();
    std::fs::write(
        confdir.join("conf.py"),
        "extensions = ['list_theme_extension']\n",
    )
    .unwrap();
    let configured = run(
        BUILD_RS,
        &["--list-themes", "-c", confdir.to_str().unwrap()],
        tmp.path(),
    );
    assert_exit(&configured, 0);
    assert!(
        String::from_utf8_lossy(&configured.stdout)
            .contains("registered-theme\tregistered"),
        "expected the explicitly registered theme, stdout={} stderr={}",
        String::from_utf8_lossy(&configured.stdout),
        String::from_utf8_lossy(&configured.stderr)
    );
}

#[test]
fn build_list_entry_points_is_metadata_only_and_avoids_cwd_configuration() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("conf.py"),
        "raise AssertionError('CWD configuration must not run')\n",
    )
    .unwrap();
    let listed = run(BUILD_RS, &["--list-entry-points"], tmp.path());
    assert_exit(&listed, 0);
    let stdout = String::from_utf8_lossy(&listed.stdout);
    assert!(stdout.starts_with("GROUP\tNAME\tVALUE\tDISTRIBUTION"));
    assert!(!stdout.contains("CWD configuration must not run"));
}

#[test]
fn build_plugin_flag_fails_clearly_for_python_builder_fallback() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("docs");
    std::fs::create_dir(&source).unwrap();
    let output = tmp.path().join("out");
    let result = run(
        BUILD_RS,
        &[
            "-b",
            "unsupported-builder",
            "--plugin",
            "example.extension",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&result, 2);
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("--plugin requires a native builder")
    );

    let forced_python = run(
        BUILD_RS,
        &[
            "--use-python-impl",
            "--plugin",
            "example.extension",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&forced_python, 2);
    assert!(
        String::from_utf8_lossy(&forced_python.stderr)
            .contains("--plugin requires a native builder")
    );
}

#[test]
fn build_diff_flags_and_diff_subcommand_report_generated_changes() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("docs");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("conf.py"), "project = 'Diff CLI'\n").unwrap();
    let index = source.join("index.rst");
    std::fs::write(&index, "Diff CLI\n========\n\nOriginal text.\n").unwrap();
    let output_dir = tmp.path().join("html");

    let first = run(
        BUILD_RS,
        &[
            "--stat",
            "-b",
            "html",
            "-E",
            source.to_str().unwrap(),
            output_dir.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&first, 0);
    assert!(String::from_utf8_lossy(&first.stdout).contains("files changed"));
    let saved_default = tmp.path().join(".sphinxdocrs-last.diff");
    assert!(saved_default.is_file());
    assert!(
        std::fs::read_to_string(&saved_default)
            .unwrap()
            .contains("diff --git a/index.html b/index.html")
    );

    std::fs::write(&index, "Diff CLI\n========\n\nUpdated text.\n").unwrap();
    let custom_diff = tmp.path().join("reports/update.diff");
    let custom_diff_arg = format!("--diff-output={}", custom_diff.display());
    let second = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "--diff",
            &custom_diff_arg,
            source.to_str().unwrap(),
            output_dir.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&second, 0);
    let printed_diff = String::from_utf8_lossy(&second.stdout);
    assert!(printed_diff.contains("diff --git a/index.html b/index.html"));
    assert!(String::from_utf8_lossy(&second.stderr).contains("wrote output diff to"));
    let saved_custom = std::fs::read_to_string(&custom_diff).unwrap();
    assert!(saved_custom.contains("Original text."));
    assert!(saved_custom.contains("Updated text."));

    let default_stat = run(
        BUILD_RS,
        &[
            "diff",
            "--stat",
            "--read-diff",
            custom_diff.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&default_stat, 0);
    assert!(String::from_utf8_lossy(&default_stat.stdout).contains("files changed"));
    let custom_patch = run(
        BUILD_RS,
        &["diff", "--read-diff", custom_diff.to_str().unwrap()],
        tmp.path(),
    );
    assert_exit(&custom_patch, 0);
    assert!(String::from_utf8_lossy(&custom_patch.stdout).contains("Updated text."));
}

#[test]
fn diff_reports_outdated_sources_and_saves_report_without_building() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("docs");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("conf.py"), "project = 'Freshness CLI'\n").unwrap();
    let index = source.join("index.rst");
    std::fs::write(&index, "Freshness CLI\n=============\n\nHome.\n").unwrap();
    std::fs::write(source.join("guide.rst"), "Guide\n=====\n\nBody.\n").unwrap();
    let build_dir = tmp.path().join("_build_py");
    let doctree_dir = build_dir.join("doctrees");
    let first_report_path = tmp.path().join("reports/first.txt");

    let first_scan = run(
        BUILD_RS,
        &[
            "diff",
            ".",
            "--doctree-dir",
            doctree_dir.to_str().unwrap(),
            "--output",
            first_report_path.to_str().unwrap(),
        ],
        &source,
    );
    assert_exit(&first_scan, 0);
    let first_report = String::from_utf8_lossy(&first_scan.stdout);
    assert!(first_report.contains("index.rst"));
    assert!(first_report.contains("guide.rst"));
    assert_eq!(
        std::fs::read_to_string(first_report_path).unwrap(),
        first_report
    );
    assert!(!build_dir.join("html/index.html").exists());

    let output_dir = build_dir.join("html");
    let build = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-d",
            doctree_dir.to_str().unwrap(),
            "-E",
            source.to_str().unwrap(),
            output_dir.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&build, 0);

    let clean_scan = run(
        BUILD_RS,
        &["diff", ".", "--doctree-dir", doctree_dir.to_str().unwrap()],
        &source,
    );
    assert_exit(&clean_scan, 0);
    assert_eq!(
        String::from_utf8_lossy(&clean_scan.stdout),
        "No source files are out of date.\n"
    );

    std::fs::write(&index, "Freshness CLI\n=============\n\nUpdated.\n").unwrap();
    touch_forward(&index);
    let updated_report_path = tmp.path().join("reports/updated.txt");
    let updated_scan = run(
        BUILD_RS,
        &[
            "diff",
            ".",
            "--doctree-dir",
            doctree_dir.to_str().unwrap(),
            "--output",
            updated_report_path.to_str().unwrap(),
        ],
        &source,
    );
    assert_exit(&updated_scan, 0);
    let updated_report = String::from_utf8_lossy(&updated_scan.stdout);
    assert!(updated_report.contains("index.rst"));
    assert!(!updated_report.contains("guide.rst"));
    assert_eq!(
        std::fs::read_to_string(updated_report_path).unwrap(),
        updated_report
    );

    let source_diff_path = tmp.path().join("reports/source.diff");
    let source_diff = run(
        BUILD_RS,
        &[
            "diff",
            ".",
            "--doctree-dir",
            doctree_dir.to_str().unwrap(),
            "--diff",
            "--output",
            source_diff_path.to_str().unwrap(),
        ],
        &source,
    );
    assert_exit(&source_diff, 0);
    let unified = String::from_utf8_lossy(&source_diff.stdout);
    assert!(unified.contains("diff --git a/index.rst b/index.rst"));
    assert!(unified.contains("-Home."));
    assert!(unified.contains("+Updated."));
    assert!(!unified.contains("guide.rst"));
    assert_eq!(std::fs::read_to_string(source_diff_path).unwrap(), unified);

    let changed_hashes = run(
        BUILD_RS,
        &[
            "diff",
            ".",
            "--doctree-dir",
            doctree_dir.to_str().unwrap(),
            "--hashes",
            "changed",
        ],
        &source,
    );
    assert_exit(&changed_hashes, 0);
    let changed_hashes = String::from_utf8_lossy(&changed_hashes.stdout);
    assert!(changed_hashes.contains("sha256:"));
    assert!(changed_hashes.contains("index.rst"));
    assert!(!changed_hashes.contains("guide.rst"));

    let all_hashes = run(
        BUILD_RS,
        &[
            "diff",
            ".",
            "--doctree-dir",
            doctree_dir.to_str().unwrap(),
            "--hashes",
            "all",
        ],
        &source,
    );
    assert_exit(&all_hashes, 0);
    let all_hashes = String::from_utf8_lossy(&all_hashes.stdout);
    assert!(all_hashes.contains("index.rst"));
    assert!(all_hashes.contains("guide.rst"));

    let count = run(
        BUILD_RS,
        &[
            "diff",
            "--count",
            ".",
            "--doctree-dir",
            doctree_dir.to_str().unwrap(),
        ],
        &source,
    );
    assert_exit(&count, 0);
    assert_eq!(
        String::from_utf8_lossy(&count.stdout),
        "1 source file(s) out of date\n"
    );

    let stat = run(
        BUILD_RS,
        &[
            "diff",
            "--stat",
            ".",
            "--doctree-dir",
            doctree_dir.to_str().unwrap(),
        ],
        &source,
    );
    assert_exit(&stat, 0);
    let stat_output = String::from_utf8_lossy(&stat.stdout);
    assert!(stat_output.contains("index.rst |"));
    assert!(stat_output.contains("1 file changed"));

    let combined_path = tmp.path().join("reports/stat-and-diff.patch");
    let combined = run(
        BUILD_RS,
        &[
            "diff",
            ".",
            "--doctree-dir",
            doctree_dir.to_str().unwrap(),
            "--diff",
            "--stat",
            "--output",
            combined_path.to_str().unwrap(),
        ],
        &source,
    );
    assert_exit(&combined, 0);
    let combined_output = String::from_utf8_lossy(&combined.stdout);
    let patch_start = combined_output
        .find("diff --git a/index.rst b/index.rst")
        .unwrap();
    assert!(combined_output[..patch_start].contains("# index.rst |"));
    assert!(combined_output[..patch_start].contains("# 1 file changed"));
    assert!(
        combined_output[..patch_start]
            .lines()
            .all(|line| line.is_empty() || line.starts_with("# "))
    );
    assert!(combined_output[patch_start..].contains("+Updated."));
    assert_eq!(
        std::fs::read_to_string(combined_path).unwrap(),
        combined_output
    );
}

#[test]
fn diff_subcommand_reports_missing_patch_file() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("docs");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("index.rst"), "Index\n=====\n").unwrap();
    let source_scan = run(
        BUILD_RS,
        &["diff", "--source-dir", source.to_str().unwrap()],
        tmp.path(),
    );
    assert_exit(&source_scan, 0);
    assert!(String::from_utf8_lossy(&source_scan.stdout).contains("index.rst"));

    let missing_patch = tmp.path().join("missing.diff");
    let result = run(
        BUILD_RS,
        &["diff", "--read-diff", missing_patch.to_str().unwrap()],
        tmp.path(),
    );

    assert_exit(&result, 2);
    assert!(String::from_utf8_lossy(&result.stderr).contains("cannot read diff"));

    let invalid_options = run(BUILD_RS, &["diff", "--unexpected"], tmp.path());
    assert_exit(&invalid_options, 2);
    assert!(String::from_utf8_lossy(&invalid_options.stderr).contains("unexpected argument"));

    let help = run(BUILD_RS, &["diff", "--help"], tmp.path());
    assert_exit(&help, 0);
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("--read-diff"));
    assert!(help_text.contains("--diff"));
    assert!(help_text.contains("--hashes"));
    assert!(help_text.contains("--count"));
    assert!(help_text.contains("Git-style diffstat"));
}

#[test]
fn build_routes_status_and_warnings_to_sphinx_cli_streams() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("docs");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("conf.py"), "project = 'CLI streams'\n").unwrap();
    std::fs::write(source.join("index.rst"), "Home\n====\n\nBody.\n").unwrap();
    std::fs::write(source.join("orphan.rst"), "Orphan\n======\n\nBody.\n").unwrap();

    let source_arg = source.to_str().unwrap();
    let normal_out = tmp.path().join("normal");
    let normal = run(
        BUILD_RS,
        &["-b", "html", "-E", source_arg, normal_out.to_str().unwrap()],
        tmp.path(),
    );
    assert_exit(&normal, 0);
    let normal_stdout = String::from_utf8_lossy(&normal.stdout);
    let normal_stderr = String::from_utf8_lossy(&normal.stderr);
    assert!(
        normal_stdout.contains("build succeeded"),
        "stdout: {normal_stdout}"
    );
    assert!(
        normal_stderr.contains("isn't included in any toctree"),
        "stderr: {normal_stderr}"
    );

    let quiet_out = tmp.path().join("quiet");
    let quiet = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-E",
            "-q",
            source_arg,
            quiet_out.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&quiet, 0);
    assert!(
        quiet.stdout.is_empty(),
        "quiet stdout: {}",
        String::from_utf8_lossy(&quiet.stdout)
    );
    assert!(
        String::from_utf8_lossy(&quiet.stderr).contains("isn't included in any toctree"),
        "quiet should keep warnings on stderr: {}",
        String::from_utf8_lossy(&quiet.stderr)
    );

    let silent_out = tmp.path().join("silent");
    let silent = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-E",
            "-Q",
            source_arg,
            silent_out.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&silent, 0);
    assert!(
        silent.stdout.is_empty(),
        "-Q stdout: {}",
        String::from_utf8_lossy(&silent.stdout)
    );
    assert!(
        silent.stderr.is_empty(),
        "-Q stderr: {}",
        String::from_utf8_lossy(&silent.stderr)
    );

    let verbose_out = tmp.path().join("verbose");
    let verbose_warm = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-E",
            source_arg,
            verbose_out.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&verbose_warm, 0);
    std::fs::write(source.join("added.rst"), "Added\n=====\n\nBody.\n").unwrap();
    let verbose = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-v",
            source_arg,
            verbose_out.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&verbose, 0);
    assert!(
        String::from_utf8_lossy(&verbose.stdout).contains("[build target] added"),
        "verbose status should be on stdout: {}",
        String::from_utf8_lossy(&verbose.stdout)
    );

    let warnfile = tmp.path().join("warnings.log");
    let warnfile_out = tmp.path().join("warnfile-out");
    let warnfile_build = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-E",
            "-w",
            warnfile.to_str().unwrap(),
            source_arg,
            warnfile_out.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&warnfile_build, 0);
    assert!(
        String::from_utf8_lossy(&warnfile_build.stderr).contains("isn't included in any toctree"),
        "-w should preserve warning stderr: {}",
        String::from_utf8_lossy(&warnfile_build.stderr)
    );
    assert!(
        std::fs::read_to_string(&warnfile)
            .unwrap()
            .contains("isn't included in any toctree"),
        "-w should write warnings to its file"
    );

    let warning_error_out = tmp.path().join("warning-error");
    let warning_error = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "-E",
            "-W",
            source_arg,
            warning_error_out.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&warning_error, 1);
    assert!(
        String::from_utf8_lossy(&warning_error.stderr).contains("isn't included in any toctree"),
        "-W should keep warnings on stderr: {}",
        String::from_utf8_lossy(&warning_error.stderr)
    );
}

#[test]
fn build_covers_make_mode_and_non_native_fallback_dispatch() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("docs");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("conf.py"), "project = 'Make mode'\n").unwrap();
    std::fs::write(source.join("index.rst"), "Make mode\n=========\n").unwrap();

    let make_output = tmp.path().join("make-html");
    let make = run(
        BUILD_RS,
        &[
            "-M",
            "html",
            source.to_str().unwrap(),
            make_output.to_str().unwrap(),
            "-Q",
        ],
        tmp.path(),
    );
    assert_exit(&make, 0);
    assert!(
        make_output.join("html/index.html").is_file(),
        "make stderr: {}",
        String::from_utf8_lossy(&make.stderr)
    );

    let fallback = run(
        BUILD_RS,
        &[
            "-b",
            "pickle",
            source.to_str().unwrap(),
            tmp.path().join("fallback-out").to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_ne!(fallback.status.code(), Some(2));
}

#[cfg(feature = "sqlite-error-db")]
#[test]
fn build_covers_sqlite_diagnostic_recording() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("docs");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("conf.py"), "project = 'SQLite build'\n").unwrap();
    std::fs::write(source.join("index.rst"), "SQLite build\n============\n").unwrap();

    let database = tmp.path().join("build-errors.db");
    let success = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "--error-db",
            database.to_str().unwrap(),
            source.to_str().unwrap(),
            tmp.path().join("html").to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&success, 0);
    assert!(database.is_file());

    let unusable_database = tmp.path().join("database-directory");
    std::fs::create_dir_all(&unusable_database).unwrap();
    let failure = run(
        BUILD_RS,
        &[
            "-b",
            "html",
            "--error-db",
            unusable_database.to_str().unwrap(),
            tmp.path().join("missing-source").to_str().unwrap(),
            tmp.path().join("failed-html").to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&failure, 1);
}

#[test]
fn build_parse_error_is_reported() {
    let tmp = TempDir::new().unwrap();
    let output = run(BUILD_RS, &[], tmp.path());
    assert_exit(&output, 2);
}

#[test]
fn build_python_fallback_help_is_available() {
    let tmp = TempDir::new().unwrap();
    let output = run(BUILD_RS, &["--use-python-impl", "--help"], tmp.path());
    assert_exit(&output, 0);
}

#[test]
fn autogen_parse_error_is_reported() {
    let tmp = TempDir::new().unwrap();
    let output = run(AUTOGEN_RS, &[], tmp.path());
    assert_exit(&output, 2);
}

#[test]
fn autogen_python_fallback_help_is_available() {
    let tmp = TempDir::new().unwrap();
    let output = run(AUTOGEN_RS, &["--use-python-impl", "--help"], tmp.path());
    assert_exit(&output, 0);
}

#[cfg(not(feature = "sqlite-error-db"))]
#[test]
fn errors_covers_default_disabled_import_and_sqlite_paths() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("build.log");
    std::fs::write(&source, "WARNING: docs/index.rst: warning\n").unwrap();
    let database = tmp.path().join("errors.db");

    let missing_source = run(ERRORS_RS, &[], tmp.path());
    assert_exit(&missing_source, 1);
    assert!(
        String::from_utf8_lossy(&missing_source.stderr)
            .contains("SQLite error logging is disabled")
    );

    let missing_db = run(
        ERRORS_RS,
        &["--format", "text", source.to_str().unwrap()],
        tmp.path(),
    );
    assert_exit(&missing_db, 1);
    assert!(
        String::from_utf8_lossy(&missing_db.stderr).contains("SQLite error logging is disabled")
    );

    let import = run(
        ERRORS_RS,
        &[
            "--format",
            "json",
            "--db",
            database.to_str().unwrap(),
            source.to_str().unwrap(),
        ],
        tmp.path(),
    );
    assert_exit(&import, 1);
    assert!(String::from_utf8_lossy(&import.stderr).contains("SQLite error logging is disabled"));

    let sqlite_without_source = run(ERRORS_RS, &["--format", "sqlite"], tmp.path());
    assert_exit(&sqlite_without_source, 1);
    assert!(
        String::from_utf8_lossy(&sqlite_without_source.stderr)
            .contains("SQLite error logging is disabled")
    );

    let sqlite_path = tmp.path().join("existing.sqlite3");
    let sqlite = run(ERRORS_RS, &[sqlite_path.to_str().unwrap()], tmp.path());
    assert_exit(&sqlite, 1);
    assert!(String::from_utf8_lossy(&sqlite.stderr).contains("SQLite error logging is disabled"));
}

#[cfg(feature = "sqlite-error-db")]
#[test]
fn errors_covers_sqlite_import_listing_and_empty_review() {
    let tmp = TempDir::new().unwrap();
    let source = tmp.path().join("build.log");
    std::fs::write(&source, "/tmp/index.rst:12:4: WARNING: bad title\n").unwrap();
    let database = tmp.path().join("errors.db");

    let import = run(
        ERRORS_RS,
        &[
            "--format",
            "text",
            "--db",
            database.to_str().unwrap(),
            &source.to_string_lossy(),
        ],
        tmp.path(),
    );
    assert_exit(&import, 0);
    assert!(String::from_utf8_lossy(&import.stdout).contains("Imported build"));

    let listing = run(ERRORS_RS, &[database.to_str().unwrap()], tmp.path());
    assert_exit(&listing, 0);
    assert!(String::from_utf8_lossy(&listing.stdout).contains("bad title"));

    let empty_review = run(
        ERRORS_RS,
        &[
            "--format",
            "sqlite",
            "--db",
            database.to_str().unwrap(),
            "--interactive",
        ],
        tmp.path(),
    );
    assert_exit(&empty_review, 0);
}
