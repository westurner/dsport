//! `sphinxdocrs::registry` — Rust port of `sphinx.registry.SphinxComponentRegistry`.
//!
//! Covers the pure data-structure and P3 introspection/asset registration
//! maps:
//!
//! * Source suffix / parser registration (`add_source_suffix`,
//!   `add_source_parser`, `get_source_parser`, `get_source_parsers`).
//! * Transform / post-transform lists.
//! * Asset registration: CSS files, JS files, static directories.
//! * LaTeX package management.
//! * HTML theme registration.
//! * Builder, domain, directive, role, object-type, node (`add_node`),
//!   translator, and HTML math-renderer maps.
//!
//! **Deferred**: `translation_handlers` and `enumerable_nodes` maps;
//! dynamic factory methods (`create_source_parser`, `create_builder`,
//! `create_domains`) — `SphinxApp` currently constructs native builders,
//! domains, and parsers directly rather than instantiating Python classes from
//! registry maps; and app-facing Python extension registration in
//! [`crate::app_facade::PyAppFacade`] (`add_directive`, `add_role`,
//! `add_domain`, `add_builder`, `add_node`, `add_post_transform`, and
//! `add_autodocumenter` remain no-op stubs). 
//! Note that [`SphinxComponentRegistry::directives`],
//! [`SphinxComponentRegistry::roles`], and
//! [`SphinxComponentRegistry::object_types`] are bookkeeping-only maps, while
//! runtime extension loading lives in [`crate::application::SphinxApp::load_extension`].
//!
//! The Rust `source_parsers` map stores **parser class names** (`String`)
//! rather than Python class objects; native parser dispatch maps configured
//! filetypes such as `"restructuredtext"` and `"myst"` in
//! [`crate::environment::BuildEnvironment`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

// ── errors ────────────────────────────────────────────────────────────────────

/// Errors raised by registry operations.
///
/// Mirrors the `sphinx.errors.ExtensionError` / `SphinxError` surface seen
/// from `SphinxComponentRegistry`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    /// A registration attempted to overwrite an existing entry without the
    /// `override` flag — matches upstream `ExtensionError` messages.
    #[error("{0}")]
    Duplicate(String),
    /// A look-up failed because the key was never registered.
    #[error("{0}")]
    NotFound(String),
    /// A warning-level event (not fatal — upstream logs a `logger.warning`).
    #[error("{0}")]
    Warning(String),
}

// ── CSS / JS asset records ────────────────────────────────────────────────────

/// A single CSS file entry: `(filename, attributes)`.
///
/// Mirrors upstream `css_files: list[tuple[str, dict[str, Any]]]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssFile {
    pub filename: String,
    pub attributes: HashMap<String, String>,
}

/// A single JS file entry: `(filename, attributes)`.
///
/// Mirrors upstream `js_files: list[tuple[str | None, dict[str, Any]]]`.
/// The filename may be `None` for inline script entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsFile {
    pub filename: Option<String>,
    pub attributes: HashMap<String, String>,
}

// ── SphinxComponentRegistry ───────────────────────────────────────────────────

/// Shared handle to a [`SphinxComponentRegistry`] — mirrors the
/// `Rc<RefCell<_>>` sharing pattern `crate::app_events::SharedEvents` and
/// `crate::app_facade::SharedConfig`/`SharedAssets` already use: one
/// instance lives on `SphinxApp` for the whole build and is cloned (cheap
/// `Rc` clone, same backing registry) into every
/// [`crate::app_facade::PyAppFacade`] constructed for that app, so
/// `app.add_builder`/`app.add_domain`/`app.add_html_theme`/
/// `app.add_post_transform` calls made by a Python extension's
/// `setup(app)` mutate the exact same registry `SphinxApp` itself
/// consults (e.g. via [`SphinxComponentRegistry::get_builder`]).
pub type SharedRegistry = Rc<RefCell<SphinxComponentRegistry>>;

/// Rust port of `sphinx.registry.SphinxComponentRegistry` — P2 subset.
///
/// All fields are plain Rust types so this struct can be created without
/// an active Python interpreter.
#[derive(Debug, Default)]
pub struct SphinxComponentRegistry {
    // ── source suffix / parser ───────────────────────────────────────────────
    /// Maps file suffix (e.g. `".rst"`) to filetype string
    /// (e.g. `"restructuredtext"`).
    ///
    /// Mirrors `source_suffix: dict[str, str]`.
    pub source_suffix: HashMap<String, String>,

