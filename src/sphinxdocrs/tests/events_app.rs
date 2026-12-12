//! **H4a/H4b/H4c** — event emission order, and a Python `load_extension`
//! round trip.
//!
//! Mirrors the port plan's H4 gate: "tests/events_app.rs asserting
//! emission order, plus a Python round-trip test that loads a trivial
//! extension and observes its config-inited callback firing."

use std::collections::HashMap;

use pyo3::types::PyAnyMethods;
use sphinxdocrs::application::SphinxApp;
use tempfile::TempDir;

fn make_src() -> TempDir {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("index.rst"),
        "Welcome\n=======\n\nHomepage.\n",
    )
    .unwrap();
    tmp
}

/// The `docutilsrs_plugins` registry (and the `sys.path` entries the ADR
/// 0005 tests insert to reach it) are process-global, so two tests that
/// register/`clear_registry()` it must not run concurrently — the test
/// harness runs tests in parallel by default, and without this guard one
/// test's `clear_registry()` can race ahead of another's still-in-flight
/// `register()` → `load_extension()` sequence, wiping its registration out
/// from under it (this is what made
/// `load_extension_falls_back_when_version_guard_rejects` flaky). Mirrors
/// the `REGISTRY_LOCK` pattern in `tests/locale.rs`. Poisoning is ignored:
/// a panicking test leaves the registry dirty, and the next test clears it
/// via `clear_registry()` anyway.
static PLUGIN_REGISTRY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Acquire [`PLUGIN_REGISTRY_LOCK`], returning a guard that must be held
/// for the duration of any test touching the plugin registries.
fn locked_plugin_registry() -> std::sync::MutexGuard<'static, ()> {
    PLUGIN_REGISTRY_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[test]
fn core_event_emission_order() {
    let src = make_src();
    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    app.build().unwrap();

    let mgr = app.events.borrow();
    let log = mgr.emitted();
    assert_eq!(log[0], "config-inited");
    assert_eq!(log[1], "builder-inited");
    assert_eq!(log.last().unwrap(), "build-finished");

    let expected_order = [
        "config-inited",
        "builder-inited",
        "env-get-outdated",
        "env-before-read-docs",
        "source-read",
        "doctree-read",
        "env-updated",
        "env-check-consistency",
        "build-finished",
    ];
    let mut last_pos = 0usize;
    for name in expected_order {
        let pos = log
            .iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("event {name:?} was never emitted; full log: {log:?}"));
        assert!(
            pos >= last_pos,
            "event {name:?} fired out of upstream order; full log: {log:?}"
        );
        last_pos = pos;
    }
}

#[test]
fn source_read_and_doctree_read_fire_per_document() {
    let src = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Index\n=====\n\nBody.\n").unwrap();
    std::fs::write(src.path().join("other.rst"), "Other\n=====\n\nBody.\n").unwrap();
    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    app.build().unwrap();

    let mgr = app.events.borrow();
    let log = mgr.emitted();
    let source_read_count = log.iter().filter(|n| *n == "source-read").count();
    let doctree_read_count = log.iter().filter(|n| *n == "doctree-read").count();
    assert_eq!(source_read_count, 2);
    assert_eq!(doctree_read_count, 2);
}

