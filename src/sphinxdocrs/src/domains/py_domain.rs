//! `sphinxdocrs::domains::py_domain` — Rust port of
//! `sphinx.domains.python.PythonDomain` (Tier **H3b**).
//!
//! Ported: `py:module`/`function`/`class`/`method`/`classmethod`/
//! `staticmethod`/`attribute`/`data`/`exception` object registration
//! (with module/class nesting tracked the same way upstream's
//! `PyObject.before_content`/`after_content` stack does) and
//! `:py:func:`/`:py:class:`/`:py:meth:`/`:py:attr:`/`:py:data:`/
//! `:py:exc:`/`:py:mod:`/`:py:obj:` cross-reference resolution,
//! including the `~` (display-last-component) and leading-`.`
//! (relative-to-current-context) target conventions.
//!
//! Signatures are parsed with `ruff_python_parser` via
//! [`super::py_sig`] rather than hand-rolled paren splitting — see that
//! module's doc comment.
//!
//! **Deferred**: overload sets in [`PyDomain::objects`] (unlike
//! [`super::cpp_domain::CPPDomain`], `PyDomain` still keys by
//! `(objtype, fullname)` rather than preserving multiple signatures per
//! callable, while `autodoc` renders `@overload` sets via `:no-index:`),
//! broader AST-level type-hint cross-linking beyond canonical type aliases
//! and typed parameter docfields in `environment.rs`, and multi-module merge
//! semantics (`modindex_common_prefix` / `merge_domaindata` across parallel
//! domain shards).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::scan::{ScannedObject, scan_domain_objects};
use super::{Domain, ObjectEntry, XrefTarget};
use crate::environment::BuildEnvironment;

/// Directive types that set the ambient module context. Only the
/// literal `"module"` also registers an object; `"currentmodule"` is
/// context-only (mirrors `PyCurrentModule` vs. `PyModule` upstream).
pub const MODULE_TYPES: &[&str] = &["module", "currentmodule"];
/// Directive types that push a class-name context without registering
/// an object (`PyCurrentClass`).
pub const CLASS_CONTEXT_TYPES: &[&str] = &["currentclass"];
/// Directive types that register an object *and* open a nested naming
/// scope for deeper-indented children (a class body's methods).
pub const CONTAINER_TYPES: &[&str] = &["class", "exception"];
/// Directive types that register a plain object with no nested scope.
pub const PLAIN_TYPES: &[&str] = &[
    "function",
    "method",
    "classmethod",
    "staticmethod",
    "decorator",
    "decoratormethod",
    "attribute",
    "property",
    "data",
];

/// All directive types this port recognizes, for the read-phase scan.
pub const ALL_TYPES: &[&str] = &[
    "module",
    "currentmodule",
    "currentclass",
    "class",
    "exception",
    "function",
    "method",
    "classmethod",
    "staticmethod",
    "decorator",
    "decoratormethod",
    "attribute",
    "property",
    "data",
];

/// Which concrete object types a `:py:<reftype>:` role may resolve to.
/// Mirrors the reftype→objtype grouping in `PythonDomain.object_types`.
fn reftype_objtypes(reftype: &str) -> &'static [&'static str] {
    match reftype {
        "func" => &["function"],
        "class" => &["class"],
        "meth" => &["method", "classmethod", "staticmethod"],
        "classmethod" => &["classmethod"],
        "staticmethod" => &["staticmethod"],
        "deco" => &["decorator", "decoratormethod", "function"],
        "attr" => &["attribute", "property"],
        "data" => &["data"],
        "exc" => &["exception"],
        "mod" => &["module"],
        "obj" => &[
            "function",
            "class",
            "method",
            "classmethod",
            "staticmethod",
            "decorator",
            "decoratormethod",
            "attribute",
            "property",
            "data",
            "exception",
            "module",
        ],
        _ => &[],
    }
}

/// Parse one `.. py:<type>:: args` directive line into `(local_name,
/// rendered_signature)`. Passed to [`scan_domain_objects`] as its
/// `signature_of` callback.
pub fn py_signature_of(objtype: &str, args: &str) -> (String, String) {
    match objtype {
        "class" | "exception" => super::py_sig::parse_class_signature(args),
        "function" | "method" | "classmethod" | "staticmethod" | "decorator"
        | "decoratormethod" => super::py_sig::parse_function_signature(args),
        "attribute" | "data" | "property" => (
            args.split(['=', ':'])
                .next()
                .map(str::trim)
                .unwrap_or(args.trim())
                .to_string(),
            String::new(),
        ),
        _ => (args.trim().to_string(), String::new()),
    }
}

