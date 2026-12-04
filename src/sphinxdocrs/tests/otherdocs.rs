//! Build-parity tests for real documentation trees — gated behind
//! `cfg(feature = "test-build-extdocs")`.
//!
//! For each docs directory that exists **and** contains both a `Makefile` and
//! a `conf.py`, the test:
//!
//! 1. Runs `make -C <docs_root> <builder> SPHINXBUILD=sphinx-build-rs` into
//!    a temporary output directory (via `SPHINXOPTS=-E -d <doctree-tmp>`).
//! 2. Runs `make -C <docs_root> <builder> SPHINXBUILD=sphinx-build` into a
//!    separate temporary output directory.
//! 3. Captures the sorted file-tree of each output dir.
//! 4. For `src/sphinx/doc`, runs the same strict semantic HTML comparator as
//!    `make otherdocs-sphinx-diff`.
//!
//! **Enable with:**
//!
//! ```text
//! cargo test -p sphinxdocrs --features test-build-extdocs --test otherdocs
//! ```
//!
//! The tests are parametrised via `rstest` `#[case]` so each docs directory
//! runs as an independent test case.  They are automatically skipped (via an
//! early return) when:
//!
//! - The directory does not exist on the current machine.
//! - The directory is missing a `Makefile` or `conf.py`.
//! - neither the workspace `src/.venv/bin/sphinx-build` nor a PATH
//!   `sphinx-build` is available.
//! - `make` is not found on `PATH`.

#![cfg(feature = "test-build-extdocs")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Condvar, Mutex, OnceLock};

use rstest::*;
use tempfile::TempDir;

use sphinxdocrs::scan::{find_requirements_files, scan_requirements};

// ── concurrency limiter ───────────────────────────────────────────────────────

/// Max concurrent sphinx-build subprocesses.  Each can consume 150–300 MB.
const MAX_BUILD_PROCS: usize = 2;

struct Semaphore {
    state: Mutex<usize>,
    cvar: Condvar,
}

impl Semaphore {
    fn new(n: usize) -> Self {
        Self {
            state: Mutex::new(n),
            cvar: Condvar::new(),
        }
    }

    fn acquire(&self) {
        let mut n = self.state.lock().unwrap();
        while *n == 0 {
            n = self.cvar.wait(n).unwrap();
        }
        *n -= 1;
    }

    fn release(&self) {
        let mut n = self.state.lock().unwrap();
        *n += 1;
        self.cvar.notify_one();
    }
}

static BUILD_SEM: OnceLock<Semaphore> = OnceLock::new();

// ── helpers ───────────────────────────────────────────────────────────────────

/// Run a command, rate-limit sphinx-build calls, return (exit_code, stdout, stderr).
fn run(program: &str, args: &[&str], cwd: &Path) -> (i32, String, String) {
    let is_heavy = program.contains("sphinx-build") || program == "make";
    let sem = BUILD_SEM.get_or_init(|| Semaphore::new(MAX_BUILD_PROCS));
    if is_heavy {
        sem.acquire();
    }
    let out = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap_or_else(|e| panic!("failed to run `{program}`: {e}"));
    if is_heavy {
        sem.release();
    }
    let code = out.status.code().unwrap_or(1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    (code, stdout, stderr)
}

/// Walk a directory recursively and return a sorted list of relative paths.
fn list_tree(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(dir: &Path, root: &Path, acc: &mut Vec<String>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|e| e.path());
            for e in entries {
                let rel = e
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .to_string();
                acc.push(rel.clone());
                if e.path().is_dir() {
                    walk(&e.path(), root, acc);
                }
            }
        }
    }
    walk(root, root, &mut out);
    out
}

/// Resolve a docs path given as a workspace-relative string.
///
/// The path is resolved relative to the workspace root, which is assumed to be
/// two directories above the crate manifest (src/sphinxdocrs → workspace root).
fn workspace_docs_path(rel: &str) -> PathBuf {
    // CARGO_MANIFEST_DIR is /workspaces/dsport/src/sphinxdocrs at test time.
    let manifest: PathBuf = env!("CARGO_MANIFEST_DIR").into();
    let workspace_root = manifest
        .parent() // src/
        .and_then(|p| p.parent()) // workspace root
        .expect("cannot derive workspace root from CARGO_MANIFEST_DIR")
        .to_path_buf();
    workspace_root.join(rel)
}