#[test]
fn load_extension_config_inited_round_trip() {
    // A trivial Python extension: connects a listener for `config-inited`
    // that records that it fired.
    let pydir = TempDir::new().unwrap();
    std::fs::write(
        pydir.path().join("h4b_trivial_ext.py"),
        r#"
called = []

def setup(app):
    def on_config_inited(app, config):
        called.append(config is not None and config.project == 'Event config')

    def on_builder_inited(app):
        called.append(app.env.srcdir.is_absolute())

    def on_build_finished(app, exception):
        called.append(exception is None)
        called.append(app.builder.name == 'html')
        called.append(app.outdir.is_absolute())

    app.connect("config-inited", on_config_inited)
    app.connect("builder-inited", on_builder_inited)
    app.connect("build-finished", on_build_finished)
    return {"version": "0.1", "parallel_read_safe": True}
"#,
    )
    .unwrap();

    // `SphinxApp::new` auto-loads every entry in `conf.py`'s `extensions`
    // list (mirroring `Sphinx.__init__`) and fires `config-inited`
    // immediately afterward -- so the extension directory must be on
    // `sys.path` *before* `new()` runs, and the extension must be declared
    // via `conf.py` rather than loaded manually afterward (a manual
    // `load_extension` call made after `new()` returns would, like
    // upstream, miss `config-inited` entirely).
    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        let path = sys.getattr("path").unwrap();
        path.call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
    });

    let src = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Welcome\n=======\n\nHomepage.\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("conf.py"),
        "extensions = ['h4b_trivial_ext']\nproject = 'Event config'\n",
    )
    .unwrap();

    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    assert!(app.extensions.contains_key("h4b_trivial_ext"));
    assert_eq!(
        app.extension_sources.get("h4b_trivial_ext"),
        Some(&"python")
    );
    app.build().unwrap();

    pyo3::Python::attach(|py| {
        let module = py.import("h4b_trivial_ext").unwrap();
        let called: Vec<bool> = module.getattr("called").unwrap().extract().unwrap();
        assert_eq!(
            called,
            vec![true, true, true, true, true],
            "application event listener did not fire"
        );
    });
}

#[test]
fn explicitly_requested_plugin_registers_startup_listeners_before_events() {
    let pydir = TempDir::new().unwrap();
    std::fs::write(
        pydir.path().join("explicit_startup_ext.py"),
        r#"
called = []
def setup(app):
    app.connect("config-inited", lambda app, config: called.append("config-inited"))
    app.connect("builder-inited", lambda app: called.append("builder-inited"))
    return {"version": "0.1"}
"#,
    )
    .unwrap();
    pyo3::Python::attach(|py| {
        py.import("sys")
            .unwrap()
            .getattr("path")
            .unwrap()
            .call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
    });

    let src = make_src();
    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let app = SphinxApp::new_with_plugins(
        src.path(),
        out.path(),
        dt.path(),
        "html",
        HashMap::new(),
        &["explicit_startup_ext".into()],
    )
    .unwrap();
    assert!(app.extensions.contains_key("explicit_startup_ext"));
    pyo3::Python::attach(|py| {
        let module = py.import("explicit_startup_ext").unwrap();
        let called: Vec<String> = module.getattr("called").unwrap().extract().unwrap();
        assert_eq!(called, ["config-inited", "builder-inited"]);
    });
}

