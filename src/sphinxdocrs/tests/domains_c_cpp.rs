//! Anchor parity tests ported from Sphinx's C and C++ domain tests.

use docutilsrs::doctree::{Doctree, NodeKind};
use sphinxdocrs::application::SphinxApp;
use sphinxdocrs::config::{ConfigVal, SphinxConfig};
use sphinxdocrs::environment::{BuildEnvironment, EnvProject};
use sphinxdocrs::intersphinx::{InventoryEntry, dumps};
use std::collections::HashMap;
use tempfile::TempDir;

fn make_env(source: &str) -> (TempDir, TempDir, BuildEnvironment) {
    make_env_with_file("index.rst", source)
}

fn make_env_with_inventory(
    filename: &str,
    source: &str,
    project: &str,
    entries: &[InventoryEntry],
) -> (TempDir, TempDir, BuildEnvironment) {
    let src = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(src.path().join(filename), source).unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "extensions",
        ConfigVal::List(vec![ConfigVal::Str("sphinx.ext.intersphinx".into())]),
    );
    config.set(
        "intersphinx_mapping",
        ConfigVal::Map(vec![(
            "remote".into(),
            ConfigVal::List(vec![
                ConfigVal::Str("https://localhost/intersphinx/".into()),
                ConfigVal::Str("objects.inv".into()),
            ]),
        )]),
    );
    let project_env = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project_env, src.path(), doctrees.path());
    let cache_dir = doctrees.path().join("__intersphinx_cache__");
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::write(
        cache_dir.join("remote_objects.inv"),
        dumps(project, "1.0", entries).unwrap(),
    )
    .unwrap();
    (src, doctrees, env)
}

fn unresolved_xrefs(tree: &Doctree) -> Vec<String> {
    fn text_content(tree: &Doctree, root: usize) -> String {
        let mut text = String::new();
        let mut pending = vec![root];
        while let Some(node_id) = pending.pop() {
            let node = tree.node(node_id);
            if let NodeKind::Text(value) = &node.kind {
                text.push_str(value);
            }
            pending.extend(node.children.iter().rev().copied());
        }
        text
    }

    (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::PendingXref {
                refdomain,
                reftype,
                reftarget,
                ..
            } => Some(format!("{refdomain}:{reftype} {reftarget}")),
            NodeKind::Inline { classes }
                if (classes.starts_with("xref ")
                    || classes == "any"
                    || classes.starts_with("c:")
                    || classes.starts_with("cpp:"))
                    && !tree.node(id).parent.is_some_and(|parent| {
                        matches!(tree.node(parent).kind, NodeKind::Reference { .. })
                    }) =>
            {
                Some(format!("{classes} {}", text_content(tree, id)))
            }
            _ => None,
        })
        .collect()
}

fn make_env_with_file(filename: &str, source: &str) -> (TempDir, TempDir, BuildEnvironment) {
    make_env_with_config(filename, source, SphinxConfig::new_defaults())
}

fn make_env_with_config(
    filename: &str,
    source: &str,
    config: SphinxConfig,
) -> (TempDir, TempDir, BuildEnvironment) {
    let src = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(src.path().join(filename), source).unwrap();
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
.. c:function:: PyObject *PyType_GenericAlloc(PyTypeObject *type, Py_ssize_t nitems)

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
fn c_type_macro_aggregate_and_enumerator_declarations_register() {
    let source = "\
.. c:type:: void (*callback_t)(int, double)

.. c:macro:: MAX_ITEMS

.. c:struct:: CRecord

.. c:union:: CValue

.. c:enum:: CState

   .. c:enumerator:: Ready
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for (objtype, fullname, expected_anchor) in [
        ("type", "callback_t", "c.callback_t"),
        ("macro", "MAX_ITEMS", "c.MAX_ITEMS"),
        ("struct", "CRecord", "c.CRecord"),
        ("union", "CValue", "c.CValue"),
        ("enum", "CState", "c.CState"),
        ("enumerator", "CState.Ready", "c.CState.Ready"),
    ] {
        let object = env.c_domain.objects.get(&(objtype.into(), fullname.into()));
        assert!(
            object.is_some(),
            "missing C {objtype} {fullname}: {:?}",
            env.c_domain.objects.keys().collect::<Vec<_>>()
        );
        assert_eq!(
            object.map(|(_, anchor, _)| anchor.as_str()),
            Some(expected_anchor),
            "wrong C target id for {objtype} {fullname}"
        );
    }
}

#[test]
fn c_and_cpp_duplicate_declarations_keep_the_first_registered_target() {
    let src = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("a.rst"),
        ".. c:struct:: DuplicateC\n\n.. cpp:class:: DuplicateCpp\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("b.rst"),
        ".. c:struct:: DuplicateC\n\n.. cpp:class:: DuplicateCpp\n",
    )
    .unwrap();
    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), doctrees.path());

    env.find_files().unwrap();
    env.read_all().unwrap();

    assert_eq!(
        env.c_domain
            .objects
            .get(&("struct".into(), "DuplicateC".into()))
            .map(|(docname, _, _)| docname.as_str()),
        Some("a")
    );
    assert_eq!(
        env.cpp_domain
            .objects
            .get(&("class".into(), "DuplicateCpp".into()))
            .map(|(docname, _, _)| docname.as_str()),
        Some("a")
    );
    assert_eq!(
        env.domain_warnings,
        [
            "b:1: WARNING: Duplicate C declaration, also defined at a:1. Declaration is '.. c:struct:: DuplicateC'.",
            "b:3: WARNING: Duplicate C++ declaration, also defined at a:3. Declaration is '.. cpp:class:: DuplicateCpp'.",
        ]
    );
}

#[test]
fn c_typedef_pointer_array_and_cv_declarations_keep_declared_names() {
    let source = "\
.. c:type:: typedef T

.. c:type:: typedef bool *b

.. c:type:: typedef bool *const const_b

.. c:type:: typedef bool *const *c

.. c:type:: typedef bool *volatile *d

.. c:type:: typedef bool *restrict *e

.. c:type:: typedef bool *volatile const cv_pointer

.. c:type:: typedef bool *volatile const *f

.. c:type:: typedef bool g[]

.. c:type:: typedef long long int long_long

.. c:type:: typedef bool const h

.. c:type:: typedef void (*gpio_callback_t)(struct device *port, uint32_t pin)
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for name in [
        "T",
        "b",
        "const_b",
        "c",
        "d",
        "e",
        "cv_pointer",
        "f",
        "g",
        "long_long",
        "h",
        "gpio_callback_t",
    ] {
        let object = env.c_domain.objects.get(&("type".into(), name.into()));
        assert!(
            object.is_some(),
            "missing typedef {name}: {:?}",
            env.c_domain.objects.keys().collect::<Vec<_>>()
        );
        assert_eq!(
            object.map(|(_, anchor, _)| anchor.clone()),
            Some(format!("c.{name}")),
            "wrong C typedef target ID for {name}"
        );
    }
}

#[test]
fn c_fundamental_type_table_registers_declared_typedef_names() {
    fn signed(types: &mut Vec<String>, ty: &str) {
        types.push(ty.to_string());
        types.push(format!("signed  {ty}"));
        types.push(format!("unsigned  {ty}"));
    }

    fn permutations(words: &mut [&str], index: usize, output: &mut Vec<String>) {
        if index == words.len() {
            output.push(words.join(" "));
            return;
        }
        for next in index..words.len() {
            words.swap(index, next);
            permutations(words, index + 1, output);
            words.swap(index, next);
        }
    }

    let mut types = vec!["void".to_string(), "_Bool".to_string(), "bool".to_string()];
    for ty in [
        "char",
        "short",
        "short int",
        "int",
        "long",
        "long int",
        "long long",
        "long long int",
    ] {
        signed(&mut types, ty);
    }
    types.extend([
        "signed".to_string(),
        "unsigned".to_string(),
        "__int128".to_string(),
        "__uint128".to_string(),
    ]);
    for ty in ["__int8", "__int16", "__int32", "__int64", "__int128"] {
        signed(&mut types, ty);
    }
    types.extend([
        "_Decimal32".to_string(),
        "_Decimal64".to_string(),
        "_Decimal128".to_string(),
    ]);
    for ty in ["float", "double", "long double"] {
        types.extend([
            ty.to_string(),
            format!("{ty}  _Complex"),
            format!("{ty}  complex"),
            format!("_Complex  {ty}"),
            format!("complex  {ty}"),
            format!("_Imaginary  {ty}"),
            format!("imaginary  {ty}"),
        ]);
    }
    types.extend(
        [
            "__float80",
            "_Float64x",
            "__float128",
            "_Float128",
            "__ibm128",
            "__fp16",
        ]
        .map(str::to_string),
    );
    for saturation in ["", "_Sat  "] {
        for ty in ["_Fract", "fract", "_Accum", "accum"] {
            for size in ["short  ", "", "long  ", "long long  "] {
                let mut variants = Vec::new();
                signed(&mut variants, &format!("{size}{ty}"));
                types.extend(
                    variants
                        .into_iter()
                        .map(|variant| format!("{saturation}{variant}")),
                );
            }
        }
    }

    let mut source = String::new();
    let mut expected = Vec::new();
    for (type_index, ty) in types.iter().enumerate() {
        let mut forms = vec![ty.clone()];
        if ty.split_whitespace().count() > 1 {
            let mut words = ty.split_whitespace().collect::<Vec<_>>();
            permutations(&mut words, 0, &mut forms);
            forms.sort();
            forms.dedup();
        }
        for (form_index, form) in forms.into_iter().enumerate() {
            let name = format!("c_type_{type_index}_{form_index}");
            source.push_str(&format!(".. c:type:: typedef {form} {name}\n\n"));
            expected.push(name);
        }
    }
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for name in expected {
        let anchor = format!("c.{name}");
        assert!(
            env.c_domain
                .objects
                .contains_key(&("type".into(), name.clone())),
            "missing typedef {name}"
        );
        assert!(
            ids.contains(&anchor),
            "missing typedef anchor {anchor}: {ids:?}"
        );
    }
}

#[test]
fn c_member_definition_table_keeps_declared_identifiers() {
    let declarations = [
        ("void a", "a"),
        ("_Bool b", "b"),
        ("bool c", "c"),
        ("char d", "d"),
        ("int e", "e"),
        ("float f", "f"),
        ("double g", "g"),
        ("unsigned long h", "h"),
        ("__int64 i", "i"),
        ("unsigned __int64 j", "j"),
        ("int *pointer", "pointer"),
        ("int **pointer_pointer", "pointer_pointer"),
        ("const int const_value", "const_value"),
        ("volatile int volatile_value", "volatile_value"),
        (
            "restrict volatile const int qualified_value",
            "qualified_value",
        ),
        ("T unknown_type", "unknown_type"),
        ("int array[]", "array"),
        ("int fixed_array[42]", "fixed_array"),
        ("int (*pointer_to_array)[]", "pointer_to_array"),
        ("int assigned = 42", "assigned"),
        ("T empty_initialized = {}", "empty_initialized"),
        ("T list_initialized = {1, 2, 3}", "list_initialized"),
        ("auto int auto_value", "auto_value"),
        ("register int register_value", "register_value"),
        ("extern int extern_value", "extern_value"),
        ("static int static_value", "static_value"),
        ("thread_local int thread_local_value", "thread_local_value"),
        (
            "_Thread_local int c_thread_local_value",
            "c_thread_local_value",
        ),
        (
            "static thread_local int static_thread_local",
            "static_thread_local",
        ),
        ("int bitfield : 3", "bitfield"),
    ];
    let source = declarations
        .iter()
        .map(|(declaration, _)| format!(".. c:member:: {declaration}\n\n"))
        .collect::<String>();

    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (_, member) in declarations {
        assert!(
            env.c_domain
                .objects
                .contains_key(&("member".into(), member.into())),
            "missing member {member}: {:?}",
            env.c_domain.objects.keys().collect::<Vec<_>>()
        );
        assert!(
            ids.contains(&format!("c.{member}")),
            "missing member target c.{member}: {ids:?}"
        );
    }
}

#[test]
fn c_member_attribute_table_preserves_declared_names() {
    let attributes = [
        "[[]]",
        "[[a]]",
        "__attribute__(())",
        "__attribute__((a))",
        "__attribute__((a, b))",
        "__attribute__((optimize(3)))",
        "__attribute__((format(printf, 1, 2)))",
        "id_attr",
        "paren_attr()",
        "paren_attr(a)",
        "paren_attr(\"\")",
        "paren_attr(()[{}][]{})",
    ];
    let declarations = attributes
        .iter()
        .enumerate()
        .map(|(index, attribute)| {
            (
                format!("member_{index}"),
                format!("{attribute} int member_{index}"),
            )
        })
        .collect::<Vec<_>>();
    let source = declarations
        .iter()
        .map(|(_, declaration)| format!(".. c:member:: {declaration}\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (name, _) in declarations {
        let expected = format!("c.{name}");
        assert!(
            env.c_domain.objects.contains_key(&("member".into(), name)),
            "missing member for attribute declaration {expected}"
        );
        assert!(
            ids.contains(&expected),
            "missing target for attribute declaration {expected}: {ids:?}"
        );
    }
}

#[test]
fn c_attribute_positions_keep_member_and_function_ids() {
    let declarations = [
        (
            "member_pointer_attrs",
            "member",
            "int *[[attr1]] [[attr2]] member_pointer_attrs",
        ),
        (
            "member_qualified_attrs",
            "member",
            "int *const [[attr1]] [[attr2]] volatile member_qualified_attrs",
        ),
        (
            "member_nested_pointer_attrs",
            "member",
            "int *[[attr1]] [[attr2]] *member_nested_pointer_attrs",
        ),
        (
            "function_prefix_attribute",
            "function",
            "static inline __attribute__(()) void function_prefix_attribute(int handle)",
        ),
        (
            "function_trailing_attributes",
            "function",
            "void function_trailing_attributes() [[attr1]] [[attr2]]",
        ),
    ];
    let source = declarations
        .iter()
        .map(|(_, kind, declaration)| format!(".. c:{kind}:: {declaration}\n\n"))
        .chain(std::iter::once(
            ".. c:enum:: AttributeEnum\n\n   .. c:enumerator:: Foo [[attr1]] [[attr2]] = 42\n"
                .to_string(),
        ))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (name, kind, _) in declarations {
        let expected = format!("c.{name}");
        assert!(
            ids.contains(&expected),
            "missing {kind} ID {expected}: {ids:?}\n{}",
            docutilsrs::pseudo_xml(&tree)
        );
        assert!(
            env.c_domain
                .objects
                .contains_key(&(kind.into(), name.into())),
            "missing {kind} object {name}"
        );
    }
    assert!(
        env.c_domain.objects.contains_key(&(
            "functionParam".into(),
            "function_prefix_attribute.handle".into()
        )),
        "function parameter target should use the declared function name"
    );
    assert!(
        ids.contains(&"c.AttributeEnum.Foo".to_string()),
        "enumerator attributes should not affect its target ID: {ids:?}"
    );
}

#[test]
fn c_attribute_signature_display_matches_upstream_normalization() {
    let source = "\
.. c:function:: static inline __attribute__(()) void attributed_function()

.. c:member:: int *const [[attr1]] [[attr2]] volatile attributed_member

.. c:member:: [ [ ] ] int spaced_attribute

.. c:member:: char *attribute_text = \"*const [[attr1]] [[attr2]] volatile [ [ ] ]\"
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert!(env.domain_warnings.is_empty(), "{:?}", env.domain_warnings);
    assert!(
        env.c_domain
            .objects
            .contains_key(&("member".into(), "attribute_text".into()))
    );
    let tree = env.get_doctree("index").unwrap();
    let text = docutilsrs::text_writer::text(&tree);
    let html = docutilsrs::html5_writer::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    for expected in [
        "__attribute__(()) static inline void attributed_function()",
        "int *[[attr1]] [[attr2]] volatile const attributed_member",
        "[[ ]] int spaced_attribute",
        "char *attribute_text = \"*const [[attr1]] [[attr2]] volatile [ [ ] ]\"",
    ] {
        assert!(
            text.contains(expected),
            "missing normalized C signature {expected:?}:\n{text}"
        );
        assert!(
            html.contains(&expected.replace('"', "&quot;")),
            "missing normalized C HTML signature {expected:?}:\n{html}"
        );
    }
}

#[test]
fn malformed_c_user_attribute_delimiters_report_diagnostics() {
    let malformed = [
        "paren_attr(() int f",
        "paren_attr([) int f",
        "paren_attr({) int f",
        "paren_attr([)]) int f",
        "paren_attr((])) int f",
        "paren_attr({]}) int f",
    ];
    let source = malformed
        .iter()
        .map(|declaration| format!(".. c:member:: {declaration}\n\n"))
        .collect::<String>();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "c_paren_attributes",
        ConfigVal::List(vec![ConfigVal::Str("paren_attr".into())]),
    );
    let (_src, _doctrees, mut env) = make_env_with_config("index.rst", &source, config);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert_eq!(
        env.domain_warnings.len(),
        malformed.len(),
        "{:?}",
        env.domain_warnings
    );
    for (warning, expected) in env.domain_warnings.iter().zip([
        "Could not find end of balanced-token-seq",
        "Unexpected ')' in balanced-token-seq.",
        "Unexpected ')' in balanced-token-seq.",
        "Unexpected ')' in balanced-token-seq.",
        "Unexpected ']' in balanced-token-seq.",
        "Unexpected ']' in balanced-token-seq.",
    ]) {
        assert!(warning.contains(expected), "{warning}");
    }
    assert!(
        !env.c_domain
            .objects
            .contains_key(&("member".into(), "f".into())),
        "malformed declarations must not be registered"
    );
}

