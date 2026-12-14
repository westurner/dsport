//! Integration tests for `sphinxdocrs::environment::BuildEnvironment`.
//!
//! Mirrors `sphinx/tests/test_environment/` (pure-algorithm subset).

use sphinxdocrs::config::{ConfigVal, SphinxConfig};
use sphinxdocrs::domains::{
    DynamicDomain, DynamicDomainHandle, ObjectEntry, PendingXref, XrefTarget,
};
use sphinxdocrs::environment::{
    BuildEnvironment, CONFIG_CHANGED, CONFIG_EXTENSIONS_CHANGED, CONFIG_NEW, CONFIG_OK,
    CONFIG_UNSET, EnvProject, default_settings,
};
use sphinxdocrs::source_analysis::{SourceAnalysisRequest, source_input_hash};
use sphinxdocrs::source_docs::model::{AnalysisSnapshot, SourceLanguage};
use tempfile::TempDir;

fn make_env() -> BuildEnvironment {
    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
    BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees")
}

struct FixtureDynamicDomain {
    state: serde_json::Value,
    cleared: Vec<String>,
}

impl DynamicDomain for FixtureDynamicDomain {
    fn name(&self) -> &str {
        "fixture"
    }

    fn directive_names(&self) -> Vec<String> {
        vec!["fixture:object".into()]
    }

    fn role_names(&self) -> Vec<String> {
        vec!["fixture:ref".into()]
    }

    fn resolve_xref(
        &self,
        _env: &BuildEnvironment,
        _fromdocname: &str,
        _reftype: &str,
        target: &str,
    ) -> Option<XrefTarget> {
        (target == "known").then(|| XrefTarget {
            docname: "index".into(),
            anchor: "fixture-known".into(),
            title: "Known fixture object".into(),
        })
    }

    fn get_objects(&self) -> Vec<ObjectEntry> {
        vec![ObjectEntry {
            obj_type: "object".into(),
            name: "fixture-known".into(),
            docname: "index".into(),
            anchor: "fixture-known".into(),
        }]
    }

    fn clear_doc(&mut self, docname: &str) {
        self.cleared.push(docname.into());
    }

    fn snapshot_json(&self) -> serde_json::Value {
        serde_json::json!({
            "state": self.state,
            "cleared": self.cleared,
        })
    }

    fn restore_json(&mut self, data: &serde_json::Value) {
        self.state = data["state"].clone();
        self.cleared = data["cleared"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect();
    }
}

// ── construction ─────────────────────────────────────────────────────────────

#[test]
fn new_env_config_status_unset() {
    let env = make_env();
    assert_eq!(env.config_status, CONFIG_UNSET);
}

#[test]
fn new_env_all_docs_empty() {
    let env = make_env();
    assert!(env.all_docs.is_empty());
}

#[test]
fn new_env_paths() {
    let env = make_env();
    assert_eq!(env.srcdir.to_str().unwrap(), "/tmp/src");
    assert_eq!(env.doctreedir.to_str().unwrap(), "/tmp/doctrees");
}

#[test]
fn new_env_project_srcdir() {
    let env = make_env();
    assert_eq!(env.project.srcdir.to_str().unwrap(), "/tmp/src");
}

#[test]
fn dynamic_domains_resolve_index_and_persist_only_passive_json_state() {
    let mut env = make_env();
    env.custom_domains.insert(
        "fixture".into(),
        DynamicDomainHandle::new(Box::new(FixtureDynamicDomain {
            state: serde_json::json!({"generation": 2}),
            cleared: Vec::new(),
        })),
    );
    env.custom_domain_data
        .insert("untrusted-cache-key".into(), serde_json::json!({"active": true}));
    env.pending_xrefs.insert(
        "index".into(),
        vec![PendingXref {
            domain: "fixture".into(),
            reftype: "ref".into(),
            target: "known".into(),
            program: None,
            explicit_title: None,
            line: 1,
            shorten: false,
        }],
    );

    let resolved = env.resolve_references("index");
    assert!(matches!(
        resolved.as_slice(),
        [sphinxdocrs::domains::XrefResolution::Resolved { target, .. }]
            if target.anchor == "fixture-known"
    ));
    assert!(
        env.domain_objects()
            .iter()
            .any(|(domain, object)| domain == "fixture" && object.name == "fixture-known")
    );

    let persisted = env.to_persisted();
    assert_eq!(
        persisted.custom_domain_data["fixture"]["state"]["generation"],
        2
    );
    assert!(persisted.custom_domain_data.contains_key("untrusted-cache-key"));

    let mut fresh = make_env();
    fresh.custom_domains.insert(
        "fixture".into(),
        DynamicDomainHandle::new(Box::new(FixtureDynamicDomain {
            state: serde_json::Value::Null,
            cleared: Vec::new(),
        })),
    );
    fresh.apply_persisted(persisted);
    assert_eq!(
        fresh.custom_domains["fixture"].snapshot_json()["state"]["generation"],
        2
    );
    assert!(!fresh.custom_domains.contains_key("untrusted-cache-key"));
    fresh.remove_doc("index");
    assert_eq!(
        fresh.custom_domains["fixture"].snapshot_json()["cleared"],
        serde_json::json!(["index"])
    );
}

#[test]
fn source_snapshot_records_optional_metadata_only_when_present() {
    let mut env = make_env();
    let mut rust_snapshot = AnalysisSnapshot::new(
        SourceLanguage::Rust,
        "test-backend",
        "1",
        "/tmp/src",
        "rust-hash",
        Vec::new(),
        Vec::new(),
    );
    rust_snapshot.request_identity = "request-identity".into();
    rust_snapshot.provider_identity = "provider-identity".into();
    rust_snapshot.toolchain = Some("rustc test".into());
    env.note_source_snapshot("rust-api", rust_snapshot).unwrap();

    let rust_metadata = &env.domaindata["rust"];
    assert_eq!(rust_metadata["request_identity"], "request-identity");
    assert_eq!(rust_metadata["provider_identity"], "provider-identity");
    assert_eq!(rust_metadata["toolchain"], "rustc test");

    let lean_snapshot = AnalysisSnapshot::new(
        SourceLanguage::Lean,
        "test-backend",
        "1",
        "/tmp/src",
        "lean-hash",
        Vec::new(),
        Vec::new(),
    );
    env.note_source_snapshot("lean-api", lean_snapshot).unwrap();

    let lean_metadata = &env.domaindata["lean"];
    assert!(!lean_metadata.contains_key("request_identity"));
    assert!(!lean_metadata.contains_key("provider_identity"));
    assert!(!lean_metadata.contains_key("toolchain"));

    let mut invalid_snapshot = AnalysisSnapshot::new(
        SourceLanguage::Rust,
        "test-backend",
        "1",
        "/tmp/src",
        "invalid-hash",
        Vec::new(),
        Vec::new(),
    );
    invalid_snapshot.source_root.clear();
    let error = env
        .note_source_snapshot("invalid-api", invalid_snapshot)
        .unwrap_err();
    assert!(error.to_string().contains("empty source root"));
}

#[test]
fn source_snapshot_matches_request_checks_identity_and_input_hash() {
    let directory = TempDir::new().unwrap();
    let json_path = directory.path().join("rustdoc.json");
    std::fs::write(&json_path, "{}").unwrap();
    let mut request = SourceAnalysisRequest::new(directory.path());
    request.selected.push(json_path);
    let source_hash = source_input_hash(&request, SourceLanguage::Rust).unwrap();
    let mut snapshot = AnalysisSnapshot::new(
        SourceLanguage::Rust,
        "test-backend",
        "1",
        directory.path(),
        source_hash,
        Vec::new(),
        Vec::new(),
    );
    snapshot.request_identity = request.cache_identity();

    let mut env = make_env();
    env.note_source_snapshot("rust-api", snapshot).unwrap();

    assert!(env.source_snapshot_matches_request("rust-api", &request));
    assert!(!env.source_snapshot_matches_request("missing", &request));

    let mut changed_request = request.clone();
    changed_request.features.push("extra-feature".into());
    assert!(!env.source_snapshot_matches_request("rust-api", &changed_request));

    env.source_snapshots
        .get_mut("rust-api")
        .unwrap()
        .source_hash = "stale-hash".into();
    assert!(!env.source_snapshot_matches_request("rust-api", &request));

    env.source_snapshots
        .get_mut("rust-api")
        .unwrap()
        .request_identity
        .clear();
    assert!(!env.source_snapshot_matches_request("rust-api", &request));
}

#[cfg(feature = "notebooks")]
#[test]
fn parse_source_dispatches_notebook_formats_in_integration_target() {
    docutilsrs::notebook_parser::register_notebook_parser().unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "source_suffix",
        ConfigVal::Map(vec![(".ipynb".into(), ConfigVal::Str("notebook".into()))]),
    );
    let project = EnvProject::new("/tmp/src", &[(".ipynb", "notebook")]);
    let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
    let source = r##"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"cell_type":"markdown","id":"md-0","metadata":{},"source":"# Notebook title\n\nNotebook body.\n"}]}"##;