#[test]
fn python_domain_extension_registers_resolves_and_persists_passive_state() {
    let pydir = TempDir::new().unwrap();
    std::fs::write(
        pydir.path().join("h5_dynamic_domain_ext.py"),
        r##"
from docutils import nodes
from sphinx.domains import Domain
from sphinx.util.nodes import make_refnode

class FixtureDomain(Domain):
    name = "fixture"
    label = "Fixture"
    initial_data = {"generation": 1}
    directives = {}
    roles = {}
    object_types = {}
    def resolve_xref(self, env, fromdocname, builder, typ, target, node, contnode):
        assert env is not None
        assert env.srcdir is not None
        assert env.domaindata["fixture"]["version"] == self.data["version"]
        if target == "known":
            return make_refnode(builder, fromdocname, "index", "fixture-known", contnode, "Known fixture object")
        if target == "dict":
            return nodes.reference("", "", contnode, refuri=builder.get_relative_uri(fromdocname, "index") + "#fixture-dict", internal=True, title="Dict fixture object")
        return None
    def get_objects(self):
        return [
            ("known", "Known fixture object", "object", "index", "fixture-known", 1),
            ("short", "object", "index", "fixture-short"),
        ]
    def clear_doc(self, docname):
        self.data["cleared"] = docname

class LegacyFixtureDomain:
    name = "legacyfixture"
    directives = {}
    roles = {}
    def __init__(self, env):
        self.data = {}
    def resolve_xref(self, env, fromdocname, reftype, target):
        if target == "known":
            return ("index", "legacy-known", "Legacy fixture object")
        return None
    def get_objects(self):
        return []
    def clear_doc(self, docname):
        pass

def setup(app):
    app.add_domain(FixtureDomain)
    app.add_domain(LegacyFixtureDomain)
    return {"version": "0.1"}
"##,
    )
    .unwrap();
    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        sys.getattr("path")
            .unwrap()
            .call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
    });

    let src = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Index\n=====\n").unwrap();
    std::fs::write(
        src.path().join("conf.py"),
        "extensions = ['h5_dynamic_domain_ext']\n",
    )
    .unwrap();
    let out = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    let app = SphinxApp::new(src.path(), out.path(), doctrees.path(), "html", HashMap::new())
        .unwrap();

    {
        let env = app.env.borrow();
        let target = env.custom_domains["fixture"]
            .resolve_xref(&env, "index", "ref", "known")
            .expect("standard Sphinx resolve_xref should produce an internal target");
        assert_eq!(target.docname, "index");
        assert_eq!(target.anchor, "fixture-known");
        let cross_document = env.custom_domains["fixture"]
            .resolve_xref(&env, "guide/start", "ref", "dict")
            .expect("cross-document Python domain reference should resolve");
        assert_eq!(cross_document.docname, "index");
        assert_eq!(cross_document.anchor, "fixture-dict");
        let legacy = env.custom_domains["legacyfixture"]
            .resolve_xref(&env, "index", "ref", "known")
            .expect("legacy compact domain resolvers remain supported");
        assert_eq!(legacy.anchor, "legacy-known");
    }

    let mut tree = docutilsrs::Doctree::new_document("index");
    let document = tree.root();
    let xref = tree.append(
        document,
        docutilsrs::NodeKind::PendingXref {
            reftype: "ref".into(),
            reftarget: "known".into(),
            refdoc: "index".into(),
            refdomain: "fixture".into(),
            refprogram: None,
            refexplicit: false,
            warn_missing: true,
        },
    );
    tree.append(xref, docutilsrs::NodeKind::Text("known".into()));
    app.env.borrow().resolve_xref_nodes(&mut tree, "index");
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            docutilsrs::NodeKind::Reference { refuri, .. } if refuri == "#fixture-known"
        )),
        "resolved tree nodes: {:?}",
        (0..tree.nodes_len())
            .map(|id| &tree.node(id).kind)
            .collect::<Vec<_>>()
    );

    {
        let mut env = app.env.borrow_mut();
        env.pending_xrefs.insert(
            "index".into(),
            vec![sphinxdocrs::domains::PendingXref {
                domain: "fixture".into(),
                reftype: "ref".into(),
                target: "known".into(),
                program: None,
                explicit_title: None,
                line: 1,
                shorten: false,
            }],
        );
        assert!(matches!(
            env.resolve_references("index").as_slice(),
            [sphinxdocrs::domains::XrefResolution::Resolved { target, .. }]
                if target.anchor == "fixture-known"
        ));
        assert!(
            env.domain_objects()
                .iter()
                .any(|(domain, object)| domain == "fixture" && object.name == "known")
        );
        assert!(
            env.domain_objects()
                .iter()
                .any(|(domain, object)| domain == "fixture" && object.name == "short")
        );
        let domain = &env.custom_domains["fixture"];
        assert_eq!(
            domain
                .resolve_xref(&env, "index", "ref", "dict")
                .unwrap()
                .anchor,
            "fixture-dict"
        );
        assert!(
            domain
                .resolve_xref(&env, "index", "ref", "missing")
                .is_none()
        );
        assert_eq!(
            env.to_persisted().custom_domain_data["fixture"]["generation"],
            1
        );
        env.custom_domains["fixture"].restore_json(&serde_json::json!({"generation": 9}));
        assert_eq!(
            env.custom_domains["fixture"].snapshot_json()["generation"],
            9
        );
        env.remove_doc("index");
        assert_eq!(
            env.custom_domains["fixture"].snapshot_json()["cleared"],
            "index"
        );
    }

    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        let path = sys.getattr("path").unwrap();
        path.call_method1("remove", (pydir.path().to_str().unwrap(),))
            .unwrap();
        let _ = sys
            .getattr("modules")
            .unwrap()
            .del_item("h5_dynamic_domain_ext");
    });
}

