//! Anchor parity tests ported from Sphinx's C and C++ domain tests.

use docutilsrs::doctree::{Doctree, NodeKind};
use sphinxdocrs::config::SphinxConfig;
use sphinxdocrs::environment::{BuildEnvironment, EnvProject};
use tempfile::TempDir;

fn make_env(source: &str) -> (TempDir, TempDir, BuildEnvironment) {
    let src = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), source).unwrap();
    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project, src.path(), doctrees.path());
    (src, doctrees, env)
}

fn object_ids(tree: &Doctree) -> Vec<String> {
    (0..tree.nodes_len())
        .filter_map(|index| match &tree.node(index).kind {
            NodeKind::ObjectDescription { ids, .. } if !ids.is_empty() => Some(ids.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn c_function_member_and_var_ids_match_upstream() {
    let source = "\
.. c:function:: PyObject* PyType_GenericAlloc(PyTypeObject *type, Py_ssize_t nitems)

.. c:member:: PyObject* PyTypeObject.tp_bases

.. c:var:: PyObject* PyClass_Type
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    let ids = object_ids(&tree);
    for expected in [
        "c.PyType_GenericAlloc",
        "c.PyTypeObject.tp_bases",
        "c.PyClass_Type",
    ] {
        assert!(
            ids.iter().any(|id| id == expected),
            "missing {expected}: {ids:?}"
        );
    }
}

#[test]
fn c_namespace_ids_match_upstream() {
    let (_src, _doctrees, mut env) = make_env(include_str!(
        "../../sphinx/tests/roots/test-domain-c/namespace.rst"
    ));
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    let ids = object_ids(&tree);
    for expected in [
        "c.NS.NSVar",
        "c.NULLVar",
        "c.ZeroVar",
        "c.NS2.NS3.NS2NS3Var",
        "c.PopVar",
    ] {
        assert!(
            ids.iter().any(|id| id == expected),
            "missing {expected}: {ids:?}"
        );
    }
}

#[test]
fn cpp_function_id_matches_upstream() {
    let (_src, _doctrees, mut env) = make_env(".. cpp:function:: void f()\n");
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    assert!(
        object_ids(&tree).iter().any(|id| id == "_CPPv41fv"),
        "expected the canonical C++ function anchor, got {:?}",
        object_ids(&tree)
    );
}

#[test]
fn cpp_class_id_matches_upstream() {
    let (_src, _doctrees, mut env) = make_env(".. cpp:class:: _class\n");
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    assert!(
        object_ids(&tree).iter().any(|id| id == "_CPPv46_class"),
        "expected the canonical C++ class anchor, got {:?}",
        object_ids(&tree)
    );
}