    let tree = env.parse_source("guide", source).unwrap();

    assert!(docutilsrs::pseudo_xml(&tree).contains("Notebook title"));

    let mut config = SphinxConfig::new_defaults();
    config.set(
        "source_suffix",
        ConfigVal::Map(vec![(".py".into(), ConfigVal::Str("py:percent".into()))]),
    );
    config.set("nb_input_format", ConfigVal::Str("py:percent".into()));
    config.set("nb_markdown_format", ConfigVal::Str("text".into()));
    let project = EnvProject::new("/tmp/src", &[(".py", "py:percent")]);
    let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
    let tree = env
        .parse_source("script", "# %%\nprint('script')\n")
        .unwrap();

    assert!(docutilsrs::pseudo_xml(&tree).contains("print('script')"));
}

// ── default settings ──────────────────────────────────────────────────────────

#[test]
fn default_settings_halt_level() {
    let s = default_settings();
    assert_eq!(s.get("halt_level").map(String::as_str), Some("5"));
}

#[test]
fn default_settings_input_encoding() {
    let s = default_settings();
    assert_eq!(
        s.get("input_encoding").map(String::as_str),
        Some("utf-8-sig")
    );
}

#[test]
fn default_settings_auto_id_prefix() {
    let s = default_settings();
    assert_eq!(s.get("auto_id_prefix").map(String::as_str), Some("id"));
}

// ── config status ─────────────────────────────────────────────────────────────

#[test]
fn config_status_new() {
    let mut env = make_env();
    env.set_config_status(CONFIG_NEW, "new config");
    assert_eq!(env.config_status, CONFIG_NEW);
    assert_eq!(env.config_status_label(), "new config");
    assert_eq!(env.config_status_extra, "new config");
}

#[test]
fn config_status_changed() {
    let mut env = make_env();
    env.set_config_status(CONFIG_CHANGED, "");
    assert_eq!(env.config_status_label(), "config changed");
}

#[test]
fn config_status_extensions_changed() {
    let mut env = make_env();
    env.set_config_status(CONFIG_EXTENSIONS_CHANGED, "");
    assert_eq!(env.config_status_label(), "extensions changed");
}

#[test]
fn config_status_ok() {
    let mut env = make_env();
    env.set_config_status(CONFIG_OK, "");
    assert_eq!(env.config_status_label(), "config OK");
}

// ── document tracking ─────────────────────────────────────────────────────────

#[test]
fn record_and_check_doc_read() {
    let mut env = make_env();
    assert!(!env.is_doc_read("index"));
    env.record_doc_read("index", 1_000_000);
    assert!(env.is_doc_read("index"));
    assert!(!env.is_doc_read("api/module"));
}

#[test]
fn record_multiple_docs() {
    let mut env = make_env();
    env.record_doc_read("index", 100);
    env.record_doc_read("guide/intro", 200);
    assert_eq!(env.all_docs.len(), 2);
}

// ── titles ────────────────────────────────────────────────────────────────────

#[test]
fn set_and_get_title() {
    let mut env = make_env();
    env.set_title("index", "Welcome");
    assert_eq!(env.get_title("index"), Some("Welcome"));
}

#[test]
fn get_title_missing_returns_none() {
    let env = make_env();
    assert!(env.get_title("nonexistent").is_none());
}

// ── dependencies ─────────────────────────────────────────────────────────────

#[test]
fn note_dependency_single() {
    let mut env = make_env();
    env.note_dependency("index", "includes/header.rst");
    assert!(env.dependencies["index"].contains("includes/header.rst"));
}

#[test]
fn note_dependency_multiple() {
    let mut env = make_env();
    env.note_dependency("index", "a.rst");
    env.note_dependency("index", "b.rst");
    assert_eq!(env.dependencies["index"].len(), 2);
}

// ── temp_data / ref_context ───────────────────────────────────────────────────

#[test]
fn clear_temp_data_clears_both_maps() {
    let mut env = make_env();
    env.temp_data.insert("key".into(), "val".into());
    env.ref_context.insert("module".into(), "os".into());
    env.clear_temp_data();
    assert!(env.temp_data.is_empty());
    assert!(env.ref_context.is_empty());
}

// ── toc / domain maps start empty ─────────────────────────────────────────────

#[test]
fn toc_num_entries_empty() {
    let env = make_env();
    assert!(env.toc_num_entries.is_empty());
}

#[test]
fn glob_toctrees_empty() {
    let env = make_env();
    assert!(env.glob_toctrees.is_empty());
}

#[test]
fn domaindata_empty() {
    let env = make_env();
    assert!(env.domaindata.is_empty());
}

#[test]
fn found_docs_delegates_to_project() {
    let env = make_env();
    // project.docnames starts empty
    assert!(env.found_docs().is_empty());
}

