use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use sphinxdocrs::application::SphinxApp;
use sphinxdocrs::outline::{
    OutlineFormat, OutlineKind, OutlineRequest, format_outline, generate_outline,
    write_outline_report,
};
#[cfg(all(feature = "lsp-source-analysis", unix))]
use sphinxdocrs::source_analysis::SourceLanguage;
use tempfile::tempdir;

fn build_sample_project(root: &Path) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let srcdir = root.join("docs");
    let outdir = root.join("_build/html");
    let doctreedir = root.join("_build/doctrees");
    let py_pkg = root.join("mypkg");
    let rust_src = root.join("rust_crate/src");
    let lean_proj = root.join("lean_proj");
    fs::create_dir_all(srcdir.join("nested")).unwrap();
    fs::create_dir_all(&py_pkg).unwrap();
    fs::create_dir_all(&rust_src).unwrap();
    fs::create_dir_all(lean_proj.join("src/Core")).unwrap();

    fs::write(
        srcdir.join("conf.py"),
        "project = 'OutlineDemo'\nroot_doc = 'index'\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("index.rst"),
        "Outline Demo\n============\n\n.. toctree::\n\n   guide\n   nested/details\n   outline_page\n\n.. toctree::\n   :hidden:\n\n   secret\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("guide.rst"),
        "User Guide\n==========\n\n.. automodule:: mypkg.core\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("nested/details.rst"),
        "Nested Details\n==============\n\nDetails body.\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("secret.rst"),
        "Hidden Page\n===========\n\nHidden body.\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("outline_page.rst"),
        "Project Graph\n=============\n\n.. outline:: all\n   :format: tree\n   :source: ..\n   :include-hidden:\n   :output: _generated/outline_report.txt\n\n.. sphinx-outline:: doctrees\n   :format: grep\n\n.. graph-outline:: lsp\n   :format: rst\n   :source: ../mypkg\n\n.. outline:: doctrees\n   :format: yaml\n",
    )
    .unwrap();

    fs::write(py_pkg.join("__init__.py"), "").unwrap();
    fs::write(
        py_pkg.join("core.py"),
        "class Engine(Base):\n    version = 1\n    def run(self, x: int) -> str:\n        return str(x)\n\ndef test_engine():\n    assert True\n",
    )
    .unwrap();

    fs::write(
        root.join("rust_crate/Cargo.toml"),
        "[package]\nname = \"demo_crate\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        rust_src.join("lib.rs"),
        "pub struct Runner {\n    pub id: u32,\n}\n\nimpl Runner {\n    pub fn execute(&self) -> bool {\n        true\n    }\n}\n",
    )
    .unwrap();

    fs::write(
        lean_proj.join("lakefile.toml"),
        "name = \"LeanDemo\"\ndefaultTargets = [\"Core\"]\n\n[[lean_lib]]\nname = \"Core\"\nsrcDir = \"src\"\nroots = [\"Core\"]\n",
    )
    .unwrap();
    fs::write(
        lean_proj.join("src/Core/Basic.lean"),
        "namespace Core\n/-- Add one -/\ndef addOne (n : Nat) : Nat := n + 1\nend Core\n",
    )
    .unwrap();

    let mut app = SphinxApp::new(
        srcdir.clone(),
        outdir,
        doctreedir.clone(),
        "html",
        HashMap::new(),
    )
    .unwrap();
    app.build().unwrap();

    // Add an orphan .doctree on disk to verify orphan detection.
    let orphan_tree = docutilsrs::parse_rst_for_sphinx(
        "Orphan Page\n===========\n",
        "orphan",
        docutilsrs::TitlePromotion::Preserve,
        false,
    );
    fs::write(doctreedir.join("orphan.doctree"), orphan_tree.to_bytes()).unwrap();

    (srcdir, doctreedir, root.to_path_buf())
}

#[test]
fn outline_dumps_doctrees_autodoc_lsp_in_tree_grep_json_markdown_rst_and_directive() {
    let tmp = tempdir().unwrap();
    let (srcdir, doctreedir, repo_root) = build_sample_project(tmp.path());

    // 1. Combined outline across doctrees, autodoc/apidoc (Python+Rust+Lean), and LSP tree.
    let report = generate_outline(&OutlineRequest {
        kind: OutlineKind::All,
        srcdir: Some(srcdir.clone()),
        doctreedir: Some(doctreedir.clone()),
        source_root: Some(repo_root.clone()),
        include_hidden: true,
        include_private: false,
        ..Default::default()
    })
    .unwrap();

    let dt = report.doctrees.as_ref().unwrap();
    assert_eq!(dt.root_doc, "index");
    assert!(dt.total_doctree_files >= 5);
    assert!(dt.orphans.iter().any(|o| o.docname == "orphan"));
    let root_node = &dt.roots[0];
    assert_eq!(root_node.docname, "index");
    assert!(root_node.exists);
    assert!(root_node.doctree_path.ends_with("index.doctree"));
    assert!(root_node.children.iter().any(|c| c.docname == "guide"));
    assert!(
        root_node
            .children
            .iter()
            .any(|c| c.docname == "nested/details" && c.doctree_path.ends_with("nested/details.doctree"))
    );
    assert!(
        root_node
            .children
            .iter()
            .any(|c| c.docname == "secret" && c.hidden)
    );

    let ad = report.autodoc.as_ref().unwrap();
    assert!(
        ad.directives
            .iter()
            .any(|d| d.directive == "automodule" && d.target == "mypkg.core")
    );
    let tree_txt = format_outline(&report, OutlineFormat::Tree).unwrap();
    assert!(tree_txt.contains("=== Doctree Graph Outline"));
    assert!(tree_txt.contains("index.doctree"));
    assert!(tree_txt.contains("nested/details.doctree"));
    assert!(tree_txt.contains("Orphan doctrees:"));
    assert!(tree_txt.contains("=== Autodoc / Apidoc Source Graph Outline"));
    assert!(tree_txt.contains("[py:class] mypkg.core.Engine"));
    assert!(tree_txt.contains("[py:method] mypkg.core.Engine.run"));
    assert!(tree_txt.contains("[lean:lake_lib] Core"));
    assert!(tree_txt.contains("[rust:struct]"));
    assert!(tree_txt.contains("=== LSP Symbol Tree"));
    assert!(tree_txt.contains("[Class] Engine"));
    assert!(tree_txt.contains("[Method] run"));
    assert!(tree_txt.contains("[test]"));

    // 2. Grep / rg-style single-line output.
    let grep_txt = format_outline(&report, OutlineFormat::Grep).unwrap();
    assert!(grep_txt.lines().any(|l| {
        l.contains(".doctree:1:1:[doctree:built] nested/details")
    }));
    assert!(grep_txt.lines().any(|l| {
        l.contains("[autodoc:directive] .. automodule:: mypkg.core")
    }));
    assert!(grep_txt.lines().any(|l| {
        l.contains("[autodoc:py:method] mypkg.core.Engine.run")
    }));
    assert!(grep_txt.lines().any(|l| {
        l.contains("[lsp:Method] Engine.run")
    }));

    // 3. JSON, YAML, and Markdown reports written to disk.
    let json_path = tmp.path().join("reports/outline.json");
    write_outline_report(&report, OutlineFormat::Json, &json_path).unwrap();
    let parsed: Value = serde_json::from_str(&fs::read_to_string(&json_path).unwrap()).unwrap();
    assert!(parsed["doctrees"]["roots"][0]["doctree_path"].is_string());
    assert!(parsed["autodoc"]["roots"].is_array());
    assert!(parsed["lsp"]["files"].is_array());

    let yaml_path = tmp.path().join("reports/outline.yaml");
    write_outline_report(&report, OutlineFormat::Yaml, &yaml_path).unwrap();
    let yaml_txt = fs::read_to_string(&yaml_path).unwrap();
    let yaml_parsed: Value = serde_yaml::from_str(&yaml_txt).unwrap();
    assert!(yaml_parsed["doctrees"]["roots"][0]["doctree_path"].is_string());
    assert!(yaml_parsed["autodoc"]["roots"].is_array());
    assert!(yaml_parsed["lsp"]["files"].is_array());
    assert_eq!(
        OutlineFormat::from_str_lossy("yaml"),
        Some(OutlineFormat::Yaml)
    );
    assert_eq!(
        OutlineFormat::from_str_lossy("yml"),
        Some(OutlineFormat::Yaml)
    );
    assert_eq!(
        OutlineFormat::infer_from_path(Path::new("out.yml")),
        Some(OutlineFormat::Yaml)
    );

    let md_path = tmp.path().join("reports/outline.md");
    write_outline_report(&report, OutlineFormat::Markdown, &md_path).unwrap();
    let md_txt = fs::read_to_string(&md_path).unwrap();
    assert!(md_txt.contains("# Sphinx Graph Outline"));
    assert!(md_txt.contains("## Doctree Filenames"));
    assert!(md_txt.contains("## Autodoc / Apidoc Source Graph"));
    assert!(md_txt.contains("## LSP Symbol Tree"));

    // 4. Verify `.. outline::` / `.. sphinx-outline::` / `.. graph-outline::`
    //    expanded inside the Sphinx HTML build and wrote `:output:` on disk.
    let outline_html = fs::read_to_string(tmp.path().join("_build/html/outline_page.html")).unwrap();
    assert!(outline_html.contains("mypkg.core.Engine"));
    assert!(outline_html.contains("Doctree Graph Outline"));
    assert!(outline_html.contains("[doctree:"));
    assert!(outline_html.contains("LSP Symbol Tree"));
    assert!(outline_html.contains("highlight-yaml"));
    assert!(outline_html.contains("root_doc"));
    assert!(srcdir.join("_generated/outline_report.txt").is_file());
}

