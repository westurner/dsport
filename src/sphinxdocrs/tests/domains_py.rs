//! Integration tests for the `py` domain (Tier **H3b**) end-to-end
//! through `BuildEnvironment::read_all` + `resolve_references`.
//!
//! Mirrors the resolvable subset of `sphinx/tests/test_domains/test_domain_py.py`.

use docutilsrs::doctree::NodeKind;
use sphinxdocrs::config::SphinxConfig;
use sphinxdocrs::domains::XrefResolution;
use sphinxdocrs::environment::{BuildEnvironment, EnvProject};
use tempfile::TempDir;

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
fn read_all_registers_module_function_and_class() {
    let (_src, _dt, mut env) = make_disk_env(&[(
        "api",
        ".. py:module:: pkg.widgets\n\n.. py:function:: greet(name, loud=False)\n\n   Say hello.\n\n.. py:class:: Widget(Base)\n\n   .. py:method:: render(self)\n\n      Render the widget.\n",
    )]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert!(
        env.py_domain
            .objects
            .contains_key(&("module".to_string(), "pkg.widgets".to_string()))
    );
    let (docname, _anchor, sig) = env
        .py_domain
        .objects
        .get(&("function".to_string(), "pkg.widgets.greet".to_string()))
        .unwrap();
    assert_eq!(docname, "api");
    assert_eq!(sig, "name, loud=False");

    assert!(
        env.py_domain
            .objects
            .contains_key(&("class".to_string(), "pkg.widgets.Widget".to_string()))
    );
    assert!(env.py_domain.objects.contains_key(&(
        "method".to_string(),
        "pkg.widgets.Widget.render".to_string()
    )));
}

#[test]
fn primary_python_domain_qualifies_bare_data_directives() {
    let (_src, _dt, mut env) = make_disk_env(&[(
        "index",
        ".. data:: next\n\n   The next navigation entry.\n\n.. data:: master_doc\n          root_doc\n\n   The root document name.\n\nSee :data:`next` and :data:`root_doc`.\n",
    )]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    assert!(
        env.py_domain
            .objects
            .contains_key(&("data".to_string(), "root_doc".to_string())),
        "{:?}",
        env.py_domain.objects.keys()
    );
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::ObjectDescription { classes, ids, .. }
            if classes.split_whitespace().any(|class| class == "py")
                && classes.split_whitespace().any(|class| class == "data")
                && ids == "next"
    )));
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { refuri, .. } if refuri == "#next"
    )));
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::ObjectDescription { classes, ids, .. }
            if classes.split_whitespace().any(|class| class == "data") && ids == "root_doc"
    )));
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { refuri, .. } if refuri == "#root_doc"
    )));
}

#[test]
fn currentmodule_none_clears_python_object_qualification() {
    let (_src, _dt, mut env) = make_disk_env(&[(
        "index",
        ".. py:module:: package\n\n.. py:currentmodule:: None\n\n.. data:: name\n",
    )]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert!(
        env.py_domain
            .objects
            .contains_key(&("data".to_string(), "name".to_string()))
    );
    assert!(
        !env.py_domain
            .objects
            .contains_key(&("data".to_string(), "package.name".to_string()))
    );
    let tree = env.get_doctree("index").unwrap();
    assert!(!(0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::ObjectDescription { ids, .. } if ids == "None"
    )));
}

#[test]
fn separate_parameter_and_return_type_fields_create_builtin_xrefs() {
    let (_src, _dt, mut env) = make_disk_env(&[(
        "api",
        ".. py:function:: send_message(priority)\n\n   :param priority: The priority.\n   :type priority: int or None\n   :rtype: int\n",
    )]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("api").unwrap();
    let int_xrefs = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Inline { classes } if classes == "xref py py-class" => Some(id),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        int_xrefs.len(),
        2,
        "{int_xrefs:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn raises_docfields_group_exception_xrefs_and_descriptions() {
    let (_src, _dt, mut env) = make_disk_env(&[(
        "api",
        ".. py:function:: send_message(body)\n\n   :raises ValueError: If the body is too long.\n   :raises TypeError: If the body is not text.\n",
    )]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("api").unwrap();

    let field_list = (0..tree.nodes_len())
        .find(|&id| matches!(tree.node(id).kind, NodeKind::FieldList))
        .expect("Python docfields should be present");
    let raises_field = tree
        .node(field_list)
        .children
        .iter()
        .copied()
        .find(|&id| {
            let Some(&field_name) = tree.node(id).children.first() else {
                return false;
            };
            matches!(
                &tree.node(field_name).kind,
                NodeKind::FieldName
            ) && tree.node(field_name).children.iter().any(|&child| {
                matches!(&tree.node(child).kind, NodeKind::Text(text) if text == "Raises:")
            })
        })
        .expect("raises fields should be grouped");
    let body = tree.node(raises_field).children[1];
    let bullet_list = tree.node(body).children[0];
    assert_eq!(tree.node(bullet_list).children.len(), 2);

    let mut exceptions = Vec::new();
    for &item in &tree.node(bullet_list).children {
        let exception = (0..tree.nodes_len()).find_map(|id| match &tree.node(id).kind {
            NodeKind::Inline { classes }
                if classes == "xref py py-exc"
                    && tree
                        .node(id)
                        .parent
                        .is_some_and(|parent| tree.node(parent).parent == Some(item)) =>
            {
                Some(
                    tree.node(id)
                        .children
                        .iter()
                        .filter_map(|&child| match &tree.node(child).kind {
                            NodeKind::Text(text) => Some(text.as_str()),
                            _ => None,
                        })
                        .collect::<String>(),
                )
            }
            _ => None,
        });
        if let Some(exception) = exception {
            exceptions.push(exception);
        }
    }
    exceptions.sort();
    assert_eq!(
        exceptions,
        ["TypeError", "ValueError"],
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn autosummary_entries_link_registered_python_objects() {
    let (_src, _dt, mut env) = make_disk_env(&[(
        "api",
        ".. py:module:: pkg\n\n.. py:class:: Widget\n\n   A widget.\n\n.. autosummary::\n\n   pkg.Widget\n",
    )]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("api").unwrap();

    env.resolve_xref_nodes(&mut tree, "api");

    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { refuri, .. } if refuri == "#pkg.Widget"
    )), "{}", docutilsrs::pseudo_xml(&tree));
}

#[test]
fn reading_appapi_preserves_automethod_targets() {
    let source = include_str!("../../sphinx/doc/extdev/appapi.rst");
    let (_src, _dt, mut env) = make_disk_env(&[("extdev/appapi", source)]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("extdev/appapi").unwrap();

    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::ObjectDescription { classes, sig_text, .. }
            if classes.split_whitespace().any(|class| class == "method")
                && sig_text.contains("sphinx.application.Sphinx.add_object_type")
    )));
}