    /// Maps filetype string to parser class name.
    ///
    /// In Python this stores the actual `type[Parser]` object.  In the P2
    /// Rust port we store the fully-qualified class name
    /// (e.g. `"sphinx.parsers.RSTParser"`) and resolve it via PyO3 in P3.
    ///
    /// Mirrors `source_parsers: dict[str, type[Parser]]`.
    pub source_parsers: HashMap<String, String>,

    // ── transforms ───────────────────────────────────────────────────────────
    /// Additional transforms — ordered list of transform class names.
    ///
    /// Mirrors `transforms: list[type[Transform]]`.
    pub transforms: Vec<String>,

    /// Post-transforms — applied after the builder's writing phase.
    ///
    /// Mirrors `post_transforms: list[type[Transform]]`.
    pub post_transforms: Vec<String>,

    // ── HTML / JS / CSS assets ────────────────────────────────────────────────
    /// CSS files added by extensions.
    pub css_files: Vec<CssFile>,

    /// JS files added by extensions.
    pub js_files: Vec<JsFile>,

    /// Static source directories registered by extensions.
    pub static_dirs: Vec<PathBuf>,

    // ── LaTeX packages ────────────────────────────────────────────────────────
    /// LaTeX packages added before `hyperref`.
    ///
    /// Each entry is `(package_name, options_string | None)`.
    pub latex_packages: Vec<(String, Option<String>)>,

    /// LaTeX packages added after `hyperref`.
    pub latex_packages_after_hyperref: Vec<(String, Option<String>)>,

    // ── HTML themes ───────────────────────────────────────────────────────────
    /// HTML themes: name → filesystem path.
    ///
    /// Mirrors `html_themes: dict[str, str]`.
    pub html_themes: HashMap<String, PathBuf>,

    /// HTML theme names in their first-registration order.
    html_theme_order: Vec<String>,

    // ── P3 additions ─────────────────────────────────────────────────────────
    /// Builders: name → class name string.
    ///
    /// Mirrors `builders: dict[str, type[Builder]]`.
    pub builders: HashMap<String, String>,

    /// Domains: name → class name string.
    ///
    /// Mirrors `domains: dict[str, type[Domain]]`.
    pub domains: HashMap<String, String>,

    /// Directives registered via `Sphinx.add_directive` (name → the
    /// directive class's `__name__`). **Accepted deviation:** bookkeeping
    /// only — this makes a custom directive *discoverable* by name, but
    /// `docutilsrs`'s parser doesn't consult this map at parse time (its
    /// own directive dispatch is a separate hardcoded match); a document
    /// using the directive still needs to go through
    /// `docutilsrs::plugins::register_directive`'s simpler
    /// `(args, body) -> str` callable bridge for actual parse-time
    /// execution, not this registry.
    pub directives: HashMap<String, String>,

    /// Roles registered via `Sphinx.add_role`/`Sphinx.add_generic_role`
    /// (name → the role callable's `__name__`). Same accepted deviation as
    /// [`directives`](Self::directives) — bookkeeping only, no parse-time
    /// execution hook (`docutilsrs::roles` only models canonical role
    /// *names*, not arbitrary rendering callables).
    pub roles: HashMap<String, String>,

    /// Object types registered via `Sphinx.add_object_type(directivename,
    /// rolename, ...)` (directive name → role name). Same accepted
    /// deviation as [`directives`](Self::directives)/[`roles`](Self::roles)
    /// — bookkeeping only, no domain object-description rendering hook
    /// (there is no generic "std domain object type" renderer in
    /// `docutilsrs`/`sphinxdocrs` yet for this to drive).
    pub object_types: HashMap<String, String>,

