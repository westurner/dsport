//! `sphinxdocrs::autodoc_runtime` — **H9a**: runtime-import bridge for
//! `sphinx.ext.autodoc`/`sphinx.ext.autosummary.generate`.
//!
//! [`crate::autodoc`]'s `ruff_python_ast`-based extraction is purely static:
//! it can never see decorated/dynamically-created members, C-extension
//! modules, or an `__all__` computed at import time. This module closes that
//! gap by importing the target module *for real* through PyO3 and
//! introspecting it via Python's own `inspect` module — mirroring what
//! upstream `autodoc` actually does.
//!
//! Every public entry point returns [`PyResult`]; callers are expected to
//! fall back to the static `crate::autodoc` path when import/introspection
//! fails (module not found, a genuinely missing dependency not covered by
//! `autodoc_mock_imports`, etc.) rather than treat that as a hard error —
//! see [`crate::autodoc::document_module_auto`] and
//! [`crate::autogen::generate::StubContext::from_entry_runtime`].
//!
//! ## Security
//!
//! Unlike the rest of `crate::autodoc`, this module **does** execute
//! arbitrary Python code: importing the target module runs its top-level
//! statements, exactly as upstream `autodoc` does (and must, to support
//! runtime-only members). This is an explicit, opt-in bridge, not the
//! default code path this crate otherwise favors for parsing untrusted RST.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

pub type PythonSourceTags = HashMap<String, (String, usize, usize)>;

fn python_runtime_lock(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    let sys = py.import("sys")?;
    let threading = py.import("threading")?;
    let init_lock = threading.getattr("_active_limbo_lock")?;
    init_lock.call_method0("acquire")?;

    let result = match sys.getattr("_sphinxdocrs_autodoc_runtime_lock") {
        Ok(lock) => Ok(lock),
        Err(_) => {
            let lock = threading.getattr("RLock")?.call0()?;
            sys.setattr("_sphinxdocrs_autodoc_runtime_lock", &lock)?;
            Ok(lock)
        }
    };
    let release_result = init_lock.call_method0("release");
    match (result, release_result) {
        (Ok(lock), Ok(_)) => Ok(lock),
        (Err(error), Ok(_)) => Err(error),
        (Ok(_), Err(error)) | (Err(_), Err(error)) => Err(error),
    }
}

fn with_python_runtime_lock<T>(
    py: Python<'_>,
    operation: impl FnOnce() -> PyResult<T>,
) -> PyResult<T> {
    let lock = python_runtime_lock(py)?;
    lock.call_method0("acquire")?;
    let result = operation();
    let release_result = lock.call_method0("release");
    match (result, release_result) {
        (Ok(value), Ok(_)) => Ok(value),
        (Err(error), Ok(_)) => Err(error),
        (Ok(_), Err(error)) | (Err(_), Err(error)) => Err(error),
    }
}

/// Coarse kind of a runtime-introspected member, for template/rendering
/// dispatch downstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind {
    Module,
    Class,
    Exception,
    Function,
    Method,
    Property,
    Attribute,
}

/// A single introspected module/class member.
#[derive(Debug, Clone)]
pub struct MemberInfo {
    pub name: String,
    pub kind: MemberKind,
    /// Whether this member is inherited from a base class.
    pub inherited: bool,
    /// Signature suffix for the member, including attribute annotations.
    pub signature: Option<String>,
    /// Additional `@overload` signatures for this callable.
    pub overloads: Vec<String>,
    /// `inspect.getdoc(obj)` — already dedented, unlike `obj.__doc__`.
    pub docstring: Option<String>,
}

impl MemberInfo {
    fn is_public(&self) -> bool {
        !self.name.starts_with('_')
    }
}

/// Result of introspecting one module through the runtime bridge.
#[derive(Debug, Clone, Default)]
pub struct ModuleIntrospection {
    pub name: String,
    pub docstring: Option<String>,
    /// The module's `__all__`, if it defines one.
    pub all: Option<Vec<String>>,
    pub members: Vec<MemberInfo>,
}

#[derive(Debug, Clone, Default)]
pub struct ModuleAttributeIntrospection {
    pub signature_suffix: String,
    pub docstring: Option<String>,
}

impl ModuleIntrospection {
    fn names_of(&self, kind: MemberKind, public_only: bool) -> Vec<String> {
        let mut names: Vec<String> = self
            .members
            .iter()
            .filter(|m| m.kind == kind && (!public_only || self.is_documented(m)))
            .map(|m| m.name.clone())
            .collect();
        names.sort();
        names
    }

    /// Whether `all` restricts the public surface, and if so, whether `m` is
    /// in it. With no `__all__`, falls back to the plain `_`-prefix rule.
    fn is_documented(&self, m: &MemberInfo) -> bool {
        match &self.all {
            Some(names) => names.iter().any(|n| n == &m.name),
            None => m.is_public(),
        }
    }

