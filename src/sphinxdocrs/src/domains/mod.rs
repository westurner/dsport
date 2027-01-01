//! `sphinxdocrs::domains` — Rust port of `sphinx.domains` (Tier H3).
//!
//! Each domain owns a slice of cross-reference-able objects (labels,
//! terms, directive/role descriptions, ...) and knows how to resolve a
//! `reftype`/`target` pair recovered from an xref role into a concrete
//! document location.
//!
//! ## What is ported
//!
//! | upstream | Rust target | notes |
//! | --- | --- | --- |
//! | `sphinx.domains.Domain` | [`DynamicDomain`] trait | runtime dispatch for extension domains alongside typed built-ins |
//! | Python domain classes | [`python_adapter::PythonDomainAdapter`] | adapts explicitly loaded domains and passive JSON state |
//! | `sphinx.domains.c.CDomain` | [`c_domain::CDomain`] | **H3f** — native C declaration/parameter registry, attributes, and xref resolution (active port) |
//! | `sphinx.domains.cpp.CPPDomain` | [`cpp_domain::CPPDomain`] | **H3f** — native C++ declaration/overload/template/namespace registry and xref resolution (active port) |
//! | `sphinx.domains.javascript.JavaScriptDomain` | [`js_domain::JsDomain`] | **H3e** — `js:function`/`class`/`method`/`data`/`module` |
//! | `sphinx.domains.python.PythonDomain` | [`py_domain::PyDomain`] | **H3b** — `py:module`/`function`/`class`/`method`/`attribute`/`data` |
//! | `sphinx.domains.rst.ReSTDomain` | [`RstDomain`] | **H3c** — `rst:directive` / `rst:role` object descriptions |
//! | `sphinx.domains.std.StandardDomain` | [`StdDomain`] | **H3a** — labels, `:ref:`/`:doc:`/`:term:`/`:numref:`/`:keyword:`, `:option:`/`progoptions`, glossary |
//! | `sphinx.util.nodes.docname_join` | [`docname_join`] | resolve a `:doc:` target relative to the referring document |
//! | `sphinx.util.nodes.process_index_entry` | [`scan::scan_index_entries`] | `.. index::` entry splitting (**H3d**/**H5e** input) |
//!
//! ## Accepted deviation (H5b)
//!
//! `docutilsrs` emits structural `PendingXref` nodes for registered roles;
//! the text-level scan ([`scan::scan_xref_roles`]) remains compatibility
//! metadata for the read-phase xref inventory and also collects roles not yet
//! emitted structurally, including `:numref:`, `:confval:`, `:keyword:`,
//! `:any:`, `:py:classmethod:`, `:py:staticmethod:`, `:py:obj:`, and
//! `:js:func:`.
//!
//! **Deferred**: remaining C/C++ declaration grammar and AST/expression parity
//! (**H3f**); `:token:` / `:productionlist:` resolution; `numfig`-aware
//! `:numref:` title formatting (**H5d**); and app-facing Python domain
//! registration (`PyAppFacade.add_domain`).

mod py_sig;
mod signature;
pub(crate) use signature::{
    c_declared_identifier, c_parameter_identifier, function_parameter_range, last_top_level_word,
    parameter_name, split_parameters, strip_c_user_attributes, strip_cpp_attributes,
    strip_initializer,
};

pub mod scan;

pub mod python_adapter;
pub mod c_domain;
pub mod cpp_domain;
pub(crate) use cpp_domain::cpp_template_parameter_names;
pub mod js_domain;
pub mod py_domain;
pub mod rst_domain;
pub mod source_domain;
pub mod std_domain;

pub use c_domain::CDomain;
pub use cpp_domain::CPPDomain;
pub use js_domain::JsDomain;
pub use py_domain::PyDomain;
pub use rst_domain::RstDomain;
pub use source_domain::{LeanDomain, RustDomain, SourceObjectEntry};
pub use std_domain::StdDomain;

use serde::{Deserialize, Serialize};

use crate::environment::BuildEnvironment;
use std::cell::RefCell;
use std::rc::Rc;

// ── (de)serialization helper for tuple-keyed maps (H8b) ──────────────────

