//! `PyAppFacade` — the `app`-shaped object passed to a Python extension's
//! `setup(app)` function by [`crate::application::SphinxApp::load_extension`].
//!
//! The facade connects Python extension registration to the shared component,
//! parser, and domain registries. `connect()` wraps Python callables as native
//! [`crate::app_events::AppEventManager`] listeners, constructing a fresh
//! facade for each callback as upstream does.
//!
//! Directives, roles, domains, source suffixes, source parsers, object types,
//! themes, config values, and page assets are wired into their runtime
//! registries. Builder/node registration and post-transform/autodocumenter
//! hooks remain limited stubs.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::rc::Rc;

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PySet, PyTuple};

use crate::app_events::{EventArg, EventError, SharedEvents};
use crate::config::ConfigVal;
use crate::environment::SharedEnv;
use crate::registry::{CssFile, JsFile, SharedRegistry};

fn python_class_name(value: &Bound<'_, PyAny>) -> PyResult<String> {
    let class = if value.hasattr("__name__")? && value.hasattr("__module__")? {
        value.clone()
    } else {
        value.getattr("__class__")?
    };
    let module = class.getattr("__module__")?.extract::<String>()?;
    let name = class.getattr("__name__")?.extract::<String>()?;
    Ok(format!("{module}.{name}"))
}

fn json_value_to_py(py: Python<'_>, value: &serde_json::Value) -> PyResult<Py<PyAny>> {
    Ok(match value {
        serde_json::Value::Null => py.None(),
        serde_json::Value::Bool(value) => value.into_pyobject(py)?.to_owned().into_any().unbind(),
        serde_json::Value::Number(value) => {
            if let Some(value) = value.as_i64() {
                value.into_pyobject(py)?.into_any().unbind()
            } else if let Some(value) = value.as_u64() {
                value.into_pyobject(py)?.into_any().unbind()
            } else {
                value
                    .as_f64()
                    .ok_or_else(|| pyo3::exceptions::PyValueError::new_err("invalid JSON number"))?
                    .into_pyobject(py)?
                    .into_any()
                    .unbind()
            }
        }
        serde_json::Value::String(value) => value.into_pyobject(py)?.into_any().unbind(),
        serde_json::Value::Array(values) => {
            let values = values
                .iter()
                .map(|value| json_value_to_py(py, value))
                .collect::<PyResult<Vec<_>>>()?;
            PyList::new(py, values)?.into_any().unbind()
        }
        serde_json::Value::Object(values) => {
            let dict = PyDict::new(py);
            for (key, value) in values {
                dict.set_item(key, json_value_to_py(py, value)?)?;
            }
            dict.into_any().unbind()
        }
    })
}

fn event_arg_to_py(py: Python<'_>, arg: &EventArg) -> PyResult<Vec<Py<PyAny>>> {
    Ok(match arg {
        EventArg::None => vec![py.None()],
        EventArg::Exception(message) => {
            let exception = pyo3::exceptions::PyRuntimeError::new_err(message.clone());
            vec![exception.value(py).clone().unbind().into()]
        }
        EventArg::Str(value) => vec![value.into_pyobject(py)?.into_any().unbind()],
        EventArg::StrList(values) => vec![PyList::new(py, values)?.into_any().unbind()],
        EventArg::Config(config) => {
            vec![Py::new(py, PyConfigFacade::new(config.clone()))?.into_any()]
        }
        EventArg::Doctree(tree) => {
            vec![Py::new(py, docutilsrs::python::PyDoctree::new(tree.clone()))?.into_any()]
        }
        EventArg::HtmlPageContext {
            pagename,
            templatename,
            context,
            doctree,
        } => {
            let context_dict = PyDict::new(py);
            for (key, value) in context.borrow().iter() {
                context_dict.set_item(key, json_value_to_py(py, value)?)?;
            }
            let doctree = match doctree {
                Some(tree) => {
                    Py::new(py, docutilsrs::python::PyDoctree::new(tree.clone()))?.into_any()
                }
                None => py.None(),
            };
            vec![
                pagename.into_pyobject(py)?.into_any().unbind(),
                templatename.into_pyobject(py)?.into_any().unbind(),
                context_dict.into_any().unbind(),
                doctree,
            ]
        }
    })
}

fn sync_html_context_from_py(
    py: Python<'_>,
    native_context: &Rc<RefCell<BTreeMap<String, serde_json::Value>>>,
    python_context: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let json = py.import("json")?;
    let serialized = json
        .call_method1("dumps", (python_context,))?
        .extract::<String>()?;
    let updated = serde_json::from_str(&serialized)
        .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
    *native_context.borrow_mut() = updated;
    Ok(())
}

/// Convert a native [`ConfigVal`] into a Python object, recursively.
///
/// Used only to *seed* [`PyConfigFacade`]'s store from the already-resolved
/// [`crate::config::SphinxConfig`] once per [`crate::application::SphinxApp`]
/// — every subsequent read/write happens directly against the Python
/// objects already stored there (see `SharedConfig`'s docs).
fn configval_to_py(py: Python<'_>, value: &ConfigVal) -> PyResult<Py<PyAny>> {
    Ok(match value {
        ConfigVal::Null => py.None(),
        ConfigVal::Bool(b) => b.into_pyobject(py)?.to_owned().into_any().unbind(),
        ConfigVal::Int(i) => i.into_pyobject(py)?.into_any().unbind(),
        ConfigVal::Float(f) => f.into_pyobject(py)?.into_any().unbind(),
        ConfigVal::Str(s) => s.into_pyobject(py)?.into_any().unbind(),
        ConfigVal::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(configval_to_py(py, item)?);
            }
            PyList::new(py, out)?.into_any().unbind()
        }
        ConfigVal::Map(entries) => {
            let dict = PyDict::new(py);
            for (k, v) in entries {
                dict.set_item(k, configval_to_py(py, v)?)?;
            }
            dict.into_any().unbind()
        }
    })
}

/// Shared, mutable `app.config` store: `name -> Python object`.
///
/// One instance lives on [`crate::application::SphinxApp`] for the whole
/// build (`SphinxApp::py_config`) and is cloned (cheap `Rc` clone, same
/// backing map) into every [`PyAppFacade`] constructed for that app —
/// exactly the same sharing pattern [`SharedEvents`] already uses for
/// `connect`/`emit`. Seeded once from [`crate::config::SphinxConfig`]'s
/// already-resolved options (`conf.py` values merged with `-D` overrides
/// and built-in defaults) via [`configval_to_py`]; every read after that
/// point (`app.config.x`) and every write (`app.config.x = y` or
/// `add_config_value`) goes directly through this map, so mutations from
/// one extension's `setup()` are visible to every later listener
/// invocation and to every other extension loaded afterward — matching
/// upstream's single persistent `Config` object.
pub type SharedConfig = Rc<RefCell<HashMap<String, Py<PyAny>>>>;

/// Seed a fresh [`SharedConfig`] from a resolved [`crate::config::SphinxConfig`].
pub fn seed_shared_config(py: Python<'_>, config: &crate::config::SphinxConfig) -> SharedConfig {
    let mut map = HashMap::new();
    for entry in config.iter() {
        if let Ok(value) = configval_to_py(py, &entry.value) {
            map.insert(entry.name, value);
        }
    }
    Rc::new(RefCell::new(map))
}

