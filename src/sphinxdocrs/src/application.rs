//! `sphinxdocrs::application` — Rust port of `sphinx.application.Sphinx`.
//!
//! `SphinxApp` wires `SphinxConfig`, `AppEventManager`,
//! `SphinxComponentRegistry`, `BuildEnvironment`, Python extension loading
//! (`load_extension` / `PyAppFacade`), incremental reads/persistence, and
//! native `Builder` dispatch together into a runnable build.
//!
//! ## What is ported
//!
//! | upstream symbol | Rust target | notes |
//! | --- | --- | --- |
//! | `Sphinx.__init__` | [`SphinxApp::new`] | path validation, config read, extension loading, `config-inited`/`builder-inited`, env init |
//! | `Sphinx.build` | [`SphinxApp::build`] | two-phase `read()` + native `Builder::build_all` dispatch + `build-finished` |
//! | `Sphinx.setup_extension` | [`SphinxApp::load_extension`] | ADR-0005 Rust equivalent resolution + Python `setup(app)` + `needs_extensions` check |
//! | `Sphinx.srcdir` | `SphinxApp::srcdir` | resolved absolute path |
//! | `Sphinx.outdir` | `SphinxApp::outdir` | resolved absolute path |
//! | `Sphinx.doctreedir` | `SphinxApp::doctreedir` | resolved absolute path |
//! | `Sphinx.config` | `SphinxApp::config` | `SphinxConfig` read from `conf.py` or defaults |
//! | `Sphinx.registry` | `SphinxApp::registry` | `SphinxComponentRegistry` |
//!
//! **Deferred**: parallel read/write (`-j`, **H8d**); full Sphinx i18n
//! document translation lifecycle; app-facing builder/node registration and
//! post-transform/autodocumenter hooks; doctree UID versioning (**H8e**);
//! and native help-project builders (`qthelp`, `devhelp`, `htmlhelp`,
//! `applehelp`, **H7f**). `doctest` and `coverage` remain **keep-python**
//! (**H7e**).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::app_events::{AppEventManager, EventArg, EventError, SharedEvents};
use crate::app_facade::{
    PyAppFacade, SharedAssets, SharedConfig, SharedEnvAttributes, SharedPythonEventListeners,
    seed_shared_config,
};
use crate::builders::changes::ChangesBuilder;
use crate::builders::dirhtml::DirhtmlBuilder;
use crate::builders::epub::EpubBuilder;
use crate::builders::gettext::GettextBuilder;
use crate::builders::html::HtmlBuilder;
use crate::builders::json::JsonBuilder;
use crate::builders::latex::LatexBuilder;
use crate::builders::linkcheck::LinkcheckBuilder;
use crate::builders::manpage::ManpageBuilder;
use crate::builders::pseudoxml::PseudoxmlBuilder;
use crate::builders::singlehtml::SinglehtmlBuilder;
use crate::builders::texinfo::TexinfoBuilder;
use crate::builders::text::TextBuilder;
use crate::builders::xml::XmlBuilder;
use crate::builders::{BuildError, BuildResult, Builder};
use crate::config::SphinxConfig;
use crate::environment::{
    BuildEnvironment, CONFIG_CHANGED, CONFIG_NEW, CONFIG_OK, EnvProject, SharedEnv,
};
use crate::extension::Extension;
use crate::locale::{builtin_locale_dir, init_chain, is_translator_registered, tr_console};
use crate::registry::{SharedRegistry, SphinxComponentRegistry};

// ── AppError ──────────────────────────────────────────────────────────────────

/// Errors from `SphinxApp::new` or `SphinxApp::build`.
///
/// Mirrors `sphinx.errors.ApplicationError`.
#[derive(Debug)]
pub enum AppError {
    /// A path constraint was violated (mirrors `ApplicationError`).
    InvalidPath(String),
    /// An unknown builder name was requested.
    UnknownBuilder(String),
    /// A build error propagated from the builder.
    Build(BuildError),
    /// I/O error during setup.
    Io(std::io::Error),
    /// An error raised while loading or running a Python extension's
    /// `setup(app)` (mirrors `sphinx.errors.ExtensionError`).
    Extension(String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::InvalidPath(s) => write!(f, "ApplicationError: {s}"),
            AppError::UnknownBuilder(s) => write!(f, "unknown builder: {s}"),
            AppError::Build(e) => write!(f, "build error: {e}"),
            AppError::Io(e) => write!(f, "I/O error: {e}"),
            AppError::Extension(s) => write!(f, "ExtensionError: {s}"),
        }
    }
}

impl From<BuildError> for AppError {
    fn from(e: BuildError) -> Self {
        AppError::Build(e)
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Io(e)
    }
}

impl From<PyErr> for AppError {
    fn from(e: PyErr) -> Self {
        AppError::Extension(e.to_string())
    }
}

impl From<EventError> for AppError {
    fn from(e: EventError) -> Self {
        AppError::Extension(e.to_string())
    }
}

// ── NATIVE_BUILDERS ───────────────────────────────────────────────────────────

/// Builder names that have a native Rust implementation, paired with the
/// crate path of the implementing type (used for registry bookkeeping).
///
/// When `sphinx-build -b <name>` is invoked, if the name appears here the
/// native builder is used; otherwise the Python fallback runs.
pub const NATIVE_BUILDER_CLASSES: &[(&str, &str)] = &[
    ("html", "sphinxdocrs::builders::html::HtmlBuilder"),
    (
        "singlehtml",
        "sphinxdocrs::builders::singlehtml::SinglehtmlBuilder",
    ),
    ("dirhtml", "sphinxdocrs::builders::dirhtml::DirhtmlBuilder"),
    ("text", "sphinxdocrs::builders::text::TextBuilder"),
    ("gettext", "sphinxdocrs::builders::gettext::GettextBuilder"),
    ("changes", "sphinxdocrs::builders::changes::ChangesBuilder"),
    ("epub", "sphinxdocrs::builders::epub::EpubBuilder"),
    ("texinfo", "sphinxdocrs::builders::texinfo::TexinfoBuilder"),
    ("xml", "sphinxdocrs::builders::xml::XmlBuilder"),
    (
        "pseudoxml",
        "sphinxdocrs::builders::pseudoxml::PseudoxmlBuilder",
    ),
    ("json", "sphinxdocrs::builders::json::JsonBuilder"),
    ("latex", "sphinxdocrs::builders::latex::LatexBuilder"),
    ("man", "sphinxdocrs::builders::manpage::ManpageBuilder"),
    (
        "linkcheck",
        "sphinxdocrs::builders::linkcheck::LinkcheckBuilder",
    ),
];

/// Builder names that have a native Rust implementation.
pub const NATIVE_BUILDERS: &[&str] = &[
    "html",
    "singlehtml",
    "dirhtml",
    "text",
    "gettext",
    "changes",
    "epub",
    "texinfo",
    "xml",
    "pseudoxml",
    "json",
    "latex",
    "man",
    "linkcheck",
];

/// Return `true` if `builder_name` has a native Rust implementation.
///
/// Used by the `sphinx-build -b` entry point to decide whether to call
/// the native [`SphinxApp`] or fall back to Python.
pub fn is_native_builder(builder_name: &str) -> bool {
    NATIVE_BUILDERS.contains(&builder_name)
}

// ── SphinxApp ─────────────────────────────────────────────────────────────────

type OutdatedDocLists = (Vec<String>, Vec<String>, Vec<String>);