    pub fn functions(&self) -> Vec<String> {
        self.names_of(MemberKind::Function, true)
    }
    pub fn classes(&self) -> Vec<String> {
        self.names_of(MemberKind::Class, true)
    }
    pub fn exceptions(&self) -> Vec<String> {
        self.names_of(MemberKind::Exception, true)
    }
    pub fn modules(&self) -> Vec<String> {
        self.names_of(MemberKind::Module, true)
    }
    pub fn attributes(&self) -> Vec<String> {
        self.names_of(MemberKind::Attribute, true)
    }
    pub fn all_functions(&self) -> Vec<String> {
        self.names_of(MemberKind::Function, false)
    }
    pub fn all_classes(&self) -> Vec<String> {
        self.names_of(MemberKind::Class, false)
    }
    pub fn all_exceptions(&self) -> Vec<String> {
        self.names_of(MemberKind::Exception, false)
    }
    pub fn all_modules(&self) -> Vec<String> {
        self.names_of(MemberKind::Module, false)
    }
    pub fn all_attributes(&self) -> Vec<String> {
        self.names_of(MemberKind::Attribute, false)
    }
}

/// Result of introspecting one class through the runtime bridge.
#[derive(Debug, Clone, Default)]
pub struct ClassIntrospection {
    pub name: String,
    pub docstring: Option<String>,
    /// `str(inspect.signature(class))`, excluding the implicit `self` from
    /// `__init__` and matching the signature shown by Sphinx autodoc.
    pub signature: Option<String>,
    pub members: Vec<MemberInfo>,
}

impl ClassIntrospection {
    pub fn methods(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .members
            .iter()
            .filter(|m| m.kind == MemberKind::Method && m.is_public())
            .map(|m| m.name.clone())
            .collect();
        names.sort();
        names
    }

    pub fn attributes(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .members
            .iter()
            .filter(|m| {
                matches!(m.kind, MemberKind::Attribute | MemberKind::Property) && m.is_public()
            })
            .map(|m| m.name.clone())
            .collect();
        names.sort();
        names
    }
}

/// Install `unittest.mock.MagicMock` stand-ins into `sys.modules` for every
/// name in `mock_imports` that cannot genuinely be imported.
///
/// Mirrors `sphinx.ext.autodoc.mock.mock()`'s purpose (`autodoc_mock_imports`):
/// lets a module that does `import numpy` be introspected even when `numpy`
/// isn't installed, by making the import succeed with an object that accepts
/// any attribute access/call. Every dotted parent prefix is mocked too (e.g.
/// mocking `a.b.c` also mocks `a` and `a.b` if not already importable), since
/// `import a.b.c` requires each ancestor package to already be in
/// `sys.modules`.
///
/// A name that *is* genuinely importable is left alone (its real module is
/// used, matching upstream's `ismock()`-aware skip).
pub fn install_mock_imports(py: Python<'_>, mock_imports: &[String]) -> PyResult<()> {
    with_python_runtime_lock(py, || install_mock_imports_unlocked(py, mock_imports))
}

fn install_mock_imports_unlocked(py: Python<'_>, mock_imports: &[String]) -> PyResult<()> {
    if mock_imports.is_empty() {
        return Ok(());
    }
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let modules: &pyo3::Bound<'_, PyDict> = modules.cast()?;
    let mock_mod = py.import("unittest.mock")?;
    let magicmock = mock_mod.getattr("MagicMock")?;

    for name in mock_imports {
        if py.import(name.as_str()).is_ok() {
            continue;
        }
        let mut prefix = String::new();
        for part in name.split('.') {
            if !prefix.is_empty() {
                prefix.push('.');
            }
            prefix.push_str(part);
            if modules.get_item(&prefix)?.is_none() {
                let m = magicmock.call0()?;
                modules.set_item(&prefix, m)?;
            }
        }
    }
    Ok(())
}