    /// Extension nodes registered via `Sphinx.add_node` (ADR 0006):
    /// registering class's `__name__` → the list of builder *formats*
    /// (`"html"`, `"latex"`, ...) it registered a visit/depart pair for.
    /// **Unlike [`directives`](Self::directives)/[`roles`](Self::roles),
    /// this one is not bookkeeping-only** — the real visit/depart
    /// callables backing each entry live in
    /// `docutilsrs::plugins`'s `(class_name, format)`-keyed registry
    /// (populated by the same `add_node` call that populates this map),
    /// and every native writer consults that registry directly at
    /// render time via `NodeKind::Extension`. This map exists purely for
    /// discoverability/introspection (`app.registry.nodes`-shaped
    /// queries), mirroring `directives`/`roles`'s shape for consistency.
    pub nodes: HashMap<String, Vec<String>>,

    /// Translators: builder name → translator class name.
    ///
    /// Mirrors `translators: dict[str, type[SphinxTranslator]]`.
    pub translators: HashMap<String, String>,

    /// HTML math renderers: name → (inline_visit_fn, block_visit_fn).
    ///
    /// Mirrors `html_math_renderers: dict[str, tuple[...]]`.
    pub html_math_renderers: HashMap<String, (String, String)>,
}

impl SphinxComponentRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    // ── source suffix ─────────────────────────────────────────────────────────

    /// Register a source-file suffix mapping.
    ///
    /// Mirrors `SphinxComponentRegistry.add_source_suffix(suffix, filetype, override)`.
    ///
    /// # Errors
    /// Returns `RegistryError::Duplicate` when `suffix` is already registered
    /// and `override_` is `false`.
    pub fn add_source_suffix(
        &mut self,
        suffix: impl Into<String>,
        filetype: impl Into<String>,
        override_: bool,
    ) -> Result<(), RegistryError> {
        let suffix = suffix.into();
        let filetype = filetype.into();
        if self.source_suffix.contains_key(&suffix) && !override_ {
            return Err(RegistryError::Duplicate(format!(
                "source_suffix {suffix:?} is already registered"
            )));
        }
        self.source_suffix.insert(suffix, filetype);
        Ok(())
    }

    // ── source parser ─────────────────────────────────────────────────────────

    /// Register a parser for one or more file types.
    ///
    /// In Python, `add_source_parser(ParserClass)` reads `ParserClass.supported`
    /// to get the list of supported filetypes.  In this Rust P2 port the caller
    /// supplies the filetypes explicitly (since we don't load Python classes).
    ///
    /// Mirrors `SphinxComponentRegistry.add_source_parser(parser, override)`.
    ///
    /// # Errors
    /// Returns `RegistryError::Duplicate` if any filetype is already registered
    /// and `override_` is `false`.
    pub fn add_source_parser(
        &mut self,
        parser_name: impl Into<String>,
        filetypes: &[impl AsRef<str>],
        override_: bool,
    ) -> Result<(), RegistryError> {
        let parser_name = parser_name.into();
        for ft in filetypes {
            let ft = ft.as_ref();
            if self.source_parsers.contains_key(ft) && !override_ {
                return Err(RegistryError::Duplicate(format!(
                    "source_parser for {ft:?} is already registered"
                )));
            }
            self.source_parsers
                .insert(ft.to_string(), parser_name.clone());
        }
        Ok(())
    }

    /// Look up the parser class name for a given filetype.
    ///
    /// Mirrors `SphinxComponentRegistry.get_source_parser(filetype)`.
    ///
    /// # Errors
    /// Returns `RegistryError::NotFound` when no parser is registered.
    pub fn get_source_parser(&self, filetype: &str) -> Result<&str, RegistryError> {
        self.source_parsers
            .get(filetype)
            .map(String::as_str)
            .ok_or_else(|| {
                RegistryError::NotFound(format!("Source parser for {filetype} not registered"))
            })
    }

    /// Return a reference to the full source-parser map.
    ///
    /// Mirrors `SphinxComponentRegistry.get_source_parsers()`.
    pub fn get_source_parsers(&self) -> &HashMap<String, String> {
        &self.source_parsers
    }

    // ── transforms ────────────────────────────────────────────────────────────

    /// Append a transform to the transform list.
    ///
    /// Mirrors `SphinxComponentRegistry.add_transform(transform)`.
    pub fn add_transform(&mut self, transform_name: impl Into<String>) {
        self.transforms.push(transform_name.into());
    }

    /// Return a slice of registered transform class names.
    ///
    /// Mirrors `SphinxComponentRegistry.get_transforms()`.
    pub fn get_transforms(&self) -> &[String] {
        &self.transforms
    }

    /// Append a post-transform to the post-transform list.
    ///
    /// Mirrors `SphinxComponentRegistry.add_post_transform(transform)`.
    pub fn add_post_transform(&mut self, transform_name: impl Into<String>) {
        self.post_transforms.push(transform_name.into());
    }

    /// Return a slice of registered post-transform class names.
    ///
    /// Mirrors `SphinxComponentRegistry.get_post_transforms()`.
    pub fn get_post_transforms(&self) -> &[String] {
        &self.post_transforms
    }

    // ── CSS / JS / static assets ──────────────────────────────────────────────

    /// Add a CSS file.
    ///
    /// `attributes` is a `key → value` map of HTML `<link>` attributes
    /// (e.g. `{"media": "print"}`).
    ///
    /// Mirrors `SphinxComponentRegistry.add_css_files(filename, **attributes)`.
    pub fn add_css_file(
        &mut self,
        filename: impl Into<String>,
        attributes: HashMap<String, String>,
    ) {
        self.css_files.push(CssFile {
            filename: filename.into(),
            attributes,
        });
    }

    /// Add a JS file.
    ///
    /// `filename` may be `None` for an inline script blob (matches upstream
    /// `js_files: list[tuple[str | None, dict]]`).
    ///
    /// Mirrors `SphinxComponentRegistry.add_js_file(filename, **attributes)`.
    pub fn add_js_file(
        &mut self,
        filename: Option<impl Into<String>>,
        attributes: HashMap<String, String>,
    ) {
        self.js_files.push(JsFile {
            filename: filename.map(Into::into),
            attributes,
        });
    }

    /// Register a static source directory.
    ///
    /// Mirrors `SphinxComponentRegistry.add_static_dir(path)`.
    pub fn add_static_dir(&mut self, path: impl Into<PathBuf>) {
        self.static_dirs.push(path.into());
    }

    // ── LaTeX packages ────────────────────────────────────────────────────────

    /// Return `true` if a LaTeX package with `name` has already been added
    /// (in either the normal or after-hyperref list).
    ///
    /// Mirrors `SphinxComponentRegistry.has_latex_package(name)`.
    pub fn has_latex_package(&self, name: &str) -> bool {
        self.latex_packages
            .iter()
            .chain(&self.latex_packages_after_hyperref)
            .any(|(n, _)| n == name)
    }

    /// Register a LaTeX package.
    ///
    /// Logs a `RegistryError::Warning` (non-fatal) if the package is already
    /// present — matches upstream `logger.warning`.  The warning is returned
    /// so callers can forward it to a log sink; it is not an error.
    ///
    /// Mirrors `SphinxComponentRegistry.add_latex_package(name, options, after_hyperref)`.
    pub fn add_latex_package(
        &mut self,
        name: impl Into<String>,
        options: Option<impl Into<String>>,
        after_hyperref: bool,
    ) -> Option<RegistryError> {
        let name = name.into();
        let options = options.map(Into::into);
        let warn = if self.has_latex_package(&name) {
            Some(RegistryError::Warning(format!(
                "latex package {name:?} already included"
            )))
        } else {
            None
        };
        if after_hyperref {
            self.latex_packages_after_hyperref.push((name, options));
        } else {
            self.latex_packages.push((name, options));
        }
        warn
    }

    // ── HTML themes ───────────────────────────────────────────────────────────

    /// Register an HTML theme.
    ///
    /// Mirrors `SphinxComponentRegistry.add_html_theme(name, theme_path)`.
    pub fn add_html_theme(&mut self, name: impl Into<String>, theme_path: impl Into<PathBuf>) {
        let name = name.into();
        if !self.html_themes.contains_key(&name) {
            self.html_theme_order.push(name.clone());
        }
        self.html_themes.insert(name, theme_path.into());
    }

    /// Return registered HTML themes in their registration order.
    pub fn get_html_themes(&self) -> Vec<(String, PathBuf)> {
        self.html_theme_order
            .iter()
            .filter_map(|name| {
                self.html_themes
                    .get(name)
                    .map(|path| (name.clone(), path.clone()))
            })
            .collect()
    }

    // ── P3 additions: builders / domains / translators / math renderers ───────

    /// Register a builder class name for a given builder name.
    ///
    /// Mirrors `SphinxComponentRegistry.add_builder(builder)` — stores the
    /// class name string; resolves to a Python/Rust class at build time.
    pub fn add_builder(&mut self, name: impl Into<String>, class_name: impl Into<String>) {
        self.builders.insert(name.into(), class_name.into());
    }

    /// Return the registered builder class name for `name`, if any.
    pub fn get_builder(&self, name: &str) -> Option<&str> {
        self.builders.get(name).map(String::as_str)
    }

    /// Return `true` if a builder with `name` is registered.
    pub fn has_builder(&self, name: &str) -> bool {
        self.builders.contains_key(name)
    }

    /// Register a domain class name.
    ///
    /// Mirrors `SphinxComponentRegistry.add_domain(domain)`.
    pub fn add_domain(&mut self, name: impl Into<String>, class_name: impl Into<String>) {
        self.domains.insert(name.into(), class_name.into());
    }

    /// Return the registered domain class name for `name`, if any.
    pub fn get_domain(&self, name: &str) -> Option<&str> {
        self.domains.get(name).map(String::as_str)
    }

    /// Return `true` if a domain with `name` is registered.
    pub fn has_domain(&self, name: &str) -> bool {
        self.domains.contains_key(name)
    }

    /// Register a directive class name.
    ///
    /// Mirrors `SphinxComponentRegistry.add_directive(name, cls)`. See
    /// [`directives`](Self::directives)'s doc comment for the accepted
    /// deviation.
    pub fn add_directive(&mut self, name: impl Into<String>, class_name: impl Into<String>) {
        self.directives.insert(name.into(), class_name.into());
    }

    /// Return the registered directive class name for `name`, if any.
    pub fn get_directive(&self, name: &str) -> Option<&str> {
        self.directives.get(name).map(String::as_str)
    }

    /// Return `true` if a directive with `name` is registered.
    pub fn has_directive(&self, name: &str) -> bool {
        self.directives.contains_key(name)
    }

    /// Register a role callable's name.
    ///
    /// Mirrors `SphinxComponentRegistry.add_role(name, role)`. See
    /// [`roles`](Self::roles)'s doc comment for the accepted deviation.
    pub fn add_role(&mut self, name: impl Into<String>, class_name: impl Into<String>) {
        self.roles.insert(name.into(), class_name.into());
    }

    /// Return the registered role callable's name for `name`, if any.
    pub fn get_role(&self, name: &str) -> Option<&str> {
        self.roles.get(name).map(String::as_str)
    }

    /// Return `true` if a role with `name` is registered.
    pub fn has_role(&self, name: &str) -> bool {
        self.roles.contains_key(name)
    }

    /// Register an object type's directive → role name mapping.
    ///
    /// Mirrors `SphinxComponentRegistry.add_object_type(directivename,
    /// rolename, ...)`. See [`object_types`](Self::object_types)'s doc
    /// comment for the accepted deviation.
    pub fn add_object_type(
        &mut self,
        directivename: impl Into<String>,
        rolename: impl Into<String>,
    ) {
        self.object_types
            .insert(directivename.into(), rolename.into());
    }

    /// Return `true` if an object type with `directivename` is registered.
    pub fn has_object_type(&self, directivename: &str) -> bool {
        self.object_types.contains_key(directivename)
    }

    /// Record that `class_name` registered a visit/depart pair for
    /// `format` (ADR 0006). Idempotent: registering the same
    /// `(class_name, format)` pair twice does not duplicate the entry.
    pub fn add_node(&mut self, class_name: impl Into<String>, format: impl Into<String>) {
        let formats = self.nodes.entry(class_name.into()).or_default();
        let format = format.into();
        if !formats.contains(&format) {
            formats.push(format);
        }
    }

    /// Return the list of builder formats `class_name` registered a
    /// visit/depart pair for, if any.
    pub fn get_node_formats(&self, class_name: &str) -> Option<&[String]> {
        self.nodes.get(class_name).map(Vec::as_slice)
    }

    /// Return `true` if any node class named `class_name` is registered.
    pub fn has_node(&self, class_name: &str) -> bool {
        self.nodes.contains_key(class_name)
    }

    /// Register a translator class name for a given builder.
    ///
    /// Mirrors `SphinxComponentRegistry.add_translator(name, translator)`.
    pub fn add_translator(
        &mut self,
        builder_name: impl Into<String>,
        translator_class: impl Into<String>,
    ) {
        self.translators
            .insert(builder_name.into(), translator_class.into());
    }

    /// Return the translator class name for `builder_name`, if any.
    pub fn get_translator(&self, builder_name: &str) -> Option<&str> {
        self.translators.get(builder_name).map(String::as_str)
    }

    /// Register an HTML math renderer.
    ///
    /// Mirrors `SphinxComponentRegistry.add_html_math_renderer(name, ...)`.
    pub fn add_html_math_renderer(
        &mut self,
        name: impl Into<String>,
        inline_visit: impl Into<String>,
        block_visit: impl Into<String>,
    ) {
        self.html_math_renderers
            .insert(name.into(), (inline_visit.into(), block_visit.into()));
    }

    /// Return `true` if an HTML math renderer with `name` is registered.
    pub fn has_html_math_renderer(&self, name: &str) -> bool {
        self.html_math_renderers.contains_key(name)
    }
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn reg() -> SphinxComponentRegistry {
        SphinxComponentRegistry::new()
    }

    // ── source_suffix ─────────────────────────────────────────────────────────

    #[test]
    fn add_source_suffix_basic() {
        let mut r = reg();
        r.add_source_suffix(".rst", "restructuredtext", false)
            .unwrap();
        assert_eq!(r.source_suffix[".rst"], "restructuredtext");
    }

    #[test]
    fn add_source_suffix_duplicate_errors() {
        let mut r = reg();
        r.add_source_suffix(".rst", "restructuredtext", false)
            .unwrap();
        let err = r.add_source_suffix(".rst", "other", false).unwrap_err();
        assert!(matches!(err, RegistryError::Duplicate(_)));
        assert!(err.to_string().contains(".rst"));
    }

    #[test]
    fn add_source_suffix_override_replaces() {
        let mut r = reg();
        r.add_source_suffix(".rst", "restructuredtext", false)
            .unwrap();
        r.add_source_suffix(".rst", "myst", true).unwrap();
        assert_eq!(r.source_suffix[".rst"], "myst");
    }

    #[test]
    fn add_source_suffix_multiple_distinct() {
        let mut r = reg();
        r.add_source_suffix(".rst", "restructuredtext", false)
            .unwrap();
        r.add_source_suffix(".md", "myst", false).unwrap();
        assert_eq!(r.source_suffix.len(), 2);
    }

    // ── source_parser ─────────────────────────────────────────────────────────

    #[test]
    fn add_get_source_parser_basic() {
        let mut r = reg();
        r.add_source_parser("sphinx.parsers.RSTParser", &["restructuredtext"], false)
            .unwrap();
        assert_eq!(
            r.get_source_parser("restructuredtext").unwrap(),
            "sphinx.parsers.RSTParser"
        );
    }

    #[test]
    fn add_source_parser_multiple_filetypes() {
        let mut r = reg();
        r.add_source_parser("myst_parser.mdit.Parser", &["myst", "markdown"], false)
            .unwrap();
        assert_eq!(
            r.get_source_parser("myst").unwrap(),
            "myst_parser.mdit.Parser"
        );
        assert_eq!(
            r.get_source_parser("markdown").unwrap(),
            "myst_parser.mdit.Parser"
        );
    }

    #[test]
    fn add_source_parser_duplicate_errors() {
        let mut r = reg();
        r.add_source_parser("sphinx.parsers.RSTParser", &["restructuredtext"], false)
            .unwrap();
        let err = r
            .add_source_parser("other.Parser", &["restructuredtext"], false)
            .unwrap_err();
        assert!(matches!(err, RegistryError::Duplicate(_)));
    }

    #[test]
    fn add_source_parser_override_replaces() {
        let mut r = reg();
        r.add_source_parser("sphinx.parsers.RSTParser", &["restructuredtext"], false)
            .unwrap();
        r.add_source_parser("custom.Parser", &["restructuredtext"], true)
            .unwrap();
        assert_eq!(
            r.get_source_parser("restructuredtext").unwrap(),
            "custom.Parser"
        );
    }

    #[test]
    fn get_source_parser_not_found() {
        let r = reg();
        let err = r.get_source_parser("notype").unwrap_err();
        assert!(matches!(err, RegistryError::NotFound(_)));
        assert!(err.to_string().contains("notype"));
    }

    #[test]
    fn get_source_parsers_returns_map() {
        let mut r = reg();
        r.add_source_parser("sphinx.parsers.RSTParser", &["restructuredtext"], false)
            .unwrap();
        let parsers = r.get_source_parsers();
        assert!(parsers.contains_key("restructuredtext"));
    }

    // ── transforms ───────────────────────────────────────────────────────────

    #[test]
    fn add_get_transforms() {
        let mut r = reg();
        assert!(r.get_transforms().is_empty());
        r.add_transform("sphinx.transforms.compact_bullet_list.RefOnlyBulletListTransform");
        r.add_transform("sphinx.transforms.i18n.Locale");
        let ts = r.get_transforms();
        assert_eq!(ts.len(), 2);
        assert!(ts[0].contains("RefOnly"));
        assert!(ts[1].contains("Locale"));
    }

    #[test]
    fn add_get_post_transforms() {
        let mut r = reg();
        assert!(r.get_post_transforms().is_empty());
        r.add_post_transform("sphinx.transforms.post_transforms.images.ImageConverter");
        let pts = r.get_post_transforms();
        assert_eq!(pts.len(), 1);
        assert!(pts[0].contains("ImageConverter"));
    }

    #[test]
    fn transforms_and_post_transforms_are_independent() {
        let mut r = reg();
        r.add_transform("MyTransform");
        r.add_post_transform("MyPostTransform");
        assert_eq!(r.get_transforms().len(), 1);
        assert_eq!(r.get_post_transforms().len(), 1);
        assert_ne!(r.get_transforms()[0], r.get_post_transforms()[0]);
    }

    // ── CSS / JS / static assets ──────────────────────────────────────────────

    #[test]
    fn add_css_file() {
        let mut r = reg();
        r.add_css_file("custom.css", HashMap::new());
        assert_eq!(r.css_files.len(), 1);
        assert_eq!(r.css_files[0].filename, "custom.css");
    }

    #[test]
    fn add_css_file_with_attributes() {
        let mut r = reg();
        let attrs = HashMap::from([("media".to_string(), "print".to_string())]);
        r.add_css_file("print.css", attrs.clone());
        assert_eq!(r.css_files[0].attributes, attrs);
    }

    #[test]
    fn add_js_file_named() {
        let mut r = reg();
        r.add_js_file(Some("custom.js"), HashMap::new());
        assert_eq!(r.js_files[0].filename, Some("custom.js".to_string()));
    }

    #[test]
    fn add_js_file_none_filename() {
        let mut r = reg();
        r.add_js_file(None::<&str>, HashMap::new());
        assert_eq!(r.js_files[0].filename, None);
    }

    #[test]
    fn add_static_dir() {
        let mut r = reg();
        r.add_static_dir("/ext/static");
        assert_eq!(r.static_dirs.len(), 1);
        assert_eq!(r.static_dirs[0], PathBuf::from("/ext/static"));
    }

    // ── LaTeX packages ────────────────────────────────────────────────────────

    #[test]
    fn add_latex_package_basic() {
        let mut r = reg();
        let warn = r.add_latex_package("amsmath", None::<&str>, false);
        assert!(warn.is_none());
        assert!(r.has_latex_package("amsmath"));
        assert_eq!(r.latex_packages[0], ("amsmath".to_string(), None));
    }

    #[test]
    fn add_latex_package_with_options() {
        let mut r = reg();
        r.add_latex_package("geometry", Some("margin=1in"), false);
        assert_eq!(
            r.latex_packages[0],
            ("geometry".to_string(), Some("margin=1in".to_string()))
        );
    }

    #[test]
    fn add_latex_package_after_hyperref() {
        let mut r = reg();
        r.add_latex_package("hyperref", None::<&str>, false);
        r.add_latex_package("bookmark", None::<&str>, true);
        assert_eq!(r.latex_packages.len(), 1);
        assert_eq!(r.latex_packages_after_hyperref.len(), 1);
        assert_eq!(r.latex_packages_after_hyperref[0].0, "bookmark");
    }

    #[test]
    fn add_latex_package_duplicate_warns() {
        let mut r = reg();
        r.add_latex_package("amsmath", None::<&str>, false);
        let warn = r.add_latex_package("amsmath", None::<&str>, false);
        assert!(warn.is_some());
        assert!(matches!(warn.unwrap(), RegistryError::Warning(_)));
        // Both entries present (upstream does not deduplicate)
        assert_eq!(r.latex_packages.len(), 2);
    }

    #[test]
    fn has_latex_package_false_when_absent() {
        let r = reg();
        assert!(!r.has_latex_package("nonexistent"));
    }

    #[test]
    fn has_latex_package_true_after_hyperref() {
        let mut r = reg();
        r.add_latex_package("bookmark", None::<&str>, true);
        assert!(r.has_latex_package("bookmark"));
    }

    // ── HTML themes ───────────────────────────────────────────────────────────

    #[test]
    fn add_html_theme() {
        let mut r = reg();
        r.add_html_theme("mytheme", "/ext/themes/mytheme");
        assert_eq!(
            r.html_themes["mytheme"],
            PathBuf::from("/ext/themes/mytheme")
        );
    }

    #[test]
    fn add_html_theme_replaces() {
        let mut r = reg();
        r.add_html_theme("t", "/old");
        r.add_html_theme("t", "/new");
        assert_eq!(r.html_themes["t"], PathBuf::from("/new"));
    }

    // ── Default / new ────────────────────────────────────────────────────────

    #[test]
    fn new_registry_is_empty() {
        let r = SphinxComponentRegistry::new();
        assert!(r.source_suffix.is_empty());
        assert!(r.source_parsers.is_empty());
        assert!(r.transforms.is_empty());
        assert!(r.post_transforms.is_empty());
        assert!(r.css_files.is_empty());
        assert!(r.js_files.is_empty());
        assert!(r.static_dirs.is_empty());
        assert!(r.latex_packages.is_empty());
        assert!(r.latex_packages_after_hyperref.is_empty());
        assert!(r.html_themes.is_empty());
        // P3 additions
        assert!(r.builders.is_empty());
        assert!(r.domains.is_empty());
        assert!(r.translators.is_empty());
        assert!(r.html_math_renderers.is_empty());
    }

    // ── P3 registry methods ───────────────────────────────────────────────────

    #[test]
    fn add_and_get_builder() {
        let mut r = SphinxComponentRegistry::new();
        r.add_builder("html", "sphinx.builders.html.StandaloneReader");
        assert!(r.has_builder("html"));
        assert_eq!(
            r.get_builder("html"),
            Some("sphinx.builders.html.StandaloneReader")
        );
        assert!(!r.has_builder("latex"));
    }

    #[test]
    fn add_and_get_domain() {
        let mut r = SphinxComponentRegistry::new();
        r.add_domain("py", "sphinx.domains.python.PythonDomain");
        assert!(r.has_domain("py"));
        assert_eq!(
            r.get_domain("py"),
            Some("sphinx.domains.python.PythonDomain")
        );
        assert!(!r.has_domain("c"));
    }

    #[test]
    fn add_and_get_translator() {
        let mut r = SphinxComponentRegistry::new();
        r.add_translator("html", "sphinx.writers.html5.HTML5Translator");
        assert_eq!(
            r.get_translator("html"),
            Some("sphinx.writers.html5.HTML5Translator")
        );
        assert!(r.get_translator("latex").is_none());
    }

    #[test]
    fn add_html_math_renderer() {
        let mut r = SphinxComponentRegistry::new();
        r.add_html_math_renderer("mathjax", "visit_math_mathjax", "visit_displaymath_mathjax");
        assert!(r.has_html_math_renderer("mathjax"));
        assert!(!r.has_html_math_renderer("imgmath"));
        let (inline, block) = r.html_math_renderers.get("mathjax").unwrap();
        assert_eq!(inline, "visit_math_mathjax");
        assert_eq!(block, "visit_displaymath_mathjax");
    }
}