#[test]
fn configured_c_user_attributes_preserve_declaration_names() {
    let mut config = SphinxConfig::new_defaults();
    assert_eq!(
        config.get("c_id_attributes"),
        Some(ConfigVal::List(Vec::new()))
    );
    assert_eq!(
        config.get("c_paren_attributes"),
        Some(ConfigVal::List(Vec::new()))
    );
    config.set(
        "c_id_attributes",
        ConfigVal::List(vec![
            ConfigVal::Str("id_attr".into()),
            ConfigVal::Str("LIGHTGBM_C_EXPORT".into()),
        ]),
    );
    config.set(
        "c_paren_attributes",
        ConfigVal::List(vec![ConfigVal::Str("paren_attr".into())]),
    );
    let source = "\
.. c:member:: id_attr int id_attribute_member

.. c:member:: LIGHTGBM_C_EXPORT int export_attribute_member

.. c:member:: paren_attr() int empty_paren_attribute

.. c:member:: paren_attr(a) int argument_paren_attribute

.. c:member:: paren_attr(\"\") int quoted_paren_attribute

.. c:member:: paren_attr(()[{}][]{}) int nested_paren_attribute

.. c:member:: int id_attr

.. c:member:: int id_attr mid_spec_attribute_member

.. c:member:: int paren_attr(a) paren_spec_attribute_member

.. c:function:: paren_attr(a) static inline void configured_attribute_function(int parameter)

.. c:member:: int *const id_attr volatile pointer_attribute_member

.. c:function:: id_attr void function_prefix_attribute(int paren_attr(a) parameter)

.. c:function:: void function_trailing_attribute() paren_attr(a)

.. c:function:: void paren_attr()

.. c:enum:: ConfiguredAttributeEnum

   .. c:enumerator:: Item id_attr
";
    let (_src, _doctrees, mut env) = make_env_with_config("index.rst", source, config);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for name in [
        "id_attribute_member",
        "export_attribute_member",
        "empty_paren_attribute",
        "argument_paren_attribute",
        "quoted_paren_attribute",
        "nested_paren_attribute",
        "id_attr",
        "mid_spec_attribute_member",
        "paren_spec_attribute_member",
        "configured_attribute_function",
        "pointer_attribute_member",
        "function_prefix_attribute",
        "function_trailing_attribute",
        "paren_attr",
        "ConfiguredAttributeEnum",
        "ConfiguredAttributeEnum.Item",
    ] {
        assert!(
            ids.contains(&format!("c.{name}")),
            "missing configured C attribute target c.{name}: {ids:?}\n{}",
            docutilsrs::pseudo_xml(&tree)
        );
    }
    assert!(
        env.c_domain.objects.contains_key(&(
            "functionParam".into(),
            "configured_attribute_function.parameter".into()
        )),
        "configured function attribute should not hide parameter registration"
    );
    assert!(
        env.c_domain.objects.contains_key(&(
            "functionParam".into(),
            "function_prefix_attribute.parameter".into()
        )),
        "parameter prefix attribute should not hide parameter registration"
    );
    assert!(env.domain_warnings.is_empty(), "{:?}", env.domain_warnings);
    let text = docutilsrs::text_writer::text(&tree);
    assert!(
        text.contains("paren_attr(()[{}][]{}) int nested_paren_attribute"),
        "{text}"
    );
    for unchanged_signature in [
        "int *const id_attr volatile pointer_attribute_member",
        "id_attr void function_prefix_attribute(int paren_attr(a) parameter)",
        "void function_trailing_attribute() paren_attr(a)",
    ] {
        assert!(
            text.contains(unchanged_signature),
            "configured attribute parsing must not rewrite displayed signatures:\n{text}"
        );
    }
}

#[test]
fn invalid_c_user_attribute_configuration_is_reported() {
    let invalid_options = [
        (
            "c_id_attributes",
            ConfigVal::Int(1),
            "must be a list of identifiers",
        ),
        (
            "c_id_attributes",
            ConfigVal::List(vec![ConfigVal::Int(1)]),
            "must be a string identifier",
        ),
        (
            "c_paren_attributes",
            ConfigVal::List(vec![ConfigVal::Str("paren-attr".into())]),
            "is not a C identifier",
        ),
        (
            "c_extra_keywords",
            ConfigVal::List(vec![ConfigVal::Bool(true)]),
            "must be a string identifier",
        ),
    ];
    for (option, value, expected_error) in invalid_options {
        let mut config = SphinxConfig::new_defaults();
        config.set(option, value);
        let (_src, _doctrees, env) =
            make_env_with_config("index.rst", ".. c:member:: int value\n", config);
        let error = env
            .parse_source("index", ".. c:member:: int value\n")
            .expect_err("invalid C attribute configuration should fail");
        assert!(
            error.to_string().contains(expected_error),
            "{option}: {error}"
        );
    }
}

#[test]
fn c_extra_keywords_reject_reserved_names_and_allow_overrides() {
    let default_config = SphinxConfig::new_defaults();
    let default_keywords = default_config
        .get("c_extra_keywords")
        .and_then(|value| {
            value.as_list().map(|items| {
                items
                    .iter()
                    .filter_map(ConfigVal::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
        })
        .unwrap();
    assert!(default_keywords.iter().any(|keyword| keyword == "bool"));
    let invalid_source = "\
.. c:member:: int bool

.. c:function:: void function(int bool)
";
    let (_src, _doctrees, mut invalid_env) =
        make_env_with_config("index.rst", invalid_source, default_config);
    invalid_env.find_files().unwrap();
    invalid_env.read_all().unwrap();
    assert!(
        invalid_env
            .domain_warnings
            .iter()
            .any(|warning| warning.contains("user-defined keyword bool")),
        "{:?}",
        invalid_env.domain_warnings
    );
    assert!(
        !invalid_env
            .c_domain
            .objects
            .contains_key(&("member".into(), "bool".into()))
    );
    assert!(
        !invalid_env
            .c_domain
            .objects
            .contains_key(&("function".into(), "function".into())),
        "invalid parameter names must prevent registration of the declaration"
    );

    let mut permissive_config = SphinxConfig::new_defaults();
    permissive_config.set("c_extra_keywords", ConfigVal::List(vec![]));
    let (_src, _doctrees, mut permissive_env) =
        make_env_with_config("index.rst", invalid_source, permissive_config);
    permissive_env.find_files().unwrap();
    permissive_env.read_all().unwrap();
    assert!(permissive_env.domain_warnings.is_empty());
    assert!(
        permissive_env
            .c_domain
            .objects
            .contains_key(&("member".into(), "bool".into()))
    );
    assert!(
        permissive_env
            .c_domain
            .objects
            .contains_key(&("function".into(), "function".into()))
    );
    assert!(
        permissive_env
            .c_domain
            .objects
            .contains_key(&("functionParam".into(), "function.bool".into())),
        "overridden keyword spelling should be available as a parameter name"
    );
}

#[test]
fn configured_c_attribute_names_follow_declarator_parse_context() {
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "c_id_attributes",
        ConfigVal::List(vec![ConfigVal::Str("id_attr".into())]),
    );
    let source = "\
.. c:member:: id_attr int prefixed_attribute_member

.. c:member:: int id_attr

.. c:member:: int *id_attr
";
    let (_src, _doctrees, mut env) = make_env_with_config("index.rst", source, config);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert!(
        env.c_domain
            .objects
            .contains_key(&("member".into(), "prefixed_attribute_member".into()))
    );
    assert!(
        env.c_domain
            .objects
            .contains_key(&("member".into(), "id_attr".into())),
        "a configured attribute spelling remains a name in declarator-id position"
    );
    assert_eq!(
        object_ids(&env.get_doctree("index").unwrap()),
        ["c.prefixed_attribute_member", "c.id_attr"]
    );
    assert!(
        env.domain_warnings
            .iter()
            .any(|warning| { warning.contains("Expected identifier in declarator.") }),
        "{:?}",
        env.domain_warnings
    );
}

#[test]
fn cpp_member_and_function_attribute_table_preserves_declared_names_and_ids() {
    let attributes = [
        ("empty", "[[]]"),
        ("spaced", "[ [ ] ]"),
        ("standard", "[[a]]"),
        ("gnu_empty", "__attribute__(())"),
        ("gnu", "__attribute__((a))"),
        ("gnu_list", "__attribute__((a, b))"),
        ("gnu_optimize", "__attribute__((optimize(3)))"),
        ("gnu_call", "__attribute__((format(printf, 1, 2)))"),
        ("id", "id_attr"),
        ("paren_empty", "paren_attr()"),
        ("paren_arg", "paren_attr(a)"),
        ("paren_string", "paren_attr(\"\")"),
        ("paren_nested", "paren_attr(()[{}][]{})"),
    ];
    let declarations = attributes
        .iter()
        .map(|(name, attribute)| (name, format!("{attribute} int {name}")))
        .collect::<Vec<_>>();
    let source = format!(
        ".. cpp:class:: Attributes\n\n{}\n.. cpp:function:: void attributed() [[attr1]] [[attr2]]\n\n.. cpp:function:: [[attr1]] [[attr2]] void attributed_prefix()\n\n.. cpp:function:: static inline __attribute__(()) void attributed_gnu()\n\nReferences: {} :cpp:func:`attributed`, :cpp:func:`attributed_prefix`, and :cpp:func:`attributed_gnu`.\n",
        declarations
            .iter()
            .map(|(_, declaration)| format!("   .. cpp:member:: {declaration}\n\n"))
            .collect::<String>(),
        attributes
            .iter()
            .map(|(name, _)| format!(":cpp:member:`Attributes::{name}`"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (name, _) in attributes {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&("member".into(), format!("Attributes::{name}"))),
            "missing member {name}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
        let expected = format!("_CPPv4N10Attributes{}{}E", name.len(), name);
        assert!(
            ids.contains(&expected),
            "missing {expected}: {ids:?}\n{}",
            docutilsrs::pseudo_xml(&tree)
        );
    }
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("function".into(), "attributed".into()))
    );
    assert!(
        ids.contains(&"_CPPv410attributedv".to_string()),
        "missing attributed function ID: {ids:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("function".into(), "attributed_prefix".into()))
    );
    assert!(
        ids.contains(&format!(
            "_CPPv4{}attributed_prefixv",
            "attributed_prefix".len()
        )),
        "missing attributed-prefix function ID: {ids:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("function".into(), "attributed_gnu".into()))
    );
    assert!(
        ids.contains(&format!("_CPPv4{}attributed_gnuv", "attributed_gnu".len())),
        "missing GNU-attributed function ID: {ids:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_declarator_attribute_positions_keep_member_ids() {
    let declarations = [
        ("pointer", "int *[[attr1]] [[attr2]] pointer"),
        (
            "qualified_pointer",
            "int *const [[attr1]] [[attr2]] volatile qualified_pointer",
        ),
        ("reference", "int &[[attr1]] [[attr2]] reference"),
        (
            "pointer_to_pointer",
            "int *[[attr1]] [[attr2]] *pointer_to_pointer",
        ),
    ];
    let source = format!(
        ".. cpp:class:: AttributePositions\n\n{}\nReferences: {}.\n",
        declarations
            .iter()
            .map(|(_, declaration)| format!("   .. cpp:member:: {declaration}\n\n"))
            .collect::<String>(),
        declarations
            .iter()
            .map(|(name, _)| format!(":cpp:member:`AttributePositions::{name}`"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (name, _) in declarations {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&("member".into(), format!("AttributePositions::{name}"))),
            "missing member {name}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
        let expected = format!(
            "_CPPv4N{}AttributePositions{}{}E",
            "AttributePositions".len(),
            name.len(),
            name
        );
        assert!(
            ids.contains(&expected),
            "missing {expected}: {ids:?}\n{}",
            docutilsrs::pseudo_xml(&tree)
        );
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_backslash_character_literal_fixture_registers_without_warning() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/backslash.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("backslash.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("backslash").unwrap();
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("var".into(), "c".into())),
        "missing C++ variable target: {:?}",
        env.cpp_domain.objects.keys().collect::<Vec<_>>()
    );
    assert!(
        object_ids(&tree).contains(&"_CPPv41c".to_string()),
        "missing C++ backslash variable ID: {:?}",
        object_ids(&tree)
    );
    assert!(
        !(0..tree.nodes_len()).any(|id| matches!(
            tree.node(id).kind,
            NodeKind::SystemMessage { ty: "WARNING", .. }
        )),
        "unexpected warning in backslash fixture:\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_strip_signature_backslash_fixture_reports_fallback_warning() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/backslash.rst");
    let src = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(src.path().join("backslash.rst"), source).unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set("strip_signature_backslash", ConfigVal::Bool(true));
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), doctrees.path());
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert_eq!(env.domain_warnings.len(), 1, "{:?}", env.domain_warnings);
    assert!(
        env.domain_warnings[0].contains("Parsing of expression failed. Using fallback parser."),
        "{:?}",
        env.domain_warnings
    );
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("var".into(), "c".into()))
    );
}

#[test]
fn c_and_cpp_signature_line_length_wraps_for_text_and_html() {
    let source = "\
.. c:function:: str hello(str name)

.. cpp:function:: str hello(str name)
";
    let mut config = SphinxConfig::new_defaults();
    config.set("c_maximum_signature_line_length", ConfigVal::Int(18));
    config.set("cpp_maximum_signature_line_length", ConfigVal::Int(18));
    let (_src, _doctrees, mut env) = make_env_with_config("index.rst", source, config);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let signatures = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes
                .split_whitespace()
                .any(|class| matches!(class, "c" | "cpp")) =>
            {
                Some(sig_text)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(signatures.len(), 2);
    assert!(
        signatures
            .iter()
            .all(|signature| signature.contains("(\n   str name\n)")),
        "{signatures:?}"
    );

    let text = docutilsrs::text_writer::text(&tree);
    assert_eq!(text.matches("(\n   str name\n)").count(), 2, "{text}");
    let html = docutilsrs::html5_writer::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert_eq!(
        html.matches("(<br />   str name<br />)").count(),
        2,
        "{html}"
    );
}

#[test]
fn cpp_single_line_parameter_option_keeps_overlong_signature_single_line() {
    let source = "\
.. cpp:function:: void force_single(int first, int second)
   :single-line-parameter-list:
";
    let mut config = SphinxConfig::new_defaults();
    config.set("cpp_maximum_signature_line_length", ConfigVal::Int(1));
    let (_src, _doctrees, mut env) = make_env_with_config("index.rst", source, config);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let signature = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes.split_whitespace().any(|class| class == "cpp") => Some(sig_text.as_str()),
            _ => None,
        })
        .expect("C++ function signature should be present");
    assert!(!signature.contains('\n'), "{signature:?}");
}

#[test]
fn signature_line_length_uses_domain_override_and_does_not_wrap_at_equality() {
    let source = "\
.. c:function:: str hello(str name)

.. cpp:function:: str hello(str name)
";
    let mut config = SphinxConfig::new_defaults();
    config.set("maximum_signature_line_length", ConfigVal::Int(18));
    config.set("c_maximum_signature_line_length", ConfigVal::Int(100));
    let (_src, _doctrees, mut env) = make_env_with_config("index.rst", source, config);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let signatures = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes
                .split_whitespace()
                .any(|class| matches!(class, "c" | "cpp")) =>
            {
                Some((classes, sig_text))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(signatures.len(), 2);
    assert!(signatures[0].1.contains('\n') != signatures[1].1.contains('\n'));

    let mut equal_config = SphinxConfig::new_defaults();
    equal_config.set("cpp_maximum_signature_line_length", ConfigVal::Int(19));
    let (_src, _doctrees, mut equal_env) = make_env_with_config(
        "equal.rst",
        ".. cpp:function:: str hello(str name)\n",
        equal_config,
    );
    equal_env.find_files().unwrap();
    equal_env.read_all().unwrap();
    let equal_tree = equal_env.get_doctree("equal").unwrap();
    let equal_signature = (0..equal_tree.nodes_len())
        .find_map(|id| match &equal_tree.node(id).kind {
            NodeKind::ObjectDescription { sig_text, .. } => Some(sig_text.as_str()),
            _ => None,
        })
        .expect("C++ function signature should be present");
    assert!(!equal_signature.contains('\n'), "{equal_signature:?}");
}

#[test]
fn cpp_wrapped_signature_keeps_type_reference_ranges() {
    let source = "\
.. cpp:function:: template<typename T> T make(T first, T second)
";
    let mut config = SphinxConfig::new_defaults();
    config.set("cpp_maximum_signature_line_length", ConfigVal::Int(15));
    let (_src, _doctrees, mut env) = make_env_with_config("index.rst", source, config);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let signature = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                sig_text,
                signature_references,
                ..
            } if classes.split_whitespace().any(|class| class == "cpp")
                && sig_text.contains("make(") =>
            {
                Some((sig_text, signature_references))
            }
            _ => None,
        })
        .expect("wrapped C++ function should be present");
    assert!(signature.0.contains("(\n   T first,\n   T second\n)"));
    assert!(!signature.1.is_empty());
    assert!(
        signature
            .1
            .iter()
            .all(|reference| reference.start < reference.end && reference.end <= signature.0.len())
    );
    assert!(unresolved_xrefs(&tree).is_empty());

    let html = docutilsrs::html5_writer::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        html.contains("make(<br />   <a class=\"reference internal\""),
        "{html}"
    );
    assert!(
        html.contains(" first,<br />   <a class=\"reference internal\"")
            && html.contains(" second<br />)"),
        "{html}"
    );
    assert!(html.matches("reference internal").count() >= 3, "{html}");
}