/// `serde(with = ...)` helper for `HashMap<(String, String), V>` fields
/// (every domain's `objects` map): `serde_json` cannot serialize a map
/// whose keys aren't strings, so this round-trips the map through a
/// `Vec<((String, String), V)>` instead. Used by
/// [`std_domain::StdDomain`]/[`rst_domain::RstDomain`]/
/// [`py_domain::PyDomain`]/[`js_domain::JsDomain`]/[`c_domain::CDomain`]/
/// [`cpp_domain::CPPDomain`] so `BuildEnvironment`
/// persistence (**H8b**) can derive `Serialize`/`Deserialize` directly on
/// the live domain structs instead of maintaining a parallel snapshot type.
pub mod tuple_key_map {
    use std::collections::HashMap;
    use std::hash::Hash;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S, K, V>(
        map: &HashMap<(K, String), V>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        K: Serialize + Eq + Hash,
        V: Serialize,
    {
        let entries: Vec<(&(K, String), &V)> = map.iter().collect();
        entries.serialize(serializer)
    }

    pub fn deserialize<'de, D, K, V>(deserializer: D) -> Result<HashMap<(K, String), V>, D::Error>
    where
        D: Deserializer<'de>,
        K: Deserialize<'de> + Eq + Hash,
        V: Deserialize<'de>,
    {
        let entries: Vec<((K, String), V)> = Vec::deserialize(deserializer)?;
        Ok(entries.into_iter().collect())
    }
}

// ── shared types ──────────────────────────────────────────────────────────────

/// Where a resolved cross-reference points.
///
/// Mirrors the `(docname, labelid, sectname)` tuples returned by
/// `StandardDomain._resolve_*_xref` before they are turned into a
/// `nodes.reference`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XrefTarget {
    /// The document the reference resolves into.
    pub docname: String,
    /// The in-document anchor (empty string for a whole-document
    /// reference, e.g. `:doc:`).
    pub anchor: String,
    /// Display title to use when the role gave no explicit title.
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct DeclarationOrigin {
    pub objtype: String,
    pub fullname: String,
    pub signature: String,
    pub docname: String,
    pub line: Option<u32>,
}

pub(crate) fn display_anonymous_scope(name: &str) -> String {
    name.replace("@data", "[anonymous]")
}

pub(crate) fn duplicate_declaration_warning(
    domain: &str,
    signature: &str,
    docname: &str,
    line: Option<u32>,
    first: &DeclarationOrigin,
) -> String {
    let language = match domain {
        "cpp" => "C++",
        "c" => "C",
        other => other,
    };
    let (directive, declaration) = signature.split_once(' ').unwrap_or((signature, ""));
    format!(
        "{docname}:{}: WARNING: Duplicate {language} declaration, also defined at {}:{}. Declaration is '.. {directive}:: {declaration}'.",
        line.unwrap_or(1),
        first.docname,
        first.line.unwrap_or(1)
    )
}

/// A cross-reference recovered from an inline role during the read phase.
///
/// See the module-level accepted-deviation note for why this is a
/// text-scan result rather than a real `pending_xref` doctree node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingXref {
    /// Domain prefix (`"std"` for unprefixed roles like `:ref:`, `"rst"`
    /// for `:rst:dir:`, etc.).
    pub domain: String,
    /// Role name within the domain (`"ref"`, `"doc"`, `"term"`, `"dir"`, ...).
    pub reftype: String,
    /// The raw cross-reference target text.
    pub target: String,
    /// Active ``.. program::`` context for standard-domain option roles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// Explicit title given via the `` `Title <target>` `` phrase form.
    pub explicit_title: Option<String>,
    /// 1-based source line the role occurred on.
    pub line: usize,
    /// `true` when the role content had a leading `~` (e.g.
    /// `` :py:func:`~pkg.mod.func` ``), requesting that the resolved
    /// title show only the last dotted component. Mirrors the generic
    /// `~` truncation every `XRefRole` supports upstream
    /// (`sphinx.roles.XRefRole.__call__`), not just the `py` domain.
    pub shorten: bool,
}

/// Outcome of resolving one [`PendingXref`].
///
/// Mirrors `Domain.resolve_xref` returning either a `nodes.reference` or
/// `None` (in which case Sphinx logs one of `StandardDomain.dangling_warnings`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XrefResolution {
    Resolved {
        xref: PendingXref,
        target: XrefTarget,
    },
    Unresolved {
        xref: PendingXref,
        /// Warning text, mirroring `StandardDomain.dangling_warnings` /
        /// `'unknown document: %r'`-style upstream messages.
        warning: String,
    },
}

/// One object registered by a domain (`get_objects()`), consulted by
/// search-object population (**H3d**) and by per-domain indices (**H5e**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectEntry {
    pub obj_type: String,
    pub name: String,
    pub docname: String,
    pub anchor: String,
}