/// **H4c** round trip: `app.config` reads/writes, `add_config_value`
/// establishing a default only when absent, and `add_css_file`/
/// `add_js_file` registrations actually reaching the rendered HTML output
/// (via the real `alabaster` theme -- the default `html_theme` -- since
/// the embedded placeholder theme fallback does not consult registered
/// assets at all).
#[test]
fn python_extension_directives_roles_and_parsers_run_in_rst_and_myst() {
    let pydir = TempDir::new().unwrap();
    std::fs::write(
        pydir.path().join("h5_facade_extension.py"),
        r#"
from docutils import nodes
from docutils.parsers.rst import Directive, Parser

class FixtureDirective(Directive):
    def run(self):
        return [nodes.paragraph(text="python directive executed")]

def fixture_role(name, rawtext, text, lineno, inliner, options=None, content=None):
    return [nodes.emphasis(text, text)], []

class FixtureParser(Parser):
    supported = ("fixture-parser",)
    def parse(self, inputstring, document):
        document += nodes.paragraph(text="python parser: " + inputstring)

def setup(app):
    app.add_directive("fixture-directive", FixtureDirective)
    app.add_role("fixture-role", fixture_role)
    app.add_generic_role("fixture-generic", nodes.strong)
    app.add_object_type("fixture-object", "fixture-object-role")
    app.add_source_suffix(".fixture", "fixture-parser")
    app.add_source_parser(FixtureParser)
    return {"version": "0.1"}
"#,
    )
    .unwrap();
    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        sys.getattr("path")
            .unwrap()
            .call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
    });

    let src = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        ".. fixture-object:: thing\n\n:fixture-object-role:`thing`\n",
    )
    .unwrap();
    std::fs::write(src.path().join("guide.md"), "").unwrap();
    std::fs::write(src.path().join("data.fixture"), "").unwrap();
    std::fs::write(
        src.path().join("conf.py"),
        "extensions = ['h5_facade_extension']\nsource_suffix = {'.rst': 'restructuredtext', '.md': 'myst'}\n",
    )
    .unwrap();
    let out = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    let mut app = SphinxApp::new(src.path(), out.path(), doctrees.path(), "html", HashMap::new())
        .unwrap();
    {
        let mut env = app.env.borrow_mut();
        env.project
            .docname_to_path
            .insert("index".into(), "index.rst".into());
        env.project
            .docname_to_path
            .insert("guide".into(), "guide.md".into());
        env.project
            .docname_to_path
            .insert("data".into(), "data.fixture".into());
        assert_eq!(
            env.config.source_suffix().get(".fixture").map(String::as_str),
            Some("fixture-parser")
        );
        assert!(env.registered_roles.contains("fixture-role"));
        assert!(env.registered_roles.contains("fixture-generic"));
        assert_eq!(
            env.std_domain.object_type_for_role("fixture-object-role"),
            Some("fixture-object")
        );
    }

    let rst = app
        .env
        .borrow()
        .parse_source(
            "index",
            ".. fixture-directive::\n\n:fixture-role:`role text`\n",
        )
        .unwrap();
    let rst_text = (0..rst.nodes_len())
        .filter_map(|id| match &rst.node(id).kind {
            docutilsrs::NodeKind::Text(value) => Some(value.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert!(rst_text.contains("python directive executed"));
    assert!(rst_text.contains("role text"));

    let myst = app
        .env
        .borrow()
        .parse_source(
            "guide",
            "```{fixture-directive}\n```\n\n{fixture-generic}`bold text`\n\n{fixture-object-role}`thing`\n",
        )
        .unwrap();
    let myst_text = (0..myst.nodes_len())
        .filter_map(|id| match &myst.node(id).kind {
            docutilsrs::NodeKind::Text(value) => Some(value.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert!(myst_text.contains("python directive executed"));
    assert!(myst_text.contains("bold text"));
    assert!(
        (0..myst.nodes_len()).any(|id| matches!(
            &myst.node(id).kind,
            docutilsrs::NodeKind::PendingXref {
                refdomain,
                reftype,
                reftarget,
                ..
            } if refdomain == "std" && reftype == "fixture-object" && reftarget == "thing"
        ))
    );

    let custom = app
        .env
        .borrow()
        .parse_source("data", "custom source")
        .unwrap();
    let custom_text = (0..custom.nodes_len())
        .filter_map(|id| match &custom.node(id).kind {
            docutilsrs::NodeKind::Text(value) => Some(value.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert!(custom_text.contains("python parser: custom source"));

    app.read().unwrap();
    let mut persisted_tree = app.env.borrow().get_doctree("index").unwrap();
    assert!(
        app.env
            .borrow()
            .std_domain
            .objects
            .contains_key(&("fixture-object".into(), "thing".into()))
    );
    app.env
        .borrow()
        .resolve_xref_nodes(&mut persisted_tree, "index");
    assert!(
        (0..persisted_tree.nodes_len()).any(|id| matches!(
            &persisted_tree.node(id).kind,
            docutilsrs::NodeKind::Reference { refuri, .. }
                if refuri == "#fixture-object-thing"
        ))
    );

    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        sys.getattr("path")
            .unwrap()
            .call_method1("remove", (pydir.path().to_str().unwrap(),))
            .unwrap();
        let _ = sys
            .getattr("modules")
            .unwrap()
            .del_item("h5_facade_extension");
    });
}

#[test]
fn load_extension_config_and_assets_round_trip() {
    let pydir = TempDir::new().unwrap();
    std::fs::write(
        pydir.path().join("h4c_assets_ext.py"),
        r#"
snapshot = {}

def setup(app):
    # `add_config_value` establishes a default only if not already set.
    app.add_config_value("h4c_flag", True, "html")
    snapshot["flag_before"] = app.config.h4c_flag

    # `app.config.extensions` must be the *real*, mutable extensions list.
    assert "h4c_assets_ext" in app.config.extensions
    app.config.extensions.append("h4c_dummy_marker")
    snapshot["extensions_after"] = list(app.config.extensions)

    # Arbitrary attribute set/read (Config doesn't override __setattr__
    # upstream either).
    app.config.h4c_custom = "hello"
    snapshot["custom_after"] = app.config.h4c_custom

    # A name nobody ever set/registered must not raise AttributeError.
    snapshot["unset_is_none"] = app.config.h4c_never_set is None

    app.add_css_file("h4c_extra.css")
    app.add_js_file("h4c_extra.js", **{"data-x": "1"})

    return {"version": "0.1", "parallel_read_safe": True}
"#,
    )
    .unwrap();

    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        let path = sys.getattr("path").unwrap();
        path.call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
    });

    let src = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Welcome\n=======\n\nHomepage.\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("conf.py"),
        "extensions = ['h4c_assets_ext']\n",
    )
    .unwrap();

    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    app.build().unwrap();

    pyo3::Python::attach(|py| {
        let module = py.import("h4c_assets_ext").unwrap();
        let snapshot = module.getattr("snapshot").unwrap();
        let flag_before: bool = snapshot.get_item("flag_before").unwrap().extract().unwrap();
        assert!(
            flag_before,
            "add_config_value default not visible via app.config"
        );

        let extensions_after: Vec<String> = snapshot
            .get_item("extensions_after")
            .unwrap()
            .extract()
            .unwrap();
        assert!(
            extensions_after.contains(&"h4c_dummy_marker".to_string()),
            "app.config.extensions.append(...) did not mutate the real list: {extensions_after:?}"
        );

        let custom_after: String = snapshot
            .get_item("custom_after")
            .unwrap()
            .extract()
            .unwrap();
        assert_eq!(custom_after, "hello");

        let unset_is_none: bool = snapshot
            .get_item("unset_is_none")
            .unwrap()
            .extract()
            .unwrap();
        assert!(
            unset_is_none,
            "reading an unset config name should yield None"
        );
    });

    // `SphinxApp::py_config` seeded `extensions` from `conf.py` at
    // construction time -- the same live list objects the Python side
    // mutated, so the Rust-side accumulation must see it too via the
    // shared `assets` registry (checked indirectly through the rendered
    // page below), and the config store itself must retain the write.
    let html = std::fs::read_to_string(out.path().join("index.html")).unwrap();
    assert!(
        html.contains("h4c_extra.css"),
        "add_css_file's registered stylesheet is missing from rendered HTML:\n{html}"
    );
    assert!(
        html.contains("h4c_extra.js"),
        "add_js_file's registered script is missing from rendered HTML:\n{html}"
    );
}

#[test]
fn load_extension_unknown_module_errors() {
    let src = make_src();
    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    let err = app
        .load_extension("this_module_does_not_exist_h4b")
        .unwrap_err();
    assert!(matches!(
        err,
        sphinxdocrs::application::AppError::Extension(_)
    ));
}

#[test]
fn load_extension_accepts_upstream_bibtex_name_as_native_alias() {
    let src = make_src();
    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    app.load_extension("sphinxcontrib.bibtex").unwrap();

    assert_eq!(
        app.extension_sources.get("sphinxcontrib.bibtex"),
        Some(&"rust")
    );
}

/// **ADR 0005** round trip: when a Rust equivalent is registered for the
/// extension name being loaded, `load_extension` must call the
/// equivalent's `factory()` result instead of ever importing the Python
/// extension module or calling its `setup()`.
#[test]
fn load_extension_prefers_rust_equivalent_when_registered() {
    let _registry = locked_plugin_registry();
    let pydir = TempDir::new().unwrap();
    // The Rust-equivalent implementation: `factory()` returns `rust_setup`
    // without calling it, matching `docutilsrs_plugins.Equivalent.factory`'s
    // `Callable[[], Any]` contract.
    std::fs::write(
        pydir.path().join("h4_rust_equiv_impl.py"),
        r#"
called_via_rust_equivalent = []

def rust_setup(app):
    called_via_rust_equivalent.append(True)
    return {"version": "rust-0.1"}

def factory():
    return rust_setup
"#,
    )
    .unwrap();
    // The "real" Python extension -- must NOT be invoked once a compatible
    // Rust equivalent is registered for its name.
    std::fs::write(
        pydir.path().join("h4_ext_with_rust_equivalent.py"),
        r#"
called_via_python = []

def setup(app):
    called_via_python.append(True)
    return {}
"#,
    )
    .unwrap();

    let src = make_src();
    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    // `docutilsrs_plugins` lives alongside the docutilsrs crate, not on the
    // default sys.path -- mirrors the `HYBRID_DIR` convention used by the
    // Python-side tests for the same module.
    let resolver_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("docutilsrs")
        .join("python");

    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        let path = sys.getattr("path").unwrap();
        path.call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
        path.call_method1("insert", (0, resolver_dir.to_str().unwrap()))
            .unwrap();

        let plugins = py.import("docutilsrs_plugins").unwrap();
        let impl_module = py.import("h4_rust_equiv_impl").unwrap();
        let factory = impl_module.getattr("factory").unwrap();
        plugins
            .call_method1("register", ("h4_ext_with_rust_equivalent", factory))
            .unwrap();
    });

    app.load_extension("h4_ext_with_rust_equivalent").unwrap();
    assert_eq!(
        app.extension_sources.get("h4_ext_with_rust_equivalent"),
        Some(&"rust")
    );

    pyo3::Python::attach(|py| {
        let rust_impl = py.import("h4_rust_equiv_impl").unwrap();
        let called_rust: Vec<bool> = rust_impl
            .getattr("called_via_rust_equivalent")
            .unwrap()
            .extract()
            .unwrap();
        assert_eq!(
            called_rust,
            vec![true],
            "the registered Rust equivalent was never invoked"
        );

        let py_ext = py.import("h4_ext_with_rust_equivalent").unwrap();
        let called_py: Vec<bool> = py_ext
            .getattr("called_via_python")
            .unwrap()
            .extract()
            .unwrap();
        assert!(
            called_py.is_empty(),
            "the Python setup() should have been skipped entirely"
        );

        // Don't leak this registration into other tests in the same process.
        py.import("docutilsrs_plugins")
            .unwrap()
            .call_method0("clear_registry")
            .unwrap();
    });
}

#[test]
fn load_extension_discovers_sphinxdocrs_equivalent_group() {
    let _registry = locked_plugin_registry();
    let pydir = TempDir::new().unwrap();
    std::fs::write(
        pydir.path().join("h4_sphinx_equiv_impl.py"),
        r#"
called = []

def rust_setup(app):
    called.append(True)
    app.add_config_value("sphinxdocrs_equiv_loaded", True, "env")
    return {"version": "rust-0.1"}

def factory():
    return rust_setup
"#,
    )
    .unwrap();
    std::fs::write(
        pydir.path().join("h4_sphinx_equiv_real.py"),
        "def setup(app): raise AssertionError('Python extension should not be loaded')\n",
    )
    .unwrap();

    let src = make_src();
    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
    let resolver_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("python");

    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        let path = sys.getattr("path").unwrap();
        path.call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
        path.call_method1("insert", (0, resolver_dir.to_str().unwrap()))
            .unwrap();
        let resolver = py.import("sphinxdocrs.plugins").unwrap();
        let implementation = py.import("h4_sphinx_equiv_impl").unwrap();
        resolver
            .call_method1(
                "register",
                (
                    "h4_sphinx_equiv_real",
                    implementation.getattr("factory").unwrap(),
                ),
            )
            .unwrap();
    });

    app.load_extension("h4_sphinx_equiv_real").unwrap();
    assert_eq!(
        app.extension_sources.get("h4_sphinx_equiv_real"),
        Some(&"rust")
    );

    pyo3::Python::attach(|py| {
        let implementation = py.import("h4_sphinx_equiv_impl").unwrap();
        let called: Vec<bool> = implementation.getattr("called").unwrap().extract().unwrap();
        assert_eq!(called, vec![true]);
        let modules = py.import("sys").unwrap().getattr("modules").unwrap();
        assert!(!modules.contains("h4_sphinx_equiv_real").unwrap());
        py.import("sphinxdocrs.plugins")
            .unwrap()
            .call_method0("clear_registry")
            .unwrap();
    });
}

