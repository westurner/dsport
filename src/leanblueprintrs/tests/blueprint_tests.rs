use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::mpsc;

use clap::Parser;
use rusqlite::Connection;
use tempfile::tempdir;

use leanblueprintrs::cli::{
    Cli, PdfBackend, ProcessRunner, preflight_print_tex_for_ratex, run_cli, run_cli_with_runner,
    serve_directory,
};
use leanblueprintrs::docgen::{
    DocGenUrlResolver, read_docgen_sqlite, render_docgen_modules_incremental,
};
use leanblueprintrs::{
    BLUEPRINT_SCHEMA_VERSION, BlueprintColors, BlueprintError, BlueprintNodeKind,
    BlueprintSnapshot, BuildRequest, RpcDeclarationSemantics, Severity, build_blueprint_site,
    compare_rpc_with_blueprint_snapshot, compute_statuses, export_lean_decls,
    import_leanarchitect_dir, import_leanarchitect_file, parse_content_tex, validate_snapshot,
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

#[test]
fn track5_pdf_backends_ratex_preflight_rpc_parity_and_python_differential_parity() {
    use std::cell::RefCell;

    struct RecordingRunner {
        calls: RefCell<Vec<(String, Vec<String>)>>,
    }
    impl ProcessRunner for RecordingRunner {
        fn run(
            &self,
            program: &str,
            args: &[String],
            _cwd: Option<&Path>,
        ) -> Result<String, BlueprintError> {
            self.calls
                .borrow_mut()
                .push((program.to_string(), args.to_vec()));
            Ok("ok".to_string())
        }
    }

    let dir = tempdir().unwrap();
    let print_tex = dir.path().join("print.tex");
    fs::write(
        &print_tex,
        "\\usepackage{unicode-math}\n\\usepackage{expl3}\n\\usepackage{mathtools}\n\\usepackage{hyperref}\n\\usepackage{geometry}\n\\input{macros/print.tex}\n",
    )
    .unwrap();

    let preflight = preflight_print_tex_for_ratex(&print_tex).unwrap();
    assert_eq!(
        preflight.packages_detected,
        vec!["unicode-math", "expl3", "mathtools", "hyperref", "geometry"]
    );
    assert!(preflight.has_local_macros);
    assert!(preflight.compatible_candidate);

    let runner = RecordingRunner {
        calls: RefCell::new(Vec::new()),
    };
    let out_latex = run_cli_with_runner(
        Cli::parse_from([
            "leanblueprint-rs",
            "pdf",
            "--print-tex",
            print_tex.to_str().unwrap(),
            "--outdir",
            dir.path().to_str().unwrap(),
            "--pdf-backend",
            "latexmk",
        ]),
        &runner,
    )
    .unwrap();
    assert!(out_latex.contains("latexmk"));

    let out_ratex = run_cli_with_runner(
        Cli::parse_from([
            "leanblueprint-rs",
            "pdf",
            "--print-tex",
            print_tex.to_str().unwrap(),
            "--outdir",
            dir.path().to_str().unwrap(),
            "--pdf-backend",
            "ratex",
        ]),
        &runner,
    )
    .unwrap();
    assert!(out_ratex.contains("ratex"));
    assert_eq!(runner.calls.borrow()[0].0, "latexmk");
    assert_eq!(runner.calls.borrow()[1].0, "ratex");

    let tectonic_res = run_cli_with_runner(
        Cli::parse_from([
            "leanblueprint-rs",
            "pdf",
            "--print-tex",
            print_tex.to_str().unwrap(),
            "--outdir",
            dir.path().to_str().unwrap(),
            "--pdf-backend",
            "tectonic",
        ]),
        &runner,
    );
    #[cfg(any(feature = "tectonic", feature = "tectonic_cli"))]
    {
        assert!(tectonic_res.unwrap().contains("tectonic"));
    }
    #[cfg(feature = "tectonic")]
    {
        // Also cover fallback to in-tree src/tectonic/Cargo.toml when `tectonic` binary fails.
        struct FallbackRunner;
        impl ProcessRunner for FallbackRunner {
            fn run(
                &self,
                program: &str,
                _args: &[String],
                _cwd: Option<&Path>,
            ) -> Result<String, BlueprintError> {
                if program == "tectonic" {
                    Err(BlueprintError::Io {
                        path: "tectonic".into(),
                        message: "not in PATH".into(),
                    })
                } else {
                    Ok("ok".into())
                }
            }
        }
        let fallback_out = run_cli_with_runner(
            Cli::parse_from([
                "leanblueprint-rs",
                "pdf",
                "--print-tex",
                print_tex.to_str().unwrap(),
                "--outdir",
                dir.path().to_str().unwrap(),
                "--pdf-backend",
                "tectonic",
            ]),
            &FallbackRunner,
        )
        .unwrap();
        assert!(fallback_out.contains("src/tectonic"));
    }
    #[cfg(not(any(feature = "tectonic", feature = "tectonic_cli")))]
    {
        assert!(tectonic_res.is_err());
    }

    let write18_tex = dir.path().join("unsafe.tex");
    fs::write(&write18_tex, "\\write18{echo nope}\n").unwrap();
    assert!(
        run_cli_with_runner(
            Cli::parse_from([
                "leanblueprint-rs",
                "pdf",
                "--print-tex",
                write18_tex.to_str().unwrap(),
                "--pdf-backend",
                "ratex",
            ]),
            &runner,
        )
        .is_err()
    );

    // Exercise Extract + Checkdecls --run-lake + All --extract via ProcessRunner.
    let json_dir = dir.path().join("json");
    fs::create_dir_all(&json_dir).unwrap();
    fs::write(
        json_dir.join("Demo.json"),
        serde_json::json!({
            "nodes": [
                {
                    "label": "def:base",
                    "kind": "definition",
                    "leanok": true,
                    "leandecls": ["Demo.base"]
                },
                {
                    "label": "thm:add",
                    "kind": "theorem",
                    "uses": ["def:base"],
                    "proof": "rfl",
                    "leanok": true,
                    "leandecls": ["Demo.add"]
                }
            ]
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        run_cli_with_runner(
            Cli::parse_from([
                "leanblueprint-rs",
                "extract",
                "--project",
                dir.path().to_str().unwrap(),
            ]),
            &runner,
        )
        .unwrap(),
        "ok"
    );
    let _ = run_cli_with_runner(
        Cli::parse_from([
            "leanblueprint-rs",
            "checkdecls",
            "--json-dir",
            json_dir.to_str().unwrap(),
            "--out",
            dir.path().join("decls").to_str().unwrap(),
            "--run-lake",
            "--project",
            dir.path().to_str().unwrap(),
        ]),
        &runner,
    )
    .unwrap();
    let _ = run_cli_with_runner(
        Cli::parse_from([
            "leanblueprint-rs",
            "all",
            "--project",
            dir.path().to_str().unwrap(),
            "--json-dir",
            json_dir.to_str().unwrap(),
            "--outdir",
            dir.path().join("web_out").to_str().unwrap(),
            "--cache-manifest",
            dir.path().join("cache.json").to_str().unwrap(),
            "--extract",
        ]),
        &runner,
    )
    .unwrap();
    assert_eq!(PdfBackend::default(), PdfBackend::Latexmk);

    // Track 5.2: field-for-field RPC parity vs :blueprintJson.
    let snap = import_leanarchitect_dir(&json_dir, None).unwrap();
    let exact_rpc = vec![
        RpcDeclarationSemantics {
            decl_name: "Demo.base".into(),
            has_sorry: false,
            used_constants: vec![],
        },
        RpcDeclarationSemantics {
            decl_name: "Demo.add".into(),
            has_sorry: false,
            used_constants: vec!["Demo.base".into()],
        },
    ];
    let exact_report = compare_rpc_with_blueprint_snapshot(&snap, &exact_rpc);
    assert!(exact_report.is_exact_parity());
    assert_eq!(exact_report.checked_nodes, 2);

    let mismatched_rpc = vec![RpcDeclarationSemantics {
        decl_name: "Demo.add".into(),
        has_sorry: true,
        used_constants: vec![],
    }];
    let mismatch_report = compare_rpc_with_blueprint_snapshot(&snap, &mismatched_rpc);
    assert!(!mismatch_report.is_exact_parity());
    assert_eq!(mismatch_report.mismatches.len(), 2);

    // Track 5.3: differential status parity against Python leanblueprint.Packages.blueprint logic.
    let statuses = compute_statuses(&snap, &BlueprintColors::default());
    assert!(statuses["def:base"].stated);
    assert_eq!(statuses["def:base"].fill_color, "#B0ECA3");
    assert!(statuses["thm:add"].proved);
    assert!(statuses["thm:add"].fully_proved);
    assert_eq!(statuses["thm:add"].fill_color, "#1CAC78");
}

#[test]
fn push_branch_coverage_across_cli_binary_cache_docgen_schema_status_and_tex_ast() {
    use leanblueprintrs::cli::SystemProcessRunner;
    use leanblueprintrs::schema::BlueprintNode;

    // 1. Binary invocation (`bin/leanblueprint_rs.rs`: success + failure).
    let bin = env!("CARGO_BIN_EXE_leanblueprint-rs");
    let dir = tempdir().unwrap();
    let json_dir = dir.path().join("mods");
    fs::create_dir_all(&json_dir).unwrap();
    fs::write(
        json_dir.join("Ok.json"),
        serde_json::json!({
            "nodes": [
                {
                    "label": "def:a",
                    "kind": "def",
                    "statement": "Def A",
                    "leanok": true,
                    "leandecls": ["Demo.a"]
                },
                {
                    "label": "thm:b",
                    "kind": "thm",
                    "statement": "Thm B",
                    "proof": "Proof",
                    "uses": ["def:a"],
                    "leanok": true,
                    "discussion": "17",
                    "leandecls": ["Demo.b"]
                },
                {
                    "label": "thm:sorry",
                    "kind": "theorem",
                    "statement": "Sorry thm",
                    "proof": "sorry",
                    "uses": ["def:a"],
                    "leanok": true,
                    "has_sorry": true,
                    "leandecls": []
                },
                {
                    "label": "thm:bare",
                    "kind": "theorem",
                    "statement": "Bare theorem without proof field",
                    "leanok": true,
                    "leandecls": ["Demo.bare"]
                }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let ok_out = std::process::Command::new(bin)
        .args(["validate", "--json-dir", json_dir.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(ok_out.status.success());

    let bin_web_out = dir.path().join("bin_web");
    let bin_web_res = std::process::Command::new(bin)
        .args([
            "web",
            "--json-dir",
            json_dir.to_str().unwrap(),
            "--outdir",
            bin_web_out.to_str().unwrap(),
            "--cache-manifest",
            dir.path().join("bin_cache.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(bin_web_res.status.success());

    let bad_out = std::process::Command::new(bin)
        .args(["validate", "--json-dir", "/nonexistent/leanblueprint/dir"])
        .output()
        .unwrap();
    assert!(!bad_out.status.success());

    // 2. SystemProcessRunner branches (success, non-zero exit, missing executable).
    let sys_runner = SystemProcessRunner;
    assert!(sys_runner.run("true", &[], None).is_ok());
    assert!(sys_runner.run("false", &[], Some(dir.path())).is_err());
    assert!(sys_runner.run("/definitely/missing/binary", &[], None).is_err());

    // 3. `cache.rs` & `tex_ast.rs` branches: Environment (linked + unlinked), `\inputleannode`,
    //    nested cache_manifest dir, discussion links, no SQLite, and `Deref`/`DerefMut`.
    let content_tex = dir.path().join("content.tex");
    fs::write(
        &content_tex,
        r#"
\chapter{Main}
\home{https://example.org/home}
\github{https://github.com/org/repo}
\dochome{https://example.org/docs}
\inputleannode{thm:b}
\begin{theorem}[Note]
\label{thm:bare}
Body
\end{theorem}
\begin{remark}[Side remark]
\label{rem:unlinked}
Remark body
\end{remark}
"#,
    )
    .unwrap();
    let mut ast = parse_content_tex(&content_tex).unwrap();
    assert_eq!(ast.metadata.home.as_deref(), Some("https://example.org/home"));
    assert_eq!(ast.sections.len(), 1);
    ast.latex.metadata.title = Some("Edited".into());
    assert_eq!(ast.metadata.title.as_deref(), None);
    assert!(matches!(
        parse_content_tex(&dir.path().join("missing.tex")),
        Err(BlueprintError::Io { .. })
    ));

    let outdir = dir.path().join("web");
    let nested_manifest = dir.path().join("nested_cache/dir/manifest.json");
    let report = build_blueprint_site(&BuildRequest {
        blueprint_json_dir: json_dir.clone(),
        content_tex: Some(content_tex),
        docgen_sqlite: None,
        outdir: outdir.clone(),
        cache_manifest: nested_manifest,
        toolchain: None,
        force_rebuild: false,
    })
    .unwrap();
    let sect = fs::read_to_string(outdir.join("sect0001.html")).unwrap();
    assert!(sect.contains("https://github.com/org/repo/issues/17"));
    assert!(sect.contains("rem:unlinked"));
    assert!(sect.contains("https://example.org/docs/find/#doc/Demo.b"));

    // 4. `status.rs`: cyclic topological_levels + None decl URL + `sanitize_anchor` punctuation.
    let mut cyclic_snap = report.snapshot.clone();
    cyclic_snap.nodes.insert(
        "thm:c1".into(),
        BlueprintNode {
            label: "thm:c1".into(),
            kind: BlueprintNodeKind::Theorem,
            title: None,
            statement: "c1".into(),
            proof: None,
            uses: vec!["thm:c2".into()],
            proof_uses: vec![],
            leanok: false,
            proof_leanok: None,
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec!["Demo.c1".into()],
            module: None,
            source_span: None,
        },
    );
    cyclic_snap.nodes.insert(
        "thm:c2".into(),
        BlueprintNode {
            label: "thm:c2".into(),
            kind: BlueprintNodeKind::Theorem,
            title: None,
            statement: "c2".into(),
            proof: None,
            uses: vec!["thm:c1".into()],
            proof_uses: vec![],
            leanok: false,
            proof_leanok: None,
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec![],
            module: None,
            source_span: None,
        },
    );
    cyclic_snap.rebuild_edges();
    let cyclic_statuses = compute_statuses(&cyclic_snap, &BlueprintColors::default());
    let dep_html = leanblueprintrs::render_dep_graph_html(
        &cyclic_snap,
        &cyclic_statuses,
        &BlueprintColors::default(),
        |_| None,
    );
    assert!(dep_html.contains("<span class=\"lean_decl\">Demo.c1</span>"));
    assert_eq!(
        leanblueprintrs::status::sanitize_anchor("a.b/c"),
        "a-b-c"
    );

    // 5. `schema.rs`: versioned file import, bad JSON, unsupported version, empty label validation.
    let versioned_file = dir.path().join("versioned.json");
    fs::write(&versioned_file, cyclic_snap.to_json_pretty().unwrap()).unwrap();
    assert_eq!(
        import_leanarchitect_file(&versioned_file).unwrap().nodes.len(),
        cyclic_snap.nodes.len()
    );
    let bad_ver_file = dir.path().join("bad_ver.json");
    fs::write(&bad_ver_file, r#"{"schema_version": 42}"#).unwrap();
    assert!(matches!(
        import_leanarchitect_file(&bad_ver_file),
        Err(BlueprintError::UnsupportedSchemaVersion { found: 42, .. })
    ));
    let invalid_json = dir.path().join("invalid.json");
    fs::write(&invalid_json, "{").unwrap();
    assert!(matches!(
        import_leanarchitect_file(&invalid_json),
        Err(BlueprintError::Parse { .. })
    ));
    assert!(matches!(
        BlueprintSnapshot::from_json_str("{"),
        Err(BlueprintError::Parse { .. })
    ));
    let mut empty_label_snap = BlueprintSnapshot::new("test", None);
    empty_label_snap.nodes.insert(
        " ".into(),
        BlueprintNode {
            label: " ".into(),
            kind: BlueprintNodeKind::Theorem,
            title: None,
            statement: "".into(),
            proof: None,
            uses: vec![],
            proof_uses: vec![],
            leanok: false,
            proof_leanok: None,
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec![],
            module: None,
            source_span: None,
        },
    );
    let empty_diags = validate_snapshot(&mut empty_label_snap);
    assert!(empty_diags.iter().any(|d| d.message.contains("empty")));
    assert!(export_lean_decls(&empty_label_snap).is_empty());

    // 6. `docgen.rs` edge cases: None template, None base url, missing DB, `/Mathlib/` rewrite.
    let bare_resolver = DocGenUrlResolver::default();
    assert_eq!(bare_resolver.format_source_link("a.lean", 1), None);
    assert_eq!(
        bare_resolver.resolve_decl_url("Custom.x", &BTreeMap::new()),
        None
    );
    let mut local_map = BTreeMap::new();
    local_map.insert("Demo.x".into(), "Demo".into());
    assert_eq!(
        bare_resolver.resolve_decl_url("Demo.x", &local_map).as_deref(),
        Some("Demo.html#Demo-x")
    );
    assert!(read_docgen_sqlite(&dir.path().join("missing.db")).is_err());

    // 7. `cli.rs` All error on bad validation + Checkdecls parent dir creation + Pdf missing file.
    assert!(
        run_cli(Cli::parse_from([
            "leanblueprint-rs",
            "pdf",
            "--print-tex",
            "/nonexistent/print.tex",
            "--pdf-backend",
            "ratex",
        ]))
        .is_err()
    );
    let bad_json_dir = dir.path().join("bad_all");
    fs::create_dir_all(&bad_json_dir).unwrap();
    fs::write(
        bad_json_dir.join("Bad.json"),
        r#"{"thm:x": {"uses": ["thm:missing"]}}"#,
    )
    .unwrap();
    assert!(matches!(
        run_cli(Cli::parse_from([
            "leanblueprint-rs",
            "all",
            "--json-dir",
            bad_json_dir.to_str().unwrap(),
            "--outdir",
            dir.path().join("bad_out").to_str().unwrap(),
            "--cache-manifest",
            dir.path().join("bad_cache.json").to_str().unwrap(),
        ])),
        Err(BlueprintError::Validation(_))
    ));
    let nested_decls = dir.path().join("nested_decls/sub/lean_decls");
    let decls_msg = run_cli(Cli::parse_from([
        "leanblueprint-rs",
        "checkdecls",
        "--json-dir",
        json_dir.to_str().unwrap(),
        "--out",
        nested_decls.to_str().unwrap(),
    ]))
    .unwrap();
    assert!(decls_msg.contains("wrote"));

    // 8. Push status.rs, tex_ast.rs, cache.rs, docgen.rs, cli.rs remaining branches.
    let mut extra_snap = BlueprintSnapshot::new("test", None);
    extra_snap.nodes.insert(
        "def:unready".into(),
        BlueprintNode {
            label: "def:unready".into(),
            kind: BlueprintNodeKind::Definition,
            title: Some("Def <tag> \"quote\" & more".into()),
            statement: "Unready def".into(),
            proof: None,
            uses: vec!["def:missing_prereq".into()],
            proof_uses: vec![],
            leanok: false,
            proof_leanok: None,
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec![],
            module: None,
            source_span: None,
        },
    );
    extra_snap.nodes.insert(
        "def:ready_to_state".into(),
        BlueprintNode {
            label: "def:ready_to_state".into(),
            kind: BlueprintNodeKind::Definition,
            title: None,
            statement: "Ready def".into(),
            proof: None,
            uses: vec![],
            proof_uses: vec![],
            leanok: false,
            proof_leanok: None,
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec![],
            module: None,
            source_span: None,
        },
    );
    extra_snap.rebuild_edges();
    let extra_statuses = compute_statuses(&extra_snap, &BlueprintColors::default());
    assert!(extra_statuses["def:unready"].border_color.is_empty());
    assert_eq!(
        extra_statuses["def:ready_to_state"].fill_color,
        BlueprintColors::default().can_prove.0
    );
    let extra_graph = leanblueprintrs::render_dep_graph_html(
        &extra_snap,
        &extra_statuses,
        &BlueprintColors::default(),
        |_| None,
    );
    assert!(extra_graph.contains("&lt;tag&gt; &quot;quote&quot; &amp; more"));

    // DerefMut on BlueprintDocumentAst + multi-level sections (chapter -> section -> subsection -> subsubsection).
    let mut multi_ast = leanblueprintrs::parse_content_tex_str(
        r#"
Preamble prose.
\chapter{Ch1}
\section{Sec1}
\subsection{Sub1}
\subsubsection{SubSub1}
\begin{note}
Plain env without label or optional arg.
\end{note}
"#,
        dir.path(),
    )
    .unwrap();
    let latex_mut: &mut leanblueprintrs::LatexDocumentAst = &mut multi_ast;
    latex_mut.metadata.title = Some("Via DerefMut".into());
    assert_eq!(multi_ast.metadata.title.as_deref(), None);

    let multi_tex = dir.path().join("multi.tex");
    fs::write(
        &multi_tex,
        "Preamble prose.\n\\chapter{Ch1}\n\\section{Sec1}\n\\subsection{Sub1}\n\\subsubsection{SubSub1}\n\\begin{note}\nPlain env.\n\\end{note}\n",
    )
    .unwrap();
    let multi_out = dir.path().join("multi_out");
    build_blueprint_site(&BuildRequest {
        blueprint_json_dir: json_dir.clone(),
        content_tex: Some(multi_tex),
        docgen_sqlite: None,
        outdir: multi_out.clone(),
        cache_manifest: dir.path().join("multi_cache.json"),
        toolchain: None,
        force_rebuild: true,
    })
    .unwrap();
    let multi_sect = fs::read_to_string(multi_out.join("sect0001.html")).unwrap();
    assert!(multi_sect.contains("<h2>Sec1</h2>"));
    assert!(multi_sect.contains("<h3>Sub1</h3>"));
    assert!(multi_sect.contains("<h4>SubSub1</h4>"));
    assert!(multi_sect.contains("Preamble prose."));

    // Error branches in cache.rs / cli.rs / docgen.rs.
    let file_as_dir = dir.path().join("not_a_dir");
    fs::write(&file_as_dir, "file").unwrap();
    assert!(build_blueprint_site(&BuildRequest {
        blueprint_json_dir: json_dir.clone(),
        content_tex: None,
        docgen_sqlite: None,
        outdir: file_as_dir.clone(),
        cache_manifest: dir.path().join("c2.json"),
        toolchain: None,
        force_rebuild: false,
    })
    .is_err());

    struct FailingRunner;
    impl ProcessRunner for FailingRunner {
        fn run(
            &self,
            program: &str,
            _args: &[String],
            _cwd: Option<&Path>,
        ) -> Result<String, BlueprintError> {
            Err(BlueprintError::Io {
                path: program.into(),
                message: "simulated failure".into(),
            })
        }
    }
    assert!(
        run_cli_with_runner(
            Cli::parse_from([
                "leanblueprint-rs",
                "checkdecls",
                "--json-dir",
                json_dir.to_str().unwrap(),
                "--out",
                dir.path().join("d_err").to_str().unwrap(),
                "--run-lake",
            ]),
            &FailingRunner,
        )
        .is_err()
    );
    assert!(
        run_cli_with_runner(
            Cli::parse_from([
                "leanblueprint-rs",
                "all",
                "--json-dir",
                json_dir.to_str().unwrap(),
                "--outdir",
                dir.path().join("all_err").to_str().unwrap(),
                "--extract",
            ]),
            &FailingRunner,
        )
        .is_err()
    );
    assert!(
        run_cli_with_runner(
            Cli::parse_from([
                "leanblueprint-rs",
                "pdf",
                "--print-tex",
                dir.path().join("multi.tex").to_str().unwrap(),
                "--pdf-backend",
                "tectonic",
            ]),
            &FailingRunner,
        )
        .is_err()
    );

    // SQLite DB with missing tables/columns + `/Mathlib/` relative source_url rewrite.
    let empty_db = dir.path().join("empty.db");
    let conn = Connection::open(&empty_db).unwrap();
    conn.execute_batch("CREATE TABLE other (x INT);").unwrap();
    drop(conn);
    assert!(read_docgen_sqlite(&empty_db).unwrap().is_empty());

    let prefixed_db = dir.path().join("prefixed.db");
    let conn = Connection::open(&prefixed_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE declarations (module_name TEXT, name TEXT, source_url TEXT);
         INSERT INTO declarations VALUES ('M', 'M.a', '/Mathlib/Algebra/Basic.lean');",
    )
    .unwrap();
    drop(conn);
    let prefixed_mods = read_docgen_sqlite(&prefixed_db).unwrap();
    let resolver = DocGenUrlResolver::with_defaults(None);
    render_docgen_modules_incremental(
        &prefixed_mods,
        &dir.path().join("prefixed_api"),
        &resolver,
        &BTreeMap::new(),
    )
    .unwrap();
    let m_html = fs::read_to_string(dir.path().join("prefixed_api/M.html")).unwrap();
    assert!(m_html.contains("mathlib4_docs/Mathlib/Algebra/Basic.lean"));

    // 9. Nested subdirectory JSON discovery + unmatched RPC / external constant + unplaced nodes in sect0001.
    let nested_mods = dir.path().join("nested_mods");
    fs::create_dir_all(nested_mods.join("sub")).unwrap();
    fs::write(
        nested_mods.join("sub/Leaf.json"),
        serde_json::json!({
            "nodes": [
                {
                    "label": "thm:unplaced",
                    "kind": "theorem",
                    "statement": "Unplaced node",
                    "proof": "rfl",
                    "leanok": true,
                    "leandecls": ["Leaf.unplaced"]
                },
                {
                    "label": "thm:no_rpc",
                    "kind": "theorem",
                    "statement": "No rpc",
                    "uses": ["thm:unplaced"],
                    "leandecls": ["Leaf.no_rpc"]
                }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let nested_snap = import_leanarchitect_dir(&nested_mods, None).unwrap();
    let rpc_partial = vec![RpcDeclarationSemantics {
        decl_name: "Leaf.unplaced".into(),
        has_sorry: false,
        used_constants: vec!["Nat.add".into(), "Leaf.unplaced".into()],
    }];
    let partial_report = compare_rpc_with_blueprint_snapshot(&nested_snap, &rpc_partial);
    assert!(partial_report.is_exact_parity());
    assert_eq!(partial_report.checked_nodes, 1);

    let unplaced_out = dir.path().join("unplaced_out");
    let unplaced_tex = dir.path().join("empty_content.tex");
    fs::write(&unplaced_tex, "\\chapter{Only Heading}\n").unwrap();
    build_blueprint_site(&BuildRequest {
        blueprint_json_dir: nested_mods,
        content_tex: Some(unplaced_tex),
        docgen_sqlite: None,
        outdir: unplaced_out.clone(),
        cache_manifest: dir.path().join("unplaced_cache.json"),
        toolchain: None,
        force_rebuild: false,
    })
    .unwrap();
    assert!(fs::read_to_string(unplaced_out.join("sect0001.html")).unwrap().contains("Unplaced node"));
    assert!(build_blueprint_site(&BuildRequest {
        blueprint_json_dir: dir.path().join("no_such_json_dir"),
        content_tex: None,
        docgen_sqlite: None,
        outdir: unplaced_out.clone(),
        cache_manifest: dir.path().join("unplaced_cache2.json"),
        toolchain: None,
        force_rebuild: false,
    })
    .is_err());

    // 10. Checked-in fixtures + `serve` subcommand & `serve_directory` branches.
    let fixture_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let fixture_out = dir.path().join("fixture_web");
    let fixture_json_dir = dir.path().join("fixture_json");
    fs::create_dir_all(&fixture_json_dir).unwrap();
    fs::copy(fixture_root.join("Orbit.json"), fixture_json_dir.join("Orbit.json")).unwrap();
    build_blueprint_site(&BuildRequest {
        blueprint_json_dir: fixture_json_dir,
        content_tex: Some(fixture_root.join("content.tex")),
        docgen_sqlite: None,
        outdir: fixture_out.clone(),
        cache_manifest: dir.path().join("fixture_cache.json"),
        toolchain: None,
        force_rebuild: false,
    })
    .unwrap();
    assert!(preflight_print_tex_for_ratex(&fixture_root.join("print.tex")).unwrap().compatible_candidate);

    // Extra asset extensions for content_type_for coverage.
    fs::write(fixture_out.join("style.css"), "body {}").unwrap();
    fs::write(fixture_out.join("app.js"), "console.log(1)").unwrap();
    fs::write(fixture_out.join("graph.svg"), "<svg/>").unwrap();
    fs::write(fixture_out.join("notes.txt"), "hello").unwrap();
    fs::write(fixture_out.join("script.py"), "print(1)").unwrap();
    fs::write(fixture_out.join("Demo.lean"), "def x := 1").unwrap();
    fs::write(fixture_out.join("raw.bin"), b"abc").unwrap();

    let (tx, rx) = mpsc::channel();
    let serve_dir = fixture_out.clone();
    let handle = std::thread::spawn(move || {
        serve_directory(&serve_dir, "127.0.0.1:0", Some(11), |addr| {
            let _ = tx.send(addr);
        })
        .unwrap()
    });
    let addr = rx.recv().unwrap();

    let send_http = |req_path: &str| -> String {
        let mut stream = TcpStream::connect(addr).unwrap();
        let req = format!("GET {req_path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    };

    assert!(send_http("/").contains("200 OK"));
    assert!(send_http("/blueprint_summary.json").contains("application/json"));
    assert!(send_http("/style.css").contains("text/css"));
    assert!(send_http("/app.js").contains("application/javascript"));
    assert!(send_http("/graph.svg").contains("image/svg+xml"));
    assert!(send_http("/notes.txt").contains("text/plain; charset=utf-8"));
    assert!(send_http("/script.py").contains("text/plain; charset=utf-8"));
    assert!(send_http("/Demo.lean").contains("text/plain; charset=utf-8"));
    assert!(send_http("/raw.bin").contains("application/octet-stream"));
    assert!(send_http("/../etc/passwd").contains("400 Bad Request"));
    assert!(send_http("/missing.html").contains("404 Not Found"));
    handle.join().unwrap();

    // Error paths in serve_directory and Commands::Serve.
    assert!(serve_directory(&dir.path().join("missing_serve_dir"), "127.0.0.1:0", Some(1), |_| {}).is_err());
    let file_serve = dir.path().join("not_a_dir_serve");
    fs::write(&file_serve, "x").unwrap();
    assert!(serve_directory(&file_serve, "127.0.0.1:0", Some(1), |_| {}).is_err());
    assert!(
        run_cli(Cli::parse_from([
            "leanblueprint-rs",
            "serve",
            "--dir",
            "/definitely/missing/web",
            "--max-requests",
            "1",
        ]))
        .is_err()
    );

    // 11. Push status.rs, cache.rs, cli.rs, docgen.rs, schema.rs, tex_ast.rs toward 100%.
    let mut proof_mathlib_snap = BlueprintSnapshot::new("test", None);
    proof_mathlib_snap.nodes.insert(
        "lem:m".into(),
        leanblueprintrs::BlueprintNode {
            label: "lem:m".into(),
            kind: BlueprintNodeKind::Lemma,
            title: Some("Mathlib Lemma".into()),
            statement: "Mathlib lemma".into(),
            proof: None,
            uses: vec![],
            proof_uses: vec![],
            leanok: true,
            proof_leanok: None,
            notready: false,
            mathlibok: true,
            has_sorry: false,
            discussion: None,
            leandecls: vec!["Mathlib.Lemma".into()],
            module: None,
            source_span: None,
        },
    );
    proof_mathlib_snap.nodes.insert(
        "thm:p".into(),
        leanblueprintrs::BlueprintNode {
            label: "thm:p".into(),
            kind: BlueprintNodeKind::Theorem,
            title: Some("Proof Uses".into()),
            statement: "Uses proof".into(),
            proof: Some("by exact Mathlib.Lemma".into()),
            uses: vec![],
            proof_uses: vec!["lem:m".into()],
            leanok: true,
            proof_leanok: Some(true),
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec!["Demo.p".into()],
            module: None,
            source_span: None,
        },
    );
    proof_mathlib_snap.rebuild_edges();
    let pm_statuses = compute_statuses(&proof_mathlib_snap, &BlueprintColors::default());
    assert_eq!(
        pm_statuses["lem:m"].border_color,
        BlueprintColors::default().mathlib.0
    );
    let pm_svg = leanblueprintrs::render_dep_graph_html(
        &proof_mathlib_snap,
        &pm_statuses,
        &BlueprintColors::default(),
        |_| Some("https://example.org/ext".into()),
    );
    assert!(pm_svg.contains("stroke-dasharray=\"5,3\""));

    // build_blueprint_site_with_resolver with external URL + force_rebuild + docgen_sqlite.
    let ext_json_dir = dir.path().join("ext_json");
    fs::create_dir_all(&ext_json_dir).unwrap();
    fs::write(
        ext_json_dir.join("Ext.json"),
        serde_json::json!({
            "nodes": [{
                "label": "thm:ext",
                "kind": "theorem",
                "statement": "Ext",
                "leanok": true,
                "leandecls": ["Ext.fn"]
            }]
        })
        .to_string(),
    )
    .unwrap();
    let ext_db = dir.path().join("ext.db");
    let conn = Connection::open(&ext_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE modules (name TEXT PRIMARY KEY, doc TEXT);
         INSERT INTO modules VALUES ('Ext', 'Ext mod');",
    )
    .unwrap();
    drop(conn);
    let ext_out = dir.path().join("ext_out");
    let ext_report = leanblueprintrs::build_blueprint_site_with_resolver(
        &BuildRequest {
            blueprint_json_dir: ext_json_dir.clone(),
            content_tex: None,
            docgen_sqlite: Some(ext_db),
            outdir: ext_out.clone(),
            cache_manifest: dir.path().join("ext_cache.json"),
            toolchain: None,
            force_rebuild: true,
        },
        &|decl| Some(format!("https://custom.example/{decl}")),
    )
    .unwrap();
    assert!(ext_report.stats.docgen_rebuilt == 1);
    assert!(
        fs::read_to_string(ext_out.join("sect0001.html"))
            .unwrap()
            .contains("https://custom.example/Ext.fn")
    );

    // Cache write error paths (unwritable targets made into directories).
    for blocking in ["index.html", "sect0001.html", "dep_graph_document.html", "blueprint_summary.json", "lean_decls"] {
        let blk_out = dir.path().join(format!("blk_{blocking}"));
        fs::create_dir_all(blk_out.join(blocking)).unwrap();
        assert!(
            build_blueprint_site(&BuildRequest {
                blueprint_json_dir: ext_json_dir.clone(),
                content_tex: None,
                docgen_sqlite: None,
                outdir: blk_out,
                cache_manifest: dir.path().join("blk_cache.json"),
                toolchain: None,
                force_rebuild: true,
            })
            .is_err()
        );
    }
    // Unwritable cache_manifest (parent is a regular file).
    let file_parent = dir.path().join("file_parent");
    fs::write(&file_parent, "not a dir").unwrap();
    assert!(
        build_blueprint_site(&BuildRequest {
            blueprint_json_dir: ext_json_dir.clone(),
            content_tex: None,
            docgen_sqlite: None,
            outdir: dir.path().join("blk_manifest_out"),
            cache_manifest: file_parent.join("manifest.json"),
            toolchain: None,
            force_rebuild: true,
        })
        .is_err()
    );
    let manifest_as_dir = dir.path().join("manifest_is_dir");
    fs::create_dir_all(&manifest_as_dir).unwrap();
    assert!(
        build_blueprint_site(&BuildRequest {
            blueprint_json_dir: ext_json_dir.clone(),
            content_tex: None,
            docgen_sqlite: None,
            outdir: dir.path().join("blk_manifest_out2"),
            cache_manifest: manifest_as_dir,
            toolchain: None,
            force_rebuild: true,
        })
        .is_err()
    );

    // `docgen.rs` write error when api dir is a regular file.
    assert!(
        render_docgen_modules_incremental(
            &prefixed_mods,
            &file_parent,
            &resolver,
            &BTreeMap::new(),
        )
        .is_err()
    );

    // `cli.rs` Checkdecls write error when out path's parent is a file + invalid bind_addr + HTTP 500 via chmod.
    assert!(
        run_cli(Cli::parse_from([
            "leanblueprint-rs",
            "checkdecls",
            "--json-dir",
            ext_json_dir.to_str().unwrap(),
            "--out",
            file_parent.join("decls").to_str().unwrap(),
        ]))
        .is_err()
    );
    assert!(serve_directory(&ext_out, "invalid-bind-addr", Some(1), |_| {}).is_err());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Unreadable file in serve_dir -> 500 Internal Server Error.
        let secret_file = fixture_out.join("secret.txt");
        fs::write(&secret_file, "secret").unwrap();
        fs::set_permissions(&secret_file, fs::Permissions::from_mode(0o000)).unwrap();

        // Unreadable .tex file -> parse_content_tex_str error path.
        let parent_tex = dir.path().join("inc_parent.tex");
        let unreadable_inc = dir.path().join("unreadable_inc.tex");
        fs::write(&unreadable_inc, "\\section{X}").unwrap();
        fs::set_permissions(&unreadable_inc, fs::Permissions::from_mode(0o000)).unwrap();
        let _ = leanblueprintrs::parse_content_tex_str("\\input{unreadable_inc.tex}\n", dir.path());
        let _ = parent_tex;

        // Unreadable JSON file -> import_leanarchitect_file Io error path.
        let unreadable_json = dir.path().join("unreadable.json");
        fs::write(&unreadable_json, "{}").unwrap();
        fs::set_permissions(&unreadable_json, fs::Permissions::from_mode(0o000)).unwrap();
        let _ = import_leanarchitect_file(&unreadable_json);

        let (tx2, rx2) = mpsc::channel();
        let serve_dir2 = fixture_out.clone();
        let h2 = std::thread::spawn(move || {
            serve_directory(&serve_dir2, "127.0.0.1:0", Some(1), |addr| {
                let _ = tx2.send(addr);
            })
            .unwrap()
        });
        let addr2 = rx2.recv().unwrap();
        let mut s2 = TcpStream::connect(addr2).unwrap();
        s2.write_all(b"GET /secret.txt HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut resp2 = String::new();
        s2.read_to_string(&mut resp2).unwrap();
        assert!(resp2.contains("500 Internal Server Error"));
        h2.join().unwrap();

        // Restore permissions so TempDir cleanup succeeds cleanly.
        let _ = fs::set_permissions(&secret_file, fs::Permissions::from_mode(0o644));
        let _ = fs::set_permissions(&unreadable_inc, fs::Permissions::from_mode(0o644));
        let _ = fs::set_permissions(&unreadable_json, fs::Permissions::from_mode(0o644));
    }

    // `Commands::Serve` via `run_cli` in a background thread on a free port.
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let free_port = probe.local_addr().unwrap().port();
    drop(probe);
    let serve_dir3 = fixture_out.clone();
    let h3 = std::thread::spawn(move || {
        run_cli(Cli::parse_from([
            "leanblueprint-rs",
            "serve",
            "--dir",
            serve_dir3.to_str().unwrap(),
            "--host",
            "127.0.0.1",
            "--port",
            &free_port.to_string(),
            "--max-requests",
            "1",
        ]))
    });
    for _ in 0..40 {
        if let Ok(mut s3) = TcpStream::connect(("127.0.0.1", free_port)) {
            let _ = s3.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
            let mut r3 = String::new();
            let _ = s3.read_to_string(&mut r3);
            assert!(r3.contains("200 OK"));
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h3.join().unwrap().unwrap().contains("served"));

    // 12. Schema RawArchitectNode parse error arms + compare_rpc with empty leandecls node.
    for (fname, body) in [
        ("bad_arr.json", "[123]"),
        ("bad_nodes_arr.json", r#"{"nodes": [123]}"#),
        ("bad_nodes_obj.json", r#"{"nodes": {"thm:x": 123}}"#),
        ("bad_single.json", r#"{"label": 123}"#),
        ("bad_map.json", r#"{"thm:x": 123}"#),
    ] {
        let p = dir.path().join(fname);
        fs::write(&p, body).unwrap();
        assert!(matches!(
            import_leanarchitect_file(&p),
            Err(BlueprintError::Parse { .. })
        ));
    }
    let mut rpc_mix = proof_mathlib_snap.clone();
    rpc_mix.nodes.insert(
        "thm:empty_decls".into(),
        leanblueprintrs::BlueprintNode {
            label: "thm:empty_decls".into(),
            kind: BlueprintNodeKind::Theorem,
            title: None,
            statement: "no decls".into(),
            proof: None,
            uses: vec![],
            proof_uses: vec![],
            leanok: false,
            proof_leanok: None,
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec![],
            module: None,
            source_span: None,
        },
    );
    let mix_report = compare_rpc_with_blueprint_snapshot(&rpc_mix, &[]);
    assert!(mix_report.is_exact_parity());
    assert_eq!(mix_report.checked_nodes, 0);

    // Same-file duplicate label, `lean_decl`, `file`/`start_line`/`end_line` source spans.
    let dup_same_file = dir.path().join("dup_same.json");
    fs::write(
        &dup_same_file,
        serde_json::json!([
            {
                "label": "thm:dup",
                "lean_decl": "Demo.dup",
                "file": "Demo.lean",
                "start_line": 10,
                "end_line": 20
            },
            {
                "label": "thm:dup",
                "leanDecl": "",
                "leandecls": ["Demo.dup2"]
            }
        ])
        .to_string(),
    )
    .unwrap();
    let dup_snap = import_leanarchitect_file(&dup_same_file).unwrap();
    assert!(
        dup_snap
            .diagnostics
            .iter()
            .any(|d| d.message.contains("duplicate blueprint label in"))
    );

    // 13. Close remaining branches in bin/leanblueprint_rs.rs, cache.rs, cli.rs, docgen.rs, schema.rs, status.rs, tex_ast.rs.
    // 13a. Binary empty-stdout `extract` via fake `lake` in PATH -> 100% branch on bin/leanblueprint_rs.rs.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let fake_bin = dir.path().join("fake_bin");
        fs::create_dir_all(&fake_bin).unwrap();
        let fake_lake = fake_bin.join("lake");
        fs::write(&fake_lake, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&fake_lake, fs::Permissions::from_mode(0o755)).unwrap();
        let orig_path = std::env::var("PATH").unwrap_or_default();
        let combined_path = format!("{}:{orig_path}", fake_bin.display());
        let extract_out = std::process::Command::new(env!("CARGO_BIN_EXE_leanblueprint-rs"))
            .args(["extract", "--project", dir.path().to_str().unwrap()])
            .env("PATH", combined_path)
            .output()
            .unwrap();
        assert!(extract_out.status.success());
        assert!(extract_out.stdout.is_empty());
    }

    // 13b. `cache.rs`: missing content_tex/docgen_sqlite, individual missing output cache-miss branches,
    //      LeanModule non-matching/already-rendered, LeanNode missing/already-rendered, Environment already-rendered.
    let cache_dir = dir.path().join("cache_branches");
    fs::create_dir_all(&cache_dir).unwrap();
    let cb_json = cache_dir.join("json");
    fs::create_dir_all(&cb_json).unwrap();
    fs::write(
        cb_json.join("M.json"),
        serde_json::json!({
            "nodes": [
                {"label": "thm:m1", "kind": "theorem", "statement": "m1", "module": "Mod1"},
                {"label": "thm:m2", "kind": "theorem", "statement": "m2", "module": "Mod2"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let cb_tex = cache_dir.join("content.tex");
    fs::write(
        &cb_tex,
        "\\chapter{C}\n\\inputleannode{thm:m1}\n\\inputleannode{thm:m1}\n\\inputleannode{thm:missing}\n\\inputleanmodule{Mod1}\n\\begin{theorem}\n\\label{thm:m1}\ndup\n\\end{theorem}\n",
    )
    .unwrap();
    let cb_out = cache_dir.join("web");
    let cb_manifest = cache_dir.join("manifest.json");
    let cb_req = BuildRequest {
        blueprint_json_dir: cb_json,
        content_tex: Some(cb_tex),
        docgen_sqlite: Some(cache_dir.join("missing.db")),
        outdir: cb_out.clone(),
        cache_manifest: cb_manifest,
        toolchain: None,
        force_rebuild: false,
    };
    assert!(!build_blueprint_site(&cb_req).unwrap().stats.hit);
    // Delete one output at a time to cover every short-circuit in `all_outputs_exist`.
    for file in ["index.html", "sect0001.html", "dep_graph_document.html", "blueprint_summary.json", "lean_decls"] {
        fs::remove_file(cb_out.join(file)).unwrap();
        assert!(!build_blueprint_site(&cb_req).unwrap().stats.hit);
    }
    assert!(
        !build_blueprint_site(&BuildRequest {
            content_tex: Some(cache_dir.join("missing.tex")),
            ..cb_req
        })
        .unwrap()
        .stats
        .hit
    );

    // 13c. `cli.rs` serve_directory: subdirectory request (404), outside symlink (404), max_requests = Some(2).
    let srv_dir = dir.path().join("srv_branches");
    fs::create_dir_all(srv_dir.join("sub")).unwrap();
    fs::write(srv_dir.join("index.html"), "hi").unwrap();
    #[cfg(unix)]
    {
        let outside = dir.path().join("outside_secret.txt");
        fs::write(&outside, "nope").unwrap();
        std::os::unix::fs::symlink(&outside, srv_dir.join("escape.txt")).unwrap();
    }
    let (stx, srx) = mpsc::channel();
    let srv_clone = srv_dir.clone();
    let sh = std::thread::spawn(move || {
        serve_directory(&srv_clone, "127.0.0.1:0", Some(2), |a| {
            let _ = stx.send(a);
        })
        .unwrap()
    });
    let saddr = srx.recv().unwrap();
    let mut c1 = TcpStream::connect(saddr).unwrap();
    c1.write_all(b"GET /sub HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut r1 = String::new();
    c1.read_to_string(&mut r1).unwrap();
    assert!(r1.contains("404 Not Found"));
    let mut c2 = TcpStream::connect(saddr).unwrap();
    c2.write_all(b"GET /escape.txt HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut r2 = String::new();
    c2.read_to_string(&mut r2).unwrap();
    assert!(r2.contains("404 Not Found"));
    sh.join().unwrap();

    // 13d. `docgen.rs`: DB without `source_url` column + `http` URL containing `/Mathlib/`.
    let nosrc_db = dir.path().join("nosrc.db");
    let conn = Connection::open(&nosrc_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE modules (name TEXT PRIMARY KEY);
         CREATE TABLE declarations (module_name TEXT, name TEXT);
         INSERT INTO modules VALUES ('M');
         INSERT INTO declarations VALUES ('M', 'M.x');",
    )
    .unwrap();
    drop(conn);
    assert_eq!(read_docgen_sqlite(&nosrc_db).unwrap()["M"].declarations.len(), 1);
    let http_db = dir.path().join("http_mathlib.db");
    let conn = Connection::open(&http_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE declarations (module_name TEXT, name TEXT, source_url TEXT);
         INSERT INTO declarations VALUES ('M', 'M.h', 'https://example.org/Mathlib/Init.lean');",
    )
    .unwrap();
    drop(conn);
    let http_mods = read_docgen_sqlite(&http_db).unwrap();
    render_docgen_modules_incremental(
        &http_mods,
        &dir.path().join("http_api"),
        &DocGenUrlResolver::with_defaults(None),
        &BTreeMap::new(),
    )
    .unwrap();
    assert!(
        fs::read_to_string(dir.path().join("http_api/M.html"))
            .unwrap()
            .contains("https://example.org/Mathlib/Init.lean")
    );

    // 13e. `schema.rs`: single raw node with ONLY id / statement / kind, duplicate lean_decl,
    //      leanok: false + has_sorry: true, diamond DAG (Color::Visited), and `BlueprintNodeKind::Other` display_name.
    for (name, body) in [
        ("only_id.json", r#"{"id": "thm:id_only"}"#),
        ("only_stmt.json", r#"{"statement": "no label"}"#),
        ("only_kind.json", r#"{"kind": "theorem"}"#),
        ("dup_decl.json", r#"{"label": "thm:dd", "lean_decl": "D.a", "leandecls": ["D.a"]}"#),
    ] {
        let p = dir.path().join(name);
        fs::write(&p, body).unwrap();
        let _ = import_leanarchitect_file(&p).unwrap();
    }
    let mut diamond = BlueprintSnapshot::new("test", None);
    for (lbl, uses) in [
        ("a", vec!["b", "c"]),
        ("b", vec!["d"]),
        ("c", vec!["d"]),
        ("d", vec![]),
    ] {
        diamond.nodes.insert(
            lbl.into(),
            leanblueprintrs::BlueprintNode {
                label: lbl.into(),
                kind: BlueprintNodeKind::Other,
                title: None,
                statement: "".into(),
                proof: None,
                uses: uses.into_iter().map(str::to_string).collect(),
                proof_uses: vec![],
                leanok: false,
                proof_leanok: Some(false),
                notready: lbl == "b",
                mathlibok: false,
                has_sorry: lbl == "d",
                discussion: None,
                leandecls: vec![],
                module: None,
                source_span: None,
            },
        );
    }
    assert_eq!(BlueprintNodeKind::Other.display_name(), "Result");
    let _ = validate_snapshot(&mut diamond);
    let _ = compute_statuses(&diamond, &BlueprintColors::default());

    // 13f. `tex_ast`: empty command args on BlueprintDocumentAst::from(LatexDocumentAst).
    let latex_empty_args = leanblueprintrs::LatexDocumentAst {
        metadata: docutilsrs::LatexMetadata {
            commands: vec![
                ("home".into(), vec![]),
                ("github".into(), vec![]),
                ("dochome".into(), vec![]),
                ("graphcolor".into(), vec![]),
                ("unknown".into(), vec!["x".into()]),
            ],
            ..Default::default()
        },
        preamble_items: vec![
            docutilsrs::LatexItem::Command {
                name: "inputleanmodule".into(),
                args: vec![],
            },
            docutilsrs::LatexItem::Command {
                name: "inputleannode".into(),
                args: vec![],
            },
            docutilsrs::LatexItem::Command {
                name: "other".into(),
                args: vec![],
            },
        ],
        ..Default::default()
    };
    let bp_empty = leanblueprintrs::BlueprintDocumentAst::from(latex_empty_args);
    assert!(bp_empty.metadata.home.is_none());
    assert!(bp_empty.preamble_items.is_empty());

    // 14. Final targeted branches in status.rs (empty leandecl), cache.rs (manifest="/"),
    //     cli.rs (checkdecls out="/"), schema.rs (non-json file in dir + duplicate cycle edge + missing schema_version).
    let mut empty_decl_snap = BlueprintSnapshot::new("test", None);
    empty_decl_snap.nodes.insert(
        "thm:ed".into(),
        leanblueprintrs::BlueprintNode {
            label: "thm:ed".into(),
            kind: BlueprintNodeKind::Theorem,
            title: None,
            statement: "".into(),
            proof: None,
            uses: vec!["thm:ed2".into()],
            proof_uses: vec!["thm:ed2".into()],
            leanok: false,
            proof_leanok: None,
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec!["  ".into(), "Demo.ed".into()],
            module: None,
            source_span: None,
        },
    );
    empty_decl_snap.nodes.insert(
        "thm:ed2".into(),
        leanblueprintrs::BlueprintNode {
            label: "thm:ed2".into(),
            kind: BlueprintNodeKind::Theorem,
            title: None,
            statement: "".into(),
            proof: None,
            uses: vec!["thm:ed".into()],
            proof_uses: vec!["thm:ed".into()],
            leanok: false,
            proof_leanok: None,
            notready: false,
            mathlibok: false,
            has_sorry: false,
            discussion: None,
            leandecls: vec![],
            module: None,
            source_span: None,
        },
    );
    assert_eq!(export_lean_decls(&empty_decl_snap), "Demo.ed\n");
    let _ = validate_snapshot(&mut empty_decl_snap);

    assert!(matches!(
        BlueprintSnapshot::from_json_str(r#"{"backend": "b"}"#),
        Err(BlueprintError::Parse { .. })
    ));
    fs::write(ext_json_dir.join("README.txt"), "ignored").unwrap();
    assert_eq!(import_leanarchitect_dir(&ext_json_dir, None).unwrap().nodes.len(), 1);
    assert!(
        build_blueprint_site(&BuildRequest {
            blueprint_json_dir: ext_json_dir.clone(),
            content_tex: None,
            docgen_sqlite: None,
            outdir: dir.path().join("root_manifest_out"),
            cache_manifest: std::path::PathBuf::from("/"),
            toolchain: None,
            force_rebuild: true,
        })
        .is_err()
    );
    assert!(
        run_cli(Cli::parse_from([
            "leanblueprint-rs",
            "checkdecls",
            "--json-dir",
            ext_json_dir.to_str().unwrap(),
            "--out",
            "/",
        ]))
        .is_err()
    );
}