/// The `app.config`-shaped object backing [`PyAppFacade::config`].
///
/// Mirrors `sphinx.config.Config`'s attribute-style access
/// (`app.config.project`, `app.config.html_baseurl = ...`) over a plain
/// Python object store (see [`SharedConfig`]). **Accepted deviation:**
/// reading a name that was never seeded from `SphinxConfig` and never
/// registered via [`PyAppFacade::add_config_value`] returns `None` rather
/// than raising `AttributeError` like real Sphinx — replicating upstream's
/// exact raise would require tracking every core option *and* every
/// extension's registrations with full fidelity, whereas a well-behaved
/// extension's `if app.config.some_flag:` treats `None` the same as
/// "unset" anyway.
#[pyclass(
    unsendable,
    skip_from_py_object,
    name = "_ConfigFacade",
    module = "sphinxdocrs"
)]
#[derive(Clone)]
pub struct PyConfigFacade {
    store: SharedConfig,
}

impl PyConfigFacade {
    pub fn new(store: SharedConfig) -> Self {
        Self { store }
    }
}

#[pymethods]
impl PyConfigFacade {
    /// Mirrors `Config.__getattr__` — see the accepted-deviation note above
    /// re: `None` vs. `AttributeError` for a name that was never set.
    fn __getattr__(&self, py: Python<'_>, name: &str) -> Py<PyAny> {
        self.store
            .borrow()
            .get(name)
            .map(|v| v.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }

    /// Mirrors plain instance-attribute assignment (`Config` does not
    /// override `__setattr__` upstream, so `app.config.x = y` is just a
    /// dict write there too).
    fn __setattr__(&self, name: String, value: Py<PyAny>) {
        self.store.borrow_mut().insert(name, value);
    }

    /// Mirrors `Config.__contains__(name)`.
    fn __contains__(&self, name: &str) -> bool {
        self.store.borrow().contains_key(name)
    }
}

pub type SharedEnvAttributes = Rc<RefCell<HashMap<String, Py<PyAny>>>>;
pub type SharedPythonEventListeners = Rc<RefCell<HashMap<String, Vec<(usize, i64, Py<PyAny>)>>>>;

fn path_to_py(py: Python<'_>, path: &Path) -> PyResult<Py<PyAny>> {
    let path = path.to_string_lossy();
    Ok(py
        .import("pathlib")?
        .getattr("Path")?
        .call1((path.as_ref(),))?
        .unbind())
}

#[pyclass(
    unsendable,
    skip_from_py_object,
    name = "_EnvironmentFacade",
    module = "sphinxdocrs"
)]
#[derive(Clone)]
pub struct PyEnvironmentFacade {
    env: SharedEnv,
    config: SharedConfig,
    attributes: SharedEnvAttributes,
}

impl PyEnvironmentFacade {
    pub fn new(env: SharedEnv, config: SharedConfig, attributes: SharedEnvAttributes) -> Self {
        Self {
            env,
            config,
            attributes,
        }
    }
}

#[pymethods]
impl PyEnvironmentFacade {
    fn __getattr__(&self, py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
        match name {
            "srcdir" => path_to_py(py, &self.env.borrow().srcdir),
            "doctreedir" => path_to_py(py, &self.env.borrow().doctreedir),
            "config" => Ok(Py::new(py, PyConfigFacade::new(self.config.clone()))?.into_any()),
            "domaindata" => {
                if let Some(value) = self.attributes.borrow().get(name) {
                    return Ok(value.clone_ref(py));
                }
                let initial_data = self.env.borrow().domaindata.clone();
                let data = PyDict::new(py);
                for (domain, entries) in initial_data {
                    let domain_data = PyDict::new(py);
                    for (key, value) in entries {
                        domain_data.set_item(key, value)?;
                    }
                    data.set_item(domain, domain_data)?;
                }
                let data = data.into_any().unbind();
                self.attributes
                    .borrow_mut()
                    .insert(name.to_owned(), data.clone_ref(py));
                Ok(data)
            }
            _ => self
                .attributes
                .borrow()
                .get(name)
                .map(|value| value.clone_ref(py))
                .ok_or_else(|| pyo3::exceptions::PyAttributeError::new_err(name.to_string())),
        }
    }

    #[getter]
    fn found_docs(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let docs: Vec<String> = self.env.borrow().found_docs().iter().cloned().collect();
        Ok(PySet::new(py, docs)?.into_any().unbind())
    }

    #[pyo3(signature = (docname, base=true))]
    fn doc2path(&self, py: Python<'_>, docname: &str, base: bool) -> PyResult<Py<PyAny>> {
        let path = {
            let env = self.env.borrow();
            let path = env.doc2path(docname);
            if base {
                path
            } else {
                path.strip_prefix(&env.srcdir)
                    .map(Path::to_path_buf)
                    .unwrap_or(path)
            }
        };
        path_to_py(py, &path)
    }

    fn __setattr__(&self, name: String, value: Py<PyAny>) {
        self.attributes.borrow_mut().insert(name, value);
    }
}

// ── page-asset registration (`add_css_file` / `add_js_file`) ─────────────────

/// Accumulates `app.add_css_file`/`app.add_js_file` registrations made by
/// Python extension `setup(app)` functions (and any event listener they
/// connect), for [`crate::application::SphinxApp::build`] to fold into
/// [`crate::environment::BuildEnvironment`] before dispatching to a
/// builder. Shared (via `Rc<RefCell<_>>`) between every [`PyAppFacade`]
/// constructed for the lifetime of one `SphinxApp`, the same way
/// [`SharedEvents`]/[`SharedConfig`] are.
pub type SharedAssets = Rc<RefCell<AssetAccumulator>>;

/// See [`SharedAssets`].
#[derive(Debug, Clone, Default)]
pub struct AssetAccumulator {
    pub css_files: Vec<CssFile>,
    pub js_files: Vec<JsFile>,
}

/// Convert a `**kwargs` dict of extension-supplied `<link>`/`<script>`
/// attributes (e.g. `data-project="..."`, `integrity="..."`) into a
/// `key -> value` string map, matching how upstream stores
/// `attributes: dict[str, Any]` and later renders each entry as an HTML
/// attribute. Non-string values are converted via Python `str()`.
fn kwargs_to_attrs(kwargs: Option<&Bound<'_, PyDict>>) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    if let Some(kwargs) = kwargs {
        for (k, v) in kwargs.iter() {
            let Ok(key) = k.extract::<String>() else {
                continue;
            };
            let value = v
                .str()
                .ok()
                .and_then(|s| s.extract::<String>().ok())
                .unwrap_or_default();
            attrs.insert(key, value);
        }
    }
    attrs
}

/// Minimal `app`-shaped facade over a [`SharedEvents`] handle.
///
/// Constructed by `SphinxApp::load_extension` for the duration of a
/// `setup(app)` call, and again — fresh — for every listener invocation
/// (so a connected callback's `app` argument is always a valid facade,
/// never a dangling reference into a `SphinxApp` that has since moved).
///
/// Marked `unsendable`: it is only ever used from the thread holding the
/// GIL for the duration of a single `setup(app)` call or listener
/// invocation, so it need not satisfy `Send + Sync` — which in turn lets
/// [`crate::app_events::AppEventManager`] stay a plain, `Rc`-friendly
/// native type instead of forcing every native listener closure to be
/// `Send`.
#[pyclass(
    unsendable,
    skip_from_py_object,
    name = "_AppFacade",
    module = "sphinxdocrs"
)]
#[derive(Clone)]
pub struct PyAppFacade {
    events: SharedEvents,
    config: SharedConfig,
    builder_name: String,
    outdir: std::path::PathBuf,
    env: SharedEnv,
    env_attributes: SharedEnvAttributes,
    python_listeners: SharedPythonEventListeners,
    assets: SharedAssets,
    registry: SharedRegistry,
}