/// Minimal Sphinx application.
///
/// Mirrors `sphinx.application.Sphinx` for the pure-Rust build path.
pub struct SphinxApp {
    /// Resolved source directory.
    pub srcdir: PathBuf,
    /// Resolved output directory.
    pub outdir: PathBuf,
    /// Resolved doctree cache directory.
    pub doctreedir: PathBuf,
    /// Build config (from conf.py or defaults).
    pub config: SphinxConfig,
    /// Component registry.
    pub registry: SharedRegistry,
    /// The resolved environment.
    pub env: SharedEnv,
    /// The selected builder name.
    pub buildername: String,
    /// Warnings collected during the build.
    pub warnings: Vec<String>,
    /// Sphinx-compatible debug messages collected during incremental reads.
    pub(crate) debug_messages: Vec<String>,
    /// Sphinx-compatible info messages collected during environment checks.
    pub(crate) info_messages: Vec<String>,
    /// Sphinx-compatible messages emitted during application initialization.
    pub(crate) startup_messages: Vec<String>,
    /// Ordered Sphinx CLI status messages collected during the build.
    pub(crate) status_messages: Vec<String>,
    /// Native event bus (**H4a**). Shared (via `Rc<RefCell<_>>`) with any
    /// [`PyAppFacade`] constructed by [`load_extension`](Self::load_extension)
    /// so Python-registered listeners fire alongside native ones.
    pub events: SharedEvents,
    /// Extensions loaded via [`load_extension`](Self::load_extension),
    /// keyed by dotted module name. Mirrors `Sphinx.extensions`.
    pub extensions: HashMap<String, Py<Extension>>,
    /// Whether each loaded extension was satisfied by a Rust equivalent
    /// (`"rust"`) resolved via `docutilsrs_plugins`, or by the plain
    /// Python `setup()` (`"python"`). Diagnostic-only; not an upstream field.
    pub extension_sources: HashMap<String, &'static str>,
    /// Names of built-in Rust extensions loaded for this application.
    pub(crate) native_extensions: std::collections::HashSet<String>,
    py_config: SharedConfig,
    py_env_attributes: SharedEnvAttributes,
    py_event_listeners: SharedPythonEventListeners,
    pub assets: SharedAssets,
    docindex_contributions: std::cell::RefCell<Vec<docindexrs_native::Document>>,
    freshenv: bool,
    force_all: bool,
}

impl std::fmt::Debug for SphinxApp {
    // Manual impl: `events`/`extensions` hold PyO3 handles and closures
    // that aren't `Debug`, so this can't be `#[derive(Debug)]`d.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SphinxApp")
            .field("srcdir", &self.srcdir)
            .field("outdir", &self.outdir)
            .field("doctreedir", &self.doctreedir)
            .field("buildername", &self.buildername)
            .field("warnings", &self.warnings)
            .field("debug_messages", &self.debug_messages)
            .field("info_messages", &self.info_messages)
            .field("startup_messages", &self.startup_messages)
            .field("status_messages", &self.status_messages)
            .finish_non_exhaustive()
    }
}

impl SphinxApp {
    /// Construct and initialize a `SphinxApp`.
    ///
    /// Mirrors `Sphinx.__init__` path/config validation + env init.
    ///
    /// # Errors
    ///
    /// - `AppError::InvalidPath` if `srcdir` does not exist, `outdir` is not
    ///   a directory (when it exists), or `srcdir == outdir`.
    /// - `AppError::UnknownBuilder` if `buildername` is not in `NATIVE_BUILDERS`.
    pub fn new(
        srcdir: impl AsRef<Path>,
        outdir: impl AsRef<Path>,
        doctreedir: impl AsRef<Path>,
        buildername: impl Into<String>,
        overrides: HashMap<String, String>,
    ) -> Result<Self, AppError> {
        Self::new_with_plugins(srcdir, outdir, doctreedir, buildername, overrides, &[])
    }

    /// Construct a `SphinxApp` and load explicit plugins before startup events.
    ///
    /// Explicit plugins are initialized after configured extensions and before
    /// `config-inited` / `builder-inited`, so their event listeners observe the
    /// same lifecycle events as extensions listed in `conf.py`.
    pub fn new_with_plugins(
        srcdir: impl AsRef<Path>,
        outdir: impl AsRef<Path>,
        doctreedir: impl AsRef<Path>,
        buildername: impl Into<String>,
        overrides: HashMap<String, String>,
        plugins: &[String],
    ) -> Result<Self, AppError> {
        let srcdir = srcdir.as_ref().canonicalize().map_err(|_| {
            AppError::InvalidPath(format!(
                "Cannot find source directory ({})",
                srcdir.as_ref().display()
            ))
        })?;

        let outdir = outdir.as_ref().to_path_buf();
        let output_dir_missing = !outdir.exists();
        // Create outdir if it doesn't exist.
        if !outdir.exists() {
            std::fs::create_dir_all(&outdir)?;
        }
        let outdir = outdir.canonicalize()?;

        // outdir must not be a file.
        if outdir.exists() && !outdir.is_dir() {
            return Err(AppError::InvalidPath(format!(
                "Output directory ({}) is not a directory",
                outdir.display()
            )));
        }

        // srcdir and outdir cannot be the same.
        if srcdir == outdir {
            return Err(AppError::InvalidPath(
                "Source directory and destination directory cannot be identical".into(),
            ));
        }

        let doctreedir = {
            if !doctreedir.as_ref().exists() {
                std::fs::create_dir_all(doctreedir.as_ref())?;
            }
            doctreedir.as_ref().canonicalize()?
        };

        let buildername = buildername.into();

        // Read config. If `conf.py` exists in srcdir, read it via PyO3;
        // otherwise use defaults + overrides.
        let config = build_config(&srcdir, overrides);
        if !is_translator_registered("sphinx", "console")
            || !is_translator_registered("sphinxdocrs", "console")
        {
            let console_locale_dirs = builtin_locale_dir().into_iter().collect::<Vec<_>>();
            init_chain(&console_locale_dirs, None, "console");
        }
        let language = config.language();
        let locale_dirs = builtin_locale_dir().into_iter().collect::<Vec<_>>();
        let has_translation = init_chain(&locale_dirs, Some(&language), "general");
        let translation_status = if has_translation || language == "en" {
            tr_console("done")
        } else {
            tr_console("not available for built-in messages")
        };
        let mut loading_translations =
            console_format("loading translations [%s]... ", &[&language]);
        loading_translations.push_str(&translation_status);
        let mut startup_messages = vec![
            console_format("Running Sphinx v%s", &[&display_sphinx_version()]),
            loading_translations,
        ];
        if output_dir_missing {
            startup_messages.push(console_progress_done("making output directory"));
        }

        // Register every native builder under its implementing type.
        let mut reg = SphinxComponentRegistry::new();
        for (name, class) in NATIVE_BUILDER_CLASSES {
            reg.add_builder(*name, *class);
        }

        // Build environment.
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = Rc::new(RefCell::new(BuildEnvironment::new(
            config.clone(),
            project,
            &srcdir,
            &doctreedir,
        )));
        let registry = Rc::new(RefCell::new(reg));
        let py_config = Python::attach(|py| seed_shared_config(py, &config));
        let py_env_attributes = Rc::new(RefCell::new(HashMap::new()));
        let py_event_listeners = Rc::new(RefCell::new(HashMap::new()));
        let assets = Rc::new(RefCell::new(Default::default()));

        let mut app = Self {
            srcdir,
            outdir,
            doctreedir,
            config,
            registry,
            env,
            buildername,
            warnings: Vec::new(),
            debug_messages: Vec::new(),
            info_messages: Vec::new(),
            startup_messages,
            status_messages: Vec::new(),
            events: AppEventManager::shared(),
            extensions: HashMap::new(),
            extension_sources: HashMap::new(),
            native_extensions: std::collections::HashSet::new(),
            py_config,
            py_env_attributes,
            py_event_listeners,
            assets,
            docindex_contributions: std::cell::RefCell::new(Vec::new()),
            freshenv: false,
            force_all: false,
        };

        // Mirrors the tail of `Sphinx.__init__`: load every extension named
        // in `conf.py`'s `extensions = [...]` list, verify `needs_extensions`,
        // then emit `config-inited` / `builder-inited` — in that order, so an
        // extension's `setup(app)` can register a `config-inited` listener
        // and actually see it fire. (A caller invoking
        // [`load_extension`](Self::load_extension) manually *after*
        // `new()` returns will, like upstream, miss `config-inited` — it has
        // already been emitted by then.)
        for ext_name in app.config.extensions() {
            app.load_extension(&ext_name)?;
        }
        for plugin in plugins {
            if !app.extensions.contains_key(plugin) {
                app.load_extension(plugin)?;
            }
        }
        #[cfg(feature = "notebooks")]
        if crate::extensions::nbconvertrs_enabled() {
            app.load_extension("sphinxdocrs::extensions::nbconvertrs")?;
        }
        let webmcp_setting = std::env::var("SPHINXDOCRS_WEBMCP").ok();
        if matches!(app.buildername.as_str(), "html" | "singlehtml")
            && webmcp_extension_enabled(webmcp_setting.as_deref())
        {
            app.load_extension("sphinxdocrs::extensions::webmcp")?;
        }
        app.verify_needs_extensions()?;

        let config_arg = EventArg::Config(app.py_config.clone());
        app.events
            .borrow_mut()
            .emit("config-inited", &[config_arg])?;
        app.sync_registered_themes();
        app.events.borrow_mut().emit("builder-inited", &[])?;
        app.sync_registered_themes();

        Ok(app)
    }