#[test]
fn cpp_scope_and_enumerator_attributes_keep_xref_targets() {
    let source = "\
.. cpp:class:: [[attr1]] [[attr2]] AttributedClass

.. cpp:union:: [[attr1]] [[attr2]] AttributedUnion

.. cpp:enum:: [[attr1]] [[attr2]] AttributedEnum

   .. cpp:enumerator:: Item [[attr1]] [[attr2]]

   .. cpp:enumerator:: ItemWithValue [[attr1]] [[attr2]] = 42

References: :cpp:class:`AttributedClass`, :cpp:union:`AttributedUnion`,
:cpp:enum:`AttributedEnum`, :cpp:enumerator:`AttributedEnum::Item`, and
:cpp:enumerator:`AttributedEnum::ItemWithValue`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for (objtype, name) in [
        ("class", "AttributedClass"),
        ("union", "AttributedUnion"),
        ("enum", "AttributedEnum"),
        ("enumerator", "AttributedEnum::Item"),
        ("enumerator", "AttributedEnum::ItemWithValue"),
    ] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&(objtype.into(), name.into())),
            "missing {objtype} {name}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn c_macro_definition_table_registers_fixed_and_variadic_names() {
    let definitions = [
        "M0",
        "M1()",
        "M2(arg)",
        "M3(arg1, arg2)",
        "M4(arg1, arg2, arg3)",
        "M5(...)",
        "M6(arg, ...)",
        "M7(arg1, arg2, ...)",
        "M8(arg1, arg2, arg3, ...)",
        "M9(arg1, arg2, arg3...)",
    ];
    let source = definitions
        .iter()
        .map(|definition| format!(".. c:macro:: {definition}\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for index in 0..definitions.len() {
        let name = format!("M{index}");
        let anchor = format!("c.{name}");
        assert!(
            env.c_domain
                .objects
                .contains_key(&("macro".into(), name.clone())),
            "missing macro {name}: {:?}",
            env.c_domain.objects.keys().collect::<Vec<_>>()
        );
        assert!(
            ids.contains(&anchor),
            "missing macro anchor {anchor}: {ids:?}"
        );
    }
}

#[test]
fn c_function_pointer_and_nested_return_declarators_keep_function_ids() {
    let source = "\
.. c:function:: void f(...)

.. c:function:: void g(float *q(double))

.. c:function:: void h(float *(*q)(double))

.. c:function:: void i(float (*q)(double))

.. c:function:: int (*signal(int sig, void (*func)(int)))(int)

.. c:function:: int (*array_fn(bool b))[5]
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for name in ["f", "g", "h", "i", "signal", "array_fn"] {
        let expected = format!("c.{name}");
        assert!(
            ids.contains(&expected),
            "missing function ID {expected}: {ids:?}\n{}",
            docutilsrs::pseudo_xml(&tree)
        );
        assert!(
            env.c_domain
                .objects
                .contains_key(&("function".into(), name.into())),
            "missing function object {name}: {:?}",
            env.c_domain.objects.keys().collect::<Vec<_>>()
        );
    }
}

#[test]
fn c_array_parameter_qualifier_matrix_keeps_function_ids() {
    let qualifiers = [
        "",
        "const",
        "volatile",
        "restrict",
        "restrict volatile const",
    ];
    let mut declarations = Vec::new();
    for qualifier in qualifiers {
        let space = if qualifier.is_empty() { "" } else { " " };
        for parameter in [
            "int arr[]".to_string(),
            "int arr[*]".to_string(),
            format!("int arr[{qualifier}]"),
            format!("int arr[{qualifier}{space}42]"),
            format!("int arr[static{space}{qualifier} 42]"),
            format!("int arr[{qualifier}{space}static 42]"),
        ] {
            let name = format!("array_fn_{}", declarations.len());
            declarations.push((name, parameter));
        }
    }

    let source = declarations
        .iter()
        .map(|(name, parameter)| format!(".. c:function:: void {name}({parameter})\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (name, _) in declarations {
        let expected = format!("c.{name}");
        assert!(
            ids.contains(&expected),
            "missing function ID {expected}: {ids:?}"
        );
        assert!(
            env.c_domain
                .objects
                .contains_key(&("function".into(), name.clone())),
            "missing function object {name}"
        );
    }
}

#[test]
fn c_function_initializer_table_preserves_function_and_parameter_names() {
    let declarations = [
        ("f0", "T value"),
        ("f1", "T value = 42"),
        ("f2", "T value = {}"),
        ("f3", "T value = {42, 42, 42}"),
        ("f4", "T value = {42, 42, 42,}"),
    ];
    let source = declarations
        .iter()
        .map(|(name, parameter)| format!(".. c:function:: void {name}({parameter})\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (name, _) in declarations {
        let expected = format!("c.{name}");
        assert!(
            ids.contains(&expected),
            "missing function ID {expected}: {ids:?}"
        );
        assert!(
            env.c_domain
                .objects
                .contains_key(&("function".into(), name.into())),
            "missing function {name}"
        );
        assert!(
            env.c_domain
                .objects
                .contains_key(&("functionParam".into(), format!("{name}.value"))),
            "missing parameter target {name}.value"
        );
    }
}

#[test]
fn c_member_initializer_table_preserves_declared_names() {
    let declarations = [
        ("v0", "T v0"),
        ("v1", "T v1 = 42"),
        ("v2", "T v2 = {}"),
        ("v3", "T v3 = {42, 42, 42}"),
        ("v4", "T v4 = {42, 42, 42,}"),
    ];
    let source = declarations
        .iter()
        .map(|(_, declaration)| format!(".. c:member:: {declaration}\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (name, _) in declarations {
        let expected = format!("c.{name}");
        assert!(
            ids.contains(&expected),
            "missing member ID {expected}: {ids:?}"
        );
        assert!(
            env.c_domain
                .objects
                .contains_key(&("member".into(), name.into())),
            "missing C member {name}"
        );
    }
}

#[test]
fn c_nested_name_declarations_match_upstream_ids() {
    let source = "\
.. c:struct:: .A

.. c:struct:: .A.B

.. c:function:: void f(.A a)

.. c:function:: void g(.A.B b)
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in ["c.A", "c.A.B", "c.f", "c.g"] {
        assert!(
            ids.contains(&expected.to_string()),
            "missing nested-name ID {expected}: {ids:?}"
        );
    }
}

#[test]
fn sphinx_app_reports_duplicate_c_and_cpp_declarations() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        ".. c:struct:: DuplicateC\n\n.. cpp:class:: DuplicateCpp\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("second.rst"),
        ".. c:struct:: DuplicateC\n\n.. cpp:class:: DuplicateCpp\n",
    )
    .unwrap();
    let mut app = SphinxApp::new(
        src.path(),
        out.path(),
        doctrees.path(),
        "html",
        HashMap::new(),
    )
    .unwrap();

    app.build().unwrap();

    assert!(app.warnings.iter().any(|warning| {
        warning.contains("second:1: WARNING: Duplicate C declaration, also defined at index:1.")
    }));
    assert!(app.warnings.iter().any(|warning| {
        warning.contains("second:3: WARNING: Duplicate C++ declaration, also defined at index:3.")
    }));
}

#[test]
fn c_and_cpp_anonymous_scope_signature_references_warn_for_unknown_scopes() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        ".. toctree::\n\n   c-anon-dup-decl\n   cpp-anon-dup-decl\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("c-anon-dup-decl.rst"),
        include_str!("../../sphinx/tests/roots/test-domain-c/anon-dup-decl.rst"),
    )
    .unwrap();
    std::fs::write(
        src.path().join("cpp-anon-dup-decl.rst"),
        include_str!("../../sphinx/tests/roots/test-domain-cpp/anon-dup-decl.rst"),
    )
    .unwrap();
    let mut config = HashMap::new();
    config.insert("nitpicky".into(), "1".into());
    let mut app = SphinxApp::new(src.path(), out.path(), doctrees.path(), "html", config).unwrap();

    app.build().unwrap();

    let mut warnings = app
        .warnings
        .iter()
        .filter(|warning| {
            warning.contains("anon-dup-decl")
                && (warning.contains("c:identifier reference target not found")
                    || warning.contains("cpp:identifier reference target not found"))
        })
        .collect::<Vec<_>>();
    warnings.sort();
    assert_eq!(
        warnings.len(),
        4,
        "expected two anonymous-scope warnings for each domain: {:?}",
        app.warnings
    );
    for (domain, scope) in [("c", "@a"), ("c", "@b"), ("cpp", "@a"), ("cpp", "@b")] {
        assert!(warnings.iter().any(|warning| {
            warning.contains(&format!(
                "{domain}:identifier reference target not found: {scope}"
            ))
        }));
    }
}

#[test]
fn cpp_concept_template_parameters_resolve_to_the_concept_anchor() {
    let source = "\
.. cpp:concept:: template<typename It> std::Iterator

   A concept for iterators.

   .. cpp:var:: It r

      An lvalue.

The template parameter :cpp:expr:`It` names the iterated type.

.. cpp:function:: std::Iterator{It} void advance(It &it)
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let concept_anchor = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription { classes, ids, .. }
                if classes.split_whitespace().any(|class| class == "concept") =>
            {
                Some(ids.clone())
            }
            _ => None,
        })
        .expect("concept description should have an anchor");

    env.resolve_xref_nodes(&mut tree, "index");

    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { refuri, .. } if refuri == &format!("#{concept_anchor}")
    )));
    let (variable_signature, variable_references) = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                sig_text,
                signature_references,
                ..
            } if sig_text == "cpp:var It r" => Some((sig_text, signature_references)),
            _ => None,
        })
        .expect("concept notation variable should be present");
    assert!(variable_references.iter().any(|reference| {
        &variable_signature[reference.start..reference.end] == "It"
            && reference.uri == format!("#{concept_anchor}")
    }));
    let (function_signature, function_anchor, function_references) = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                signature_references,
                ..
            } if classes.split_whitespace().any(|class| class == "function")
                && sig_text.contains("advance") =>
            {
                Some((sig_text, ids, signature_references))
            }
            _ => None,
        })
        .expect("template-introduction function should be present");
    assert!(function_references.iter().any(|reference| {
        &function_signature[reference.start..reference.end] == "It"
            && reference.uri == format!("#{function_anchor}")
    }));
}

#[test]
fn cpp_template_parameter_uses_its_declaration_anchor() {
    let source = ".. cpp:class:: template<typename T> Outer<T*>\n";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let (signature, anchor, references) = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                signature_references,
                ..
            } if classes.split_whitespace().any(|class| class == "class")
                && sig_text.contains("Outer<T*>") =>
            {
                Some((sig_text, ids, signature_references))
            }
            _ => None,
        })
        .expect("partial specialization should be present");
    assert!(references.iter().any(|reference| {
        &signature[reference.start..reference.end] == "T" && reference.uri == format!("#{anchor}")
    }));
}

#[test]
fn cpp_alias_lists_each_overload_with_a_link_to_its_definition() {
    let source = "\
.. cpp:namespace-push:: overload_example

.. cpp:class:: C

   .. cpp:function:: void f(double d) const

   .. cpp:function:: void f(double d)

.. cpp:namespace-pop::

.. cpp:alias:: overload_example::C::f
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let expected_anchors = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes.split_whitespace().any(|class| class == "function") => Some((
                sig_text.trim_start_matches("cpp:function ").to_string(),
                ids.clone(),
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(expected_anchors.len(), 2);

    env.resolve_xref_nodes(&mut tree, "index");

    let aliases = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                sig_text,
                signature_references,
                ..
            } if classes == "cpp-alias-signature" => Some((
                sig_text.clone(),
                signature_references
                    .first()
                    .map(|reference| reference.uri.clone()),
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(aliases.len(), 2);
    for (signature, anchor) in expected_anchors {
        let local_signature = signature.replace("C::f", "f");
        assert!(aliases.iter().any(|(alias_signature, uri)| {
            alias_signature == &local_signature && uri.as_deref() == Some(&format!("#{anchor}"))
        }));
    }

    let rendered = docutilsrs::html5_writer::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(rendered.contains("<dl><dt class=\"sig sig-object cpp\">"));
    for (_, anchor) in (0..tree.nodes_len()).filter_map(|id| match &tree.node(id).kind {
        NodeKind::ObjectDescription {
            classes,
            ids,
            sig_text,
            ..
        } if classes.split_whitespace().any(|class| class == "function") => Some((sig_text, ids)),
        _ => None,
    }) {
        assert!(rendered.contains(&format!("href=\"#{anchor}\"")));
    }
}

#[test]
fn cpp_multi_declaration_lookup_fixture_resolves_local_names() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/multi-decl-lookup.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("multi-decl-lookup.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    assert!(
        env.domain_warnings.is_empty(),
        "valid overloads should not warn: {:?}",
        env.domain_warnings
    );

    let mut tree = env.get_doctree("multi-decl-lookup").unwrap();
    env.resolve_xref_nodes(&mut tree, "multi-decl-lookup");

    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_overload_lookup_key_fixture_resolves_in_current_scope() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/lookup-key-overload.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("lookup-key-overload.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("lookup-key-overload").unwrap();
    env.resolve_xref_nodes(&mut tree, "lookup-key-overload");

    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_alias_for_qualified_call_operator_uses_local_signature_and_anchor() {
    let source = "\
.. cpp:function:: void alias_example::Container::operator()(int value)

.. cpp:alias:: alias_example::Container::operator()
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let anchor = env
        .cpp_domain
        .objects
        .get(&(
            "function".to_string(),
            "alias_example::Container::operator()".to_string(),
        ))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("qualified call operator should be registered");
    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    let alias = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                sig_text,
                signature_references,
                ..
            } if classes == "cpp-alias-signature" => {
                Some((sig_text, signature_references.as_slice()))
            }
            _ => None,
        })
        .expect("alias should produce a linked signature");
    assert_eq!(alias.0, "void operator()(int value)");
    assert!(alias.1.iter().any(|reference| {
        &alias.0[reference.start..reference.end] == "operator()"
            && reference.uri == format!("#{anchor}")
    }));
}

#[test]
fn c_nested_and_anonymous_ids_match_upstream_docs() {
    let (_src, _doctrees, mut env) = make_env(include_str!("../../sphinx/doc/usage/domains/c.rst"));
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    let ids = object_ids(&tree);
    for expected in ["c.PyType_GenericAlloc", "c.Data.@data.a", "c.@alias.data"] {
        assert!(
            ids.iter().any(|id| id == expected),
            "missing {expected}: {ids:?}"
        );
    }
}

#[test]
fn c_anonymous_aggregate_signatures_use_anonymous_labels() {
    let source = "\
.. c:struct:: @a

.. c:union:: @b

.. c:enum:: @c

.. c:struct:: @a.A
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for id in ["c.@a", "c.@b", "c.@c", "c.@a.A"] {
        assert!(ids.contains(&id.to_string()), "missing {id}: {ids:?}");
    }

    let html = docutilsrs::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    for signature in [
        "struct [anonymous]",
        "struct [anonymous].A",
        "union [anonymous]",
        "enum [anonymous]",
    ] {
        assert!(html.contains(signature), "missing {signature}:\n{html}");
    }
    let text = docutilsrs::text(&tree);
    for signature in [
        "struct [anonymous]",
        "struct [anonymous].A",
        "union [anonymous]",
        "enum [anonymous]",
    ] {
        assert!(text.contains(signature), "missing {signature}:\n{text}");
    }
}

#[test]
fn cpp_anonymous_signature_ids_and_display_match_upstream() {
    let source = "\
.. cpp:class:: @a

.. cpp:union:: @a

.. cpp:enum:: @a

.. cpp:class:: @1

.. cpp:class:: @a::A

.. cpp:function:: int f(int @a)
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for id in ["_CPPv4Ut1_a", "_CPPv4Ut1_1", "_CPPv4NUt1_a1AE", "_CPPv41fi"] {
        assert!(ids.contains(&id.to_string()), "missing {id}: {ids:?}");
    }
    let html = docutilsrs::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    let text = docutilsrs::text(&tree);
    for output in [&html, &text] {
        for signature in [
            "class [anonymous]",
            "union [anonymous]",
            "enum [anonymous]",
            "class [anonymous]::A",
            "int f(int [anonymous])",
        ] {
            assert!(output.contains(signature), "missing {signature}:\n{output}");
        }
    }
}

#[test]
fn c_short_references_skip_anonymous_member_scopes() {
    let source = "\
.. c:struct:: Data

   .. c:union:: @data

      .. c:var:: int a

   Short reference: :c:var:`Data.a`.
   Explicit reference: :c:var:`Data.@data.a`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { refuri, .. } if refuri == "#c.Data.@data.a"
    )));
    let html = docutilsrs::html5_writer::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(html.contains("Data.[anonymous].a"), "{html}");
}

#[test]
fn c_namespace_control_directives_do_not_render_as_objects() {
    let source = "\
.. c:namespace-push:: @alias

.. c:var:: int data

.. c:namespace-pop::
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    let html = docutilsrs::html5_writer::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains("id=\"c.@alias.data\""), "got: {html}");
    assert!(!html.contains("namespace-push"), "got: {html}");
    assert!(!html.contains("namespace-pop"), "got: {html}");
}

#[test]
fn c_alias_directive_renders_links_to_registered_declarations() {
    let source = "\
.. c:function:: int f(int i)

.. c:namespace-push:: @alias

.. c:var:: int data
   :no-contents-entry:
   :no-index-entry:

.. c:function:: int f(double k)
   :no-contents-entry:
   :no-index-entry:

.. c:alias:: data
             f
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Container { classes } if classes == "c-alias-list"
    )));
    let html = docutilsrs::html5_writer::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(!html.contains("c:alias data"), "got: {html}");
    assert!(
        html.matches("href=\"#c.@alias.data\"").count() >= 2,
        "alias should link to the data declaration: {html}"
    );
    assert!(
        html.matches("href=\"#c.@alias.f\"").count() >= 2,
        "alias should link to the function declaration: {html}"
    );
    assert!(
        html.contains("href=\"#c.@alias.f\">f</a>(double k)"),
        "alias lookup should prefer the current C namespace: {html}"
    );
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
fn c_namespace_lookup_fixture_resolves_local_names() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-c/ns_lookup.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("ns_lookup.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("ns_lookup").unwrap();

    env.resolve_xref_nodes(&mut tree, "ns_lookup");

    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        links.iter().filter(|uri| **uri == "#c.ns_lookup.i").count(),
        4
    );
    assert_eq!(
        links.iter().filter(|uri| **uri == "#c.ns_lookup.f").count(),
        2
    );
}

