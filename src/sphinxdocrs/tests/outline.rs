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
}