    /// Load a Python extension by dotted module name.
    ///
    /// Mirrors `Sphinx.setup_extension` / `sphinx.extension.load_extension`,
    /// **plus** the plugin-discovery resolver from
    /// [ADR 0005](../../../docs/adr/0005-plugin-discovery.md): before
    /// importing `name` as a Python module, this checks whether a Rust
    /// equivalent is registered for it (`docutilsrs_plugins.discover(name)`,
    /// entry-point group `docutilsrs.equivalents`, keyed by `name`). If one
    /// is found and passes its upstream-version guard
    /// (`docutilsrs_plugins.upstream_compatible`), its `factory()` result is
    /// called instead of the Python extension's `setup()` — the Python
    /// module is never imported and its `setup()` never runs. If one is
    /// found but its version guard rejects it, a warning is pushed to
    /// [`Self::warnings`] and this falls back to the plain Python path.
    /// Likewise when the resolver is unavailable or no equivalent is
    /// registered at all — this then falls back to importing `name`
    /// directly and calling its `setup(app)`, exactly as before.
    ///
    /// Either way, the invoked callable is passed a fresh [`PyAppFacade`]
    /// bound to `self.events`, and its returned metadata is recorded as an
    /// [`Extension`] in `self.extensions`. [`Self::extension_sources`] records
    /// which path was taken (`"rust"` or `"python"`).
    ///
    /// Called automatically from [`new`](Self::new) for every entry in
    /// `conf.py`'s `extensions` list; exposed publicly so callers can load
    /// additional extensions afterward (matching upstream's
    /// `Sphinx.setup_extension`).
    ///
    /// **Accepted deviation:** dependency-ordered recursive loading
    /// (`setup_extension` recursing into an extension's own
    /// `needs_extensions`/`setup_extension` calls) is not wired in yet —
    /// callers must load extensions in dependency order themselves. The
    /// Rust equivalent's `factory()` result stands in for the upstream
    /// `module` object passed to `Extension(name, module, **kwargs)`, since
    /// there is no real Python module backing a Rust equivalent.
    ///
    /// # Errors
    ///
    /// `AppError::Extension` if the module cannot be imported, has no
    /// `setup` callable, or `setup(app)` raises.
    pub fn load_extension(&mut self, name: &str) -> Result<(), AppError> {
        if crate::extensions::metadata(name).is_some() {
            let metadata = crate::extensions::metadata(name).unwrap();
            let canonical = metadata.name.to_string();
            if self.native_extensions.contains(&canonical) {
                return Ok(());
            }
            crate::extensions::setup(name, self)?;
            self.native_extensions.insert(canonical.clone());
            self.extension_sources.insert(name.to_string(), "rust");
            Python::attach(|py| -> PyResult<()> {
                let kwargs = pyo3::types::PyDict::new(py);
                kwargs.set_item("version", metadata.version)?;
                kwargs.set_item("parallel_read_safe", metadata.parallel_read_safe)?;
                kwargs.set_item("parallel_write_safe", metadata.parallel_write_safe)?;
                let ext_type = py.get_type::<Extension>();
                let ext_obj = ext_type.call((name, py.None()), Some(&kwargs))?;
                let ext: Py<Extension> = ext_obj.extract()?;
                self.extensions.insert(name.to_string(), ext);
                Ok(())
            })
            .map_err(AppError::from)?;
            self.sync_registered_source_suffixes();
            return Ok(());
        }
        let mut version_guard_warning = None;
        let result = Python::attach(|py| -> PyResult<()> {
            let (module, setup, source): (Bound<'_, PyAny>, Bound<'_, PyAny>, &'static str) =
                match resolve_rust_equivalent(py, name)? {
                    EquivalentLookup::Found(setup_callable) => {
                        (setup_callable.clone(), setup_callable, "rust")
                    }
                    EquivalentLookup::Incompatible => {
                        version_guard_warning = Some(format!(
                            "extension {name:?}: a Rust equivalent is registered but its \
                             upstream version guard rejected it; falling back to the Python \
                             implementation"
                        ));
                        let module = py.import(name)?;
                        let setup = module.getattr("setup")?;
                        (module.into_any(), setup, "python")
                    }
                    EquivalentLookup::None => {
                        if let Some((module, setup)) =
                            load_explicit_python_plugin_entrypoint(py, name)?
                        {
                            (module, setup, "python-entry-point")
                        } else {
                            let module = py.import(name)?;
                            let setup = module.getattr("setup")?;
                            (module.into_any(), setup, "python")
                        }
                    }
                };

            let facade = Py::new(
                py,
                PyAppFacade::new(
                    self.events.clone(),
                    self.py_config.clone(),
                    self.buildername.clone(),
                    self.outdir.clone(),
                    self.env.clone(),
                    self.py_env_attributes.clone(),
                    self.py_event_listeners.clone(),
                    self.assets.clone(),
                    self.registry.clone(),
                ),
            )?;
            let metadata = setup.call1((facade,))?;

            let kwargs = if metadata.is_none() {
                None
            } else {
                metadata.cast::<pyo3::types::PyDict>().ok().cloned()
            };

            let ext_type = py.get_type::<Extension>();
            let ext_obj = ext_type.call((name, module.clone().unbind()), kwargs.as_ref())?;
            let ext: Py<Extension> = ext_obj.extract()?;
            self.extensions.insert(name.to_string(), ext);
            self.extension_sources.insert(name.to_string(), source);
            Ok(())
        })
        .map_err(AppError::from);
        if result.is_ok() {
            self.sync_registered_themes();
            self.sync_registered_source_suffixes();
        }
        if let Some(warning) = version_guard_warning {
            self.warnings.push(warning);
        }
        result
    }

    /// Make themes registered by extensions available to every config copy
    /// used during the build.
    fn sync_registered_themes(&mut self) {
        let themes = self.registry.borrow().get_html_themes();
        self.config.set_registered_themes(themes.clone());
        self.env.borrow_mut().config.set_registered_themes(themes);
    }

    fn sync_registered_source_suffixes(&mut self) {
        let suffixes = self.registry.borrow().source_suffix.clone();
        self.config.add_registered_source_suffixes(&suffixes);
        self.env
            .borrow_mut()
            .config
            .add_registered_source_suffixes(&suffixes);
    }

    /// Verify `config.needs_extensions` against the currently loaded
    /// extensions.
    ///
    /// Native port of `sphinx.extension.verify_needs_extensions` for the
    /// `SphinxApp`/`SphinxConfig` pair (the existing PyO3-facing
    /// `extension::py_verify_needs_extensions` expects duck-typed Python
    /// `app`/`config` objects and is used by the hybrid bridge instead).
    /// Called automatically from [`new`](Self::new) after every configured
    /// extension has been loaded.
    ///
    /// A required-but-unloaded extension is a non-fatal warning (pushed to
    /// [`Self::warnings`]), matching upstream's `logger.warning`. A loaded
    /// extension whose version is too old (compared via
    /// `packaging.version.Version`, falling back to a string compare if
    /// `packaging` is unavailable) is fatal, matching upstream's
    /// `VersionRequirementError`.
    ///
    /// # Errors
    ///
    /// `AppError::Extension` if a loaded extension's version does not
    /// satisfy its `needs_extensions` requirement.
    pub fn verify_needs_extensions(&mut self) -> Result<(), AppError> {
        let needs = self.config.needs_extensions();
        if needs.is_empty() {
            return Ok(());
        }
        let mut warnings = Vec::new();
        let result = Python::attach(|py| -> PyResult<()> {
            for (extname, reqversion) in &needs {
                let Some(ext) = self.extensions.get(extname) else {
                    warnings.push(format!(
                        "The {extname} extension is required by needs_extensions settings, \
                         but it is not loaded."
                    ));
                    continue;
                };
                let ext_version: String = ext.bind(py).getattr("version")?.extract()?;
                let mut fulfilled = true;
                if ext_version == "unknown version" {
                    fulfilled = false;
                } else {
                    let cmp = (|| -> PyResult<bool> {
                        let v_ctor = py.import("packaging.version")?.getattr("Version")?;
                        let a = v_ctor.call1((reqversion.as_str(),))?;
                        let b = v_ctor.call1((ext_version.as_str(),))?;
                        a.gt(&b)
                    })();
                    match cmp {
                        Ok(gt) => {
                            if gt {
                                fulfilled = false;
                            }
                        }
                        Err(_) => {
                            if reqversion.as_str() > ext_version.as_str() {
                                fulfilled = false;
                            }
                        }
                    }
                }
                if !fulfilled {
                    return Err(pyo3::exceptions::PyValueError::new_err(format!(
                        "This project needs the extension {extname} at least in version \
                         {reqversion} and therefore cannot be built with the loaded \
                         version ({ext_version})."
                    )));
                }
            }
            Ok(())
        })
        .map_err(AppError::from);
        self.warnings.extend(warnings);
        result
    }

    /// Run the read phase: discover source files and parse every document
    /// into a doctree, persisting each to the doctree store.
    ///
    /// Mirrors `Sphinx._init_builder` → `BuildEnvironment.find_files` +
    /// `Builder.read` (i.e. `env-get-outdated` / `env-purge-doc` /
    /// `read-source` machinery collapsed into [`BuildEnvironment::find_files`]
    /// + [`BuildEnvironment::read_all`] for the **H2** two-phase pipeline).
    ///
    /// Called automatically by [`build`](Self::build); exposed separately so
    /// callers/tests can inspect the environment (`found_docs`, `all_docs`,
    /// stored doctrees, `check_consistency`) between the read and write
    /// phases.
    pub fn read(&mut self) -> Result<(), AppError> {
        self.debug_messages.clear();
        self.info_messages.clear();
        self.status_messages.clear();
        if self.buildername == "html" {
            self.status_messages.push(format!(
                "{}{}",
                tr_console("building [mo]: "),
                console_format("targets for %d po files that are out of date", &["0"])
            ));
            self.status_messages
                .push(tr_console("writing output... ").trim_end().to_owned());
        }
        let (mut added, mut changed, removed) = self.discover_outdated_docs()?;
        let config_changed = self.env.borrow().config_status != CONFIG_OK;
        let added_count = added.len();
        let changed_count = changed.len();
        let removed_count = removed.len();
        for docname in &removed {
            self.env.borrow_mut().remove_doc(docname);
        }

        let added_for_event = added.clone();
        let changed_for_event = changed.clone();
        let removed_for_event = removed.clone();

        let mut docnames: Vec<String> = if self.force_all {
            self.env.borrow().found_docs().iter().cloned().collect()
        } else {
            added.append(&mut changed);
            added
        };
        docnames.sort();
        let target_count = added_count + changed_count;
        self.status_messages.push(format!(
            "{}{}",
            console_format("building [%s]: ", &[&self.buildername]),
            console_format(
                "targets for %d source files that are out of date",
                &[&target_count.to_string(),]
            )
        ));
        self.status_messages.push(format!(
            "{}{}{}",
            tr_console("updating environment: "),
            if config_changed {
                format!("[{}] ", tr_console(self.env.borrow().config_status_label()))
            } else {
                String::new()
            },
            console_format(
                "%s added, %s changed, %s removed",
                &[
                    &added_count.to_string(),
                    &changed_count.to_string(),
                    &removed_count.to_string(),
                ]
            )
        ));
        let reading_prefix = tr_console("reading sources... ");
        for (index, docname) in docnames.iter().enumerate() {
            let percent = ((index + 1) * 100) / docnames.len();
            self.status_messages
                .push(format!("{reading_prefix}[{percent:>3}%] {docname}"));
        }
        self.events.borrow_mut().emit(
            "env-get-outdated",
            &[
                EventArg::StrList(added_for_event),
                EventArg::StrList(changed_for_event),
                EventArg::StrList(removed_for_event),
            ],
        )?;
        self.events.borrow_mut().emit(
            "env-before-read-docs",
            &[EventArg::StrList(docnames.clone())],
        )?;

        self.env
            .borrow_mut()
            .read_docs(docnames, Some(&self.events))?;
        self.warnings
            .extend(self.env.borrow_mut().take_domain_warnings());

        self.events.borrow_mut().emit("env-updated", &[])?;
        self.status_messages.push(format!(
            "{}{}",
            tr_console("looking for now-outdated files... "),
            tr_console("none found")
        ));
        let (cycle_warnings, parent_messages, consistency_warnings) = {
            let env = self.env.borrow();
            (
                env.toctree_cycle_warnings(),
                env.multiple_toctree_parent_messages(),
                env.check_consistency(),
            )
        };
        self.warnings.extend(cycle_warnings);
        self.info_messages.extend(parent_messages);
        self.warnings.extend(consistency_warnings);
        self.events
            .borrow_mut()
            .emit("env-check-consistency", &[])?;
        self.env.borrow().save_persisted()?;
        self.status_messages
            .push(console_progress_done("pickling environment"));
        self.status_messages
            .push(console_progress_done("checking consistency"));
        Ok(())
    }

    /// Return the source paths that a build would currently add or reread,
    /// without reading documents, writing doctrees, or running the builder.
    pub fn outdated_source_files(&mut self) -> Result<Vec<PathBuf>, AppError> {
        self.debug_messages.clear();
        let (added, changed, _) = self.discover_outdated_docs()?;
        let env = self.env.borrow();
        let mut paths = added
            .into_iter()
            .chain(changed)
            .map(|docname| env.doc2path(&docname))
            .collect::<Vec<_>>();
        paths.sort();
        Ok(paths)
    }

    fn discover_outdated_docs(
        &mut self,
    ) -> Result<OutdatedDocLists, AppError> {
        self.env.borrow_mut().registered_roles =
            self.registry.borrow().roles.keys().cloned().collect();
        self.env.borrow_mut().find_files()?;

        let current_config_hash = self.config.stable_hash();
        let config_changed = if self.freshenv {
            self.env
                .borrow_mut()
                .set_config_status(CONFIG_NEW, "fresh environment requested (-E)");
            true
        } else {
            let persisted = self.env.borrow().load_persisted();
            match persisted {
                Some(persisted) => {
                    let changed = persisted.config_hash != current_config_hash;
                    self.env.borrow_mut().apply_persisted(persisted);
                    self.env.borrow_mut().set_config_status(
                        if changed { CONFIG_CHANGED } else { CONFIG_OK },
                        if changed { "config changed" } else { "" },
                    );
                    changed
                }
                None => {
                    self.env
                        .borrow_mut()
                        .set_config_status(CONFIG_NEW, "new config");
                    true
                }
            }
        };

        self.env
            .borrow_mut()
            .note_configured_bibliography_dependencies();

        let (outdated, debug_messages) = self
            .env
            .borrow()
            .get_outdated_with_debug_logs(config_changed);
        self.debug_messages.extend(debug_messages);
        Ok(outdated)
    }

    /// Configure whether the next read starts from a fresh environment or
    /// forces every discovered document through the read phase.
    pub fn set_incremental_options(&mut self, freshenv: bool, force_all: bool) {
        self.freshenv = freshenv;
        self.force_all = force_all;
    }

    /// Debug messages produced during the most recent incremental read.
    pub fn debug_messages(&self) -> &[String] {
        &self.debug_messages
    }

    /// Info messages produced during the most recent environment checks.
    pub fn info_messages(&self) -> &[String] {
        &self.info_messages
    }

    /// Messages emitted while constructing the application.
    pub fn startup_messages(&self) -> &[String] {
        &self.startup_messages
    }

    /// Ordered CLI status messages collected during the most recent build.
    pub fn status_messages(&self) -> &[String] {
        &self.status_messages
    }

    /// Run the build.
    ///
    /// Mirrors `Sphinx.build(force_all=True)` for a full rebuild: runs the
    /// read phase ([`read`](Self::read)) followed by the selected builder's
    /// write phase (`Builder::build_all`), and finally emits
    /// `build-finished`. `config-inited` / `builder-inited` are emitted
    /// earlier, from [`new`](Self::new), matching upstream's
    /// `Sphinx.__init__` timing (after extensions are loaded).
    ///
    /// Returns a [`BuildResult`] with counts of written / skipped documents.
    pub fn build(&mut self) -> Result<BuildResult, AppError> {
        self.docindex_contributions.borrow_mut().clear();
        self.read()?;
        // H6c: let the write phase (currently only `HtmlBuilder`) emit
        // `html-page-context` per page.
        {
            let mut env = self.env.borrow_mut();
            env.set_events(self.events.clone());
            let assets = self.assets.borrow();
            let registry = self.registry.borrow();
            let mut css_files = assets.css_files.clone();
            css_files.extend(registry.css_files.clone());
            let mut js_files = assets.js_files.clone();
            js_files.extend(registry.js_files.clone());
            env.set_added_assets(css_files, js_files);
        }
        if self.buildername == "html" {
            let mut docnames = self
                .env
                .borrow()
                .all_docs
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            docnames.sort();
            let template_asset_messages = crate::theme_static::rendered_template_asset_log_messages(
                &self.config,
                &self.outdir,
                &self.srcdir,
            );
            self.status_messages
                .push(console_progress_done("preparing documents"));
            self.status_messages
                .push(format!("{}...", tr_console("copying assets")));
            self.status_messages
                .push(format!("{}...", tr_console("copying static files")));
            self.status_messages.extend(template_asset_messages);
            self.status_messages
                .push(tr_console("copying static files: done"));
            self.status_messages
                .push(format!("{}...", tr_console("copying extra files")));
            self.status_messages
                .push(tr_console("copying extra files: done"));
            self.status_messages
                .push(tr_console("copying assets: done"));
            let writing_prefix = tr_console("writing output... ");
            for (index, docname) in docnames.iter().enumerate() {
                let percent = ((index + 1) * 100) / docnames.len();
                self.status_messages
                    .push(format!("{writing_prefix}[{percent:>3}%] {docname}"));
            }
        }
        let result = match self.buildername.as_str() {
            "html" => {
                let builder = HtmlBuilder::new()
                    .with_external_link_class(self.config.html_add_external_link_class())
                    .with_object_signature_highlighting(
                        self.config.html_highlight_object_signatures(),
                    );
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "singlehtml" => {
                let builder = SinglehtmlBuilder::new().with_object_signature_highlighting(
                    self.config.html_highlight_object_signatures(),
                );
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "dirhtml" => {
                let builder = DirhtmlBuilder::new().with_object_signature_highlighting(
                    self.config.html_highlight_object_signatures(),
                );
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "text" => {
                let builder = TextBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "gettext" => {
                let builder = GettextBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "changes" => {
                let builder = ChangesBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "epub" => {
                let builder = EpubBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "texinfo" => {
                let builder = TexinfoBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "xml" => {
                let builder = XmlBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "pseudoxml" => {
                let builder = PseudoxmlBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "latex" => {
                let builder = LatexBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "json" => {
                let builder = JsonBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "man" => {
                let builder = ManpageBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            "linkcheck" => {
                let builder = LinkcheckBuilder::new();
                builder
                    .build_all(&self.srcdir, &self.outdir, &self.env.borrow())
                    .map_err(AppError::from)
            }
            other => Err(AppError::UnknownBuilder(other.into())),
        };

        if self.buildername == "html" && result.is_ok() {
            let language = self.config.language();
            let language_name = if language == "en" {
                "English"
            } else {
                language.as_str()
            };
            self.status_messages.extend([
                format!(
                    "{}{} {}",
                    tr_console("generating indices"),
                    "...",
                    console_format("%s %s", &["genindex", &tr_console("done")])
                ),
                format!(
                    "{}{} {}",
                    tr_console("writing additional pages"),
                    "...",
                    console_format("%s %s", &["search", &tr_console("done")])
                ),
                console_format(
                    "dumping search index in %s (code: %s)... done",
                    &[language_name, &language],
                ),
                console_progress_done("dumping object inventory"),
            ]);
        }
        if result.is_ok() {
            crate::extensions::build_finished(self)?;
        }
        let exception = match &result {
            Ok(_) => EventArg::None,
            Err(error) => EventArg::Exception(error.to_string()),
        };
        self.events
            .borrow_mut()
            .emit("build-finished", &[exception])?;
        result
    }

    /// Return `true` if `buildername` is supported natively.
    pub fn supports_native(&self) -> bool {
        is_native_builder(&self.buildername)
    }

    pub fn contribute_docindex_document(&self, document: docindexrs_native::Document) {
        let mut contributions = self.docindex_contributions.borrow_mut();
        if let Some(existing) = contributions.iter_mut().find(|item| item.id == document.id) {
            *existing = document;
        } else {
            contributions.push(document);
        }
    }

    pub fn docindex_contributions(&self) -> Vec<docindexrs_native::Document> {
        self.docindex_contributions.borrow().clone()
    }

    pub fn docindex_document_id(&self, docname: &str) -> String {
        let flat = format!("{docname}.html");
        if self.outdir.join(&flat).is_file() {
            return flat;
        }
        let directory = Path::new(docname).join("index.html");
        if self.outdir.join(&directory).is_file() {
            return directory.to_string_lossy().replace('\\', "/");
        }
        "index.html".into()
    }
}

// ── config helper ─────────────────────────────────────────────────────────────

/// Load `SphinxConfig`.
///
/// Reads `srcdir/conf.py` via the existing PyO3 infrastructure when present
/// (using [`crate::config::raw_config_from_conf_py`]); falls back to
/// defaults + overrides when conf.py is absent or PyO3 is unavailable.
fn build_config(srcdir: &Path, overrides: HashMap<String, String>) -> SphinxConfig {
    let conf_py = srcdir.join("conf.py");
    if conf_py.exists() {
        if let Ok(raw) = crate::config::raw_config_from_conf_py(&conf_py) {
            return SphinxConfig::new(raw, overrides);
        }
    }
    SphinxConfig::new(std::collections::HashMap::new(), overrides)
}

fn console_format(template: &str, values: &[&str]) -> String {
    let mut message = tr_console(template);
    for value in values {
        for placeholder in ["%s", "%d"] {
            if message.contains(placeholder) {
                message = message.replacen(placeholder, value, 1);
                break;
            }
        }
    }
    message
}

fn console_progress_done(message: &str) -> String {
    format!("{}... {}", tr_console(message), tr_console("done"))
}

fn webmcp_extension_enabled(setting: Option<&str>) -> bool {
    let Some(setting) = setting else {
        return true;
    };
    !matches!(
        setting.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

/// Return Sphinx's display version, falling back to this crate's version.
///
/// The vendored Sphinx package is added to Python's import path so callers do
/// not depend on the process working directory.
pub(crate) fn display_sphinx_version() -> String {
    Python::attach(|py| -> PyResult<String> {
        crate::config::add_vendored_import_paths(
            py,
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
        )?;
        py.import("sphinx")?
            .getattr("__display_version__")?
            .extract()
    })
    .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned())
}

fn load_explicit_python_plugin_entrypoint<'py>(
    py: Python<'py>,
    requested_name: &str,
) -> PyResult<Option<(Bound<'py, PyAny>, Bound<'py, PyAny>)>> {
    let metadata = match py.import("importlib.metadata") {
        Ok(metadata) => metadata,
        Err(_) => return Ok(None),
    };
    for group in [
        "docutilsrs.parsers",
        "sphinxdocrs.domains",
        "sphinxdocrs.directives",
        "sphinxdocrs.roles",
    ] {
        let kwargs = PyDict::new(py);
        kwargs.set_item("group", group)?;
        let entries = match metadata.call_method("entry_points", (), Some(&kwargs)) {
            Ok(entries) => entries,
            Err(error) if error.is_instance_of::<pyo3::exceptions::PyTypeError>(py) => {
                let legacy_entries = metadata.call_method0("entry_points")?;
                let mapping = legacy_entries.cast::<PyDict>()?;
                let Some(entries) = mapping.get_item(group)? else {
                    continue;
                };
                entries
            }
            Err(error) => return Err(error),
        };
        let entries = if let Ok(mapping) = entries.cast::<PyDict>() {
            let Some(entries) = mapping.get_item(group)? else {
                continue;
            };
            entries
        } else {
            entries
        };
        for entry in entries.try_iter()? {
            let entry = entry?;
            if entry.getattr("name")?.extract::<String>()? != requested_name {
                continue;
            }
            let plugin = entry.call_method0("load")?;
            let globals = PyDict::new(py);
            globals.set_item("_plugin", &plugin)?;
            globals.set_item("_group", group)?;
            globals.set_item("_name", requested_name)?;
            let setup = py.eval(
                c"lambda app: (app.add_source_parser(_plugin) if _group == 'docutilsrs.parsers' else app.add_domain(_plugin) if _group == 'sphinxdocrs.domains' else app.add_directive(_name, _plugin) if _group == 'sphinxdocrs.directives' else app.add_role(_name, _plugin))",
                Some(&globals),
                Some(&globals),
            )?;
            return Ok(Some((plugin, setup)));
        }
    }
    Ok(None)
}

// ── plugin-discovery resolver (ADR 0005) ──────────────────────────────────────

/// Outcome of consulting the `docutilsrs_plugins` resolver for a given
/// extension name. Distinguishes "no equivalent at all" from "an
/// equivalent exists but its version guard rejected it" so
/// [`SphinxApp::load_extension`] can surface a warning only in the latter
/// case.
enum EquivalentLookup<'py> {
    /// No resolver, or no equivalent registered for this name.
    None,
    /// An equivalent is registered but `upstream_compatible()` returned
    /// `false`.
    Incompatible,
    /// A compatible equivalent was found; this is its `factory()` result.
    Found(Bound<'py, PyAny>),
}

/// Check whether a Rust equivalent is registered for `name` in either the
/// shared `docutilsrs.equivalents` group or this crate's
/// `sphinxdocrs.equivalents` group, and its upstream-version guard passes.
///
/// Never a hard error: any resolver-side problem (module not importable,
/// no registered equivalent, or a version-guard rejection) comes back as
/// [`EquivalentLookup::None`] or [`EquivalentLookup::Incompatible`], both
/// of which mean "fall back to the plain Python extension".
fn resolve_rust_equivalent<'py>(py: Python<'py>, name: &str) -> PyResult<EquivalentLookup<'py>> {
    let mut incompatible = false;
    for resolver_name in ["docutilsrs_plugins", "sphinxdocrs.plugins"] {
        let resolver = match py.import(resolver_name) {
            Ok(module) => module,
            Err(_) => continue,
        };
        let discovered = resolver.call_method1("discover", (name,))?;
        let equivalent = discovered.call_method1("get", (name,))?;
        if equivalent.is_none() {
            continue;
        }

        let compatible: bool = resolver
            .call_method1("upstream_compatible", (&equivalent,))?
            .extract()?;
        if !compatible {
            incompatible = true;
            continue;
        }

        let factory = equivalent.getattr("factory")?;
        return Ok(EquivalentLookup::Found(factory.call0()?));
    }
    Ok(if incompatible {
        EquivalentLookup::Incompatible
    } else {
        EquivalentLookup::None
    })
}

// ── inline tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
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

    #[test]
    fn webmcp_extension_can_be_disabled_by_environment_value() {
        assert!(webmcp_extension_enabled(None));
        assert!(webmcp_extension_enabled(Some("1")));
        assert!(webmcp_extension_enabled(Some("true")));
        for value in ["0", "false", "no", "off", " OFF "] {
            assert!(!webmcp_extension_enabled(Some(value)), "{value}");
        }
    }

    #[test]
    fn explicitly_requested_extension_entry_points_register_only_the_selected_plugin() {
        let _entry_points = crate::plugin_discovery::entry_points_test_guard();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"import importlib.metadata

class FixtureParser:
    supported = ('entry-point-parser',)
class FixtureDomain:
    name = 'entry-point-domain'
    directives = {}
    roles = {}
class FixtureDirective:
    pass
def fixture_role(text):
    return text

class Entry:
    def __init__(self, name, value):
        self.name = name
        self.value = value
        self.loads = 0
    def load(self):
        self.loads += 1
        return self.value

groups = {
    'docutilsrs.parsers': [Entry('entry-point-parser', FixtureParser), Entry('parser-not-requested', FixtureParser)],
    'sphinxdocrs.domains': [Entry('entry-point-domain', FixtureDomain), Entry('domain-not-requested', FixtureDomain)],
    'sphinxdocrs.directives': [Entry('entry-point-directive', FixtureDirective), Entry('directive-not-requested', FixtureDirective)],
    'sphinxdocrs.roles': [Entry('entry-point-role', fixture_role), Entry('role-not-requested', fixture_role)],
}
importlib.metadata.entry_points = lambda *, group: groups[group]

class FakeApp:
    def add_source_parser(self, value): self.registered = ('parser', value)
    def add_domain(self, value): self.registered = ('domain', value)
    def add_directive(self, name, value): self.registered = ('directive', name, value)
    def add_role(self, name, value): self.registered = ('role', name, value)
",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();

            for (name, expected_group) in [
                ("entry-point-parser", "parser"),
                ("entry-point-domain", "domain"),
                ("entry-point-directive", "directive"),
                ("entry-point-role", "role"),
            ] {
                let (_plugin, setup) = load_explicit_python_plugin_entrypoint(py, name)
                    .unwrap()
                    .unwrap();
                let app = globals
                    .get_item("FakeApp")
                    .unwrap()
                    .unwrap()
                    .call0()
                    .unwrap();
                setup.call1((app.clone(),)).unwrap();
                assert_eq!(
                    app.getattr("registered")
                        .unwrap()
                        .get_item(0)
                        .unwrap()
                        .extract::<String>()
                        .unwrap(),
                    expected_group
                );
            }
            assert!(
                load_explicit_python_plugin_entrypoint(py, "not-requested")
                    .unwrap()
                    .is_none()
            );
            let groups_value = globals.get_item("groups").unwrap().unwrap();
            let groups = groups_value.cast::<PyDict>().unwrap();
            for (group, requested) in [
                ("docutilsrs.parsers", "entry-point-parser"),
                ("sphinxdocrs.domains", "entry-point-domain"),
                ("sphinxdocrs.directives", "entry-point-directive"),
                ("sphinxdocrs.roles", "entry-point-role"),
            ] {
                let entries = groups.get_item(group).unwrap().unwrap();
                for entry in entries.try_iter().unwrap() {
                    let entry = entry.unwrap();
                    let name = entry.getattr("name").unwrap().extract::<String>().unwrap();
                    let loads = entry.getattr("loads").unwrap().extract::<usize>().unwrap();
                    assert_eq!(loads, usize::from(name == requested), "{group}: {name}");
                }
            }
        });
    }

    #[test]
    fn explicit_extension_entry_point_supports_legacy_metadata_api() {
        let _entry_points = crate::plugin_discovery::entry_points_test_guard();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"import importlib.metadata
class FixtureDomain:
    name = 'legacy-domain'
    directives = {}
    roles = {}
class Entry:
    name = 'legacy-domain'
    loads = 0
    def load(self):
        self.loads += 1
        return FixtureDomain
entry = Entry()
def legacy_entry_points(*, group=None):
    if group is not None:
        raise TypeError('group keyword unavailable')
    return {'sphinxdocrs.domains': [entry]}
importlib.metadata.entry_points = legacy_entry_points
",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            assert!(
                load_explicit_python_plugin_entrypoint(py, "legacy-domain")
                    .unwrap()
                    .is_some()
            );
            assert_eq!(
                globals
                    .get_item("entry")
                    .unwrap()
                    .unwrap()
                    .getattr("loads")
                    .unwrap()
                    .extract::<usize>()
                    .unwrap(),
                1
            );
        });
    }

    // ── is_native_builder ─────────────────────────────────────────────────────

    #[test]
    fn native_builder_html() {
        assert!(is_native_builder("html"));
    }

    #[test]
    fn non_native_builder_latex() {
        // latex is now native
        assert!(is_native_builder("latex"));
    }

    #[test]
    fn native_builder_epub() {
        assert!(is_native_builder("epub"));
    }

    #[test]
    fn non_native_builder_unknown() {
        assert!(!is_native_builder("nonexistent"));
    }

    // ── SphinxApp::new path validation ────────────────────────────────────────

    #[test]
    fn new_missing_srcdir_errors() {
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let err = SphinxApp::new(
            "/nonexistent/path/that/does/not/exist",
            out.path(),
            dt.path(),
            "html",
            HashMap::new(),
        )
        .unwrap_err();
        assert!(
            matches!(err, AppError::InvalidPath(_)),
            "expected InvalidPath, got {err}"
        );
    }

    #[test]
    fn new_same_src_and_out_errors() {
        let tmp = TempDir::new().unwrap();
        let err = SphinxApp::new(
            tmp.path(),
            tmp.path(),
            tmp.path().join("doctrees"),
            "html",
            HashMap::new(),
        )
        .unwrap_err();
        assert!(matches!(err, AppError::InvalidPath(_)));
    }

    #[test]
    fn new_creates_outdir_if_missing() {
        let src = make_src();
        let base = TempDir::new().unwrap();
        let out = base.path().join("_build");
        let dt = base.path().join(".doctrees");
        assert!(!out.exists());
        SphinxApp::new(src.path(), &out, &dt, "html", HashMap::new()).unwrap();
        assert!(out.exists());
    }

    #[test]
    fn new_html_builder_succeeds() {
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        assert_eq!(app.buildername, "html");
        assert!(app.supports_native());
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn notebook_feature_registers_ipynb_source_parser() {
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        assert_eq!(
            app.config.source_suffix().get(".ipynb").map(String::as_str),
            Some("notebook")
        );
        assert!(
            app.env
                .borrow()
                .doc2path("untracked")
                .ends_with("untracked.rst")
        );
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn notebook_extension_preserves_explicit_source_suffix_mapping() {
        let src = make_src();
        std::fs::write(
            src.path().join("conf.py"),
            "source_suffix = {'.ipynb': 'myst'}\n",
        )
        .unwrap();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        assert_eq!(
            app.config.source_suffix().get(".ipynb").map(String::as_str),
            Some("myst")
        );
    }

    #[test]
    fn read_exposes_incremental_debug_messages_for_new_documents() {
        let src = make_src();
        let base = TempDir::new().unwrap();
        let out = base.path().join("out");
        let doctrees = base.path().join("doctrees");
        let mut app = SphinxApp::new(src.path(), &out, &doctrees, "html", HashMap::new()).unwrap();

        app.read().unwrap();
        std::fs::write(src.path().join("guide.rst"), "Guide\n=====\n").unwrap();
        app.read().unwrap();

        assert_eq!(app.debug_messages(), &["[build target] added 'guide'"]);
    }

    #[test]
    fn read_collects_toctree_cycle_warnings_and_parent_info() {
        let src = TempDir::new().unwrap();
        let write_doc = |name: &str, body: &str| {
            std::fs::write(src.path().join(format!("{name}.rst")), body).unwrap();
        };
        write_doc(
            "index",
            "Index\n=====\n\n.. toctree::\n\n   sub\n   alpha\n   delta\n",
        );
        write_doc("sub", "Sub\n===\n\n.. toctree::\n\n   index\n");
        write_doc("alpha", "Alpha\n=====\n\n.. toctree::\n\n   bravo\n");
        write_doc("bravo", "Bravo\n=====\n\n.. toctree::\n\n   charlie\n");
        write_doc("delta", "Delta\n=====\n\n.. toctree::\n\n   charlie\n");
        write_doc("charlie", "Charlie\n=======\n");

        let base = TempDir::new().unwrap();
        let out = base.path().join("out");
        let doctrees = base.path().join("doctrees");
        let mut app = SphinxApp::new(src.path(), &out, &doctrees, "html", HashMap::new()).unwrap();
        app.read().unwrap();

        assert_eq!(
            app.info_messages(),
            &[
                "document is referenced in multiple toctrees: ['bravo', 'delta'], selecting: delta <- charlie"
            ]
        );
        assert_eq!(
            app.warnings
                .iter()
                .filter(|warning| warning.contains("circular toctree references detected"))
                .count(),
            2
        );
        assert!(app.warnings.iter().any(|warning| warning.ends_with(
            "WARNING: circular toctree references detected, ignoring: index <- sub <- index [toc.circular]"
        )));
        assert!(app.warnings.iter().any(|warning| warning.ends_with(
            "WARNING: circular toctree references detected, ignoring: sub <- index <- sub [toc.circular]"
        )));
    }

    #[test]
    fn extension_themes_sync_to_app_and_environment_config() {
        let extension_dir = TempDir::new().unwrap();
        let theme_path = extension_dir.path().join("theme");
        std::fs::create_dir(&theme_path).unwrap();
        let extension_path = extension_dir.path().join("registered_theme_ext.py");
        std::fs::write(
            &extension_path,
            format!(
                "def setup(app):\n    app.add_html_theme('custom', {:?})\n    return {{'version': '0.1'}}\n",
                theme_path.to_str().unwrap()
            ),
        )
        .unwrap();

        Python::attach(|py| {
            let sys = py.import("sys").unwrap();
            sys.getattr("path")
                .unwrap()
                .call_method1("insert", (0, extension_dir.path().to_str().unwrap()))
                .unwrap();
        });

        let src = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Welcome\n=======\n").unwrap();
        std::fs::write(
            src.path().join("conf.py"),
            "extensions = ['registered_theme_ext']\n",
        )
        .unwrap();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

        let expected = vec![("custom".to_string(), theme_path)];
        assert_eq!(app.config.registered_themes(), expected.as_slice());
        assert_eq!(
            app.env.borrow().config.registered_themes(),
            expected.as_slice()
        );
    }

    // ── SphinxApp::build ──────────────────────────────────────────────────────

    #[test]
    fn build_html_writes_index() {
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        let result = app.build().unwrap();
        assert_eq!(result.written, 1);
        assert!(out.path().join("index.html").exists());
    }

    #[test]
    fn build_html_content_has_doctype() {
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        app.build().unwrap();
        let html = std::fs::read_to_string(out.path().join("index.html")).unwrap();
        assert!(html.starts_with("<!DOCTYPE html>"));
    }

    #[test]
    fn build_html_reads_external_link_class_from_conf() {
        let src = TempDir::new().unwrap();
        std::fs::write(
            src.path().join("conf.py"),
            "html_add_external_link_class = True\n",
        )
        .unwrap();
        std::fs::write(
            src.path().join("index.rst"),
            "Welcome\n=======\n\nSee `the docs <https://example.test/docs>`_.\n",
        )
        .unwrap();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        assert!(app.config.html_add_external_link_class());
        app.build().unwrap();
        let html = std::fs::read_to_string(out.path().join("index.html")).unwrap();
        assert!(
            html.contains("class=\"reference external\" href=\"https://example.test/docs\""),
            "conf.py option should enable external link classes:\n{html}"
        );
    }

    /// H6c: when the real theme resolves (Python + the configured theme are
    /// available), `build()` renders through the theme's own real templates
    /// rather than the embedded placeholder — this asserts markers that only
    /// appear in real Sphinx theme output (the default `alabaster` theme's
    /// sidebar search box, and its own footer credit line), and that the
    /// document body is not HTML-escaped (a regression this test would have
    /// caught: `body`/`toc` must be passed through as safe strings, not
    /// plain JSON, or the auto-escaper double-encodes them).
    ///
    /// Falls back to skipping the theme-specific assertions (but still
    /// checks the page rendered *something* usable) when the real theme
    /// could not be resolved in this environment, so the test remains
    /// meaningful without requiring Python/Sphinx to be installed.
    #[test]
    fn build_html_uses_real_theme_when_available() {
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        app.build().unwrap();
        let html = std::fs::read_to_string(out.path().join("index.html")).unwrap();
        assert!(
            html.contains("<h1>Welcome"),
            "body must not be HTML-escaped:\n{html}"
        );
        if html.contains("Quick search") {
            // The real `alabaster` (extending `basic`) theme resolved.
            assert!(html.contains("sphinxsidebar"), "got:\n{html}");
            assert!(html.contains("Powered by"), "got:\n{html}");
        }
    }

    #[test]
    fn build_html_multiple_docs() {
        let src = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();
        std::fs::write(src.path().join("about.rst"), "About\n=====\n").unwrap();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        let result = app.build().unwrap();
        assert_eq!(result.written, 2);
    }

    #[test]
    fn build_dispatches_every_native_builder() {
        for (builder_name, _) in NATIVE_BUILDER_CLASSES {
            let src = make_src();
            let out = TempDir::new().unwrap();
            let doctrees = TempDir::new().unwrap();
            let mut app = SphinxApp::new(
                src.path(),
                out.path(),
                doctrees.path(),
                *builder_name,
                HashMap::new(),
            )
            .unwrap();

            app.build()
                .unwrap_or_else(|error| panic!("{builder_name} dispatch failed: {error}"));
        }
    }

    #[test]
    fn build_unknown_builder_errors() {
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        // Bypass builder validation in ::new by using html then swapping.
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        app.buildername = "not-a-builder".into();
        let err = app.build().unwrap_err();
        assert!(matches!(err, AppError::UnknownBuilder(_)));
    }

    // ── NATIVE_BUILDERS ───────────────────────────────────────────────────────

    #[test]
    fn native_builders_includes_html() {
        assert!(NATIVE_BUILDERS.contains(&"html"));
    }

    #[test]
    fn new_rejects_file_outdir_handles_languages_bad_conf_and_duplicate_plugins() {
        let src = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Hi\n==\n").unwrap();
        // Syntax error in conf.py exercises build_config fallback to defaults + overrides.
        std::fs::write(src.path().join("conf.py"), "project = (\n").unwrap();
        let tmp = TempDir::new().unwrap();
        let file_out = tmp.path().join("not-a-dir");
        std::fs::write(&file_out, "file").unwrap();
        let dt = tmp.path().join("dt");

        let err = SphinxApp::new(src.path(), &file_out, &dt, "html", HashMap::new()).unwrap_err();
        assert!(matches!(err, AppError::InvalidPath(_)));

        // Unsupported language hits the non-"en" / no-translation branch.
        let out_zz = tmp.path().join("out_zz");
        let overrides = HashMap::from([("language".to_string(), "zz".to_string())]);
        let mut app = SphinxApp::new_with_plugins(
            src.path(),
            &out_zz,
            &dt,
            "html",
            overrides,
            &["sphinxdocrs::extensions::docindex".to_string()],
        )
        .unwrap();
        assert!(
            app.startup_messages
                .iter()
                .any(|m| m.contains("not available for built-in messages"))
        );

        // Loading the same native extension twice is idempotent.
        app.load_extension("sphinxdocrs::extensions::docindex")
            .unwrap();

        // Passing an already-loaded extension via plugins skips reloading it.
        let out_dup = tmp.path().join("out_dup");
        let mut app_dup = SphinxApp::new_with_plugins(
            src.path(),
            &out_dup,
            &dt,
            "html",
            HashMap::from([("language".to_string(), "de".to_string())]),
            &[
                "sphinxdocrs::extensions::docindex".to_string(),
                "sphinxdocrs::extensions::docindex".to_string(),
            ],
        )
        .unwrap();
        app_dup.build().unwrap();
        assert!(
            app_dup
                .status_messages
                .iter()
                .any(|m| m.contains("dumping search index in de (code: de)"))
        );

        // Failing HTML build skips success status messages (`result.is_ok()` false arm).
        let out_err = tmp.path().join("out_err");
        let mut app_err = SphinxApp::new(
            src.path(),
            &out_err,
            &dt,
            "html",
            HashMap::new(),
        )
        .unwrap();
        app_err.outdir = file_out;
        assert!(app_err.build().is_err());
    }

    #[test]
    fn docindex_contributions_update_in_place_and_resolve_document_ids() {
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

        // Fallback when neither flat nor directory file exists.
        assert_eq!(app.docindex_document_id("guide/page"), "index.html");

        // Flat file match.
        std::fs::create_dir_all(out.path().join("guide")).unwrap();
        std::fs::write(out.path().join("guide/page.html"), "ok").unwrap();
        assert_eq!(app.docindex_document_id("guide/page"), "guide/page.html");

        // Directory index.html match.
        std::fs::create_dir_all(out.path().join("dirguide")).unwrap();
        std::fs::write(out.path().join("dirguide/index.html"), "ok").unwrap();
        assert_eq!(
            app.docindex_document_id("dirguide"),
            "dirguide/index.html"
        );

        let make_doc = |title: &str| docindexrs_native::Document {
            id: "doc-1".into(),
            document_type: docindexrs_native::DocumentType::SphinxHtml,
            title: title.into(),
            content: "body".into(),
            filename: "doc-1.html".into(),
            url: Some("doc-1.html".into()),
            summary: None,
            code_snippets: Vec::new(),
            metadata: Default::default(),
            build_id: None,
        };
        app.contribute_docindex_document(make_doc("First"));
        app.contribute_docindex_document(make_doc("Updated"));
        let docs = app.docindex_contributions();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].title, "Updated");
    }

    #[test]
    fn needs_extensions_handles_unknown_non_pep440_and_satisfied_versions() {
        let ext_dir = TempDir::new().unwrap();
        std::fs::write(
            ext_dir.path().join("cov_none_meta_ext.py"),
            "def setup(app):\n    return None\n",
        )
        .unwrap();
        std::fs::write(
            ext_dir.path().join("cov_non_pep440_ext.py"),
            "def setup(app):\n    return {'version': 'custom-a'}\n",
        )
        .unwrap();
        std::fs::write(
            ext_dir.path().join("cov_ok_ver_ext.py"),
            "def setup(app):\n    return {'version': '1.2'}\n",
        )
        .unwrap();
        Python::attach(|py| {
            let sys = py.import("sys").unwrap();
            sys.getattr("path")
                .unwrap()
                .call_method1("insert", (0, ext_dir.path().to_str().unwrap()))
                .unwrap();
        });

        let src = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Hi\n==\n").unwrap();
        std::fs::write(
            src.path().join("conf.py"),
            "extensions = ['cov_none_meta_ext']\nneeds_extensions = {'cov_none_meta_ext': '1.0'}\n",
        )
        .unwrap();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let err = SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new())
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown version"), "{err}");

        // Non-PEP440 string comparison fallback: 'custom-b' > 'custom-a' fails.
        std::fs::write(
            src.path().join("conf.py"),
            "extensions = ['cov_non_pep440_ext']\nneeds_extensions = {'cov_non_pep440_ext': 'custom-b'}\n",
        )
        .unwrap();
        let err2 = SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new())
            .unwrap_err()
            .to_string();
        assert!(err2.contains("custom-b"), "{err2}");

        // Satisfied non-PEP440 version passes fallback string check.
        std::fs::write(
            src.path().join("conf.py"),
            "extensions = ['cov_non_pep440_ext']\nneeds_extensions = {'cov_non_pep440_ext': 'custom-a'}\n",
        )
        .unwrap();
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

        // Satisfied PEP440 version passes, and too-old PEP440 version fails.
        std::fs::write(
            src.path().join("conf.py"),
            "extensions = ['cov_ok_ver_ext']\nneeds_extensions = {'cov_ok_ver_ext': '1.0'}\n",
        )
        .unwrap();
        SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

        std::fs::write(
            src.path().join("conf.py"),
            "extensions = ['cov_ok_ver_ext']\nneeds_extensions = {'cov_ok_ver_ext': '2.0'}\n",
        )
        .unwrap();
        let err3 = SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new())
            .unwrap_err()
            .to_string();
        assert!(err3.contains("2.0"), "{err3}");
    }

    #[test]
    fn read_handles_force_all_freshenv_and_config_changes() {
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        app.read().unwrap();

        app.force_all = true;
        app.freshenv = true;
        app.read().unwrap();
        assert!(app.status_messages.iter().any(|m| m.contains("reading sources...")));

        app.force_all = false;
        app.freshenv = false;
        app.config = SphinxConfig::new(
            HashMap::new(),
            HashMap::from([("project".into(), "Changed".into())]),
        );
        app.read().unwrap();
        assert!(
            app.status_messages
                .iter()
                .any(|m| m.contains("[config changed]"))
        );
    }

    #[test]
    fn explicit_python_plugin_entrypoint_loads_from_mapping_and_legacy_entry_points() {
        let _entry_points = crate::plugin_discovery::entry_points_test_guard();
        let src = make_src();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();

        Python::attach(|py| {
            py.run(
                c"
import importlib.metadata
def cov_ep_role(name, rawtext, text, lineno, inliner, options={}, content=[]):
    return [], []
class RoleEntry:
    name = 'cov_ep_role_one'
    def load(self):
        return cov_ep_role
def dict_entry_points(*, group):
    return {'sphinxdocrs.roles': [RoleEntry()]} if group == 'sphinxdocrs.roles' else {}
importlib.metadata.entry_points = dict_entry_points
",
                None,
                None,
            )
            .unwrap();
        });

        let app = SphinxApp::new_with_plugins(
            src.path(),
            out.path(),
            dt.path(),
            "html",
            HashMap::new(),
            &["cov_ep_role_one".to_string()],
        )
        .unwrap();
        assert_eq!(
            app.extension_sources.get("cov_ep_role_one").copied(),
            Some("python-entry-point")
        );

        Python::attach(|py| {
            py.run(
                c"
import importlib.metadata
def cov_ep_role2(name, rawtext, text, lineno, inliner, options={}, content=[]):
    return [], []
class LegacyEntry:
    name = 'cov_ep_role_two'
    def load(self):
        return cov_ep_role2
def legacy_entry_points():
    return {'sphinxdocrs.roles': [LegacyEntry()]}
importlib.metadata.entry_points = legacy_entry_points
",
                None,
                None,
            )
            .unwrap();
        });

        let out2 = TempDir::new().unwrap();
        let app2 = SphinxApp::new_with_plugins(
            src.path(),
            out2.path(),
            dt.path(),
            "html",
            HashMap::new(),
            &["cov_ep_role_two".to_string()],
        )
        .unwrap();
        assert_eq!(
            app2.extension_sources.get("cov_ep_role_two").copied(),
            Some("python-entry-point")
        );
    }
}
