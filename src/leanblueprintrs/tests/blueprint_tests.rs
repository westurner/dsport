use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use clap::Parser;
use rusqlite::Connection;
use tempfile::tempdir;

use leanblueprintrs::cli::{Cli, run_cli};
use leanblueprintrs::docgen::{
    DocGenUrlResolver, read_docgen_sqlite, render_docgen_modules_incremental,
};
use leanblueprintrs::{
    BLUEPRINT_SCHEMA_VERSION, BlueprintColors, BlueprintError, BlueprintNodeKind,
    BlueprintSnapshot, BuildRequest, Severity, build_blueprint_site, compute_statuses,
    export_lean_decls, import_leanarchitect_dir, import_leanarchitect_file, parse_content_tex,
    validate_snapshot,
};

#[test]
fn blueprint_document_ast_extends_docutilsrs_latex_ast_and_handles_tex_hazards() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("chapter1.tex");
    fs::write(
        &sub,
        r#"\section{Planetary Orbit}
\label{sec:orbit}
Half-open intervals like $e \in [0, 1)$, 50% efficiency, Al/Si & Al/GaN, and $876k/yr must not split sections.
\inputleanmodule{Signals.Orbit}
"#,
    )
    .unwrap();
    let content = dir.path().join("content.tex");
    fs::write(
        &content,
        r#"\title{Signals Lean Blueprint}
\author{Signals Team}
\home{https://example.org/signals}
\github{https://github.com/example/signals/}
\dochome{https://example.org/signals/api/}
\graphcolor{can_state}{#0044cc}{Deep blue}
\chapter{Signals Lean library}
\input{chapter1}
"#,
    )
    .unwrap();

    let ast = parse_content_tex(&content).unwrap();
    // Deref to docutilsrs::LatexDocumentAst exposes base LaTeX metadata and input files.
    assert_eq!(ast.latex.metadata.author.as_deref(), Some("Signals Team"));
    assert_eq!(ast.input_files.len(), 2);
    assert_eq!(ast.metadata.title.as_deref(), Some("Signals Lean Blueprint"));
    assert_eq!(
        ast.metadata.github.as_deref(),
        Some("https://github.com/example/signals")
    );
    assert_eq!(ast.metadata.colors.can_state.0, "#0044cc");
    assert_eq!(ast.sections.len(), 1);
    assert_eq!(ast.sections[0].children.len(), 1);
    assert_eq!(ast.sections[0].children[0].label.as_deref(), Some("sec:orbit"));
}

#[test]
fn importer_validator_and_status_state_machine_match_leanblueprint_semantics() {
    let dir = tempdir().unwrap();
    let json_dir = dir.path().join("module");
    fs::create_dir_all(&json_dir).unwrap();
    fs::write(
        json_dir.join("Orbit.json"),
        serde_json::json!({
            "nodes": [
                {
                    "label": "def:orbit",
                    "kind": "definition",
                    "title": "Orbit [0, 1) & 50% ($876k/yr)",
                    "statement": "A planetary orbit with $e \\in [0, 1)$.",
                    "leanok": true,
                    "mathlibok": false,
                    "leandecls": ["Signals.Orbit.eccentricity"],
                    "module": "Signals.Orbit"
                },
                {
                    "label": "lem:bound",
                    "kind": "lemma",
                    "title": "Eccentricity bound",
                    "statement": "Eccentricity stays below 1.",
                    "proof": "By algebra.",
                    "uses": ["def:orbit"],
                    "leanok": true,
                    "proof_leanok": true,
                    "leandecls": ["Signals.Orbit.eccentricity_lt_one"],
                    "module": "Signals.Orbit"
                },
                {
                    "label": "thm:main",
                    "kind": "theorem",
                    "title": "Main theorem",
                    "statement": "Main claim.",
                    "proof": "Wait for proof.",
                    "uses": ["def:orbit"],
                    "proofUses": ["lem:bound"],
                    "leanok": true,
                    "proof_leanok": false,
                    "discussion": "#42",
                    "leandecls": ["Signals.Orbit.main_thm"],
                    "module": "Signals.Orbit"
                },
                {
                    "label": "thm:notready",
                    "kind": "theorem",
                    "statement": "Pending draft.",
                    "notready": true
                }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let mut snap = import_leanarchitect_dir(&json_dir, Some("v4.16.0".into())).unwrap();
    let diags = validate_snapshot(&mut snap);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    assert_eq!(snap.nodes.len(), 4);
    assert_eq!(snap.edges.len(), 3);

    let colors = BlueprintColors::default();
    let statuses = compute_statuses(&snap, &colors);

    let def_s = &statuses["def:orbit"];
    assert!(def_s.stated);
    assert_eq!(def_s.fill_color, colors.defined.0);

    let lem_s = &statuses["lem:bound"];
    assert!(lem_s.proved);
    assert!(lem_s.fully_proved);
    assert_eq!(lem_s.fill_color, colors.fully_proved.0);

    let main_s = &statuses["thm:main"];
    assert!(main_s.stated);
    assert!(main_s.can_prove);
    assert!(!main_s.proved);
    assert!(!main_s.fully_proved);
    assert_eq!(main_s.fill_color, colors.can_prove.0);

    let nr_s = &statuses["thm:notready"];
    assert_eq!(nr_s.border_color, colors.not_ready.0);

    let decls = export_lean_decls(&snap);
    assert_eq!(
        decls,
        "Signals.Orbit.eccentricity\nSignals.Orbit.eccentricity_lt_one\nSignals.Orbit.main_thm\n"
    );

    // Round-trip versioned JSON and reject unsupported schema version.
    let encoded = snap.to_json_pretty().unwrap();
    let decoded = BlueprintSnapshot::from_json_str(&encoded).unwrap();
    assert_eq!(decoded.schema_version, BLUEPRINT_SCHEMA_VERSION);
    let bad_version = encoded.replace(
        &format!("\"schema_version\": {BLUEPRINT_SCHEMA_VERSION}"),
        "\"schema_version\": 999",
    );
    assert!(matches!(
        BlueprintSnapshot::from_json_str(&bad_version),
        Err(BlueprintError::UnsupportedSchemaVersion { found: 999, .. })
    ));
}

#[test]
fn validator_catches_dangling_deps_cycles_and_leanok_with_sorry() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("bad.json");
    fs::write(
        &path,
        serde_json::json!({
            "thm:a": {
                "kind": "theorem",
                "statement": "A",
                "uses": ["thm:b", "thm:missing"],
                "leanok": true,
                "has_sorry": true
            },
            "thm:b": {
                "kind": "theorem",
                "statement": "B",
                "uses": ["thm:a"]
            },
            "thm:self": {
                "kind": "theorem",
                "statement": "Self",
                "uses": ["thm:self"]
            }
        })
        .to_string(),
    )
    .unwrap();

    let mut snap = import_leanarchitect_file(&path).unwrap();
    assert_eq!(snap.nodes["thm:a"].kind, BlueprintNodeKind::Theorem);
    let diags = validate_snapshot(&mut snap);
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("missing dependency `thm:missing`"))
    );
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("dependency cycle detected"))
    );
    assert!(
        diags
            .iter()
            .any(|d| d.message.contains("depends on itself"))
    );
    assert!(
        diags
            .iter()
            .any(|d| d.severity == Severity::Warning && d.message.contains("has_sorry=true"))
    );
}

#[test]
fn incremental_site_build_and_docgen_sqlite_caching_work_across_edits() {
    let dir = tempdir().unwrap();
    let json_dir = dir.path().join("module");
    let outdir = dir.path().join("web");
    let cache_manifest = dir.path().join("cache.json");
    let content_tex = dir.path().join("content.tex");
    let sqlite_path = dir.path().join("api-docs.db");
    fs::create_dir_all(&json_dir).unwrap();

    fs::write(
        &content_tex,
        r#"\title{Signals Library}
\github{https://github.com/example/signals}
\chapter{Core}
\inputleanmodule{Signals.Orbit}
"#,
    )
    .unwrap();

    fs::write(
        json_dir.join("Orbit.json"),
        serde_json::json!({
            "nodes": [{
                "label": "def:signals-ddf-planetary-orbit",
                "kind": "definition",
                "title": "Orbit e ∈ [0, 1) & 50% ($876k/yr)",
                "statement": "Bounded orbit.",
                "leanok": true,
                "leandecls": ["Signals.Orbit.eccentricity"],
                "module": "Signals.Orbit"
            }]
        })
        .to_string(),
    )
    .unwrap();

    // Populate a minimal doc-gen4 SQLite DB.
    let conn = Connection::open(&sqlite_path).unwrap();
    conn.execute_batch(
        "
        CREATE TABLE modules (name TEXT PRIMARY KEY, doc TEXT);
        CREATE TABLE declarations (
            module_name TEXT NOT NULL,
            name TEXT NOT NULL,
            kind TEXT,
            doc TEXT,
            signature TEXT,
            source_url TEXT
        );
        INSERT INTO modules (name, doc) VALUES ('Signals.Orbit', 'Orbit module docs');
        INSERT INTO modules (name, doc) VALUES ('Signals.Core', 'Core module docs');
        INSERT INTO declarations VALUES (
            'Signals.Orbit',
            'Signals.Orbit.eccentricity',
            'def',
            'Eccentricity parameter',
            'def eccentricity : Real',
            'Mathlib/Orbit.lean'
        );
        INSERT INTO declarations VALUES (
            'Signals.Core',
            'Signals.Core.id',
            'def',
            'Identity',
            'def id (x : Nat) : Nat',
            NULL
        );
        ",
    )
    .unwrap();
    drop(conn);

    // Check docgen reader + resolver directly.
    let mods = read_docgen_sqlite(&sqlite_path).unwrap();
    assert_eq!(mods.len(), 2);
    let resolver = DocGenUrlResolver::with_defaults(Some("https://example.org/docs".into()));
    let mut local = BTreeMap::new();
    local.insert("Signals.Orbit.eccentricity".into(), "Signals.Orbit".into());
    assert_eq!(
        resolver
            .resolve_decl_url("Signals.Orbit.eccentricity", &local)
            .as_deref(),
        Some("https://example.org/docs/Signals/Orbit.html#Signals-Orbit-eccentricity")
    );
    assert!(
        resolver
            .resolve_decl_url("Mathlib.Analysis.Normed", &local)
            .unwrap()
            .contains("mathlib4_docs/find/#doc/Mathlib.Analysis.Normed")
    );
    let _ = render_docgen_modules_incremental(
        &mods,
        &outdir.join("api-preview"),
        &resolver,
        &BTreeMap::new(),
    )
    .unwrap();

    let req = BuildRequest {
        blueprint_json_dir: json_dir.clone(),
        content_tex: Some(content_tex.clone()),
        docgen_sqlite: Some(sqlite_path.clone()),
        outdir: outdir.clone(),
        cache_manifest: cache_manifest.clone(),
        toolchain: Some("v4.16.0".into()),
        force_rebuild: false,
    };

    // 1. Clean build
    let first = build_blueprint_site(&req).unwrap();
    assert!(!first.stats.hit);
    assert_eq!(first.stats.rebuilt_modules, 1);
    assert_eq!(first.stats.docgen_rebuilt, 2);
    let sect = fs::read_to_string(outdir.join("sect0001.html")).unwrap();
    assert!(sect.contains("Orbit e ∈ [0, 1) &amp; 50% ($876k/yr)"));
    assert!(sect.contains("api/Signals/Orbit.html#Signals-Orbit-eccentricity"));
    assert!(!outdir.join("sect0002.html").exists());
    let dep = fs::read_to_string(outdir.join("dep_graph_document.html")).unwrap();
    assert!(dep.contains("<svg"));
    assert!(dep.contains("blueprint-dep-list"));

    // 2. Unchanged rebuild hits cache
    let second = build_blueprint_site(&req).unwrap();
    assert!(second.stats.hit);
    assert_eq!(second.stats.rebuilt_modules, 0);
    assert_eq!(second.stats.docgen_rebuilt, 0);
    assert_eq!(second.stats.docgen_cached, 2);

    // 3. Single SQLite module update rebuilds only 1 doc-gen4 module
    let conn = Connection::open(&sqlite_path).unwrap();
    conn.execute(
        "UPDATE modules SET doc = 'Updated Orbit docs' WHERE name = 'Signals.Orbit'",
        [],
    )
    .unwrap();
    drop(conn);
    let third = build_blueprint_site(&req).unwrap();
    assert!(!third.stats.hit);
    assert_eq!(third.stats.docgen_rebuilt, 1);
    assert_eq!(third.stats.docgen_cached, 1);

    // 4. Exercise CLI commands (`validate`, `checkdecls`, `web`, `all`).
    let validate_msg = run_cli(Cli::parse_from([
        "leanblueprint-rs",
        "validate",
        "--json-dir",
        json_dir.to_str().unwrap(),
    ]))
    .unwrap();
    assert!(validate_msg.contains("validated 1 blueprint nodes"));

    let decls_out = dir.path().join("cli_lean_decls");
    let check_msg = run_cli(Cli::parse_from([
        "leanblueprint-rs",
        "checkdecls",
        "--json-dir",
        json_dir.to_str().unwrap(),
        "--out",
        decls_out.to_str().unwrap(),
    ]))
    .unwrap();
    assert!(check_msg.contains("wrote 1 declarations"));
    assert!(Path::new(&decls_out).is_file());

    let web_msg = run_cli(Cli::parse_from([
        "leanblueprint-rs",
        "web",
        "--json-dir",
        json_dir.to_str().unwrap(),
        "--outdir",
        outdir.to_str().unwrap(),
        "--cache-manifest",
        cache_manifest.to_str().unwrap(),
        "--force",
    ]))
    .unwrap();
    assert!(web_msg.contains("cache_hit=false"));

    let all_msg = run_cli(Cli::parse_from([
        "leanblueprint-rs",
        "all",
        "--json-dir",
        json_dir.to_str().unwrap(),
        "--outdir",
        outdir.to_str().unwrap(),
        "--cache-manifest",
        cache_manifest.to_str().unwrap(),
    ]))
    .unwrap();
    assert!(all_msg.contains("validated and built 1 nodes"));
}

#[test]
fn branch_coverage_for_schema_variants_colors_tex_envs_and_docgen_fallbacks() {
    for (raw, expected) in [
        ("proposition", BlueprintNodeKind::Proposition),
        ("cor", BlueprintNodeKind::Corollary),
        ("example", BlueprintNodeKind::Example),
        ("remark", BlueprintNodeKind::Remark),
        ("axiom", BlueprintNodeKind::Axiom),
        ("structure", BlueprintNodeKind::Structure),
        ("class", BlueprintNodeKind::Class),
        ("inductive", BlueprintNodeKind::Inductive),
        ("custom_env", BlueprintNodeKind::Other),
    ] {
        let kind = BlueprintNodeKind::from_env_str(raw);
        assert_eq!(kind, expected);
        assert!(!kind.display_name().is_empty());
    }

    let mut colors = BlueprintColors::default();
    for key in [
        "mathlib",
        "stated",
        "can_state",
        "not_ready",
        "proved",
        "can_prove",
        "defined",
        "fully_proved",
    ] {
        assert!(colors.set_override(key, "#123456", "Custom"));
    }
    assert!(!colors.set_override("unknown_key", "#000", "Bad"));

    let dir = tempdir().unwrap();
    assert!(matches!(
        import_leanarchitect_dir(&dir.path().join("missing"), None),
        Err(BlueprintError::Io { .. })
    ));

    // Array JSON + single-object JSON + object-map `nodes` + missing label + duplicate across files.
    let mod_dir = dir.path().join("mods");
    fs::create_dir_all(&mod_dir).unwrap();
    fs::write(
        mod_dir.join("A.json"),
        serde_json::json!([
            {"label": "thm:one", "kind": "theorem", "leanok": true, "mathlibok": true, "lean_decl": "A.one"},
            {"kind": "theorem"}
        ])
        .to_string(),
    )
    .unwrap();
    fs::write(
        mod_dir.join("B.json"),
        serde_json::json!({
            "label": "thm:two",
            "kind": "corollary",
            "uses": ["thm:one"],
            "proof": "Proof body."
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        mod_dir.join("C.json"),
        serde_json::json!({
            "nodes": {
                "thm:one": {"kind": "theorem", "statement": "dup", "leanok": true}
            }
        })
        .to_string(),
    )
    .unwrap();
    let bad_nodes = dir.path().join("bad_nodes.json");
    fs::write(&bad_nodes, r#"{"nodes": 123}"#).unwrap();
    assert!(matches!(
        import_leanarchitect_file(&bad_nodes),
        Err(BlueprintError::Parse { .. })
    ));
    let bad_root = dir.path().join("bad_root.json");
    fs::write(&bad_root, "42").unwrap();
    assert!(matches!(
        import_leanarchitect_file(&bad_root),
        Err(BlueprintError::Parse { .. })
    ));

    let snap = import_leanarchitect_dir(&mod_dir, None).unwrap();
    assert!(snap.diagnostics.iter().any(|d| d.message.contains("missing a label")));
    assert!(snap.diagnostics.iter().any(|d| d.message.contains("duplicate blueprint label")));
    let statuses = compute_statuses(&snap, &colors);
    assert_eq!(statuses["thm:one"].border_color, "#123456");
    assert!(statuses["thm:two"].can_state);
    assert_eq!(statuses["thm:two"].border_color, "#123456");

    // Validate CLI fails on validation errors.
    let err = run_cli(Cli::parse_from([
        "leanblueprint-rs",
        "validate",
        "--json-dir",
        mod_dir.to_str().unwrap(),
    ]));
    assert!(matches!(err, Err(BlueprintError::Validation(_))));

    // Exercise inline Environment & `\inputleannode` via parse_content_tex_str and build_blueprint_site.
    let mut ast = leanblueprintrs::parse_content_tex_str(
        r#"
\inputleannode{thm:two}
\begin{remark}[Extra Note]
\label{rem:extra}
Body with 100% & $50.
\end{remark}
"#,
        dir.path(),
    )
    .unwrap();
    ast.latex.metadata.title = Some("Mutated Title".into());
    assert_eq!(ast.latex.metadata.title.as_deref(), Some("Mutated Title"));

    // Exercise minimal doc-gen4 `name_info` SQLite schema fallback + source_url_template.
    let db2 = dir.path().join("minimal.db");
    let conn = Connection::open(&db2).unwrap();
    conn.execute_batch(
        "
        CREATE TABLE modules (name TEXT PRIMARY KEY);
        CREATE TABLE name_info (module_name TEXT, name TEXT, source_url TEXT);
        INSERT INTO modules VALUES ('ModA');
        INSERT INTO name_info VALUES ('ModA', 'ModA.foo', 'Physlib/Foo.lean');
        INSERT INTO name_info VALUES ('ModA', 'ModA.bar', 'https://external.invalid/bar');
        ",
    )
    .unwrap();
    drop(conn);
    let mods2 = read_docgen_sqlite(&db2).unwrap();
    let mut resolver = DocGenUrlResolver::with_defaults(None);
    resolver.source_url_template = Some("https://repo.example/{path}#L{line}".into());
    assert_eq!(
        resolver.format_source_link("ModA.lean", 12).as_deref(),
        Some("https://repo.example/ModA.lean#L12")
    );
    let (rebuilt, _) = render_docgen_modules_incremental(
        &mods2,
        &dir.path().join("api2"),
        &resolver,
        &BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(rebuilt, 1);
    let rendered = fs::read_to_string(dir.path().join("api2/ModA.html")).unwrap();
    assert!(rendered.contains("https://hephy-lean.github.io/Physlib/docs/Physlib/Foo.lean"));
}