/// **ADR 0005** version guard: when a Rust equivalent is registered but its
/// `upstream_requires` specifier rejects the installed version,
/// `load_extension` must fall back to the plain Python extension (never
/// call the equivalent's callable) and record a warning explaining why.
#[test]
fn load_extension_falls_back_when_version_guard_rejects() {
    let _registry = locked_plugin_registry();

    let pydir = TempDir::new().unwrap();
    // Doubles as (a) the "upstream package" the version guard checks (via
    // its `__version__`) and (b) the real Sphinx extension to fall back to.
    std::fs::write(
        pydir.path().join("h4_version_guard_ext.py"),
        r#"
__version__ = "0.1.0"
called_via_python_fallback = []

def setup(app):
    called_via_python_fallback.append(True)
    return {}

def factory():
    return setup
"#,
    )
    .unwrap();

    let src = make_src();
    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let mut app =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    let resolver_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("docutilsrs")
        .join("python");

    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        let path = sys.getattr("path").unwrap();
        path.call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
        path.call_method1("insert", (0, resolver_dir.to_str().unwrap()))
            .unwrap();

        let plugins = py.import("docutilsrs_plugins").unwrap();
        let ext_module = py.import("h4_version_guard_ext").unwrap();
        let factory = ext_module.getattr("factory").unwrap();
        let kwargs = pyo3::types::PyDict::new(py);
        // Impossible to satisfy against the module's own `__version__ = "0.1.0"`.
        kwargs.set_item("upstream_requires", ">=99.0").unwrap();
        plugins
            .call_method("register", ("h4_version_guard_ext", factory), Some(&kwargs))
            .unwrap();
    });

    app.load_extension("h4_version_guard_ext").unwrap();

    assert_eq!(
        app.extension_sources.get("h4_version_guard_ext"),
        Some(&"python"),
        "a version-guard-rejected equivalent must fall back to the Python path"
    );
    assert!(
        app.warnings
            .iter()
            .any(|w| w.contains("h4_version_guard_ext") && w.contains("version guard")),
        "expected a version-guard warning; got: {:?}",
        app.warnings
    );

    pyo3::Python::attach(|py| {
        let m = py.import("h4_version_guard_ext").unwrap();
        let called: Vec<bool> = m
            .getattr("called_via_python_fallback")
            .unwrap()
            .extract()
            .unwrap();
        assert_eq!(
            called,
            vec![true],
            "the Python fallback setup() was never invoked"
        );

        py.import("docutilsrs_plugins")
            .unwrap()
            .call_method0("clear_registry")
            .unwrap();
    });
}