impl PyAppFacade {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        events: SharedEvents,
        config: SharedConfig,
        builder_name: String,
        outdir: std::path::PathBuf,
        env: SharedEnv,
        env_attributes: SharedEnvAttributes,
        python_listeners: SharedPythonEventListeners,
        assets: SharedAssets,
        registry: SharedRegistry,
    ) -> Self {
        Self {
            events,
            config,
            builder_name,
            outdir,
            env,
            env_attributes,
            python_listeners,
            assets,
            registry,
        }
    }
}

#[pyclass(
    unsendable,
    skip_from_py_object,
    name = "_BuilderFacade",
    module = "sphinxdocrs"
)]
#[derive(Clone)]
pub struct PyBuilderFacade {
    name: String,
}

impl PyBuilderFacade {
    pub(crate) fn new(name: String) -> Self {
        Self { name }
    }

    fn target_uri(&self, docname: &str) -> String {
        match self.name.as_str() {
            "dirhtml" => format!("{}/", docname.trim_end_matches('/')),
            "latex" => format!("{docname}.tex"),
            "man" => format!("{docname}.1"),
            "singlehtml" => format!("#document-{docname}"),
            "text" => format!("{docname}.txt"),
            _ => format!("{docname}.html"),
        }
    }
}

#[pymethods]
impl PyBuilderFacade {
    #[getter]
    fn name(&self) -> String {
        self.name.clone()
    }

    #[getter]
    fn format(&self) -> String {
        if matches!(self.name.as_str(), "html" | "dirhtml" | "singlehtml") {
            "html".into()
        } else {
            self.name.clone()
        }
    }

    fn get_target_uri(&self, docname: &str) -> String {
        self.target_uri(docname)
    }

    #[pyo3(signature = (fromdocname, todocname, _typ=None))]
    fn get_relative_uri(
        &self,
        py: Python<'_>,
        fromdocname: &str,
        todocname: &str,
        _typ: Option<&str>,
    ) -> PyResult<String> {
        let target = self.target_uri(todocname);
        if self.name == "singlehtml" {
            return Ok(target);
        }
        let source = self.target_uri(fromdocname);
        let posixpath = py.import("posixpath")?;
        let source_dir = posixpath.call_method1("dirname", (source,))?;
        let relative = posixpath
            .call_method1("relpath", (target, source_dir))?
            .extract::<String>()?;
        if self.name == "dirhtml" {
            Ok(format!("{}/", relative.trim_end_matches('/')))
        } else {
            Ok(relative)
        }
    }
}

#[pymethods]
impl PyAppFacade {
    /// Mirrors `Sphinx.connect(event, callback, priority=500)`: wraps
    /// `callback` as a native listener that, when the native pipeline
    /// emits `event`, re-enters Python and calls
    /// `callback(app_facade, *event_args)`.
    #[pyo3(signature = (event, callback, priority=500))]
    fn connect(
        &self,
        py: Python<'_>,
        event: &str,
        callback: Py<PyAny>,
        priority: i64,
    ) -> PyResult<usize> {
        let callback_for_event = callback.clone_ref(py);
        let callback_for_firstresult = callback.clone_ref(py);
        let events_for_call = self.events.clone();
        let config_for_call = self.config.clone();
        let builder_name_for_call = self.builder_name.clone();
        let outdir_for_call = self.outdir.clone();
        let env_for_call = self.env.clone();
        let env_attributes_for_call = self.env_attributes.clone();
        let python_listeners_for_call = self.python_listeners.clone();
        let assets_for_call = self.assets.clone();
        let registry_for_call = self.registry.clone();
        let mut mgr = self.events.borrow_mut();
        let id = mgr.connect(event.to_string(), priority, move |args: &[EventArg]| {
            let events_for_call = events_for_call.clone();
            let config_for_call = config_for_call.clone();
            let builder_name_for_call = builder_name_for_call.clone();
            let outdir_for_call = outdir_for_call.clone();
            let env_for_call = env_for_call.clone();
            let env_attributes_for_call = env_attributes_for_call.clone();
            let python_listeners_for_call = python_listeners_for_call.clone();
            let assets_for_call = assets_for_call.clone();
            let registry_for_call = registry_for_call.clone();
            Python::attach(|py| -> Result<(), EventError> {
                let result = (|| -> PyResult<()> {
                    let facade = Py::new(
                        py,
                        PyAppFacade::new(
                            events_for_call,
                            config_for_call,
                            builder_name_for_call,
                            outdir_for_call,
                            env_for_call,
                            env_attributes_for_call,
                            python_listeners_for_call,
                            assets_for_call,
                            registry_for_call,
                        ),
                    )?;
                    let mut call_args: Vec<Py<PyAny>> = Vec::with_capacity(args.len() + 1);
                    let mut page_contexts = Vec::new();
                    call_args.push(facade.into_any());
                    for a in args {
                        let converted = event_arg_to_py(py, a)?;
                        if let EventArg::HtmlPageContext { context, .. } = a {
                            page_contexts.push((context.clone(), converted[2].clone_ref(py)));
                        }
                        call_args.extend(converted);
                    }
                    let tuple = PyTuple::new(py, &call_args)?;
                    callback_for_event.bind(py).call1(tuple)?;
                    for (native_context, python_context) in page_contexts {
                        sync_html_context_from_py(py, &native_context, python_context.bind(py))?;
                    }
                    Ok(())
                })();
                result.map_err(|error| {
                    let message = error.to_string();
                    let clear_traceback = error.value(py).setattr("__traceback__", py.None());
                    match clear_traceback {
                        Ok(()) => EventError(message),
                        Err(clear_error) => EventError(format!(
                            "{message}; failed to clear Python traceback: {clear_error}"
                        )),
                    }
                })
            })
        });
        self.python_listeners
            .borrow_mut()
            .entry(event.to_string())
            .or_default()
            .push((id, priority, callback_for_firstresult));
        Ok(id)
    }

    /// Exposes the event API through `app.events` for extension code.
    #[getter]
    fn events(&self, py: Python<'_>) -> PyResult<Py<PyAppFacade>> {
        Py::new(py, self.clone())
    }