/// Rust port of `sphinx.domains.python.PythonDomain`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PyDomain {
    /// `(objtype, fullname) -> (docname, anchor, rendered_signature)`.
    #[serde(with = "crate::domains::tuple_key_map")]
    pub objects: HashMap<(String, String), (String, String, String)>,
}

impl PyDomain {
    pub fn new() -> Self {
        Self::default()
    }

    /// Note one object. Mirrors `PythonDomain.note_object`.
    pub fn note_object(
        &mut self,
        objtype: impl Into<String>,
        fullname: impl Into<String>,
        docname: impl Into<String>,
        anchor: impl Into<String>,
        signature: impl Into<String>,
    ) {
        self.objects.insert(
            (objtype.into(), fullname.into()),
            (docname.into(), anchor.into(), signature.into()),
        );
    }

    /// Scan `source` for `.. py:...::` directives and note every object
    /// found, matching PythonDomain's qualified-name anchors. The module
    /// object remains the special `module-{fullname}` target.
    pub fn note_source(&mut self, docname: &str, source: &str) {
        for ScannedObject {
            objtype,
            fullname,
            signature,
        } in scan_domain_objects(
            source,
            "py",
            MODULE_TYPES,
            CLASS_CONTEXT_TYPES,
            CONTAINER_TYPES,
            PLAIN_TYPES,
            py_signature_of,
        ) {
            let anchor = if objtype == "module" {
                format!("module-{fullname}")
            } else {
                fullname.clone()
            };
            self.note_object(objtype, fullname, docname, anchor, signature);
        }
        for line in source.lines() {
            let Some(name) = line
                .trim_start()
                .strip_prefix(".. autoclass::")
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let name = name.split_whitespace().next().unwrap_or(name);
            self.note_object("class", name, docname, name, String::new());
        }
        for line in source.lines() {
            let name = line
                .trim_start()
                .strip_prefix(".. module::")
                .map(str::trim)
                .filter(|name| !name.is_empty());
            if let Some(name) = name {
                self.note_object(
                    "module",
                    name,
                    docname,
                    format!("module-{name}"),
                    String::new(),
                );
            }
        }
    }

    /// Look up `target` under one of `objtypes`, trying an exact match
    /// first and optionally falling back to a unique dotted-suffix match.
    ///
    /// **Accepted deviation:** the read-phase text scan doesn't retain each
    /// role's live module/class context. Unique dotted suffixes therefore
    /// resolve for non-module roles, while module roles remain exact unless
    /// explicitly prefixed with `.`.
    fn lookup(
        &self,
        objtypes: &[&str],
        target: &str,
        allow_suffix_match: bool,
    ) -> Option<(String, String)> {
        for objtype in objtypes {
            if let Some((docname, anchor, _sig)) =
                self.objects.get(&(objtype.to_string(), target.to_string()))
            {
                return Some((docname.clone(), anchor.clone()));
            }
        }
        if !allow_suffix_match {
            return None;
        }
        let stripped = target.trim_start_matches('.');
        for objtype in objtypes {
            let mut matches = self.objects.iter().filter(|((ty, fullname), _)| {
                ty == objtype
                    && (fullname == stripped || fullname.ends_with(&format!(".{stripped}")))
            });
            if let Some((_, (docname, anchor, _))) = matches.next()
                && matches.next().is_none()
            {
                return Some((docname.clone(), anchor.clone()));
            }
        }
        None
    }

    fn lookup_exact_any_type(&self, target: &str) -> Option<(String, String)> {
        let mut matches = self
            .objects
            .iter()
            .filter(|((_, fullname), _)| fullname == target);
        let (_, (docname, anchor, _)) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some((docname.clone(), anchor.clone()))
    }
}