/// `needs_extensions`: a required-but-unloaded extension is a non-fatal
/// warning, not a construction failure (mirrors upstream's `logger.warning`).
#[test]
fn needs_extensions_warns_when_required_extension_not_loaded() {
    let src = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Welcome\n=======\n\nHomepage.\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("conf.py"),
        "needs_extensions = {'h4_missing_ext': '1.0'}\n",
    )
    .unwrap();

    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let app = SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

    assert!(
        app.warnings.iter().any(|w| w.contains("h4_missing_ext")
            && w.contains("needs_extensions")
            && w.contains("not loaded")),
        "expected a needs_extensions warning; got: {:?}",
        app.warnings
    );
}

/// `needs_extensions`: a loaded extension whose version doesn't satisfy the
/// requirement is fatal (mirrors upstream's `VersionRequirementError`).
#[test]
fn needs_extensions_errors_on_version_mismatch() {
    let pydir = TempDir::new().unwrap();
    std::fs::write(
        pydir.path().join("h4_needs_ext.py"),
        r#"
def setup(app):
    return {"version": "0.1"}
"#,
    )
    .unwrap();

    pyo3::Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        sys.getattr("path")
            .unwrap()
            .call_method1("insert", (0, pydir.path().to_str().unwrap()))
            .unwrap();
    });

    let src = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Welcome\n=======\n\nHomepage.\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("conf.py"),
        "extensions = ['h4_needs_ext']\nneeds_extensions = {'h4_needs_ext': '1.0'}\n",
    )
    .unwrap();

    let out = TempDir::new().unwrap();
    let dt = TempDir::new().unwrap();
    let err =
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap_err();
    assert!(matches!(
        err,
        sphinxdocrs::application::AppError::Extension(_)
    ));
    if let sphinxdocrs::application::AppError::Extension(msg) = err {
        assert!(
            msg.contains("h4_needs_ext") && msg.contains("1.0"),
            "unexpected error message: {msg}"
        );
    }
}