/// Import `module_name` and introspect its top-level members.
///
/// `mock_imports` (from the `autodoc_mock_imports` config value) is applied
/// first via [`install_mock_imports`], so an otherwise-unimportable module
/// can still be introspected.
///
/// Returns `Err` (never panics) when the module cannot be imported even
/// with mocking applied — callers should treat that as "fall back to the
/// static path", not a hard failure.
pub fn introspect_module(
    module_name: &str,
    mock_imports: &[String],
) -> PyResult<ModuleIntrospection> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            install_mock_imports_unlocked(py, mock_imports)?;
            let module = py.import(module_name)?;
            let inspect = py.import("inspect")?;

            let docstring = inspect
                .call_method1("getdoc", (&module,))?
                .extract::<Option<String>>()?;

            let all: Option<Vec<String>> = module
                .getattr("__all__")
                .ok()
                .and_then(|a| a.extract::<Vec<String>>().ok());

            let submodule_names: HashSet<String> = {
                let sys = py.import("sys")?;
                let modules = sys.getattr("modules")?;
                let modules: &pyo3::Bound<'_, PyDict> = modules.cast()?;
                let prefix = format!("{module_name}.");
                let mut set = HashSet::new();
                for key in modules.keys() {
                    if let Ok(k) = key.extract::<String>() {
                        if let Some(rest) = k.strip_prefix(&prefix) {
                            if !rest.contains('.') {
                                set.insert(rest.to_string());
                            }
                        }
                    }
                }
                set
            };

            let mut members = Vec::new();
            let member_pairs = inspect.call_method1("getmembers", (&module,))?;
            for pair in member_pairs.try_iter()? {
                let pair = pair?;
                let name: String = pair.get_item(0)?.extract()?;
                if name.starts_with("__") && name.ends_with("__") {
                    continue; // dunder module attributes (e.g. __name__, __file__)
                }
                let obj = pair.get_item(1)?;

                let kind = classify(py, &inspect, &obj, &submodule_names, &name)?;
                let Some(kind) = kind else { continue };

                let signature = signature_of(&inspect, &obj);
                let member_doc = if kind == MemberKind::Attribute {
                    None
                } else {
                    inspect
                        .call_method1("getdoc", (&obj,))?
                        .extract::<Option<String>>()
                        .unwrap_or(None)
                };

                members.push(MemberInfo {
                    name,
                    kind,
                    inherited: false,
                    signature,
                    overloads: Vec::new(),
                    docstring: member_doc,
                });
            }

            Ok(ModuleIntrospection {
                name: module_name.to_string(),
                docstring,
                all,
                members,
            })
        })
    })
}

/// Import `module_name` and introspect one named callable, including aliases
/// that are not represented by a top-level `def` in the module source.
pub fn introspect_function(
    module_name: &str,
    function_name: &str,
    mock_imports: &[String],
) -> PyResult<MemberInfo> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            install_mock_imports_unlocked(py, mock_imports)?;
            let module = py.import(module_name)?;
            let function = module.getattr(function_name)?;
            let inspect = py.import("inspect")?;
            let signature = signature_of(&inspect, &function);
            let docstring = inspect
                .call_method1("getdoc", (&function,))?
                .extract::<Option<String>>()
                .unwrap_or(None)
                .or_else(|| {
                    let analyzer = py
                        .import("sphinx.pycode")
                        .ok()?
                        .getattr("ModuleAnalyzer")
                        .ok()?
                        .call_method1("for_module", (module_name,))
                        .ok()?;
                    let docs = analyzer.call_method0("find_attr_docs").ok()?;
                    let lines = docs.call_method1("get", (("", function_name),)).ok()?;
                    lines
                        .extract::<Vec<String>>()
                        .ok()
                        .map(|lines| lines.join("\n").trim().to_string())
                        .filter(|doc| !doc.is_empty())
                });

            Ok(MemberInfo {
                name: function_name.to_string(),
                kind: MemberKind::Function,
                inherited: false,
                signature,
                overloads: Vec::new(),
                docstring,
            })
        })
    })
}

/// Read Python source and definition line spans with Sphinx's `ModuleAnalyzer`
/// without importing or executing the module.
pub fn analyze_python_source_file(
    module_name: &str,
    path: &Path,
) -> PyResult<(String, PythonSourceTags)> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            let analyzer_type = py.import("sphinx.pycode")?.getattr("ModuleAnalyzer")?;
            let analyzer = analyzer_type
                .call_method1("for_file", (path.to_string_lossy().as_ref(), module_name))?;
            let source = analyzer.getattr("code")?.extract::<String>()?;
            let tags = analyzer
                .call_method0("find_tags")?
                .extract::<PythonSourceTags>()?;
            Ok((source, tags))
        })
    })
}