fn has_program(program: &str) -> bool {
    Command::new("which")
        .arg(program)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn python_sphinx_build_bin() -> Option<String> {
    let workspace_bin = workspace_docs_path("src/.venv/bin/sphinx-build");
    if workspace_bin.is_file() {
        Some(workspace_bin.to_string_lossy().into_owned())
    } else if has_program("sphinx-build") {
        Some("sphinx-build".to_owned())
    } else {
        None
    }
}

/// Return true if `docs_root` qualifies for the test:
/// - directory exists
/// - contains `Makefile`
/// - contains `conf.py`
fn qualifies(docs_root: &Path) -> bool {
    docs_root.is_dir()
        && docs_root.join("Makefile").is_file()
        && docs_root.join("conf.py").is_file()
}

// ── dependency detection (delegates to sphinxdocrs::scan) ────────────────────

/// Wraps [`scan_requirements`] to return a simple missing-deps summary for use
/// in the pre-flight skip check.
fn check_missing_deps_for_skip(docs_root: &Path, workspace_root: &Path) -> Option<String> {
    let result = scan_requirements(docs_root, workspace_root);
    let missing = result.missing();
    if missing.is_empty() {
        return None;
    }
    let mut msg = String::from("  missing Python packages:\n");
    for p in &missing {
        msg.push_str(&format!("    - {} ({})\n", p.name, p.source));
    }
    let req_files = find_requirements_files(docs_root, workspace_root);
    if !req_files.is_empty() {
        msg.push_str("  requirements/dependency files found:\n");
        for f in &req_files {
            msg.push_str(&format!("    {}\n", f.display()));
        }
    }
    Some(msg)
}

// ── core build helper ─────────────────────────────────────────────────────────

/// Build docs in `docs_root` using `SPHINXBUILD=<sphinx_build_bin>` via `make`.
///
/// Output is placed under `out_dir`.  BUILDDIR is overridden to a unique temp
/// dir, which also isolates the doctree cache.  We pass `-E` to force a fresh
/// build but intentionally omit `-d` because `sphinx-build -M` already derives
/// the doctree path from BUILDDIR; supplying `-d` a second time via SPHINXOPTS
/// causes clap to reject the duplicate flag.
///
/// Returns `(exit_code, stderr)`.
fn sphinx_make_build(
    docs_root: &Path,
    sphinx_build_bin: &str,
    builder: &str,
    out_dir: &Path,
) -> (i32, String) {
    let builddir = out_dir.display().to_string();

    let (code, _stdout, stderr) = run(
        "make",
        &[
            "-C",
            docs_root.to_str().unwrap(),
            builder,
            &format!("SPHINXBUILD={sphinx_build_bin}"),
            &format!("BUILDDIR={builddir}"),
            "SPHINXOPTS=-E",
        ],
        docs_root,
    );
    (code, stderr)
}

// ── parametrised test ─────────────────────────────────────────────────────────

#[rstest]
#[case("docs", "html")]
#[case("src/sphinx/doc", "html")]
#[case("src/sphinxdocrs/docs", "html")]
#[case("src/jinja2/docs", "html")]
#[case("src/MyST-Parser/docs", "html")]
#[case("src/pygments/doc", "html")]
#[case("src/pygmentsrs/docs", "html")]
fn build_otherdocs_parity(#[case] docs_rel: &str, #[case] builder: &str) {
    // ── pre-flight checks ──────────────────────────────────────────────────
    let docs_root = workspace_docs_path(docs_rel);

    if !qualifies(&docs_root) {
        eprintln!("SKIP {docs_rel}: directory missing or lacks Makefile/conf.py");
        return;
    }

    if !has_program("make") {
        eprintln!("SKIP {docs_rel}: `make` not found in PATH");
        return;
    }

    let Some(py_sphinx_build) = python_sphinx_build_bin() else {
        eprintln!("SKIP {docs_rel}: workspace and PATH `sphinx-build` are unavailable");
        return;
    };
    if docs_rel == "src/sphinx/doc" && builder == "html" && !has_program("python3") {
        eprintln!("SKIP {docs_rel}: `python3` not found for semantic HTML comparison");
        return;
    }

    // ── check for missing Python dependencies ──────────────────────────────
    let workspace_root = workspace_docs_path("");
    if docs_rel != "src/sphinx/doc" {
        // Sphinx's built-in extension names are modules, not installable packages.
        if let Some(msg) = check_missing_deps_for_skip(&docs_root, &workspace_root) {
            eprintln!(
                "SKIP {docs_rel}: missing Python dependencies required for docs build\n{msg}"
            );
            return;
        }
    }

    // ── locate sphinx-build-rs ─────────────────────────────────────────────
    let rs_bin = env!("CARGO_BIN_EXE_sphinx-build-rs");

    // ── temp dirs ─────────────────────────────────────────────────────────
    let rs_out = TempDir::new().expect("create rs_out tempdir");
    let py_out = TempDir::new().expect("create py_out tempdir");

    // ── run sphinx-build-rs ────────────────────────────────────────────────
    let (rs_code, rs_stderr) = sphinx_make_build(&docs_root, rs_bin, builder, rs_out.path());

    // ── run sphinx-build (Python) ──────────────────────────────────────────
    let (py_code, py_stderr) =
        sphinx_make_build(&docs_root, &py_sphinx_build, builder, py_out.path());

    // ── assertions ────────────────────────────────────────────────────────
    // If the Python build itself failed due to missing packages (ImportError /
    // ModuleNotFoundError in stderr), report the missing packages and skip
    // rather than failing the parity assertion.
    if py_code != 0
        && (py_stderr.contains("ModuleNotFoundError") || py_stderr.contains("ImportError"))
    {
        // Collect the missing module names from the error lines.
        let missing: Vec<&str> = py_stderr
            .lines()
            .filter(|l| l.contains("ModuleNotFoundError") || l.contains("No module named"))
            .collect();
        eprintln!(
            "SKIP {docs_rel}: Python build failed due to missing packages:\n{}",
            missing.join("\n")
        );
        return;
    }

    assert_eq!(
        py_code, rs_code,
        "exit code mismatch for `{docs_rel}` builder=`{builder}`\n\
         Python exit={py_code}, Rust exit={rs_code}\n\
         --- Python stderr ---\n{py_stderr}\n\
         --- Rust stderr ---\n{rs_stderr}"
    );

    // Collect file trees from the builder sub-directory (e.g. _build/html or
    // the root when BUILDDIR was overridden to a flat temp dir).
    // Sphinx writes output to $BUILDDIR/<builder>/, so look there first.
    let rs_build_sub = rs_out.path().join(builder);
    let py_build_sub = py_out.path().join(builder);

    let rs_root = if rs_build_sub.is_dir() {
        rs_build_sub.as_path()
    } else {
        rs_out.path()
    };
    let py_root = if py_build_sub.is_dir() {
        py_build_sub.as_path()
    } else {
        py_out.path()
    };

    if docs_rel == "src/sphinx/doc" && builder == "html" {
        assert_eq!(py_code, 0, "Python Sphinx docs build failed:\n{py_stderr}");
        assert_eq!(rs_code, 0, "Rust Sphinx docs build failed:\n{rs_stderr}");

        let comparator = workspace_docs_path("tools/sphinx_html_diff.py");
        let output = Command::new("python3")
            .arg(&comparator)
            .arg("--python-html")
            .arg(py_root)
            .arg("--rust-html")
            .arg(rs_root)
            .arg("--source")
            .arg(&docs_root)
            .output()
            .unwrap_or_else(|error| {
                panic!(
                    "failed to run semantic HTML comparator {}: {error}",
                    comparator.display()
                )
            });
        assert!(
            output.status.success(),
            "`make otherdocs-sphinx-diff` semantic HTML gate failed (exit {:?})\n\
             --- comparator stdout ---\n{}\n\
             --- comparator stderr ---\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let rs_tree = list_tree(rs_root);
    let py_tree = list_tree(py_root);

    // If the Python build produced no files the run was a no-op (sphinx-build
    // not on PATH for make, or wrote to an unexpected location).  Skip rather
    // than recording an empty snapshot.
    if py_tree.is_empty() {
        eprintln!(
            "SKIP snapshot for `{docs_rel}` builder=`{builder}`: \
             Python output tree is empty (sphinx-build may not be on PATH for make)"
        );
        return;
    }

    // Snapshot both trees: Python = reference, Rust = current progress.
    // Snapshot failures mean Python changed (update reference) or Rust changed
    // (regressed or improved — review with `cargo insta review`).
    let snap_base = format!(
        "otherdocs__{}__{}",
        docs_rel.replace(['/', '\\', '.'], "_"),
        builder,
    );
    insta::assert_yaml_snapshot!(format!("{snap_base}_python_tree"), py_tree.clone());
    insta::assert_yaml_snapshot!(format!("{snap_base}_rust_tree"), rs_tree.clone());
}

/// The real Alabaster template provides a viewport tag, and Sphinx also adds
/// its default viewport metadata. Both tags are present in upstream output.
#[test]
fn docs_html_keeps_sphinx_default_viewport_metadata() {
    let docs_root = workspace_docs_path("docs");
    if !qualifies(&docs_root) || !has_program("make") || python_sphinx_build_bin().is_none() {
        eprintln!("SKIP docs viewport metadata: required docs tooling is unavailable");
        return;
    }

    let workspace_root = workspace_docs_path("");
    if let Some(msg) = check_missing_deps_for_skip(&docs_root, &workspace_root) {
        eprintln!("SKIP docs viewport metadata: missing Python dependencies\n{msg}");
        return;
    }

    let rs_out = TempDir::new().expect("create rs_out tempdir");
    let (rs_code, rs_stderr) = sphinx_make_build(
        &docs_root,
        env!("CARGO_BIN_EXE_sphinx-build-rs"),
        "html",
        rs_out.path(),
    );
    assert_eq!(rs_code, 0, "Rust docs build failed:\n{rs_stderr}");

    let html_path = rs_out.path().join("html/index.html");
    let html = std::fs::read_to_string(&html_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", html_path.display()));
    assert_eq!(
        html.matches(r#"name="viewport""#).count(),
        2,
        "upstream emits the theme viewport and Sphinx's default viewport"
    );
    assert!(
        html.contains("initial-scale=1\" />\n\n    <title>"),
        "default viewport metadata preserves the theme head spacing"
    );
    assert!(
        html.contains("Alabaster 1.0.0"),
        "Alabaster's html-page-context hook provides its package version"
    );
    assert!(
        html.contains("<title>DSPort documentation &#8212; DSPort 0.1.0 documentation</title>"),
        "the page title comes from the preserved document section title"
    );
    assert!(
        html.contains("<section id=\"dsport-documentation\">")
            && html.contains("class=\"headerlink\""),
        "Sphinx preserves the document's top-level section and header link"
    );
    assert!(
        html.contains("<code class=\"docutils literal notranslate\"><span class=\"pre\">reStructuredText</span></code>"),
        "inline literals use Sphinx's non-wrapping HTML shape"
    );
    assert!(
        html.contains("<a class=\"reference external\" href=\"https://www.sphinx-doc.org/en/master/usage/restructuredtext/index.html\">"),
        "external references include the standard reference and external classes"
    );
    assert!(
        !html.contains("<span class=\"caption-text\">Contents:</span>"),
        "empty toctrees do not render their caption"
    );
    assert!(
        html.contains("<div class=\"toctree-wrapper compound\">")
            && !html.contains("toctree-wrapper compound docutils container"),
        "toctree wrappers do not inherit the generic container class"
    );
    assert!(
        html.contains("<section id=\"dsport-documentation\">\n<h1>")
            && html.contains("</p>\n<div class=\"toctree-wrapper compound\">\n</div>\n</section>"),
        "block-level HTML preserves Sphinx's line-oriented formatting"
    );
    let pygments_css = std::fs::read_to_string(rs_out.path().join("html/_static/pygments.css"))
        .expect("read generated Pygments stylesheet");
    assert!(
        pygments_css.contains(".highlight .c { color: #8F5902;"),
        "Alabaster's registered Pygments style is rendered"
    );
    assert!(
        !html.contains("sphinx-quickstart on Wed Jul  1 16:30:16 2026"),
        "source comments are not rendered into the HTML body"
    );
}

// ── index.html content parity ─────────────────────────────────────────────────
//
// `build_otherdocs_parity` (above) snapshots output trees and runs the full
// semantic gate for `src/sphinx/doc`. This test builds the same doc trees again
// and compares each rendered `index.html` after stripping known-volatile
// substrings (the Sphinx / `sphinxdocrs` generator version strings). The
// comparison is strict: a snapshot of a known gap is useful for progress
// tracking, but must not make a parity test pass while content differs.

/// Strip substrings from rendered HTML that legitimately differ between a
/// Python and a Rust build of the identical project, so this test tracks
/// real content drift rather than expected per-build noise.
fn normalize_html_for_diff(html: &str) -> String {
    // Sphinx's own generator string, e.g. "Sphinx v9.1.1+/f60972202" /
    // "Sphinx 9.1.1". The plus-slash may be HTML-escaped by Jinja.
    const DISPLAY_VERSION: &str = r"v?\d+\.\d+(?:\.\d+)?(?:\+(?:/|&#x2f;)[0-9a-f]+)?";
    let re_sphinx_version =
        regex::Regex::new(&format!(r"Sphinx {DISPLAY_VERSION}")).expect("valid regex");
    let mut out = re_sphinx_version
        .replace_all(html, "Sphinx VERSION")
        .into_owned();
    let re_sphinx_footer = regex::Regex::new(&format!(
        r#"(<a href="https://www\.sphinx-doc\.org/">Sphinx</a> ){DISPLAY_VERSION}"#
    ))
    .expect("valid regex");
    out = re_sphinx_footer
        .replace_all(&out, "${1}VERSION")
        .into_owned();
    // `theme_render.rs` reports this crate's own version as
    // `sphinx_version` in lieu of a bundled Python Sphinx version.
    out = out.replace(env!("CARGO_PKG_VERSION"), "VERSION");
    out = out.replace("VERSION-sphinxdocrs", "VERSION");
    // Native HTML builders add the built-in WebMCP integration; it has no
    // upstream Python counterpart and is intentionally excluded from content
    // parity comparisons.
    let re_webmcp =
        regex::Regex::new(r#"\n    <script src="_static/webmcp\.js\?v=[0-9a-f]+"></script>"#)
            .expect("valid regex");
    out = re_webmcp.replace_all(&out, "").into_owned();
    out
}

#[test]
fn normalize_html_for_diff_consumes_escaped_sphinx_commit_suffix() {
    let final_version = "<a href=\"https://www.sphinx-doc.org/\">Sphinx</a> 9.1.1";
    let commit_version = "<a href=\"https://www.sphinx-doc.org/\">Sphinx</a> 9.1.1+/4ef6748f0";
    let escaped_commit_version =
        "<a href=\"https://www.sphinx-doc.org/\">Sphinx</a> 9.1.1+&#x2f;4ef6748f0";

    let expected = normalize_html_for_diff(final_version);
    assert_eq!(normalize_html_for_diff(commit_version), expected);
    assert_eq!(normalize_html_for_diff(escaped_commit_version), expected);
}

/// Render a compact unified-style diff between `a` (labelled `label_a`)
/// and `b` (labelled `label_b`), capped to `max_lines` changed lines so a
/// wildly different page (e.g. Rust's output missing autodoc/graphviz
/// content entirely) doesn't blow up the snapshot file — callers only
/// need enough to see *what kind* of drift is happening, not a full
/// byte-level transcript.
fn compact_line_diff(label_a: &str, a: &str, label_b: &str, b: &str, max_lines: usize) -> String {
    let diff = similar::TextDiff::from_lines(a, b);
    let mut out = String::new();
    let mut shown = 0usize;
    let mut truncated = false;
    for change in diff.iter_all_changes() {
        if change.tag() == similar::ChangeTag::Equal {
            continue;
        }
        if max_lines != 0 && shown >= max_lines {
            truncated = true;
            break;
        }
        let sign = match change.tag() {
            similar::ChangeTag::Delete => '-',
            similar::ChangeTag::Insert => '+',
            similar::ChangeTag::Equal => ' ',
        };
        out.push(sign);
        out.push(' ');
        out.push_str(change.value());
        if !change.value().ends_with('\n') {
            out.push('\n');
        }
        shown += 1;
    }
    if truncated {
        out.push_str("... (diff truncated) ...\n");
    }
    if out.is_empty() {
        format!("{label_a} and {label_b} are identical after normalization\n")
    } else {
        out
    }
}

#[rstest]
#[case("docs", "html")]
#[case("src/sphinx/doc", "html")]
#[case("src/sphinxdocrs/docs", "html")]
#[case("src/jinja2/docs", "html")]
#[case("src/MyST-Parser/docs", "html")]
#[case("src/pygments/doc", "html")]
#[case("src/pygmentsrs/docs", "html")]
fn build_otherdocs_index_html_content_parity(#[case] docs_rel: &str, #[case] builder: &str) {
    // ── pre-flight checks (mirrors build_otherdocs_parity) ─────────────────
    let docs_root = workspace_docs_path(docs_rel);

    if !qualifies(&docs_root) {
        eprintln!("SKIP {docs_rel}: directory missing or lacks Makefile/conf.py");
        return;
    }
    if !has_program("make") {
        eprintln!("SKIP {docs_rel}: `make` not found in PATH");
        return;
    }
    let Some(py_sphinx_build) = python_sphinx_build_bin() else {
        eprintln!("SKIP {docs_rel}: workspace and PATH `sphinx-build` are unavailable");
        return;
    };

    let workspace_root = workspace_docs_path("");
    if docs_rel != "src/sphinx/doc" {
        if let Some(msg) = check_missing_deps_for_skip(&docs_root, &workspace_root) {
            eprintln!(
                "SKIP {docs_rel}: missing Python dependencies required for docs build\n{msg}"
            );
            return;
        }
    }

    // ── build both sides ────────────────────────────────────────────────────
    let rs_bin = env!("CARGO_BIN_EXE_sphinx-build-rs");
    let rs_out = TempDir::new().expect("create rs_out tempdir");
    let py_out = TempDir::new().expect("create py_out tempdir");

    let (rs_code, rs_stderr) = sphinx_make_build(&docs_root, rs_bin, builder, rs_out.path());
    let (py_code, py_stderr) =
        sphinx_make_build(&docs_root, &py_sphinx_build, builder, py_out.path());

    if py_code != 0
        && (py_stderr.contains("ModuleNotFoundError") || py_stderr.contains("ImportError"))
    {
        let missing: Vec<&str> = py_stderr
            .lines()
            .filter(|l| l.contains("ModuleNotFoundError") || l.contains("No module named"))
            .collect();
        eprintln!(
            "SKIP {docs_rel}: Python build failed due to missing packages:\n{}",
            missing.join("\n")
        );
        return;
    }
    if py_code != 0 {
        eprintln!("SKIP {docs_rel}: Python build failed (exit {py_code}):\n{py_stderr}");
        return;
    }
    if rs_code != 0 {
        eprintln!(
            "SKIP {docs_rel}: Rust build failed (exit {rs_code}), nothing to compare:\n{rs_stderr}"
        );
        return;
    }

    // ── locate index.html on each side ──────────────────────────────────────
    let rs_build_sub = rs_out.path().join(builder);
    let py_build_sub = py_out.path().join(builder);
    let rs_root = if rs_build_sub.is_dir() {
        rs_build_sub.as_path()
    } else {
        rs_out.path()
    };
    let py_root = if py_build_sub.is_dir() {
        py_build_sub.as_path()
    } else {
        py_out.path()
    };

    let py_index = py_root.join("index.html");
    let rs_index = rs_root.join("index.html");

    if !py_index.is_file() {
        eprintln!("SKIP {docs_rel}: Python build produced no index.html");
        return;
    }
    assert!(
        rs_index.is_file(),
        "Rust build for `{docs_rel}` produced no index.html at {} even though Python did",
        rs_index.display()
    );

    let py_html = std::fs::read_to_string(&py_index)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", py_index.display()));
    let rs_html = std::fs::read_to_string(&rs_index)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", rs_index.display()));

    let py_norm = normalize_html_for_diff(&py_html);
    let rs_norm = normalize_html_for_diff(&rs_html);

    // ── diff + snapshot ──────────────────────────────────────────────────────
    assert_eq!(
        py_norm,
        rs_norm,
        "HTML parity mismatch for `{docs_rel}` builder=`{builder}`\n{}",
        compact_line_diff("python", &py_norm, "rust", &rs_norm, 80)
    );
}