// ── config wiring ─────────────────────────────────────────────────────────────

#[test]
fn env_carries_config_language() {
    let mut config = SphinxConfig::new_defaults();
    use sphinxdocrs::config::ConfigVal;
    config.set("language", ConfigVal::Str("de".into()));
    let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
    assert_eq!(env.config.language(), "de");
}

// ── H2: read/write pipeline ───────────────────────────────────────────────────
//
// `find_files` (H2a), doctree store round trip (H2b), `read_all` (H2c),
// `get_and_resolve_doctree` (H2e) and `check_consistency` (H2f).

/// Build a `BuildEnvironment` backed by real temp directories containing
/// `files` (docname → RST source), returning the srcdir/doctreedir
/// `TempDir` guards alongside the env so callers can inspect the
/// filesystem after `find_files`/`read_all` run.
fn make_disk_env(files: &[(&str, &str)]) -> (TempDir, TempDir, BuildEnvironment) {
    let src = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    for (docname, source) in files {
        let path = src.path().join(format!("{docname}.rst"));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, source).unwrap();
    }
    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project, src.path(), doctrees.path());
    (src, doctrees, env)
}

#[test]
fn find_files_discovers_rst_docs() {
    let (_src, _dt, mut env) =
        make_disk_env(&[("index", "Home\n====\n"), ("guide/intro", "Intro\n=====\n")]);
    env.find_files().unwrap();
    let mut docs: Vec<String> = env.found_docs().iter().cloned().collect();
    docs.sort();
    assert_eq!(docs, vec!["guide/intro".to_string(), "index".to_string()]);
}

#[test]
fn find_files_keeps_one_docname_when_suffixes_collide() {
    let src = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(src.path().join("guide.rst"), "Guide\n=====\n").unwrap();
    std::fs::write(src.path().join("guide.rst.txt"), "Guide\n=====\n").unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "source_suffix",
        ConfigVal::Map(vec![
            (".rst".into(), ConfigVal::Str("restructuredtext".into())),
            (".rst.txt".into(), ConfigVal::Str("myst".into())),
        ]),
    );
    let project = EnvProject::new(
        src.path(),
        &[(".rst", "restructuredtext"), (".rst.txt", "myst")],
    );
    let mut env = BuildEnvironment::new(config, project, src.path(), doctrees.path());

    env.find_files().unwrap();

    assert_eq!(env.found_docs().len(), 1);
    assert!(env.found_docs().contains("guide"));
}

#[test]
fn find_files_respects_exclude_patterns() {
    let (_src, _dt, mut env) =
        make_disk_env(&[("index", "Home\n====\n"), ("_drafts/wip", "Draft\n=====\n")]);
    use sphinxdocrs::config::ConfigVal;
    env.config.set(
        "exclude_patterns",
        ConfigVal::List(vec![ConfigVal::Str("_drafts/**".into())]),
    );
    env.find_files().unwrap();
    let docs: Vec<String> = env.found_docs().iter().cloned().collect();
    assert_eq!(docs, vec!["index".to_string()]);
}

#[test]
fn doc2path_resolves_discovered_docname() {
    let (src, _dt, mut env) = make_disk_env(&[("index", "Home\n====\n")]);
    env.find_files().unwrap();
    assert_eq!(env.doc2path("index"), src.path().join("index.rst"));
}

#[test]
fn store_and_get_doctree_round_trips() {
    let (_src, _dt, env) = make_disk_env(&[("index", "Title\n=====\n\nBody text.\n")]);
    let tree = env.parse_doc("index").unwrap();
    env.store_doctree("index", &tree).unwrap();
    assert!(env.has_stored_doctree("index"));
    let restored = env.get_doctree("index").unwrap();
    assert_eq!(
        restored.node(restored.root()).children.len(),
        tree.node(tree.root()).children.len()
    );
}

#[test]
fn get_doctree_missing_errors() {
    let (_src, _dt, env) = make_disk_env(&[]);
    assert!(!env.has_stored_doctree("nope"));
    assert!(env.get_doctree("nope").is_err());
}

#[test]
fn get_and_resolve_doctree_delegates_to_store() {
    let (_src, _dt, env) = make_disk_env(&[("index", "Title\n=====\n")]);
    let tree = env.parse_doc("index").unwrap();
    env.store_doctree("index", &tree).unwrap();
    assert!(env.get_and_resolve_doctree("index").is_ok());
}

#[test]
fn read_all_parses_and_stores_every_doc() {
    let (_src, _dt, mut env) = make_disk_env(&[
        ("index", "Welcome\n=======\n\nHello.\n"),
        ("about", "About\n=====\n\nInfo.\n"),
    ]);
    env.find_files().unwrap();
    let read = env.read_all().unwrap();
    assert_eq!(read, vec!["about".to_string(), "index".to_string()]);
    assert!(env.is_doc_read("index"));
    assert!(env.is_doc_read("about"));
    assert!(env.has_stored_doctree("index"));
    assert!(env.has_stored_doctree("about"));
    assert_eq!(env.get_title("index"), Some("Welcome"));
    assert_eq!(env.get_title("about"), Some("About"));
}