pub(crate) fn resolve_python_object_source(
    module_name: &str,
    object_name: &str,
) -> PyResult<Option<(String, PathBuf, String)>> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            let module = py.import(module_name)?;
            let mut object = module.into_any();
            for component in object_name.split('.') {
                match object.getattr(component) {
                    Ok(value) => object = value,
                    Err(error)
                        if error.is_instance_of::<pyo3::exceptions::PyAttributeError>(py) =>
                    {
                        return Ok(None);
                    }
                    Err(error) => return Err(error),
                }
            }

            let inspect = py.import("inspect")?;
            let source_path = match inspect.call_method1("getsourcefile", (&object,)) {
                Ok(path) if path.is_none() => return Ok(None),
                Ok(path) => path.extract::<String>()?,
                Err(error) if error.is_instance_of::<pyo3::exceptions::PyTypeError>(py) => {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            };
            let actual_module = object
                .getattr("__module__")
                .and_then(|value| value.extract::<String>())
                .unwrap_or_else(|_| module_name.to_string());
            let qualified_name = object
                .getattr("__qualname__")
                .or_else(|_| object.getattr("__name__"))?
                .extract::<String>()?;
            Ok(Some((
                actual_module,
                PathBuf::from(source_path),
                qualified_name,
            )))
        })
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn inheritance_graph_data(
    class_names: &[String],
    current_module: Option<&str>,
    parts: i64,
    private_bases: bool,
    top_classes: &[String],
    include_subclasses: bool,
    graph_name: &str,
    urls: &[(String, String)],
) -> PyResult<(Vec<String>, String)> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            let module = py.import("sphinx.ext.inheritance_diagram")?;
            let graph_type = module.getattr("InheritanceGraph")?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("show_builtins", false)?;
            kwargs.set_item("private_bases", private_bases)?;
            kwargs.set_item("parts", parts)?;
            kwargs.set_item("aliases", PyDict::new(py))?;
            kwargs.set_item("top_classes", PyList::new(py, top_classes)?)?;
            kwargs.set_item("include_subclasses", include_subclasses)?;
            let graph = graph_type.call(
                (PyList::new(py, class_names)?, current_module),
                Some(&kwargs),
            )?;
            let graph_classes = graph
                .call_method0("get_all_class_names")?
                .extract::<Vec<String>>()?;
            let urls_dict = PyDict::new(py);
            for (name, url) in urls {
                urls_dict.set_item(name, url)?;
            }
            let dot = graph
                .call_method1(
                    "_generate_dot",
                    (
                        graph_name,
                        &urls_dict,
                        py.None(),
                        py.None(),
                        py.None(),
                        py.None(),
                    ),
                )?
                .extract::<String>()?;
            Ok((graph_classes, dot))
        })
    })
}

pub fn introspect_module_attribute(
    module_name: &str,
    attribute_name: &str,
    mock_imports: &[String],
) -> PyResult<Option<ModuleAttributeIntrospection>> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            install_mock_imports_unlocked(py, mock_imports)?;
            let module = py.import(module_name)?;
            let attributes = module.getattr("__dict__")?;
            let attributes: &Bound<'_, PyDict> = attributes.cast()?;
            let Some(value) = attributes.get_item(attribute_name)? else {
                return Ok(None);
            };
            let mut signature_suffix = String::new();
            if let Some(annotation) = object_annotation(&module, attribute_name)? {
                let text = py
                    .import("sphinx.util.typing")?
                    .getattr("stringify_annotation")?
                    .call1((annotation, "smart"))?
                    .extract::<String>()?;
                signature_suffix.push_str(": ");
                signature_suffix.push_str(&text);
            }
            if let Some(value) = format_simple_attribute_value(&value)? {
                signature_suffix.push_str(" = ");
                signature_suffix.push_str(&value);
            }
            Ok(Some(ModuleAttributeIntrospection {
                signature_suffix,
                docstring: source_module_attribute_doc(py, module_name, attribute_name)?,
            }))
        })
    })
}

