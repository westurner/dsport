use std::collections::HashMap;
use std::fs;

use tempfile::tempdir;

use sphinxdocrs::application::SphinxApp;
use sphinxdocrs::domains::XrefResolution;

#[test]
fn lean_blueprint_extension_registers_std_labels_and_emits_incremental_site() {
    let dir = tempdir().unwrap();
    let srcdir = dir.path().join("src");
    let outdir = dir.path().join("out");
    let doctreedir = dir.path().join("doctrees");
    let json_dir = srcdir.join("blueprint_json");
    fs::create_dir_all(&srcdir).unwrap();
    fs::create_dir_all(&json_dir).unwrap();

    fs::write(
        srcdir.join("conf.py"),
        r#"
extensions = ["sphinxcontrib.lean_blueprint"]
lean_blueprint_json_dir = "blueprint_json"
lean_blueprint_content_tex = "content.tex"
"#,
    )
    .unwrap();
    fs::write(
        srcdir.join("content.tex"),
        "\\title{Test Blueprint}\n\\chapter{Core}\n\\inputleanmodule{Demo.Core}\n",
    )
    .unwrap();
    fs::write(
        json_dir.join("Core.json"),
        serde_json::json!({
            "nodes": [{
                "label": "thm:demo-add-zero",
                "kind": "theorem",
                "title": "Additive identity",
                "statement": "For all n, n + 0 = n.",
                "proof": "By rfl.",
                "leanok": true,
                "leandecls": ["Demo.Core.add_zero"],
                "module": "Demo.Core"
            }]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        srcdir.join("index.rst"),
        "Home\n====\n\nSee :ref:`thm:demo-add-zero`.\n",
    )
    .unwrap();

    let mut app =
        SphinxApp::new(srcdir, outdir.clone(), doctreedir, "html", HashMap::new()).unwrap();
    app.build().unwrap();

    // Blueprint label registered in std:label resolves from index.rst!
    let env = app.env.borrow();
    let resolutions = env.resolve_references("index");
    assert!(matches!(
        resolutions.as_slice(),
        [XrefResolution::Resolved { target, .. }]
            if target.docname == "blueprint/sect0001" && target.anchor == "thm:demo-add-zero"
    ));
    drop(env);

    // Generated blueprint HTML, graph, and lean_decls exist in outdir/blueprint.
    let sect_html = fs::read_to_string(outdir.join("blueprint/sect0001.html")).unwrap();
    assert!(sect_html.contains("Additive identity"));
    assert!(outdir.join("blueprint/dep_graph_document.html").is_file());
    assert_eq!(
        fs::read_to_string(outdir.join("blueprint/lean_decls")).unwrap(),
        "Demo.Core.add_zero\n"
    );
}

#[test]
fn lean_blueprint_extension_ignores_missing_or_empty_config_and_coexists_with_lean_domain() {
    let dir = tempdir().unwrap();
    let srcdir = dir.path().join("src");
    let outdir = dir.path().join("out");
    let doctreedir = dir.path().join("doctrees");
    fs::create_dir_all(&srcdir).unwrap();

    // No lean_blueprint_json_dir configured (and missing directory fallback).
    fs::write(
        srcdir.join("conf.py"),
        r#"
extensions = ["sphinxcontrib.lean_blueprint"]
lean_blueprint_json_dir = "does_not_exist"
"#,
    )
    .unwrap();
    fs::write(
        srcdir.join("Demo.lean"),
        "/-- Add zero -/\ntheorem Demo.add_zero (n : Nat) : n + 0 = n := rfl\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("api.rst"),
        ".. lean:module:: Demo\n\n   :source: Demo.lean\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("index.rst"),
        "Home\n====\n\nSee :lean:decl:`Demo.add_zero`.\n",
    )
    .unwrap();

    let mut app =
        SphinxApp::new(srcdir.clone(), outdir.clone(), doctreedir.clone(), "html", HashMap::new())
            .unwrap();
    app.build().unwrap();
    let env = app.env.borrow();
    let resolutions = env.resolve_references("index");
    assert!(matches!(
        resolutions.as_slice(),
        [XrefResolution::Resolved { target, .. }] if target.docname == "api"
    ));
    drop(env);

    // Also verify empty lean_blueprint_json_dir is a no-op.
    fs::write(
        srcdir.join("conf.py"),
        "extensions = [\"sphinxcontrib.lean_blueprint\"]\n",
    )
    .unwrap();
    let outdir2 = dir.path().join("out2");
    let doctreedir2 = dir.path().join("doctrees2");
    let mut app2 = SphinxApp::new(srcdir.clone(), outdir2, doctreedir2, "html", HashMap::new()).unwrap();
    app2.build().unwrap();

    // Verify absolute json_dir + docgen_sqlite + custom outdir + node without title fallback.
    let abs_json = dir.path().join("abs_json");
    fs::create_dir_all(&abs_json).unwrap();
    fs::write(
        abs_json.join("Abs.json"),
        serde_json::json!({
            "nodes": [{
                "label": "def:abs_node",
                "kind": "definition",
                "statement": "Absolute json node",
                "leanok": true
            }]
        })
        .to_string(),
    )
    .unwrap();
    let db_path = dir.path().join("docgen.db");
    fs::write(
        srcdir.join("conf.py"),
        format!(
            "extensions = [\"sphinxcontrib.lean_blueprint\"]\nlean_blueprint_json_dir = {:?}\nlean_blueprint_docgen_sqlite = {:?}\nlean_blueprint_outdir = \"custom_bp\"\nlean_blueprint_docname = \"custom_bp/sect0001\"\n",
            abs_json.to_string_lossy(),
            db_path.to_string_lossy()
        ),
    )
    .unwrap();
    let outdir3 = dir.path().join("out3");
    let doctreedir3 = dir.path().join("doctrees3");
    let mut app3 = SphinxApp::new(srcdir.clone(), outdir3.clone(), doctreedir3, "html", HashMap::new()).unwrap();
    app3.build().unwrap();
    assert!(outdir3.join("custom_bp/sect0001.html").is_file());

    // Verify blueprint `leandecls` resolve directly to LeanDomain HTML anchors when present,
    // and MyST `.md` pages resolve `{ref}` / `:lean:thm:` alongside RST.
    let myst_src = dir.path().join("myst_src");
    let myst_out = dir.path().join("myst_out");
    let myst_tree = dir.path().join("myst_tree");
    let myst_json = myst_src.join("bp_json");
    fs::create_dir_all(&myst_json).unwrap();
    fs::write(
        myst_src.join("conf.py"),
        r#"
extensions = ["sphinxcontrib.lean_blueprint"]
source_suffix = {".rst": "restructuredtext", ".md": "myst"}
lean_blueprint_json_dir = "bp_json"
"#,
    )
    .unwrap();
    fs::write(
        myst_src.join("Demo.lean"),
        "/-- Add zero -/\ntheorem Demo.add_zero (n : Nat) : n + 0 = n := rfl\n",
    )
    .unwrap();
    fs::write(
        myst_src.join("api.rst"),
        ".. lean:module:: Demo\n\n   :source: Demo.lean\n",
    )
    .unwrap();
    fs::write(
        myst_json.join("Demo.json"),
        serde_json::json!({
            "nodes": [{
                "label": "thm:demo-add-zero",
                "kind": "theorem",
                "title": "Add zero",
                "statement": "n + 0 = n",
                "proof": "rfl",
                "leanok": true,
                "leandecls": ["Demo.add_zero"],
                "module": "Demo"
            }]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        myst_src.join("index.rst"),
        "Home\n====\n\n.. toctree::\n\n   api\n   guide\n\nSee :ref:`thm:demo-add-zero`.\n",
    )
    .unwrap();
    fs::write(
        myst_src.join("guide.md"),
        "# MyST Guide\n\nSee {ref}`thm:demo-add-zero` and {lean:thm}`Demo.add_zero`.\n",
    )
    .unwrap();

    let mut app4 = SphinxApp::new(myst_src, myst_out.clone(), myst_tree, "html", HashMap::new()).unwrap();
    app4.build().unwrap();
    let bp_html = fs::read_to_string(myst_out.join("blueprint/sect0001.html")).unwrap();
    assert!(
        bp_html.contains("../api.html#lean-demo-add-zero"),
        "expected LeanDomain link in blueprint HTML:\n{bp_html}"
    );
}