#[test]
fn c_and_cpp_no_index_entry_declarations_remain_cross_referenceable() {
    let source = "\
.. c:function:: void c_function()

.. c:function:: void c_hidden()
   :no-index-entry:

.. cpp:function:: void cpp_function()

.. cpp:function:: void cpp_hidden()
   :no-index-entry:

References: :c:func:`c_hidden` and :cpp:func:`cpp_hidden`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(links.contains(&"#c.c_hidden"));
    assert!(links.contains(&"#_CPPv410cpp_hiddenv"));
    assert!(
        env.c_domain
            .objects
            .contains_key(&("function".into(), "c_hidden".into()))
    );
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("function".into(), "cpp_hidden".into()))
    );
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
fn cpp_global_scope_nested_names_match_upstream() {
    let source = "\
.. cpp:class:: ::A

.. cpp:class:: ::A::B

.. cpp:function:: void f(::A a)

.. cpp:function:: void g(::A::B a)
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);

    for expected in ["_CPPv41A", "_CPPv4N1A1BE", "_CPPv41f1A", "_CPPv41gN1A1BE"] {
        assert!(
            ids.contains(&expected.to_string()),
            "expected canonical global-scope name anchor {expected}, got {ids:?}"
        );
    }
}

#[test]
fn cpp_type_definition_matrix_matches_upstream() {
    let declarations = [
        ("public bool public_b", "_CPPv48public_b"),
        ("typedef bool A::b", "_CPPv4N1A1bE"),
        ("typedef bool *b", "_CPPv41b"),
        ("typedef bool *const const_b", "_CPPv47const_b"),
        ("typedef bool *volatile const cv_b", "_CPPv44cv_b"),
        (
            "typedef bool *volatile const *pointer_b",
            "_CPPv49pointer_b",
        ),
        ("typedef bool &reference_b", "_CPPv411reference_b"),
        ("typedef bool array_b[]", "_CPPv47array_b"),
        ("typedef std::pair<int, int> coord", "_CPPv45coord"),
        ("typedef long long int foo", "_CPPv43foo"),
        (
            "typedef std::vector<std::pair<std::string, long long>> module::blah",
            "_CPPv4N6module4blahE",
        ),
        ("typedef std::function<void()> F0", "_CPPv42F0"),
        ("typedef std::function<R(A1, A2)> F1", "_CPPv42F1"),
        ("typedef std::function<R(A1, A2, A3)> F2", "_CPPv42F2"),
        (
            "typedef std::function<R(A1, A2, A3, As...)> F3",
            "_CPPv42F3",
        ),
        (
            "MyContainer::const_iterator",
            "_CPPv4N11MyContainer14const_iteratorE",
        ),
        (
            "public MyContainer::iterator",
            "_CPPv4N11MyContainer8iteratorE",
        ),
        ("typedef bool const right_const", "_CPPv411right_const"),
        ("typedef bool ::B::b", "_CPPv4N1B1bE"),
        ("using Alias0 = B", "_CPPv46Alias0"),
        ("using Alias1 = decltype(b)", "_CPPv46Alias1"),
        (
            "typedef void (*gpio_callback_t)(struct device *port, uint32_t pin)",
            "_CPPv415gpio_callback_t",
        ),
        (
            "typedef void (*function_pointer)(std::function<void(int i)> g)",
            "_CPPv416function_pointer",
        ),
        (
            "using TemplateAlias = A::template B<int>::template C<double>",
            "_CPPv413TemplateAlias",
        ),
        (
            "using OperatorAlias0 = Q<A::operator()>",
            "_CPPv414OperatorAlias0",
        ),
        (
            "using OperatorAlias1 = Q<A::operator()<int>>",
            "_CPPv414OperatorAlias1",
        ),
        (
            "using OperatorAlias2 = Q<A::operator bool>",
            "_CPPv414OperatorAlias2",
        ),
    ];
    let source = declarations
        .iter()
        .map(|(declaration, _)| format!(".. cpp:type:: {declaration}\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (_, expected) in declarations {
        assert!(
            ids.contains(&expected.to_string()),
            "expected canonical C++ type anchor {expected}, got {ids:?}"
        );
    }
}

#[test]
fn cpp_placeholder_type_parameters_match_upstream() {
    let declarations = [
        ("auto_ref", "Sortable auto &value", "R8Sortable"),
        (
            "const_auto_ref",
            "const Sortable auto &value",
            "RK8Sortable",
        ),
        (
            "decltype_ref",
            "Sortable decltype(auto) &value",
            "R8Sortable",
        ),
        (
            "const_decltype_ref",
            "const Sortable decltype(auto) &value",
            "RK8Sortable",
        ),
        (
            "spaced_decltype_ref",
            "Sortable decltype ( auto ) &value",
            "R8Sortable",
        ),
    ];
    let source = declarations
        .iter()
        .map(|(name, parameter, _)| format!(".. cpp:function:: void {name}({parameter})\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (name, _, parameter_code) in declarations {
        let expected = format!("_CPPv4{}{}{}", name.len(), name, parameter_code);
        assert!(
            ids.contains(&expected),
            "expected placeholder type anchor {expected}, got {ids:?}"
        );
    }
    let text = docutilsrs::text(&tree);
    assert!(
        text.contains("spaced_decltype_ref(Sortable decltype(auto) &value)"),
        "{text}"
    );
}

#[test]
fn cpp_fundamental_parameter_type_ids_match_upstream() {
    let source = "\
.. cpp:function:: void fw(wchar_t value)

.. cpp:function:: void fc8(char8_t value)

.. cpp:function:: void fc16(char16_t value)

.. cpp:function:: void fc32(char32_t value)

.. cpp:function:: void fnptr(std::nullptr_t value)

References: :cpp:func:`fw`, :cpp:func:`fc8`, :cpp:func:`fc16`,
:cpp:func:`fc32`, and :cpp:func:`fnptr`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in [
        "_CPPv42fww",
        "_CPPv43fc8Du",
        "_CPPv44fc16Ds",
        "_CPPv44fc32Di",
        "_CPPv45fnptrNSt9nullptr_tE",
    ] {
        assert!(
            ids.contains(&expected.to_string()),
            "expected the canonical fundamental-type anchor {expected}, got {ids:?}"
        );
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_fundamental_type_id_matrix_matches_upstream() {
    const TYPES: &[(&str, &str)] = &[
        ("void", "v"),
        ("bool", "b"),
        ("char", "c"),
        ("signed char", "a"),
        ("unsigned char", "h"),
        ("wchar_t", "w"),
        ("char32_t", "Di"),
        ("char16_t", "Ds"),
        ("char8_t", "Du"),
        ("short", "s"),
        ("short int", "s"),
        ("signed short", "s"),
        ("signed short int", "s"),
        ("unsigned short", "t"),
        ("unsigned short int", "t"),
        ("int", "i"),
        ("signed", "i"),
        ("signed int", "i"),
        ("unsigned", "j"),
        ("unsigned int", "j"),
        ("long", "l"),
        ("long int", "l"),
        ("signed long", "l"),
        ("signed long int", "l"),
        ("unsigned long", "m"),
        ("unsigned long int", "m"),
        ("long long", "x"),
        ("long long int", "x"),
        ("signed long long", "x"),
        ("signed long long int", "x"),
        ("__int64", "x"),
        ("unsigned long long", "y"),
        ("unsigned long long int", "y"),
        ("__int128", "n"),
        ("signed __int128", "n"),
        ("unsigned __int128", "o"),
        ("float", "f"),
        ("double", "d"),
        ("long double", "e"),
        ("__float80", "e"),
        ("_Float64x", "e"),
        ("__float128", "g"),
        ("_Float128", "g"),
        ("_Complex float", "Cf"),
        ("_Complex double", "Cd"),
        ("_Complex long double", "Ce"),
        ("_Imaginary float", "f"),
        ("_Imaginary double", "d"),
        ("_Imaginary long double", "e"),
        ("auto", "Da"),
        ("decltype(auto)", "Dc"),
        ("std::nullptr_t", "NSt9nullptr_tE"),
    ];

    fn permutations(words: &mut [&str], index: usize, output: &mut Vec<String>) {
        if index == words.len() {
            output.push(words.join(" "));
            return;
        }
        for next in index..words.len() {
            words.swap(index, next);
            permutations(words, index + 1, output);
            words.swap(index, next);
        }
    }

    let mut source = String::new();
    let mut expected = Vec::new();
    for (type_index, (ty, code)) in TYPES.iter().enumerate() {
        let mut forms = vec![ty.to_string()];
        if ty.contains(' ') {
            forms.push(ty.replace(' ', "  "));
            let mut words = ty.split_whitespace().collect::<Vec<_>>();
            permutations(&mut words, 0, &mut forms);
            forms.sort();
            forms.dedup();
        }
        for (form_index, form) in forms.into_iter().enumerate() {
            let name = format!("f{type_index}_{form_index}");
            source.push_str(&format!(".. cpp:function:: void {name}({form} value)\n\n"));
            expected.push(format!("_CPPv4{}{}{}", name.len(), name, code));
        }
    }

    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for anchor in expected {
        assert!(
            ids.contains(&anchor),
            "expected canonical fundamental-type anchor {anchor}, got {ids:?}"
        );
    }
}

#[test]
fn cpp_cv_and_ref_qualified_function_ids_match_upstream() {
    let source = "\
.. cpp:function:: int get_value() volatile const

.. cpp:function:: void MyClass::a_member_function() volatile const &

.. cpp:function:: void MyClass::rvalue_qualified() &&

References: :cpp:func:`get_value` and
:cpp:func:`MyClass::a_member_function` and
:cpp:func:`MyClass::rvalue_qualified`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in [
        "_CPPv4NVK9get_valueEv",
        "_CPPv4NVKR7MyClass17a_member_functionEv",
        "_CPPv4NO7MyClass16rvalue_qualifiedEv",
    ] {
        assert!(
            ids.contains(&expected.to_string()),
            "missing {expected}: {ids:?}"
        );
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_function_parameter_pointer_cv_ids_match_upstream() {
    let source = "\
.. cpp:function:: void f(int *volatile const p)

.. cpp:function:: void g(int *const p)

.. cpp:function:: void h(const int *const p)

References: :cpp:func:`f`, :cpp:func:`g`, and :cpp:func:`h`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in ["_CPPv41fPVCi", "_CPPv41gPCi", "_CPPv41hPCKi"] {
        assert!(
            ids.contains(&expected.to_string()),
            "expected the canonical pointer-cv function anchor {expected}, got {ids:?}"
        );
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_function_pointer_to_member_parameter_ids_match_upstream() {
    let source = "\
.. cpp:function:: void f(int C::*)

.. cpp:function:: void g(int C::*const)

.. cpp:function:: void h(int C::*volatile const)

.. cpp:function:: void i(int ::C::*)

References: :cpp:func:`f`, :cpp:func:`g`, :cpp:func:`h`, and :cpp:func:`i`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in [
        "_CPPv41fM1Ci",
        "_CPPv41gKM1Ci",
        "_CPPv41hVKM1Ci",
        "_CPPv41iM1Ci",
    ] {
        assert!(
            ids.contains(&expected.to_string()),
            "expected the canonical pointer-to-member anchor {expected}, got {ids:?}"
        );
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_member_function_pointer_parameter_ids_match_upstream() {
    let source = "\
.. cpp:function:: void f(int (C::*)(float, double))

.. cpp:function:: void g(void (C::*)() const &)

.. cpp:function:: void h(int (C::* member)(float, double))

References: :cpp:func:`f`, :cpp:func:`g`, and :cpp:func:`h`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in ["_CPPv41fM1CFifdE", "_CPPv41gM1CKRFvvE", "_CPPv41hM1CFifdE"] {
        assert!(
            ids.contains(&expected.to_string()),
            "expected the canonical member-function-pointer anchor {expected}, got {ids:?}"
        );
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_function_type_template_arguments_match_upstream_ids() {
    let source = "\
.. cpp:function:: void f(std::shared_ptr<int(double)> ptr)

References: :cpp:func:`f`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    assert!(
        ids.contains(&"_CPPv41fNSt10shared_ptrIFidEEE".to_string()),
        "expected the canonical function-type template argument anchor, got {ids:?}"
    );

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_function_pointer_parameter_ids_match_upstream() {
    let source = "\
.. cpp:function:: void f(float (*q)(double))

.. cpp:function:: void g(float *(*q)(double))

.. cpp:function:: void h(float *q(double))

References: :cpp:func:`f`, :cpp:func:`g`, and :cpp:func:`h`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in ["_CPPv41fPFfdE", "_CPPv41gPFPfdE", "_CPPv41hFPfdE"] {
        assert!(
            ids.contains(&expected.to_string()),
            "expected the canonical function-pointer parameter anchor {expected}, got {ids:?}"
        );
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_class_definition_matrix_registers_canonical_names() {
    let declarations = [
        ("public PublicClass", "_CPPv411PublicClass"),
        ("private PrivateClass", "_CPPv412PrivateClass"),
        ("FinalClass final", "_CPPv410FinalClass"),
        ("A::B::Nested", "_CPPv4N1A1B6NestedE"),
        ("BaseClass : Base", "_CPPv49BaseClass"),
        ("PrivateBase : private Base", "_CPPv411PrivateBase"),
        ("PublicBase : public Base", "_CPPv410PublicBase"),
        ("MultipleBases : Base, Other", "_CPPv413MultipleBases"),
        (
            "MixedBases : Base, protected Other, Third",
            "_CPPv410MixedBases",
        ),
        (
            "VirtualPrivateBase : virtual private Base",
            "_CPPv418VirtualPrivateBase",
        ),
        (
            "PrivateVirtualBase : private virtual Base",
            "_CPPv418PrivateVirtualBase",
        ),
        ("VirtualBase : Base, virtual Other", "_CPPv411VirtualBase"),
        (
            "PublicVirtualBase : public virtual Base",
            "_CPPv417PublicVirtualBase",
        ),
        ("BasePackEnd : Base, Other...", "_CPPv411BasePackEnd"),
        ("BasePackStart : Base..., Other", "_CPPv413BasePackStart"),
    ];
    let source = declarations
        .iter()
        .map(|(declaration, _)| format!(".. cpp:class:: {declaration}\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("class".into(), "FinalClass".into()))
    );
    assert!(
        !env.cpp_domain
            .objects
            .contains_key(&("class".into(), "final".into()))
    );
    assert!((0..tree.nodes_len()).any(|node_id| matches!(
        &tree.node(node_id).kind,
        NodeKind::ObjectDescription { sig_text, .. }
            if sig_text == "cpp:class VirtualPrivateBase : private virtual Base"
    )));
    for (_, expected) in declarations {
        assert!(
            ids.contains(&expected.to_string()),
            "expected class anchor {expected}, got {ids:?}"
        );
    }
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

#[test]
fn cpp_function_parentheses_setting_controls_implicit_titles() {
    let source = "\
.. cpp:function:: void f1(int value)

.. cpp:function:: void f2(int value)

.. cpp:function:: void paren_5::operator()(int value)

.. cpp:function:: void paren_6::operator()(int value)

Plain references: :cpp:func:`f1`, :cpp:func:`f2()`,
:cpp:func:`Explicit title <f1>`, :cpp:func:`paren_5::operator()`,
:cpp:func:`paren_6::operator()()`, and :cpp:any:`f1`.
";

    fn resolved_titles(add_parentheses: bool, source: &str) -> Vec<String> {
        let src = TempDir::new().unwrap();
        let doctrees = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), source).unwrap();
        let mut config = SphinxConfig::new_defaults();
        config.set("add_function_parentheses", ConfigVal::Bool(add_parentheses));
        let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(config, project, src.path(), doctrees.path());
        env.find_files().unwrap();
        env.read_all().unwrap();
        let mut tree = env.get_doctree("index").unwrap();
        env.resolve_xref_nodes(&mut tree, "index");

        (0..tree.nodes_len())
            .filter_map(|id| {
                if !matches!(tree.node(id).kind, NodeKind::Reference { .. }) {
                    return None;
                }
                let mut text = String::new();
                let mut pending = vec![id];
                while let Some(node_id) = pending.pop() {
                    let node = tree.node(node_id);
                    if let NodeKind::Text(value) = &node.kind {
                        text.push_str(value);
                    }
                    pending.extend(node.children.iter().rev().copied());
                }
                Some(text)
            })
            .collect()
    }

    assert_eq!(
        resolved_titles(true, source),
        [
            "f1()",
            "f2()",
            "Explicit title",
            "paren_5::operator()()",
            "paren_6::operator()()",
            "f1()",
        ]
    );
    assert_eq!(
        resolved_titles(false, source),
        [
            "f1",
            "f2",
            "Explicit title",
            "paren_5::operator()",
            "paren_6::operator()",
            "f1",
        ]
    );
}

#[test]
fn cpp_enum_class_and_enum_struct_register_scoped_enumerators() {
    let source = "\
.. cpp:enum-class:: MyScopedEnum

   .. cpp:enumerator:: Ready

.. cpp:enum-struct:: MyScopedStruct : int

   .. cpp:enumerator:: Item

References: :cpp:enum:`MyScopedEnum` and
:cpp:enumerator:`MyScopedEnum::Ready`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for (objtype, fullname) in [
        ("enum", "MyScopedEnum"),
        ("enumerator", "MyScopedEnum::Ready"),
        ("enum", "MyScopedStruct"),
        ("enumerator", "MyScopedStruct::Item"),
    ] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&(objtype.into(), fullname.into())),
            "missing {objtype} {fullname}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_member_arrays_and_bit_fields_register_the_declared_names() {
    let source = "\
.. cpp:class:: Storage

   .. cpp:member:: const std::string &name [ n ]

   .. cpp:member:: int b : 8 = 42

   .. cpp:member:: const std::string &default_name = 42

   .. cpp:member:: const std::vector<unsigned int, long> &vector_ref

   .. cpp:member:: module::myclass qualified_array[n]

   .. cpp:member:: int *const pointer

   .. cpp:member:: extern int external

   .. cpp:member:: thread_local int thread_local_member

   .. cpp:member:: thread_local extern int thread_local_extern

   .. cpp:member:: inline int inline_member

   .. cpp:member:: constinit int constinit_member

References: :cpp:member:`Storage::name` and :cpp:member:`Storage::b`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let members = [
        "name",
        "b",
        "default_name",
        "vector_ref",
        "qualified_array",
        "pointer",
        "external",
        "thread_local_member",
        "thread_local_extern",
        "inline_member",
        "constinit_member",
    ];
    for member in members {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&("member".into(), format!("Storage::{member}"))),
            "missing member {member}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in members
        .iter()
        .map(|member| format!("_CPPv4N7Storage{}{}E", member.len(), member))
    {
        assert!(ids.contains(&expected), "missing {expected}: {ids:?}");
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    let text = docutilsrs::text(&tree);
    assert!(
        text.contains("extern thread_local int thread_local_extern"),
        "{text}"
    );
}

#[test]
fn cpp_bit_field_widths_with_compact_syntax_register_member_names() {
    let source = "\
.. cpp:class:: Storage

   .. cpp:member:: int compact:3

   .. cpp:member:: int braced:8{42}

   .. cpp:member:: int expression:1 || new int{0}

References: :cpp:member:`Storage::compact`,
:cpp:member:`Storage::braced`, and :cpp:member:`Storage::expression`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for member in ["compact", "braced", "expression"] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&("member".into(), format!("Storage::{member}"))),
            "missing member {member}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in [
        "_CPPv4N7Storage7compactE",
        "_CPPv4N7Storage6bracedE",
        "_CPPv4N7Storage10expressionE",
    ] {
        assert!(
            ids.contains(&expected.to_string()),
            "missing {expected}: {ids:?}\n{}",
            docutilsrs::pseudo_xml(&tree)
        );
    }

    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_member_and_function_initializer_table_keeps_names_and_ids() {
    let source = "\
.. cpp:class:: Initializers

   .. cpp:member:: T plain

   .. cpp:member:: T assigned = 42

   .. cpp:member:: T empty = {}

   .. cpp:member:: T list = {42, 42, 42,}

   .. cpp:member:: T pack = {42, 42, args...}

   .. cpp:member:: T direct{}

   .. cpp:member:: T direct_list{42, 42, 42}

.. cpp:function:: void f(T value = {42, 42, 42})

References: :cpp:member:`Initializers::plain`,
:cpp:member:`Initializers::assigned`, :cpp:member:`Initializers::empty`,
:cpp:member:`Initializers::list`, :cpp:member:`Initializers::pack`,
:cpp:member:`Initializers::direct`, :cpp:member:`Initializers::direct_list`,
and :cpp:func:`f`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for member in [
        "plain",
        "assigned",
        "empty",
        "list",
        "pack",
        "direct",
        "direct_list",
    ] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&("member".into(), format!("Initializers::{member}"))),
            "missing member {member}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    assert!(
        ids.contains(&"_CPPv41f1T".to_string()),
        "missing initialized function anchor: {ids:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_member_declarations_with_semicolons_keep_canonical_names() {
    let source = "\
.. cpp:member:: int value;

References: :cpp:member:`value`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("member".into(), "value".into())),
        "member map: {:?}",
        env.cpp_domain.objects.keys().collect::<Vec<_>>()
    );

    let mut tree = env.get_doctree("index").unwrap();
    assert!(
        object_ids(&tree).contains(&"_CPPv45value".to_string()),
        "member IDs: {:?}",
        object_ids(&tree)
    );
    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_semicolon_fixture_registers_all_declaration_kinds() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/semicolon.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("semicolon.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for (objtype, name) in [
        ("class", "Class"),
        ("struct", "Struct"),
        ("union", "Union"),
        ("function", "f"),
        ("member", "member"),
        ("var", "var"),
        ("type", "Type"),
        ("type", "TypeDef"),
        ("type", "Alias"),
        ("concept", "Concept"),
        ("enum", "Enum"),
        ("enum", "EnumStruct"),
        ("enum", "EnumClass"),
        ("enumerator", "Enumerator"),
    ] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&(objtype.into(), name.into())),
            "missing {objtype} {name}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }

    let tree = env.get_doctree("semicolon").unwrap();
    assert!(
        !(0..tree.nodes_len())
            .any(|id| matches!(tree.node(id).kind, NodeKind::SystemMessage { .. })),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_call_operator_names_match_upstream_and_resolve_with_either_paren_form() {
    let source = "\
.. cpp:function:: void paren_5::operator()(int)

.. cpp:function:: void paren_6::operator()(int)

References: :cpp:func:`paren_5::operator()` and :cpp:func:`paren_6::operator()()`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let first = env
        .cpp_domain
        .objects
        .get(&("function".to_string(), "paren_5::operator()".to_string()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("call operator should use its complete canonical name");
    let second = env
        .cpp_domain
        .objects
        .get(&("function".to_string(), "paren_6::operator()".to_string()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("second call operator should use its complete canonical name");

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(links.contains(&format!("#{first}")));
    assert!(links.contains(&format!("#{second}")));
}

#[test]
fn cpp_conversion_and_symbol_operators_register_and_resolve_natively() {
    let source = "\
.. cpp:function:: bool Widget::operator bool() const

.. cpp:function:: int Widget::operator+(int value) const

References: :cpp:func:`Widget::operator bool() const` and
:cpp:func:`Widget::operator+(int) const`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let conversion_anchor = env
        .cpp_domain
        .objects
        .get(&("function".to_string(), "Widget::operator bool".to_string()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("conversion operator should retain its complete name");
    let plus_anchor = env
        .cpp_domain
        .objects
        .get(&("function".to_string(), "Widget::operator+".to_string()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("symbol operator should retain its complete name");

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(links.contains(&format!("#{conversion_anchor}")));
    assert!(links.contains(&format!("#{plus_anchor}")));
}

#[test]
fn cpp_literal_and_three_way_operators_keep_canonical_names() {
    let source = "\
.. cpp:function:: void Widget::operator\"\"_udl()

.. cpp:function:: bool Widget::operator<=>(const Widget &other) const

References: :cpp:func:`Widget::operator\"\"_udl()` and
:cpp:func:`Widget::operator<=>()`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let expected = [
        ("Widget::operator\"\"_udl", "user-defined literal operator"),
        ("Widget::operator<=>", "three-way comparison operator"),
    ];
    let anchors = expected.map(|(name, description)| {
        env.cpp_domain
            .objects
            .get(&("function".to_string(), name.to_string()))
            .map(|(_, anchor, _)| anchor.clone())
            .unwrap_or_else(|| panic!("{description} should keep its full name"))
    });

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for anchor in anchors {
        assert!(links.contains(&format!("#{anchor}")));
    }
}

#[test]
fn cpp_operator_lookup_fixture_matches_upstream_resolution() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/operator-lookup.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("operator-lookup.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("operator-lookup").unwrap();
    env.resolve_xref_nodes(&mut tree, "operator-lookup");

    let mut unresolved = unresolved_xrefs(&tree);
    unresolved.sort();
    let mut expected = vec![
        "xref cpp cpp-func int h()",
        "xref cpp cpp-func int operator+(bool, bool)",
        "xref cpp cpp-func int operator\"\"_udl()",
        "xref cpp cpp-func operator bool()",
    ];
    expected.sort();
    assert_eq!(unresolved, expected, "{}", docutilsrs::pseudo_xml(&tree));
}

#[test]
fn cpp_mixed_duplicate_declarations_report_upstream_style_warnings() {
    let source = ".. cpp:struct:: A\n.. cpp:function:: void A()\n.. cpp:struct:: A\n";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert_eq!(
        env.domain_warnings,
        [
            "index:2: WARNING: Duplicate C++ declaration, also defined at index:1. Declaration is '.. cpp:function:: void A()'.",
            "index:3: WARNING: Duplicate C++ declaration, also defined at index:1. Declaration is '.. cpp:struct:: A'.",
        ]
    );
}

#[test]
fn cpp_template_class_registration_preserves_template_name_and_parameter() {
    let source = ".. cpp:class:: template<typename T> Outer<T*>\n";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("class".into(), "Outer<T*>".into())),
        "{:?}",
        env.cpp_domain.objects.keys().collect::<Vec<_>>()
    );
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("templateParam".into(), "Outer<T*>::T".into())),
        "{:?}",
        env.cpp_domain.objects.keys().collect::<Vec<_>>()
    );
}

#[test]
fn cpp_template_domain_merge_preserves_parameters_and_resolves_xrefs() {
    let text1 = ".. cpp:class:: template <typename T> A\n";
    let text2 = "\
.. cpp:class:: template <typename T> template <typename U> A<T>::B

References: :cpp:class:`A` and :cpp:class:`A::B`.
";
    let (_src1, _doctrees1, mut env1) = make_env_with_file("text1.rst", text1);
    env1.find_files().unwrap();
    env1.read_all().unwrap();
    let (_src2, _doctrees2, mut env2) = make_env_with_file("text2.rst", text2);
    env2.find_files().unwrap();
    env2.read_all().unwrap();

    let anchor_a = env1.cpp_domain.objects[&("class".into(), "A".into())]
        .1
        .clone();
    let anchor_b = env2.cpp_domain.objects[&("class".into(), "A<T>::B".into())]
        .1
        .clone();
    env2.cpp_domain
        .merge_domaindata(&env1.cpp_domain, &["text1".to_string()]);

    for (objtype, name) in [
        ("class", "A"),
        ("templateParam", "A::T"),
        ("class", "A<T>::B"),
        ("class", "A::B"),
        ("templateParam", "A<T>::B::T"),
        ("templateParam", "A<T>::B::U"),
        ("templateParam", "A::B::T"),
        ("templateParam", "A::B::U"),
    ] {
        assert!(
            env2.cpp_domain
                .objects
                .contains_key(&(objtype.into(), name.into())),
            "missing merged {objtype} {name}: {:?}",
            env2.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }

    assert!(
        sphinxdocrs::domains::Domain::resolve_xref(&env2.cpp_domain, &env2, "text2", "class", "A")
            .is_some(),
        "merged class target missing from direct lookup: {:?}",
        env2.cpp_domain.objects.keys().collect::<Vec<_>>()
    );
    let mut tree = env2.get_doctree("text2").unwrap();
    env2.resolve_xref_nodes(&mut tree, "text2");
    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for anchor in [&anchor_a, &anchor_b] {
        assert!(
            links.iter().any(|uri| uri.ends_with(&format!("#{anchor}"))),
            "merged class xref did not use {anchor}: links={links:?}, unresolved={:?}\n{}",
            unresolved_xrefs(&tree),
            docutilsrs::pseudo_xml(&tree)
        );
    }
    assert!(
        unresolved_xrefs(&tree).is_empty(),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_template_packs_register_only_declared_parameter_names() {
    let source = "\
.. cpp:class:: template<typename... Ts, int... Ns> Pack<Ts, Ns>

.. cpp:class:: template<int X::*> MemberPointer

.. cpp:class:: template<int (Y::*)(bool)> MemberFunctionPointer

.. cpp:class:: template<int (Z::*member)(bool)> MemberFunctionPointerWithName<Z>

.. cpp:class:: template<typename T, int N = 2> Derived<T, N> : Base<T>

.. cpp:class:: template<typename...> Unnamed
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for (objtype, name) in [
        ("class", "Pack<Ts, Ns>"),
        ("templateParam", "Pack<Ts, Ns>::Ts"),
        ("templateParam", "Pack<Ts, Ns>::Ns"),
        ("class", "MemberPointer"),
        ("class", "MemberFunctionPointer"),
        ("class", "MemberFunctionPointerWithName<Z>"),
        ("templateParam", "MemberFunctionPointerWithName<Z>::member"),
        ("class", "Derived<T, N>"),
        ("templateParam", "Derived<T, N>::T"),
        ("templateParam", "Derived<T, N>::N"),
        ("class", "Unnamed"),
    ] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&(objtype.into(), name.into())),
            "missing {objtype} {name}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }
    for unnamed_parameter in [
        "MemberPointer::X",
        "MemberFunctionPointer::Y",
        "Unnamed::typename",
    ] {
        assert!(
            !env.cpp_domain
                .objects
                .contains_key(&("templateParam".into(), unnamed_parameter.into())),
            "unnamed template parameter {unnamed_parameter} must not be registered"
        );
    }
}

#[test]
fn cpp_function_templates_register_type_and_template_template_parameters() {
    let source = "\
.. cpp:function:: template<typename T, template<typename> class C> void process(C<T> value)

Template parameters: :cpp:templateparam:`process::T` and
:cpp:templateparam:`process::C`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for parameter in ["T", "C"] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&("templateParam".into(), format!("process::{parameter}"))),
            "missing function template parameter {parameter}: {:?}",
            env.cpp_domain.objects.keys().collect::<Vec<_>>()
        );
    }
    let function_anchor = env
        .cpp_domain
        .objects
        .get(&("function".into(), "process".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("function template should register");

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    assert_eq!(
        (0..tree.nodes_len())
            .filter(|&id| matches!(
                &tree.node(id).kind,
                NodeKind::Reference { refuri, .. } if refuri == &format!("#{function_anchor}")
            ))
            .count(),
        2,
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_requires_clause_functions_register_and_resolve() {
    let source = "\
.. cpp:function:: template<typename T> requires A auto f() -> void requires B

.. cpp:function:: template<typename T> requires A || B or C void g()

.. cpp:function:: void h() requires A || B || C

.. cpp:function:: Foo() requires A || B || C

.. cpp:function:: template<typename T> requires A && B || C and D void k()

References: :cpp:func:`f`, :cpp:func:`g`, :cpp:func:`h`, :cpp:func:`Foo`,
:cpp:func:`k`, and
:cpp:templateparam:`f::T`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for (name, objtype) in [
        ("f", "function"),
        ("g", "function"),
        ("h", "function"),
        ("Foo", "function"),
        ("k", "function"),
    ] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&(objtype.into(), name.into())),
            "requires-clause declaration {name} was not registered"
        );
    }
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("templateParam".into(), "f::T".into()))
    );

    let mut tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for expected in [
        "_CPPv4I0EIQaa1A1BE1fvv",
        "_CPPv4I0EIQoo1Aoo1B1CE1gvv",
        "_CPPv4IQoo1Aoo1B1CE1hv",
        "_CPPv4IQoo1Aoo1B1CE3Foov",
        "_CPPv4I0EIQooaa1A1Baa1C1DE1kvv",
    ] {
        assert!(
            ids.contains(&expected.to_string()),
            "missing constrained-function ID {expected}: {ids:?}"
        );
    }
    env.resolve_xref_nodes(&mut tree, "index");
    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_requires_clause_nonfunction_ids_match_upstream() {
    for (directive, declaration, expected) in [
        (
            "type",
            "template<typename T> requires IsValid<T> using T = true_type",
            "_CPPv4I0EIQ7IsValidI1TEE1T",
        ),
        (
            "class",
            "template<typename T> requires IsValid<T> class T : Base",
            "_CPPv4I0EIQ7IsValidI1TEE1T",
        ),
        (
            "union",
            "template<typename T> requires IsValid<T> union T",
            "_CPPv4I0EIQ7IsValidI1TEE1T",
        ),
        (
            "member",
            "template<typename T> requires IsValid<T> int Val = 7",
            "_CPPv4I0EIQ7IsValidI1TEE3Val",
        ),
    ] {
        let source = format!(".. cpp:{directive}:: {declaration}\n");
        let (_src, _doctrees, mut env) = make_env(&source);
        env.find_files().unwrap();
        env.read_all().unwrap();

        let tree = env.get_doctree("index").unwrap();
        assert!(
            object_ids(&tree).contains(&expected.to_string()),
            "missing constrained {directive} ID {expected}: {:?}\n{}",
            object_ids(&tree),
            docutilsrs::pseudo_xml(&tree)
        );
    }
}

#[test]
fn cpp_template_template_parameter_requires_clause_id_matches_upstream() {
    let source = "\
.. cpp:function:: template<template<typename T> requires R<T> typename X> void f()

References: :cpp:func:`f`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let expected = "_CPPv4II0EIQ1RI1TEE0E1fvv";
    assert!(
        object_ids(&tree).contains(&expected.to_string()),
        "missing template-template constraint ID {expected}: {:?}\n{}",
        object_ids(&tree),
        docutilsrs::pseudo_xml(&tree)
    );
    env.resolve_xref_nodes(&mut tree, "index");
    assert!(
        unresolved_xrefs(&tree).is_empty(),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_multiple_constrained_template_heads_keep_canonical_id() {
    let source = "\
.. cpp:function:: template<typename T> requires R<T> template<typename U> requires S<T> void A<T>::f() requires B

References: :cpp:func:`A<T>::f`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    let expected = "_CPPv4I0EIQ1RI1TEEI0EIQaa1SI1TE1BEN1A1fEvv";
    let ids = object_ids(&tree);
    assert!(
        ids.contains(&expected.to_string()),
        "missing multiple-template-head constraint ID {expected}: {ids:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    env.resolve_xref_nodes(&mut tree, "index");
    assert!(
        unresolved_xrefs(&tree).is_empty(),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_template_array_bound_expressions_match_upstream() {
    let mut expressions = [
        ("nullptr", "IE1CIALDnE_1aE"),
        ("true", "IE1CIAL1E_1aE"),
        ("false", "IE1CIAL0E_1aE"),
        ("5", "IE1CIAL5E_1aE"),
    ]
    .map(|(expression, id)| (expression.to_string(), format!("_CPPv4{id}")))
    .to_vec();
    for (expression, encoded) in [
        ("5_udl", "clL_Zli4_udlEL5EE"),
        ("5uludl", "clL_Zli5uludlEL5EE"),
        (r#""abc"_udl"#, "clL_Zli4_udlELA3_KcEE"),
        ("6.62607015e-34q_J", "clL_Zli3q_JEL6.62607015e-34EE"),
    ] {
        expressions.push((expression.to_string(), format!("_CPPv4IE1CIA{encoded}_1aE")));
    }
    for expression in [
        "5 + 42", "5 - 42", "5 * 42", "5 / 42", "5 % 42", "5 || 42", "5 && 42", "5 == 42",
        "5 != 42", "5 < 42", "5 > 42", "5 << 42", "5 >> 42",
    ] {
        let encoded = match expression {
            "5 + 42" => "plL5EL42E",
            "5 - 42" => "miL5EL42E",
            "5 * 42" => "mlL5EL42E",
            "5 / 42" => "dvL5EL42E",
            "5 % 42" => "rmL5EL42E",
            "5 || 42" => "ooL5EL42E",
            "5 && 42" => "aaL5EL42E",
            "5 == 42" => "eqL5EL42E",
            "5 != 42" => "neL5EL42E",
            "5 < 42" => "ltL5EL42E",
            "5 > 42" => "gtL5EL42E",
            "5 << 42" => "lsL5EL42E",
            "5 >> 42" => "rsL5EL42E",
            _ => expression,
        };
        expressions.push((expression.to_string(), format!("_CPPv4IE1CIA{encoded}_1aE")));
    }
    let integer_literals = [
        "5",
        "0",
        "075",
        "0x0123456789ABCDEF",
        "0XF",
        "0b1",
        "0B1",
        "0b0'1'0",
        "00'1'2",
        "0x0'1'2",
        "1'2'3",
    ];
    for literal in integer_literals {
        let literal_without_separators = literal.replace('\'', "");
        for (suffix, length) in [("_udl", 4), ("uludl", 5)] {
            let expression = format!("{literal}{suffix}");
            expressions.push((
                expression,
                format!("_CPPv4IE1CIAclL_Zli{length}{suffix}EL{literal_without_separators}EE_1aE"),
            ));
        }
        for unsigned in ["", "u", "U"] {
            for long in ["", "l", "L", "ll", "LL"] {
                for expression in [
                    format!("{literal}{unsigned}{long}"),
                    format!("{literal}{long}{unsigned}"),
                ] {
                    let encoded = format!("L{}E", expression.replace('\'', ""));
                    expressions.push((expression, format!("_CPPv4IE1CIA{encoded}_1aE")));
                }
            }
        }
    }
    let decimal_floats = [
        "5e42",
        "5e+42",
        "5e-42",
        "5.",
        "5.e42",
        "5.e+42",
        "5.e-42",
        ".5",
        ".5e42",
        ".5e+42",
        ".5e-42",
        "5.0",
        "5.0e42",
        "5.0e+42",
        "5.0e-42",
        "1'2'3e7'8'9",
        "1'2'3.e7'8'9",
        ".4'5'6e7'8'9",
        "1'2'3.4'5'6e7'8'9",
    ];
    let hexadecimal_floats = [
        "ApF",
        "Ap+F",
        "Ap-F",
        "A.",
        "A.pF",
        "A.p+F",
        "A.p-F",
        ".A",
        ".ApF",
        ".Ap+F",
        ".Ap-F",
        "A.B",
        "A.BpF",
        "A.Bp+F",
        "A.Bp-F",
        "A'B'Cp1'2'3",
        "A'B'C.p1'2'3",
        ".D'E'Fp1'2'3",
        "A'B'C.D'E'Fp1'2'3",
    ];
    for suffix in ["", "f", "F", "l", "L"] {
        for literal in decimal_floats {
            let expression = format!("{literal}{suffix}");
            let encoded = format!("L{}E", expression.replace('\'', ""));
            expressions.push((expression, format!("_CPPv4IE1CIA{encoded}_1aE")));
        }
        for literal in hexadecimal_floats {
            let expression = format!("0x{literal}{suffix}");
            let encoded = format!("L{}E", expression.replace('\'', ""));
            expressions.push((expression, format!("_CPPv4IE1CIA{encoded}_1aE")));
        }
    }
    for literal in decimal_floats {
        let literal_without_separators = literal.replace('\'', "");
        for suffix in ["_udl", "fudl"] {
            let expression = format!("{literal}{suffix}");
            expressions.push((
                expression,
                format!("_CPPv4IE1CIAclL_Zli4{suffix}EL{literal_without_separators}EE_1aE"),
            ));
        }
    }
    for literal in hexadecimal_floats {
        let literal_without_separators = format!("0x{}", literal.replace('\'', ""));
        let expression = format!("0x{literal}_udl");
        expressions.push((
            expression,
            format!("_CPPv4IE1CIAclL_Zli4_udlEL{literal_without_separators}EE_1aE"),
        ));
    }
    let character_values = [
        (r#"'a'"#, "97"),
        (r#"'\n'"#, "10"),
        (r#"'\012'"#, "10"),
        (r#"'\0'"#, "0"),
        (r#"'\x0a'"#, "10"),
        (r#"'\x0A'"#, "10"),
        (r#"'\u0a42'"#, "2626"),
        (r#"'\u0A42'"#, "2626"),
        (r#"'\U0001f34c'"#, "127820"),
        (r#"'\U0001F34C'"#, "127820"),
    ];
    for (prefix, type_code) in [("", "c"), ("u8", "c"), ("u", "Ds"), ("U", "Di"), ("L", "w")] {
        for (literal, value) in character_values {
            let expression = format!("{prefix}{literal}");
            expressions.push((expression, format!("_CPPv4IE1CIA{type_code}{value}_1aE")));
            let expression = format!("{prefix}{literal}_udl");
            expressions.push((
                expression,
                format!("_CPPv4IE1CIAclL_Zli4_udlE{type_code}{value}E_1aE"),
            ));
        }
    }
    let string_literal = r#""abc\"cba""#;
    expressions.push((
        string_literal.to_string(),
        "_CPPv4IE1CIALA8_KcE_1aE".to_string(),
    ));
    for expression in [
        "int*",
        "int *const*",
        "int *volatile*",
        "int *restrict*",
        "int *(*)(double)",
        "const int*",
        "__int64",
        "unsigned __int64",
        "(5)",
        "C",
        "A(2)",
        "A[2]",
        "a.b.c",
        "a->b->c",
        "i++",
        "i--",
        "++5",
        "--5",
        "*5",
        "&5",
        "+5",
        "-5",
        "!5",
        "not 5",
        "~5",
        "compl 5",
        "sizeof...(a)",
        "sizeof(T)",
        "sizeof -42",
        "alignof(T)",
        "noexcept(-42)",
        "new int",
        "new volatile int",
        "new int[42]",
        "new int()",
        "new int(5, 42)",
        "::new int",
        "new int{{}}",
        "new int{{5, 42}}",
        "delete p",
        "delete [] p",
        "::delete p",
        "::delete [] p",
        "(int)2",
        "A < 42",
        "A<1>::value",
        "A <= 42",
        "A > 42",
        "A << 42",
        "A >> 42",
        "A <=> 42",
        "5 or 42",
        "5 and 42",
        "dynamic_cast<T&>(i)++",
        "static_cast<T&>(i)++",
        "reinterpret_cast<T&>(i)++",
        "const_cast<T&>(i)++",
        "typeid(T).name",
        "typeid(a + b).name",
        "(... + Ns)",
        "(Ns + ...)",
        "(Ns + ... + 0)",
        "5 | 42",
        "5 bitor 42",
        "5 ^ 42",
        "5 xor 42",
        "5 & 42",
        "5 bitand 42",
        "5 not_eq 42",
        "5 <= 42",
        "5 >= 42",
        "5 <=> 42",
        "A <=> 42",
        "5 .* 42",
        "5 ->* 42",
        "5 ? 7 : 3",
        "a = 5",
        "a *= 5",
        "a /= 5",
        "a %= 5",
        "a += 5",
        "a -= 5",
        "a >>= 5",
        "a <<= 5",
        "a &= 5",
        "a and_eq 5",
        "a ^= 5",
        "a xor_eq 5",
        "a |= 5",
        "a or_eq 5",
        "a = {{1, 2, 3}}",
        "5 = 6 = 7",
        "5 = 6 ? 7 = 8 : 3",
        "a, 5",
        "a(b(c, 1 + d...)..., e(f..., g))",
        "operator()()",
        "operator()<int>()",
    ] {
        let encoded = match expression {
            "5 + 42" => "plL5EL42E",
            "5 - 42" => "miL5EL42E",
            "5 * 42" => "mlL5EL42E",
            "5 / 42" => "dvL5EL42E",
            "5 % 42" => "rmL5EL42E",
            "a = 5" => "aS1aL5E",
            "a *= 5" => "mL1aL5E",
            "a /= 5" => "dV1aL5E",
            "a %= 5" => "rM1aL5E",
            "a += 5" => "pL1aL5E",
            "a -= 5" => "mI1aL5E",
            "a >>= 5" => "rS1aL5E",
            "a <<= 5" => "lS1aL5E",
            "a &= 5" | "a and_eq 5" => "aN1aL5E",
            "a ^= 5" | "a xor_eq 5" => "eO1aL5E",
            "a |= 5" | "a or_eq 5" => "oR1aL5E",
            "5 = 6 = 7" => "aSL5EaSL6EL7E",
            "5 = 6 ? 7 = 8 : 3" => "aSL5EquL6EaSL7EL8EL3E",
            "a, 5" => "cm1aL5E",
            "a = {{1, 2, 3}}" => "aS1ailL1EL2EL3EE",
            "5 ? 7 : 3" => "quL5EL7EL3E",
            "a(b(c, 1 + d...)..., e(f..., g))" => "cl1aspcl1b1cspplL1E1dEcl1esp1f1gEE",
            "operator()()" => "clclE",
            "operator()<int>()" => "clclIiEE",
            "5 || 42" | "5 or 42" => "ooL5EL42E",
            "5 && 42" | "5 and 42" => "aaL5EL42E",
            "5 | 42" | "5 bitor 42" => "orL5EL42E",
            "5 ^ 42" | "5 xor 42" => "eoL5EL42E",
            "5 & 42" | "5 bitand 42" => "anL5EL42E",
            "5 == 42" => "eqL5EL42E",
            "5 != 42" | "5 not_eq 42" => "neL5EL42E",
            "5 <= 42" => "leL5EL42E",
            "5 >= 42" => "geL5EL42E",
            "5 < 42" => "ltL5EL42E",
            "5 > 42" => "gtL5EL42E",
            "5 <=> 42" => "ssL5EL42E",
            "5 << 42" => "lsL5EL42E",
            "5 >> 42" => "rsL5EL42E",
            "5 .* 42" => "dsL5EL42E",
            "5 ->* 42" => "pmL5EL42E",
            "A < 42" => "lt1AL42E",
            "A <= 42" => "le1AL42E",
            "A > 42" => "gt1AL42E",
            "A <=> 42" => "ss1AL42E",
            "A << 42" => "ls1AL42E",
            "A >> 42" => "rs1AL42E",
            "sizeof...(a)" => "sZ1a",
            "sizeof(T)" => "st1T",
            "sizeof -42" => "szngL42E",
            "alignof(T)" => "at1T",
            "noexcept(-42)" => "nxngL42E",
            "(int)2" => "cviL2E",
            "new int" | "::new int" => "nw_iE",
            "new volatile int" => "nw_ViE",
            "new int[42]" => "nw_AL42E_iE",
            "new int()" => "nw_ipiE",
            "new int(5, 42)" => "nw_ipiL5EL42EE",
            "new int{{}}" => "nw_iilE",
            "new int{{5, 42}}" => "nw_iilL5EL42EE",
            "delete p" | "::delete p" => "dl1p",
            "delete [] p" | "::delete [] p" => "da1p",
            "A(2)" => "cl1AL2EE",
            "A[2]" => "ix1AL2E",
            "a.b.c" => "dtdt1a1b1c",
            "a->b->c" => "ptpt1a1b1c",
            "i++" => "pp1i",
            "i--" => "mm1i",
            "typeid(T).name" => "dtti1T4nameE",
            "typeid(a + b).name" => "dttepl1a1b4nameE",
            "dynamic_cast<T&>(i)++" => "ppdcR1T1i",
            "static_cast<T&>(i)++" => "ppscR1T1i",
            "reinterpret_cast<T&>(i)++" => "pprcR1T1i",
            "const_cast<T&>(i)++" => "ppccR1T1i",
            "this" => "fpT",
            "++5" => "pp_L5E",
            "--5" => "mm_L5E",
            "*5" => "deL5E",
            "&5" => "adL5E",
            "!5" | "not 5" => "ntL5E",
            "~5" | "compl 5" => "coL5E",
            "+5" => "psL5E",
            "-5" => "ngL5E",
            "(5)" => "L5E",
            "C" => "1C",
            other => other,
        };
        expressions.push((expression.to_string(), format!("_CPPv4IE1CIA{encoded}_1aE")));
    }
    expressions.sort_by(|left, right| left.0.cmp(&right.0));
    expressions.dedup_by(|left, right| left.0 == right.0);
    let source = expressions
        .iter()
        .map(|(expression, _)| format!(".. cpp:class:: template<> C<a[{expression}]>\n\n"))
        .collect::<String>();
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    for (_, expected) in expressions {
        assert!(ids.contains(&expected), "expected {expected}, got {ids:?}");
    }
}

#[test]
fn cpp_unicode_character_literal_template_bound_uses_encoded_expression_id() {
    let source = r".. cpp:class:: template<> C<a[u8'\U0001F34C']>
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let ids = object_ids(&tree);
    assert!(
        ids.contains(&"_CPPv4IE1CIAc127820_1aE".to_string()),
        "{ids:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_template_operator_call_expression_id_matches_upstream() {
    let source = ".. cpp:class:: template<> C<a[operator()()]>\n";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let tree = env.get_doctree("index").unwrap();
    let expected = "_CPPv4IE1CIAclclE_1aE";
    assert!(
        object_ids(&tree).contains(&expected.to_string()),
        "expected {expected}: {}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_template_argument_expression_table_matches_upstream() {
    let source = "\
.. cpp:function:: template<typename F> void allow(F *f, typename func<F, B, G != 1>::type tt)

.. cpp:type:: template<typename T> using enable_if_not_array_t = std::enable_if_t<!is_array<T>::value, int>

References: :cpp:func:`allow` and :cpp:type:`enable_if_not_array_t`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let function_anchor = env
        .cpp_domain
        .objects
        .get(&("function".into(), "allow".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("function template should register");
    let alias_anchor = env
        .cpp_domain
        .objects
        .get(&("type".into(), "enable_if_not_array_t".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("using alias should register");
    assert_eq!(
        function_anchor,
        "_CPPv4I0E5allowvP1FN4funcI1F1BXne1GL1EEE4typeE"
    );
    assert_eq!(alias_anchor, "_CPPv4I0E21enable_if_not_array_t");

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(links.contains(&format!("#{function_anchor}").as_str()));
    assert!(links.contains(&format!("#{alias_anchor}").as_str()));
    assert!(
        unresolved_xrefs(&tree).is_empty(),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_template_and_const_member_ids_match_upstream_docs() {
    let (_src, _doctrees, mut env) =
        make_env(include_str!("../../sphinx/doc/usage/domains/cpp.rst"));
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    let ids = object_ids(&tree);
    assert!(
        !ids.iter().any(|id| id == "cpp-"),
        "namespace-pop directives must not create anchors: {ids:?}"
    );
    let signatures = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes.split_whitespace().any(|class| class == "cpp")
                && (sig_text.contains("Iterator")
                    || sig_text.contains("overload_example")
                    || sig_text.contains("double d")
                    || sig_text.contains("It r")
                    || sig_text.contains("Outer")
                    || sig_text.contains("Inner")) =>
            {
                let mut parents = Vec::new();
                let mut parent = tree.node(id).parent;
                while let Some(parent_id) = parent {
                    if let NodeKind::ObjectDescription { sig_text, .. } = &tree.node(parent_id).kind
                    {
                        parents.push(sig_text.clone());
                    }
                    parent = tree.node(parent_id).parent;
                }
                Some((ids.clone(), sig_text.clone(), parents, tree.node(id).line))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    for expected in [
        "_CPPv4I0ENSt8IteratorE",
        "_CPPv4NSt8Iterator1rE",
        "_CPPv4NK16overload_example1C1fEd",
        "_CPPv4I0EN7Wrapper5OuterE",
        "_CPPv4I0EN7Wrapper5Outer5InnerE",
        "_CPPv4IE5OuterIiE",
        "_CPPv4IEN5OuterIiE5InnerIbEE",
        "_CPPv4I0E5OuterIP1TE",
    ] {
        assert!(
            ids.iter().any(|id| id == expected),
            "missing {expected}: {ids:?}; signatures: {signatures:?}"
        );
    }

    let member_links = (0..tree.nodes_len())
        .filter(|&id| {
            matches!(
                &tree.node(id).kind,
                NodeKind::Reference { refuri, .. } if refuri == "#_CPPv4NSt8Iterator1rE"
            )
        })
        .count();
    assert_eq!(member_links, 4, "C++ expression roles should resolve");
}

#[test]
fn cpp_arbitrary_overload_xref_selects_first_matching_declaration() {
    let source = "\
.. cpp:namespace-push:: overload_example
.. cpp:class:: C
   :no-contents-entry:
   :no-index-entry:

   .. cpp:function:: void f(double d) const
      :no-contents-entry:
      :no-index-entry:
   .. cpp:function:: void f()
      :no-contents-entry:
      :no-index-entry:

Arbitrary overload: :cpp:func:`C::f`
Also arbitrary overload: :cpp:func:`C::f()`
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        links
            .iter()
            .filter(|&&link| link == "#_CPPv4NK16overload_example1C1fEd")
            .count(),
        2,
        "both arbitrary overload spellings should target the first declaration: {links:?}"
    );
}

#[test]
fn cpp_function_signature_xrefs_select_matching_overloads() {
    let source = "\
.. cpp:namespace-push:: overload_example
.. cpp:class:: C
   :no-contents-entry:
   :no-index-entry:

   .. cpp:function:: void f(double d) const
      :no-contents-entry:
      :no-index-entry:
   .. cpp:function:: void f(double d)
      :no-contents-entry:
      :no-index-entry:
   .. cpp:function:: void f(int i)
      :no-contents-entry:
      :no-index-entry:
   .. cpp:function:: void f()
      :no-contents-entry:
      :no-index-entry:

Exact overloads:
:cpp:func:`void C::f()`,
:cpp:func:`void C::f(int)`,
:cpp:func:`void C::f(double)`,
:cpp:func:`void C::f(double) const`
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for anchor in [
        "#_CPPv4N16overload_example1C1fEv",
        "#_CPPv4N16overload_example1C1fEi",
        "#_CPPv4N16overload_example1C1fEd",
        "#_CPPv4NK16overload_example1C1fEd",
    ] {
        assert!(
            links.contains(&anchor),
            "expected the matching overload anchor {anchor}: {links:?}\n{}",
            docutilsrs::pseudo_xml(&tree)
        );
    }
}

#[test]
fn cpp_template_introduction_ids_match_upstream() {
    let source = "\
.. cpp:function:: std::Iterator{It} void advance(It &it)

.. cpp:class:: std::LessThanComparable{T} MySortedContainer
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    let ids = object_ids(&tree);
    assert!(
        ids.iter()
            .any(|id| id == "_CPPv4I0EXNSt8IteratorEI2ItEE7advancevR2It"),
        "missing constrained function-template id: {ids:?}"
    );
    assert!(
        ids.iter()
            .any(|id| id == "_CPPv4I0EXNSt18LessThanComparableEI1TEE17MySortedContainer"),
        "missing constrained class-template id: {ids:?}"
    );
}

#[test]
fn cpp_function_signature_xrefs_keep_return_type_in_visible_title() {
    let source = "\
.. cpp:function:: void C::f()

Specific overload: :cpp:func:`void C::f()`.
Also through any: :cpp:any:`void C::f()`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    let titles = (0..tree.nodes_len())
        .filter_map(|id| {
            if !matches!(tree.node(id).kind, NodeKind::Reference { .. }) {
                return None;
            }
            let mut title = String::new();
            let mut pending = vec![id];
            while let Some(node_id) = pending.pop() {
                let node = tree.node(node_id);
                if let NodeKind::Text(value) = &node.kind {
                    title.push_str(value);
                }
                pending.extend(node.children.iter().rev().copied());
            }
            Some(title)
        })
        .collect::<Vec<_>>();
    assert_eq!(titles, ["void C::f()", "void C::f()"]);
}

#[test]
fn cpp_function_xref_parser_accepts_name_and_return_type_forms() {
    let source = "\
.. cpp:function:: void f()

.. cpp:function:: T g()

References: :cpp:func:`f`, :cpp:func:`f()`,
:cpp:func:`void f()`, and :cpp:func:`T g()`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        links,
        ["#_CPPv41fv", "#_CPPv41fv", "#_CPPv41fv", "#_CPPv41gv"]
    );
    assert!(unresolved_xrefs(&tree).is_empty());
}

#[test]
fn cpp_template_introduction_signatures_link_concepts() {
    let source = "\
.. cpp:concept:: template<typename It> std::Iterator

.. cpp:function:: std::Iterator{It} void advance(It &it)
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();

    let references = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                sig_text,
                signature_references,
                ..
            } if classes.split_whitespace().any(|class| class == "cpp")
                && sig_text.contains("advance") =>
            {
                Some((sig_text, signature_references))
            }
            _ => None,
        })
        .expect("constrained function signature should be present");
    assert!(references.1.iter().any(|reference| {
        &references.0[reference.start..reference.end] == "Iterator"
            && reference.uri == "#_CPPv4I0ENSt8IteratorE"
    }));
}

#[test]
fn cpp_concept_introduced_class_name_resolves_in_expression_roles() {
    let source = "\
.. cpp:concept:: template<typename T> std::LessThanComparable

.. cpp:class:: std::LessThanComparable{T} MySortedContainer

Expression: :cpp:expr:`const MySortedContainer<int>&`.
Text: :cpp:texpr:`const MySortedContainer<int>&`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let anchor = env
        .cpp_domain
        .objects
        .get(&("class".into(), "MySortedContainer".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("concept-introduced class name should be registered");
    assert_eq!(
        anchor,
        "_CPPv4I0EXNSt18LessThanComparableEI1TEE17MySortedContainer"
    );

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .filter(|uri| **uri == format!("#{anchor}"))
        .count();
    assert_eq!(links, 2, "{}", docutilsrs::pseudo_xml(&tree));
    assert!(
        unresolved_xrefs(&tree).is_empty(),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_anonymous_member_xrefs_resolve_with_and_without_scope() {
    let source = "\
.. cpp:class:: Data

   .. cpp:union:: @data

      .. cpp:var:: int a

Explicit: :cpp:var:`Data::@data::a`. Short: :cpp:var:`Data::a`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter(|&id| {
            matches!(
                &tree.node(id).kind,
                NodeKind::Reference { refuri, .. } if refuri == "#_CPPv4N4DataUt4_data1aE"
            )
        })
        .count();
    assert_eq!(
        links, 2,
        "both C++ anonymous-member references should resolve"
    );
    let titles = (0..tree.nodes_len())
        .filter_map(|id| {
            if !matches!(tree.node(id).kind, NodeKind::Reference { .. }) {
                return None;
            }
            let mut title = String::new();
            let mut pending = vec![id];
            while let Some(node_id) = pending.pop() {
                let node = tree.node(node_id);
                if let NodeKind::Text(value) = &node.kind {
                    title.push_str(value);
                }
                pending.extend(node.children.iter().rev().copied());
            }
            Some(title)
        })
        .collect::<Vec<_>>();
    assert_eq!(titles, ["Data::[anonymous]::a", "Data::a"]);
}

#[test]
fn c_function_parameter_references_link_to_the_function_anchor() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-c/function_param_target.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("function_param_target.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("function_param_target").unwrap();

    env.resolve_xref_nodes(&mut tree, "function_param_target");

    let linked_references = (0..tree.nodes_len())
        .filter(|&id| {
            matches!(
                &tree.node(id).kind,
                NodeKind::Reference { refuri, .. }
                    if refuri == "#c.function_param_target.f"
            )
        })
        .count();
    assert_eq!(linked_references, 2, "{}", docutilsrs::pseudo_xml(&tree));
    assert!(
        env.c_domain
            .objects
            .contains_key(&("functionParam".into(), "i".into()))
    );
}

#[test]
fn c_field_role_fixture_preserves_function_parameter_fields() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-c/field-role.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("field-role.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("field-role").unwrap();
    env.resolve_xref_nodes(&mut tree, "field-role");

    let field_list = (0..tree.nodes_len())
        .find(|&id| matches!(tree.node(id).kind, NodeKind::FieldList))
        .expect("C function should retain its field list");
    assert_eq!(tree.node(field_list).children.len(), 1);
    assert_eq!(
        (0..tree.nodes_len())
            .filter(|&id| matches!(tree.node(id).kind, NodeKind::ListItem))
            .count(),
        2,
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
    assert!(
        env.c_domain
            .objects
            .contains_key(&("function".into(), "f".into()))
    );
    assert!(unresolved_xrefs(&tree).is_empty());
}

#[test]
fn c_function_info_fields_group_parameters_and_return_values() {
    let source = "\
.. c:function:: int compute(int value)

   :param value: value to compute
   :returns: calculated value
   :retval NULL: if input is invalid
   :retval ERROR: if computation fails
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let field_list = (0..tree.nodes_len())
        .find(|&id| matches!(tree.node(id).kind, NodeKind::FieldList))
        .expect("C function should retain its info fields");
    assert_eq!(tree.node(field_list).children.len(), 3);
    assert_eq!(
        (0..tree.nodes_len())
            .filter(|&id| matches!(tree.node(id).kind, NodeKind::ListItem))
            .count(),
        3
    );
    let text = docutilsrs::text_writer::text(&tree);
    assert!(text.contains("Parameters:"), "{text}");
    assert!(text.contains("Returns:"), "{text}");
    assert!(text.contains("Return values:"), "{text}");
    assert!(text.contains("value to compute"), "{text}");
    assert!(text.contains("if input is invalid"), "{text}");
}

#[test]
fn cpp_function_info_fields_group_parameters_exceptions_and_returns() {
    let source = "\
.. cpp:function:: int compute(int value)

   :param value: value to compute
   :throws Error: if the input is invalid
   :throws Warning: if the result is approximate
   :retval -1: on failure
   :returns: the computed result
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let field_list = (0..tree.nodes_len())
        .find(|&id| matches!(tree.node(id).kind, NodeKind::FieldList))
        .expect("C++ function should retain its info fields");
    assert_eq!(tree.node(field_list).children.len(), 4);
    assert_eq!(
        (0..tree.nodes_len())
            .filter(|&id| matches!(tree.node(id).kind, NodeKind::ListItem))
            .count(),
        4
    );
    let text = docutilsrs::text_writer::text(&tree);
    for label in ["Parameters:", "Throws:", "Return values:", "Returns:"] {
        assert!(text.contains(label), "missing {label}:\n{text}");
    }
    assert!(text.contains("if the input is invalid"), "{text}");
    assert!(text.contains("the computed result"), "{text}");
}

#[test]
fn cpp_field_role_fixture_preserves_function_exception_fields() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/field-role.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("field-role.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let mut tree = env.get_doctree("field-role").unwrap();
    env.resolve_xref_nodes(&mut tree, "field-role");

    let field_list = (0..tree.nodes_len())
        .find(|&id| matches!(tree.node(id).kind, NodeKind::FieldList))
        .expect("C++ function should retain its field list");
    assert_eq!(tree.node(field_list).children.len(), 1);
    assert_eq!(
        (0..tree.nodes_len())
            .filter(|&id| matches!(tree.node(id).kind, NodeKind::ListItem))
            .count(),
        2,
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
    assert!(
        env.cpp_domain
            .objects
            .contains_key(&("function".into(), "f".into()))
    );
    assert!(unresolved_xrefs(&tree).is_empty());
}

#[test]
fn c_semicolon_declaration_table_registers_objects_without_diagnostics() {
    let source = "\
.. c:member:: int member;

.. c:var:: int var;

.. c:function:: void f();

.. c:struct:: Struct;

.. c:union:: Union;

.. c:enum:: Enum;

.. c:enumerator:: Enumerator;

.. c:type:: Type;

.. c:type:: int TypeDef;
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    for (objtype, name) in [
        ("member", "member"),
        ("var", "var"),
        ("function", "f"),
        ("struct", "Struct"),
        ("union", "Union"),
        ("enum", "Enum"),
        ("enumerator", "Enumerator"),
        ("type", "Type"),
        ("type", "TypeDef"),
    ] {
        assert!(
            env.c_domain
                .objects
                .contains_key(&(objtype.into(), name.into())),
            "missing {objtype} {name}: {:?}",
            env.c_domain.objects.keys().collect::<Vec<_>>()
        );
    }

    let tree = env.get_doctree("index").unwrap();
    assert!(
        !(0..tree.nodes_len())
            .any(|id| matches!(tree.node(id).kind, NodeKind::SystemMessage { .. })),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn c_and_cpp_function_pointer_parameters_register_all_parameter_targets() {
    let source = "\
.. c:function:: void c_api(void (*callback)(int, double), int status, struct Device *device)

.. cpp:function:: void cpp_api(void (*callback)(std::pair<int, double>, int), int status, const std::pair<int, double>& value)

C parameters: :c:var:`c_api.callback`, :c:var:`c_api.status`, :c:var:`c_api.device`.

C++ parameters: :cpp:var:`cpp_api::callback`, :cpp:var:`cpp_api::status`, :cpp:var:`cpp_api::value`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let c_anchor = env
        .c_domain
        .objects
        .get(&("function".to_string(), "c_api".to_string()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("C function should be registered");
    let cpp_anchor = env
        .cpp_domain
        .objects
        .get(&("function".to_string(), "cpp_api".to_string()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("C++ function should be registered");

    for parameter in ["callback", "status", "device"] {
        assert!(
            env.c_domain
                .objects
                .contains_key(&("functionParam".into(), format!("c_api.{parameter}"))),
            "C parameter {parameter} should resolve to {c_anchor}"
        );
    }
    for parameter in ["callback", "status", "value"] {
        assert!(
            env.cpp_domain
                .objects
                .contains_key(&("functionParam".into(), format!("cpp_api::{parameter}"))),
            "C++ parameter {parameter} should resolve to {cpp_anchor}"
        );
    }

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for expected in [c_anchor.as_str(), cpp_anchor.as_str()] {
        assert_eq!(
            links
                .iter()
                .filter(|uri| **uri == format!("#{expected}"))
                .count(),
            3,
            "all parameter references should resolve to {expected}"
        );
    }
}

#[test]
fn c_expression_roles_link_each_declared_identifier() {
    let source = "\
.. c:var:: int a

.. c:function:: int f(int i)

An expression: :c:expr:`a * f(a)` (or as text: :c:texpr:`a * f(a)`).
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        links.iter().filter(|uri| **uri == "#c.a").count(),
        4,
        "C expression roles should link each variable occurrence"
    );
    assert_eq!(
        links.iter().filter(|uri| **uri == "#c.f").count(),
        2,
        "C expression roles should link function identifiers"
    );
}

#[test]
fn cpp_expression_roles_link_each_declared_identifier() {
    let source = "\
.. cpp:var:: int a

.. cpp:function:: int f(int i)

Expression: :cpp:expr:`a * f(a)`. Text expression: :cpp:texpr:`a * f(a)`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        links.iter().filter(|uri| **uri == "#_CPPv41a").count(),
        4,
        "C++ expression roles should link each variable occurrence"
    );
    assert_eq!(
        links.iter().filter(|uri| **uri == "#_CPPv41fi").count(),
        2,
        "C++ expression roles should link function identifiers"
    );
}

#[test]
fn c_and_cpp_expression_roles_link_identifiers_across_operator_spellings() {
    let expressions = [
        ("a + b", 1, 1),
        ("a - b", 1, 1),
        ("a * b", 1, 1),
        ("a / b", 1, 1),
        ("a % b", 1, 1),
        ("a | b", 1, 1),
        ("a bitor b", 1, 1),
        ("a ^ b", 1, 1),
        ("a xor b", 1, 1),
        ("a & b", 1, 1),
        ("a bitand b", 1, 1),
        ("a || b", 1, 1),
        ("a or b", 1, 1),
        ("a && b", 1, 1),
        ("a and b", 1, 1),
        ("a == b", 1, 1),
        ("a != b", 1, 1),
        ("a not_eq b", 1, 1),
        ("a < b", 1, 1),
        ("a <= b", 1, 1),
        ("a > b", 1, 1),
        ("a >= b", 1, 1),
        ("a << b", 1, 1),
        ("a >> b", 1, 1),
        ("a++", 1, 0),
        ("++a", 1, 0),
        ("--b", 0, 1),
        ("*a", 1, 0),
        ("&b", 0, 1),
        ("!a", 1, 0),
        ("~b", 0, 1),
        ("sizeof(a)", 1, 0),
        ("alignof(b)", 0, 1),
        ("(int)a", 1, 0),
        ("a[b]", 1, 1),
        ("a.b", 1, 1),
        ("a->b", 1, 1),
        ("a(b)", 1, 1),
    ];
    let expression_list = expressions
        .iter()
        .map(|(expression, _, _)| *expression)
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "\
.. c:var:: int a

.. c:var:: int b

.. cpp:var:: int a

.. cpp:var:: int b

C: :c:expr:`{expression_list}`. C text: :c:texpr:`{expression_list}`.

C++: :cpp:expr:`{expression_list}`. C++ text: :cpp:texpr:`{expression_list}`.
"
    );
    let (_src, _doctrees, mut env) = make_env(&source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let a_count = expressions.iter().map(|(_, count, _)| count).sum::<usize>() * 2;
    let b_count = expressions.iter().map(|(_, _, count)| count).sum::<usize>() * 2;
    for (target, count) in [
        ("#c.a", a_count),
        ("#c.b", b_count),
        ("#_CPPv41a", a_count),
        ("#_CPPv41b", b_count),
    ] {
        assert_eq!(
            links.iter().filter(|uri| **uri == target).count(),
            count,
            "unexpected C/C++ expression link count for {target}"
        );
    }
}

#[test]
fn cpp_expression_and_any_roles_do_not_warn_for_member_targets() {
    let source = "\
.. cpp:member:: int r

References: :cpp:expr:`r`, :cpp:texpr:`r`, and :cpp:any:`r`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    assert!(
        env.domain_warnings.is_empty(),
        "special C++ roles should not use object-role mismatch warnings: {:?}",
        env.domain_warnings
    );
}

#[test]
fn c_and_cpp_expression_roles_ignore_quoted_identifier_text() {
    let source = r#"
.. c:var:: int a
.. c:var:: int b
.. c:var:: int c
.. c:var:: int u8
.. c:var:: int U
.. c:var:: int L
.. c:function:: int f(int i)

.. cpp:var:: int a
.. cpp:var:: int b
.. cpp:var:: int c
.. cpp:var:: int u8
.. cpp:var:: int U
.. cpp:var:: int L
.. cpp:function:: int f(int i)

C: :c:expr:`a + "b" + 'c' + u8'd' + U"e" + L'f' + f(a)`.
Text: :c:texpr:`a + "b" + 'c' + u8'd' + U"e" + L'f' + f(a)`.
C++: :cpp:expr:`a + "b" + 'c' + u8'd' + U"e" + L'f' + f(a)`.
Text: :cpp:texpr:`a + "b" + 'c' + u8'd' + U"e" + L'f' + f(a)`.
"#;
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for (target, count) in [
        ("#c.a", 4),
        ("#c.f", 2),
        ("#c.b", 0),
        ("#c.c", 0),
        ("#c.u8", 0),
        ("#c.U", 0),
        ("#c.L", 0),
        ("#_CPPv41a", 4),
        ("#_CPPv41fi", 2),
        ("#_CPPv41b", 0),
        ("#_CPPv41c", 0),
        ("#_CPPv42u8", 0),
        ("#_CPPv41U", 0),
        ("#_CPPv41L", 0),
    ] {
        assert_eq!(
            links.iter().filter(|uri| **uri == target).count(),
            count,
            "unexpected expression-role link count for {target}: {links:?}\n{}",
            docutilsrs::pseudo_xml(&tree)
        );
    }
}

#[test]
fn cpp_xref_consistency_fixture_matches_upstream_role_class_contracts() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/xref_consistency.rst");
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let mut roles = Vec::new();
    for id in 0..tree.nodes_len() {
        let NodeKind::Reference {
            classes: reference_classes,
            ..
        } = &tree.node(id).kind
        else {
            continue;
        };
        let mut ancestor = tree.node(id).parent;
        let mut root_inline_classes = None;
        while let Some(ancestor_id) = ancestor {
            if let NodeKind::Inline { classes } = &tree.node(ancestor_id).kind {
                root_inline_classes = Some(classes.clone());
                if classes.starts_with("cpp-expr ") || classes.starts_with("cpp-texpr ") {
                    break;
                }
            }
            ancestor = tree.node(ancestor_id).parent;
        }
        let child_inline_classes = tree.node(id).children.iter().find_map(|&child| {
            if let NodeKind::Inline { classes } = &tree.node(child).kind {
                Some(classes.clone())
            } else {
                None
            }
        });
        let text = tree
            .node(id)
            .children
            .iter()
            .map(|&child| {
                let mut value = String::new();
                let mut pending = vec![child];
                while let Some(node_id) = pending.pop() {
                    if let NodeKind::Text(text) = &tree.node(node_id).kind {
                        value.push_str(text);
                    }
                    pending.extend(tree.node(node_id).children.iter().rev().copied());
                }
                value
            })
            .collect::<String>();
        roles.push((
            text,
            reference_classes.clone(),
            root_inline_classes.unwrap_or_default(),
            child_inline_classes.unwrap_or_default(),
        ));
    }

    assert_eq!(roles.len(), 4, "{}", docutilsrs::pseudo_xml(&tree));
    assert!(
        roles
            .iter()
            .all(|(_, classes, _, _)| classes == "reference internal"),
        "{roles:?}"
    );
    let role = |prefix: &str| {
        roles
            .iter()
            .find(|(text, _, root, child)| {
                text == "item" && root.contains(prefix) || text == "item" && child.contains(prefix)
            })
            .unwrap_or_else(|| {
                panic!(
                    "{prefix}: roles={roles:?}; objects={:?}",
                    env.cpp_domain.objects
                )
            })
    };

    let any_classes = role("xref any").3.split_whitespace().collect::<Vec<_>>();
    for expected in ["xref", "any", "cpp", "cpp-class"] {
        assert!(any_classes.contains(&expected), "{roles:?}");
    }

    let cpp_any_classes = role("xref cpp-any")
        .3
        .split_whitespace()
        .collect::<Vec<_>>();
    for expected in ["xref", "cpp-any", "cpp"] {
        assert!(cpp_any_classes.contains(&expected), "{roles:?}");
    }
    let html = docutilsrs::html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        html.contains("<code class=\"xref any cpp cpp-class docutils literal notranslate\">"),
        "{html}"
    );
    assert!(
        html.contains("<code class=\"xref cpp-any cpp docutils literal notranslate\">"),
        "{html}"
    );

    let expr = role("cpp-expr");
    let texpr = role("cpp-texpr");
    for role in [expr, texpr] {
        let classes = role.2.split_whitespace().collect::<Vec<_>>();
        for expected in ["sig", "sig-inline", "cpp"] {
            assert!(classes.contains(&expected), "{roles:?}");
        }
    }
    assert_eq!(roles[0].1, roles[1].1);
    assert_eq!(roles[0].1, expr.1);
    assert_eq!(roles[0].1, texpr.1);
}

#[test]
fn cpp_misuse_of_roles_warns_for_incompatible_target_types() {
    let source = include_str!("../../sphinx/tests/roots/test-domain-cpp/roles-targets-warn.rst");
    let (_src, _doctrees, mut env) = make_env_with_file("roles-targets-warn.rst", source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let warnings = env.take_domain_warnings();

    let all_roles = [
        "class",
        "struct",
        "union",
        "func",
        "member",
        "var",
        "type",
        "concept",
        "enum",
        "enumerator",
    ];
    let allowed_roles = [
        ("class", &["class", "struct", "type"][..]),
        ("union", &["union", "type"][..]),
        ("function", &["func", "type"][..]),
        ("member", &["member", "var"][..]),
        ("type", &["type"][..]),
        ("concept", &["concept"][..]),
        ("enum", &["type", "enum"][..]),
        ("enumerator", &["enumerator"][..]),
        ("functionParam", &["member", "var"][..]),
        (
            "templateParam",
            &["class", "struct", "union", "member", "var", "type"][..],
        ),
    ];
    let mut expected = Vec::new();
    for (target_type, roles) in allowed_roles {
        for role in all_roles {
            if !roles.contains(&role) {
                let count = if target_type == "templateParam" { 3 } else { 1 };
                expected.extend(std::iter::repeat_n(
                    format!("cpp:{role} targets a {target_type}"),
                    count,
                ));
            }
        }
    }
    let mut actual = warnings
        .iter()
        .filter_map(|warning| warning.split_once("WARNING:").map(|(_, message)| message))
        .filter(|message| message.trim_start().starts_with("cpp:") && message.contains("targets a"))
        .map(|message| {
            message
                .split_once('(')
                .map_or(message, |(prefix, _)| prefix)
                .trim()
                .to_string()
        })
        .collect::<Vec<_>>();
    expected.sort();
    actual.sort();
    assert_eq!(actual, expected, "{warnings:?}");
}

#[test]
fn cpp_local_class_xref_and_domain_data_survive_persistence() {
    let source = ".. cpp:class:: Widget\n\nSee :cpp:class:`Widget`.\n";
    let (src, doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let tree = env.get_doctree("index").unwrap();
    let class_uri = "#_CPPv46Widget";
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference { refuri, .. } if refuri == class_uri
        )),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );

    let serialized = serde_json::to_vec(&env.to_persisted()).unwrap();
    let persisted: sphinxdocrs::environment::EnvPersisted =
        serde_json::from_slice(&serialized).unwrap();
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut restored = BuildEnvironment::new(
        SphinxConfig::new_defaults(),
        project,
        src.path(),
        doctrees.path(),
    );
    restored.apply_persisted(persisted);
    assert!(
        restored
            .cpp_domain
            .objects
            .contains_key(&("class".into(), "Widget".into()))
    );
}

#[test]
fn cpp_qualified_xrefs_do_not_match_unrelated_nested_names() {
    let source = "\
.. cpp:class:: Outer
   :no-contents-entry:

   .. cpp:class:: Inner
      :no-contents-entry:

See :cpp:class:`Outer::Inner`.
See :cpp:class:`Unknown::Inner`.
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference { refuri, .. } if refuri == "#_CPPv4N5Outer5InnerE"
        )),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Inline { classes }
                if classes.starts_with("xref ")
                    && tree.node(id).children.iter().any(|&child| matches!(
                        &tree.node(child).kind,
                        NodeKind::Text(text) if text == "Unknown::Inner"
                    ))
        )),
        "unrelated qualified names must remain unresolved: {}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_template_parameter_qualification_fixture_keeps_unknown_targets_unresolved() {
    let source = include_str!(
        "../../sphinx/tests/roots/test-domain-cpp/warn-template-param-qualified-name.rst"
    );
    let source = source
        .replace(".. default-domain:: cpp\n\n", "")
        .replace(".. class::", ".. cpp:class::")
        .replace(".. type::", ".. cpp:type::")
        .replace(":type:`", ":cpp:type:`");
    let (_src, _doctrees, mut env) =
        make_env_with_file("warn-template-param-qualified-name.rst", &source);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env
        .get_doctree("warn-template-param-qualified-name")
        .unwrap();

    env.resolve_xref_nodes(&mut tree, "warn-template-param-qualified-name");

    let unresolved = unresolved_xrefs(&tree);
    assert_eq!(
        unresolved,
        [
            "xref cpp cpp-type T::typeWarn",
            "xref cpp cpp-type T::U::typeWarn",
        ],
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}

#[test]
fn cpp_unqualified_xrefs_resolve_in_the_active_namespace() {
    let source = "\
.. cpp:namespace-push:: ns1

.. cpp:class:: Widget

.. cpp:function:: void work()

.. cpp:namespace-pop::

.. cpp:namespace-push:: ns2

.. cpp:class:: Widget

.. cpp:function:: void work()

.. cpp:namespace-pop::

.. cpp:namespace-push:: ns1

Reference: :cpp:class:`Widget`.
Function: :cpp:func:`work`.
Any-object: :cpp:any:`work`.

.. cpp:namespace-pop::

.. cpp:namespace-push:: ns2

Reference: :cpp:class:`Widget`.
Function: :cpp:func:`work`.
Any-object: :cpp:any:`work`.

.. cpp:namespace-pop::
";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let ns1_anchor = env
        .cpp_domain
        .objects
        .get(&("class".into(), "ns1::Widget".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("ns1::Widget should register");
    let ns2_anchor = env
        .cpp_domain
        .objects
        .get(&("class".into(), "ns2::Widget".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("ns2::Widget should register");
    let ns1_function_anchor = env
        .cpp_domain
        .objects
        .get(&("function".into(), "ns1::work".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("ns1::work should register");
    let ns2_function_anchor = env
        .cpp_domain
        .objects
        .get(&("function".into(), "ns2::work".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .expect("ns2::work should register");

    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");
    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for (anchor, expected_count) in [
        (&ns1_anchor, 1),
        (&ns2_anchor, 1),
        (&ns1_function_anchor, 2),
        (&ns2_function_anchor, 2),
    ] {
        assert_eq!(
            links
                .iter()
                .filter(|uri| **uri == format!("#{anchor}"))
                .count(),
            expected_count,
            "{}",
            docutilsrs::pseudo_xml(&tree)
        );
    }
}

#[test]
fn cpp_unqualified_member_xrefs_resolve_in_enclosing_class_scope() {
    let source = "\
.. cpp:class:: Outer

   .. cpp:class:: Inner

      .. cpp:var:: int value

      Member reference: :cpp:member:`value`.

";
    let (_src, _doctrees, mut env) = make_env(source);
    env.find_files().unwrap();
    env.read_all().unwrap();

    let anchor = env
        .cpp_domain
        .objects
        .get(&("var".into(), "Outer::Inner::value".into()))
        .map(|(_, anchor, _)| anchor.clone())
        .unwrap_or_else(|| {
            panic!(
                "nested class member should be registered: {:?}",
                env.cpp_domain.objects.keys().collect::<Vec<_>>()
            )
        });
    let mut tree = env.get_doctree("index").unwrap();
    env.resolve_xref_nodes(&mut tree, "index");

    let links = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(links, [format!("#{anchor}")]);
}

#[test]
fn c_intersphinx_role_links_match_upstream_inventory_aliases() {
    let entries = [
        ("_enum", "c:enum", "index.html#c.$"),
        ("_enum._enumerator", "c:enumerator", "index.html#c.$"),
        ("_enumerator", "c:enumerator", "index.html#c._enum.$"),
        ("_function", "c:function", "index.html#c.$"),
        ("_functionParam", "c:function", "index.html#c.$"),
        (
            "_functionParam.param",
            "c:functionParam",
            "index.html#c._functionParam",
        ),
        ("_macro", "c:macro", "index.html#c.$"),
        ("_member", "c:member", "index.html#c.$"),
        ("_struct", "c:struct", "index.html#c.$"),
        ("_type", "c:type", "index.html#c.$"),
        ("_union", "c:union", "index.html#c.$"),
        ("_var", "c:member", "index.html#c.$"),
    ]
    .map(|(name, item_type, uri)| InventoryEntry {
        name: name.into(),
        item_type: item_type.into(),
        priority: 1,
        uri: uri.into(),
        display_name: "-".into(),
    });
    let source = include_str!("../../sphinx/tests/roots/test-domain-c-intersphinx/index.rst");
    let (_src, _doctrees, mut env) =
        make_env_with_inventory("index.rst", source, "C Intersphinx Test", &entries);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    let member_uri = "https://localhost/intersphinx/index.html#c._member";
    let member_links = (0..tree.nodes_len())
        .filter(|&id| {
            matches!(
                &tree.node(id).kind,
                NodeKind::Reference { refuri, .. } if refuri == member_uri
            )
        })
        .count();
    assert_eq!(member_links, 4, "{}", docutilsrs::pseudo_xml(&tree));
}

#[test]
fn cpp_intersphinx_role_links_match_upstream_inventory_aliases() {
    let entries = [
        ("_class", "cpp:class", "index.html#_CPPv46$"),
        ("_concept", "cpp:concept", "index.html#_CPPv4I0E8$"),
        (
            "_concept::T",
            "cpp:templateParam",
            "index.html#_CPPv4I0E8_concept",
        ),
        ("_enum", "cpp:enum", "index.html#_CPPv45$"),
        (
            "_enum::_enumerator",
            "cpp:enumerator",
            "index.html#_CPPv4N5_enum11_enumeratorE",
        ),
        ("_enumClass", "cpp:enum", "index.html#_CPPv410$"),
        ("_enumStruct", "cpp:enum", "index.html#_CPPv411$"),
        (
            "_enumStruct::_scopedEnumerator",
            "cpp:enumerator",
            "index.html#_CPPv4N11_enumStruct17_scopedEnumeratorE",
        ),
        (
            "_enumerator",
            "cpp:enumerator",
            "index.html#_CPPv4N5_enum11_enumeratorE",
        ),
        ("_function", "cpp:function", "index.html#_CPPv49_functionv"),
        (
            "_functionParam",
            "cpp:function",
            "index.html#_CPPv414_functionParami",
        ),
        (
            "_functionParam::param",
            "cpp:functionParam",
            "index.html#_CPPv414_functionParami",
        ),
        ("_member", "cpp:member", "index.html#_CPPv47$"),
        ("_struct", "cpp:class", "index.html#_CPPv47$"),
        (
            "_templateParam",
            "cpp:function",
            "index.html#_CPPv4I0E14_templateParamvv",
        ),
        (
            "_templateParam::TParam",
            "cpp:templateParam",
            "index.html#_CPPv4I0E14_templateParamvv",
        ),
        ("_type", "cpp:type", "index.html#_CPPv45$"),
        ("_union", "cpp:union", "index.html#_CPPv46$"),
        ("_var", "cpp:member", "index.html#_CPPv44$"),
    ]
    .map(|(name, item_type, uri)| InventoryEntry {
        name: name.into(),
        item_type: item_type.into(),
        priority: 1,
        uri: uri.into(),
        display_name: "-".into(),
    });
    let source = format!(
        "{}\nSee :cpp:templateParam:`_templateParam::TParam`.\n",
        include_str!("../../sphinx/tests/roots/test-domain-cpp-intersphinx/index.rst")
    );
    let (_src, _doctrees, mut env) =
        make_env_with_inventory("index.rst", &source, "C++ Intersphinx Test", &entries);
    env.find_files().unwrap();
    env.read_all().unwrap();
    let mut tree = env.get_doctree("index").unwrap();

    env.resolve_xref_nodes(&mut tree, "index");

    let unresolved = unresolved_xrefs(&tree);
    assert!(
        unresolved.is_empty(),
        "{unresolved:?}\n{}",
        docutilsrs::pseudo_xml(&tree)
    );
    let class_uri = "https://localhost/intersphinx/index.html#_CPPv46_class";
    let class_links = (0..tree.nodes_len())
        .filter(|&id| {
            matches!(
                &tree.node(id).kind,
                NodeKind::Reference { refuri, .. } if refuri == class_uri
            )
        })
        .count();
    assert_eq!(class_links, 5, "{}", docutilsrs::pseudo_xml(&tree));
    let template_parameter_uri =
        "https://localhost/intersphinx/index.html#_CPPv4I0E14_templateParamvv";
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference { refuri, .. } if refuri == template_parameter_uri
        )),
        "{}",
        docutilsrs::pseudo_xml(&tree)
    );
}