/// The five `.. index::` entry forms recognized by
/// `sphinx.util.nodes.process_index_entry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexEntryKind {
    Single,
    Pair,
    Triple,
    See,
    SeeAlso,
}

/// One `.. index::` entry recovered from a document (**H5e** input).
///
/// See [`scan::scan_index_entries`] for the accepted deviation (text-scan,
/// no in-page anchor tracking).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    pub kind: IndexEntryKind,
    /// The entry's display text. For `pair`/`triple` entries this is the
    /// `"; "`-joined form (`"first; second"`), matching
    /// `process_index_entry`'s own joining so up/downstream grouping code
    /// (genindex, search) doesn't need to special-case each kind.
    pub text: String,
    /// For `see`/`seealso` entries, the target term being redirected to.
    pub see_target: Option<String>,
    /// Whether this was a `!`-prefixed "main" entry.
    pub main: bool,
}

/// Shape shared by all domains (see the Tier H3 design note in
/// `docs/sphinxdocrs-port-plan.md`).
///
/// This trait documents the contract shared by built-in domain implementations.
/// Extension domains use [`DynamicDomain`] for object-safe runtime dispatch.
pub trait Domain {
    /// The domain's registration name (`"std"`, `"rst"`, `"py"`, ...).
    fn name(&self) -> &'static str;

    /// Resolve a `reftype`/`target` pair recovered from an xref role.
    /// Returns `None` when the target is unknown (a "dangling" xref).
    fn resolve_xref(
        &self,
        env: &BuildEnvironment,
        fromdocname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<XrefTarget>;

    /// All objects this domain has registered, for search-index /
    /// index-page population.
    fn get_objects(&self) -> Vec<ObjectEntry>;

    /// Forget everything registered for `docname` (called before a
    /// document is re-read, mirroring `Domain.clear_doc`).
    fn clear_doc(&mut self, docname: &str);
}

/// Object-safe contract for extension-registered domains.
pub trait DynamicDomain {
    /// The domain's Sphinx registration name.
    fn name(&self) -> &str;
    /// Directive names owned by this domain.
    fn directive_names(&self) -> Vec<String>;
    /// Role names owned by this domain.
    fn role_names(&self) -> Vec<String>;
    /// Resolve one domain cross-reference.
    fn resolve_xref(
        &self,
        env: &BuildEnvironment,
        fromdocname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<XrefTarget>;
    /// Return the objects available to search and index builders.
    fn get_objects(&self) -> Vec<ObjectEntry>;
    /// Forget objects contributed by `docname`.
    fn clear_doc(&mut self, docname: &str);
    /// Return passive JSON state suitable for `environment.json`.
    fn snapshot_json(&self) -> serde_json::Value;
    /// Restore passive JSON state after the active extension registered.
    fn restore_json(&mut self, data: &serde_json::Value);
}

/// Shared handle to a dynamically registered domain.
#[derive(Clone)]
pub struct DynamicDomainHandle(Rc<RefCell<Box<dyn DynamicDomain>>>);

impl DynamicDomainHandle {
    /// Wrap one dynamic domain implementation.
    pub fn new(domain: Box<dyn DynamicDomain>) -> Self {
        Self(Rc::new(RefCell::new(domain)))
    }

    /// The registered domain name.
    pub fn name(&self) -> String {
        self.0.borrow().name().to_owned()
    }