#[test]
fn resolve_xref_nodes_resolves_doc_pending_xref() {
    let (_src, _dt, mut env) = make_disk_env(&[
        (
            "index",
            "Welcome\n=======\n\nSee :doc:`about` or :doc:`/about`.\n",
        ),
        ("about", "About Us\n========\n\nInfo.\n"),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    let html = docutilsrs::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(
        html.contains("<a class=\"reference internal\" href=\"about.html\"><span class=\"doc\">About Us</span></a>"),
        "HTML output: {html}"
    );
}

#[test]
fn resolve_xref_nodes_resolves_program_option_alias() {
    let (_src, _dt, mut env) = make_disk_env(&[(
        "index",
        "Options\n=======\n\n.. program:: sphinx-apidoc\n\n.. option:: -F, --full\n\n   Generate a full project.\n\nSee :option:`--full`.\n",
    )]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let html = docutilsrs::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(
        html.contains(
            "<a class=\"reference internal\" href=\"#cmdoption-sphinx-apidoc-F\"><span class=\"std std-option\">--full</span></a>"
        ),
        "HTML output: {html}"
    );
}

#[test]
fn resolve_xref_nodes_resolves_nested_rst_directive_option() {
    let source = "\
.. rst:directive:: doctest

   .. rst:directive:option:: trim-doctest-flags
                              no-trim-doctest-flags

See :rst:dir:`doctest:no-trim-doctest-flags`.
";
    let (_src, _dt, mut env) = make_disk_env(&[("index", source)]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let html = docutilsrs::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(
        html.contains("href=\"#directive-option-doctest-no-trim-doctest-flags\""),
        "HTML output: {html}"
    );
}

#[test]
fn read_all_persists_resolved_pending_xrefs() {
    let (_src, _dt, mut env) = make_disk_env(&[
        ("index", "Welcome\n=======\n\nSee :doc:`about`.\n"),
        ("about", "About Us\n========\n\nInfo.\n"),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            tree.node(id).kind,
            docutilsrs::doctree::NodeKind::Reference { .. }
        )),
        "read_all should persist resolved references before rendering"
    );
    assert!(!(0..tree.nodes_len()).any(|id| matches!(
        tree.node(id).kind,
        docutilsrs::doctree::NodeKind::PendingXref { .. }
    )));
}

#[test]
fn read_all_notes_toctree_and_include_dependencies() {
    let (_src, _dt, mut env) = make_disk_env(&[
        (
            "index",
            ".. toctree::\n\n   about\n   guide/intro\n\n.. include:: shared.rst\n",
        ),
        ("about", "About\n=====\n"),
        ("guide/intro", "Intro\n=====\n"),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    assert_eq!(env.toc_num_entries.get("index"), Some(&2));
    assert!(env.dependencies["index"].contains("shared.rst"));
}

#[test]
fn check_consistency_flags_orphan_docs() {
    let (_src, _dt, mut env) = make_disk_env(&[
        ("index", ".. toctree::\n\n   about\n"),
        ("about", "About\n=====\n"),
        ("orphan", "Orphan\n======\n"),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let warnings = env.check_consistency();
    assert!(warnings.iter().any(|w| w.contains("orphan")));
    assert!(!warnings.iter().any(|w| w.contains("index:")));
    assert!(!warnings.iter().any(|w| w.contains("about:")));
}

#[test]
fn check_consistency_empty_when_all_docs_in_toctree() {
    let (_src, _dt, mut env) = make_disk_env(&[
        ("index", ".. toctree::\n\n   about\n"),
        ("about", "About\n=====\n"),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    assert!(env.check_consistency().is_empty());
}

#[test]
fn read_all_notes_existing_rst_include_and_literalinclude_and_suppresses_orphan_warning() {
    let (_src, _dt, mut env) = make_disk_env(&[
        ("index", ".. toctree::\n\n   guide/page\n"),
        (
            "guide/page",
            "Guide\n=====\n\n.. include:: partial.rst\n\n.. literalinclude:: code.rs\n",
        ),
        ("guide/partial", "Included body.\n"),
    ]);
    std::fs::write(env.srcdir.join("guide/code.rs"), "fn main() {}\n").unwrap();
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert!(env.dependencies["guide/page"].contains("guide/partial.rst"));
    assert!(env.dependencies["guide/page"].contains("guide/code.rs"));
    assert!(env.included["guide/page"].contains("guide/partial"));
    assert!(env.check_consistency().is_empty());
}

#[test]
fn myst_include_invalidates_including_document_incrementally_on_rebuild() {
    use sphinxdocrs::application::SphinxApp;
    use std::collections::HashMap;
    use std::time::{Duration, SystemTime};

    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctreedir = tmp.path().join("doctrees");
    std::fs::create_dir_all(&srcdir).unwrap();

    std::fs::write(
        srcdir.join("conf.py"),
        "project = 'Test'\nsource_suffix = {'.md': 'myst'}\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("index.md"),
        "# Index\n\n```{toctree}\nsg\n```\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("sphinxgrep.md"),
        "# sphinxgrep\n\nOriginal option text.\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("sg.md"),
        "# sg\n\n```{include} sphinxgrep.md\n:start-after: # sphinxgrep\n```\n",
    )
    .unwrap();

    let mut app1 = SphinxApp::new(&srcdir, &outdir, &doctreedir, "html", HashMap::new()).unwrap();
    app1.build().unwrap();

    let sg_html_1 = std::fs::read_to_string(outdir.join("sg.html")).unwrap();
    assert!(sg_html_1.contains("Original option text."));
    {
        let env = app1.env.borrow();
        assert!(env.dependencies["sg"].contains("sphinxgrep.md"));
        assert!(env.included["sg"].contains("sphinxgrep"));
        // `sphinxgrep` is not in index's toctree, but is included by `sg`, so no toc.not_included warning.
        assert!(app1.warnings.is_empty(), "warnings: {:?}", app1.warnings);
    }

    // Update only `sphinxgrep.md` with a strictly newer mtime; leave `sg.md` untouched.
    std::fs::write(
        srcdir.join("sphinxgrep.md"),
        "# sphinxgrep\n\nUpdated option text.\n",
    )
    .unwrap();
    let future = SystemTime::now() + Duration::from_secs(10);
    std::fs::File::options()
        .write(true)
        .open(srcdir.join("sphinxgrep.md"))
        .unwrap()
        .set_modified(future)
        .unwrap();

    let mut app2 = SphinxApp::new(&srcdir, &outdir, &doctreedir, "html", HashMap::new()).unwrap();
    app2.build().unwrap();

    let sg_html_2 = std::fs::read_to_string(outdir.join("sg.html")).unwrap();
    assert!(
        sg_html_2.contains("Updated option text."),
        "sg.html was not rebuilt incrementally after included sphinxgrep.md changed:\n{sg_html_2}"
    );
    assert!(
        app2.debug_messages()
            .iter()
            .any(|msg| msg.contains("'sg' is outdated due to dependency")),
        "expected dependency outdated log for sg, got: {:?}",
        app2.debug_messages()
    );
}

#[test]
fn latex_input_and_listing_invalidate_including_document_incrementally_on_rebuild() {
    use sphinxdocrs::application::SphinxApp;
    use std::collections::HashMap;
    use std::time::{Duration, SystemTime};

    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctreedir = tmp.path().join("doctrees");
    std::fs::create_dir_all(&srcdir).unwrap();

    std::fs::write(
        srcdir.join("conf.py"),
        "project = 'TestTex'\nsource_suffix = {'.rst': 'restructuredtext', '.tex': 'latex'}\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("index.rst"),
        "Root\n====\n\n.. toctree::\n\n   book\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("chapter.tex"),
        "\\section{Chapter}\nInitial LaTeX chapter.\n",
    )
    .unwrap();
    std::fs::write(srcdir.join("snippet.rs"), "fn alpha() {}\n").unwrap();
    std::fs::write(
        srcdir.join("book.tex"),
        "\\title{Book}\n\\include{chapter}\n\\lstinputlisting[language=Rust]{snippet.rs}\n",
    )
    .unwrap();

    let mut app1 = SphinxApp::new(&srcdir, &outdir, &doctreedir, "html", HashMap::new()).unwrap();
    app1.build().unwrap();

    let book_html_1 = std::fs::read_to_string(outdir.join("book.html")).unwrap();
    assert!(book_html_1.contains("Initial LaTeX chapter."));
    assert!(book_html_1.contains("fn alpha() {}"));
    {
        let env = app1.env.borrow();
        assert!(env.dependencies["book"].contains("chapter.tex"));
        assert!(env.dependencies["book"].contains("snippet.rs"));
        assert!(env.included["book"].contains("chapter"));
        assert!(app1.warnings.is_empty(), "warnings: {:?}", app1.warnings);
    }

    // Update only `chapter.tex` with a newer mtime; leave `book.tex` untouched.
    std::fs::write(
        srcdir.join("chapter.tex"),
        "\\section{Chapter}\nUpdated LaTeX chapter.\n",
    )
    .unwrap();
    let future = SystemTime::now() + Duration::from_secs(10);
    std::fs::File::options()
        .write(true)
        .open(srcdir.join("chapter.tex"))
        .unwrap()
        .set_modified(future)
        .unwrap();

    let mut app2 = SphinxApp::new(&srcdir, &outdir, &doctreedir, "html", HashMap::new()).unwrap();
    app2.build().unwrap();

    let book_html_2 = std::fs::read_to_string(outdir.join("book.html")).unwrap();
    assert!(
        book_html_2.contains("Updated LaTeX chapter."),
        "book.html was not rebuilt incrementally after included chapter.tex changed:\n{book_html_2}"
    );
    assert!(
        app2.debug_messages()
            .iter()
            .any(|msg| msg.contains("'book' is outdated due to dependency")),
        "expected dependency outdated log for book, got: {:?}",
        app2.debug_messages()
    );
}

#[test]
fn rst_include_ignores_code_blocks_and_normalizes_parent_relative_missing_paths() {
    let (_src, _dt, mut env) = make_disk_env(&[
        ("index", ".. toctree::\n\n   sub/page\n"),
        (
            "sub/page",
            "Page\n====\n\n.. code-block:: rst\n\n   .. include:: example_only.rst\n\n.. include:: ../missing_shared.rst\n",
        ),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let deps = &env.dependencies["sub/page"];
    assert!(
        !deps.iter().any(|d| d.contains("example_only.rst")),
        "{deps:?}"
    );
    assert!(deps.contains("missing_shared.rst"), "{deps:?}");
}

#[test]
fn smartquotes_preserve_double_dashes_in_myst_and_rst_option_roles() {
    use sphinxdocrs::config::ConfigVal;

    let src = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("cli.md"),
        "# CLI\n\nUse {option}`--header-rows` with {program}`sphinx-build-rs` and {file}`foo--bar` -- prose.\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("guide.rst"),
        "Guide\n=====\n\nPass :option:`--header-rows` and :file:`foo--bar` -- prose.\n",
    )
    .unwrap();

    let mut config = SphinxConfig::new_defaults();
    config.set(
        "source_suffix",
        ConfigVal::Map(
            [
                (
                    ".rst".to_string(),
                    ConfigVal::Str("restructuredtext".into()),
                ),
                (".md".to_string(), ConfigVal::Str("myst".into())),
            ]
            .into_iter()
            .collect(),
        ),
    );
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext"), (".md", "myst")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), dt.path());

    env.find_files().unwrap();
    env.read_all().unwrap();

    let md_tree = env.get_doctree("cli").unwrap();
    let md_man = docutilsrs::manpage(
        &md_tree,
        &docutilsrs::cli::ManOptions::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(md_man.contains(r"\fB\-\-header\-rows\fR"), "{md_man}");
    assert!(md_man.contains(r"\fIfoo\-\-bar\fR"), "{md_man}");
    assert!(md_man.contains("— prose."), "{md_man}");

    let rst_tree = env.get_doctree("guide").unwrap();
    let rst_man = docutilsrs::manpage(
        &rst_tree,
        &docutilsrs::cli::ManOptions::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(rst_man.contains(r"\-\-header\-rows"), "{rst_man}");
    assert!(rst_man.contains(r"foo\-\-bar"), "{rst_man}");
    assert!(rst_man.contains("— prose."), "{rst_man}");
}

#[test]
fn smartquotes_preserve_double_dashes_in_latex_verbatim_and_myst_raw_latex() {
    use sphinxdocrs::config::ConfigVal;

    let src = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    std::fs::write(src.path().join("flags.txt"), "--verbatim-flag\n").unwrap();
    std::fs::write(
        src.path().join("paper.tex"),
        concat!(
            "\\title{TeX Paper}\n",
            "\\section{CLI}\n",
            "Prose -- dash.\n\n",
            "\\begin{verbatim}\n--header-rows\n\\end{verbatim}\n\n",
            "\\begin{lstlisting}\n--output-dir\n\\end{lstlisting}\n\n",
            "\\VerbatimInput{flags.txt}\n",
        ),
    )
    .unwrap();
    std::fs::write(
        src.path().join("myst_raw.md"),
        concat!(
            "# MyST LaTeX\n\n",
            "Inline $a--b$ and prose -- dash.\n\n",
            "```{eval-rst}\n",
            ".. raw:: latex\n\n",
            "   % --keep-raw-dash\n",
            "   \\textbf{--raw-flag}\n",
            "```\n",
        ),
    )
    .unwrap();

    let mut config = SphinxConfig::new_defaults();
    config.set(
        "source_suffix",
        ConfigVal::Map(
            [
                (
                    ".rst".to_string(),
                    ConfigVal::Str("restructuredtext".into()),
                ),
                (".md".to_string(), ConfigVal::Str("myst".into())),
                (".tex".to_string(), ConfigVal::Str("latex".into())),
            ]
            .into_iter()
            .collect(),
        ),
    );
    let project = EnvProject::new(
        src.path(),
        &[
            (".rst", "restructuredtext"),
            (".md", "myst"),
            (".tex", "latex"),
        ],
    );
    let mut env = BuildEnvironment::new(config, project, src.path(), dt.path());

    env.find_files().unwrap();
    env.read_all().unwrap();

    let tex_tree = env.get_doctree("paper").unwrap();
    let tex_xml = docutilsrs::to_xml(&tex_tree);
    assert!(tex_xml.contains("Prose — dash."), "{tex_xml}");
    assert!(tex_xml.contains("--header-rows"), "{tex_xml}");
    assert!(tex_xml.contains("--output-dir"), "{tex_xml}");
    assert!(tex_xml.contains("--verbatim-flag"), "{tex_xml}");
    assert!(!tex_xml.contains("—header-rows"), "{tex_xml}");
    assert!(!tex_xml.contains("—output-dir"), "{tex_xml}");
    assert!(!tex_xml.contains("—verbatim-flag"), "{tex_xml}");

    let md_tree = env.get_doctree("myst_raw").unwrap();
    let md_xml = docutilsrs::to_xml(&md_tree);
    assert!(md_xml.contains("prose — dash."), "{md_xml}");
    assert!(md_xml.contains("a--b"), "{md_xml}");
    assert!(md_xml.contains("--keep-raw-dash"), "{md_xml}");
    assert!(md_xml.contains("--raw-flag"), "{md_xml}");
    assert!(!md_xml.contains("—raw-flag"), "{md_xml}");
}

#[test]
fn toctree_and_yaml_toc_resolve_tex_and_latex_source_suffixes() {
    use sphinxdocrs::config::ConfigVal;

    let src = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("_toc.yml"),
        concat!(
            "root: index\n",
            "chapters:\n",
            "  - file: paper.tex\n",
            "    title: Paper Title\n",
            "  - file: notes.latex\n",
            "    title: Notes Title\n",
        ),
    )
    .unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Root\n====\n\n.. toctreeyml::\n",
    )
    .unwrap();
    std::fs::write(src.path().join("paper.tex"), "\\title{Paper}\nBody.\n").unwrap();
    std::fs::write(src.path().join("notes.latex"), "\\title{Notes}\nBody.\n").unwrap();

    let mut config = SphinxConfig::new_defaults();
    config.set(
        "source_suffix",
        ConfigVal::Map(
            [
                (
                    ".rst".to_string(),
                    ConfigVal::Str("restructuredtext".into()),
                ),
                (".tex".to_string(), ConfigVal::Str("latex".into())),
                (".latex".to_string(), ConfigVal::Str("latex".into())),
            ]
            .into_iter()
            .collect(),
        ),
    );
    let project = EnvProject::new(
        src.path(),
        &[
            (".rst", "restructuredtext"),
            (".tex", "latex"),
            (".latex", "latex"),
        ],
    );
    let mut env = BuildEnvironment::new(config, project, src.path(), dt.path());

    env.find_files().unwrap();
    env.read_all().unwrap();

    assert_eq!(
        env.toctree_includes.get("index"),
        Some(&vec![
            "index".to_string(),
            "paper".to_string(),
            "notes".to_string(),
        ])
    );
    assert_eq!(
        env.longtitles.get("paper").map(String::as_str),
        Some("Paper Title")
    );
    assert_eq!(
        env.longtitles.get("notes").map(String::as_str),
        Some("Notes Title")
    );
    assert!(
        env.check_consistency().is_empty(),
        "{:?}",
        env.check_consistency()
    );
}

#[test]
fn latex_yaml_frontmatter_and_begin_toctree_integrate_with_sphinx_build() {
    use sphinxdocrs::application::SphinxApp;
    use std::collections::HashMap;

    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctreedir = tmp.path().join("doctrees");
    std::fs::create_dir_all(srcdir.join("chapters")).unwrap();

    std::fs::write(
        srcdir.join("conf.py"),
        "project = 'TeXBook'\nroot_doc = 'index'\nsource_suffix = {'.tex': 'latex', '.latex': 'latex'}\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("index.tex"),
        concat!(
            "% ---\n",
            "% title: Book Index\n",
            "% author:\n",
            "%   - Ada Lovelace\n",
            "%   - Alan Turing\n",
            "% category: reference\n",
            "% ---\n",
            "\\section{Overview}\n",
            "Welcome.\n\n",
            "\\begin{toctree}[maxdepth=2, caption=Chapters]\n",
            "Custom Intro <chapters/intro.tex>\n",
            "chapters/proofs.latex\n",
            "\\end{toctree}\n\n",
            "\\begin{toctree}\n",
            ":hidden:\n",
            "chapters/appendix.tex\n",
            "\\end{toctree}\n",
        ),
    )
    .unwrap();
    std::fs::write(
        srcdir.join("chapters/intro.tex"),
        "---\ntitle: Introduction\ndate: 2026-12-11\n---\n\\section{Intro}\nBody.\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("chapters/proofs.latex"),
        "\\title{Proofs}\n\\section{Lemmas}\nBody.\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("chapters/appendix.tex"),
        "\\title{Appendix}\n\\section{Extra}\nHidden.\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("standalone.tex"),
        "% ---\n% title: Standalone Note\n% orphan: true\n% ---\n\\section{Note}\nOrphan ok.\n",
    )
    .unwrap();

    let mut app = SphinxApp::new(&srcdir, &outdir, &doctreedir, "html", HashMap::new()).unwrap();
    app.build().unwrap();

    {
        let env = app.env.borrow();
        assert_eq!(env.get_title("index"), Some("Book Index"));
        assert_eq!(env.get_title("chapters/intro"), Some("Introduction"));
        assert_eq!(env.get_title("standalone"), Some("Standalone Note"));
        assert_eq!(
            env.metadata["index"].get("author").map(String::as_str),
            Some("Ada Lovelace, Alan Turing")
        );
        assert_eq!(
            env.metadata["index"].get("category").map(String::as_str),
            Some("reference")
        );
        assert_eq!(
            env.metadata["chapters/intro"]
                .get("date")
                .map(String::as_str),
            Some("2026-12-11")
        );
        assert_eq!(
            env.toctree_includes.get("index"),
            Some(&vec![
                "chapters/intro".to_string(),
                "chapters/proofs".to_string(),
            ])
        );
        assert_eq!(
            env.hidden_toctree_includes.get("index"),
            Some(&vec!["chapters/appendix".to_string()])
        );
        assert_eq!(
            env.longtitles.get("chapters/intro").map(String::as_str),
            Some("Custom Intro")
        );
        assert!(app.warnings.is_empty(), "warnings: {:?}", app.warnings);
    }

    let index_html = std::fs::read_to_string(outdir.join("index.html")).unwrap();
    let body_html = index_html
        .split("<div class=\"sphinxsidebar\"")
        .next()
        .unwrap();
    assert!(
        body_html.contains("toctree-wrapper compound"),
        "{index_html}"
    );
    assert!(body_html.contains("Custom Intro"), "{index_html}");
    assert!(body_html.contains("chapters/proofs.html"), "{index_html}");
    assert!(
        !body_html.contains("chapters/appendix.html"),
        "{index_html}"
    );
    assert!(
        index_html.contains("chapters/appendix.html"),
        "{index_html}"
    );
}

#[test]
fn source_role_and_rust_autodoc_viewcode_emit_line_and_symbol_anchors() {
    use sphinxdocrs::application::SphinxApp;
    use std::collections::HashMap;

    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let src_code = root.join("src");
    let docs = root.join("docs");
    let outdir = root.join("out");
    let doctrees = root.join("doctrees");
    std::fs::create_dir_all(&src_code).unwrap();
    std::fs::create_dir_all(&docs).unwrap();

    // Mark workspace root so `workspace_root_for_source_links` resolves relative paths under `root`.
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
    std::fs::write(
        src_code.join("demo.rs"),
        concat!(
            "//! Demo module docs.\n\n",
            "/// Public helper function.\n",
            "pub fn helper(x: i32) -> i32 {\n",
            "    x + 1\n",
            "}\n\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    #[test]\n",
            "    fn helper_works() {\n",
            "        assert_eq!(super::helper(1), 2);\n",
            "    }\n",
            "}\n",
        ),
    )
    .unwrap();
    std::fs::write(
        docs.join("conf.py"),
        concat!(
            "project = 'Demo'\n",
            "extensions = ['sphinx.ext.autodoc', 'sphinx.ext.viewcode']\n",
            "source_suffix = {'.md': 'myst', '.rst': 'restructuredtext'}\n",
        ),
    )
    .unwrap();
    std::fs::write(
        docs.join("index.md"),
        concat!(
            "# Demo Docs\n\n",
            "```{toctree}\n",
            "api\n",
            "```\n\n",
            "See {rust:func}`demo::helper`, ",
            "{source}`helper lines <src/demo.rs#L4-6>`, and ",
            "{source}`src/demo.rs#helper_works`.\n",
        ),
    )
    .unwrap();
    std::fs::write(
        docs.join("api.md"),
        concat!(
            "# API\n\n",
            "```{eval-rst}\n",
            ".. rust:module:: demo\n",
            "   :source: ../src/demo.rs\n",
            "```\n",
        ),
    )
    .unwrap();

    let mut app = SphinxApp::new(&docs, &outdir, &doctrees, "html", HashMap::new()).unwrap();
    app.build().unwrap();

    let index_html = std::fs::read_to_string(outdir.join("index.html")).unwrap();
    assert!(
        index_html.contains("href=\"api.html#rust-function-demo-helper\""),
        "{index_html}"
    );
    assert!(
        index_html.contains("href=\"_sources/src/demo.rs.html#L4-L6\""),
        "{index_html}"
    );
    assert!(
        index_html.contains("href=\"_sources/src/demo.rs.html#helper_works\""),
        "{index_html}"
    );

    let view_source_html =
        std::fs::read_to_string(outdir.join("_sources/src/demo.rs.html")).unwrap();
    assert!(view_source_html.contains("id=\"L4\""), "{view_source_html}");
    assert!(view_source_html.contains("id=\"L6\""), "{view_source_html}");
    assert!(
        view_source_html.contains("id=\"helper\""),
        "{view_source_html}"
    );
    assert!(
        view_source_html.contains("id=\"helper_works\""),
        "{view_source_html}"
    );
    assert!(
        view_source_html.contains("highlightRange"),
        "{view_source_html}"
    );

    let api_html = std::fs::read_to_string(outdir.join("api.html")).unwrap();
    assert!(
        api_html.contains("href=\"_modules/demo.html#helper\""),
        "{api_html}"
    );

    let viewcode_html = std::fs::read_to_string(outdir.join("_modules/demo.html")).unwrap();
    assert!(viewcode_html.contains("id=\"helper\""), "{viewcode_html}");
    assert!(viewcode_html.contains("id=\"L4\""), "{viewcode_html}");
}

#[test]
fn file_insertion_and_raw_disabled_flags_are_enforced_across_rst_myst_and_latex() {
    use sphinxdocrs::application::SphinxApp;
    use std::collections::HashMap;

    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctrees = tmp.path().join("doctrees");
    std::fs::create_dir_all(&srcdir).unwrap();

    std::fs::write(srcdir.join("secret_rst.rst"), "SECRET_RST_TEXT\n").unwrap();
    std::fs::write(srcdir.join("secret_code.rs"), "fn secret_fn() {}\n").unwrap();
    std::fs::write(srcdir.join("secret_md.md"), "SECRET_MD_TEXT\n").unwrap();
    std::fs::write(srcdir.join("secret_tex.tex"), "SECRET_TEX_TEXT\n").unwrap();
    std::fs::write(
        srcdir.join("_toc.yml"),
        "format: jb-book\nroot: index\nchapters:\n  - file: secret_rst\n",
    )
    .unwrap();
    std::fs::write(
        srcdir.join("conf.py"),
        concat!(
            "project = 'Security Test'\n",
            "extensions = []\n",
            "file_insertion_enabled = False\n",
            "raw_enabled = False\n",
            "source_suffix = {\n",
            "    '.rst': 'restructuredtext',\n",
            "    '.md': 'myst',\n",
            "    '.tex': 'latex',\n",
            "}\n",
        ),
    )
    .unwrap();
    std::fs::write(
        srcdir.join("index.rst"),
        concat!(
            "Index\n=====\n\n",
            ".. toctree::\n\n   page_rst\n   page_myst\n   page_tex\n",
        ),
    )
    .unwrap();
    std::fs::write(
        srcdir.join("page_rst.rst"),
        concat!(
            "RST Page\n========\n\n",
            ".. include:: secret_rst.rst\n\n",
            ".. literalinclude:: secret_code.rs\n\n",
            ".. toctreeyml:: _toc.yml\n\n",
            ".. raw:: html\n\n   <div id=\"evil-rst\">raw</div>\n\n",
            "Inline :raw:`<span id=\"evil-role\">r</span>`.\n",
        ),
    )
    .unwrap();
    std::fs::write(
        srcdir.join("page_myst.md"),
        concat!(
            "# MyST Page\n\n",
            "```{include} secret_md.md\n```\n\n",
            "<div id=\"evil-myst-html\">raw</div>\n\n",
            "Inline {raw}`<span>r</span>`.\n\n",
            "```{eval-rst}\n.. include:: secret_rst.rst\n\n.. raw:: html\n\n   <div id=\"evil-eval\">x</div>\n```\n",
        ),
    )
    .unwrap();
    std::fs::write(
        srcdir.join("page_tex.tex"),
        concat!(
            "\\title{TeX Page}\n",
            "\\section{Body}\n",
            "\\input{secret_tex}\n",
            "\\lstinputlisting{secret_code.rs}\n",
            "\\VerbatimInput{secret_code.rs}\n",
        ),
    )
    .unwrap();

    let mut app = SphinxApp::new(&srcdir, &outdir, &doctrees, "html", HashMap::new()).unwrap();
    app.build().unwrap();

    let rst_html = std::fs::read_to_string(outdir.join("page_rst.html")).unwrap();
    assert!(!rst_html.contains("SECRET_RST_TEXT"), "{rst_html}");
    assert!(!rst_html.contains("secret_fn"), "{rst_html}");
    assert!(!rst_html.contains("evil-rst"), "{rst_html}");
    assert!(!rst_html.contains("<span id=\"evil-role\">"), "{rst_html}");
    assert!(rst_html.contains("toctreeyml"), "{rst_html}");
    assert!(rst_html.contains("file insertion disabled"), "{rst_html}");

    let myst_html = std::fs::read_to_string(outdir.join("page_myst.html")).unwrap();
    assert!(!myst_html.contains("SECRET_MD_TEXT"), "{myst_html}");
    assert!(!myst_html.contains("SECRET_RST_TEXT"), "{myst_html}");
    assert!(!myst_html.contains("evil-myst-html"), "{myst_html}");
    assert!(!myst_html.contains("evil-eval"), "{myst_html}");

    let tex_html = std::fs::read_to_string(outdir.join("page_tex.html")).unwrap();
    assert!(!tex_html.contains("SECRET_TEX_TEXT"), "{tex_html}");
    assert!(!tex_html.contains("secret_fn"), "{tex_html}");

    let rst_xml = docutilsrs::pseudo_xml(&app.env.borrow().get_doctree("page_rst").unwrap());
    assert!(
        rst_xml.contains("include") && rst_xml.contains("directive disabled."),
        "{rst_xml}"
    );
    assert!(
        rst_xml.contains("literalinclude") && rst_xml.contains("directive disabled."),
        "{rst_xml}"
    );
    assert!(
        rst_xml.contains("raw") && rst_xml.contains("directive disabled."),
        "{rst_xml}"
    );
    assert!(
        rst_xml.contains("raw (and derived) roles disabled"),
        "{rst_xml}"
    );

    let myst_xml = docutilsrs::pseudo_xml(&app.env.borrow().get_doctree("page_myst").unwrap());
    assert!(
        myst_xml.contains("include") && myst_xml.contains("directive disabled."),
        "{myst_xml}"
    );
    assert!(myst_xml.contains("HTML disabled."), "{myst_xml}");
    assert!(
        myst_xml.contains("raw (and derived) roles disabled"),
        "{myst_xml}"
    );

    let tex_xml = docutilsrs::pseudo_xml(&app.env.borrow().get_doctree("page_tex").unwrap());
    assert!(
        tex_xml.contains("\\input file insertion disabled."),
        "{tex_xml}"
    );
    assert!(
        tex_xml.contains("\\lstinputlisting file insertion disabled."),
        "{tex_xml}"
    );
    assert!(
        tex_xml.contains("\\VerbatimInput file insertion disabled."),
        "{tex_xml}"
    );
}

#[test]
fn sphinx_compat_and_include_outside_srcroot_patterns_control_parent_includes() {
    use sphinxdocrs::application::SphinxApp;
    use std::collections::HashMap;

    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("docs");
    let outside = tmp.path().join("outside");
    let outdir_allow = tmp.path().join("out_allow");
    let doctrees_allow = tmp.path().join("dt_allow");
    let outdir_compat = tmp.path().join("out_compat");
    let doctrees_compat = tmp.path().join("dt_compat");
    let outdir_disabled = tmp.path().join("out_disabled");
    let doctrees_disabled = tmp.path().join("dt_disabled");

    std::fs::create_dir_all(&srcdir).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(tmp.path().join("README.md"), "# Package README\n\nAllowed body.\n").unwrap();
    std::fs::write(outside.join("secret.md"), "SECRET_OUTSIDE_BODY\n").unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.join("secret.md"), srcdir.join("evil_link.md")).unwrap();
    }

    std::fs::write(
        srcdir.join("conf.py"),
        concat!(
            "project = 'Include Policy'\n",
            "source_suffix = {'.md': 'myst'}\n",
            "include_outside_srcroot_patterns = ['../README.md']\n",
        ),
    )
    .unwrap();
    std::fs::write(
        srcdir.join("index.md"),
        concat!(
            "# Docs\n\n",
            "```{include} ../README.md\n```\n\n",
            "```{include} ../outside/secret.md\n```\n\n",
            "```{include} evil_link.md\n```\n\n",
            "```{eval-rst}\n.. include:: ../README.md\n```\n",
        ),
    )
    .unwrap();

    // 1. Default strict mode + `include_outside_srcroot_patterns = ['../README.md']`:
    //    `../README.md` succeeds while `../outside/secret.md` and the symlink escape are blocked.
    let mut app_allow = SphinxApp::new(&srcdir, &outdir_allow, &doctrees_allow, "html", HashMap::new()).unwrap();
    app_allow.build().unwrap();
    let allow_html = std::fs::read_to_string(outdir_allow.join("index.html")).unwrap();
    assert!(allow_html.contains("Allowed body."), "{allow_html}");
    assert!(!allow_html.contains("SECRET_OUTSIDE_BODY"), "{allow_html}");
    let allow_xml = docutilsrs::pseudo_xml(&app_allow.env.borrow().get_doctree("index").unwrap());
    assert!(allow_xml.contains("escapes source root"), "{allow_xml}");

    // 2. `sphinx_compat = 1` matches upstream Sphinx/MyST-Parser and allows relative `../` includes.
    let mut compat_overrides = HashMap::new();
    compat_overrides.insert("sphinx_compat".to_string(), "1".to_string());
    let mut app_compat = SphinxApp::new(&srcdir, &outdir_compat, &doctrees_compat, "html", compat_overrides).unwrap();
    app_compat.build().unwrap();
    let compat_html = std::fs::read_to_string(outdir_compat.join("index.html")).unwrap();
    assert!(compat_html.contains("Allowed body."), "{compat_html}");
    assert!(compat_html.contains("SECRET_OUTSIDE_BODY"), "{compat_html}");

    // 3. `file_insertion_enabled = 0` disables includes even when `sphinx_compat = 1`.
    let mut disabled_overrides = HashMap::new();
    disabled_overrides.insert("sphinx_compat".to_string(), "1".to_string());
    disabled_overrides.insert("file_insertion_enabled".to_string(), "0".to_string());
    let mut app_disabled = SphinxApp::new(
        &srcdir,
        &outdir_disabled,
        &doctrees_disabled,
        "html",
        disabled_overrides,
    )
    .unwrap();
    app_disabled.build().unwrap();
    let disabled_html = std::fs::read_to_string(outdir_disabled.join("index.html")).unwrap();
    assert!(!disabled_html.contains("Allowed body."), "{disabled_html}");
    assert!(
        !disabled_html.contains("SECRET_OUTSIDE_BODY"),
        "{disabled_html}"
    );

    // 4. `root_prefix` and upstream `myst_*` conf.py options flow into `myst_md_rs::DoctreeOptions`.
    let outdir_myst_cfg = tmp.path().join("out_myst_cfg");
    let doctrees_myst_cfg = tmp.path().join("dt_myst_cfg");
    std::fs::write(
        srcdir.join("conf.py"),
        format!(
            "project = 'MyST Python Config'\nsource_suffix = {{'.md': 'myst'}}\nroot_prefix = {:?}\ninclude_outside_srcroot_patterns = ['../README.md']\nmyst_substitutions = {{'greeting': 'HelloFromConf'}}\nmyst_enable_extensions = ['deflist', 'substitution']\n",
            tmp.path().to_string_lossy()
        ),
    )
    .unwrap();
    std::fs::write(
        srcdir.join("index.md"),
        "# Config\n\n{{ greeting }}\n\n```{include} /README.md\n```\n",
    )
    .unwrap();
    let mut app_myst_cfg = SphinxApp::new(
        &srcdir,
        &outdir_myst_cfg,
        &doctrees_myst_cfg,
        "html",
        HashMap::new(),
    )
    .unwrap();
    app_myst_cfg.build().unwrap();
    let myst_cfg_html = std::fs::read_to_string(outdir_myst_cfg.join("index.html")).unwrap();
    assert!(myst_cfg_html.contains("HelloFromConf"), "{myst_cfg_html}");
    assert!(myst_cfg_html.contains("Allowed body."), "{myst_cfg_html}");
}