impl Domain for PyDomain {
    fn name(&self) -> &'static str {
        "py"
    }

    fn resolve_xref(
        &self,
        _env: &BuildEnvironment,
        _fromdocname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<XrefTarget> {
        let objtypes = reftype_objtypes(reftype);
        if objtypes.is_empty() {
            return None;
        }
        let target = if matches!(reftype, "func" | "meth" | "classmethod" | "staticmethod") {
            target.strip_suffix("()").unwrap_or(target)
        } else {
            target
        };
        let (docname, anchor) = self
            .lookup(
                objtypes,
                target,
                reftype != "mod" || target.starts_with('.'),
            )
            .or_else(|| self.lookup_exact_any_type(target))?;
        Some(XrefTarget {
            docname,
            anchor,
            title: target.to_string(),
        })
    }

    fn get_objects(&self) -> Vec<ObjectEntry> {
        self.objects
            .iter()
            .map(|((obj_type, name), (docname, anchor, _sig))| ObjectEntry {
                obj_type: obj_type.clone(),
                name: name.clone(),
                docname: docname.clone(),
                anchor: anchor.clone(),
            })
            .collect()
    }

    fn clear_doc(&mut self, docname: &str) {
        self.objects.retain(|_, (d, _, _)| d != docname);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SphinxConfig;
    use crate::environment::EnvProject;

    fn make_env() -> BuildEnvironment {
        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
        BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees")
    }

    #[test]
    fn attribute_signature_name_excludes_annotation_and_default() {
        assert_eq!(
            py_signature_of(
                "attribute",
                "sphinx.domains.Domain.dangling_warnings: ClassVar[dict[str, str]] = {}"
            )
            .0,
            "sphinx.domains.Domain.dangling_warnings"
        );
    }

    #[test]
    fn note_source_registers_module_and_function() {
        let mut domain = PyDomain::new();
        domain.note_source(
            "api",
            ".. py:module:: pkg.mod\n\n.. py:function:: greet(name, loud=False)\n",
        );
        assert!(
            domain
                .objects
                .contains_key(&("module".to_string(), "pkg.mod".to_string()))
        );
        let (_, module_anchor, _) = domain
            .objects
            .get(&("module".to_string(), "pkg.mod".to_string()))
            .unwrap();
        assert_eq!(module_anchor, "module-pkg.mod");
        let (docname, _anchor, sig) = domain
            .objects
            .get(&("function".to_string(), "pkg.mod.greet".to_string()))
            .unwrap();
        assert_eq!(docname, "api");
        assert_eq!(sig, "name, loud=False");
    }

    #[test]
    fn note_source_registers_autoclass_with_qualified_anchor() {
        let mut domain = PyDomain::new();
        domain.note_source(
            "extdev/utils",
            ".. autoclass:: sphinx.transforms.post_transforms.SphinxPostTransform\n",
        );

        let (docname, anchor, _) = domain
            .objects
            .get(&(
                "class".to_string(),
                "sphinx.transforms.post_transforms.SphinxPostTransform".to_string(),
            ))
            .expect("autoclass target should be registered");
        assert_eq!(docname, "extdev/utils");
        assert_eq!(
            anchor,
            "sphinx.transforms.post_transforms.SphinxPostTransform"
        );
    }

    #[test]
    fn note_source_nests_methods_under_class() {
        let mut domain = PyDomain::new();
        domain.note_source(
            "api",
            ".. py:module:: pkg\n\n.. py:class:: Widget\n\n   .. py:method:: render(self)\n",
        );
        assert!(
            domain
                .objects
                .contains_key(&("method".to_string(), "pkg.Widget.render".to_string()))
        );
    }

    #[test]
    fn note_source_anchors_match_rendered_python_object_ids() {
        let mut domain = PyDomain::new();
        domain.note_source(
            "api",
            ".. py:module:: pkg.mod\n\n.. py:class:: Widget\n\n   .. py:method:: render(self)\n\n.. py:function:: run()\n",
        );

        assert_eq!(
            domain.objects[&("class".into(), "pkg.mod.Widget".into())].1,
            "pkg.mod.Widget"
        );
        assert_eq!(
            domain.objects[&("method".into(), "pkg.mod.Widget.render".into())].1,
            "pkg.mod.Widget.render"
        );
        assert_eq!(
            domain.objects[&("function".into(), "pkg.mod.run".into())].1,
            "pkg.mod.run"
        );
    }

    #[test]
    fn resolve_func_xref() {
        let env = make_env();
        let mut domain = PyDomain::new();
        domain.note_object("function", "pkg.mod.greet", "api", "py-function-greet", "");
        let target = domain
            .resolve_xref(&env, "index", "func", "pkg.mod.greet")
            .unwrap();
        assert_eq!(target.docname, "api");
        assert_eq!(target.anchor, "py-function-greet");
    }

    #[test]
    fn note_source_and_resolve_decorator_xref() {
        let env = make_env();
        let mut domain = PyDomain::new();
        domain.note_source("python", ".. py:decorator:: removename\n");
        let target = domain
            .resolve_xref(&env, "python", "deco", "removename")
            .unwrap();
        assert_eq!(target.docname, "python");
        assert_eq!(target.anchor, "removename");
    }

    #[test]
    fn resolve_meth_matches_any_method_kind() {
        let env = make_env();
        let mut domain = PyDomain::new();
        domain.note_object(
            "classmethod",
            "pkg.Widget.create",
            "api",
            "py-classmethod-create",
            "",
        );
        let target = domain
            .resolve_xref(&env, "index", "meth", "pkg.Widget.create")
            .unwrap();
        assert_eq!(target.docname, "api");
    }

    #[test]
    fn resolve_relative_dotted_suffix() {
        let env = make_env();
        let mut domain = PyDomain::new();
        domain.note_object("method", "pkg.Widget.render", "api", "py-method-render", "");
        let target = domain
            .resolve_xref(&env, "index", "meth", ".Widget.render")
            .unwrap();
        assert_eq!(target.docname, "api");
    }

    #[test]
    fn resolve_method_role_with_empty_call_suffix() {
        let env = make_env();
        let mut domain = PyDomain::new();
        domain.note_object(
            "method",
            "sphinx.util.docutils.SphinxDirective.parse_inline",
            "extdev/utils",
            "sphinx.util.docutils.SphinxDirective.parse_inline",
            "",
        );
        let target = domain
            .resolve_xref(
                &env,
                "extdev/markupapi",
                "meth",
                ".SphinxDirective.parse_inline()",
            )
            .unwrap();

        assert_eq!(target.docname, "extdev/utils");
        assert_eq!(
            target.anchor,
            "sphinx.util.docutils.SphinxDirective.parse_inline"
        );
    }

    #[test]
    fn resolve_unique_unqualified_suffix_but_reject_ambiguous_suffix() {
        let env = make_env();
        let mut domain = PyDomain::new();
        domain.note_object(
            "method",
            "sphinx.application.Sphinx.add_role",
            "appapi",
            "sphinx.application.Sphinx.add_role",
            "",
        );
        assert_eq!(
            domain
                .resolve_xref(&env, "markupapi", "meth", "Sphinx.add_role")
                .unwrap()
                .anchor,
            "sphinx.application.Sphinx.add_role"
        );

        domain.note_object(
            "method",
            "other.application.Sphinx.add_role",
            "other",
            "other.application.Sphinx.add_role",
            "",
        );
        assert!(
            domain
                .resolve_xref(&env, "markupapi", "meth", "Sphinx.add_role")
                .is_none()
        );
    }

    #[test]
    fn resolve_unknown_is_none() {
        let env = make_env();
        let domain = PyDomain::new();
        assert!(domain.resolve_xref(&env, "index", "func", "nope").is_none());
    }

    #[test]
    fn clear_doc_removes_matching_entries() {
        let mut domain = PyDomain::new();
        domain.note_object("function", "a.f", "docA", "id1", "");
        domain.note_object("function", "b.f", "docB", "id2", "");
        domain.clear_doc("docA");
        assert!(
            !domain
                .objects
                .contains_key(&("function".to_string(), "a.f".to_string()))
        );
        assert!(
            domain
                .objects
                .contains_key(&("function".to_string(), "b.f".to_string()))
        );
    }

    #[test]
    fn resolve_suffix_ignores_unrelated_names_and_rejects_ambiguous_obj() {
        let env = make_env();
        let mut domain = PyDomain::new();
        domain.note_object("class", "pkg.alpha", "api", "pkg.alpha", "");
        domain.note_object("data", "pkg.alpha", "api", "pkg.alpha.data", "");
        // Wrong suffix on matching objtype exercises the filter-false arm.
        assert!(domain.resolve_xref(&env, "index", "func", ".beta").is_none());
        // Ambiguous exact name across non-function objtypes returns None from lookup_exact_any_type.
        assert!(
            domain
                .resolve_xref(&env, "index", "func", "pkg.alpha")
                .is_none()
        );
    }
}