/// Import `module_name`, resolve `class_name` as an attribute of it, and
/// introspect the class's own members (methods/attributes/properties).
pub fn introspect_class(
    module_name: &str,
    class_name: &str,
    mock_imports: &[String],
) -> PyResult<ClassIntrospection> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            install_mock_imports_unlocked(py, mock_imports)?;
            let module = py.import(module_name)?;
            let class = module.getattr(class_name)?;
            let inspect = py.import("inspect")?;

            let docstring = inspect
                .call_method1("getdoc", (&class,))?
                .extract::<Option<String>>()?;
            let signature = class_signature_of(&inspect, &class);

            let mut own_member_names = HashSet::new();
            for key in class.getattr("__dict__")?.call_method0("keys")?.try_iter()? {
                own_member_names.insert(key?.extract::<String>()?);
            }
            let mut observed_member_names = HashSet::new();
            let mut members = Vec::new();
            let member_pairs = inspect.call_method1("getmembers", (&class,))?;
            for pair in member_pairs.try_iter()? {
                let pair = pair?;
                let name: String = pair.get_item(0)?.extract()?;
                if name.starts_with("__") && name.ends_with("__") && name != "__init__" {
                    continue;
                }
                let obj = pair.get_item(1)?;

                let kind = if inspect
                    .call_method1("isroutine", (&obj,))?
                    .extract::<bool>()?
                {
                    MemberKind::Method
                } else if is_property(py, &obj)? {
                    MemberKind::Property
                } else {
                    MemberKind::Attribute
                };

                let signature = if kind == MemberKind::Method {
                    signature_of(&inspect, &obj)
                } else if matches!(kind, MemberKind::Attribute | MemberKind::Property) {
                    attribute_signature(py, &class, &name, Some(&obj), kind)?
                } else {
                    None
                };
                let overloads = if kind == MemberKind::Method {
                    overload_signatures(py, &inspect, &obj)?
                } else {
                    Vec::new()
                };
                let member_doc = if kind == MemberKind::Attribute {
                    source_attribute_doc(py, &class, &name)?
                } else {
                    inspect
                        .call_method1("getdoc", (&obj,))?
                        .extract::<Option<String>>()
                        .unwrap_or(None)
                };

                observed_member_names.insert(name.clone());
                members.push(MemberInfo {
                    inherited: !own_member_names.contains(&name),
                    name,
                    kind,
                    signature,
                    overloads,
                    docstring: member_doc,
                });
            }

            let annotations = match class.getattr("__annotations__") {
                Ok(annotations) => Some(annotations),
                Err(error)
                    if error.is_instance_of::<pyo3::exceptions::PyAttributeError>(py) =>
                {
                    None
                }
                Err(error) => return Err(error),
            };
            if let Some(annotations) = annotations {
                for key in annotations.call_method0("keys")?.try_iter()? {
                    let name: String = key?.extract()?;
                    if observed_member_names.insert(name.clone()) {
                        let signature =
                            attribute_signature(py, &class, &name, None, MemberKind::Attribute)?;
                        members.push(MemberInfo {
                            name: name.clone(),
                            kind: MemberKind::Attribute,
                            inherited: false,
                            signature,
                            overloads: Vec::new(),
                            docstring: source_attribute_doc(py, &class, &name)?,
                        });
                    }
                }
            }

            Ok(ClassIntrospection {
                name: class_name.to_string(),
                docstring,
                signature,
                members,
            })
        })
    })
}

/// Return the source comment documentation for a class attribute, searching
/// the class MRO the way autodoc resolves inherited attribute documentation.
pub fn attribute_doc(
    module_name: &str,
    class_name: &str,
    attribute_name: &str,
    mock_imports: &[String],
) -> PyResult<Option<String>> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            install_mock_imports_unlocked(py, mock_imports)?;
            let module = py.import(module_name)?;
            let class = module.getattr(class_name)?;
            source_attribute_doc(py, &class, attribute_name)
        })
    })
}

fn source_attribute_doc(
    py: Python<'_>,
    class: &Bound<'_, PyAny>,
    attribute_name: &str,
) -> PyResult<Option<String>> {
    let analyzer_type = py.import("sphinx.pycode")?.getattr("ModuleAnalyzer")?;
    for base in class.getattr("__mro__")?.try_iter()? {
        let base = base?;
        let base_module: String = base.getattr("__module__")?.extract()?;
        let base_name: String = base.getattr("__name__")?.extract()?;
        let Ok(analyzer) = analyzer_type.call_method1("for_module", (&base_module,)) else {
            continue;
        };
        let docs = analyzer.call_method0("find_attr_docs")?;
        let lines = docs.call_method1("get", ((base_name, attribute_name),))?;
        if !lines.is_none() {
            let text = lines.extract::<Vec<String>>()?.join("\n");
            let text = text.trim();
            if !text.is_empty() {
                return Ok(Some(text.to_string()));
            }
        }
    }
    Ok(None)
}

fn source_module_attribute_doc(
    py: Python<'_>,
    module_name: &str,
    attribute_name: &str,
) -> PyResult<Option<String>> {
    let analyzer_type = py.import("sphinx.pycode")?.getattr("ModuleAnalyzer")?;
    let analyzer = analyzer_type.call_method1("for_module", (module_name,))?;
    let docs = analyzer.call_method0("find_attr_docs")?;
    let lines = docs.call_method1("get", (("", attribute_name),))?;
    if lines.is_none() {
        return Ok(None);
    }
    let text = lines.extract::<Vec<String>>()?.join("\n");
    let text = text.trim();
    Ok((!text.is_empty()).then(|| text.to_string()))
}