#[test]
fn resolve_py_func_xref_across_documents() {
    let (_src, _dt, mut env) = make_disk_env(&[
        (
            "api",
            ".. py:module:: pkg\n\n.. py:function:: greet(name)\n\n   Say hello.\n",
        ),
        ("index", "Call :py:func:`pkg.greet` to say hello.\n"),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let resolved = env.resolve_references("index");
    assert_eq!(resolved.len(), 1);
    match &resolved[0] {
        XrefResolution::Resolved { target, .. } => {
            assert_eq!(target.docname, "api");
        }
        other => panic!("expected Resolved, got {other:?}"),
    }
}

#[test]
fn py_func_role_can_resolve_an_exact_method_target() {
    let (_src, _dt, mut env) = make_disk_env(&[
        (
            "api",
            ".. py:module:: sphinx.application\n\n.. py:class:: Sphinx\n\n   .. py:method:: add_object_type()\n",
        ),
        (
            "index",
            "See :py:func:`sphinx.application.Sphinx.add_object_type`.\n",
        ),
        ("unqualified", "See :py:func:`add_object_type`.\n"),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let resolved = env.resolve_references("index");
    assert_eq!(resolved.len(), 1);
    match &resolved[0] {
        XrefResolution::Resolved { target, .. } => {
            assert_eq!(target.docname, "api");
            assert_eq!(target.anchor, "sphinx.application.Sphinx.add_object_type");
        }
        other => panic!("expected Resolved, got {other:?}"),
    }

    let unresolved = env.resolve_references("unqualified");
    assert!(matches!(
        unresolved.as_slice(),
        [XrefResolution::Unresolved { .. }]
    ));
}

#[test]
fn resolve_py_meth_tilde_shortens_title() {
    let (_src, _dt, mut env) = make_disk_env(&[
        (
            "api",
            ".. py:module:: pkg\n\n.. py:class:: Widget\n\n   .. py:method:: render(self)\n",
        ),
        ("index", "See :py:meth:`~pkg.Widget.render` for details.\n"),
    ]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let resolved = env.resolve_references("index");
    assert_eq!(resolved.len(), 1);
    match &resolved[0] {
        XrefResolution::Resolved { target, .. } => {
            assert_eq!(target.docname, "api");
            assert_eq!(target.title, "render");
        }
        other => panic!("expected Resolved, got {other:?}"),
    }
}

#[test]
fn resolve_unknown_py_func_warns() {
    let (_src, _dt, mut env) = make_disk_env(&[("index", "See :py:func:`nope.missing` here.\n")]);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let resolved = env.resolve_references("index");
    assert_eq!(resolved.len(), 1);
    match &resolved[0] {
        XrefResolution::Unresolved { warning, .. } => {
            assert!(warning.contains("nope.missing"));
        }
        other => panic!("expected Unresolved, got {other:?}"),
    }
}

#[test]
fn rereading_document_clears_stale_py_objects() {
    let (src, _dt, mut env) = make_disk_env(&[("api", ".. py:function:: old_name()\n")]);
    env.find_files().unwrap();
    env.read_all().unwrap();
    assert!(
        env.py_domain
            .objects
            .contains_key(&("function".to_string(), "old_name".to_string()))
    );

    std::fs::write(src.path().join("api.rst"), ".. py:function:: new_name()\n").unwrap();
    env.read_all().unwrap();

    assert!(
        !env.py_domain
            .objects
            .contains_key(&("function".to_string(), "old_name".to_string()))
    );
    assert!(
        env.py_domain
            .objects
            .contains_key(&("function".to_string(), "new_name".to_string()))
    );
}