#[test]
fn cli_sphinx_outline_rs_dumps_stdout_grep_and_disk_reports() {
    let tmp = tempdir().unwrap();
    let (_srcdir, doctreedir, repo_root) = build_sample_project(tmp.path());
    let bin = env!("CARGO_BIN_EXE_sphinx-outline-rs");

    // 1. Doctrees in grep/rg format to stdout.
    let out_grep = Command::new(bin)
        .arg(&doctreedir)
        .args(["--kind", "doctrees", "--format", "rg", "--include-hidden"])
        .output()
        .unwrap();
    assert!(
        out_grep.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_grep.stderr)
    );
    let stdout_grep = String::from_utf8_lossy(&out_grep.stdout);
    assert!(stdout_grep.contains("index.doctree:1:1:[doctree:built] index"));
    assert!(stdout_grep.contains("secret.doctree:1:1:[doctree:built] secret"));

    // 2. Autodoc/apidoc + LSP written quietly to JSON on disk.
    let disk_json = tmp.path().join("cli_out/report.json");
    let out_disk = Command::new(bin)
        .arg(&repo_root)
        .args([
            "--kind",
            "autodoc",
            "--language",
            "python",
            "--max-depth",
            "2",
            "--filter",
            "Engine",
            "--quiet",
            "-o",
        ])
        .arg(&disk_json)
        .output()
        .unwrap();
    assert!(
        out_disk.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_disk.stderr)
    );
    assert!(out_disk.stdout.is_empty());
    let json: Value = serde_json::from_str(&fs::read_to_string(&disk_json).unwrap()).unwrap();
    assert_eq!(json["autodoc"]["roots"][0]["qualified_name"], "mypkg.core");
    assert_eq!(
        json["autodoc"]["roots"][0]["children"][0]["name"],
        "Engine"
    );

    // 3. LSP tree only in tree format, and YAML via --format yaml + inferred -o report.yaml.
    let out_lsp = Command::new(bin)
        .arg(repo_root.join("lean_proj"))
        .args(["--kind", "lsp", "--language", "lean"])
        .output()
        .unwrap();
    assert!(out_lsp.status.success());
    let lsp_txt = String::from_utf8_lossy(&out_lsp.stdout);
    assert!(lsp_txt.contains("=== LSP Symbol Tree"));
    assert!(lsp_txt.contains("[Function] addOne"));

    let out_yaml_stdout = Command::new(bin)
        .arg(&doctreedir)
        .args(["--kind", "doctrees", "--format", "yaml"])
        .output()
        .unwrap();
    assert!(out_yaml_stdout.status.success());
    let yaml_stdout: Value =
        serde_yaml::from_str(&String::from_utf8_lossy(&out_yaml_stdout.stdout)).unwrap();
    assert_eq!(yaml_stdout["doctrees"]["root_doc"], "index");

    let disk_yaml = tmp.path().join("cli_out/report.yml");
    let out_yaml_disk = Command::new(bin)
        .arg(repo_root.join("lean_proj"))
        .args(["--kind", "lsp", "--language", "lean", "--quiet", "-o"])
        .arg(&disk_yaml)
        .output()
        .unwrap();
    assert!(out_yaml_disk.status.success());
    assert!(out_yaml_disk.stdout.is_empty());
    let yaml_disk: Value = serde_yaml::from_str(&fs::read_to_string(&disk_yaml).unwrap()).unwrap();
    assert_eq!(yaml_disk["lsp"]["files"][0]["symbols"][0]["name"], "Core");
}