    #[pyo3(signature = (name, *args, allowed_exceptions=None))]
    fn emit_firstresult<'py>(
        &self,
        py: Python<'py>,
        name: &str,
        args: &Bound<'py, PyTuple>,
        allowed_exceptions: Option<Bound<'py, PyTuple>>,
    ) -> PyResult<Option<Py<PyAny>>> {
        let _ = allowed_exceptions;
        let mut listeners: Vec<(i64, Py<PyAny>)> = self
            .python_listeners
            .borrow()
            .get(name)
            .into_iter()
            .flatten()
            .map(|(_, priority, callback)| (*priority, callback.clone_ref(py)))
            .collect();
        listeners.sort_by_key(|(priority, _)| *priority);

        for (_, callback) in listeners {
            let mut call_args = Vec::with_capacity(args.len() + 1);
            call_args.push(Py::new(py, self.clone())?.into_any());
            call_args.extend(args.iter().map(|arg| arg.unbind()));
            let result = callback.bind(py).call1(PyTuple::new(py, &call_args)?)?;
            if !result.is_none() {
                return Ok(Some(result.unbind()));
            }
        }
        Ok(None)
    }

    /// Mirrors `Sphinx.disconnect(listener_id)`.
    fn disconnect(&self, listener_id: usize) -> PyResult<()> {
        self.events.borrow_mut().disconnect(listener_id);
        for listeners in self.python_listeners.borrow_mut().values_mut() {
            listeners.retain(|(id, _, _)| *id != listener_id);
        }
        Ok(())
    }

    /// Mirrors `Sphinx.add_event(name)`.
    fn add_event(&self, name: &str) -> PyResult<()> {
        self.events.borrow_mut().add(name.to_string());
        Ok(())
    }

    /// Mirrors `Sphinx.config` — a live [`PyConfigFacade`] over this app's
    /// [`SharedConfig`]. A fresh facade wrapper is returned on every access
    /// (cheap: it just clones the `Rc`), but all wrappers share the same
    /// underlying store, so a value written through one `app.config.x = y`
    /// call is visible to every later `app.config.x` read, from this
    /// `setup()` call or any later listener invocation.
    #[getter]
    fn config(&self, py: Python<'_>) -> PyResult<Py<PyConfigFacade>> {
        Py::new(py, PyConfigFacade::new(self.config.clone()))
    }

    /// Exposes the selected builder name as `app.builder.name`.
    #[getter]
    fn builder(&self, py: Python<'_>) -> PyResult<Py<PyBuilderFacade>> {
        Py::new(
            py,
            PyBuilderFacade {
                name: self.builder_name.clone(),
            },
        )
    }

    /// Mirrors `Sphinx.env` with a shared view over the native build environment.
    #[getter]
    fn env(&self, py: Python<'_>) -> PyResult<Py<PyEnvironmentFacade>> {
        Py::new(
            py,
            PyEnvironmentFacade::new(
                self.env.clone(),
                self.config.clone(),
                self.env_attributes.clone(),
            ),
        )
    }

    #[getter]
    fn srcdir(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        path_to_py(py, &self.env.borrow().srcdir)
    }

    #[getter]
    fn outdir(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        path_to_py(py, &self.outdir)
    }

    #[getter]
    fn doctreedir(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        path_to_py(py, &self.env.borrow().doctreedir)
    }

    /// Mirrors `Sphinx.add_config_value(name, default, rebuild, types=())`:
    /// registers `name` in `app.config`'s store with `default` **only if
    /// it isn't already present** (a prior `conf.py` value, command-line
    /// override, or an earlier `add_config_value` call for the same name
    /// always wins) — matching upstream's "first registration establishes
    /// the default, `conf.py`/overrides always take precedence" behavior,
    /// minus the `ExtensionError` upstream raises for a genuine duplicate
    /// registration (kept permissive since re-running `setup()` idempotently
    /// is more useful for this bridge than replicating that failure mode).
    #[pyo3(signature = (name, default, rebuild=None, types=None))]
    fn add_config_value(
        &self,
        name: String,
        default: Py<PyAny>,
        rebuild: Option<Py<PyAny>>,
        types: Option<Py<PyAny>>,
    ) {
        let _ = (rebuild, types);
        self.config.borrow_mut().entry(name).or_insert(default);
    }

    /// Register and make a Python directive executable in native rST parses.
    #[pyo3(signature = (name, directive_cls, override_=false))]
    fn add_directive(
        &self,
        py: Python<'_>,
        name: String,
        directive_cls: Py<PyAny>,
        override_: bool,
    ) -> PyResult<()> {
        if self.registry.borrow().has_directive(&name) && !override_ {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                "directive {name:?} is already registered"
            )));
        }
        let class_name = python_class_name(directive_cls.bind(py))?;
        self.registry
            .borrow_mut()
            .add_directive(name.clone(), class_name);
        docutilsrs::plugins::register_python_directive(&name, directive_cls);
        Ok(())
    }

    /// Register and make a Python interpreted-text role executable.
    #[pyo3(signature = (name, role_fn, override_=false))]
    fn add_role(
        &self,
        py: Python<'_>,
        name: String,
        role_fn: Py<PyAny>,
        override_: bool,
    ) -> PyResult<()> {
        if self.registry.borrow().has_role(&name) && !override_ {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                "role {name:?} is already registered"
            )));
        }
        let class_name = python_class_name(role_fn.bind(py))?;
        self.registry.borrow_mut().add_role(name.clone(), class_name);
        docutilsrs::plugins::register_python_role(&name, role_fn);
        self.env.borrow_mut().registered_roles.insert(name);
        Ok(())
    }

    /// Register a generic role using a docutils node class.
    #[pyo3(signature = (name, nodeclass, override_=false))]
    fn add_generic_role(
        &self,
        py: Python<'_>,
        name: String,
        nodeclass: Py<PyAny>,
        override_: bool,
    ) -> PyResult<()> {
        if self.registry.borrow().has_role(&name) && !override_ {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                "role {name:?} is already registered"
            )));
        }
        let class_name = python_class_name(nodeclass.bind(py))?;
        let globals = PyDict::new(py);
        globals.set_item("nodeclass", nodeclass.bind(py))?;
        let role_fn = py
            .eval(
                c"lambda text: nodeclass(text, text)",
                Some(&globals),
                Some(&globals),
            )?
            .unbind();
        self.registry.borrow_mut().add_role(name.clone(), class_name);
        docutilsrs::plugins::register_python_role(&name, role_fn);
        self.env.borrow_mut().registered_roles.insert(name);
        Ok(())
    }

    /// Register a Python domain and its parser-visible directives and roles.
    #[pyo3(signature = (domain_cls, override_=false))]
    fn add_domain(
        &self,
        py: Python<'_>,
        domain_cls: Py<PyAny>,
        override_: bool,
    ) -> PyResult<()> {
        let domain = domain_cls.bind(py);
        let name = domain.getattr("name")?.extract::<String>()?;
        if self.registry.borrow().has_domain(&name) && !override_ {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                "domain {name:?} is already registered"
            )));
        }
        let class_name = python_class_name(domain)?;
        let directives = domain
            .getattr("directives")
            .ok()
            .and_then(|value| value.cast::<PyDict>().ok().cloned())
            .map(|directives| {
                directives
                    .iter()
                    .map(|(directive_name, directive_class)| {
                        let directive_name = directive_name.extract::<String>()?;
                        let qualified_name = format!("{name}:{directive_name}");
                        Ok((
                            qualified_name,
                            python_class_name(&directive_class)?,
                            directive_class.clone().unbind(),
                        ))
                    })
                    .collect::<PyResult<Vec<_>>>()
            })
            .transpose()?
            .unwrap_or_default();
        let roles = domain
            .getattr("roles")
            .ok()
            .and_then(|value| value.cast::<PyDict>().ok().cloned())
            .map(|roles| {
                roles
                    .iter()
                    .map(|(role_name, role_fn)| {
                        let role_name = role_name.extract::<String>()?;
                        let qualified_name = format!("{name}:{role_name}");
                        Ok((
                            qualified_name,
                            python_class_name(&role_fn)?,
                            role_fn.clone().unbind(),
                        ))
                    })
                    .collect::<PyResult<Vec<_>>>()
            })
            .transpose()?
            .unwrap_or_default();
        {
            let registry = self.registry.borrow();
            if !override_
                && let Some((qualified_name, ..)) = directives
                    .iter()
                    .find(|(qualified_name, ..)| registry.has_directive(qualified_name))
            {
                return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                    "directive {qualified_name:?} is already registered"
                )));
            }
            if !override_
                && let Some((qualified_name, ..)) = roles
                    .iter()
                    .find(|(qualified_name, ..)| registry.has_role(qualified_name))
            {
                return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                    "role {qualified_name:?} is already registered"
                )));
            }
        }
        {
            let mut registry = self.registry.borrow_mut();
            registry.add_domain(name.clone(), class_name);
            for (qualified_name, class_name, _) in &directives {
                registry.add_directive(qualified_name.clone(), class_name.clone());
            }
            for (qualified_name, class_name, _) in &roles {
                registry.add_role(qualified_name.clone(), class_name.clone());
            }
        }
        for (qualified_name, _, directive_class) in &directives {
            docutilsrs::plugins::register_python_directive(
                qualified_name,
                directive_class.clone_ref(py),
            );
        }
        for (qualified_name, _, role_fn) in &roles {
            docutilsrs::plugins::register_python_role(
                qualified_name,
                role_fn.clone_ref(py),
            );
            self.env
                .borrow_mut()
                .registered_roles
                .insert(qualified_name.clone());
        }
        let env_facade = Py::new(
            py,
            PyEnvironmentFacade::new(
                self.env.clone(),
                self.config.clone(),
                self.env_attributes.clone(),
            ),
        )?;
        let instance = domain.call1((env_facade,))?.unbind();
        let directive_names = directives
            .iter()
            .map(|(name, ..)| name.clone())
            .collect();
        let role_names = roles.iter().map(|(name, ..)| name.clone()).collect();
        let handle = crate::domains::DynamicDomainHandle::new(Box::new(
            crate::domains::python_adapter::PythonDomainAdapter::new(
                name.clone(),
                instance,
                self.config.clone(),
                self.env_attributes.clone(),
                self.builder_name.clone(),
                directive_names,
                role_names,
            ),
        ));
        if let Some(data) = self.env.borrow().custom_domain_data.get(&name).cloned() {
            handle.restore_json(&data);
        }
        self.env.borrow_mut().custom_domains.insert(name, handle);
        Ok(())
    }

    /// Register a generic standard-domain object directive and role.
    #[pyo3(signature = (*args, **kwargs))]
    fn add_object_type(
        &self,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        if args.len() < 2 {
            return Err(pyo3::exceptions::PyTypeError::new_err(
                "add_object_type requires directivename and rolename",
            ));
        }
        let directivename = args.get_item(0)?.extract::<String>()?;
        let rolename = args.get_item(1)?.extract::<String>()?;
        let override_ = kwargs
            .as_ref()
            .map(|kwargs| kwargs.get_item("override"))
            .transpose()?
            .flatten()
            .map(|value| value.extract::<bool>())
            .transpose()?
            .unwrap_or(false);
        {
            let registry = self.registry.borrow();
            if !override_
                && (registry.has_object_type(&directivename)
                    || registry.has_directive(&directivename)
                    || registry.has_role(&rolename))
            {
                return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                    "standard object type {directivename:?} or role {rolename:?} is already registered"
                )));
            }
        }
        {
            let mut registry = self.registry.borrow_mut();
            registry.add_object_type(directivename.clone(), rolename.clone());
            registry.add_directive(
                directivename.clone(),
                format!("sphinxdocrs::generic_object::{directivename}"),
            );
            registry.add_role(
                rolename.clone(),
                format!("sphinxdocrs::generic_role::{rolename}"),
            );
        }
        self.env
            .borrow_mut()
            .std_domain
            .note_object_type(directivename.clone(), rolename.clone());
        self.env.borrow_mut().registered_roles.insert(rolename.clone());

        let directive_type = directivename.clone();
        docutilsrs::plugins::register_native_directive(
            &directivename,
            move |arguments, _content, _options, _base_dir, _include_depth| {
                let signature = arguments.trim().to_owned();
                let fragment = signature
                    .chars()
                    .map(|character| {
                        if character.is_ascii_alphanumeric() {
                            character.to_ascii_lowercase()
                        } else {
                            '-'
                        }
                    })
                    .collect::<String>()
                    .trim_matches('-')
                    .to_owned();
                Some(vec![docutilsrs::parser::Block::ObjectDescription {
                    classes: format!("std-object-{directive_type}"),
                    ids: format!("{directive_type}-{}", if fragment.is_empty() { "object" } else { &fragment }),
                    no_contents_entry: false,
                    sig_text: signature,
                    aliases: Vec::new(),
                    children: Vec::new(),
                }])
            },
        );
        let xref_type = directivename;
        docutilsrs::plugins::register_native_role(&rolename, move |_role, content, _options| {
            Some(docutilsrs::NodeKind::PendingXref {
                reftype: xref_type.clone(),
                reftarget: content.to_owned(),
                refdoc: String::new(),
                refdomain: "std".into(),
                refprogram: None,
                refexplicit: false,
                warn_missing: true,
            })
        });
        Ok(())
    }

    /// Register a source suffix and parser mapping.
    #[pyo3(signature = (suffix, filetype, override_=false))]
    fn add_source_suffix(
        &self,
        suffix: String,
        filetype: String,
        override_: bool,
    ) -> PyResult<()> {
        self.registry
            .borrow_mut()
            .add_source_suffix(suffix, filetype, override_)
            .map_err(|error| pyo3::exceptions::PyRuntimeError::new_err(error.to_string()))
    }

    /// Register a Python source parser for its declared `supported` file types.
    #[pyo3(signature = (parser_cls, override_=false))]
    fn add_source_parser(
        &self,
        py: Python<'_>,
        parser_cls: Py<PyAny>,
        override_: bool,
    ) -> PyResult<()> {
        let parser_class = parser_cls.bind(py);
        let filetypes = parser_class.getattr("supported")?.extract::<Vec<String>>()?;
        if filetypes.is_empty() {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "source parser must declare at least one supported file type",
            ));
        }
        let class_name = python_class_name(parser_class)?;
        {
            let registry = self.registry.borrow();
            if !override_
                && let Some(filetype) = filetypes
                    .iter()
                    .find(|filetype| registry.source_parsers.contains_key(*filetype))
            {
                return Err(pyo3::exceptions::PyRuntimeError::new_err(format!(
                    "source_parser for {filetype:?} is already registered"
                )));
            }
        }
        for filetype in &filetypes {
            docutilsrs::plugins::register_python_source_parser(
                filetype,
                parser_cls.clone_ref(py),
            )
            .map_err(pyo3::exceptions::PyRuntimeError::new_err)?;
        }
        self.registry
            .borrow_mut()
            .add_source_parser(class_name, &filetypes, override_)
            .map_err(|error| pyo3::exceptions::PyRuntimeError::new_err(error.to_string()))
    }

    /// Register an HTML theme on the application-shared component registry.
    fn add_html_theme(&self, name: String, theme_path: String) {
        self.registry
            .borrow_mut()
            .add_html_theme(name, std::path::PathBuf::from(theme_path));
    }

    /// No-op stub — see module docs.
    #[pyo3(signature = (*_args, **_kwargs))]
    fn add_builder(
        &self,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<Bound<'_, pyo3::types::PyDict>>,
    ) {
    }

    /// No-op stub — see module docs.
    #[pyo3(signature = (*_args, **_kwargs))]
    fn add_node(
        &self,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<Bound<'_, pyo3::types::PyDict>>,
    ) {
    }

    /// No-op stub — see module docs.
    #[pyo3(signature = (*_args, **_kwargs))]
    fn add_post_transform(
        &self,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<Bound<'_, pyo3::types::PyDict>>,
    ) {
    }

    /// Mirrors `Sphinx.add_css_file(filename, priority=500, **kwargs)`:
    /// registers a stylesheet to be linked on every page. Recorded in
    /// `self.assets` (shared with `SphinxApp`); `SphinxApp::build` copies
    /// the accumulated entries into `BuildEnvironment::added_css_files`
    /// just before dispatching to a builder, and the HTML-family builders'
    /// theme renderer merges them into the `css_files` template list
    /// alongside whatever it discovers under `_static/` (see
    /// `crate::theme_render`'s module doc for the exact merge point).
    /// **Accepted deviation:** only the *reference* (filename + attributes)
    /// is tracked — actually copying a non-`html_static_path` asset file
    /// into `_static/` (e.g. one bundled inside an extension's own package)
    /// is not implemented, so a registered file only renders without a
    /// broken link when it already lands in `_static/` through some other
    /// path (`html_static_path`, the active theme's own static files, ...).
    #[pyo3(signature = (filename, priority=500, **kwargs))]
    fn add_css_file(&self, filename: String, priority: i64, kwargs: Option<Bound<'_, PyDict>>) {
        let mut attributes = kwargs_to_attrs(kwargs.as_ref());
        attributes.insert("priority".to_string(), priority.to_string());
        self.assets.borrow_mut().css_files.push(CssFile {
            filename,
            attributes,
        });
    }

    /// Mirrors `Sphinx.add_js_file(filename, priority=500,
    /// loading_method=None, **kwargs)`. See [`Self::add_css_file`] for the
    /// storage/merge path and its accepted deviation.
    ///
    /// `filename=None` (an inline `<script>` body passed via
    /// `kwargs['body']`) is accepted, matching upstream's signature, but
    /// not stored — this port has no per-page inline-script slot to place
    /// it in yet.
    #[pyo3(signature = (filename=None, priority=500, loading_method=None, **kwargs))]
    fn add_js_file(
        &self,
        filename: Option<String>,
        priority: i64,
        loading_method: Option<String>,
        kwargs: Option<Bound<'_, PyDict>>,
    ) {
        let Some(filename) = filename else {
            return;
        };
        let mut attributes = kwargs_to_attrs(kwargs.as_ref());
        attributes.insert("priority".to_string(), priority.to_string());
        if let Some(loading_method) = loading_method {
            attributes.insert("loading_method".to_string(), loading_method);
        }
        self.assets.borrow_mut().js_files.push(JsFile {
            filename: Some(filename),
            attributes,
        });
    }

    /// No-op stub — see module docs.
    #[pyo3(signature = (*_args, **_kwargs))]
    fn add_autodocumenter(
        &self,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<Bound<'_, pyo3::types::PyDict>>,
    ) {
    }

    /// No-op stub — see module docs. Mirrors `Sphinx.setup_extension`, but
    /// (per the **accepted deviation** noted on
    /// [`SphinxApp::load_extension`](crate::application::SphinxApp::load_extension))
    /// does not recursively load the named extension here: callers are
    /// expected to list dependencies in `conf.py`'s `extensions` in
    /// load order already, so this only prevents `AttributeError` for
    /// `setup()` functions that re-assert a dependency that's already
    /// been loaded.
    #[pyo3(signature = (*_args, **_kwargs))]
    fn setup_extension(
        &self,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<Bound<'_, pyo3::types::PyDict>>,
    ) {
    }

    /// Mirrors `Sphinx.require_sphinx(version)` — accepted as a no-op
    /// since this port has no upstream Sphinx version to compare against.
    fn require_sphinx(&self, _version_info: &Bound<'_, PyAny>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_events::EventArg;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    fn test_environment() -> crate::environment::SharedEnv {
        let srcdir = std::path::PathBuf::from("/tmp");
        let doctreedir = std::path::PathBuf::from("/tmp/doctrees");
        let config = crate::config::SphinxConfig::new_defaults();
        let project = crate::environment::EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        Rc::new(RefCell::new(crate::environment::BuildEnvironment::new(
            config, project, srcdir, doctreedir,
        )))
    }

    #[test]
    fn python_class_name_uses_instance_type() {
        Python::attach(|py| {
            let globals = PyDict::new(py);
            globals.set_item("__name__", "test_roles").unwrap();
            py.run(c"class AutoLink: pass\nrole = AutoLink()", Some(&globals), Some(&globals))
                .unwrap();
            let role = globals.get_item("role").unwrap().unwrap();
            assert_eq!(python_class_name(&role).unwrap(), "test_roles.AutoLink");
        });
    }

    #[test]
    fn builder_facade_maps_targets_and_relative_uris() {
        let cases = [
            ("html", "guide/page.html", "html"),
            ("dirhtml", "guide/page/", "html"),
            ("singlehtml", "#document-guide/page", "html"),
            ("latex", "guide/page.tex", "latex"),
            ("man", "guide/page.1", "man"),
            ("text", "guide/page.txt", "text"),
            ("custom", "guide/page.html", "custom"),
        ];
        for (name, target, format) in cases {
            let builder = PyBuilderFacade::new(name.into());
            assert_eq!(builder.target_uri("guide/page"), target);
            Python::attach(|py| {
                let builder = Py::new(py, builder.clone()).unwrap();
                assert_eq!(
                    builder
                        .bind(py)
                        .getattr("format")
                        .unwrap()
                        .extract::<String>()
                        .unwrap(),
                    format
                );
                let relative = builder
                    .bind(py)
                    .call_method1("get_relative_uri", ("guide/start", "guide/page"))
                    .unwrap()
                    .extract::<String>()
                    .unwrap();
                let expected_relative = match name {
                    "singlehtml" => target,
                    "dirhtml" => "../page/",
                    _ => target.strip_prefix("guide/").unwrap(),
                };
                assert_eq!(relative, expected_relative);
            });
        }
    }

    #[test]
    fn event_payloads_convert_to_python_arguments() {
        Python::attach(|py| {
            let tree = docutilsrs::parse_rst_with_source("Title\n=====\n", "index.rst");
            let doctree_args = event_arg_to_py(py, &EventArg::Doctree(tree.clone())).unwrap();
            assert_eq!(doctree_args.len(), 1);
            assert!(
                doctree_args[0]
                    .bind(py)
                    .is_instance_of::<docutilsrs::python::PyDoctree>()
            );

            let context = Rc::new(RefCell::new(BTreeMap::from([
                ("title".to_string(), serde_json::json!("Welcome")),
                ("count".to_string(), serde_json::json!(3)),
                ("big".to_string(), serde_json::json!(u64::MAX)),
                ("ratio".to_string(), serde_json::json!(1.5)),
                ("flag".to_string(), serde_json::json!(true)),
                ("empty".to_string(), serde_json::Value::Null),
                ("items".to_string(), serde_json::json!([1, "two"])),
                ("nested".to_string(), serde_json::json!({"k": "v"})),
            ])));
            let page_args = event_arg_to_py(
                py,
                &EventArg::HtmlPageContext {
                    pagename: "index".into(),
                    templatename: "page.html".into(),
                    context,
                    doctree: Some(tree),
                },
            )
            .unwrap();
            assert_eq!(page_args.len(), 4);
            assert_eq!(page_args[0].bind(py).extract::<String>().unwrap(), "index");
            assert_eq!(
                page_args[1].bind(py).extract::<String>().unwrap(),
                "page.html"
            );
            let context = page_args[2].bind(py).cast::<PyDict>().unwrap();
            assert_eq!(
                context
                    .get_item("title")
                    .unwrap()
                    .unwrap()
                    .extract::<String>()
                    .unwrap(),
                "Welcome"
            );
            assert_eq!(
                context
                    .get_item("count")
                    .unwrap()
                    .unwrap()
                    .extract::<i64>()
                    .unwrap(),
                3
            );
            assert_eq!(
                context
                    .get_item("big")
                    .unwrap()
                    .unwrap()
                    .extract::<u64>()
                    .unwrap(),
                u64::MAX
            );
            assert_eq!(
                context
                    .get_item("ratio")
                    .unwrap()
                    .unwrap()
                    .extract::<f64>()
                    .unwrap(),
                1.5
            );
            assert!(
                page_args[3]
                    .bind(py)
                    .is_instance_of::<docutilsrs::python::PyDoctree>()
            );

            let none_doctree = event_arg_to_py(
                py,
                &EventArg::HtmlPageContext {
                    pagename: "index".into(),
                    templatename: "page.html".into(),
                    context: Rc::new(RefCell::new(BTreeMap::new())),
                    doctree: None,
                },
            )
            .unwrap();
            assert!(none_doctree[3].bind(py).is_none());
        });
    }

    #[test]
    fn html_page_context_mutations_round_trip_to_native_context() {
        Python::attach(|py| {
            let native_context = Rc::new(RefCell::new(BTreeMap::from([(
                "title".to_string(),
                serde_json::json!("original"),
            )])));
            let python_context = PyDict::new(py);
            python_context.set_item("title", "updated").unwrap();
            python_context.set_item("enabled", true).unwrap();

            sync_html_context_from_py(py, &native_context, &python_context.into_any()).unwrap();

            assert_eq!(native_context.borrow()["title"], "updated");
            assert_eq!(native_context.borrow()["enabled"], true);
        });
    }

    #[test]
    fn emit_firstresult_returns_first_non_none_listener_value() {
        let events = crate::app_events::AppEventManager::shared();
        let config = Rc::new(RefCell::new(HashMap::<String, Py<PyAny>>::new()));
        Python::attach(|py| {
            let facade = Py::new(
                py,
                PyAppFacade::new(
                    events.clone(),
                    config.clone(),
                    "html".to_string(),
                    std::path::PathBuf::from("."),
                    test_environment(),
                    Rc::new(RefCell::new(HashMap::new())),
                    Rc::new(RefCell::new(HashMap::new())),
                    Rc::new(RefCell::new(AssetAccumulator::default())),
                    Rc::new(RefCell::new(crate::registry::SphinxComponentRegistry::new())),
                ),
            )
            .unwrap();
            facade
                .bind(py)
                .call_method1("add_event", ("autodoc-skip-member",))
                .unwrap();

            let globals = PyDict::new(py);
            py.run(
                c"calls = []\ndef first(app, value):\n    calls.append('first')\n    return None\ndef second(app, value):\n    calls.append('second')\n    return value + ':second'\ndef third(app, value):\n    calls.append('third')\n    return value + ':third'",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            for (name, priority) in [("first", 100), ("second", 200), ("third", 300)] {
                let callback = globals.get_item(name).unwrap().unwrap();
                facade
                    .bind(py)
                    .call_method1("connect", ("autodoc-skip-member", callback, priority))
                    .unwrap();
            }

            let event_manager = facade.bind(py).getattr("events").unwrap();
            let result = event_manager
                .call_method1("emit_firstresult", ("autodoc-skip-member", "member"))
                .unwrap();
            assert_eq!(result.extract::<String>().unwrap(), "member:second");
            let calls: Vec<String> = globals
                .get_item("calls")
                .unwrap()
                .unwrap()
                .extract()
                .unwrap();
            assert_eq!(calls, ["first", "second"]);
        });
    }

    #[test]
    fn python_listener_errors_propagate_to_native_event_emitter() {
        let events = crate::app_events::AppEventManager::shared();
        let config = Rc::new(RefCell::new(HashMap::<String, Py<PyAny>>::new()));
        Python::attach(|py| {
            let facade = PyAppFacade::new(
                events.clone(),
                config.clone(),
                "html".to_string(),
                std::path::PathBuf::from("."),
                test_environment(),
                Rc::new(RefCell::new(HashMap::new())),
                Rc::new(RefCell::new(HashMap::new())),
                Rc::new(RefCell::new(AssetAccumulator::default())),
                Rc::new(RefCell::new(crate::registry::SphinxComponentRegistry::new())),
            );
            let facade = Py::new(py, facade).unwrap();
            let globals = PyDict::new(py);
            py.run(
                c"def callback(app, config):\n    raise RuntimeError('callback failed')",
                None,
                Some(&globals),
            )
            .unwrap();
            let callback = globals.get_item("callback").unwrap().unwrap();
            facade
                .bind(py)
                .call_method1("connect", ("config-inited", callback))
                .unwrap();
        });

        let error = events
            .borrow_mut()
            .emit("config-inited", &[EventArg::Config(config)])
            .unwrap_err();
        assert!(error.to_string().contains("callback failed"));
    }

    #[test]
    fn facade_covers_env_doc2path_html_context_assets_and_registrations() {
        let events = crate::app_events::AppEventManager::shared();
        let config = Rc::new(RefCell::new(HashMap::<String, Py<PyAny>>::new()));
        let env = test_environment();
        env.borrow_mut().custom_domain_data.insert(
            "covdom".into(),
            serde_json::json!({"saved": "restored"}),
        );
        let assets = Rc::new(RefCell::new(AssetAccumulator::default()));
        let registry = Rc::new(RefCell::new(crate::registry::SphinxComponentRegistry::new()));
        let native_context = Rc::new(RefCell::new(BTreeMap::from([(
            "title".to_string(),
            serde_json::json!("Initial"),
        )])));

        Python::attach(|py| {
            let facade = Py::new(
                py,
                PyAppFacade::new(
                    events.clone(),
                    config.clone(),
                    "html".to_string(),
                    std::path::PathBuf::from("."),
                    env.clone(),
                    Rc::new(RefCell::new(HashMap::new())),
                    Rc::new(RefCell::new(HashMap::new())),
                    assets.clone(),
                    registry.clone(),
                ),
            )
            .unwrap();
            let f = facade.bind(py);

            // Environment doc2path with base=True (default) and base=False, plus domaindata caching
            let env_facade = f.getattr("env").unwrap();
            let _ = env_facade.getattr("domaindata").unwrap();
            let _ = env_facade.getattr("domaindata").unwrap();
            let full_path = env_facade
                .call_method1("doc2path", ("guide/intro",))
                .unwrap()
                .str()
                .unwrap()
                .extract::<String>()
                .unwrap();
            assert_eq!(full_path, "/tmp/guide/intro.rst");
            let rel_path = env_facade
                .call_method1("doc2path", ("guide/intro", false))
                .unwrap()
                .str()
                .unwrap()
                .extract::<String>()
                .unwrap();
            assert_eq!(rel_path, "guide/intro.rst");

            // add_css_file with non-string key in kwargs, and add_js_file with None and loading_method
            let css_kwargs = PyDict::new(py);
            css_kwargs.set_item(123_i64, "ignored").unwrap();
            css_kwargs.set_item("media", "screen").unwrap();
            f.call_method("add_css_file", ("custom.css",), Some(&css_kwargs))
                .unwrap();
            f.call_method1("add_js_file", (py.None(),)).unwrap();
            f.call_method1("add_js_file", ("plain.js",)).unwrap();
            f.call_method1("add_js_file", ("custom.js", 400_i64, "defer"))
                .unwrap();
            assert_eq!(assets.borrow().css_files.len(), 1);
            assert!(!assets.borrow().css_files[0].attributes.contains_key("123"));
            assert_eq!(assets.borrow().js_files.len(), 2);
            assert_eq!(
                assets.borrow().js_files[1]
                    .attributes
                    .get("loading_method")
                    .map(String::as_str),
                Some("defer")
            );

            // HtmlPageContext callback syncs mutations back to native context
            let globals = PyDict::new(py);
            globals.set_item("__name__", "cov_test_mod").unwrap();
            py.run(
                c"
class CovDirective:
    pass
def cov_role(name, rawtext, text, lineno, inliner, options={}, content=[]):
    return [], []
class CovNode:
    def __init__(self, raw, text):
        pass
class CovParserEmpty:
    supported = []
class CovParserOne:
    supported = ['covfmt']
class CovParserTwo:
    supported = ['covfmt']
class CovDomain:
    name = 'covdom'
    directives = {'cmd': CovDirective}
    roles = {'cmdref': cov_role}
    def __init__(self, env):
        self.env = env
        self.data = {}
def on_html_context(app, pagename, templatename, context, doctree):
    context['from_py'] = 42
",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let on_ctx = globals.get_item("on_html_context").unwrap().unwrap();
            f.call_method1("connect", ("html-page-context", on_ctx))
                .unwrap();

            // add_directive duplicate + override
            let cov_dir = globals.get_item("CovDirective").unwrap().unwrap();
            f.call_method1("add_directive", ("cov_fac_dir", &cov_dir))
                .unwrap();
            assert!(f.call_method1("add_directive", ("cov_fac_dir", &cov_dir)).is_err());
            f.call_method1("add_directive", ("cov_fac_dir", &cov_dir, true))
                .unwrap();

            // add_role duplicate + override
            let cov_role = globals.get_item("cov_role").unwrap().unwrap();
            f.call_method1("add_role", ("cov_fac_role", &cov_role))
                .unwrap();
            assert!(f.call_method1("add_role", ("cov_fac_role", &cov_role)).is_err());
            f.call_method1("add_role", ("cov_fac_role", &cov_role, true))
                .unwrap();

            // add_generic_role duplicate + override
            let cov_node = globals.get_item("CovNode").unwrap().unwrap();
            f.call_method1("add_generic_role", ("cov_fac_grole", &cov_node))
                .unwrap();
            assert!(
                f.call_method1("add_generic_role", ("cov_fac_grole", &cov_node))
                    .is_err()
            );
            f.call_method1("add_generic_role", ("cov_fac_grole", &cov_node, true))
                .unwrap();

            // add_domain: directive conflict, role conflict, normal + restore_json, duplicate, override
            let cov_dom = globals.get_item("CovDomain").unwrap().unwrap();
            f.call_method1("add_directive", ("covdom:cmd", &cov_dir))
                .unwrap();
            assert!(f.call_method1("add_domain", (&cov_dom,)).is_err());
            f.call_method1("add_domain", (&cov_dom, true)).unwrap();

            // Conflict via role on a new domain
            py.run(
                c"
class CovDomainRoleConflict:
    name = 'covdom2'
    directives = {}
    roles = {'r': cov_role}
    def __init__(self, env):
        self.data = {}
",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let cov_dom2 = globals
                .get_item("CovDomainRoleConflict")
                .unwrap()
                .unwrap();
            f.call_method1("add_role", ("covdom2:r", &cov_role)).unwrap();
            assert!(f.call_method1("add_domain", (&cov_dom2,)).is_err());
            // Duplicate domain error when already registered
            assert!(f.call_method1("add_domain", (&cov_dom,)).is_err());

            // Clean domain registration without override or prior custom_domain_data
            py.run(
                c"
class CovDomainClean:
    name = 'covdom_clean'
    directives = {'d': CovDirective}
    roles = {'r': cov_role}
    def __init__(self, env):
        self.data = {}
",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let cov_dom_clean = globals.get_item("CovDomainClean").unwrap().unwrap();
            f.call_method1("add_domain", (&cov_dom_clean,)).unwrap();
            f.call_method1("add_domain", (&cov_dom_clean, true))
                .unwrap();

            // add_object_type: < 2 args, normal, duplicate object/directive/role, override, and invoke
            assert!(f.call_method1("add_object_type", ("onlyone",)).is_err());
            f.call_method1("add_object_type", ("covobj", "covobjref"))
                .unwrap();
            assert!(
                f.call_method1("add_object_type", ("covobj", "covobjref_other"))
                    .is_err()
            );
            f.call_method1("add_directive", ("covobj_dir_dup", &cov_dir))
                .unwrap();
            assert!(
                f.call_method1("add_object_type", ("covobj_dir_dup", "covobjref2"))
                    .is_err()
            );
            f.call_method1("add_role", ("covobj_role_dup", &cov_role))
                .unwrap();
            assert!(
                f.call_method1("add_object_type", ("covobj_new", "covobj_role_dup"))
                    .is_err()
            );
            let obj_kwargs = PyDict::new(py);
            obj_kwargs.set_item("override", true).unwrap();
            f.call_method(
                "add_object_type",
                ("covobj", "covobjref"),
                Some(&obj_kwargs),
            )
            .unwrap();

            // Invoke the registered native directive for covobj with punctuation and empty sig
            let opts = docutilsrs::ParserOptions::default();
            let blocks = docutilsrs::plugins::invoke_native_directive(
                "covobj",
                "my.obj(a)",
                &[],
                &opts,
                Path::new("."),
                0,
            )
            .unwrap();
            match &blocks[0] {
                docutilsrs::parser::Block::ObjectDescription { ids, .. } => {
                    assert_eq!(ids, "covobj-my-obj-a");
                }
                _ => panic!("unexpected block"),
            }
            let empty_blocks = docutilsrs::plugins::invoke_native_directive(
                "covobj",
                "!!!",
                &[],
                &opts,
                Path::new("."),
                0,
            )
            .unwrap();
            match &empty_blocks[0] {
                docutilsrs::parser::Block::ObjectDescription { ids, .. } => {
                    assert_eq!(ids, "covobj-object");
                }
                _ => panic!("unexpected block"),
            }

            // add_source_parser: empty supported, register, duplicate, override
            let parser_empty = globals.get_item("CovParserEmpty").unwrap().unwrap();
            let parser_one = globals.get_item("CovParserOne").unwrap().unwrap();
            let parser_two = globals.get_item("CovParserTwo").unwrap().unwrap();
            assert!(f.call_method1("add_source_parser", (&parser_empty,)).is_err());
            f.call_method1("add_source_parser", (&parser_one,)).unwrap();
            assert!(f.call_method1("add_source_parser", (&parser_two,)).is_err());
            f.call_method1("add_source_parser", (&parser_two, true))
                .unwrap();
        });

        events
            .borrow_mut()
            .emit(
                "html-page-context",
                &[EventArg::HtmlPageContext {
                    pagename: "index".into(),
                    templatename: "page.html".into(),
                    context: native_context.clone(),
                    doctree: None,
                }],
            )
            .unwrap();
        assert_eq!(native_context.borrow()["from_py"], 42);
    }
}