/// Return a deterministic literal value for simple class attributes.
/// Complex objects are omitted rather than rendered with process-specific reprs.
pub fn attribute_value(
    module_name: &str,
    class_name: &str,
    attribute_name: &str,
    mock_imports: &[String],
) -> PyResult<Option<String>> {
    Python::attach(|py| {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        with_python_runtime_lock(py, || {
            install_mock_imports_unlocked(py, mock_imports)?;
            let module = py.import(module_name)?;
            let class = module.getattr(class_name)?;
            let inspect = py.import("inspect")?;
            let value = match inspect.call_method1("getattr_static", (&class, attribute_name)) {
                Ok(value) => value,
                Err(error) if error.is_instance_of::<pyo3::exceptions::PyAttributeError>(py) => {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            };

            format_simple_attribute_value(&value)
        })
    })
}

fn format_simple_attribute_value(value: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if value.is_none() {
        return Ok(Some("None".to_string()));
    }
    if let Ok(boolean) = value.extract::<bool>() {
        return Ok(Some(if boolean { "True" } else { "False" }.to_string()));
    }
    if let Ok(integer) = value.extract::<i64>() {
        return Ok(Some(integer.to_string()));
    }
    if value.is_instance_of::<pyo3::types::PyFloat>() {
        return Ok(Some(value.repr()?.extract::<String>()?));
    }
    if value.is_instance_of::<pyo3::types::PyString>() {
        return Ok(Some(value.repr()?.extract::<String>()?));
    }
    if let Ok(list) = value.cast::<pyo3::types::PyList>() {
        let mut items = Vec::with_capacity(list.len());
        for item in list.iter() {
            let Some(formatted) = format_simple_attribute_value(&item)? else {
                return Ok(None);
            };
            items.push(formatted);
        }
        return Ok(Some(format!("[{}]", items.join(", "))));
    }
    if let Ok(tuple) = value.cast::<pyo3::types::PyTuple>() {
        let mut items = Vec::with_capacity(tuple.len());
        for item in tuple.iter() {
            let Some(formatted) = format_simple_attribute_value(&item)? else {
                return Ok(None);
            };
            items.push(formatted);
        }
        return Ok(Some(if items.len() == 1 {
            format!("({},)", items[0])
        } else {
            format!("({})", items.join(", "))
        }));
    }
    if let Ok(dict) = value.cast::<pyo3::types::PyDict>() {
        let mut entries = Vec::with_capacity(dict.len());
        for (key, val) in dict.iter() {
            let (Some(k), Some(v)) = (
                format_simple_attribute_value(&key)?,
                format_simple_attribute_value(&val)?,
            ) else {
                return Ok(None);
            };
            entries.push(format!("{k}: {v}"));
        }
        return Ok(Some(format!("{{{}}}", entries.join(", "))));
    }
    Ok(None)
}

fn is_property(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<bool> {
    let builtins = py.import("builtins")?;
    let property_ty = builtins.getattr("property")?;
    obj.is_instance(&property_ty)
}

fn object_annotation<'py>(
    object: &Bound<'py, PyAny>,
    name: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let annotations = match object.getattr("__annotations__") {
        Ok(annotations) => annotations,
        Err(error)
            if error.is_instance_of::<pyo3::exceptions::PyAttributeError>(object.py()) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    annotations.cast::<PyDict>()?.get_item(name)
}

fn attribute_signature(
    py: Python<'_>,
    class: &Bound<'_, PyAny>,
    name: &str,
    value: Option<&Bound<'_, PyAny>>,
    kind: MemberKind,
) -> PyResult<Option<String>> {
    let annotation = if kind == MemberKind::Property {
        match value {
            Some(property) => match property.getattr("fget") {
                Ok(getter) if !getter.is_none() => object_annotation(&getter, "return")?,
                Ok(_) => None,
                Err(error)
                    if error.is_instance_of::<pyo3::exceptions::PyAttributeError>(py) =>
                {
                    None
                }
                Err(error) => return Err(error),
            },
            None => None,
        }
    } else {
        object_annotation(class, name)?
    };

    let mut suffix = String::new();
    if let Some(annotation) = annotation {
        let text = py
            .import("sphinx.util.typing")?
            .getattr("stringify_annotation")?
            .call1((annotation, "smart"))?
            .extract::<String>()?;
        suffix.push_str(": ");
        suffix.push_str(&text);
    }
    if kind == MemberKind::Attribute
        && let Some(value) = value
        && !py
            .import("inspect")?
            .call_method1("isdatadescriptor", (value,))?
            .extract::<bool>()?
    {
        let description = py
            .import("sphinx.util.inspect")?
            .getattr("object_description")?
            .call1((value,))?
            .extract::<String>()?;
        suffix.push_str(" = ");
        suffix.push_str(&description);
    }
    Ok((!suffix.is_empty()).then_some(suffix))
}

fn signature_of(inspect: &Bound<'_, PyAny>, obj: &Bound<'_, PyAny>) -> Option<String> {
    stringify_signature_of(inspect, obj, false)
}

fn class_signature_of(inspect: &Bound<'_, PyAny>, class: &Bound<'_, PyAny>) -> Option<String> {
    stringify_signature_of(inspect, class, true)
}

fn stringify_signature_of(
    inspect: &Bound<'_, PyAny>,
    obj: &Bound<'_, PyAny>,
    omit_return_annotation: bool,
) -> Option<String> {
    let kwargs = PyDict::new(inspect.py());
    kwargs.set_item("eval_str", true).ok()?;
    let mut sig = inspect
        .call_method("signature", (obj,), Some(&kwargs))
        .or_else(|_| inspect.call_method1("signature", (obj,)))
        .ok()?;
    if omit_return_annotation {
        let empty = inspect.getattr("Signature").ok()?.getattr("empty").ok()?;
        let kwargs = PyDict::new(inspect.py());
        kwargs.set_item("return_annotation", empty).ok()?;
        sig = sig.call_method("replace", (), Some(&kwargs)).ok()?;
    }
    let formatter = inspect
        .py()
        .import("sphinx.util.inspect")
        .ok()?
        .getattr("stringify_signature")
        .ok()?;
    let kwargs = PyDict::new(inspect.py());
    kwargs.set_item("unqualified_typehints", true).ok()?;
    formatter
        .call((sig,), Some(&kwargs))
        .ok()?
        .extract::<String>()
        .ok()
}

fn overload_signatures(
    py: Python<'_>,
    inspect: &Bound<'_, PyAny>,
    obj: &Bound<'_, PyAny>,
) -> PyResult<Vec<String>> {
    let typing = py.import("typing")?;
    let get_overloads = match typing.getattr("get_overloads") {
        Ok(get_overloads) => get_overloads,
        Err(error) if error.is_instance_of::<pyo3::exceptions::PyAttributeError>(py) => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let overloads = match get_overloads.call1((obj,)) {
        Ok(overloads) => overloads,
        Err(error) if error.is_instance_of::<pyo3::exceptions::PyAttributeError>(py) => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let mut signatures = Vec::new();
    for overload in overloads.try_iter()? {
        if let Some(signature) = signature_of(inspect, &overload?) {
            signatures.push(signature);
        }
    }
    Ok(signatures)
}

fn classify(
    py: Python<'_>,
    inspect: &Bound<'_, PyAny>,
    obj: &Bound<'_, PyAny>,
    submodule_names: &HashSet<String>,
    name: &str,
) -> PyResult<Option<MemberKind>> {
    if submodule_names.contains(name) && inspect.call_method1("ismodule", (obj,))?.extract()? {
        return Ok(Some(MemberKind::Module));
    }
    if inspect.call_method1("isclass", (obj,))?.extract::<bool>()? {
        let builtins = py.import("builtins")?;
        let base_exception = builtins.getattr("BaseException")?;
        if obj.is_subclass_of(&base_exception).unwrap_or(false) {
            return Ok(Some(MemberKind::Exception));
        }
        return Ok(Some(MemberKind::Class));
    }
    if inspect
        .call_method1("isfunction", (obj,))?
        .extract::<bool>()?
        || inspect
            .call_method1("isbuiltin", (obj,))?
            .extract::<bool>()?
    {
        return Ok(Some(MemberKind::Function));
    }
    if inspect
        .call_method1("ismodule", (obj,))?
        .extract::<bool>()?
    {
        // A re-exported module that isn't a direct submodule (e.g.
        // `import os` inside the target module) — not a documentable member.
        return Ok(None);
    }
    // Anything else callable-ish gets skipped; simple values are attributes.
    Ok(Some(MemberKind::Attribute))
}

trait PyAnyIsSubclassOf {
    fn is_subclass_of(&self, other: &Bound<'_, PyAny>) -> PyResult<bool>;
}

impl PyAnyIsSubclassOf for Bound<'_, PyAny> {
    fn is_subclass_of(&self, other: &Bound<'_, PyAny>) -> PyResult<bool> {
        let builtins = other.py().import("builtins")?;
        let issubclass = builtins.getattr("issubclass")?;
        issubclass.call1((self, other))?.extract()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn introspects_stdlib_module() {
        let result = introspect_module("json", &[]);
        let modinfo = match result {
            Ok(m) => m,
            Err(e) => panic!("expected json to introspect cleanly: {e}"),
        };
        assert_eq!(modinfo.name, "json");
        assert!(modinfo.functions().contains(&"dumps".to_string()));
        assert!(modinfo.functions().contains(&"loads".to_string()));
    }

    #[test]
    fn introspects_class_methods() {
        let result = introspect_class("collections", "OrderedDict", &[]);
        let classinfo = match result {
            Ok(c) => c,
            Err(e) => panic!("expected OrderedDict to introspect cleanly: {e}"),
        };
        assert!(classinfo.methods().contains(&"popitem".to_string()));

        let decoder = introspect_class("json", "JSONDecoder", &[])
            .expect("expected JSONDecoder to introspect cleanly");
        assert!(
            decoder
                .signature
                .as_deref()
                .is_some_and(|signature| signature.starts_with("(*, object_hook="))
        );
    }

    #[test]
    fn finds_inherited_attribute_source_documentation() {
        let result = attribute_doc("sphinx.builders.html", "StandaloneHTMLBuilder", "name", &[])
            .expect("attribute documentation lookup should succeed");

        assert!(result.is_some_and(|text| text.contains("select builders on the command line")));
    }

    #[test]
    fn extracts_simple_class_attribute_values() {
        let required = attribute_value(
            "docutils.parsers.rst",
            "Directive",
            "required_arguments",
            &[],
        )
        .unwrap();
        let whitespace = attribute_value(
            "docutils.parsers.rst",
            "Directive",
            "final_argument_whitespace",
            &[],
        )
        .unwrap();
        let option_spec =
            attribute_value("docutils.parsers.rst", "Directive", "option_spec", &[]).unwrap();

        assert_eq!(required.as_deref(), Some("0"));
        assert_eq!(whitespace.as_deref(), Some("False"));
        assert_eq!(option_spec.as_deref(), Some("None"));
    }

    #[test]
    fn extracts_list_of_strings_class_attribute_value() {
        let supported = attribute_value(
            "sphinx.builders.html",
            "StandaloneHTMLBuilder",
            "supported_image_types",
            &[],
        )
        .unwrap();

        assert_eq!(
            supported.as_deref(),
            Some("['image/svg+xml', 'image/png', 'image/gif', 'image/jpeg']")
        );
    }

    #[test]
    fn missing_module_is_an_error_not_a_panic() {
        let result = introspect_module("this_module_does_not_exist_xyz", &[]);
        assert!(result.is_err());
    }

    #[test]
    fn mock_import_lets_missing_dependency_resolve() {
        Python::attach(|py| {
            install_mock_imports(py, &["totally_fake_dependency_xyz".to_string()])
                .expect("mock install should not fail");
            let imported = py.import("totally_fake_dependency_xyz");
            assert!(imported.is_ok(), "mocked module should now import");
        });
    }

    #[test]
    fn mock_import_mocks_parent_packages_too() {
        Python::attach(|py| {
            install_mock_imports(py, &["fake_pkg_xyz.sub.leaf".to_string()])
                .expect("mock install should not fail");
            assert!(py.import("fake_pkg_xyz").is_ok());
            assert!(py.import("fake_pkg_xyz.sub").is_ok());
            assert!(py.import("fake_pkg_xyz.sub.leaf").is_ok());

            // Installing mock for an already-importable module (`json`) is a no-op.
            install_mock_imports(py, &["json".to_string()]).unwrap();
            // Installing a second submodule under an existing mocked parent reuses parent.
            install_mock_imports(py, &["fake_pkg_xyz.other".to_string()]).unwrap();
            assert!(py.import("fake_pkg_xyz.other").is_ok());
        });
    }

    #[test]
    fn format_simple_attribute_value_covers_bool_float_tuple_dict_and_unformattable() {
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"
class CustomObj:
    pass
values = {
    't': True,
    'f': 3.5,
    't1': (1,),
    't2': (1, 'a'),
    't_bad': (CustomObj(),),
    'l_bad': [CustomObj()],
    'd_ok': {'k': 2},
    'd_bad': {'k': CustomObj()},
}
",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let values = globals.get_item("values").unwrap().unwrap();
            let dict = values.cast::<PyDict>().unwrap();
            assert_eq!(
                format_simple_attribute_value(&dict.get_item("t").unwrap().unwrap())
                    .unwrap()
                    .as_deref(),
                Some("True")
            );
            assert_eq!(
                format_simple_attribute_value(&dict.get_item("f").unwrap().unwrap())
                    .unwrap()
                    .as_deref(),
                Some("3.5")
            );
            assert_eq!(
                format_simple_attribute_value(&dict.get_item("t1").unwrap().unwrap())
                    .unwrap()
                    .as_deref(),
                Some("(1,)")
            );
            assert_eq!(
                format_simple_attribute_value(&dict.get_item("t2").unwrap().unwrap())
                    .unwrap()
                    .as_deref(),
                Some("(1, 'a')")
            );
            assert_eq!(
                format_simple_attribute_value(&dict.get_item("t_bad").unwrap().unwrap()).unwrap(),
                None
            );
            assert_eq!(
                format_simple_attribute_value(&dict.get_item("l_bad").unwrap().unwrap()).unwrap(),
                None
            );
            assert_eq!(
                format_simple_attribute_value(&dict.get_item("d_ok").unwrap().unwrap())
                    .unwrap()
                    .as_deref(),
                Some("{'k': 2}")
            );
            assert_eq!(
                format_simple_attribute_value(&dict.get_item("d_bad").unwrap().unwrap()).unwrap(),
                None
            );
        });
    }
}