#[test]
fn cli_sphinx_outline_rs_supports_sg_rg_grep_passthrough_and_diff_since_last_build() {
    let tmp = tempdir().unwrap();
    let (srcdir, doctreedir, _repo_root) = build_sample_project(tmp.path());
    let bin = env!("CARGO_BIN_EXE_sphinx-outline-rs");

    // 1. Passthrough `{sg, rg, grep}` subcommands on sphinx-outline-rs.
    let out_rg = Command::new(bin)
        .args(["rg", "--conf"])
        .arg(srcdir.join("conf.py"))
        .arg("Nested Details")
        .arg(&srcdir)
        .output()
        .unwrap();
    assert!(
        out_rg.status.success(),
        "rg stderr: {}",
        String::from_utf8_lossy(&out_rg.stderr)
    );
    assert!(String::from_utf8_lossy(&out_rg.stdout).contains("details.rst"));

    let out_sg = Command::new(bin)
        .args(["sg", "grep", "--conf"])
        .arg(srcdir.join("conf.py"))
        .arg("Nested Details")
        .arg(&srcdir)
        .output()
        .unwrap();
    assert!(
        out_sg.status.success(),
        "sg stderr: {}",
        String::from_utf8_lossy(&out_sg.stderr)
    );
    assert!(String::from_utf8_lossy(&out_sg.stdout).contains("details.rst"));

    let out_grep = Command::new(bin)
        .args(["grep", "--conf"])
        .arg(srcdir.join("conf.py"))
        .arg("Hidden Page")
        .arg(&srcdir)
        .output()
        .unwrap();
    assert!(out_grep.status.success());
    assert!(String::from_utf8_lossy(&out_grep.stdout).contains("secret.rst"));

    // 2. `--diff` and `diff` subcommand compare against environment.json / baseline after edits.
    // Save explicit baseline first (also works without explicit baseline via environment.json).
    let out_save_base = Command::new(bin)
        .arg(&srcdir)
        .args(["--doctreedir"])
        .arg(&doctreedir)
        .args(["--kind", "doctrees", "--save-baseline", "--quiet", "-o"])
        .arg(tmp.path().join("snapshot.txt"))
        .output()
        .unwrap();
    assert!(out_save_base.status.success());

    // Edit index.rst + add a new doc since the last build.
    fs::write(
        srcdir.join("new_page.rst"),
        "New Chapter\n===========\n\nAdded after build.\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("index.rst"),
        "Outline Demo\n============\n\n.. toctree::\n\n   guide\n   nested/details\n   outline_page\n   new_page\n",
    )
    .unwrap();

    // `sphinx-outline-rs diff` against environment.json (using `--doctreedir` without explicit baseline,
    // first remove .sphinxdocrs-outline.json to test environment.json path, then test saved baseline too!).
    let base_file = doctreedir.join(".sphinxdocrs-outline.json");
    assert!(base_file.is_file());
    let saved_copy = tmp.path().join("saved_outline.json");
    fs::copy(&base_file, &saved_copy).unwrap();
    fs::remove_file(&base_file).unwrap();

    let out_diff_env = Command::new(bin)
        .args(["diff"])
        .arg(&srcdir)
        .args(["--doctreedir"])
        .arg(&doctreedir)
        .args(["--kind", "doctrees", "--stat"])
        .output()
        .unwrap();
    assert!(
        out_diff_env.status.success(),
        "diff stderr: {}",
        String::from_utf8_lossy(&out_diff_env.stderr)
    );
    let diff_env_txt = String::from_utf8_lossy(&out_diff_env.stdout);
    assert!(diff_env_txt.contains("new_page"), "diff:\n{diff_env_txt}");
    assert!(diff_env_txt.contains("index.rst"), "diff:\n{diff_env_txt}");

    // `--diff --baseline <saved_copy>` across all sections.
    let out_diff_base = Command::new(bin)
        .arg(&srcdir)
        .args(["--doctreedir"])
        .arg(&doctreedir)
        .args(["--kind", "doctrees", "--diff", "--baseline"])
        .arg(&saved_copy)
        .output()
        .unwrap();
    assert!(out_diff_base.status.success());
    let diff_base_txt = String::from_utf8_lossy(&out_diff_base.stdout);
    assert!(diff_base_txt.contains("+"), "diff:\n{diff_base_txt}");
    assert!(diff_base_txt.contains("new_page"), "diff:\n{diff_base_txt}");

    // 3. Additional CLI edge cases for sphinx-outline-rs:
    //    `diff --help`, `diff --bad`, `--diff` with identical baseline ("No outline changes"),
    //    `--diff -q -o <file>`, `--save-baseline` without `--baseline`, invalid `--lsp-sandbox-env`,
    //    missing baseline error, and `--output "/"` write error.
    assert!(
        Command::new(bin)
            .args(["diff", "--help"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !Command::new(bin)
            .args(["diff", "--bad-flag"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !Command::new(bin)
            .args(["--lsp-sandbox-env", "NO_EQUALS"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let no_build_dir = tmp.path().join("no_build");
    fs::create_dir_all(&no_build_dir).unwrap();
    assert!(
        !Command::new(bin)
            .args(["diff"])
            .arg(&no_build_dir)
            .output()
            .unwrap()
            .status
            .success()
    );

    // Save current baseline and immediately diff against it -> zero changes!
    assert!(
        Command::new(bin)
            .arg(&srcdir)
            .args(["--doctreedir"])
            .arg(&doctreedir)
            .args(["--kind", "doctrees", "--save-baseline", "--quiet", "-o"])
            .arg(tmp.path().join("cur.txt"))
            .output()
            .unwrap()
            .status
            .success()
    );
    let diff_out_file = tmp.path().join("diff_dir/out.diff");
    let diff_clean = Command::new(bin)
        .arg(&srcdir)
        .args(["--doctreedir"])
        .arg(&doctreedir)
        .args(["--kind", "doctrees", "--diff", "--save-baseline", "--quiet", "-o"])
        .arg(&diff_out_file)
        .output()
        .unwrap();
    assert!(diff_clean.status.success());
    assert!(diff_clean.stdout.is_empty());
    assert!(diff_out_file.is_file());

    // Error writing `--output /`
    assert!(
        !Command::new(bin)
            .arg(&srcdir)
            .args(["--kind", "doctrees", "-o", "/"])
            .output()
            .unwrap()
            .status
            .success()
    );

    // 4. Invocation with `srcdir` only (default kind/format), with `doctreedir` as TARGET,
    //    and `diff --stat` when there are zero patch changes (prints "No outline changes").
    assert!(
        Command::new(bin)
            .arg(&srcdir)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        Command::new(bin)
            .arg(&doctreedir)
            .args(["--kind", "doctrees"])
            .output()
            .unwrap()
            .status
            .success()
    );
    // Build a clean project to test `diff --stat` when there are zero changes.
    let clean_src = tmp.path().join("clean_src");
    let clean_out = tmp.path().join("clean_out");
    let clean_dt = tmp.path().join("clean_dt");
    fs::create_dir_all(&clean_src).unwrap();
    fs::write(clean_src.join("conf.py"), "project = 'Clean'\n").unwrap();
    fs::write(clean_src.join("index.rst"), "Clean\n=====\n").unwrap();
    let mut clean_app = SphinxApp::new(
        &clean_src,
        &clean_out,
        &clean_dt,
        "html",
        HashMap::new(),
    )
    .unwrap();
    clean_app.build().unwrap();
    let no_change_diff = Command::new(bin)
        .args(["diff"])
        .arg(&clean_src)
        .args(["--doctreedir"])
        .arg(&clean_dt)
        .args(["--kind", "doctrees", "--stat"])
        .output()
        .unwrap();
    assert!(no_change_diff.status.success());
    let no_change_txt = String::from_utf8_lossy(&no_change_diff.stdout);
    assert!(no_change_txt.contains("No outline changes"), "{no_change_txt}");

    // Additional CLI branches:
    // - 0-arg `sphinx-outline-rs` in current directory
    // - unbuilt dir with `index.rst` but NO `conf.py`
    // - `diff` with edited body text (outdated_sources non-empty, patch empty -> rendered non-empty)
    //   plus relative `-o diff_rel.txt` (empty parent) and `--quiet` without `-o`
    assert!(Command::new(bin).current_dir(&clean_src).output().unwrap().status.success());
    let no_conf_src = tmp.path().join("no_conf_src");
    fs::create_dir_all(&no_conf_src).unwrap();
    fs::write(no_conf_src.join("index.rst"), "Only Index\n==========\n").unwrap();
    assert!(
        Command::new(bin)
            .arg(&no_conf_src)
            .args(["--kind", "doctrees", "--quiet"])
            .output()
            .unwrap()
            .status
            .success()
    );
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(clean_src.join("index.rst"), "Clean\n=====\n\nEdited body.\n").unwrap();
    let outdated_only = Command::new(bin)
        .current_dir(tmp.path())
        .args(["diff"])
        .arg(&clean_src)
        .args(["--doctreedir"])
        .arg(&clean_dt)
        .args(["--kind", "doctrees", "-o", "diff_rel.txt"])
        .output()
        .unwrap();
    assert!(outdated_only.status.success());
    assert!(String::from_utf8_lossy(&outdated_only.stdout).contains("Outdated source file(s)"));
    assert!(tmp.path().join("diff_rel.txt").is_file());

    // Hit all 4 remaining `sphinx_outline.rs` CLI branches:
    // - explicit `--doctreedir` alongside doctreedir TARGET (`248`)
    // - explicit `--srcdir` + `--source` alongside srcdir TARGET (`251`, `255`)
    // - `diff --quiet` without `-o` (`333`)
    assert!(
        Command::new(bin)
            .arg(&clean_dt)
            .args(["--doctreedir"])
            .arg(&clean_dt)
            .args(["--kind", "doctrees"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        Command::new(bin)
            .arg(&clean_src)
            .args(["--srcdir"])
            .arg(&clean_src)
            .args(["--source-root"])
            .arg(&clean_src)
            .args(["--kind", "doctrees"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        Command::new(bin)
            .args(["diff"])
            .arg(&clean_src)
            .args(["--doctreedir"])
            .arg(&clean_dt)
            .args(["--kind", "doctrees", "--quiet"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn outline_covers_doctree_cycles_orphans_private_ast_and_directive_edges() {
    use sphinxdocrs::outline::{
        OutlineError, OutlineFormat, OutlineKind, OutlineRequest, default_baseline_path,
        diff_outline_since_last_build, format_outline, generate_outline, write_outline_report,
    };
    use sphinxdocrs::source_analysis::SourceLanguage;

    // Enum parsing & error display coverage.
    assert_eq!(OutlineKind::from_str_lossy("unknown"), None);
    assert_eq!(OutlineFormat::from_str_lossy("unknown"), None);
    assert_eq!(
        OutlineFormat::infer_from_path(Path::new("a.yaml")),
        Some(OutlineFormat::Yaml)
    );
    assert_eq!(
        OutlineFormat::infer_from_path(Path::new("a.md")),
        Some(OutlineFormat::Markdown)
    );
    assert_eq!(
        OutlineFormat::infer_from_path(Path::new("a.rst")),
        Some(OutlineFormat::Rst)
    );
    assert_eq!(
        OutlineFormat::infer_from_path(Path::new("a.rg")),
        Some(OutlineFormat::Grep)
    );
    assert_eq!(OutlineFormat::infer_from_path(Path::new("a.txt")), None);
    assert!(
        OutlineError::Io {
            path: "p".into(),
            message: "m".into()
        }
        .to_string()
        .contains("p: m")
    );
    assert_eq!(OutlineError::Message("msg".into()).to_string(), "msg");

    let tmp = tempdir().unwrap();

    // 1. Unbuilt srcdir with :hidden: toctree, missing entry, cycle (a -> b -> a), orphan, no doctreedir.
    let unbuilt = tmp.path().join("unbuilt");
    fs::create_dir_all(&unbuilt).unwrap();
    fs::write(unbuilt.join("conf.py"), "project = 'Unbuilt'\n").unwrap();
    fs::write(
        unbuilt.join("index.rst"),
        "Root\n====\n\n.. toctree::\n\n   a\n   missing_doc\n\n.. toctree::\n   :hidden:\n\n   hidden_doc\n",
    )
    .unwrap();
    fs::write(
        unbuilt.join("a.rst"),
        "Page A\n======\n\n.. toctree::\n\n   b\n",
    )
    .unwrap();
    fs::write(
        unbuilt.join("b.rst"),
        "Page B\n======\n\n.. toctree::\n\n   a\n",
    )
    .unwrap();
    fs::write(unbuilt.join("hidden_doc.rst"), "Hidden\n======\n").unwrap();
    fs::write(unbuilt.join("orphan_doc.rst"), "Orphan\n======\n").unwrap();

    let baseline_default = default_baseline_path(&OutlineRequest {
        srcdir: Some(unbuilt.clone()),
        ..Default::default()
    });
    assert!(baseline_default.ends_with(".sphinxdocrs-outline.json"));

    let unbuilt_report = generate_outline(&OutlineRequest {
        kind: OutlineKind::Doctrees,
        srcdir: Some(unbuilt.clone()),
        include_hidden: true,
        max_depth: Some(3),
        ..Default::default()
    })
    .unwrap();
    let tree_txt = format_outline(&unbuilt_report, OutlineFormat::Tree).unwrap();
    assert!(tree_txt.contains("cycle"), "tree_txt:\n{tree_txt}");
    assert!(tree_txt.contains("missing"), "tree_txt:\n{tree_txt}");
    assert!(tree_txt.contains("orphan_doc"));
    let grep_txt = format_outline(&unbuilt_report, OutlineFormat::Grep).unwrap();
    assert!(grep_txt.contains("[doctree:cycle]"), "grep_txt:\n{grep_txt}");
    assert!(grep_txt.contains("[doctree:missing]"), "grep_txt:\n{grep_txt}");
    let md_txt = format_outline(&unbuilt_report, OutlineFormat::Markdown).unwrap();
    assert!(md_txt.contains("Doctree"));
    let rst_txt = format_outline(&unbuilt_report, OutlineFormat::Rst).unwrap();
    assert!(rst_txt.contains("Doctree"), "rst_txt:\n{rst_txt}");

    // Filter matching orphan + filter matching nothing (empty roots/orphans).
    let filtered = generate_outline(&OutlineRequest {
        kind: OutlineKind::Doctrees,
        srcdir: Some(unbuilt.clone()),
        filter: Some("orphan".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(filtered.doctrees.as_ref().unwrap().orphans.len(), 1);
    let empty_dt = generate_outline(&OutlineRequest {
        kind: OutlineKind::All,
        srcdir: Some(unbuilt.clone()),
        source_root: Some(tmp.path().join("nonexistent_dir")),
        filter: Some("ZZZ_NO_MATCH_ZZZ".into()),
        ..Default::default()
    })
    .unwrap();
    for fmt in [
        OutlineFormat::Tree,
        OutlineFormat::Markdown,
        OutlineFormat::Rst,
        OutlineFormat::Grep,
    ] {
        let _ = format_outline(&empty_dt, fmt).unwrap();
    }

    // Missing root_doc fallback in finalize_doctree_outline.
    let no_root = tmp.path().join("no_root");
    fs::create_dir_all(&no_root).unwrap();
    fs::write(
        no_root.join("conf.py"),
        "project = 'NoRoot'\nroot_doc = 'missing_root'\n",
    )
    .unwrap();
    fs::write(no_root.join("chapter.rst"), "Chapter\n=======\n").unwrap();
    let no_root_report = generate_outline(&OutlineRequest {
        kind: OutlineKind::Doctrees,
        srcdir: Some(no_root),
        include_hidden: true,
        ..Default::default()
    })
    .unwrap();
    assert!(!no_root_report.doctrees.unwrap().roots.is_empty());

    // 2. Single-file source_root (.py, .rs, .lean) + complex directory with .hidden, _private,
    //    async def, nested classes, __dunder__, long >125-char docstring, root Cargo.toml & lakefile.lean.
    let poly = tmp.path().join("poly");
    fs::create_dir_all(poly.join(".hidden_dir")).unwrap();
    fs::create_dir_all(poly.join("pkg/_private")).unwrap();
    fs::create_dir_all(poly.join("src/sub")).unwrap();
    fs::write(poly.join(".hidden_dir/ignored.py"), "def nope(): pass\n").unwrap();
    fs::write(poly.join("pkg/__init__.py"), "").unwrap();
    fs::write(poly.join("pkg/_private/secret.py"), "def hidden_fn(): pass\n").unwrap();
    let long_doc = "x ".repeat(75);
    let mod_py = poly.join("pkg/mod.py");
    fs::write(
        &mod_py,
        format!(
            "class _Hidden:\n    pass\n\nclass Outer:\n    \"\"\"{long_doc}\"\"\"\n    class Inner:\n        pass\n    class _PrivInner:\n        pass\n    def __dunder__(self):\n        self._priv_attr = 1\n        self.pub_attr = 2\n    def _priv_method(self):\n        pass\n\nasync def fetch_async(x: int) -> int:\n    return x\n\ndef _priv_top():\n    pass\n"
        ),
    )
    .unwrap();
    fs::write(poly.join("Cargo.toml"), "[package]\nname = \"poly\"\nversion = \"0.1.0\"\n").unwrap();
    let main_rs = poly.join("src/main.rs");
    fs::write(&main_rs, "pub fn entry() {}\n").unwrap();
    fs::write(poly.join("src/sub/mod.rs"), "pub struct SubMod;\nimpl SubMod { pub fn m(&self) {} }\nfn priv_helper() {}\n").unwrap();
    fs::write(poly.join("lakefile.lean"), "import Lake\nopen Lake DSL\npackage poly\n").unwrap();
    let lean_file = poly.join("Poly.lean");
    fs::write(&lean_file, "theorem poly_thm : True := trivial\n").unwrap();

    // Single-file probes.
    for (file, lang) in [
        (&mod_py, SourceLanguage::Python),
        (&main_rs, SourceLanguage::Rust),
        (&lean_file, SourceLanguage::Lean),
    ] {
        let single = generate_outline(&OutlineRequest {
            kind: OutlineKind::All,
            source_root: Some(file.clone()),
            language: Some(lang),
            include_private: false,
            max_depth: Some(2),
            ..Default::default()
        })
        .unwrap();
        let _ = format_outline(&single, OutlineFormat::Markdown).unwrap();
        let _ = format_outline(&single, OutlineFormat::Rst).unwrap();
    }

    // Full poly workspace with include_private: false then true, plus max_depth: Some(0) and filter.
    for include_private in [false, true] {
        let rep = generate_outline(&OutlineRequest {
            kind: OutlineKind::All,
            source_root: Some(poly.clone()),
            include_private,
            max_depth: Some(1),
            filter: Some("Outer".into()),
            ..Default::default()
        })
        .unwrap();
        assert!(rep.autodoc.is_some());
        assert!(rep.lsp.is_some());
    }
    let zero_depth = generate_outline(&OutlineRequest {
        kind: OutlineKind::Lsp,
        source_root: Some(poly.clone()),
        max_depth: Some(0),
        filter: Some("entry".into()),
        ..Default::default()
    })
    .unwrap();
    assert!(zero_depth.lsp.is_some());

    // Invalid JSON baseline error in diff_outline_since_last_build + missing env/baseline error.
    let bad_base = tmp.path().join("bad_base.json");
    fs::write(&bad_base, "{not json").unwrap();
    assert!(
        diff_outline_since_last_build(
            &OutlineRequest {
                srcdir: Some(unbuilt.clone()),
                ..Default::default()
            },
            OutlineFormat::Tree,
            Some(&bad_base),
        )
        .is_err()
    );

    // write_outline_report without trailing newline (e.g. Grep empty report -> ends_with check).
    let out_txt = tmp.path().join("empty.txt");
    write_outline_report(&empty_dt, OutlineFormat::Tree, &out_txt).unwrap();
    assert!(out_txt.is_file());

    // 3. Directives inside Sphinx build: cover remaining expand_outline_directives branches
    //    (empty arg, :kind:, :doctrees:, :language: auto/rust/lean, :depth:, :filter:,
    //     :include-hidden:, :include-private:, :unknown:, absolute :output:, prose "outline::",
    //     and unknown :kind:/:format:/:language: errors).
    let dir_src = tmp.path().join("dir_src");
    fs::create_dir_all(dir_src.join("src")).unwrap();
    fs::write(dir_src.join("conf.py"), "project = 'DirOutline'\n").unwrap();
    fs::write(dir_src.join("Cargo.toml"), "[package]\nname = \"d\"\nversion = \"0.1.0\"\n").unwrap();
    fs::write(dir_src.join("src/lib.rs"), "pub fn dir_fn() {}\n").unwrap();
    fs::write(dir_src.join("Mod.lean"), "def leanFn : Nat := 1\n").unwrap();
    fs::write(
        dir_src.join("prose.rst"),
        "Prose\n=====\n\nJust talking about outline:: in text.\n",
    )
    .unwrap();
    let abs_out = tmp.path().join("abs_directive_outline.yaml");
    let dt_dir = tmp.path().join("dir_dt");
    fs::create_dir_all(&dt_dir).unwrap();
    fs::write(
        dir_src.join("index.rst"),
        format!(
            "DirOutline\n==========\n\n.. toctree::\n\n   prose\n\n.. outline::\n   :kind: autodoc\n   :source: .\n   :doctrees: {}\n   :language: auto\n   :depth: 2\n   :filter: dir_fn\n   :include-hidden:\n   :include-private:\n   :unknown-opt: ignored\n   :output: {}\n\n.. outline:: lsp\n               :language: rust\n   :maxdepth: 2\n   :hidden:\n\n.. outline:: lsp\n   :language: lean\n   :private:\n",
            dt_dir.display(),
            abs_out.display(),
        ),
    )
    .unwrap();
    let mut app = SphinxApp::new(
        &dir_src,
        tmp.path().join("dir_out"),
        &dt_dir,
        "html",
        HashMap::new(),
    )
    .unwrap();
    app.build().unwrap();
    assert!(abs_out.is_file());

    // Error paths in expand_outline_directives: unknown :kind:, :format:, :language:.
    for bad_rst in [
        ".. outline:: nope\n",
        ".. outline:: all\n   :format: nope\n",
        ".. outline:: lsp\n   :language: nope\n",
    ] {
        let bad_src = tmp.path().join("bad_outline_src");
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

    // 4. Final outline.rs & expand_outline_directives branches:
    //    - `default_baseline_path` without doctreedir (with srcdir, and with neither)
    //    - Python `top_module.py` (pkg_prefix empty), `pkg/.hidden/`, `pkg/_build/`, `pkg/target/`,
    //      `__mangled` private method, and >125-char wordless token docstring
    //    - Subprojects: `lake_sub/lakefile.toml` (`[[lean_lib]]` + out-of-src `.lean` + extra `.lean`),
    //      `rust_sub/Cargo.toml` + `src/sub/leaf.rs`
    //    - `filter` matching `doctree_path` (".doctree"), `qualified_name`, and `file`
    //    - `OutlineFormat::Markdown` & `Rst` with >1 doctree root + orphans
    //    - `.. outline::` with empty arg + no `:kind:`/`:format:` + `:language: python` + no trailing newline
    assert!(
        default_baseline_path(&OutlineRequest {
            srcdir: Some(unbuilt.clone()),
            ..Default::default()
        })
        .starts_with(&unbuilt)
    );
    assert!(
        default_baseline_path(&OutlineRequest {
            source_root: Some(tmp.path().to_path_buf()),
            ..Default::default()
        })
        .starts_with(tmp.path())
    );

    let sub_ws = tmp.path().join("sub_ws");
    fs::create_dir_all(sub_ws.join("pkg/.hidden")).unwrap();
    fs::create_dir_all(sub_ws.join("pkg/_build")).unwrap();
    fs::create_dir_all(sub_ws.join("pkg/target")).unwrap();
    fs::create_dir_all(sub_ws.join("lake_sub/Lib")).unwrap();
    fs::create_dir_all(sub_ws.join("lake_sub/extra")).unwrap();
    fs::create_dir_all(sub_ws.join("rust_sub/src/sub")).unwrap();

    fs::write(sub_ws.join("pkg/__init__.py"), "").unwrap();
    fs::write(sub_ws.join("pkg/.hidden/x.py"), "def x(): pass\n").unwrap();
    fs::write(sub_ws.join("pkg/_build/y.py"), "def y(): pass\n").unwrap();
    fs::write(sub_ws.join("pkg/target/z.py"), "def z(): pass\n").unwrap();
    let long_word = "W".repeat(130);
    let long_params = (0..25).map(|i| format!("param_{i}")).collect::<Vec<_>>().join(", ");
    fs::write(
        sub_ws.join("top_module.py"),
        format!(
            "class M:\n    def __mangled(self):\n        pass\n\ndef long_single_token({long_word}):\n    pass\n\ndef multi_word_fn({long_params}):\n    pass\n"
        ),
    )
    .unwrap();
    fs::write(
        sub_ws.join("lake_sub/lakefile.toml"),
        "name = \"lake_sub\"\n\n[[lean_lib]]\nname = \"Lib\"\nsrcDir = \"Lib\"\nroots = [\"Main\"]\n",
    )
    .unwrap();
    fs::write(sub_ws.join("lake_sub/Lib/Main.lean"), "def mainVal : Nat := 1\n").unwrap();
    fs::write(sub_ws.join("lake_sub/Lib/Other.lean"), "def otherVal : Nat := 2\n").unwrap();
    fs::write(sub_ws.join("lake_sub/extra/Out.lean"), "def outVal : Nat := 3\n").unwrap();
    fs::write(
        sub_ws.join("rust_sub/Cargo.toml"),
        "[package]\nname = \"rust_sub\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(sub_ws.join("rust_sub/src/sub/leaf.rs"), "pub fn leaf_fn() {}\n").unwrap();

    let sub_rep = generate_outline(&OutlineRequest {
        kind: OutlineKind::All,
        source_root: Some(sub_ws.clone()),
        filter: Some("top_module.py".into()),
        ..Default::default()
    })
    .unwrap();
    assert!(sub_rep.autodoc.is_some());

    let sub_unfiltered = generate_outline(&OutlineRequest {
        kind: OutlineKind::All,
        source_root: Some(sub_ws.clone()),
        ..Default::default()
    })
    .unwrap();
    assert!(!sub_unfiltered.autodoc.as_ref().unwrap().roots.is_empty());
    let sub_tree_txt = format_outline(&sub_unfiltered, OutlineFormat::Tree).unwrap();
    assert!(sub_tree_txt.contains("..."));

    // Filter matching doctree_path (".doctree") and title.
    let dt_by_path = generate_outline(&OutlineRequest {
        kind: OutlineKind::Doctrees,
        srcdir: Some(unbuilt.clone()),
        filter: Some(".doctree".into()),
        ..Default::default()
    })
    .unwrap();
    assert!(!dt_by_path.doctrees.unwrap().roots.is_empty());

    // Multi-root doctrees + orphans in Markdown and Rst formats.
    let multi_root = tmp.path().join("multi_root");
    fs::create_dir_all(&multi_root).unwrap();
    fs::write(
        multi_root.join("conf.py"),
        "project = 'Multi'\nroot_doc = 'missing'\n",
    )
    .unwrap();
    fs::write(
        multi_root.join("r1.rst"),
        "R1\n==\n\n.. toctree::\n\n   c1\n",
    )
    .unwrap();
    fs::write(multi_root.join("r2.rst"), "R2\n==\n").unwrap();
    fs::write(multi_root.join("c1.rst"), "C1\n==\n").unwrap();
    let multi_rep = generate_outline(&OutlineRequest {
        kind: OutlineKind::Doctrees,
        srcdir: Some(multi_root),
        ..Default::default()
    })
    .unwrap();
    let _ = format_outline(&multi_rep, OutlineFormat::Markdown).unwrap();
    let _ = format_outline(&multi_rep, OutlineFormat::Rst).unwrap();

    // `.. outline::` in subdir with empty arg, no :kind:/:format:, :language: python,
    // :source: resolving via srcdir fallback, and no trailing newline.
    let rel_src = tmp.path().join("rel_outline_src");
    fs::create_dir_all(rel_src.join("sub")).unwrap();
    fs::create_dir_all(rel_src.join("py_only")).unwrap();
    fs::write(rel_src.join("conf.py"), "project = 'RelOut'\n").unwrap();
    fs::write(rel_src.join("py_only/a.py"), "def a_fn(): pass\n").unwrap();
    fs::write(
        rel_src.join("index.rst"),
        "Top\n===\n\n.. toctree::\n\n   sub/page\n",
    )
    .unwrap();
    fs::write(
        rel_src.join("sub/page.rst"),
        "Sub\n===\n\n.. outline::\n   :source: py_only\n   :language: python",
    )
    .unwrap();
    let mut rel_app = SphinxApp::new(
        &rel_src,
        tmp.path().join("rel_out"),
        tmp.path().join("rel_dt"),
        "html",
        HashMap::new(),
    )
    .unwrap();
    rel_app.build().unwrap();

    // Live `BuildEnvironment` `.. outline:: lsp` fallback from `note_source_snapshot`:
    let live_src = tmp.path().join("live_snap_src");
    let live_dt = tmp.path().join("live_snap_dt");
    let live_empty_ws = tmp.path().join("live_empty_ws");
    fs::create_dir_all(&live_src).unwrap();
    fs::create_dir_all(&live_dt).unwrap();
    fs::create_dir_all(&live_empty_ws).unwrap();
    fs::write(live_src.join("conf.py"), "project = 'LiveSnap'\n").unwrap();
    let mut live_env = sphinxdocrs::environment::BuildEnvironment::new(
        sphinxdocrs::config::SphinxConfig::new_defaults(),
        sphinxdocrs::environment::EnvProject::new(&live_src, &[(".rst", "restructuredtext")]),
        &live_src,
        &live_dt,
    );
    let live_decl = sphinxdocrs::source_analysis::SourceDeclaration::new(
        SourceLanguage::Rust,
        "live-rust",
        "demo::live_fn",
        "::",
        sphinxdocrs::source_analysis::DeclarationKind::Function,
        Some("pub fn live_fn()".to_string()),
        None,
        "Live docs",
        sphinxdocrs::source_analysis::Visibility::Public,
        sphinxdocrs::source_analysis::SourceSpan::new(
            "src/lib.rs",
            sphinxdocrs::source_analysis::SourcePosition { byte: 0, line: 1, column: 1 },
            Some(sphinxdocrs::source_analysis::SourcePosition { byte: 8, line: 1, column: 9 }),
        ),
    );
    let live_snap = sphinxdocrs::source_analysis::AnalysisSnapshot::new(
        SourceLanguage::Rust,
        "live-rust",
        "1.0.0",
        &live_empty_ws,
        "fp2",
        vec![live_decl],
        vec![],
    );
    live_env.note_source_snapshot("index", live_snap).unwrap();
    let live_rep = sphinxdocrs::outline::generate_outline_with_env(
        &OutlineRequest {
            kind: OutlineKind::Lsp,
            srcdir: Some(live_src),
            doctreedir: Some(live_dt),
            source_root: Some(live_empty_ws),
            ..Default::default()
        },
        Some(&live_env),
    )
    .unwrap();
    assert_eq!(live_rep.lsp.unwrap().backend, "persisted-snapshot");
}

#[test]
fn cli_sphinx_outline_rs_searches_searchtools_index_and_optional_docindex() {
    let tmp = tempdir().unwrap();
    let srcdir = tmp.path().join("docs");
    let outdir = srcdir.join("_build/html");
    let doctreedir = srcdir.join("_build/doctrees");
    fs::create_dir_all(&srcdir).unwrap();

    #[cfg(feature = "docindex-search")]
    let conf_py = "project = 'OutlineSearch'\nextensions = ['sphinxdocrs::extensions::docindex']\n";
    #[cfg(not(feature = "docindex-search"))]
    let conf_py = "project = 'OutlineSearch'\n";
    fs::write(srcdir.join("conf.py"), conf_py).unwrap();
    fs::write(
        srcdir.join("index.rst"),
        "Outline Search\n==============\n\n.. toctree::\n\n   api\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("api.rst"),
        "API Reference\n=============\n\n.. py:function:: compute_outline(depth)\n\n   Computes an outline cleanly.\n",
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_sphinx-outline-rs");

    // 1. Before HTML build: `search` succeeds gracefully and notes no searchindex exists.
    let unbuilt = Command::new(bin)
        .args(["search", "compute_outline"])
        .arg(&srcdir)
        .output()
        .unwrap();
    assert!(unbuilt.status.success());
    let unbuilt_txt = String::from_utf8_lossy(&unbuilt.stdout);
    assert!(unbuilt_txt.contains("<none>"), "{unbuilt_txt}");

    // 2. Build HTML (`searchindex.js` + optional `_static/docindex.json`).
    SphinxApp::new(&srcdir, &outdir, &doctreedir, "html", HashMap::new())
        .unwrap()
        .build()
        .unwrap();

    // 3. `sphinx-outline-rs search` across tree, grep, json, yaml, markdown, rst formats.
    for (fmt, needle) in [
        ("tree", "=== Sphinx Searchtools Index"),
        ("grep", "[searchindex:object]"),
        ("json", "\"searchtools_hits\""),
        ("yaml", "searchtools_hits:"),
        ("markdown", "## Sphinx Searchtools Index"),
        ("rst", "Sphinx Index Search\n-------------------"),
    ] {
        let out = Command::new(bin)
            .args(["search", "compute_outline"])
            .arg(&srcdir)
            .args(["--doctreedir"])
            .arg(&doctreedir)
            .args(["--format", fmt])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "fmt={fmt} stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let txt = String::from_utf8_lossy(&out.stdout);
        assert!(txt.contains(needle), "fmt={fmt} stdout:\n{txt}");
    }

    // 4. `sphinx-outline-rs --search ... -q -o <file>` + `sphinx-outline-rs searchindex` passthrough.
    let saved_search = tmp.path().join("search_out.json");
    let quiet_out = Command::new(bin)
        .arg(&srcdir)
        .args([
            "--doctreedir",
            &doctreedir.to_string_lossy(),
            "--search",
            "compute_outline",
            "--quiet",
            "-o",
        ])
        .arg(&saved_search)
        .output()
        .unwrap();
    assert!(quiet_out.status.success());
    assert!(quiet_out.stdout.is_empty());
    let json: Value = serde_json::from_str(&fs::read_to_string(&saved_search).unwrap()).unwrap();
    assert!(!json["searchtools_hits"].as_array().unwrap().is_empty());

    let passthrough = Command::new(bin)
        .args([
            "searchindex",
            "--srcdir",
            &srcdir.to_string_lossy(),
            "--doctreedir",
            &doctreedir.to_string_lossy(),
            "compute_outline",
        ])
        .output()
        .unwrap();
    assert!(passthrough.status.success());
    assert!(String::from_utf8_lossy(&passthrough.stdout).contains("searchindex:object"));

    #[cfg(feature = "docindex-search")]
    {
        for fmt in ["tree", "grep", "json", "markdown"] {
            let doc_out = Command::new(bin)
                .args(["search", "outline", "--docindex", "--format", fmt])
                .arg(&srcdir)
                .args(["--doctreedir"])
                .arg(&doctreedir)
                .output()
                .unwrap();
            assert!(
                doc_out.status.success(),
                "docindex fmt={fmt} stderr: {}",
                String::from_utf8_lossy(&doc_out.stderr)
            );
            let txt = String::from_utf8_lossy(&doc_out.stdout);
            assert!(txt.contains("docindex"), "fmt={fmt} stdout:\n{txt}");
        }

        let doc_pass = Command::new(bin)
            .args([
                "docindex",
                "--srcdir",
                &srcdir.to_string_lossy(),
                "--doctreedir",
                &doctreedir.to_string_lossy(),
                "outline",
            ])
            .output()
            .unwrap();
        assert!(doc_pass.status.success());
        assert!(String::from_utf8_lossy(&doc_pass.stdout).contains("[docindex:"));
    }
}

#[test]
fn cli_sphinx_outline_rs_sandbox_is_on_by_default_and_configurable() {
    use sphinxdocrs::outline::default_lsp_sandbox_mode;
    use sphinxdocrs::source_docs::SourceSandboxMode;

    let tmp = tempdir().unwrap();
    let ws = tmp.path().join("ws");
    fs::create_dir_all(&ws).unwrap();
    fs::write(ws.join("Demo.lean"), "def demo_val : Nat := 1\n").unwrap();
    let fake_lsp = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
    let bin = env!("CARGO_BIN_EXE_sphinx-outline-rs");

    #[cfg(all(feature = "source-sandbox", any(target_os = "linux", target_os = "macos")))]
    {
        if !sphinxdocrs::source_docs::config::sandboxing_disabled_by_env() {
            assert_eq!(default_lsp_sandbox_mode(), SourceSandboxMode::ProtectedLsp);
        }

        // Default `sphinx-outline-rs --lsp-server ...` (no --lsp-sandbox flag!) runs sandboxed via MXC.
        let default_sb = Command::new(bin)
            .arg(&ws)
            .args([
                "--kind",
                "lsp",
                "--language",
                "lean",
                "--lsp-server",
                "python3",
                "--lsp-arg",
                &fake_lsp.to_string_lossy(),
                "--lsp-arg",
                "lean-progress",
                "--lsp-read-only-root",
                &fake_lsp.parent().unwrap().to_string_lossy(),
                "--lsp-read-only-root",
                "/usr",
                "--lsp-sandbox-env",
                "PATH=/usr/local/bin:/usr/bin:/bin",
                "--lsp-sandbox-env",
                "LANG=C",
            ])
            .output()
            .unwrap();
        assert!(
            default_sb.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&default_sb.stderr)
        );
        let out_txt = String::from_utf8_lossy(&default_sb.stdout);
        assert!(out_txt.contains("demo_val") || out_txt.contains("add_zero"), "{out_txt}");

        // `--lsp-sandbox-engine ai-sandbox` also succeeds.
        let ai_sb = Command::new(bin)
            .arg(&ws)
            .args([
                "--kind",
                "lsp",
                "--language",
                "lean",
                "--lsp-sandbox-engine",
                "ai-sandbox",
                "--lsp-server",
                "python3",
                "--lsp-arg",
                &fake_lsp.to_string_lossy(),
                "--lsp-arg",
                "lean-progress",
                "--lsp-read-only-root",
                &fake_lsp.parent().unwrap().to_string_lossy(),
                "--lsp-read-only-root",
                "/usr",
                "--lsp-sandbox-env",
                "PATH=/usr/local/bin:/usr/bin:/bin",
            ])
            .output()
            .unwrap();
        assert!(
            ai_sb.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&ai_sb.stderr)
        );
    }

    #[cfg(not(all(feature = "source-sandbox", any(target_os = "linux", target_os = "macos"))))]
    {
        assert_eq!(default_lsp_sandbox_mode(), SourceSandboxMode::Off);
        let err_out = Command::new(bin)
            .arg(&ws)
            .args([
                "--kind",
                "lsp",
                "--language",
                "lean",
                "--lsp-sandbox",
                "protected-lsp",
                "--lsp-server",
                "python3",
                "--lsp-arg",
                &fake_lsp.to_string_lossy(),
            ])
            .output()
            .unwrap();
        assert!(!err_out.status.success());
    }

    // `--no-sandbox` disables sandboxing for both LSP and `rg` passthrough.
    let no_sb_rg = Command::new(bin)
        .args(["rg", "--no-sandbox", "demo_val"])
        .arg(&ws)
        .output()
        .unwrap();
    assert!(no_sb_rg.status.success());
    assert!(String::from_utf8_lossy(&no_sb_rg.stdout).contains("Demo.lean"));
}

#[cfg(all(feature = "lsp-source-analysis", unix))]
#[test]
fn outline_supports_live_lsp_server_trees_and_persisted_snapshot_fallback() {
    let tmp = tempdir().unwrap();
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(&workspace).unwrap();
    fs::write(workspace.join("Demo.lean"), "def add_zero : Nat := 0\n").unwrap();
    let fake_lsp = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");

    let report = generate_outline(&OutlineRequest {
        kind: OutlineKind::Lsp,
        source_root: Some(workspace.clone()),
        language: Some(SourceLanguage::Lean),
        lsp_server: Some(vec![
            "python3".into(),
            fake_lsp.to_string_lossy().into_owned(),
            "lean-progress".into(),
        ]),
        lsp_sandbox: sphinxdocrs::source_docs::SourceSandboxMode::TrustedLocal,
        ..Default::default()
    })
    .unwrap();

    let lsp = report.lsp.as_ref().unwrap();
    assert_eq!(lsp.backend, "lsp");
    assert_eq!(lsp.files.len(), 1);
    assert_eq!(lsp.files[0].symbols[0].name, "Demo");
    assert_eq!(lsp.files[0].symbols[0].children[0].name, "add_zero");
    assert!(
        lsp.files[0]
            .server_identity
            .as_deref()
            .is_some_and(|s| s.starts_with("reported-"))
    );

    // Persisted `source_snapshots` fallback in `generate_outline` + `diff_outline_since_last_build`:
    let snap_src = tmp.path().join("snap_src");
    let snap_dt = tmp.path().join("snap_dt");
    let empty_root = tmp.path().join("empty_ws");
    fs::create_dir_all(&snap_src).unwrap();
    fs::create_dir_all(&snap_dt).unwrap();
    fs::create_dir_all(&empty_root).unwrap();
    fs::write(snap_src.join("conf.py"), "project = 'Snap'\n").unwrap();
    fs::write(snap_src.join("index.rst"), "Snap\n====\n").unwrap();

    let mut snap_env = sphinxdocrs::environment::BuildEnvironment::new(
        sphinxdocrs::config::SphinxConfig::new_defaults(),
        sphinxdocrs::environment::EnvProject::new(&snap_src, &[(".rst", "restructuredtext")]),
        &snap_src,
        &snap_dt,
    );
    let decl = sphinxdocrs::source_analysis::SourceDeclaration::new(
        SourceLanguage::Rust,
        "persisted-rust-test",
        "demo::saved_fn",
        "::",
        sphinxdocrs::source_analysis::DeclarationKind::Function,
        Some("pub fn saved_fn()".to_string()),
        None,
        "Saved docs",
        sphinxdocrs::source_analysis::Visibility::Public,
        sphinxdocrs::source_analysis::SourceSpan::new(
            "src/lib.rs",
            sphinxdocrs::source_analysis::SourcePosition { byte: 0, line: 1, column: 1 },
            Some(sphinxdocrs::source_analysis::SourcePosition { byte: 9, line: 1, column: 10 }),
        ),
    );
    let snap = sphinxdocrs::source_analysis::AnalysisSnapshot::new(
        SourceLanguage::Rust,
        "persisted-rust-test",
        "1.0.0",
        &empty_root,
        "fp1",
        vec![decl],
        vec![],
    );
    snap_env.note_source_snapshot("index", snap).unwrap();
    snap_env.save_persisted().unwrap();

    let fallback_rep = generate_outline(&OutlineRequest {
        kind: OutlineKind::Lsp,
        srcdir: Some(snap_src.clone()),
        doctreedir: Some(snap_dt.clone()),
        source_root: Some(empty_root.clone()),
        ..Default::default()
    })
    .unwrap();
    let fb_lsp = fallback_rep.lsp.as_ref().unwrap();
    assert_eq!(fb_lsp.backend, "persisted-snapshot");
    assert_eq!(fb_lsp.files[0].symbols[0].name, "saved_fn");

    let snap_diff = sphinxdocrs::outline::diff_outline_since_last_build(
        &OutlineRequest {
            kind: OutlineKind::All,
            srcdir: Some(snap_src),
            doctreedir: Some(snap_dt),
            source_root: Some(empty_root),
            ..Default::default()
        },
        OutlineFormat::Tree,
        None,
    )
    .unwrap();
    assert!(snap_diff.baseline_source.ends_with("environment.json"));
}