    /// Resolve one domain cross-reference.
    pub fn resolve_xref(
        &self,
        env: &BuildEnvironment,
        fromdocname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<XrefTarget> {
        self.0
            .borrow()
            .resolve_xref(env, fromdocname, reftype, target)
    }

    /// Return objects contributed by this domain.
    pub fn get_objects(&self) -> Vec<ObjectEntry> {
        self.0.borrow().get_objects()
    }

    /// Clear objects from one document.
    pub fn clear_doc(&self, docname: &str) {
        self.0.borrow_mut().clear_doc(docname);
    }

    /// Snapshot extension state as passive JSON.
    pub fn snapshot_json(&self) -> serde_json::Value {
        self.0.borrow().snapshot_json()
    }

    /// Restore extension state from passive JSON.
    pub fn restore_json(&self, data: &serde_json::Value) {
        self.0.borrow_mut().restore_json(data);
    }
}

impl std::fmt::Debug for DynamicDomainHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("DynamicDomainHandle")
            .field(&self.name())
            .finish()
    }
}

// ── docname_join ──────────────────────────────────────────────────────────────

/// Resolve a `:doc:` cross-reference target relative to `base` (the
/// referring docname), mirroring `sphinx.util.osutil.docname_join`.
///
/// A target starting with `/` is absolute (relative to the source root);
/// otherwise it's resolved relative to `base`'s directory. `..`/`.`
/// components are normalized away (POSIX-style; docnames always use `/`).
///
/// ```rust
/// use sphinxdocrs::domains::docname_join;
/// assert_eq!(docname_join("guide/intro", "setup"), "guide/setup");
/// assert_eq!(docname_join("guide/intro", "/index"), "index");
/// assert_eq!(docname_join("guide/sub/page", "../other"), "guide/other");
/// ```
pub fn docname_join(base: &str, target: &str) -> String {
    if let Some(stripped) = target.strip_prefix('/') {
        return normalize_docpath(stripped);
    }
    let base_dir = match base.rfind('/') {
        Some(idx) => &base[..idx],
        None => "",
    };
    let joined = if base_dir.is_empty() {
        target.to_string()
    } else {
        format!("{base_dir}/{target}")
    };
    normalize_docpath(&joined)
}

fn normalize_docpath(path: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    stack.join("/")
}

// ── normalize_id ──────────────────────────────────────────────────────────────

/// docutils-style identifier normalization: lowercase, collapse runs of
/// non-alphanumeric characters to a single `-`, trim trailing `-`.
///
/// Duplicated from `docutilsrs::parser`'s private `normalize_id` (not
/// exported) since label/term anchors need the same algorithm here.
///
/// ```rust
/// use sphinxdocrs::domains::normalize_id;
/// assert_eq!(normalize_id("My Label!"), "my-label");
/// assert_eq!(normalize_id("Über cool"), "ber-cool");
/// ```
pub fn normalize_id(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut last_dash = true;
    for c in lower.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Normalize a glossary term's generated anchor while preserving its source
/// capitalization, as Sphinx does for terms such as `reStructuredText`.
pub fn normalize_id_preserving_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_dash = true;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

// ── warning text ──────────────────────────────────────────────────────────────

/// Format the "dangling xref" warning for an unresolved [`PendingXref`].
///
/// Mirrors `StandardDomain.dangling_warnings` (and the `RstDomain`
/// fallback for its own roles).
pub fn dangling_warning(xref: &PendingXref) -> String {
    match (xref.domain.as_str(), xref.reftype.as_str()) {
        ("std", "term") => format!("term not in glossary: '{}'", xref.target),
        ("std", "ref" | "numref") => format!("undefined label: '{}'", xref.target),
        ("std", "keyword") => format!("unknown keyword: '{}'", xref.target),
        ("std", "doc") => format!("unknown document: '{}'", xref.target),
        ("std", "option") => format!("unknown option: '{}'", xref.target),
        ("rst", reftype) => format!("undefined rst {}: '{}'", reftype, xref.target),
        (domain, reftype) => format!(
            "{domain}:{reftype} reference target not found: '{}'",
            xref.target
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docname_join_relative() {
        assert_eq!(docname_join("guide/intro", "setup"), "guide/setup");
    }

    #[test]
    fn docname_join_absolute() {
        assert_eq!(docname_join("guide/intro", "/index"), "index");
    }

    #[test]
    fn docname_join_parent_traversal() {
        assert_eq!(docname_join("guide/sub/page", "../other"), "guide/other");
    }

    #[test]
    fn docname_join_top_level_base() {
        assert_eq!(docname_join("index", "setup"), "setup");
    }

    #[test]
    fn normalize_id_basic() {
        assert_eq!(normalize_id("My Label!"), "my-label");
        assert_eq!(normalize_id("already-slug"), "already-slug");
        assert_eq!(normalize_id("  spaced  out "), "spaced-out");
    }

    #[test]
    fn normalize_id_preserving_case_for_glossary_terms() {
        assert_eq!(
            normalize_id_preserving_case("reStructuredText"),
            "reStructuredText"
        );
        assert_eq!(
            normalize_id_preserving_case("Python Domain"),
            "Python-Domain"
        );
    }

    #[test]
    fn dangling_warning_text() {
        let xref = PendingXref {
            domain: "std".into(),
            reftype: "ref".into(),
            target: "missing".into(),
            program: None,
            explicit_title: None,
            line: 1,
            shorten: false,
        };
        assert_eq!(dangling_warning(&xref), "undefined label: 'missing'");
    }
}
