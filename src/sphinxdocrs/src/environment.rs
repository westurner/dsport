//! `sphinxdocrs::environment` — Rust port of `sphinx.environment`.
//!
//! `BuildEnvironment` is the global state accumulator that tracks all parsed
//! documents, metadata, doctrees, domain inventories, and incremental cache
//! state for a Sphinx build.
//!
//! ## What is ported
//!
//! | upstream attribute / method | Rust target | notes |
//! | --- | --- | --- |
//! | `all_docs` | [`BuildEnvironment::all_docs`] | docname → read-time μs |
//! | `dependencies` | [`BuildEnvironment::dependencies`] | docname → dep file set |
//! | `included` | [`BuildEnvironment::included`] | docname → included docnames |
//! | `reread_always` | [`BuildEnvironment::reread_always`] | force-reread docnames |
//! | `metadata` | [`BuildEnvironment::metadata`] | docname → metadata dict |
//! | `titles` | [`BuildEnvironment::titles`] | docname → title text |
//! | `longtitles` | [`BuildEnvironment::longtitles`] | docname → override title |
//! | `toc_num_entries` | [`BuildEnvironment::toc_num_entries`] | docname → entry count |
//! | `toc_secnumbers` | [`BuildEnvironment::toc_secnumbers`] | section numbering |
//! | `toctree_includes` | [`BuildEnvironment::toctree_includes`] | docname → includes |
//! | `files_to_rebuild` | [`BuildEnvironment::files_to_rebuild`] | rebuild dependents |
//! | `glob_toctrees` | [`BuildEnvironment::glob_toctrees`] | docnames with :glob: |
//! | `numbered_toctrees` | [`BuildEnvironment::numbered_toctrees`] | :numbered: docnames |
//! | `domaindata` + typed domains | `std_domain`, `rst_domain`, `py_domain`, `js_domain`, `c_domain`, `cpp_domain`, `rust_domain`, `lean_domain` | concrete domain fields + persistence |
//! | `temp_data` | [`BuildEnvironment::temp_data`] | per-read scratch space |
//! | `ref_context` | [`BuildEnvironment::ref_context`] | cross-ref context |
//! | `config_status` | [`BuildEnvironment::config_status`] | config change state |
//! | `settings` | [`BuildEnvironment::settings`] | docutils settings |
//! | `srcdir` | [`BuildEnvironment::srcdir`] | source directory |
//! | `doctreedir` | [`BuildEnvironment::doctreedir`] | doctree directory |
//! | `find_files` | [`BuildEnvironment::find_files`] | source discovery |
//! | `read_all` | [`BuildEnvironment::read_docs`] | two-phase reads |
//! | `get_outdated` | [`BuildEnvironment::get_outdated`] | incremental persistence |
//! | `get_doctree` | [`BuildEnvironment::get_doctree`] | doctree store |
//! | `resolve_references` | [`BuildEnvironment::resolve_references`], [`BuildEnvironment::resolve_xref_nodes`] | in-place xref/toctree/intersphinx resolution |
//!
//! **Deferred**: `missing-reference` / `warn-missing-reference` event callbacks and a
//! universal `doctree-resolved` hook; `numfig` / per-section heading numbering
//! and `:glob:` / `:includehidden:` toctree filtering (**H5c/H5d**); doctree
//! UID versioning integration during reads (**H8e**); parallel read sharding
//! (**H8d**); and full Sphinx i18n translation transforms.

use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) fn read_source_file(path: &Path, encoding: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    docutilsrs::decode_source(&bytes, encoding).map_err(|err| err.to_string())
}
use std::path::{Path, PathBuf};

use docutilsrs::doctree::{Doctree, NodeAttributeValue, NodeId, NodeKind};
use serde::{Deserialize, Serialize};

use crate::builders::BuildError;
use crate::config::{ConfigVal, SphinxConfig};
use crate::domains::{
    CDomain, CPPDomain, DynamicDomainHandle, IndexEntry, JsDomain, LeanDomain, ObjectEntry,
    PendingXref, PyDomain, RstDomain, RustDomain, SourceObjectEntry, StdDomain, XrefResolution,
    scan,
};
use crate::source_docs::{
    AnalysisError, AnalysisSnapshot, SourceAnalysisRequest, SourceLanguage, SourceSnapshotProvider,
    source_input_hash,
};

fn collect_doctree_text(tree: &Doctree, id: NodeId, text: &mut String) {
    let node = tree.node(id);
    if let NodeKind::Text(value) = &node.kind {
        text.push_str(value);
        return;
    }
    for child in &node.children {
        collect_doctree_text(tree, *child, text);
    }
}

fn take_sphinx_docinfo_fields(tree: &mut Doctree) -> HashMap<String, String> {
    let mut metadata = HashMap::new();
    let root = tree.root();
    let children = tree.node(root).children.clone();
    let mut removed_fields = false;

    for child in children {
        match &tree.node(child).kind {
            NodeKind::Title
            | NodeKind::Subtitle { .. }
            | NodeKind::Target { .. }
            | NodeKind::Comment
            | NodeKind::Docinfo => continue,
            NodeKind::FieldList => {}
            _ => break,
        }

        if !matches!(&tree.node(child).kind, NodeKind::FieldList) {
            continue;
        }
        for field in tree.node(child).children.clone() {
            if !matches!(&tree.node(field).kind, NodeKind::Field) {
                continue;
            }
            let parts = tree.node(field).children.clone();
            if parts.len() < 2 {
                continue;
            }
            let mut name = String::new();
            collect_doctree_text(tree, parts[0], &mut name);
            let name = name.trim().to_ascii_lowercase();
            if !matches!(name.as_str(), "orphan" | "tocdepth") {
                continue;
            }
            let mut value = String::new();
            collect_doctree_text(tree, parts[1], &mut value);
            let value = value.trim();
            let value = if name == "orphan" && value.is_empty() {
                "true"
            } else {
                value
            };
            metadata.insert(name, value.to_owned());
            tree.detach(field);
            removed_fields = true;
        }
        if tree.node(child).children.is_empty() {
            tree.detach(child);
        }
    }

    if removed_fields {
        docutilsrs::transforms::promote_docinfo(tree);
    }
    metadata
}

#[cfg(feature = "csl-citeproc")]
fn is_bibtex_placeholder(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Extension { class_name, .. }
            if matches!(
                class_name.as_str(),
                "BibtexCitation" | "BibtexBibliography" | "BibtexFootBibliography"
            )
    )
}

#[cfg(feature = "csl-citeproc")]
fn citation_years(
    bibliography: &crate::extensions::bibtex::Bibliography,
    keys: &[String],
) -> Vec<String> {
    keys.iter()
        .filter_map(|key| bibliography.get(key))
        .filter_map(|record| {
            record.fields.get("year").map(String::as_str).or_else(|| {
                record
                    .fields
                    .get("date")
                    .map(|date| date.split('-').next().unwrap_or(date))
            })
        })
        .map(str::trim)
        .filter(|year| !year.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(feature = "csl-citeproc")]
fn citation_author_names(record: &crate::extensions::bibtex::CitationRecord) -> String {
    let names = if record.authors.is_empty() {
        &record.editors
    } else {
        &record.authors
    };
    let rendered: Vec<_> = names
        .iter()
        .filter_map(|name| {
            let parts = [&name.prefix, &name.family, &name.suffix];
            let value = parts
                .into_iter()
                .map(String::as_str)
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (!value.is_empty()).then_some(value)
        })
        .collect();
    match rendered.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [.., last] => format!("{} and {last}", rendered[..rendered.len() - 1].join(", ")),
    }
}

#[cfg(feature = "csl-citeproc")]
fn full_author_citation(
    bibliography: &crate::extensions::bibtex::Bibliography,
    targets: &[crate::extensions::csl::CitationItem],
    role: &str,
) -> String {
    let textual = matches!(
        role,
        "cite:ts" | "cite:cts" | "footcite:ts" | "footcite:cts"
    );
    let parenthetical = matches!(role, "cite:ps" | "footcite:ps");
    let values = targets
        .iter()
        .filter_map(|target| {
            let record = bibliography.get(&target.key)?;
            let authors = citation_author_names(record);
            if authors.is_empty() {
                return None;
            }
            let year = citation_years(bibliography, std::slice::from_ref(&target.key))
                .into_iter()
                .next()
                .unwrap_or_default();
            let mut value = if role.starts_with("footcite") {
                String::new()
            } else {
                target.prefix.clone().unwrap_or_default()
            };
            value.push_str(&authors);
            if !year.is_empty() {
                if textual {
                    value.push_str(&format!(" ({year})"));
                } else {
                    value.push_str(&format!(", {year}"));
                }
            }
            if !role.starts_with("footcite") {
                value.push_str(target.suffix.as_deref().unwrap_or_default());
            }
            Some(value)
        })
        .collect::<Vec<_>>()
        .join("; ");
    let mut value = if parenthetical && !values.is_empty() {
        format!("({values})")
    } else {
        values
    };
    if matches!(role, "cite:cts" | "footcite:cts")
        && let Some(first) = value.chars().next()
    {
        let end = first.len_utf8();
        value.replace_range(..end, &first.to_uppercase().to_string());
    }
    value
}

fn configval_to_yaml(val: &ConfigVal) -> serde_yaml::Value {
    match val {
        ConfigVal::Null => serde_yaml::Value::Null,
        ConfigVal::Bool(b) => serde_yaml::Value::Bool(*b),
        ConfigVal::Int(i) => serde_yaml::Value::Number((*i).into()),
        ConfigVal::Float(f) => serde_yaml::to_value(f).unwrap_or(serde_yaml::Value::Null),
        ConfigVal::Str(s) => serde_yaml::Value::String(s.clone()),
        ConfigVal::List(items) => {
            serde_yaml::Value::Sequence(items.iter().map(configval_to_yaml).collect())
        }
        ConfigVal::Map(entries) => {
            let mut map = serde_yaml::Mapping::new();
            for (k, v) in entries {
                map.insert(serde_yaml::Value::String(k.clone()), configval_to_yaml(v));
            }
            serde_yaml::Value::Mapping(map)
        }
    }
}

fn node_attribute<'a>(
    attrs: &'a BTreeMap<String, NodeAttributeValue>,
    key: &str,
) -> Option<&'a str> {
    match attrs.get(key) {
        Some(NodeAttributeValue::String(value)) => Some(value),
        _ => None,
    }
}

/// # project shim
///
/// Minimal project descriptor for the environment.
///
/// The full PyO3-backed `Project` is in `crate::project`; this struct
/// carries the Rust-native subset needed for `BuildEnvironment`.
#[derive(Debug, Clone, Default)]
pub struct EnvProject {
    pub srcdir: PathBuf,
    pub source_suffix: Vec<(String, String)>,
    /// Known docnames (populated by `discover` / `find_files`).
    pub docnames: HashSet<String>,
    /// docname → source-relative POSIX path (populated by `find_files`).
    ///
    /// Mirrors `Project.path2doc` / `Project.doc2path`'s internal table.
    pub docname_to_path: HashMap<String, String>,
}

impl EnvProject {
    pub fn new(srcdir: impl Into<PathBuf>, source_suffix: &[(&str, &str)]) -> Self {
        Self {
            srcdir: srcdir.into(),
            source_suffix: source_suffix
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            docnames: HashSet::new(),
            docname_to_path: HashMap::new(),
        }
    }
}

type RustModuleExpansion = (Option<String>, Vec<AnalysisSnapshot>, Vec<PathBuf>);
type ConfiguredCAttributes = (Vec<String>, Vec<String>, Vec<String>);
pub type OutdatedDocLists = (Vec<String>, Vec<String>, Vec<String>);
pub type OutdatedDocDetails = (OutdatedDocLists, Vec<String>);

/// # config status constants
///
/// Config is not yet evaluated.
pub const CONFIG_UNSET: i32 = -1;
/// Config matches the previous build.
pub const CONFIG_OK: i32 = 1;
/// Config is new (first build).
pub const CONFIG_NEW: i32 = 2;
/// Config has changed.
pub const CONFIG_CHANGED: i32 = 3;
/// Extension set has changed.
pub const CONFIG_EXTENSIONS_CHANGED: i32 = 4;

/// # default docutils settings
///
/// Default docutils writer settings injected by Sphinx.
///
/// Mirrors `sphinx.environment.default_settings`.
pub fn default_settings() -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert("auto_id_prefix".into(), "id".into());
    m.insert("image_loading".into(), "link".into());
    m.insert("embed_stylesheet".into(), "false".into());
    m.insert("cloak_email_addresses".into(), "true".into());
    m.insert("pep_base_url".into(), "https://peps.python.org/".into());
    m.insert(
        "rfc_base_url".into(),
        "https://datatracker.ietf.org/doc/html/".into(),
    );
    m.insert("input_encoding".into(), "utf-8-sig".into());
    m.insert("doctitle_xform".into(), "false".into());
    m.insert("sectsubtitle_xform".into(), "false".into());
    m.insert("section_self_link".into(), "false".into());
    m.insert("halt_level".into(), "5".into());
    m.insert("file_insertion_enabled".into(), "true".into());
    m
}

/// # BuildEnvironment

#[derive(Debug, Clone)]
struct ExternalInventory {
    name: String,
    inventory: crate::intersphinx::Inventory,
}

/// Global build environment — the central accumulator for a Sphinx build.
///
/// Mirrors `sphinx.environment.BuildEnvironment`.
///
/// Construction uses [`BuildEnvironment::new`]. The caller supplies a
/// `SphinxConfig` and a `Project`; the remaining fields start empty
/// (matching the default-dict behaviour in Python).
#[derive(Debug, Clone)]
pub struct BuildEnvironment {
    /// # Source paths

    /// Absolute path to the source directory.
    pub srcdir: PathBuf,

    /// Absolute path to the doctree output directory.
    pub doctreedir: PathBuf,

    /// # Config

    /// The project config (from `conf.py`).
    pub config: SphinxConfig,
    /// Change status vs. the previous build.
    pub config_status: i32,
    /// Human-readable explanation of the config status.
    pub config_status_extra: String,

    /// # Event bus
    /// Optional handle to the app's native event bus (**H4a**), set by
    /// [`crate::application::SphinxApp`] before dispatching to a builder so
    /// the write phase can emit `html-page-context` (H6c) per page. `None`
    /// when there is no owning app (e.g. a builder driven directly in a
    /// test) — event emission is then simply skipped.
    pub events: EventsHandle,

    /// # Project
    /// The `Project` (docname↔path mapping).
    pub project: EnvProject,

    /// # Docutils settings

    /// Docutils writer settings.
    pub settings: HashMap<String, String>,

    /// Role names registered by Sphinx extensions before the read phase.
    pub registered_roles: HashSet<String>,

    /// # Document inventory

    /// docname → time of reading (integer microseconds).
    pub all_docs: HashMap<String, i64>,

    /// docname → decoded source text as last read by a build, retained for
    /// source diffs and change-only content hashes.
    pub source_contents: HashMap<String, String>,

    /// docname → set of dependency file paths (relative to srcdir).
    pub dependencies: HashMap<String, HashSet<String>>,

    /// docname → set of docnames included from it.
    pub included: HashMap<String, HashSet<String>>,

    /// Docnames that must always be re-read.
    pub reread_always: HashSet<String>,

    /// # Metadata
    /// docname → metadata dict (arbitrary string key-value pairs).
    pub metadata: HashMap<String, HashMap<String, String>>,

    /// # TOC inventory
    /// docname → title text.
    pub titles: HashMap<String, String>,

    /// docname → override title text (`:title:` directive).
    pub longtitles: HashMap<String, String>,

    /// docname → number of real TOC entries.
    pub toc_num_entries: HashMap<String, usize>,

    /// docname → section-number map (`sectionid → (n, ...)`).
    pub toc_secnumbers: HashMap<String, HashMap<String, Vec<u32>>>,

    /// docname → list of toctree include files.
    pub toctree_includes: HashMap<String, Vec<String>>,

    /// docname → entries available only through hidden toctrees.
    pub hidden_toctree_includes: HashMap<String, Vec<String>>,

    /// docname → set of files-containing-its-TOC to rebuild.
    pub files_to_rebuild: HashMap<String, HashSet<String>>,

    /// Docnames that contain `:glob:` toctrees.
    pub glob_toctrees: HashSet<String>,

    /// Docnames that contain `:numbered:` toctrees.
    pub numbered_toctrees: HashSet<String>,

    /// # Build state

    /// Per-read temporary data cleared at the start of each document read.
    pub temp_data: HashMap<String, String>,

    /// Cross-reference context (e.g. current module, current class).
    pub ref_context: HashMap<String, String>,

    /// docname → cross-references recovered from that document's source
    /// during the read phase (**H5b**). See `crate::domains`' module doc
    /// for why this is a text-scan result rather than real `pending_xref`
    /// doctree nodes.
    pub pending_xrefs: HashMap<String, Vec<PendingXref>>,

    /// docname → `.. index::` entries recovered from that document's
    /// source during the read phase (**H3d**/**H5e** input).
    pub indexentries: HashMap<String, Vec<IndexEntry>>,

    /// # Domains

    /// domainname → domain-specific data (free-form string map).
    pub domaindata: HashMap<String, HashMap<String, String>>,

    /// Active extension domains registered by the current configuration.
    pub custom_domains: HashMap<String, DynamicDomainHandle>,
    /// Passive JSON state from `environment.json`; only active extensions
    /// may hydrate entries from this map.
    pub custom_domain_data: BTreeMap<String, serde_json::Value>,

    /// Diagnostics collected while registering family-domain declarations
    /// during the current read pass; drained by `SphinxApp` after `read_docs`.
    pub domain_warnings: Vec<String>,

    /// ## Domains supported by sphinx
    /// The `std` domain: labels, documents, glossary terms (**H3a**).
    pub std_domain: StdDomain,
    /// The `rst` domain: `rst:directive` / `rst:role` descriptions (**H3c**).
    pub rst_domain: RstDomain,
    /// The `py` domain: modules/functions/classes/methods/attributes/data (**H3b**).
    pub py_domain: PyDomain,
    /// The `js` domain: modules/functions/classes/methods/attributes/data (**H3e**).
    pub js_domain: JsDomain,
    /// The `c` domain: C declarations and function parameters.
    pub c_domain: CDomain,
    /// The `cpp` domain: C++ declarations and function parameters.
    pub cpp_domain: CPPDomain,

    /// ## Domains supported by sphinxdocrs
    /// The `rust` domain: declarations lowered from rustdoc JSON (**H14c**).
    pub rust_domain: RustDomain,
    /// The `lean` domain: declarations lowered from Arborium (**H14d**).
    pub lean_domain: LeanDomain,

    /// # Intersphinx inventory
    /// Parsed external **Intersphinx** inventories loaded on first lookup.
    /// - https://www.sphinx-doc.org/en/master/usage/extensions/intersphinx.html
    /// - https://docs.readthedocs.com/platform/stable/guides/intersphinx.html
    external_inventories: std::sync::OnceLock<Vec<ExternalInventory>>,

    /// # Source snapshots
    /// Source-analysis snapshots retained for incremental invalidation and
    /// backend diagnostics (**H14f**).
    pub source_snapshots: HashMap<String, AnalysisSnapshot>,

    /// # extension-registered page assets (H4c)

    /// CSS files registered by a Python extension's `app.add_css_file(...)`
    /// during `setup(app)` (or an event listener it connects). Synced from
    /// `SphinxApp::assets` by [`crate::application::SphinxApp::build`] just
    /// before dispatching to a builder; merged into the `css_files`
    /// template list by `crate::theme_render::build_global_context`
    /// alongside whatever is discovered under `outdir/_static/`.
    pub added_css_files: Vec<crate::registry::CssFile>,

    /// JS files registered via `app.add_js_file(...)`. See
    /// `added_css_files`.
    pub added_js_files: Vec<crate::registry::JsFile>,
}

/// Wraps `Option<crate::app_events::SharedEvents>` so [`BuildEnvironment`]
/// can keep deriving `Debug` — `AppEventManager` holds boxed `FnMut`
/// listener closures, which aren't `Debug`.
#[derive(Clone, Default)]
pub struct EventsHandle(pub Option<crate::app_events::SharedEvents>);

impl std::fmt::Debug for EventsHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("EventsHandle")
            .field(&self.0.as_ref().map(|_| "SharedEvents"))
            .finish()
    }
}

/// Shared handle to a [`BuildEnvironment`].
///
/// [`crate::application::SphinxApp`] owns the single instance for the
/// lifetime of a build; the very same `Rc` is cloned into every
/// [`crate::app_facade::PyAppFacade`] (as `app.env`) constructed for that
/// app, so a Python extension listener reads/writes the *live* environment
/// — not a point-in-time copy — exactly like upstream, where `app.env` and
/// `env` (the argument passed to most events) are the one persistent
/// `BuildEnvironment` object for the whole build.
pub type SharedEnv = std::rc::Rc<std::cell::RefCell<BuildEnvironment>>;

#[cfg(feature = "notebooks")]
fn is_nbconvertrs_parser(parser: &str) -> bool {
    matches!(parser, "notebook" | "nbconvertrs" | "ipynb")
        || (parser.contains(':') && nbconvertrs::FormatId::parse(parser).is_ok())
}

impl BuildEnvironment {
    /// Construct a new `BuildEnvironment`.
    ///
    /// The `srcdir` and `doctreedir` are paths on disk.
    /// All document-tracking maps start empty.
    ///
    /// Mirrors `BuildEnvironment.__init__` minus the Sphinx app wiring.
    pub fn new(
        config: SphinxConfig,
        project: EnvProject,
        srcdir: impl Into<PathBuf>,
        doctreedir: impl Into<PathBuf>,
    ) -> Self {
        let mut settings = default_settings();
        settings.insert("input_encoding".to_string(), config.source_encoding());
        settings.insert(
            "file_insertion_enabled".to_string(),
            config.file_insertion_enabled().to_string(),
        );
        settings.insert("raw_enabled".to_string(), config.raw_enabled().to_string());
        // upstream injects `self` into settings['env'] — we skip that here.

        Self {
            srcdir: srcdir.into(),
            doctreedir: doctreedir.into(),
            config,
            config_status: CONFIG_UNSET,
            config_status_extra: String::new(),
            events: EventsHandle::default(),
            project,
            settings,
            registered_roles: HashSet::new(),
            all_docs: HashMap::new(),
            source_contents: HashMap::new(),
            dependencies: HashMap::new(),
            included: HashMap::new(),
            reread_always: HashSet::new(),
            metadata: HashMap::new(),
            titles: HashMap::new(),
            longtitles: HashMap::new(),
            toc_num_entries: HashMap::new(),
            toc_secnumbers: HashMap::new(),
            toctree_includes: HashMap::new(),
            hidden_toctree_includes: HashMap::new(),
            files_to_rebuild: HashMap::new(),
            glob_toctrees: HashSet::new(),
            numbered_toctrees: HashSet::new(),
            domaindata: HashMap::new(),
            custom_domains: HashMap::new(),
            custom_domain_data: BTreeMap::new(),
            external_inventories: std::sync::OnceLock::new(),
            temp_data: HashMap::new(),
            ref_context: HashMap::new(),
            std_domain: StdDomain::new(),
            c_domain: CDomain::new(),
            cpp_domain: CPPDomain::new(),
            js_domain: JsDomain::new(),
            lean_domain: LeanDomain::new(),
            py_domain: PyDomain::new(),
            rst_domain: RstDomain::new(),
            rust_domain: RustDomain::new(),
            domain_warnings: Vec::new(),
            source_snapshots: HashMap::new(),
            pending_xrefs: HashMap::new(),
            indexentries: HashMap::new(),
            added_css_files: Vec::new(),
            added_js_files: Vec::new(),
        }
    }

    /// Install a handle to the app's native event bus (**H4a**).
    ///
    /// Called by [`crate::application::SphinxApp`] before dispatching to a
    /// builder so the write phase can emit `html-page-context` per page.
    pub fn set_events(&mut self, events: crate::app_events::SharedEvents) {
        self.events = EventsHandle(Some(events));
    }

    /// Install the extension-registered CSS/JS files accumulated during
    /// extension loading (**H4c**). Called by
    /// [`crate::application::SphinxApp::build`] just before dispatching to
    /// a builder, mirroring [`set_events`](Self::set_events)'s timing.
    pub fn set_added_assets(
        &mut self,
        css_files: Vec<crate::registry::CssFile>,
        js_files: Vec<crate::registry::JsFile>,
    ) {
        self.added_css_files = css_files;
        self.added_js_files = js_files;
    }

    /// Return the installed event bus handle, if any.
    pub fn events_handle(&self) -> Option<&crate::app_events::SharedEvents> {
        self.events.0.as_ref()
    }

    /// Register one analyzer snapshot against the document that requested
    /// it. The analyzer remains responsible for acquisition and parsing;
    /// the environment only owns the language-neutral records and cache
    /// identity needed by domains and incremental builds.
    pub fn note_source_snapshot(
        &mut self,
        docname: &str,
        snapshot: AnalysisSnapshot,
    ) -> Result<(), AnalysisError> {
        if snapshot.source_root.is_empty() {
            return Err(AnalysisError::InvalidRequest(
                "source analysis snapshot has an empty source root".to_string(),
            ));
        }
        match snapshot.language {
            SourceLanguage::Rust => self
                .rust_domain
                .note_snapshot(docname, &snapshot.declarations),
            SourceLanguage::Lean => self
                .lean_domain
                .note_snapshot(docname, &snapshot.declarations),
            SourceLanguage::Python => {
                return Err(AnalysisError::InvalidRequest(
                    "Python snapshots are not registered by the Rust/Lean source domains"
                        .to_string(),
                ));
            }
        }
        let metadata = self
            .domaindata
            .entry(snapshot.language.to_string())
            .or_default();
        metadata.insert("backend".to_string(), snapshot.backend.clone());
        metadata.insert(
            "backend_kind".to_string(),
            format!("{:?}", snapshot.backend_kind).to_lowercase(),
        );
        metadata.insert(
            "backend_version".to_string(),
            snapshot.backend_version.clone(),
        );
        metadata.insert("source_root".to_string(), snapshot.source_root.clone());
        metadata.insert("source_hash".to_string(), snapshot.source_hash.clone());
        metadata.insert(
            "schema_version".to_string(),
            snapshot.schema_version.to_string(),
        );
        if !snapshot.request_identity.is_empty() {
            metadata.insert(
                "request_identity".to_string(),
                snapshot.request_identity.clone(),
            );
        }
        if !snapshot.provider_identity.is_empty() {
            metadata.insert(
                "provider_identity".to_string(),
                snapshot.provider_identity.clone(),
            );
        }
        if let Some(toolchain) = &snapshot.toolchain {
            metadata.insert("toolchain".to_string(), toolchain.clone());
        }
        self.source_snapshots.insert(docname.to_string(), snapshot);
        Ok(())
    }

    /// Run a source analyzer and register its result in one operation.
    pub fn analyze_source<A: SourceSnapshotProvider>(
        &mut self,
        docname: &str,
        analyzer: &A,
        request: &SourceAnalysisRequest,
    ) -> Result<(), AnalysisError> {
        let mut snapshot = analyzer.analyze(request)?;
        snapshot.backend_kind = analyzer.backend_kind();
        snapshot.request_identity = request.cache_identity();
        snapshot.provider_identity = analyzer.cache_identity(request);
        self.note_source_snapshot(docname, snapshot)
    }

    /// Return whether a cached snapshot was produced for the same source
    /// analysis configuration as `request`.
    pub fn source_snapshot_matches_request(
        &self,
        docname: &str,
        request: &SourceAnalysisRequest,
    ) -> bool {
        self.source_snapshots.get(docname).is_some_and(|snapshot| {
            !snapshot.request_identity.is_empty()
                && snapshot.request_identity == request.cache_identity()
                && source_input_hash(request, snapshot.language)
                    .is_ok_and(|hash| hash == snapshot.source_hash)
        })
    }

    /// Return whether a cached snapshot matches both request inputs and the
    /// identity of the provider that produced it.
    pub fn source_snapshot_matches_provider<P: SourceSnapshotProvider>(
        &self,
        docname: &str,
        provider: &P,
        request: &SourceAnalysisRequest,
    ) -> bool {
        self.source_snapshots.get(docname).is_some_and(|snapshot| {
            let provider_identity = if snapshot.provider_identity.is_empty() {
                &snapshot.request_identity
            } else {
                &snapshot.provider_identity
            };
            provider.prepare_for_cache().is_ok()
                && !provider_identity.is_empty()
                && provider_identity == &provider.cache_identity(request)
                && provider
                    .source_hash(request, snapshot.language)
                    .is_ok_and(|hash| hash == snapshot.source_hash)
        })
    }

    /// Rich source objects for search builders and API consumers. The
    /// legacy [`domain_objects`](Self::domain_objects) projection remains
    /// unchanged for Python/JS compatibility.
    pub fn source_domain_objects(&self) -> Vec<SourceObjectEntry> {
        let mut objects = self.rust_domain.source_objects();
        objects.extend(self.lean_domain.source_objects());
        objects
    }

    /// # document tracking
    ///
    /// Record that `docname` was read at time `read_time` (μs since epoch).
    ///
    /// Mirrors accumulation into `self.all_docs`.
    pub fn record_doc_read(&mut self, docname: impl Into<String>, read_time: i64) {
        self.all_docs.insert(docname.into(), read_time);
    }

    /// Return `true` if `docname` has been read in this build.
    pub fn is_doc_read(&self, docname: &str) -> bool {
        self.all_docs.contains_key(docname)
    }

    /// Set the title for `docname`.
    pub fn set_title(&mut self, docname: impl Into<String>, title: impl Into<String>) {
        self.titles.insert(docname.into(), title.into());
    }

    /// Get the title for `docname`.
    pub fn get_title(&self, docname: &str) -> Option<&str> {
        self.titles.get(docname).map(String::as_str)
    }

    /// Mark `docname` as depending on `dep_path`.
    pub fn note_dependency(&mut self, docname: impl Into<String>, dep_path: impl Into<String>) {
        self.dependencies
            .entry(docname.into())
            .or_default()
            .insert(dep_path.into());
    }

    /// Convert an absolute or `srcdir`-relative file path into its Sphinx docname,
    /// mirroring `BuildEnvironment.path2doc`.
    pub fn path2doc(&self, filename: &Path) -> Option<String> {
        let candidate = self.srcdir.join(filename);
        let rel = if let Ok(r) = candidate.strip_prefix(&self.srcdir) {
            r.to_path_buf()
        } else {
            let canon_src = self.srcdir.canonicalize().ok()?;
            let canon_file = candidate.canonicalize().ok()?;
            canon_file.strip_prefix(&canon_src).ok()?.to_path_buf()
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let mut suffixes: Vec<String> = self.config.source_suffix().into_keys().collect();
        suffixes.sort_by_key(|s| std::cmp::Reverse(s.len()));
        for sfx in suffixes {
            if let Some(stem) = rel_str.strip_suffix(sfx.as_str()) {
                return Some(stem.to_string());
            }
        }
        None
    }

    /// Mark `filename` as included from `docname` so `check_consistency` does
    /// not warn that the included document is missing from every toctree.
    /// Mirrors `BuildEnvironment.note_included`.
    pub fn note_included(&mut self, docname: &str, filename: &Path) {
        if let Some(included_doc) = self.path2doc(filename) {
            self.included
                .entry(docname.to_string())
                .or_default()
                .insert(included_doc);
        }
    }

    fn relative_dep_path(&self, path: &Path) -> String {
        fn lexical_normalize(path: &Path) -> PathBuf {
            use std::path::Component;
            let mut normalized = PathBuf::new();
            for component in path.components() {
                match component {
                    Component::CurDir => {}
                    Component::ParentDir => {
                        if !matches!(
                            normalized.components().next_back(),
                            None | Some(
                                Component::ParentDir | Component::RootDir | Component::Prefix(_)
                            )
                        ) {
                            normalized.pop();
                        } else {
                            normalized.push(component);
                        }
                    }
                    _ => normalized.push(component),
                }
            }
            normalized
        }

        if let (Ok(canon_src), Ok(canon_path)) = (self.srcdir.canonicalize(), path.canonicalize())
            && let Ok(rel) = canon_path.strip_prefix(&canon_src)
        {
            return rel.to_string_lossy().replace('\\', "/");
        }
        let norm_src = lexical_normalize(&self.srcdir);
        let norm_path = lexical_normalize(path);
        if let Ok(rel) = norm_path.strip_prefix(&norm_src) {
            return rel.to_string_lossy().replace('\\', "/");
        }
        norm_path.to_string_lossy().replace('\\', "/")
    }

    fn configured_bibliography_dependencies(&self) -> Vec<String> {
        let mut dependencies = Vec::new();
        for key in ["bibtex_bibfiles", "bibtex_linked_data_sources"] {
            if let Some(ConfigVal::List(paths)) = self.config.get(key) {
                for path in paths {
                    if let Some(path) = path.as_str().filter(|path| !path.is_empty()) {
                        dependencies.push(path.to_owned());
                    }
                }
            }
        }
        if let Some(path) = self
            .config
            .get("bibtex_csl_style")
            .and_then(|value| value.as_str().map(str::to_owned))
            .filter(|path| !path.trim().is_empty())
        {
            dependencies.push(path);
        }
        dependencies.sort();
        dependencies.dedup();
        dependencies
    }

    fn note_configured_bibliography_dependencies_for(&mut self, docname: &str) {
        for dependency in self.configured_bibliography_dependencies() {
            self.note_dependency(docname.to_string(), dependency);
        }
    }

    /// Register project-level bibliography inputs as dependencies of every
    /// discovered document so incremental reads observe bibliography upserts.
    pub fn note_configured_bibliography_dependencies(&mut self) {
        let dependencies = self.configured_bibliography_dependencies();
        if dependencies.is_empty() {
            return;
        }

        let mut docnames: Vec<_> = self.found_docs().iter().cloned().collect();
        docnames.sort();
        for docname in docnames {
            for dependency in &dependencies {
                self.note_dependency(docname.clone(), dependency.clone());
            }
        }
    }

    /// Clear the per-read scratch (`temp_data` and `ref_context`).
    ///
    /// Called at the start of reading each document, mirroring
    /// `BuildEnvironment.prepare_settings`.
    pub fn clear_temp_data(&mut self) {
        self.temp_data.clear();
        self.ref_context.clear();
    }

    /// # config status
    ///
    /// Set config status and explanation.
    pub fn set_config_status(&mut self, status: i32, extra: impl Into<String>) {
        self.config_status = status;
        self.config_status_extra = extra.into();
    }

    /// Return a human-readable label for the current config status.
    pub fn config_status_label(&self) -> &'static str {
        match self.config_status {
            CONFIG_OK => "config OK",
            CONFIG_NEW => "new config",
            CONFIG_CHANGED => "config changed",
            CONFIG_EXTENSIONS_CHANGED => "extensions changed",
            _ => "config unset",
        }
    }

    /// # found_docs proxy
    ///
    /// Delegates to `self.project.docnames`.
    ///
    /// Mirrors `env.found_docs` / `project.discovered`.
    pub fn found_docs(&self) -> &HashSet<String> {
        &self.project.docnames
    }

    /// # H2a: file discovery
    ///
    /// Walk `self.srcdir`, honouring `exclude_patterns` / `include_patterns`
    /// from config, and populate `self.project.docnames` (+ path map).
    ///
    /// Mirrors `sphinx.project.Project.discover`, folded into the env per
    /// **H2a** so `BuildEnvironment` is the single source of truth for
    /// which documents exist.
    pub fn find_files(&mut self) -> Result<(), BuildError> {
        let include = self.config.include_patterns();
        let mut exclude = self.config.exclude_patterns();
        for p in PROJECT_EXCLUDE_PATHS {
            exclude.push((*p).to_string());
        }

        let files = crate::util_matching::get_matching_files(&self.srcdir, &include, &exclude)
            .map_err(|e| BuildError::Other(format!("invalid exclude/include pattern: {e}")))?;

        // Longest-suffix-first so e.g. `.rst.txt` (if configured) matches
        // before the shorter `.txt`.
        let mut suffixes: Vec<String> = self.config.source_suffix().into_keys().collect();
        suffixes.sort_by_key(|b| std::cmp::Reverse(b.len()));

        self.project.docnames.clear();
        self.project.docname_to_path.clear();

        for filename in files {
            let name = filename.rsplit('/').next().unwrap_or(&filename);
            let matched = suffixes.iter().find(|sfx| name.ends_with(sfx.as_str()));
            if let Some(sfx) = matched {
                let docname = filename
                    .strip_suffix(sfx.as_str())
                    .unwrap_or(&filename)
                    .to_string();
                // Match upstream: first-registered wins on collision.
                if self.project.docnames.contains(&docname) {
                    continue;
                }
                self.project.docnames.insert(docname.clone());
                self.project.docname_to_path.insert(docname, filename);
            }
        }
        Ok(())
    }

    fn register_yaml_notebooks(&mut self) -> Result<(), BuildError> {
        let canonical_srcdir = self.srcdir.canonicalize().map_err(|error| {
            BuildError::Other(format!("failed to resolve source directory: {error}"))
        })?;
        let source_root = (!self.config.sphinx_compat()).then_some(canonical_srcdir.as_path());
        let include_patterns = self.config.include_outside_srcroot_patterns();
        let notebook_suffixes = self
            .config
            .source_suffix()
            .into_iter()
            .filter(|(_, parser)| {
                #[cfg(feature = "notebooks")]
                {
                    is_nbconvertrs_parser(parser)
                }
                #[cfg(not(feature = "notebooks"))]
                {
                    let _ = parser;
                    false
                }
            })
            .map(|(suffix, _)| suffix)
            .collect::<Vec<_>>();
        let mut targets = Vec::new();
        let toc_path = canonical_srcdir.join("_toc.yml");
        if toc_path.exists() {
            if let Some(root) = source_root {
                docutilsrs::check_include_source_root(&toc_path, root, &include_patterns)
                    .map_err(BuildError::Other)?;
            }
            let toc_path = toc_path
                .canonicalize()
                .map_err(|error| BuildError::Other(error.to_string()))?;
            let data = std::fs::read_to_string(&toc_path).map_err(|e| {
                BuildError::Other(format!("failed to read {}: {e}", toc_path.display()))
            })?;
            let entries = yaml_toc_entries(&data)?;
            targets.extend(entries.iter().map(|entry| entry.target.clone()));
            let root = yaml_toc_root_and_children(&data, &self.config.root_doc())?;
            if let Some((root, children)) = root {
                self.note_toctree(root, children);
            }
            for entry in entries {
                if let (Some(docname), Some(title)) = (yaml_docname(&entry.target), entry.title) {
                    self.longtitles.insert(docname, title);
                }
            }
        }

        let source_paths: Vec<PathBuf> = self
            .project
            .docname_to_path
            .values()
            .map(|path| self.srcdir.join(path))
            .collect();
        for path in source_paths {
            if let Some(root) = source_root {
                docutilsrs::check_include_source_root(&path, root, &include_patterns)
                    .map_err(BuildError::Other)?;
            }
            let source = std::fs::read_to_string(&path).map_err(|e| {
                BuildError::Other(format!("failed to read {}: {e}", path.display()))
            })?;
            let expanded = expand_yaml_toctree_directives_with_options(
                &source,
                &canonical_srcdir,
                self.config.file_insertion_enabled(),
            )?;
            targets.extend(scan_toctree_entries_preserving_suffixes(&expanded));
        }

        for target in targets {
            if target.starts_with("/") || target.contains("://") {
                continue;
            }
            let Some(suffix) = notebook_suffixes
                .iter()
                .filter(|suffix| target.ends_with(suffix.as_str()))
                .max_by_key(|suffix| suffix.len())
            else {
                continue;
            };
            let candidate = Path::new(&target);
            let path = canonical_srcdir.join(candidate);
            if let Some(root) = source_root {
                if docutilsrs::check_include_source_root(&path, root, &include_patterns).is_err() {
                    continue;
                }
            }
            let Ok(path) = path.canonicalize() else {
                continue;
            };
            if !path.is_file() {
                continue;
            }
            let Ok(relative) = path.strip_prefix(&canonical_srcdir) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            let Some(docname) = relative.strip_suffix(suffix) else {
                continue;
            };
            if self.project.docnames.insert(docname.to_string()) {
                self.project
                    .docname_to_path
                    .insert(docname.to_string(), relative);
            }
        }
        Ok(())
    }

    /// Return the absolute source path for `docname`.
    ///
    /// Uses the path recorded by [`find_files`](Self::find_files) when
    /// available; otherwise falls back to `docname + <first source suffix>`,
    /// matching upstream `Project.doc2path`.
    pub fn doc2path(&self, docname: &str) -> PathBuf {
        if let Some(rel) = self.project.docname_to_path.get(docname) {
            return self.srcdir.join(rel);
        }
        let suffixes = self.config.source_suffix();
        let first_suffix = suffixes
            .contains_key(".rst")
            .then(|| ".rst".to_owned())
            .or_else(|| suffixes.keys().min().cloned())
            .unwrap_or_else(|| ".rst".to_string());
        self.srcdir.join(format!("{docname}{first_suffix}"))
    }

    /// # H2b: doctree store
    ///
    /// Path to the persisted doctree for `docname` under `self.doctreedir`.
    pub fn doctree_path(&self, docname: &str) -> Result<PathBuf, BuildError> {
        sanitize_docname(docname)?;
        let rel: PathBuf = format!("{docname}.doctree").split('/').collect();
        Ok(self.doctreedir.join(rel))
    }

    /// Parse `docname`'s current source file into a fresh [`Doctree`]
    /// (does not touch the store). Mirrors the parsing half of
    /// `BuildEnvironment.read_doc`.
    pub fn parse_doc(&self, docname: &str) -> Result<Doctree, BuildError> {
        sanitize_docname(docname)?;
        let path = self.doc2path(docname);
        let source = read_source_file(&path, &self.config.source_encoding())
            .map_err(|e| BuildError::Other(format!("failed to read {}: {e}", path.display())))?;
        self.parse_source(docname, &source)
    }

    /// Return the parser identity configured for a source path.
    ///
    /// Suffixes are matched longest-first, matching `find_files()`. A path
    /// with no configured match keeps the historical RST default so direct
    /// callers that provide an unregistered path remain compatible.
    pub fn parser_for_path(&self, path: &Path) -> String {
        let mut suffixes: Vec<(String, String)> = self.config.source_suffix().into_iter().collect();
        suffixes.sort_by_key(|(suffix, _)| std::cmp::Reverse(suffix.len()));
        let path = path.to_string_lossy();
        suffixes
            .into_iter()
            .find(|(suffix, _)| path.ends_with(suffix))
            .map(|(_, parser)| parser)
            .unwrap_or_else(|| "restructuredtext".into())
    }

    /// Parse source using the parser selected by `source_suffix`.
    ///
    /// The native MyST path produces a `docutilsrs::Doctree` directly. It
    /// deliberately does not call the standalone HTML renderer, preserving
    /// the Sphinx read-phase contract for transforms, persistence, and
    /// writers.
    pub fn parse_source(&self, docname: &str, source: &str) -> Result<Doctree, BuildError> {
        Ok(self.parse_source_with_dependencies(docname, source)?.0)
    }

    fn myst_doctree_options(
        &self,
        parser_options: &docutilsrs::ParserOptions,
    ) -> Result<myst_md_rs::DoctreeOptions, BuildError> {
        let mut options = myst_md_rs::DoctreeOptions::from(parser_options);
        options.sphinx_eval_rst = true;
        for (key, val) in self.config.raw_config() {
            if key.starts_with("myst_") {
                let yaml_val = configval_to_yaml(val);
                let _ = options
                    .apply_python_config_entry(key, &yaml_val)
                    .map_err(BuildError::Other)?;
            }
        }
        for key in [
            "myst_commonmark_only",
            "myst_gfm_only",
            "myst_enable_extensions",
            "myst_disable_syntax",
            "myst_substitutions",
        ] {
            if let Some(val) = self.config.get(key) {
                let yaml_val = configval_to_yaml(&val);
                let _ = options
                    .apply_python_config_entry(key, &yaml_val)
                    .map_err(BuildError::Other)?;
            }
        }
        Ok(options)
    }

    fn parse_source_with_dependencies(
        &self,
        docname: &str,
        source: &str,
    ) -> Result<(Doctree, Vec<myst_md_rs::IncludedFile>), BuildError> {
        let path = self.doc2path(docname);
        let registered_roles = sphinx_myst_roles(&self.registered_roles);
        let file_insertion_enabled = self.config.file_insertion_enabled();
        let raw_enabled = self.config.raw_enabled();
        let root_prefix = self.config.root_prefix();
        let sphinx_compat = self.config.sphinx_compat();
        let myst_source_root = if sphinx_compat {
            None
        } else {
            Some(self.srcdir.clone())
        };
        let include_outside_srcroot_patterns = self.config.include_outside_srcroot_patterns();
        let parser_options = docutilsrs::ParserOptions {
            file_insertion_enabled,
            raw_enabled,
            root_prefix: root_prefix.clone(),
            source_root: myst_source_root.clone(),
            include_outside_srcroot_patterns: include_outside_srcroot_patterns.clone(),
        };
        let myst_parser_options = docutilsrs::ParserOptions {
            file_insertion_enabled,
            raw_enabled,
            root_prefix,
            source_root: myst_source_root,
            include_outside_srcroot_patterns,
        };
        let mut parsed_includes = Vec::new();
        let parser_name = self.parser_for_path(&path);
        let mut tree = match parser_name.as_str() {
            "rst" | "rest" | "restructuredtext" => {
                crate::roles::register_builtin_roles();
                Ok(docutilsrs::parse_rst_for_sphinx_with_options(
                    source,
                    docname,
                    docutilsrs::TitlePromotion::Preserve,
                    self.config.html_show_docutils_links(),
                    &parser_options,
                ))
            }
            "myst" | "markdown" => {
                let options = self.myst_doctree_options(&myst_parser_options)?;
                let parsed = myst_md_rs::parse_to_doctree_with_registered_roles_and_dependencies(
                    source,
                    path.to_string_lossy().into_owned(),
                    &options,
                    &registered_roles,
                );
                parsed_includes = parsed.included_files;
                Ok(parsed.tree)
            }
            "tex" | "latex" => {
                let (tree, tex_includes) =
                    docutilsrs::parse_tex_to_doctree_with_dependencies_and_options(
                        source,
                        &path.to_string_lossy(),
                        &parser_options,
                    );
                parsed_includes = tex_includes
                    .into_iter()
                    .map(|inc| myst_md_rs::IncludedFile {
                        path: inc.path,
                        is_literal: inc.is_literal,
                    })
                    .collect();
                Ok(tree)
            }
            #[cfg(feature = "notebooks")]
            parser if is_nbconvertrs_parser(parser) => {
                let safety = nbconvertrs::ParserSafetyOptions {
                    file_insertion_enabled,
                    raw_enabled,
                    root_prefix: parser_options.root_prefix.clone(),
                    source_root: parser_options.source_root.clone(),
                    include_outside_srcroot_patterns: parser_options
                        .include_outside_srcroot_patterns
                        .clone(),
                };
                let transform_options = nbconvertrs::TransformOptions {
                    cell_split: self.config.nb_cell_split(),
                    safety: safety.clone(),
                };
                let input_format = self.config.nb_input_format().unwrap_or_else(|| {
                    if matches!(parser, "notebook" | "nbconvertrs" | "ipynb") {
                        "ipynb".into()
                    } else {
                        parser.to_owned()
                    }
                });
                match self.config.nb_markdown_format().as_str() {
                    "myst" => {
                        let notebook = nbconvertrs::source_to_notebook_with_options(
                            source,
                            &input_format,
                            &transform_options,
                        )
                        .map_err(|error| BuildError::Other(error.to_string()))?;
                        let exported = nbconvertrs::export_notebook_with_options(
                            &notebook,
                            "myst",
                            nbconvertrs::ExportOptions {
                                safety,
                                ..nbconvertrs::ExportOptions::default()
                            },
                        )
                        .map_err(|error| BuildError::Other(error.to_string()))?;
                        let options = self.myst_doctree_options(&myst_parser_options)?;
                        let parsed =
                            myst_md_rs::parse_to_doctree_with_registered_roles_and_dependencies(
                                &exported.body,
                                path.to_string_lossy().into_owned(),
                                &options,
                                &registered_roles,
                            );
                        parsed_includes = parsed.included_files;
                        Ok(parsed.tree)
                    }
                    "txt" | "text" => {
                        docutilsrs::notebook_parser::parse_notebook_to_doctree_with_options(
                            source,
                            &path.to_string_lossy(),
                            &docutilsrs::NotebookParseOptions {
                                markdown_mode: docutilsrs::NotebookMarkdownMode::Text,
                                input_format: Some(input_format),
                                cell_split: self.config.nb_cell_split(),
                                parser_options: myst_parser_options.clone(),
                            },
                        )
                        .map_err(BuildError::Other)
                    }
                    other => Err(BuildError::Other(format!(
                        "unknown nb_markdown_format {other:?}; expected 'myst' or 'txt'"
                    ))),
                }
            }
            parser => {
                let source_path = path.to_string_lossy().into_owned();
                let native = docutilsrs::plugins::invoke_native_parser(
                    parser,
                    source,
                    &source_path,
                    &myst_parser_options,
                )
                .map_err(BuildError::Other)?;
                let parsed = match native {
                    Some(parsed) => Some(parsed),
                    None => docutilsrs::plugins::invoke_python_source_parser(
                        parser,
                        source,
                        &source_path,
                        &myst_parser_options,
                    )
                    .map_err(BuildError::Other)?,
                };
                if let Some(parsed) = parsed {
                    parsed_includes = parsed
                        .included_files
                        .into_iter()
                        .map(|path| myst_md_rs::IncludedFile {
                            path,
                            is_literal: false,
                        })
                        .collect();
                    Ok(parsed.tree)
                } else {
                    Err(BuildError::Other(format!(
                        "unknown source parser {parser:?} configured for {docname:?}"
                    )))
                }
            }
        }?;
        if self.config.strip_signature_backslash() {
            strip_signature_backslash_escapes(&mut tree);
        }
        apply_module_section_ids(&mut tree, source);
        apply_python_object_ids(&mut tree, source);
        apply_js_object_ids(&mut tree, source);
        let (c_id_attributes, c_paren_attributes, c_extra_keywords) =
            configured_c_attributes(&self.config)?;
        apply_c_family_object_ids(
            &mut tree,
            source,
            &c_id_attributes,
            &c_paren_attributes,
            &c_extra_keywords,
        );
        apply_python_docfield_transform(&mut tree);
        apply_c_family_docfield_transform(&mut tree);
        apply_rst_directive_option_type(&mut tree);
        if self.config.smartquotes() {
            apply_smartquotes(&mut tree);
        }
        Ok((tree, parsed_includes))
    }

    /// Persist `tree` to `doctreedir/<docname>.doctree`.
    ///
    /// Mirrors the on-disk half of `BuildEnvironment.read_doc` (upstream
    /// pickles the whole env; here each doctree is stored independently so
    /// the write phase can fetch just the documents it needs).
    pub fn store_doctree(&self, docname: &str, tree: &Doctree) -> Result<(), BuildError> {
        let path = self.doctree_path(docname)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, tree.to_bytes())?;
        Ok(())
    }

    /// Return `true` if a doctree has been persisted for `docname`.
    pub fn has_stored_doctree(&self, docname: &str) -> bool {
        self.doctree_path(docname)
            .map(|p| p.is_file())
            .unwrap_or(false)
    }

    /// Read back a doctree previously persisted by
    /// [`store_doctree`](Self::store_doctree).
    ///
    /// Mirrors `BuildEnvironment.get_doctree`.
    pub fn get_doctree(&self, docname: &str) -> Result<Doctree, BuildError> {
        let path = self.doctree_path(docname)?;
        let bytes = std::fs::read(&path)
            .map_err(|e| BuildError::Other(format!("no stored doctree for {docname:?}: {e}")))?;
        Doctree::from_bytes(&bytes)
            .map_err(|e| BuildError::Other(format!("corrupt doctree for {docname:?}: {e}")))
    }

    /// Return the resolved doctree for `docname`, ready for the write phase.
    ///
    /// Mirrors `BuildEnvironment.get_and_resolve_doctree`. Post-read
    /// transforms (cross-reference resolution, toctree expansion) belong to
    /// the domain machinery in **H3**/**H5** and are not implemented yet —
    /// this currently returns the stored doctree unchanged, which is
    /// correct as long as no domain has registered a transform.
    pub fn get_and_resolve_doctree(&self, docname: &str) -> Result<Doctree, BuildError> {
        let mut tree = self.get_doctree(docname)?;
        self.resolve_doctree_for_write(docname, &mut tree)?;
        Ok(tree)
    }

    pub(crate) fn resolve_doctree_for_write(
        &self,
        docname: &str,
        tree: &mut Doctree,
    ) -> Result<(), BuildError> {
        if crate::extensions::bibtex_enabled() {
            #[cfg(feature = "csl-citeproc")]
            self.resolve_bibtex_doctree(docname, tree)?;
            #[cfg(not(feature = "csl-citeproc"))]
            {
                let _ = docname;
                Self::resolve_bibtex_placeholders_without_csl(tree);
            }
        }
        Ok(())
    }

    #[cfg(feature = "csl-citeproc")]
    fn resolve_bibtex_doctree(&self, docname: &str, tree: &mut Doctree) -> Result<(), BuildError> {
        use crate::extensions::csl::{
            CitationCluster, CitationMode, DEFAULT_STYLE, parse_citation_targets,
            render_with_uncited,
        };
        use citeproc::prelude::{IncludeUncited, SupportedFormat};

        if !(0..tree.nodes_len()).any(|id| is_bibtex_placeholder(&tree.node(id).kind)) {
            return Ok(());
        }

        let bibliography = self.load_bibtex_database()?;
        let style = self
            .load_bibtex_style()?
            .unwrap_or_else(|| DEFAULT_STYLE.to_string());
        let mut docnames: Vec<String> = self.all_docs.keys().cloned().collect();
        if !docnames.iter().any(|name| name == docname) {
            docnames.push(docname.to_string());
        }
        docnames.sort();

        let mut clusters = Vec::new();
        let mut current_cluster_ids = HashMap::new();
        let mut current_citation_roles = HashMap::new();
        let mut current_citation_keys = HashMap::new();
        let mut current_citation_targets = HashMap::new();
        let mut current_footcite_refs = HashMap::new();
        let mut bibliography_nodes = Vec::new();
        let mut footbibliography_nodes = Vec::new();
        let mut include_all = false;
        for current_doc in docnames {
            let source_tree = if current_doc == docname {
                tree.clone()
            } else {
                self.get_doctree(&current_doc)?
            };
            let mut footnote_ids_by_key = HashMap::new();
            let mut pending_footnotes = Vec::new();
            let mut emitted_footnotes = HashSet::new();
            for node_id in 0..source_tree.nodes_len() {
                let NodeKind::Extension { class_name, attrs } = &source_tree.node(node_id).kind
                else {
                    continue;
                };
                if class_name == "BibtexBibliography" {
                    include_all |= matches!(
                        attrs.get("include_all"),
                        Some(NodeAttributeValue::Bool(true))
                    );
                    if current_doc == docname {
                        bibliography_nodes.push(node_id);
                    }
                    continue;
                }
                if class_name == "BibtexFootBibliography" {
                    if current_doc == docname {
                        footbibliography_nodes.push((node_id, pending_footnotes.clone()));
                    }
                    emitted_footnotes.extend(
                        pending_footnotes
                            .iter()
                            .map(|(key, _, _): &(String, u32, String)| key.clone()),
                    );
                    pending_footnotes.clear();
                    continue;
                }
                if class_name != "BibtexCitation" {
                    continue;
                }

                let role = node_attribute(attrs, "role").unwrap_or("cite").to_string();
                let targets =
                    parse_citation_targets(node_attribute(attrs, "keys").unwrap_or_default())
                        .map_err(|error| BuildError::Other(error.to_string()))?;
                let keys: Vec<_> = targets.iter().map(|target| target.key.clone()).collect();
                let footcite = role == "footcite" || role.starts_with("footcite:");
                let mut footcite_refs = Vec::new();
                let citations: Vec<_> = targets
                    .iter()
                    .map(|target| {
                        let mut citation = target.clone();
                        citation.mode = match role.as_str() {
                            "cite:t" | "cite:ts" | "cite:ct" | "cite:cts" | "footcite:t"
                            | "footcite:ts" | "footcite:ct" | "footcite:cts" | "cite:author"
                            | "cite:authors" | "cite:authorpar" | "cite:authorpars"
                            | "cite:cauthor" | "cite:cauthors" | "cite:cauthorpar"
                            | "cite:cauthorpars" => Some(CitationMode::AuthorOnly),
                            "cite" | "cite:p" | "cite:ps" | "cite:alp" | "cite:alps"
                            | "cite:label" | "cite:labelpar" | "footcite" | "footcite:p"
                            | "footcite:ps" => None,
                            _ => None,
                        };
                        if footcite {
                            citation.prefix = None;
                            citation.suffix = None;
                        }
                        if footcite {
                            let key = &target.key;
                            let next_number = footnote_ids_by_key.len() as u32 + 1;
                            let (number, footnote_id) = footnote_ids_by_key
                                .entry(key.clone())
                                .or_insert_with(|| {
                                    (next_number, format!("bibtex-footnote-{next_number}"))
                                })
                                .clone();
                            let reference_id = format!(
                                "bibtex-footnote-reference-{node_id}-{}",
                                footcite_refs.len() + 1
                            );
                            footcite_refs.push((
                                number.to_string(),
                                footnote_id.clone(),
                                reference_id,
                            ));
                            if !emitted_footnotes.contains(key)
                                && !pending_footnotes
                                    .iter()
                                    .any(|(pending, _, _)| pending == key)
                            {
                                pending_footnotes.push((key.clone(), number, footnote_id));
                            }
                        }
                        citation
                    })
                    .collect();
                let cluster_id = format!("{current_doc}:{node_id}");
                if current_doc == docname {
                    current_cluster_ids.insert(node_id, cluster_id.clone());
                    current_citation_roles.insert(node_id, role);
                    current_citation_keys.insert(node_id, keys);
                    current_citation_targets.insert(node_id, targets.clone());
                    if footcite {
                        current_footcite_refs.insert(node_id, footcite_refs);
                    }
                }
                clusters.push(CitationCluster {
                    id: cluster_id,
                    citations,
                    note_number: None,
                });
            }
        }

        if clusters.is_empty() && bibliography_nodes.is_empty() && footbibliography_nodes.is_empty()
        {
            return Ok(());
        }
        let include_uncited = if include_all
            || self
                .config
                .get("bibtex_include_uncited")
                .and_then(|value| value.as_bool())
                .unwrap_or(false)
        {
            IncludeUncited::All
        } else {
            IncludeUncited::None
        };
        let rendered = render_with_uncited(
            &bibliography,
            &style,
            &clusters,
            SupportedFormat::Plain,
            include_uncited,
        )
        .map_err(|error| BuildError::Other(error.to_string()))?;
        let rendered_clusters: HashMap<_, _> = rendered
            .clusters
            .into_iter()
            .map(|cluster| (cluster.id, cluster.value))
            .collect();
        let bibliography_by_key: HashMap<_, _> = rendered
            .bibliography
            .iter()
            .map(|entry| (entry.key.as_str(), entry.value.as_str()))
            .collect();
        let mut footnote_backrefs: HashMap<String, Vec<String>> = HashMap::new();

        for (node_id, cluster_id) in current_cluster_ids {
            let mut value = rendered_clusters
                .get(&cluster_id)
                .cloned()
                .unwrap_or_default();
            let role = current_citation_roles
                .get(&node_id)
                .map(String::as_str)
                .unwrap_or("cite");
            let keys = current_citation_keys
                .get(&node_id)
                .cloned()
                .unwrap_or_default();
            let targets = current_citation_targets
                .remove(&node_id)
                .unwrap_or_default();
            if role == "cite:empty" {
                tree.set_kind(node_id, NodeKind::Text(String::new()));
                continue;
            }
            if matches!(role, "cite:label" | "cite:labelpar") {
                value = keys.join(", ");
                if role == "cite:labelpar" && !value.is_empty() {
                    value = format!("({value})");
                }
            }
            if matches!(
                role,
                "cite:ps"
                    | "cite:ts"
                    | "cite:cts"
                    | "cite:alps"
                    | "footcite:ps"
                    | "footcite:ts"
                    | "footcite:cts"
            ) {
                value = full_author_citation(&bibliography, &targets, role);
            }
            if matches!(
                role,
                "cite:authors" | "cite:authorpars" | "cite:cauthors" | "cite:cauthorpars"
            ) {
                value = keys
                    .iter()
                    .filter_map(|key| bibliography.get(key))
                    .map(citation_author_names)
                    .filter(|authors| !authors.is_empty())
                    .collect::<Vec<_>>()
                    .join("; ");
            }
            if matches!(role, "cite:year" | "cite:yearpar") {
                let keys = current_citation_keys.remove(&node_id).unwrap_or_default();
                value = citation_years(&bibliography, &keys).join(", ");
                if role == "cite:yearpar" && !value.is_empty() {
                    value = format!("({value})");
                }
            }
            if matches!(role, "cite:t" | "cite:ct" | "footcite:t" | "footcite:ct") {
                let keys = current_citation_keys.remove(&node_id).unwrap_or_default();
                let years = citation_years(&bibliography, &keys);
                if !years.is_empty() {
                    value.push_str(&format!(" ({})", years.join(", ")));
                }
            }
            if matches!(
                role,
                "cite:ct"
                    | "cite:cts"
                    | "footcite:ct"
                    | "footcite:cts"
                    | "cite:cauthor"
                    | "cite:cauthors"
                    | "cite:cauthorpar"
                    | "cite:cauthorpars"
            ) {
                if let Some(first_char) = value.chars().next() {
                    let first_len = first_char.len_utf8();
                    let capitalized = value[..first_len].to_uppercase();
                    value.replace_range(..first_len, &capitalized);
                }
            }
            if matches!(
                role,
                "cite:alp" | "cite:alps" | "cite:author" | "cite:cauthor"
            ) && value.starts_with('(')
                && value.ends_with(')')
            {
                value = value[1..value.len() - 1].to_string();
            }
            if matches!(
                role,
                "cite:authorpar" | "cite:authorpars" | "cite:cauthorpar" | "cite:cauthorpars"
            ) && !value.is_empty()
            {
                value = format!("({value})");
            }
            if role == "footcite" || role.starts_with("footcite:") {
                tree.set_kind(
                    node_id,
                    NodeKind::Inline {
                        classes: "footcite".into(),
                    },
                );
                if matches!(
                    role,
                    "footcite:t" | "footcite:ts" | "footcite:ct" | "footcite:cts"
                ) {
                    tree.append(node_id, NodeKind::Text(value));
                }
                for (number, footnote_id, reference_id) in
                    current_footcite_refs.remove(&node_id).unwrap_or_default()
                {
                    let reference = tree.append(
                        node_id,
                        NodeKind::FootnoteReference {
                            ids: reference_id.clone(),
                            refid: footnote_id.clone(),
                            auto: None,
                        },
                    );
                    tree.append(reference, NodeKind::Text(number));
                    footnote_backrefs
                        .entry(footnote_id)
                        .or_default()
                        .push(reference_id);
                }
            } else {
                tree.set_kind(node_id, NodeKind::Text(value));
            }
        }
        for node_id in bibliography_nodes {
            tree.set_kind(
                node_id,
                NodeKind::Container {
                    classes: "bibtex-bibliography".into(),
                },
            );
            let list = tree.append(node_id, NodeKind::BulletList { bullet: '*' });
            for entry in &rendered.bibliography {
                let item = tree.append(list, NodeKind::ListItem);
                tree.append(
                    item,
                    NodeKind::Target {
                        ids: format!("bibtex-{}", entry.key),
                        names: entry.key.clone(),
                        refuri: String::new(),
                        anonymous: false,
                    },
                );
                let paragraph = tree.append(item, NodeKind::Paragraph);
                tree.append(paragraph, NodeKind::Text(entry.value.clone()));
            }
        }
        for (node_id, entries) in footbibliography_nodes {
            tree.set_kind(
                node_id,
                NodeKind::Container {
                    classes: "footbibliography".into(),
                },
            );
            for (key, number, footnote_id) in entries {
                let Some(value) = bibliography_by_key.get(key.as_str()) else {
                    continue;
                };
                let backrefs = footnote_backrefs
                    .get(&footnote_id)
                    .map(|references| references.join(" "))
                    .unwrap_or_default();
                let footnote = tree.append(
                    node_id,
                    NodeKind::Footnote {
                        ids: footnote_id,
                        names: number.to_string(),
                        backrefs,
                        auto: None,
                    },
                );
                let label = tree.append(footnote, NodeKind::Label);
                tree.append(label, NodeKind::Text(number.to_string()));
                let paragraph = tree.append(footnote, NodeKind::Paragraph);
                tree.append(paragraph, NodeKind::Text((*value).to_string()));
            }
        }
        Ok(())
    }

    #[cfg(feature = "csl-citeproc")]
    fn load_bibtex_database(&self) -> Result<crate::extensions::bibtex::Bibliography, BuildError> {
        let paths = self
            .config
            .get("bibtex_bibfiles")
            .and_then(|value| value.as_list().map(|values| values.to_vec()))
            .unwrap_or_default();
        let mut sources = Vec::new();
        for value in paths {
            let Some(path) = value.as_str() else {
                continue;
            };
            let path = Path::new(path);
            let path = if path.is_absolute() {
                path.to_path_buf()
            } else {
                self.srcdir.join(path)
            };
            let content =
                read_source_file(&path, &self.config.source_encoding()).map_err(|error| {
                    BuildError::Other(format!(
                        "failed to read bibliography {}: {error}",
                        path.display()
                    ))
                })?;
            sources.push((path.display().to_string(), content));
        }
        let mut bibliography = crate::extensions::bibtex::Bibliography::parse_files(sources)
            .map_err(|error| BuildError::Other(error.to_string()))?;
        crate::extensions::linked_data::enrich_bibliography(
            &mut bibliography,
            &self.config,
            &self.srcdir,
        )
        .map_err(|error| BuildError::Other(error.to_string()))?;
        Ok(bibliography)
    }

    #[cfg(feature = "csl-citeproc")]
    fn load_bibtex_style(&self) -> Result<Option<String>, BuildError> {
        let Some(style_path) = self
            .config
            .get("bibtex_csl_style")
            .and_then(|value| value.as_str().map(str::to_owned))
            .filter(|value| !value.trim().is_empty())
        else {
            return Ok(None);
        };
        let path = Path::new(&style_path);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.srcdir.join(path)
        };
        read_source_file(&path, &self.config.source_encoding())
            .map(Some)
            .map_err(|error| {
                BuildError::Other(format!(
                    "failed to read CSL style {}: {error}",
                    path.display()
                ))
            })
    }

    #[cfg(not(feature = "csl-citeproc"))]
    fn resolve_bibtex_placeholders_without_csl(tree: &mut Doctree) {
        for node_id in 0..tree.nodes_len() {
            let kind = tree.node(node_id).kind.clone();
            match kind {
                NodeKind::Extension { class_name, attrs } if class_name == "BibtexCitation" => {
                    let keys = node_attribute(&attrs, "keys").unwrap_or_default();
                    let text = if node_attribute(&attrs, "role") == Some("cite:empty") {
                        eprintln!(
                            "WARNING: :cite:empty keys {keys:?} cannot be registered without the csl-citeproc feature"
                        );
                        String::new()
                    } else {
                        format!("[{keys}]")
                    };
                    tree.set_kind(node_id, NodeKind::Text(text));
                }
                NodeKind::Extension { class_name, .. }
                    if matches!(
                        class_name.as_str(),
                        "BibtexBibliography" | "BibtexFootBibliography"
                    ) =>
                {
                    tree.set_kind(
                        node_id,
                        NodeKind::SystemMessage {
                            level: 2,
                            line: tree.node(node_id).line,
                            ty: "WARNING",
                            ids: String::new(),
                            backrefs: String::new(),
                        },
                    );
                }
                _ => {}
            }
        }
    }

    /// # H2c: read phase
    ///
    /// Read every doc in [`found_docs`](Self::found_docs), recording titles
    /// and toctree entries, and persisting each parsed doctree to the store
    /// so the write phase can retrieve it without re-parsing. Returns the
    /// docnames processed, in sorted order.
    ///
    /// Mirrors the per-document loop inside `Sphinx.read()` /
    /// `BuildEnvironment.read_doc`. UID-based versioning
    /// (`apply_uid_transform`, incremental rebuild) and full toctree/include
    /// directive parsing (currently a text-level scan — see
    /// [`scan_toctree_entries`]) are accepted deviations for this phase of
    /// the port; they are picked up again in **H8** and **H3a**
    /// respectively.
    pub fn read_all(&mut self) -> Result<Vec<String>, BuildError> {
        self.register_yaml_notebooks()?;
        let mut docnames: Vec<String> = self.found_docs().iter().cloned().collect();
        docnames.sort();
        self.read_all_impl(docnames, None)
    }

    /// Same as [`read_all`](Self::read_all), but emits `source-read`
    /// (before each document is parsed) and `doctree-read` (after it is
    /// stored) on `events` — the **H4a** per-document event hooks used by
    /// [`crate::application::SphinxApp::read`].
    pub fn read_all_with_events(
        &mut self,
        events: &crate::app_events::SharedEvents,
    ) -> Result<Vec<String>, BuildError> {
        self.register_yaml_notebooks()?;
        let mut docnames: Vec<String> = self.found_docs().iter().cloned().collect();
        docnames.sort();
        self.read_all_impl(docnames, Some(events))
    }

    /// Read exactly `docnames` (parsed, domain-scanned, and persisted to
    /// the doctree store — same per-document work `read_all` does),
    /// rather than every [`found_docs`](Self::found_docs) entry.
    ///
    /// Used by [`crate::application::SphinxApp::read`]'s **H8a**
    /// incremental path to re-read only the documents `get_outdated`
    /// reported as added/changed, leaving already-up-to-date documents'
    /// persisted doctrees and domain data (restored by
    /// [`apply_persisted`](Self::apply_persisted)) untouched.
    pub fn read_docs(
        &mut self,
        docnames: Vec<String>,
        events: Option<&crate::app_events::SharedEvents>,
    ) -> Result<Vec<String>, BuildError> {
        self.read_all_impl(docnames, events)
    }

    pub fn take_domain_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.domain_warnings)
    }

    fn cpp_role_target_warnings(&self, docname: &str) -> Vec<String> {
        fn role_accepts_target_type(reftype: &str, object_type: &str) -> bool {
            match object_type {
                "class" | "struct" => matches!(reftype, "class" | "struct" | "type"),
                "union" => matches!(reftype, "union" | "type"),
                "function" => matches!(reftype, "func" | "type"),
                "member" | "var" => matches!(reftype, "member" | "var"),
                "type" => reftype == "type",
                "concept" => reftype == "concept",
                "enum" => matches!(reftype, "enum" | "type"),
                "enumerator" => reftype == "enumerator",
                "functionParam" => matches!(reftype, "member" | "var"),
                "templateParam" => {
                    matches!(
                        reftype,
                        "class" | "struct" | "union" | "member" | "var" | "type"
                    )
                }
                _ => true,
            }
        }

        self.pending_xrefs
            .get(docname)
            .into_iter()
            .flatten()
            .filter_map(|xref| {
                if xref.domain != "cpp" {
                    return None;
                }
                if !matches!(
                    xref.reftype.as_str(),
                    "class"
                        | "struct"
                        | "union"
                        | "func"
                        | "function"
                        | "member"
                        | "var"
                        | "type"
                        | "concept"
                        | "enum"
                        | "enumerator"
                ) {
                    return None;
                }
                let object_type = self.cpp_domain.object_type_for_target(&xref.target)?;
                let object_type = if object_type == "var" {
                    "member"
                } else {
                    object_type
                };
                if role_accepts_target_type(&xref.reftype, object_type) {
                    return None;
                }
                Some(format!(
                    "{docname}:{}: WARNING: cpp:{} targets a {object_type} ({}).",
                    xref.line, xref.reftype, xref.target
                ))
            })
            .collect()
    }

    fn anonymous_scope_reference_warnings(&self, docname: &str, tree: &Doctree) -> Vec<String> {
        use crate::domains::Domain as _;

        if !self.config.nitpicky() {
            return Vec::new();
        }

        let mut warnings = Vec::new();
        for node_id in 0..tree.nodes_len() {
            let NodeKind::ObjectDescription {
                classes, sig_text, ..
            } = &tree.node(node_id).kind
            else {
                continue;
            };
            let domain = if classes.split_whitespace().any(|class| class == "c") {
                "c"
            } else if classes.split_whitespace().any(|class| class == "cpp") {
                "cpp"
            } else {
                continue;
            };
            let Some((_, declaration)) = sig_text.split_once(' ') else {
                continue;
            };
            let Some(name) = declaration.split_whitespace().next() else {
                continue;
            };
            let scopes = if domain == "c" {
                name.split('.').collect::<Vec<_>>()
            } else {
                name.split("::").collect::<Vec<_>>()
            };
            for scope in scopes.iter().take(scopes.len().saturating_sub(1)) {
                if !scope.starts_with('@') {
                    continue;
                }
                let resolved = if domain == "c" {
                    self.c_domain
                        .resolve_xref(self, docname, "any", scope)
                        .is_some()
                } else {
                    self.cpp_domain
                        .resolve_xref(self, docname, "any", scope)
                        .is_some()
                };
                if !resolved {
                    warnings.push(format!(
                        "{docname}:{}: WARNING: {domain}:identifier reference target not found: {scope}",
                        tree.node(node_id).line.unwrap_or(1)
                    ));
                }
            }
        }
        warnings
    }

    fn read_all_impl(
        &mut self,
        docnames: Vec<String>,
        events: Option<&crate::app_events::SharedEvents>,
    ) -> Result<Vec<String>, BuildError> {
        use crate::app_events::EventArg;

        self.domain_warnings.clear();
        for docname in &docnames {
            let path = self.doc2path(docname);
            let source = read_source_file(&path, &self.config.source_encoding()).map_err(|e| {
                BuildError::Other(format!("failed to read {}: {e}", path.display()))
            })?;

            if let Some(events) = events {
                events
                    .borrow_mut()
                    .emit(
                        "source-read",
                        &[
                            EventArg::Str(docname.clone()),
                            EventArg::StrList(vec![source.clone()]),
                        ],
                    )
                    .map_err(|e| BuildError::Other(e.0))?;
            }

            self.read_one_with_source(docname, &source)?;

            if let Some(events) = events {
                // Read the just-stored doctree back so listeners get a
                // real, `.findall()`-capable object (see `EventArg::Doctree`'s
                // doc comment for the accepted "not read back after mutation"
                // deviation) instead of the docname string upstream's
                // `doctree-read(app, doctree)` never actually passes.
                let tree = self.get_doctree(docname)?;
                events
                    .borrow_mut()
                    .emit("doctree-read", &[EventArg::Doctree(tree)])
                    .map_err(|e| BuildError::Other(e.0))?;
            }
        }

        // Domain inventories are complete only after every selected document
        // has been read. Rewrite pending xrefs once at that boundary so all
        // builders consume the same persisted doctree instead of each builder
        // repeating the resolution walk during rendering.
        let mut stored_docnames: Vec<String> = self.all_docs.keys().cloned().collect();
        stored_docnames.sort();
        for docname in stored_docnames {
            let mut tree = self.get_doctree(&docname)?;
            let role_warnings = self.cpp_role_target_warnings(&docname);
            self.domain_warnings.extend(role_warnings);
            let scope_warnings = self.anonymous_scope_reference_warnings(&docname, &tree);
            self.domain_warnings.extend(scope_warnings);
            self.resolve_xref_nodes(&mut tree, &docname);
            self.store_doctree(&docname, &tree)?;
        }

        Ok(docnames)
    }

    /// Parse, domain-scan, and persist a single document, reading its
    /// source from disk itself. Thin wrapper around
    /// [`read_one_with_source`](Self::read_one_with_source) — see that
    /// method for the actual body and for why callers that need to fire
    /// the upstream `source-read` event (with its mutable `source: list[str]`
    /// argument) should read the file *themselves* and call
    /// [`read_one_with_source`](Self::read_one_with_source) directly
    /// instead.
    pub fn read_one(&mut self, docname: &str) -> Result<(), BuildError> {
        let path = self.doc2path(docname);
        let source = read_source_file(&path, &self.config.source_encoding())
            .map_err(|e| BuildError::Other(format!("failed to read {}: {e}", path.display())))?;
        self.read_one_with_source(docname, &source)
    }

    /// Parse, domain-scan, and persist a single document from an
    /// already-read `source` string — the per-document body of
    /// [`read_all_impl`](Self::read_all_impl), factored out so
    /// [`crate::application::SphinxApp::read`] can call it with only a
    /// short-lived `RefCell` borrow (see `SharedEnv`'s doc comment): holding
    /// a `borrow_mut()` across the surrounding `source-read`/`doctree-read`
    /// event emissions would panic if a Python listener on either event
    /// touches `app.env` (the exact same `Rc<RefCell<_>>`) while that
    /// borrow is live.
    ///
    /// Taking `source` as a parameter (rather than reading the file here)
    /// lets a caller emit the upstream `source-read` event — whose second
    /// argument is the mutable `source: list[str]` a listener may rewrite
    /// in place — *before* parsing, and feed back whatever content that
    /// event left behind. **Accepted deviation:** this port does not
    /// currently read back a Python listener's in-place edit to that list
    /// (would need `emit`'s generic `EventArg` bus to support an
    /// after-the-fact readback of a mutable arg); `source` is always
    /// exactly the file's on-disk content.
    pub fn read_one_with_source(&mut self, docname: &str, source: &str) -> Result<(), BuildError> {
        self.source_contents
            .insert(docname.to_owned(), source.to_owned());
        self.dependencies.remove(docname);
        self.included.remove(docname);
        self.metadata.remove(docname);
        self.note_configured_bibliography_dependencies_for(docname);
        let doc_path = self.doc2path(docname);
        if matches!(self.parser_for_path(&doc_path).as_str(), "tex" | "latex") {
            let split = docutilsrs::split_tex_frontmatter(source);
            if let Some(serde_yaml::Value::Mapping(map)) = split.front_matter {
                let doc_meta = self.metadata.entry(docname.to_owned()).or_default();
                for (k, v) in map {
                    let Some(key) = k.as_str().map(str::to_string) else {
                        continue;
                    };
                    let val = match v {
                        serde_yaml::Value::String(s) => Some(s),
                        serde_yaml::Value::Number(n) => Some(n.to_string()),
                        serde_yaml::Value::Bool(b) => Some(b.to_string()),
                        serde_yaml::Value::Sequence(seq) => {
                            let items: Vec<String> = seq
                                .into_iter()
                                .filter_map(|item| match item {
                                    serde_yaml::Value::String(s) => Some(s),
                                    serde_yaml::Value::Number(n) => Some(n.to_string()),
                                    serde_yaml::Value::Bool(b) => Some(b.to_string()),
                                    _ => None,
                                })
                                .collect();
                            (!items.is_empty()).then(|| items.join(", "))
                        }
                        _ => None,
                    };
                    if let Some(val) = val {
                        doc_meta.insert(key, val);
                    }
                }
            }
        }
        let file_insertion_enabled = self.config.file_insertion_enabled();
        let yaml_source = expand_yaml_toctree_directives_with_options(
            source,
            &self.srcdir,
            file_insertion_enabled,
        )?;
        let source_dir = self
            .doc2path(docname)
            .parent()
            .unwrap_or(self.srcdir.as_path())
            .to_path_buf();
        let (included_source, rst_include_deps) = if file_insertion_enabled {
            expand_rst_includes_with_dependencies(
                &yaml_source,
                &source_dir,
                &self.config.source_encoding(),
            )
        } else {
            (yaml_source, Vec::new())
        };
        let (included_source, rst_literalinclude_deps) = if file_insertion_enabled {
            expand_rst_literalincludes_with_dependencies(
                &included_source,
                &source_dir,
                &self.config.source_encoding(),
            )
        } else {
            (included_source, Vec::new())
        };
        let qualified_source = qualify_rst_directive_options(&included_source);
        let source = qualified_source.as_deref().unwrap_or(&included_source);
        let primary_domain_source = self.config.get("primary_domain").and_then(|value| {
            qualify_primary_domain_directives(source, value.as_str().unwrap_or_default())
        });
        let source = primary_domain_source.as_deref().unwrap_or(source);
        let default_domain_source = qualify_cpp_default_domain(source);
        let source = default_domain_source.as_deref().unwrap_or(source);
        let expanded_source = self.expand_autodoc(source);
        let autodoc_source = expanded_source.as_deref().unwrap_or(source);
        let expanded_attribute_docs = self.expand_autoattribute_docs(autodoc_source);
        let source = expanded_attribute_docs.as_deref().unwrap_or(autodoc_source);
        let (expanded_lean_source, lean_snapshots) =
            self.expand_lean_module_directives(docname, source)?;
        let source = expanded_lean_source.as_deref().unwrap_or(source);
        let (expanded_rust_source, rust_snapshots, rust_source_deps) =
            self.expand_rust_module_directives(docname, source)?;
        let source = expanded_rust_source.as_deref().unwrap_or(source);
        let expanded_outline_source = self.expand_outline_directives(docname, source)?;
        let source = expanded_outline_source.as_deref().unwrap_or(source);
        let expanded_grep_source = self.expand_sphinxgrep_directives(docname, source)?;
        let source = expanded_grep_source.as_deref().unwrap_or(source);
        let highlighted_source = self.apply_highlight_language(source);
        let parse_source = highlighted_source.as_deref().unwrap_or(source);
        let (mut tree, myst_includes) =
            self.parse_source_with_dependencies(docname, parse_source)?;
        self.metadata
            .entry(docname.to_owned())
            .or_default()
            .extend(take_sphinx_docinfo_fields(&mut tree));
        if self.config.strip_signature_backslash() {
            self.domain_warnings
                .extend(signature_expression_fallback_warnings(docname, &tree));
        }

        let title = Self::document_title_from_tree(&tree)
            .unwrap_or_else(|| docname.rsplit('/').next().unwrap_or(docname).to_string());
        self.set_title(docname.to_string(), title);

        // Blank out code-block/literal-block bodies before text-scanning
        // for directives: a documentation page that *illustrates*
        // `.. toctree::`/`.. include::` syntax inside a
        // `.. code-block:: rst` example (as Sphinx's own docs do) must not
        // have that example misread as a real directive.
        let scan_source = strip_opaque_literal_blocks(parse_source);

        // `.. toctree::` entries are written *relative to the directory
        // containing this document* (e.g. `tutorial/index.rst` listing
        // `getting-started` really means `tutorial/getting-started`), not
        // relative to the project root. Mirrors upstream
        // `sphinx.util.docname_join` / `TocTree.run()` qualifying each
        // entry against its own docname before recording it — without
        // this, `toctree_includes`/sidebar-nav lookups keyed by the real
        // docname (`env.titles`, `get_target_uri`, ...) would silently
        // miss every non-root-level toctree entry.
        let entries: Vec<String> = scan_toctree_entries(&scan_source)
            .into_iter()
            .map(|entry| docname_join(docname, &entry))
            .collect();
        let hidden_entries = scan_hidden_toctree_entries_with_titles_mode(&scan_source, true);
        for (entry, title) in &hidden_entries {
            if let Some(title) = title {
                self.longtitles
                    .insert(docname_join(docname, entry), title.clone());
            }
        }
        for (entry, title) in scan_toctree_entries_with_titles(&scan_source) {
            if let Some(title) = title {
                self.longtitles.insert(docname_join(docname, &entry), title);
            }
        }
        if !entries.is_empty() {
            self.note_toctree(docname.to_string(), entries);
        }
        self.note_hidden_toctree(
            docname.to_string(),
            hidden_entries
                .into_iter()
                .map(|(entry, _)| docname_join(docname, &entry))
                .collect(),
        );

        for dep_path in rst_include_deps {
            self.note_dependency(docname.to_string(), self.relative_dep_path(&dep_path));
            self.note_included(docname, &dep_path);
        }
        for dep_path in rst_literalinclude_deps {
            self.note_dependency(docname.to_string(), self.relative_dep_path(&dep_path));
        }
        for inc in myst_includes {
            self.note_dependency(docname.to_string(), self.relative_dep_path(&inc.path));
            if !inc.is_literal {
                self.note_included(docname, &inc.path);
            }
        }
        for include in scan_include_entries(&scan_source) {
            if include.starts_with('<') && include.ends_with('>') {
                continue;
            }
            let dep_path = source_dir.join(&include);
            self.note_dependency(docname.to_string(), self.relative_dep_path(&dep_path));
            self.note_included(docname, &dep_path);
        }

        for dep_path in rust_source_deps {
            self.note_dependency(docname.to_string(), self.relative_dep_path(&dep_path));
        }

        self.note_domain_data(docname, parse_source);
        self.qualify_python_object_ids(&mut tree, docname);
        for mut snapshot in lean_snapshots.into_iter().chain(rust_snapshots) {
            if snapshot.language == SourceLanguage::Lean {
                let (scanned_lean, _) = scan::scan_lean_domain_declarations(docname, parse_source);
                for extra in scanned_lean {
                    if !snapshot.declarations.iter().any(|existing| {
                        existing.qualified_name == extra.qualified_name
                            && existing.kind == extra.kind
                    }) {
                        snapshot.declarations.push(extra);
                    }
                }
            }
            snapshot.normalize_and_sort();
            self.note_source_snapshot(docname, snapshot)
                .map_err(|error| BuildError::Other(error.to_string()))?;
        }
        self.note_family_domain_data(docname, source, &tree)?;
        apply_signature_line_wrapping(&mut tree, source, &self.config)?;

        self.store_doctree(docname, &tree)?;
        self.record_doc_read(docname.to_string(), now_micros());

        Ok(())
    }

    fn document_title_from_tree(tree: &Doctree) -> Option<String> {
        let root = tree.root();
        if let NodeKind::Document { title, .. } = &tree.node(root).kind {
            if !title.is_empty() {
                return Some(title.clone());
            }
        }

        for &child in &tree.node(root).children {
            if !matches!(tree.node(child).kind, NodeKind::Section { .. }) {
                continue;
            }
            for &section_child in &tree.node(child).children {
                if !matches!(tree.node(section_child).kind, NodeKind::Title) {
                    continue;
                }
                let mut text = String::new();
                let mut pending = vec![section_child];
                while let Some(node_id) = pending.pop() {
                    if let NodeKind::Text(value) = &tree.node(node_id).kind {
                        text.push_str(value);
                    }
                    pending.extend(tree.node(node_id).children.iter().rev().copied());
                }
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
        None
    }

    /// Expand the top-level `automodule` directive before docutils parsing.
    ///
    /// The autodoc renderer already owns the static/runtime import fallback;
    /// this small integration point makes its generated RST participate in
    /// the normal parser pipeline, including native code-block highlighting.
    fn expand_autodoc(&self, source: &str) -> Option<String> {
        let lines: Vec<&str> = source.lines().collect();
        let mut output: Vec<String> = Vec::with_capacity(lines.len());
        let mut changed = false;
        let mut index = 0;
        let mut current_module = None;

        while index < lines.len() {
            let line = lines[index];
            let trimmed = line.trim_start();
            let indent = line.len() - trimmed.len();
            if indent == 0 {
                if let Some(module_name) = [
                    ".. module::",
                    ".. currentmodule::",
                    ".. py:module::",
                    ".. py:currentmodule::",
                ]
                .iter()
                .find_map(|prefix| trimmed.strip_prefix(prefix))
                {
                    current_module = Some(module_name.trim().to_string());
                }
            }

            if indent == 0 && trimmed.starts_with(".. automodule::") {
                let module_name = trimmed[15..].trim();
                if !module_name.is_empty()
                    && let Some(path) = self.resolve_python_module(module_name)
                {
                    let mut pairs = Vec::new();
                    let mut next = index + 1;
                    while next < lines.len() {
                        let option = lines[next].trim();
                        if let Some(option) = option.strip_prefix(':')
                            && let Some((name, value)) = option.split_once(':')
                        {
                            pairs.push((name.trim().to_string(), value.trim().to_string()));
                            next += 1;
                            continue;
                        }
                        if option.is_empty() {
                            next += 1;
                        }
                        break;
                    }
                    let options = crate::autodoc::AutodocOptions::from_option_pairs(&pairs);
                    if let Ok(rendered) =
                        crate::autodoc::document_module_auto(&path, module_name, &options, &[])
                    {
                        output.extend(rendered.lines().map(str::to_owned));
                        output.push(String::new());
                        index = next;
                        changed = true;
                        continue;
                    }
                }
            }

            let autoexception_target = trimmed.strip_prefix(".. autoexception::");
            let autoclass_target = trimmed.strip_prefix(".. autoclass::");
            if indent == 0
                && let Some(target) = autoclass_target.or(autoexception_target)
            {
                let is_autoexception = autoexception_target.is_some();
                let target = target.trim();
                let signature_start = target.find('(').unwrap_or(target.len());
                let target_name = target[..signature_start].trim();
                let explicit_signature = target[signature_start..].trim();
                let (module_name, class_name) = target_name
                    .rsplit_once('.')
                    .map(|(module_name, class_name)| {
                        (module_name.to_string(), class_name.to_string())
                    })
                    .or_else(|| {
                        current_module
                            .as_ref()
                            .map(|module_name| (module_name.clone(), target_name.to_string()))
                    })
                    .unwrap_or_default();
                let qualified_target = if target_name.contains('.') {
                    target_name.to_string()
                } else if !module_name.is_empty() {
                    format!("{module_name}.{class_name}")
                } else {
                    target_name.to_string()
                };
                if !module_name.is_empty()
                    && !class_name.is_empty()
                    && let Some(path) = self.resolve_python_module(&module_name)
                {
                    let mut pairs = Vec::new();
                    let mut next = index + 1;
                    while next < lines.len() {
                        let option = lines[next].trim();
                        if let Some(option) = option.strip_prefix(':')
                            && let Some((name, value)) = option.split_once(':')
                        {
                            pairs.push((name.trim().to_string(), value.trim().to_string()));
                            next += 1;
                            continue;
                        }
                        if option.is_empty() {
                            next += 1;
                        }
                        break;
                    }
                    let options = crate::autodoc::AutodocOptions::from_option_pairs(&pairs);
                    if let Ok(rendered) = crate::autodoc::document_class_auto(
                        &path,
                        &module_name,
                        &class_name,
                        &qualified_target,
                        &options,
                        &[],
                    ) {
                        let rendered = if is_autoexception {
                            rendered.replacen(".. py:class::", ".. py:exception::", 1)
                        } else {
                            rendered
                        };
                        let rendered = if explicit_signature.is_empty() {
                            rendered
                        } else {
                            let line_end = rendered.find('\n').unwrap_or(rendered.len());
                            let first_line = &rendered[..line_end];
                            let directive = first_line
                                .split_once("::")
                                .map(|(directive, _)| directive)
                                .unwrap_or(first_line);
                            format!(
                                "{directive}:: {qualified_target}{explicit_signature}{}",
                                &rendered[line_end..]
                            )
                        };
                        output.extend(rendered.lines().map(str::to_owned));
                        output.push(String::new());
                        index = next;
                        changed = true;
                        continue;
                    }
                }
            }

            if indent == 0
                && let Some(target) = trimmed.strip_prefix(".. autodata::")
            {
                let target = target.trim();
                let (module_name, object_name) = target
                    .rsplit_once('.')
                    .map(|(module_name, object_name)| {
                        (module_name.to_string(), object_name.to_string())
                    })
                    .or_else(|| {
                        current_module
                            .as_ref()
                            .map(|module_name| (module_name.clone(), target.to_string()))
                    })
                    .unwrap_or_default();
                if !module_name.is_empty() && !object_name.is_empty() {
                    let prefix = &line[..line.len() - trimmed.len()];
                    let qualified_name = format!("{module_name}.{object_name}");
                    let attribute_info = if self.resolve_python_module(&module_name).is_some() {
                        match crate::autodoc_runtime::introspect_module_attribute(
                            &module_name,
                            &object_name,
                            &[],
                        ) {
                            Ok(attribute_info) => attribute_info,
                            Err(error) => {
                                eprintln!(
                                    "Warning: autodoc: cannot introspect {qualified_name}: {error}"
                                );
                                None
                            }
                        }
                    } else {
                        None
                    };
                    let signature_suffix = attribute_info
                        .as_ref()
                        .map(|attribute_info| attribute_info.signature_suffix.as_str())
                        .unwrap_or_default();
                    output.push(format!(
                        "{prefix}.. py:data:: {qualified_name}{signature_suffix}"
                    ));
                    if let Some(docstring) = attribute_info
                        .and_then(|attribute_info| attribute_info.docstring)
                        .filter(|docstring| !docstring.is_empty())
                    {
                        output.push(String::new());
                        output.extend(docstring.lines().map(|doc_line| {
                            if doc_line.is_empty() {
                                String::new()
                            } else {
                                format!("{}{}", " ".repeat(indent + 3), doc_line)
                            }
                        }));
                        output.push(String::new());
                    }
                    changed = true;
                    index += 1;
                    continue;
                }
            }

            if indent == 0
                && let Some(target) = trimmed
                    .strip_prefix(".. autofunction::")
                    .or_else(|| trimmed.strip_prefix(".. py:autofunction::"))
            {
                let target = target.trim();
                let target_name = target
                    .split_once('(')
                    .map(|(name, _)| name.trim())
                    .unwrap_or(target);
                let (module_name, function_name) = target_name
                    .rsplit_once('.')
                    .map(|(module_name, function_name)| {
                        (module_name.to_string(), function_name.to_string())
                    })
                    .or_else(|| {
                        current_module
                            .as_ref()
                            .map(|module_name| (module_name.clone(), target_name.to_string()))
                    })
                    .unwrap_or_default();
                let qualified_target = if target_name.contains('.') {
                    target_name.to_string()
                } else if !module_name.is_empty() {
                    format!("{module_name}.{function_name}")
                } else {
                    target_name.to_string()
                };
                if !module_name.is_empty()
                    && !function_name.is_empty()
                    && let Some(path) = self.resolve_python_module(&module_name)
                {
                    let mut next = index + 1;
                    while next < lines.len() {
                        let option = lines[next].trim();
                        if option.starts_with(':') {
                            next += 1;
                            continue;
                        }
                        if option.is_empty() {
                            next += 1;
                        }
                        break;
                    }
                    if let Ok(rendered) = crate::autodoc::document_function_auto(
                        &path,
                        &module_name,
                        &function_name,
                        &qualified_target,
                        &[],
                    ) {
                        output.extend(rendered.lines().map(str::to_owned));
                        output.push(String::new());
                        index = next;
                        changed = true;
                        continue;
                    }
                }
            }
            output.push(line.to_owned());
            index += 1;
        }

        changed.then(|| output.join("\n"))
    }

    fn expand_autoattribute_docs(&self, source: &str) -> Option<String> {
        let lines: Vec<&str> = source.lines().collect();
        let mut output = Vec::with_capacity(lines.len());
        let mut module_name = String::new();
        let mut class_context: Option<(usize, String)> = None;
        let mut literal_block_indent = None;
        let mut continuation_shift: Option<(usize, usize)> = None;
        let mut changed = false;

        for line in &lines {
            let trimmed = line.trim_start();
            let indent = source_indentation(line);
            if let Some(base_indent) = literal_block_indent {
                if trimmed.is_empty() || indent > base_indent {
                    output.push((*line).to_string());
                    continue;
                }
                literal_block_indent = None;
            }

            if let Some((directive_indent, shift)) = continuation_shift {
                if trimmed.is_empty() {
                    continuation_shift = None;
                } else if indent > directive_indent {
                    output.push(format!("{}{}", " ".repeat(indent + shift), trimmed));
                    continue;
                } else {
                    continuation_shift = None;
                }
            }

            if !trimmed.is_empty()
                && class_context
                    .as_ref()
                    .is_some_and(|(class_indent, _)| indent <= *class_indent)
            {
                class_context = None;
            }

            if [
                ".. code-block::",
                ".. code::",
                ".. sourcecode::",
                ".. raw::",
            ]
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
            {
                literal_block_indent = Some(indent);
                output.push((*line).to_string());
                continue;
            }

            let module_directive = [
                ".. module::",
                ".. currentmodule::",
                ".. py:module::",
                ".. py:currentmodule::",
            ]
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix));
            if let Some(name) = module_directive {
                module_name = name.trim().to_string();
                class_context = None;
                output.push((*line).to_string());
                continue;
            }

            let class_directive = [
                ".. class::",
                ".. autoclass::",
                ".. py:class::",
                ".. py:exception::",
            ]
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix));
            if let Some(name) = class_directive {
                let raw_name = name.trim();
                let signature_start = raw_name.find('(').unwrap_or(raw_name.len());
                let target_name = raw_name[..signature_start].trim();
                let signature = raw_name[signature_start..].trim();
                let module_prefix = format!("{module_name}.");
                let class_name = target_name
                    .strip_prefix(&module_prefix)
                    .unwrap_or(target_name)
                    .to_string();
                let qualified_class_name = if target_name.contains('.') || module_name.is_empty() {
                    target_name.to_string()
                } else {
                    format!("{module_name}.{target_name}")
                };
                class_context = Some((indent, class_name.clone()));
                if !module_name.is_empty()
                    && (trimmed.starts_with(".. class::")
                        || (trimmed.starts_with(".. py:class::") && !target_name.contains('.')))
                {
                    let prefix = &line[..line.len() - trimmed.len()];
                    output.push(format!(
                        "{prefix}.. py:class:: {qualified_class_name}{signature}"
                    ));
                    changed = true;
                } else {
                    output.push((*line).to_string());
                }
                continue;
            }

            let class_member = [
                (".. method::", "method"),
                (".. automethod::", "method"),
                (".. attribute::", "attribute"),
                (".. py:method::", "method"),
                (".. py:classmethod::", "classmethod"),
                (".. py:staticmethod::", "staticmethod"),
                (".. py:attribute::", "attribute"),
                (".. py:property::", "property"),
            ]
            .iter()
            .find_map(|(prefix, kind)| {
                trimmed
                    .strip_prefix(prefix)
                    .map(|name| (*kind, name.trim()))
            });
            if let Some((kind, signature)) = class_member {
                let has_class_context = class_context.is_some();
                let (class_name, member_signature) = if let Some((_, class_name)) = &class_context {
                    let qualified_prefix = format!("{class_name}.");
                    let short_class = class_name.rsplit('.').next().unwrap_or(class_name);
                    let short_prefix = format!("{short_class}.");
                    let member = signature
                        .strip_prefix(&qualified_prefix)
                        .or_else(|| signature.strip_prefix(&short_prefix))
                        .unwrap_or(signature);
                    (class_name.clone(), member)
                } else if let Some((class_name, member)) = signature.rsplit_once('.') {
                    (class_name.to_string(), member)
                } else {
                    (String::new(), signature)
                };
                if !class_name.is_empty() && !module_name.is_empty() {
                    let (member_name, raw_suffix) =
                        if matches!(kind, "method" | "classmethod" | "staticmethod") {
                            member_signature
                                .find('(')
                                .map(|open| (&member_signature[..open], &member_signature[open..]))
                                .unwrap_or((member_signature, ""))
                        } else {
                            (member_signature, "")
                        };
                    let auto_member = if kind == "method" && trimmed.starts_with(".. automethod::")
                    {
                        let class_short_name = class_name.rsplit('.').next().unwrap_or(&class_name);
                        crate::autodoc_runtime::introspect_class(
                            &module_name,
                            class_short_name,
                            &[],
                        )
                        .ok()
                        .and_then(|class| {
                            class
                                .members
                                .into_iter()
                                .find(|member| member.name == member_name)
                        })
                    } else {
                        None
                    };
                    let suffix = if raw_suffix.is_empty() {
                        auto_member
                            .as_ref()
                            .and_then(|member| {
                                member.overloads.first().or(member.signature.as_ref()).map(
                                    |signature| crate::autodoc::strip_method_receiver(signature),
                                )
                            })
                            .unwrap_or_default()
                    } else if matches!(kind, "method" | "classmethod" | "staticmethod") {
                        crate::autodoc::strip_method_receiver(raw_suffix)
                    } else {
                        raw_suffix.to_string()
                    };
                    let class_name = if class_name.contains('.') {
                        class_name
                    } else {
                        format!("{module_name}.{class_name}")
                    };
                    let displayed_name = if has_class_context {
                        format!("{member_name}{suffix}")
                    } else {
                        format!("{class_name}.{member_name}{suffix}")
                    };
                    let prefix = &line[..line.len() - trimmed.len()];
                    output.push(format!("{prefix}.. py:{kind}:: {displayed_name}"));
                    if let Some(auto_member) = &auto_member {
                        let overload_name = if has_class_context {
                            member_name.to_string()
                        } else {
                            format!("{class_name}.{member_name}")
                        };
                        for overload in auto_member.overloads.iter().skip(1) {
                            let overload = crate::autodoc::strip_method_receiver(overload);
                            output.push(format!(
                                "{}{}{}",
                                " ".repeat(indent + 15),
                                overload_name,
                                overload
                            ));
                        }
                    }
                    if let Some(docstring) = auto_member
                        .and_then(|member| member.docstring)
                        .filter(|docstring| !docstring.trim().is_empty())
                    {
                        output.push(String::new());
                        output.extend(
                            docstring
                                .lines()
                                .map(|doc_line| format!("{}{}", " ".repeat(indent + 3), doc_line)),
                        );
                        output.push(String::new());
                    }
                    continuation_shift = Some((indent, 3));
                    changed = true;
                    continue;
                }
            }

            let Some(attribute) = trimmed.strip_prefix(".. autoattribute::") else {
                output.push((*line).to_string());
                continue;
            };
            let attribute = attribute.trim();
            let (class_name, attribute_name) = class_context
                .as_ref()
                .map(|(_, class_name)| {
                    let qualified_prefix = format!("{class_name}.");
                    (
                        class_name.as_str(),
                        attribute
                            .strip_prefix(&qualified_prefix)
                            .unwrap_or(attribute),
                    )
                })
                .or_else(|| attribute.rsplit_once('.'))
                .unwrap_or(("", ""));
            if module_name.is_empty() || class_name.is_empty() || attribute_name.is_empty() {
                output.push((*line).to_string());
                continue;
            }
            let runtime_doc = crate::autodoc_runtime::introspect_class(
                &module_name,
                class_name.rsplit('.').next().unwrap_or(class_name),
                &[],
            )
            .ok()
            .and_then(|class| {
                class
                    .members
                    .into_iter()
                    .find(|member| member.name == attribute_name)
                    .and_then(|member| member.docstring)
            });
            let doc = runtime_doc.or_else(|| {
                crate::autodoc_runtime::attribute_doc(
                    &module_name,
                    class_name,
                    attribute_name,
                    &[],
                )
                .ok()
                .flatten()
            });
            let value = crate::autodoc_runtime::attribute_value(
                &module_name,
                class_name,
                attribute_name,
                &[],
            )
            .ok()
            .flatten();
            let prefix = &line[..line.len() - trimmed.len()];
            let qualified_class = if class_name.starts_with(&format!("{module_name}.")) {
                class_name.to_string()
            } else {
                format!("{module_name}.{class_name}")
            };
            let qualified_name = format!("{qualified_class}.{attribute_name}");
            let signature_value = value.map(|value| format!(" = {value}")).unwrap_or_default();
            let displayed_name = if class_context.is_some() {
                attribute_name
            } else {
                &qualified_name
            };
            output.push(format!(
                "{prefix}.. py:attribute:: {displayed_name}{signature_value}"
            ));
            if let Some(doc) = doc {
                let content_indent = " ".repeat(indent + 3);
                for doc_line in doc.lines() {
                    if doc_line.is_empty() {
                        output.push(String::new());
                    } else {
                        output.push(format!("{content_indent}{doc_line}"));
                    }
                }
            }
            changed = true;
        }

        changed.then(|| {
            let mut expanded = output.join("\n");
            if source.ends_with('\n') {
                expanded.push('\n');
            }
            expanded
        })
    }

    pub(crate) fn resolve_python_module(&self, module_name: &str) -> Option<PathBuf> {
        let relative = module_name.replace('.', "/");
        let mut roots = self
            .srcdir
            .ancestors()
            .map(Path::to_path_buf)
            .collect::<Vec<_>>();
        roots.extend(crate::config::vendored_python_paths(&self.srcdir));
        roots.extend(crate::config::python_site_packages_paths(&self.srcdir));
        for root in roots {
            let module = root.join(format!("{relative}.py"));
            if module.is_file() {
                return Some(module);
            }
            let package = root.join(&relative).join("__init__.py");
            if package.is_file() {
                return Some(package);
            }
        }
        None
    }

    /// Resolve Sphinx's current `highlight` directive for code directives
    /// without an explicit language. This keeps language state at the Sphinx
    /// environment boundary while leaving docutilsrs' parser stateless.
    fn apply_highlight_language(&self, source: &str) -> Option<String> {
        let mut language = self.config.highlight_language();
        let mut output = Vec::new();
        let mut changed = false;
        let lines = source.split('\n').collect::<Vec<_>>();
        let mut index = 0;
        let indented_block_end = |mut index: usize, base_indent: usize| {
            while index < lines.len() {
                let line = lines[index];
                if !line.trim().is_empty() {
                    let indent = line.len() - line.trim_start().len();
                    if indent <= base_indent {
                        break;
                    }
                }
                index += 1;
            }
            index
        };

        while index < lines.len() {
            let line = lines[index];
            let trimmed = line.trim_start();
            let indent = line.len() - trimmed.len();
            if indent > 0 && trimmed.starts_with(".. highlight::") {
                output.push(line.to_string());
                index += 1;
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix(".. highlight::") {
                let next = rest.trim();
                if !next.is_empty() {
                    language = next.to_string();
                }
                output.push(line.to_string());
                changed = true;
                index += 1;
                continue;
            }

            let directive = ["code", "code-block", "sourcecode"]
                .iter()
                .find(|name| trimmed.starts_with(&format!(".. {name}::")));
            if let Some(name) = directive {
                let prefix = format!(".. {name}::");
                let args = trimmed[prefix.len()..].trim();
                if indent == 0 && args.is_empty() && !language.is_empty() && language != "none" {
                    let prefix_indent = &line[..line.len() - trimmed.len()];
                    output.push(format!("{prefix_indent}{prefix} {language}"));
                    changed = true;
                } else {
                    output.push(line.to_string());
                }
                let end = indented_block_end(index + 1, indent);
                output.extend(lines[index + 1..end].iter().map(|line| line.to_string()));
                index = end;
                continue;
            }

            let marker = trimmed.trim_end();
            if language != "none"
                && !language.is_empty()
                && !marker.starts_with(".. ")
                && marker.ends_with("::")
            {
                let mut body_start = index + 1;
                while body_start < lines.len() && lines[body_start].trim().is_empty() {
                    body_start += 1;
                }
                if body_start < lines.len() {
                    let body_indent =
                        lines[body_start].len() - lines[body_start].trim_start().len();
                    if body_indent > indent {
                        let paragraph = marker.strip_suffix("::").unwrap_or(marker);
                        if paragraph.trim().is_empty() {
                            output.push(line[..indent].to_string());
                        } else {
                            output.push(format!("{}{}:", &line[..indent], paragraph.trim_end()));
                        }
                        output.extend(
                            lines[index + 1..body_start]
                                .iter()
                                .map(|line| line.to_string()),
                        );
                        output.push(format!("{}.. code-block:: {language}", &line[..indent]));
                        output.push(String::new());

                        index = indented_block_end(body_start, indent);
                        output.extend(lines[body_start..index].iter().map(|line| line.to_string()));
                        changed = true;
                        continue;
                    }
                }
            }

            output.push(line.to_string());
            index += 1;
        }

        if !changed {
            return None;
        }
        Some(output.join("\n"))
    }

    fn expand_lean_module_directives(
        &self,
        docname: &str,
        source: &str,
    ) -> Result<(Option<String>, Vec<AnalysisSnapshot>), BuildError> {
        if !source.contains("lean:module::") {
            return Ok((None, Vec::new()));
        }
        struct FixedSnapshotProvider(AnalysisSnapshot);
        impl SourceSnapshotProvider for FixedSnapshotProvider {
            fn analyze(
                &self,
                _request: &SourceAnalysisRequest,
            ) -> Result<AnalysisSnapshot, AnalysisError> {
                Ok(self.0.clone())
            }
        }

        let lines: Vec<&str> = source.lines().collect();
        let mut output = Vec::with_capacity(lines.len());
        let mut snapshots = Vec::new();
        let mut changed = false;
        let mut index = 0usize;
        let doc_dir = self
            .doc2path(docname)
            .parent()
            .unwrap_or(self.srcdir.as_path())
            .to_path_buf();

        while index < lines.len() {
            let line = lines[index];
            let trimmed = line.trim_start();
            let indent = source_indentation(line);
            if indent == 0
                && let Some(module_arg) = trimmed.strip_prefix(".. lean:module::")
            {
                let module_name = module_arg.trim();
                let mut next = index + 1;
                let mut source_opt: Option<String> = None;
                while next < lines.len() {
                    let opt_line = lines[next].trim();
                    if opt_line.is_empty() {
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":source:") {
                        source_opt = Some(rest.trim().to_string());
                        next += 1;
                        continue;
                    }
                    if opt_line.starts_with(':') {
                        next += 1;
                        continue;
                    }
                    break;
                }
                if let Some(raw_source_path) = source_opt
                    && !raw_source_path.is_empty()
                {
                    if !self.config.file_insertion_enabled() {
                        let prefix = " ".repeat(indent);
                        output.push(format!(
                            "{prefix}.. warning:: \"lean:module\" :source: file insertion disabled."
                        ));
                        output.push(String::new());
                        changed = true;
                        index = next;
                        continue;
                    }
                    let candidate = Path::new(&raw_source_path);
                    let resolved = if candidate.is_absolute() {
                        candidate.to_path_buf()
                    } else if doc_dir.join(candidate).is_file() {
                        doc_dir.join(candidate)
                    } else {
                        self.srcdir.join(candidate)
                    };
                    if resolved.is_file() {
                        let source_root = resolved
                            .parent()
                            .unwrap_or(self.srcdir.as_path())
                            .to_path_buf();
                        let mut request = SourceAnalysisRequest::new(&source_root);
                        request.selected = vec![resolved.clone()];
                        request.module = (!module_name.is_empty()).then(|| module_name.to_string());

                        let snapshot = self.analyze_lean_module_source(&source_root, &request)?;
                        let autodoc_req = crate::autodoc::SourceAutodocRequest {
                            language: SourceLanguage::Lean,
                            analysis: request,
                            include_private: false,
                            include_deprecated: true,
                            include_hidden: false,
                        };
                        let provider = FixedSnapshotProvider(snapshot.clone());
                        let descriptions = crate::autodoc::document_source(
                            &autodoc_req,
                            &provider,
                            &crate::autodoc::LeanSourceRenderer,
                        )
                        .map_err(|error| BuildError::Other(error.to_string()))?;
                        let url_template = self
                            .config
                            .get("source_lsp_definition_url_template")
                            .and_then(|value| value.as_str().map(str::to_owned));
                        let rendered =
                            crate::autodoc::render_source_rst_with_definition_url_template(
                                &descriptions,
                                url_template.as_deref(),
                            );

                        output.push(line.to_string());
                        for opt in &lines[(index + 1)..next] {
                            output.push((*opt).to_string());
                        }
                        if !rendered.is_empty() {
                            output.push(String::new());
                            output.extend(rendered.lines().map(str::to_owned));
                            output.push(String::new());
                        }
                        snapshots.push(snapshot);
                        index = next;
                        changed = true;
                        continue;
                    }
                }
            }
            output.push(line.to_string());
            index += 1;
        }

        let merged_snapshots = if snapshots.is_empty() {
            Vec::new()
        } else {
            let mut combined = snapshots.remove(0);
            for extra in snapshots {
                combined.declarations.extend(extra.declarations);
                combined.diagnostics.extend(extra.diagnostics);
            }
            combined.normalize_and_sort();
            vec![combined]
        };

        let rewritten = if changed {
            let mut text = output.join("\n");
            if source.ends_with('\n') && !text.ends_with('\n') {
                text.push('\n');
            }
            Some(text)
        } else {
            None
        };
        Ok((rewritten, merged_snapshots))
    }

    pub(crate) fn workspace_root_for_source_links(&self) -> PathBuf {
        for ancestor in self.srcdir.ancestors() {
            if ancestor.join(".git").exists() {
                return ancestor.to_path_buf();
            }
        }
        for ancestor in self.srcdir.ancestors() {
            let cargo = ancestor.join("Cargo.toml");
            if cargo.is_file()
                && std::fs::read_to_string(&cargo).is_ok_and(|text| text.contains("[workspace]"))
            {
                return ancestor.to_path_buf();
            }
        }
        self.srcdir.clone()
    }

    pub(crate) fn resolve_source_target(
        &self,
        docname: &str,
        raw_target: &str,
    ) -> Option<(PathBuf, String, Option<String>)> {
        let (raw_path, raw_fragment) = raw_target
            .trim()
            .split_once('#')
            .map_or((raw_target.trim(), None), |(p, f)| {
                (p.trim(), Some(f.trim()))
            });
        if raw_path.is_empty() || raw_path.contains("://") {
            return None;
        }
        let workspace_root = self.workspace_root_for_source_links();
        let canon_root = workspace_root
            .canonicalize()
            .unwrap_or_else(|_| workspace_root.clone());
        let doc_dir = self
            .doc2path(docname)
            .parent()
            .unwrap_or(self.srcdir.as_path())
            .to_path_buf();
        let requested = Path::new(raw_path);
        let candidates = if requested.is_absolute() {
            vec![requested.to_path_buf()]
        } else {
            vec![
                doc_dir.join(requested),
                self.srcdir.join(requested),
                workspace_root.join(requested),
            ]
        };
        let resolved = candidates.into_iter().find_map(|candidate| {
            let canon = candidate.canonicalize().ok()?;
            (canon.is_file() && canon.starts_with(&canon_root)).then_some(canon)
        })?;
        let rel = resolved
            .strip_prefix(&canon_root)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        let fragment = raw_fragment
            .filter(|f| !f.is_empty())
            .map(normalize_source_fragment);
        Some((resolved, format!("_sources/{rel}.html"), fragment))
    }

    fn expand_rust_module_directives(
        &self,
        docname: &str,
        source: &str,
    ) -> Result<RustModuleExpansion, BuildError> {
        if !source.contains("rust:module::") {
            return Ok((None, Vec::new(), Vec::new()));
        }
        let lines: Vec<&str> = source.lines().collect();
        let mut output = Vec::with_capacity(lines.len());
        let mut snapshots = Vec::new();
        let mut source_deps = Vec::new();
        let mut changed = false;
        let mut index = 0usize;
        let mut code_fence: Option<(char, usize)> = None;
        let mut eval_rst_fence: Option<(char, usize)> = None;
        let doc_dir = self
            .doc2path(docname)
            .parent()
            .unwrap_or(self.srcdir.as_path())
            .to_path_buf();
        let workspace_root = self.workspace_root_for_source_links();

        while index < lines.len() {
            let line = lines[index];
            let trimmed = line.trim_start();
            let indent = source_indentation(line);

            if let Some((fc, fl)) = code_fence {
                let run = trimmed.chars().take_while(|&c| c == fc).count();
                if run >= fl && trimmed[run..].trim().is_empty() {
                    code_fence = None;
                }
                output.push(line.to_string());
                index += 1;
                continue;
            }
            if let Some((fc, fl)) = eval_rst_fence {
                let run = trimmed.chars().take_while(|&c| c == fc).count();
                if run >= fl && trimmed[run..].trim().is_empty() {
                    eval_rst_fence = None;
                    output.push(line.to_string());
                    index += 1;
                    continue;
                }
            } else if let Some(fc) = trimmed.chars().next().filter(|&c| c == '`' || c == '~') {
                let run = trimmed.chars().take_while(|&c| c == fc).count();
                if run >= 3 {
                    let info = trimmed[run..].trim_start();
                    if info.starts_with("{eval-rst}") {
                        eval_rst_fence = Some((fc, run));
                    } else if !info.contains('{') {
                        code_fence = Some((fc, run));
                    }
                    output.push(line.to_string());
                    index += 1;
                    continue;
                }
            }

            if let Some(module_arg) = trimmed.strip_prefix(".. rust:module::") {
                let module_name = module_arg.trim();
                let mut next = index + 1;
                let mut source_opt: Option<String> = None;
                let mut include_private = false;
                let mut include_tests = false;
                while next < lines.len() {
                    let opt_line = lines[next].trim();
                    if opt_line.is_empty() {
                        next += 1;
                        continue;
                    }
                    if source_indentation(lines[next]) <= indent {
                        break;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":source:") {
                        source_opt = Some(rest.trim().to_string());
                        next += 1;
                        continue;
                    }
                    if opt_line == ":include-private:" {
                        include_private = true;
                        next += 1;
                        continue;
                    }
                    if opt_line == ":include-tests:" {
                        include_tests = true;
                        next += 1;
                        continue;
                    }
                    if opt_line.starts_with(':') {
                        next += 1;
                        continue;
                    }
                    break;
                }
                if let Some(raw_source_path) = source_opt
                    && !raw_source_path.is_empty()
                {
                    if !self.config.file_insertion_enabled() {
                        let prefix = " ".repeat(indent);
                        output.push(format!(
                            "{prefix}.. warning:: \"rust:module\" :source: file insertion disabled."
                        ));
                        output.push(String::new());
                        changed = true;
                        index = next;
                        continue;
                    }
                    let candidate = Path::new(&raw_source_path);
                    let resolved = if candidate.is_absolute() {
                        candidate.to_path_buf()
                    } else if doc_dir.join(candidate).is_file() {
                        doc_dir.join(candidate)
                    } else if self.srcdir.join(candidate).is_file() {
                        self.srcdir.join(candidate)
                    } else {
                        workspace_root.join(candidate)
                    };
                    if resolved.is_file() {
                        let rust_source = read_source_file(
                            &resolved,
                            &self.config.source_encoding(),
                        )
                        .map_err(|e| {
                            BuildError::Other(format!("failed to read {}: {e}", resolved.display()))
                        })?;
                        let rel_source = resolved
                            .canonicalize()
                            .ok()
                            .and_then(|c| {
                                workspace_root
                                    .canonicalize()
                                    .ok()
                                    .and_then(|r| c.strip_prefix(&r).ok().map(Path::to_path_buf))
                            })
                            .unwrap_or_else(|| resolved.clone())
                            .to_string_lossy()
                            .replace('\\', "/");
                        let snapshot = extract_rust_source_snapshot(
                            &workspace_root,
                            &rel_source,
                            module_name,
                            &rust_source,
                            include_private,
                            include_tests,
                        );
                        let autodoc_req = crate::autodoc::SourceAutodocRequest {
                            language: SourceLanguage::Rust,
                            analysis: SourceAnalysisRequest::new(&workspace_root),
                            include_private,
                            include_deprecated: true,
                            include_hidden: false,
                        };
                        struct FixedSnapshot(AnalysisSnapshot);
                        impl SourceSnapshotProvider for FixedSnapshot {
                            fn analyze(
                                &self,
                                _request: &SourceAnalysisRequest,
                            ) -> Result<AnalysisSnapshot, AnalysisError>
                            {
                                Ok(self.0.clone())
                            }
                        }
                        let provider = FixedSnapshot(snapshot.clone());
                        let descriptions = crate::autodoc::document_source(
                            &autodoc_req,
                            &provider,
                            &crate::autodoc::RustSourceRenderer,
                        )
                        .map_err(|error| BuildError::Other(error.to_string()))?;
                        let url_template = self
                            .config
                            .get("source_lsp_definition_url_template")
                            .and_then(|value| value.as_str().map(str::to_owned));
                        let rendered =
                            crate::autodoc::render_source_rst_with_definition_url_template(
                                &descriptions,
                                url_template.as_deref(),
                            );

                        let pad = " ".repeat(indent);
                        for rline in rendered.lines() {
                            if rline.is_empty() {
                                output.push(String::new());
                            } else {
                                output.push(format!("{pad}{rline}"));
                            }
                        }
                        output.push(String::new());
                        if !source_deps.contains(&resolved) {
                            source_deps.push(resolved);
                        }
                        snapshots.push(snapshot);
                        index = next;
                        changed = true;
                        continue;
                    }
                }
            }
            output.push(line.to_string());
            index += 1;
        }

        let merged_snapshots = if snapshots.is_empty() {
            Vec::new()
        } else {
            let mut combined = snapshots.remove(0);
            for extra in snapshots {
                combined.declarations.extend(extra.declarations);
                combined.diagnostics.extend(extra.diagnostics);
            }
            combined.normalize_and_sort();
            vec![combined]
        };

        let rewritten = if changed {
            let mut text = output.join("\n");
            if source.ends_with('\n') && !text.ends_with('\n') {
                text.push('\n');
            }
            Some(text)
        } else {
            None
        };
        Ok((rewritten, merged_snapshots, source_deps))
    }

    fn expand_outline_directives(
        &self,
        docname: &str,
        source: &str,
    ) -> Result<Option<String>, BuildError> {
        if !source.contains("outline::") {
            return Ok(None);
        }
        let lines: Vec<&str> = source.lines().collect();
        let mut output = Vec::with_capacity(lines.len());
        let mut changed = false;
        let mut index = 0usize;
        let doc_dir = self
            .doc2path(docname)
            .parent()
            .unwrap_or(self.srcdir.as_path())
            .to_path_buf();

        while index < lines.len() {
            let line = lines[index];
            let trimmed = line.trim_start();
            let indent = source_indentation(line);
            let matched = [".. outline::", ".. sphinx-outline::", ".. graph-outline::"]
                .iter()
                .find_map(|prefix| trimmed.strip_prefix(prefix));
            if indent == 0
                && let Some(arg) = matched
            {
                let mut kind_raw = arg.trim().to_string();
                let mut format_raw: Option<String> = None;
                let mut source_opt: Option<String> = None;
                let mut doctrees_opt: Option<String> = None;
                let mut language_opt: Option<String> = None;
                let mut depth_opt: Option<usize> = None;
                let mut filter_opt: Option<String> = None;
                let mut include_hidden = false;
                let mut include_private = false;
                let mut output_opt: Option<String> = None;

                let mut next = index + 1;
                while next < lines.len() {
                    let opt_line = lines[next].trim();
                    if opt_line.is_empty() {
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":kind:") {
                        kind_raw = rest.trim().to_string();
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":format:") {
                        format_raw = Some(rest.trim().to_string());
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":source:") {
                        source_opt = Some(rest.trim().to_string());
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":doctrees:") {
                        doctrees_opt = Some(rest.trim().to_string());
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":language:") {
                        language_opt = Some(rest.trim().to_string());
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line
                        .strip_prefix(":depth:")
                        .or_else(|| opt_line.strip_prefix(":maxdepth:"))
                    {
                        depth_opt = rest.trim().parse::<usize>().ok();
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":filter:") {
                        filter_opt = Some(rest.trim().to_string());
                        next += 1;
                        continue;
                    }
                    if matches!(opt_line, ":include-hidden:" | ":hidden:") {
                        include_hidden = true;
                        next += 1;
                        continue;
                    }
                    if matches!(opt_line, ":include-private:" | ":private:") {
                        include_private = true;
                        next += 1;
                        continue;
                    }
                    if let Some(rest) = opt_line.strip_prefix(":output:") {
                        output_opt = Some(rest.trim().to_string());
                        next += 1;
                        continue;
                    }
                    if opt_line.starts_with(':') {
                        next += 1;
                        continue;
                    }
                    break;
                }

                let kind = if kind_raw.is_empty() {
                    crate::outline::OutlineKind::All
                } else {
                    crate::outline::OutlineKind::from_str_lossy(&kind_raw).ok_or_else(|| {
                        BuildError::Other(format!("unknown outline :kind: {kind_raw:?}"))
                    })?
                };
                let format = match format_raw.as_deref() {
                    Some(raw) if !raw.is_empty() => {
                        crate::outline::OutlineFormat::from_str_lossy(raw).ok_or_else(|| {
                            BuildError::Other(format!("unknown outline :format: {raw:?}"))
                        })?
                    }
                    _ => crate::outline::OutlineFormat::Tree,
                };
                let resolve_rel = |raw: &str| {
                    let p = Path::new(raw);
                    if p.is_absolute() {
                        p.to_path_buf()
                    } else if doc_dir.join(p).exists() {
                        doc_dir.join(p)
                    } else {
                        self.srcdir.join(p)
                    }
                };
                let source_root = source_opt
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(resolve_rel);
                let doctreedir = doctrees_opt
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(resolve_rel);
                let language = match language_opt
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
                {
                    Some("python" | "py") => Some(SourceLanguage::Python),
                    Some("rust" | "rs") => Some(SourceLanguage::Rust),
                    Some("lean" | "lean4") => Some(SourceLanguage::Lean),
                    Some(other) => {
                        return Err(BuildError::Other(format!(
                            "unknown outline :language: {other:?}"
                        )));
                    }
                    None => None,
                };

                let req = crate::outline::OutlineRequest {
                    kind,
                    srcdir: Some(self.srcdir.clone()),
                    doctreedir: doctreedir.or_else(|| Some(self.doctreedir.clone())),
                    source_root,
                    language,
                    max_depth: depth_opt,
                    include_hidden,
                    include_private,
                    filter: filter_opt,
                    ..Default::default()
                };
                let report = crate::outline::generate_outline_with_env(&req, Some(self))
                    .map_err(|e| BuildError::Other(e.to_string()))?;
                if let Some(out_raw) = output_opt.as_deref().filter(|s| !s.is_empty()) {
                    let out_path = Path::new(out_raw);
                    let resolved_out = if out_path.is_absolute() {
                        out_path.to_path_buf()
                    } else {
                        self.srcdir.join(out_path)
                    };
                    crate::outline::write_outline_report(&report, format, &resolved_out)
                        .map_err(|e| BuildError::Other(e.to_string()))?;
                }
                let rendered = crate::outline::render_directive_rst(&report, format)
                    .map_err(|e| BuildError::Other(e.to_string()))?;
                output.extend(rendered.lines().map(str::to_owned));
                index = next;
                changed = true;
                continue;
            }
            output.push(line.to_string());
            index += 1;
        }

        if !changed {
            return Ok(None);
        }
        Ok(Some(output.join("\n")))
    }

    fn expand_sphinxgrep_directives(
        &self,
        docname: &str,
        source: &str,
    ) -> Result<Option<String>, BuildError> {
        if !source.contains("sphinxgrep::") && !source.contains("sg::") {
            return Ok(None);
        }
        let lines: Vec<&str> = source.lines().collect();
        let mut output = Vec::with_capacity(lines.len());
        let mut changed = false;
        let mut index = 0usize;
        let doc_dir = self
            .doc2path(docname)
            .parent()
            .unwrap_or(self.srcdir.as_path())
            .to_path_buf();

        while index < lines.len() {
            let line = lines[index];
            let trimmed = line.trim_start();
            let indent = source_indentation(line);
            let matched = [".. sphinxgrep::", ".. sg::"]
                .iter()
                .find_map(|prefix| trimmed.strip_prefix(prefix));
            if indent == 0
                && let Some(arg) = matched
            {
                let pattern = arg.trim().to_string();
                let mut tool_opt: Option<String> = None;
                let mut format_opt: Option<crate::grep::GrepDirectiveFormat> = None;
                let mut conf_opt: Option<String> = None;
                let mut path_opt: Option<String> = None;
                let mut include_build = false;
                let mut include_downloads = false;
                let mut include_drafts = false;
                let mut include_static = false;
                let mut search_index = false;
                let mut index_opt: Option<String> = None;
                let mut doctrees_opt: Option<String> = None;
                let mut language_opt: Option<String> = None;
                let mut docindex = false;
                let mut docindex_path_opt: Option<String> = None;
                let mut docindex_type_opt: Option<String> = None;
                let mut sandbox_mode = crate::grep::GrepSandboxMode::Auto;
                let mut extra_args: Vec<String> = Vec::new();
                let mut limit_opt: Option<usize> = None;
                let mut body_has_table = false;

                let mut next = index + 1;
                let mut in_options = true;
                while next < lines.len() {
                    let raw_next = lines[next];
                    let opt_line = raw_next.trim();
                    if opt_line.is_empty() {
                        next += 1;
                        continue;
                    }
                    if source_indentation(raw_next) <= indent {
                        break;
                    }
                    if in_options && opt_line.starts_with(':') {
                        if let Some(rest) = opt_line.strip_prefix(":tool:") {
                            tool_opt = Some(rest.trim().to_string());
                        } else if let Some(rest) = opt_line.strip_prefix(":format:") {
                            let raw_fmt = rest.trim();
                            format_opt = Some(
                                crate::grep::GrepDirectiveFormat::from_str_lossy(raw_fmt)
                                    .ok_or_else(|| {
                                        BuildError::Other(format!(
                                            "unknown sphinxgrep :format: {raw_fmt:?}"
                                        ))
                                    })?,
                            );
                        } else if opt_line == ":table:" {
                            format_opt = Some(crate::grep::GrepDirectiveFormat::Table);
                        } else if let Some(rest) = opt_line.strip_prefix(":conf:") {
                            conf_opt = Some(rest.trim().to_string());
                        } else if let Some(rest) = opt_line.strip_prefix(":path:") {
                            path_opt = Some(rest.trim().to_string());
                        } else if opt_line == ":search-index:" {
                            search_index = true;
                        } else if let Some(rest) = opt_line.strip_prefix(":index:") {
                            index_opt = Some(rest.trim().to_string());
                        } else if let Some(rest) = opt_line.strip_prefix(":doctrees:") {
                            doctrees_opt = Some(rest.trim().to_string());
                        } else if let Some(rest) = opt_line.strip_prefix(":language:") {
                            language_opt = Some(rest.trim().to_string());
                        } else if opt_line == ":docindex:" {
                            docindex = true;
                        } else if let Some(rest) = opt_line.strip_prefix(":docindex-path:") {
                            docindex = true;
                            docindex_path_opt = Some(rest.trim().to_string());
                        } else if let Some(rest) = opt_line.strip_prefix(":docindex-type:") {
                            docindex_type_opt = Some(rest.trim().to_string());
                        } else if let Some(rest) = opt_line.strip_prefix(":sandbox:") {
                            let raw_sb = rest.trim();
                            sandbox_mode = crate::grep::GrepSandboxMode::from_str_lossy(raw_sb)
                                .ok_or_else(|| {
                                    BuildError::Other(format!(
                                        "unknown sphinxgrep :sandbox: {raw_sb:?}"
                                    ))
                                })?;
                        } else if opt_line == ":no-sandbox:" {
                            sandbox_mode = crate::grep::GrepSandboxMode::Off;
                        } else if opt_line == ":include-build:" {
                            include_build = true;
                        } else if opt_line == ":exclude-build:" {
                            include_build = false;
                        } else if opt_line == ":include-downloads:" {
                            include_downloads = true;
                        } else if opt_line == ":exclude-downloads:" {
                            include_downloads = false;
                        } else if opt_line == ":include-drafts:" {
                            include_drafts = true;
                        } else if opt_line == ":exclude-drafts:" {
                            include_drafts = false;
                        } else if opt_line == ":include-static:" {
                            include_static = true;
                        } else if opt_line == ":exclude-static:" {
                            include_static = false;
                        } else if let Some(rest) = opt_line.strip_prefix(":args:") {
                            extra_args.extend(rest.split_whitespace().map(str::to_string));
                        } else if let Some(rest) = opt_line.strip_prefix(":limit:") {
                            limit_opt = rest.trim().parse::<usize>().ok();
                        }
                        next += 1;
                        continue;
                    }
                    in_options = false;
                    if opt_line.starts_with('+')
                        || opt_line.starts_with('|')
                        || opt_line.starts_with("* -")
                    {
                        body_has_table = true;
                    }
                    next += 1;
                }

                #[cfg(not(feature = "docindex-search"))]
                if docindex
                    || docindex_path_opt.is_some()
                    || tool_opt
                        .as_deref()
                        .is_some_and(|t| matches!(t.trim(), "docindex" | "docindexrs"))
                {
                    return Err(BuildError::Other(
                        "sphinxgrep docindex requires the `docindex-search` feature".to_string(),
                    ));
                }

                let tool = match tool_opt.as_deref() {
                    Some(raw) if !raw.is_empty() => crate::grep::SearchTool::from_str_lossy(raw)
                        .ok_or_else(|| {
                            BuildError::Other(format!("unknown sphinxgrep :tool: {raw:?}"))
                        })?,
                    _ => {
                        if crate::grep::resolve_tool(crate::grep::SearchTool::Ripgrep, None).is_ok()
                        {
                            crate::grep::SearchTool::Ripgrep
                        } else {
                            crate::grep::SearchTool::Grep
                        }
                    }
                };
                let resolve_rel = |raw: &str| {
                    let p = Path::new(raw);
                    if p.is_absolute() {
                        p.to_path_buf()
                    } else if doc_dir.join(p).exists() {
                        doc_dir.join(p)
                    } else {
                        self.srcdir.join(p)
                    }
                };
                let conf_path = conf_opt
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(resolve_rel)
                    .or_else(|| {
                        let c = self.srcdir.join("conf.py");
                        c.is_file().then_some(c)
                    });
                let search_path = path_opt
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(resolve_rel);
                let index_path = index_opt
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(resolve_rel);
                let doctreedir = doctrees_opt
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(resolve_rel)
                    .or_else(|| Some(self.doctreedir.clone()));
                #[cfg(feature = "docindex-search")]
                let docindex_path = docindex_path_opt
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(resolve_rel);
                #[cfg(not(feature = "docindex-search"))]
                let _ = (docindex, docindex_path_opt, docindex_type_opt);

                let mut passthrough = extra_args;
                if !pattern.is_empty() {
                    passthrough.push(pattern);
                }
                if let Some(p) = search_path {
                    passthrough.push(p.to_string_lossy().into_owned());
                }

                let cfg = crate::grep::GrepCommandConfig {
                    tool,
                    conf: conf_path,
                    srcdir: Some(self.srcdir.clone()),
                    doctreedir,
                    include_build,
                    include_downloads,
                    include_drafts,
                    include_static,
                    passthrough_args: passthrough,
                    executable_override: None,
                    machine_format: true,
                    search_index: search_index || index_path.is_some(),
                    index_path,
                    index_language: language_opt.filter(|s| !s.is_empty()),
                    index_limit: limit_opt,
                    #[cfg(feature = "docindex-search")]
                    docindex,
                    #[cfg(feature = "docindex-search")]
                    docindex_path,
                    #[cfg(feature = "docindex-search")]
                    docindex_type: docindex_type_opt.filter(|s| !s.is_empty()),
                    sandbox: sandbox_mode,
                    ..Default::default()
                };
                let exec = crate::grep::run_grep(&cfg)
                    .map_err(|e| BuildError::Other(format!("sphinxgrep failed: {e}")))?;
                if exec.exit_code > 1 {
                    return Err(BuildError::Other(format!(
                        "sphinxgrep {} failed (exit {}): {}",
                        tool.bin_name(),
                        exec.exit_code,
                        exec.stderr.trim()
                    )));
                }
                let format = format_opt.unwrap_or(if body_has_table {
                    crate::grep::GrepDirectiveFormat::Table
                } else {
                    crate::grep::GrepDirectiveFormat::Text
                });
                let rendered = crate::grep::format_directive_expansion(
                    &exec.matches,
                    &exec.stdout,
                    format,
                    limit_opt,
                );
                output.extend(rendered.lines().map(str::to_owned));
                index = next;
                changed = true;
                continue;
            }
            output.push(line.to_string());
            index += 1;
        }

        if !changed {
            return Ok(None);
        }
        let mut text = output.join("\n");
        if source.ends_with('\n') && !text.ends_with('\n') {
            text.push('\n');
        }
        Ok(Some(text))
    }

    fn analyze_lean_module_source(
        &self,
        workspace_root: &Path,
        request: &SourceAnalysisRequest,
    ) -> Result<AnalysisSnapshot, BuildError> {
        let settings =
            crate::source_docs::config::SourceDocsSettings::from_sphinx_config(&self.config)
                .map_err(BuildError::Other)?;
        #[cfg(feature = "lean-source-analysis")]
        let static_provider: Box<dyn SourceSnapshotProvider> =
            Box::new(crate::source_analysis::lean::ArboriumLeanAnalyzer);
        #[cfg(not(feature = "lean-source-analysis"))]
        let static_provider: Box<dyn SourceSnapshotProvider> =
            Box::new(crate::source_analysis::lean_lexer::PygmentsLeanAnalyzer);

        #[cfg(feature = "lsp-source-analysis")]
        let lsp_provider = if matches!(
            settings.backend,
            crate::source_docs::provider::SourceBackendMode::Lsp
                | crate::source_docs::provider::SourceBackendMode::Hybrid
        ) {
            crate::source_docs::lsp_backend::LspSnapshotProvider::from_settings(
                &settings,
                SourceLanguage::Lean,
                workspace_root,
            )
            .ok()
            .map(|p| Box::new(p) as Box<dyn SourceSnapshotProvider>)
        } else {
            None
        };
        #[cfg(not(feature = "lsp-source-analysis"))]
        let lsp_provider: Option<Box<dyn SourceSnapshotProvider>> = {
            let _ = workspace_root;
            None
        };

        let session = crate::source_docs::provider::SourceAnalysisSession::from_settings(
            &settings,
            "lean",
            Some(static_provider),
            lsp_provider,
        );
        session
            .analyze(request)
            .map_err(|error| BuildError::Other(error.to_string()))
    }

    /// Populate the `std`/`rst`/`py`/`js` domains, `indexentries`, and
    /// `pending_xrefs` for `docname` from its source text
    /// (**H3a**/**H3b**/**H3c**/**H3d**/**H3e**/**H5b**).
    ///
    /// Forgets any previously-noted data for `docname` first (mirrors
    /// `Domain.clear_doc`, called by upstream before a document is
    /// re-read), so re-reading a changed document doesn't accumulate
    /// stale labels/terms/objects.
    fn note_domain_data(&mut self, docname: &str, source: &str) {
        use crate::domains::Domain as _;

        self.c_domain.clear_doc(docname);
        self.cpp_domain.clear_doc(docname);
        self.js_domain.clear_doc(docname);
        self.lean_domain.clear_doc(docname);
        self.py_domain.clear_doc(docname);
        self.rst_domain.clear_doc(docname);
        self.rust_domain.clear_doc(docname);
        for domain in self.custom_domains.values() {
            domain.clear_doc(docname);
        }
        self.std_domain.clear_doc(docname);
        self.source_snapshots.remove(docname);

        for (name, sectionname) in scan::scan_labels(source) {
            let labelid = StdDomain::label_id(&name);
            self.std_domain
                .note_label(name, docname, labelid, sectionname.unwrap_or_default());
        }

        let glossary_scan_source = strip_opaque_literal_blocks(source);
        for term in scan::scan_glossary_terms(&glossary_scan_source) {
            let labelid = format!(
                "term-{}",
                crate::domains::normalize_id_preserving_case(&term)
            );
            self.std_domain.note_term(term, docname, labelid);
        }

        for confval in scan::scan_confval_names(source) {
            let labelid = format!("confval-{}", normalize_confval_id(&confval));
            self.std_domain
                .note_object("confval", confval, docname, labelid);
        }

        for event in scan::scan_event_names(source) {
            let labelid = format!("event-{}", crate::domains::normalize_id(&event));
            self.std_domain
                .note_object("event", event, docname, labelid);
        }

        for (program, option, labelid) in scan::scan_program_options(source) {
            self.std_domain
                .note_program_option(program.as_deref(), option, docname, labelid);
        }

        for (objtype, name) in scan::scan_rst_domain_objects(source) {
            // Mirrors real Sphinx's `make_id(env, document, objtype, name)`
            // anchor scheme (e.g. `directive-toctree`, `role-ref`), not a
            // `rst-`-prefixed anchor — this must match the `id="..."`
            // docutilsrs's parser renders on the actual `.. rst:directive::`/
            // `.. rst:role::` `<dt>` element (see
            // `docutilsrs::parser::parse_directive`'s `"rst:directive" |
            // "rst:role"` arm) for cross-references to resolve to the
            // right place.
            let id_prefix = objtype.replace(':', "-");
            let labelid = format!("{id_prefix}-{}", crate::domains::normalize_id(&name));
            self.rst_domain.note_object(objtype, name, docname, labelid);
        }

        self.py_domain.note_source(docname, source);
        self.js_domain.note_source(docname, source);
        let (lean_declarations, _) = scan::scan_lean_domain_declarations(docname, source);
        if !lean_declarations.is_empty() {
            self.lean_domain.note_snapshot(docname, &lean_declarations);
        }

        let index_entries = scan::scan_index_entries(source);
        if index_entries.is_empty() {
            self.indexentries.remove(docname);
        } else {
            self.indexentries.insert(docname.to_string(), index_entries);
        }

        let xrefs = scan::scan_xref_roles(source);
        if xrefs.is_empty() {
            self.pending_xrefs.remove(docname);
        } else {
            self.pending_xrefs.insert(docname.to_string(), xrefs);
        }
    }

    fn qualify_python_object_ids(&self, tree: &mut Doctree, docname: &str) {
        for node_id in 0..tree.nodes_len() {
            let (objtype, id) = match &tree.node(node_id).kind {
                NodeKind::ObjectDescription { classes, ids, .. }
                    if classes.split_whitespace().any(|class| class == "py")
                        && !ids.is_empty() =>
                {
                    (
                        classes.split_whitespace().last().unwrap_or_default().to_string(),
                        ids.clone(),
                    )
                }
                _ => continue,
            };
            let target = id.strip_prefix('.').unwrap_or(&id);
            let suffix = format!(".{target}");
            let candidates = self
                .py_domain
                .objects
                .iter()
                .filter(|&((kind, fullname), (target_docname, anchor, _))| {
                    kind == &objtype
                        && target_docname == docname
                        && (anchor == target
                            || anchor.ends_with(&suffix)
                            || fullname == target
                            || fullname.ends_with(&suffix))
                })
                .map(|((_, _), (_, anchor, _))| anchor.clone())
                .collect::<HashSet<_>>();
            if candidates.len() == 1
                && let Some(anchor) = candidates.into_iter().next()
                && let NodeKind::ObjectDescription { ids, .. } = &mut tree.node_mut(node_id).kind
            {
                *ids = anchor;
            }
        }
    }

    fn note_family_domain_data(
        &mut self,
        docname: &str,
        source: &str,
        tree: &Doctree,
    ) -> Result<(), BuildError> {
        for node in 0..tree.nodes_len() {
            if let NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } = &tree.node(node).kind
                && let Some(objtype) = classes
                    .split_whitespace()
                    .find_map(|class| class.strip_prefix("std-object-"))
            {
                self.std_domain
                    .note_object(objtype, sig_text.trim(), docname, ids);
            }
        }
        let (c_id_attributes, c_paren_attributes, c_extra_keywords) =
            configured_c_attributes(&self.config)?;
        self.domain_warnings.extend(self.c_domain.note_tree(
            docname,
            source,
            tree,
            &c_id_attributes,
            &c_paren_attributes,
            &c_extra_keywords,
        ));
        self.domain_warnings
            .extend(self.cpp_domain.note_tree(docname, source, tree));
        Ok(())
    }

    /// # H3d: search-object population
    ///
    /// Aggregate every registered domain's `get_objects()`, each tagged
    /// with its owning domain name, for search-index / index-page
    /// population. Mirrors iterating `env.domains.sorted()` and calling
    /// `domain.get_objects()` upstream.
    pub fn domain_objects(&self) -> Vec<(String, ObjectEntry)> {
        use crate::domains::Domain as _;

        let mut out = Vec::new();
        for entry in self.std_domain.get_objects() {
            out.push(("std".to_string(), entry));
        }
        for entry in self.c_domain.get_objects() {
            out.push(("c".to_string(), entry));
        }
        for entry in self.cpp_domain.get_objects() {
            out.push(("cpp".to_string(), entry));
        }
        for entry in self.js_domain.get_objects() {
            out.push(("js".to_string(), entry));
        }
        for entry in self.lean_domain.get_objects() {
            out.push(("lean".to_string(), entry));
        }
        for entry in self.py_domain.get_objects() {
            out.push(("py".to_string(), entry));
        }
        for entry in self.rst_domain.get_objects() {
            out.push(("rst".to_string(), entry));
        }
        for entry in self.rust_domain.get_objects() {
            out.push(("rust".to_string(), entry));
        }
        let mut custom_domains: Vec<_> = self.custom_domains.keys().collect();
        custom_domains.sort();
        for name in custom_domains {
            if let Some(domain) = self.custom_domains.get(name) {
                for entry in domain.get_objects() {
                    out.push((name.clone(), entry));
                }
            }
        }
        out
    }

    /// # H5c: reference resolution
    ///
    /// Resolve every cross-reference recovered from `docname`'s source
    /// (via [`note_domain_data`](Self::note_domain_data) during
    /// [`read_all`](Self::read_all)) against the owning domain, falling
    /// back to a dangling-reference warning.
    ///
    /// Mirrors `env.resolve_references(doctree, fromdocname, builder)` for
    /// the source-scanned reporting API. Doctree nodes are rewritten by
    /// [`Self::resolve_xref_nodes`].
    pub fn resolve_references(&self, docname: &str) -> Vec<XrefResolution> {
        use crate::domains::Domain as _;

        let Some(xrefs) = self.pending_xrefs.get(docname) else {
            return Vec::new();
        };

        xrefs
            .iter()
            .map(|xref| {
                let resolved = match xref.domain.as_str() {
                    "std" if xref.reftype == "any" => self
                        .c_domain
                        .resolve_xref(self, docname, &xref.reftype, &xref.target)
                        .or_else(|| {
                            self.cpp_domain
                                .resolve_xref(self, docname, &xref.reftype, &xref.target)
                        })
                        .or_else(|| {
                            self.std_domain.resolve_xref_explicit(
                                self,
                                docname,
                                &xref.reftype,
                                &xref.target,
                                xref.explicit_title.is_some(),
                            )
                        }),
                    "std" if xref.reftype == "option" => self
                        .std_domain
                        .resolve_option_xref(xref.program.as_deref(), &xref.target),
                    "std" => self.std_domain.resolve_xref_explicit(
                        self,
                        docname,
                        &xref.reftype,
                        &xref.target,
                        xref.explicit_title.is_some(),
                    ),
                    "c" => self
                        .c_domain
                        .resolve_xref(self, docname, &xref.reftype, &xref.target),
                    "cpp" => {
                        self.cpp_domain
                            .resolve_xref(self, docname, &xref.reftype, &xref.target)
                    }
                    "js" => self
                        .js_domain
                        .resolve_xref(self, docname, &xref.reftype, &xref.target),
                    "lean" => {
                        self.lean_domain
                            .resolve_xref(self, docname, &xref.reftype, &xref.target)
                    }
                    "py" => self
                        .py_domain
                        .resolve_xref(self, docname, &xref.reftype, &xref.target),
                    "rst" => {
                        self.rst_domain
                            .resolve_xref(self, docname, &xref.reftype, &xref.target)
                    }
                    "rust" => {
                        self.rust_domain
                            .resolve_xref(self, docname, &xref.reftype, &xref.target)
                    }
                    domain => self.custom_domains.get(domain).and_then(|custom| {
                        custom.resolve_xref(self, docname, &xref.reftype, &xref.target)
                    }),
                };
                match resolved {
                    Some(mut target) => {
                        if let Some(title) = &xref.explicit_title {
                            target.title = title.clone();
                        } else if xref.shorten {
                            // The `~` truncation prefix (generic to every
                            // `XRefRole` upstream): display only the last
                            // dotted component of the target.
                            target.title = xref
                                .target
                                .rsplit('.')
                                .next()
                                .unwrap_or(&xref.target)
                                .to_string();
                        }
                        XrefResolution::Resolved {
                            xref: xref.clone(),
                            target,
                        }
                    }
                    None => XrefResolution::Unresolved {
                        warning: crate::domains::dangling_warning(xref),
                        xref: xref.clone(),
                    },
                }
            })
            .collect()
    }

    /// [`resolve_references`](Self::resolve_references) for every
    /// document that has recorded cross-references.
    pub fn resolve_all_references(&self) -> HashMap<String, Vec<XrefResolution>> {
        self.pending_xrefs
            .keys()
            .map(|docname| (docname.clone(), self.resolve_references(docname)))
            .collect()
    }

    /// Resolve a cross-reference from the cached intersphinx inventories.
    ///
    /// Looks up qualified domain/object types, applying the role aliases
    /// supported by the Python, C, and C++ domains. Bare `:any:` roles search
    /// all inventory types; domain-qualified `any` roles are restricted to
    /// their corresponding domain.
    fn resolve_external_xref(
        &self,
        domain: &str,
        reftype: &str,
        target: &str,
    ) -> Option<&crate::intersphinx::InventoryItem> {
        let mappings = self.config.intersphinx_mapping();
        let project_target = target.split_once(':').and_then(|(project, target)| {
            mappings
                .iter()
                .find(|(name, _, _)| name == project)
                .map(|(name, _, _)| (target, name.as_str()))
        });
        let (target, project_name) = project_target
            .map(|(label, name)| (label, Some(name)))
            .unwrap_or((target, None));
        let inventories = self.external_inventories.get_or_init(|| {
            crate::intersphinx::fetch_inventories(&self.config, &self.doctreedir)
                .into_iter()
                .filter_map(|cached| {
                    match crate::intersphinx::Inventory::load_file(&cached.path, &cached.base_url)
                    {
                        Ok(inventory) => Some(ExternalInventory {
                            name: cached.name,
                            inventory,
                        }),
                        Err(error) => {
                            eprintln!(
                                "Warning: intersphinx: cannot parse cached inventory {}: {error}",
                                cached.path.display()
                            );
                            None
                        }
                    }
                })
                .collect()
        });
        if reftype == "any" {
            let prefix = match domain {
                "std" => None,
                "c" => Some("c:"),
                "cpp" => Some("cpp:"),
                _ => None,
            };
            return inventories
                .iter()
                .filter(|inventory| project_name.is_none_or(|name| inventory.name == name))
                .find_map(|inventory| {
                    inventory.inventory.iter().find_map(|(item_type, name, item)| {
                    (name == target && prefix.is_none_or(|prefix| item_type.starts_with(prefix)))
                        .then_some(item)
                    })
                });
        }
        let item_types = match domain {
            "std" if reftype == "ref" => vec!["std:label"],
            "std" if reftype == "doc" => vec!["std:doc"],
            "std" if reftype == "keyword" => vec!["std:label"],
            "std" if reftype == "option" => vec!["std:cmdoption"],
            "py" => match reftype {
                "class" => vec!["py:class", "py:exception", "py:type"],
                "data" => vec!["py:data"],
                "type" => vec!["py:type"],
                "exc" => vec!["py:exception"],
                "func" => vec!["py:function"],
                "meth" => vec!["py:method", "py:classmethod", "py:staticmethod"],
                "attr" => vec!["py:attribute", "py:property"],
                "mod" => vec!["py:module"],
                "obj" => vec![
                    "py:class",
                    "py:exception",
                    "py:type",
                    "py:function",
                    "py:data",
                    "py:method",
                    "py:classmethod",
                    "py:staticmethod",
                    "py:attribute",
                    "py:property",
                    "py:module",
                ],
                _ => Vec::new(),
            },
            "c" => match reftype {
                "data" | "member" | "var" => vec!["c:member", "c:functionParam"],
                "func" => vec!["c:function"],
                "type" => vec!["c:type", "c:struct", "c:union", "c:enum", "c:function"],
                _ => vec![match reftype {
                    "enum" => "c:enum",
                    "enumerator" => "c:enumerator",
                    "function" => "c:function",
                    "macro" => "c:macro",
                    "struct" => "c:struct",
                    "union" => "c:union",
                    _ => {
                        return inventories
                            .iter()
                            .filter(|inventory| {
                                project_name.is_none_or(|name| inventory.name == name)
                            })
                            .find_map(|inventory| {
                                inventory.inventory.get(&format!("{domain}:{reftype}"), target)
                            });
                    }
                }],
            },
            "cpp" => match reftype {
                "func" | "function" => vec!["cpp:function"],
                "class" => vec![
                    "cpp:class",
                    "cpp:struct",
                    "cpp:type",
                    "cpp:templateParam",
                    "cpp:union",
                    "cpp:enum",
                    "cpp:concept",
                ],
                "struct" => vec![
                    "cpp:struct",
                    "cpp:class",
                    "cpp:type",
                    "cpp:templateParam",
                    "cpp:union",
                    "cpp:enum",
                    "cpp:concept",
                ],
                "union" => vec![
                    "cpp:union",
                    "cpp:type",
                    "cpp:templateParam",
                    "cpp:class",
                    "cpp:struct",
                    "cpp:enum",
                    "cpp:concept",
                ],
                "enum" => vec!["cpp:enum"],
                "enumerator" => vec!["cpp:enumerator"],
                "concept" => vec!["cpp:concept"],
                "templateparam" => vec!["cpp:templateParam"],
                "type" => vec![
                    "cpp:type",
                    "cpp:class",
                    "cpp:struct",
                    "cpp:union",
                    "cpp:enum",
                    "cpp:concept",
                    "cpp:templateParam",
                    "cpp:function",
                ],
                "member" | "var" => vec!["cpp:member", "cpp:functionParam", "cpp:templateParam"],
                _ => {
                    return inventories
                        .iter()
                        .filter(|inventory| {
                            project_name.is_none_or(|name| inventory.name == name)
                        })
                        .find_map(|inventory| {
                            inventory.inventory.get(&format!("{domain}:{reftype}"), target)
                        });
                }
            },
            _ => {
                return inventories
                    .iter()
                    .filter(|inventory| project_name.is_none_or(|name| inventory.name == name))
                    .find_map(|inventory| {
                        inventory.inventory.get(&format!("{domain}:{reftype}"), target)
                    });
            }
        };
        let short_name = target.rsplit('.').next().unwrap_or(target);
        for cached in inventories
            .iter()
            .filter(|inventory| project_name.is_none_or(|name| inventory.name == name))
        {
            let inventory = &cached.inventory;
            for item_type in &item_types {
                if let Some(item) = inventory.get(item_type, target) {
                    return Some(item);
                }
                if item_type == &"std:label" {
                    let mut matches = inventory
                        .objects_of_type(item_type)
                        .into_iter()
                        .flat_map(|objects| objects.iter())
                        .filter(|(name, _)| name.eq_ignore_ascii_case(target));
                    if let Some((_, item)) = matches.next() {
                        return Some(item);
                    }
                }
                let mut matches = inventory
                    .objects_of_type(item_type)
                    .into_iter()
                    .flat_map(|objects| objects.iter())
                    .filter(|(name, item)| {
                        name.rsplit('.').next() == Some(short_name)
                            && [
                                "/builtins/stdtypes.html#",
                                "/builtins/functions.html#",
                                "/builtins/constants.html#",
                                "/builtins/exceptions.html#",
                                "/library/stdtypes.html#",
                                "/library/functions.html#",
                                "/library/constants.html#",
                                "/library/exceptions.html#",
                            ]
                            .iter()
                            .any(|path| item.uri.contains(path))
                    });
                if let Some((_, item)) = matches.next()
                    && matches.next().is_none()
                {
                    return Some(item);
                }
            }
        }
        None
    }

    fn resolve_local_signature_xref(
        &self,
        docname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<crate::domains::XrefTarget> {
        use crate::domains::Domain as _;

        if let Some(resolved) = self.py_domain.resolve_xref(self, docname, reftype, target) {
            return Some(resolved);
        }
        let object_types: &[&str] = match reftype {
            "class" => &["class", "exception", "data"],
            "data" => &["data", "class"],
            "exc" => &["exception"],
            "func" => &["function"],
            "meth" => &["method", "classmethod", "staticmethod"],
            "attr" => &["attribute", "property"],
            _ => &["class", "exception", "data"],
        };
        let short_name = target.rsplit('.').next().unwrap_or(target);
        let mut matches = self
            .py_domain
            .objects
            .iter()
            .filter(|((object_type, name), _)| {
                object_types.contains(&object_type.as_str())
                    && name.rsplit('.').next() == Some(short_name)
            });
        let ((_, _), (resolved_docname, anchor, _)) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(crate::domains::XrefTarget {
            docname: resolved_docname.clone(),
            anchor: anchor.clone(),
            title: target.to_string(),
        })
    }

    fn autosummary_first_sentence(docstring: &str) -> String {
        let paragraph = docstring
            .trim()
            .split("\n\n")
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        paragraph
            .find(". ")
            .map_or(paragraph.clone(), |end| paragraph[..=end].to_string())
    }

    fn resolve_autosummary_nodes<B: crate::builders::Builder>(
        &self,
        tree: &mut Doctree,
        docname: &str,
        builder: &B,
    ) {
        use crate::domains::Domain as _;
        use crate::util_osutil::relative_uri;

        fn text_content(tree: &Doctree, root: NodeId) -> String {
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

        let source_uri = builder.get_target_uri(docname);
        let autosummary_nodes = (0..tree.nodes_len())
            .filter(|&node_id| {
                matches!(
                    &tree.node(node_id).kind,
                    NodeKind::ObjectDescription { classes, .. }
                        if classes == "autodoc autosummary"
                )
            })
            .collect::<Vec<_>>();

        for node_id in autosummary_nodes {
            let children = tree.node(node_id).children.clone();
            if children
                .iter()
                .any(|&child| !matches!(tree.node(child).kind, NodeKind::Paragraph))
            {
                continue;
            }
            let names = children
                .iter()
                .flat_map(|&child| {
                    text_content(tree, child)
                        .split_whitespace()
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .filter(|name| {
                    !name.is_empty()
                        && name.chars().all(|character| {
                            character.is_ascii_alphanumeric() || "._~".contains(character)
                        })
                })
                .collect::<Vec<_>>();
            if names.is_empty() {
                continue;
            }

            let entries = names
                .into_iter()
                .map(|name| {
                    let target = self.py_domain.resolve_xref(self, docname, "obj", &name);
                    let details = target.as_ref().and_then(|resolved| {
                        [
                            "class",
                            "exception",
                            "function",
                            "method",
                            "classmethod",
                            "staticmethod",
                            "attribute",
                            "property",
                            "data",
                        ]
                        .iter()
                        .find_map(|objtype| {
                            self.py_domain
                                .objects
                                .get(&((*objtype).to_string(), resolved.anchor.clone()))
                                .map(|(_, _, signature)| {
                                    ((*objtype).to_string(), signature.clone())
                                })
                        })
                    });
                    let (signature, summary) = match details {
                        Some((objtype, stored_signature)) => {
                            if let Some((module_name, object_name)) = target
                                .as_ref()
                                .and_then(|resolved| resolved.anchor.rsplit_once('.'))
                            {
                                let inspected = match objtype.as_str() {
                                    "class" | "exception" => {
                                        crate::autodoc_runtime::introspect_class(
                                            module_name,
                                            object_name,
                                            &[],
                                        )
                                        .map(|info| (info.signature, info.docstring))
                                    }
                                    "function" | "method" | "classmethod" | "staticmethod" => {
                                        crate::autodoc_runtime::introspect_function(
                                            module_name,
                                            object_name,
                                            &[],
                                        )
                                        .map(|info| (info.signature, info.docstring))
                                    }
                                    _ => Ok((None, None)),
                                };
                                match inspected {
                                    Ok((signature, docstring)) => (
                                        signature.unwrap_or(stored_signature),
                                        docstring
                                            .as_deref()
                                            .map(Self::autosummary_first_sentence)
                                            .unwrap_or_default(),
                                    ),
                                    Err(error) => {
                                        eprintln!(
                                            "Warning: autosummary: cannot introspect {}: {error}",
                                            target.as_ref().map_or(name.as_str(), |target| target
                                                .anchor
                                                .as_str())
                                        );
                                        (stored_signature, String::new())
                                    }
                                }
                            } else {
                                (stored_signature, String::new())
                            }
                        }
                        None => (String::new(), String::new()),
                    };
                    (name, target, signature, summary)
                })
                .collect::<Vec<_>>();

            for child in children {
                tree.detach(child);
            }
            tree.set_kind(
                node_id,
                NodeKind::Container {
                    classes: "autosummary-list".to_string(),
                },
            );
            let table = tree.append(node_id, NodeKind::Table);
            let group = tree.append(table, NodeKind::Tgroup { cols: 2 });
            tree.append(group, NodeKind::Colspec { colwidth: 1 });
            tree.append(group, NodeKind::Colspec { colwidth: 1 });
            let body = tree.append(group, NodeKind::Tbody);
            for (name, target, signature, summary) in entries {
                let row = tree.append(body, NodeKind::Row);
                let name_cell = tree.append(
                    row,
                    NodeKind::Entry {
                        morecols: 0,
                        morerows: 0,
                        classes: String::new(),
                    },
                );
                let paragraph = tree.append(name_cell, NodeKind::Paragraph);
                let display_name = name
                    .rsplit('.')
                    .take(2)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join(".");
                let destination = target.map(|target| {
                    let target_uri = builder.get_target_uri(&target.docname);
                    if target.docname == docname && !target.anchor.is_empty() {
                        format!("#{}", target.anchor)
                    } else {
                        let relative = relative_uri(&source_uri, &target_uri);
                        if target.anchor.is_empty() {
                            relative
                        } else {
                            format!("{relative}#{}", target.anchor)
                        }
                    }
                });
                if let Some(refuri) = destination {
                    let reference = tree.append(
                        paragraph,
                        NodeKind::Reference {
                            name: display_name.clone(),
                            refuri,
                            anonymous: false,
                            classes: "reference internal".to_string(),
                        },
                    );
                    let literal = tree.append(reference, NodeKind::Literal);
                    tree.append(literal, NodeKind::Text(display_name));
                } else {
                    let literal = tree.append(paragraph, NodeKind::Literal);
                    tree.append(literal, NodeKind::Text(display_name));
                }
                if !signature.is_empty() {
                    tree.append(paragraph, NodeKind::Text(signature));
                }
                let summary_cell = tree.append(
                    row,
                    NodeKind::Entry {
                        morecols: 0,
                        morerows: 0,
                        classes: String::new(),
                    },
                );
                if !summary.is_empty() {
                    let paragraph = tree.append(summary_cell, NodeKind::Paragraph);
                    tree.append(paragraph, NodeKind::Text(summary));
                }
            }
        }
    }

    fn resolve_c_aliases<B: crate::builders::Builder>(
        &self,
        tree: &mut Doctree,
        docname: &str,
        builder: &B,
    ) {
        use crate::util_osutil::relative_uri;

        let source_uri = builder.get_target_uri(docname);
        let aliases = (0..tree.nodes_len())
            .filter(|&node_id| {
                matches!(
                    &tree.node(node_id).kind,
                    NodeKind::ObjectDescription { classes, .. } if classes == "c c alias"
                )
            })
            .collect::<Vec<_>>();

        for alias_id in aliases {
            let (signature, ids, children) = match &tree.node(alias_id).kind {
                NodeKind::ObjectDescription { sig_text, ids, .. } => (
                    sig_text.clone(),
                    ids.clone(),
                    tree.node(alias_id).children.clone(),
                ),
                _ => continue,
            };
            let Some(first_target) = signature.strip_prefix("c:alias ") else {
                continue;
            };
            let scope = ids.strip_prefix("c.").and_then(|fullname| {
                fullname
                    .rsplit_once('.')
                    .map(|(scope, _)| scope.to_string())
            });
            let mut targets = vec![first_target.trim().to_string()];
            for child_id in children {
                let mut text = String::new();
                let mut pending = vec![child_id];
                while let Some(node_id) = pending.pop() {
                    let node = tree.node(node_id);
                    if let NodeKind::Text(value) = &node.kind {
                        text.push_str(value);
                    }
                    pending.extend(node.children.iter().rev().copied());
                }
                targets.extend(text.split_whitespace().map(str::to_string));
            }
            targets.retain(|target| !target.is_empty());
            if targets.is_empty() {
                continue;
            }

            let resolved = targets
                .iter()
                .map(|target| self.c_domain.alias_signature(target, scope.as_deref()))
                .collect::<Option<Vec<_>>>();
            let Some(resolved) = resolved else {
                continue;
            };
            let signatures = resolved
                .into_iter()
                .map(|(target_docname, anchor, signature)| {
                    let (_, declaration) = signature.split_once(' ')?;
                    let declaration = declaration.trim();
                    let name_end = declaration.find('(').unwrap_or(declaration.len());
                    let head = declaration[..name_end].trim_end();
                    let name_start = head
                        .rfind(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                        .map_or(0, |index| index + 1);
                    let name = &head[name_start..];
                    if name.is_empty() {
                        return None;
                    }
                    Some((
                        target_docname,
                        anchor,
                        declaration.to_string(),
                        name_start,
                        name_start + name.len(),
                    ))
                })
                .collect::<Option<Vec<_>>>();
            let Some(signatures) = signatures else {
                continue;
            };

            for child_id in tree.node(alias_id).children.clone() {
                tree.detach(child_id);
            }
            tree.set_kind(
                alias_id,
                NodeKind::Container {
                    classes: "c-alias-list".to_string(),
                },
            );

            for (target_docname, anchor, declaration, start, end) in signatures {
                let target_uri = builder.get_target_uri(&target_docname);
                let uri = if target_docname == docname && !anchor.is_empty() {
                    format!("#{anchor}")
                } else {
                    let relative = relative_uri(&source_uri, &target_uri);
                    if anchor.is_empty() {
                        relative
                    } else {
                        format!("{relative}#{anchor}")
                    }
                };
                tree.append(
                    alias_id,
                    NodeKind::ObjectDescription {
                        classes: "c-alias-signature".to_string(),
                        ids: String::new(),
                        no_contents_entry: true,
                        sig_text: declaration,
                        signature_references: vec![docutilsrs::doctree::SignatureReference {
                            start,
                            end,
                            uri,
                            classes: "reference internal".to_string(),
                        }],
                        source_link: None,
                    },
                );
            }
        }
    }

    fn resolve_cpp_aliases<B: crate::builders::Builder>(
        &self,
        tree: &mut Doctree,
        docname: &str,
        builder: &B,
    ) {
        use crate::util_osutil::relative_uri;

        let source_uri = builder.get_target_uri(docname);
        let alias_lists = (0..tree.nodes_len())
            .filter(|&node_id| {
                matches!(
                    &tree.node(node_id).kind,
                    NodeKind::Container { classes } if classes == "cpp-alias-list"
                )
            })
            .collect::<Vec<_>>();

        for list_id in alias_lists {
            let original_children = tree.node(list_id).children.clone();
            let mut expanded_children = Vec::new();
            for child_id in original_children {
                let target = match &tree.node(child_id).kind {
                    NodeKind::ObjectDescription {
                        classes, sig_text, ..
                    } if classes == "cpp-alias-target" => sig_text.clone(),
                    _ => {
                        expanded_children.push(child_id);
                        continue;
                    }
                };
                let signatures = self.cpp_domain.alias_signatures(&target);
                if signatures.is_empty() {
                    tree.set_kind(
                        child_id,
                        NodeKind::ObjectDescription {
                            classes: "cpp-alias-signature".to_string(),
                            ids: String::new(),
                            no_contents_entry: true,
                            sig_text: target,
                            signature_references: Vec::new(),
                            source_link: None,
                        },
                    );
                    expanded_children.push(child_id);
                    continue;
                }

                for (index, signature) in signatures.into_iter().enumerate() {
                    let target_uri = builder.get_target_uri(&signature.docname);
                    let uri = if signature.docname == docname && !signature.anchor.is_empty() {
                        format!("#{}", signature.anchor)
                    } else {
                        let relative = relative_uri(&source_uri, &target_uri);
                        if signature.anchor.is_empty() {
                            relative
                        } else {
                            format!("{relative}#{}", signature.anchor)
                        }
                    };
                    let kind = NodeKind::ObjectDescription {
                        classes: "cpp-alias-signature".to_string(),
                        ids: String::new(),
                        no_contents_entry: true,
                        sig_text: signature.signature,
                        signature_references: vec![docutilsrs::doctree::SignatureReference {
                            start: signature.name_start,
                            end: signature.name_end,
                            uri,
                            classes: "reference internal".to_string(),
                        }],
                        source_link: None,
                    };
                    if index == 0 {
                        tree.set_kind(child_id, kind);
                        expanded_children.push(child_id);
                    } else {
                        let extra_id = tree.append(list_id, kind);
                        expanded_children.push(extra_id);
                    }
                }
            }
            tree.node_mut(list_id).children = expanded_children;
        }
    }

    fn resolve_signature_references(&self, tree: &mut Doctree, docname: &str) {
        use crate::builders::Builder as _;
        use crate::builders::html::HtmlBuilder;
        use crate::domains::Domain as _;
        use crate::util_osutil::relative_uri;

        let builder = HtmlBuilder::new();
        let source_uri = builder.get_target_uri(docname);
        let candidates = (0..tree.nodes_len())
            .filter_map(|node_id| match &tree.node(node_id).kind {
                NodeKind::ObjectDescription {
                    classes, sig_text, ..
                } if classes.split_whitespace().any(|class| class == "py")
                    && classes.split_whitespace().last().is_some_and(|objtype| {
                        matches!(
                            objtype,
                            "class"
                                | "exception"
                                | "function"
                                | "method"
                                | "classmethod"
                                | "staticmethod"
                                | "attribute"
                                | "property"
                                | "data"
                                | "type"
                        )
                    }) =>
                {
                    Some((
                        node_id,
                        sig_text.clone(),
                        "py",
                        classes.split_whitespace().last() == Some("type"),
                    ))
                }
                NodeKind::ObjectDescription {
                    classes, sig_text, ..
                } if classes.split_whitespace().any(|class| class == "c") => {
                    Some((node_id, sig_text.clone(), "c", false))
                }
                NodeKind::ObjectDescription {
                    classes, sig_text, ..
                } if classes.split_whitespace().any(|class| class == "cpp") => {
                    Some((node_id, sig_text.clone(), "cpp", false))
                }
                _ => None,
            })
            .collect::<Vec<_>>();

        for (node_id, sig_text, domain, is_py_type_alias) in candidates {
            let references = if domain == "py" {
                let signature_references =
                    if is_py_type_alias || sig_text.contains(':') || sig_text.contains('(') {
                        crate::autodoc::signature_type_references(&sig_text)
                    } else {
                        Vec::new()
                    };
                signature_references
                    .into_iter()
                    .filter_map(|reference| {
                        let local = self.resolve_local_signature_xref(
                            docname,
                            &reference.reftype,
                            &reference.target,
                        );
                        let (uri, classes) = if let Some(target) = local {
                            let target_uri = builder.get_target_uri(&target.docname);
                            let href = if target.docname == docname && !target.anchor.is_empty() {
                                format!("#{}", target.anchor)
                            } else {
                                let relative = relative_uri(&source_uri, &target_uri);
                                if target.anchor.is_empty() {
                                    relative
                                } else {
                                    format!("{relative}#{}", target.anchor)
                                }
                            };
                            (href, "reference internal".to_string())
                        } else if let Some(target) = self
                            .resolve_external_xref("py", &reference.reftype, &reference.target)
                            .or_else(|| {
                                if reference.reftype == "class" {
                                    self.resolve_external_xref("py", "obj", &reference.target)
                                } else {
                                    None
                                }
                            })
                        {
                            (target.uri.clone(), "reference external".to_string())
                        } else {
                            return None;
                        };
                        Some(docutilsrs::doctree::SignatureReference {
                            start: reference.start,
                            end: reference.end,
                            uri,
                            classes,
                        })
                    })
                    .collect::<Vec<_>>()
            } else if domain == "c" {
                c_signature_type_references(&sig_text)
                    .into_iter()
                    .filter_map(|reference| {
                        let local =
                            self.c_domain
                                .resolve_xref(self, docname, "type", &reference.target);
                        let (uri, classes) = if let Some(target) = local {
                            let target_uri = builder.get_target_uri(&target.docname);
                            let href = if target.docname == docname && !target.anchor.is_empty() {
                                format!("#{}", target.anchor)
                            } else {
                                let relative = relative_uri(&source_uri, &target_uri);
                                if target.anchor.is_empty() {
                                    relative
                                } else {
                                    format!("{relative}#{}", target.anchor)
                                }
                            };
                            (href, "reference internal".to_string())
                        } else if let Some(target) =
                            self.resolve_external_xref("c", "type", &reference.target)
                        {
                            (target.uri.clone(), "reference external".to_string())
                        } else {
                            return None;
                        };
                        Some(docutilsrs::doctree::SignatureReference {
                            start: reference.start,
                            end: reference.end,
                            uri,
                            classes,
                        })
                    })
                    .collect::<Vec<_>>()
            } else {
                let mut references = Vec::new();
                if let Some((start, end, target)) =
                    cpp_template_introduction_signature_reference(&sig_text)
                    && let Some(target) = self
                        .cpp_domain
                        .resolve_xref(self, docname, "concept", &target)
                {
                    let target_uri = builder.get_target_uri(&target.docname);
                    let uri = if target.docname == docname && !target.anchor.is_empty() {
                        format!("#{}", target.anchor)
                    } else {
                        let relative = relative_uri(&source_uri, &target_uri);
                        if target.anchor.is_empty() {
                            relative
                        } else {
                            format!("{relative}#{}", target.anchor)
                        }
                    };
                    references.push(docutilsrs::doctree::SignatureReference {
                        start,
                        end,
                        uri,
                        classes: "reference internal".to_string(),
                    });
                }
                if let Some((start, end, target)) =
                    cpp_template_parameter_type_reference(tree, node_id, &sig_text)
                    && let Some(target) =
                        self.cpp_domain
                            .resolve_xref(self, docname, "templateparam", &target)
                {
                    let target_uri = builder.get_target_uri(&target.docname);
                    let uri = if target.docname == docname && !target.anchor.is_empty() {
                        format!("#{}", target.anchor)
                    } else {
                        let relative = relative_uri(&source_uri, &target_uri);
                        if target.anchor.is_empty() {
                            relative
                        } else {
                            format!("{relative}#{}", target.anchor)
                        }
                    };
                    references.push(docutilsrs::doctree::SignatureReference {
                        start,
                        end,
                        uri,
                        classes: "reference internal".to_string(),
                    });
                }
                let anchor = match &tree.node(node_id).kind {
                    NodeKind::ObjectDescription { ids, .. } => ids,
                    _ => "",
                };
                if !anchor.is_empty() {
                    for (start, end) in cpp_template_introduction_parameter_references(&sig_text) {
                        references.push(docutilsrs::doctree::SignatureReference {
                            start,
                            end,
                            uri: format!("#{anchor}"),
                            classes: "reference internal".to_string(),
                        });
                    }
                    for (start, end) in cpp_template_declaration_parameter_references(&sig_text) {
                        references.push(docutilsrs::doctree::SignatureReference {
                            start,
                            end,
                            uri: format!("#{anchor}"),
                            classes: "reference internal".to_string(),
                        });
                    }
                }
                references
            };
            if let NodeKind::ObjectDescription {
                signature_references,
                ..
            } = &mut tree.node_mut(node_id).kind
            {
                *signature_references = references;
            }
        }
    }

    /// Resolve cross-references using the flat HTML builder's target URIs.
    pub fn resolve_xref_nodes(&self, tree: &mut Doctree, docname: &str) {
        let builder = crate::builders::html::HtmlBuilder::new();
        self.resolve_xref_nodes_with_builder(tree, docname, &builder);
    }

    fn python_class_context(tree: &Doctree, id: NodeId) -> Option<String> {
        let mut parent = tree.node(id).parent;
        while let Some(parent_id) = parent {
            if let NodeKind::ObjectDescription { classes, ids, .. } = &tree.node(parent_id).kind
                && classes.split_whitespace().any(|class| class == "py")
                && classes.split_whitespace().any(|class| class == "class")
            {
                return Some(ids.clone());
            }
            parent = tree.node(parent_id).parent;
        }
        None
    }

    /// Resolve cross-references using target URIs from the active builder.
    ///
    /// Builders with directory or single-page output should use this helper
    /// instead of [`Self::resolve_xref_nodes`] to keep generated links valid.
    pub(crate) fn resolve_xref_nodes_with_builder<B: crate::builders::Builder>(
        &self,
        tree: &mut Doctree,
        docname: &str,
        builder: &B,
    ) {
        use crate::domains::Domain as _;
        use crate::util_osutil::relative_uri;

        const KNOWN_STD_REFTYPES: &[&str] = &[
            "ref", "doc", "term", "numref", "keyword", "confval", "event", "option", "any",
            "download", "source",
        ];
        const KNOWN_RST_REFTYPES: &[&str] = &["dir", "role"];

        // `sphinx.ext.extlinks`' `extlinks = {name: (url_template, caption_template), ...}`
        // registers one role per key that renders an external link, e.g.
        // `:dudir:`error`` -> `<a class="extlink-dudir reference external"
        // href="https://.../directives.html#error">error</a>`. The extension
        // itself isn't executed (no `add_role` call happens), so its role
        // names are recognized here directly from the raw `conf.py` dict
        // (`self.config` may not have `extlinks` "registered" as a typed
        // option, hence `raw_config()` rather than `get()`).
        let extlinks: Vec<(&str, &str, Option<&str>)> = self
            .config
            .raw_config()
            .get("extlinks")
            .and_then(ConfigVal::as_map)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|(name, val)| {
                        let parts = val.as_list()?;
                        let url = parts.first()?.as_str()?;
                        let caption = parts.get(1).and_then(ConfigVal::as_str);
                        Some((name.as_str(), url, caption))
                    })
                    .collect()
            })
            .unwrap_or_default();

        fn flatten_text(tree: &Doctree, id: NodeId) -> String {
            let mut out = String::new();
            for &child in &tree.node(id).children {
                if let NodeKind::Text(s) = &tree.node(child).kind {
                    out.push_str(s);
                }
            }
            out
        }

        let base_uri = builder.get_target_uri(docname);
        let cpp_namespaces = cpp_namespace_contexts(tree);

        // A single forward pass over the arena (`0..nodes_len()`) rather
        // than a recursive parent->child walk collected into a `Vec`
        // first: `Doctree`'s arena already stores nodes in (pre-)creation
        // order, since `append`/`push` always add a parent before any of
        // its children, so indices alone give the same traversal order
        // without the extra recursion or intermediate allocation. Nodes
        // this loop itself appends (the new `Reference`'s `Inline` span
        // and its `Text` child) land past the upfront `nodes_len()` and
        // are simply never visited, which is correct — they can't match
        // `KNOWN_STD_REFTYPES` anyway.
        for id in 0..tree.nodes_len() {
            let mut cpp_scope = cpp_namespaces.get(&id).cloned().unwrap_or_default();
            cpp_extend_scope(&mut cpp_scope, &cpp_parent_scope(tree, id));

            if matches!(
                &tree.node(id).kind,
                NodeKind::Inline { classes } if classes == "rfc-reference"
            ) {
                let content = flatten_text(tree, id);
                let (target, explicit_title) = crate::domains::scan::split_phrase(&content);
                let (number, fragment) = target
                    .split_once('#')
                    .map_or((target.as_str(), None), |(number, fragment)| {
                        (number, Some(fragment))
                    });
                let Ok(number) = number.trim().parse::<u32>() else {
                    continue;
                };
                let base_url = self
                    .config
                    .raw_config()
                    .get("rfc_base_url")
                    .and_then(ConfigVal::as_str)
                    .unwrap_or("https://datatracker.ietf.org/doc/html/");
                let mut refuri = format!("{base_url}rfc{number}.html");
                if let Some(fragment) = fragment {
                    refuri.push('#');
                    refuri.push_str(fragment);
                }

                let old_children = tree.node(id).children.clone();
                for child in old_children {
                    tree.detach(child);
                }
                tree.set_kind(
                    id,
                    NodeKind::Reference {
                        name: String::new(),
                        refuri,
                        anonymous: false,
                        classes: "rfc reference external".to_string(),
                    },
                );
                let title = explicit_title.unwrap_or_else(|| format!("RFC {number}"));
                tree.append(id, NodeKind::Text(title));
                continue;
            }

            if matches!(
                &tree.node(id).kind,
                NodeKind::Inline { classes } if classes == "pep-reference"
            ) {
                let content = flatten_text(tree, id);
                let (target, explicit_title) = crate::domains::scan::split_phrase(&content);
                let (number, fragment) = target
                    .split_once('#')
                    .map_or((target.as_str(), None), |(number, fragment)| {
                        (number, Some(fragment))
                    });
                let Ok(number) = number.trim().parse::<u32>() else {
                    continue;
                };
                let base_url = self
                    .config
                    .raw_config()
                    .get("pep_base_url")
                    .and_then(ConfigVal::as_str)
                    .unwrap_or("https://peps.python.org/");
                let mut refuri = format!("{base_url}pep-{number:04}/");
                if let Some(fragment) = fragment {
                    refuri.push('#');
                    refuri.push_str(fragment);
                }

                let old_children = tree.node(id).children.clone();
                for child in old_children {
                    tree.detach(child);
                }
                tree.set_kind(
                    id,
                    NodeKind::Reference {
                        name: String::new(),
                        refuri,
                        anonymous: false,
                        classes: "pep reference external".to_string(),
                    },
                );
                let title = explicit_title.unwrap_or_else(|| format!("PEP {number}"));
                let strong = tree.append(id, NodeKind::Strong);
                tree.append(strong, NodeKind::Text(title));
                continue;
            }

            // `sphinx.ext.extlinks` roles (e.g. `dudir`, `duref`) take
            // priority over the std/rst-domain dispatch below since their
            // names never collide with a domain-prefixed (`domain:reftype`)
            // or std reftype name.
            if let NodeKind::Inline { classes } = &tree.node(id).kind {
                if let Some(&(name, url_tmpl, caption_tmpl)) =
                    extlinks.iter().find(|(name, ..)| *name == classes.as_str())
                {
                    let content = flatten_text(tree, id);
                    let old_children: Vec<NodeId> = tree.node(id).children.clone();
                    if let Some(rest) = content.strip_prefix('!') {
                        // Bang prefix disables the link (same `XRefRole`
                        // "disabled" behavior as std/rst-domain roles).
                        for child in old_children {
                            tree.detach(child);
                        }
                        tree.set_kind(
                            id,
                            NodeKind::Inline {
                                classes: format!("extlink-{name} docutils literal notranslate"),
                            },
                        );
                        tree.append(id, NodeKind::Text(rest.to_string()));
                        continue;
                    }
                    let (part, explicit_title) = crate::domains::scan::split_phrase(&content);
                    let url = url_tmpl.replace("%s", &part);
                    let title = explicit_title.unwrap_or_else(|| match caption_tmpl {
                        Some(c) => c.replace("%s", &part),
                        None => part.clone(),
                    });
                    for child in old_children {
                        tree.detach(child);
                    }
                    tree.set_kind(
                        id,
                        NodeKind::Reference {
                            name: String::new(),
                            refuri: url,
                            anonymous: false,
                            classes: format!("extlink-{name} reference external"),
                        },
                    );
                    tree.append(id, NodeKind::Text(title));
                    continue;
                }
            }

            // `domain` is `"std"` for a bare std-domain reftype
            // (`Inline{classes: "ref"}`), `"rst"` for a domain-prefixed one,
            // or explicitly stored on a `NodeKind::PendingXref`.
            let (is_pending_xref, domain, reftype, raw_target, explicit_title, program) =
                match &tree.node(id).kind {
                    NodeKind::PendingXref {
                        reftype,
                        reftarget,
                        refdomain,
                        refprogram,
                        refexplicit,
                        ..
                    } => {
                        let content = flatten_text(tree, id);
                        let exp_title = if *refexplicit { Some(content) } else { None };
                        let dom = if refdomain.is_empty() {
                            "std".to_string()
                        } else {
                            refdomain.clone()
                        };
                        (
                            true,
                            dom,
                            reftype.clone(),
                            reftarget.clone(),
                            exp_title,
                            refprogram.clone(),
                        )
                    }
                    NodeKind::Inline { classes } => {
                        let role_class = classes
                            .strip_prefix("myst-role ")
                            .unwrap_or(classes.as_str());
                        if KNOWN_STD_REFTYPES.contains(&role_class) {
                            let content = flatten_text(tree, id);
                            let (raw_target, explicit_title) =
                                crate::domains::scan::split_phrase(&content);
                            (
                                false,
                                "std".to_string(),
                                role_class.to_string(),
                                raw_target,
                                explicit_title,
                                None,
                            )
                        } else if role_class.split_whitespace().any(|c| c == "std-event")
                            && !role_class.split_whitespace().any(|c| c == "std")
                        {
                            let content = flatten_text(tree, id);
                            let (raw_target, explicit_title) =
                                crate::domains::scan::split_phrase(&content);
                            (
                                false,
                                "std".to_string(),
                                "event".to_string(),
                                raw_target,
                                explicit_title,
                                None,
                            )
                        } else if role_class.split_whitespace().next() == Some("xref") {
                            let mut parts = role_class.split_whitespace();
                            let _ = parts.next();
                            let (Some(domain), Some(rc)) = (parts.next(), parts.next()) else {
                                continue;
                            };
                            let Some(reftype) = rc
                                .strip_prefix(domain)
                                .and_then(|name| name.strip_prefix('-'))
                            else {
                                continue;
                            };
                            let content = flatten_text(tree, id);
                            let (raw_target, explicit_title) =
                                crate::domains::scan::split_phrase(&content);
                            (
                                false,
                                domain.to_string(),
                                reftype.to_string(),
                                raw_target,
                                explicit_title,
                                None,
                            )
                        } else if let Some(objtype) =
                            self.std_domain.object_type_for_role(role_class)
                        {
                            let content = flatten_text(tree, id);
                            let (raw_target, explicit_title) =
                                crate::domains::scan::split_phrase(&content);
                            (
                                false,
                                "std".to_string(),
                                objtype.to_string(),
                                raw_target,
                                explicit_title,
                                None,
                            )
                        } else {
                            match role_class.split_once(':') {
                                Some(("rst", rt)) if KNOWN_RST_REFTYPES.contains(&rt) => {
                                    let content = flatten_text(tree, id);
                                    let (raw_target, explicit_title) =
                                        crate::domains::scan::split_phrase(&content);
                                    (
                                        false,
                                        "rst".to_string(),
                                        rt.to_string(),
                                        raw_target,
                                        explicit_title,
                                        None,
                                    )
                                }
                                Some((dom, rt)) => {
                                    let content = flatten_text(tree, id);
                                    let (raw_target, explicit_title) =
                                        crate::domains::scan::split_phrase(&content);
                                    (
                                        false,
                                        dom.to_string(),
                                        rt.to_string(),
                                        raw_target,
                                        explicit_title,
                                        None,
                                    )
                                }
                                _ => continue,
                            }
                        }
                    }
                    _ => continue,
                };

            let content = flatten_text(tree, id);
            // A leading `!` disables cross-reference resolution entirely
            // (mirrors `sphinx.roles.XRefRole.__call__`'s `disabled` flag):
            // the role still renders as plain text with the bang stripped and
            // no `pending_xref`/link ever created. Updating `NodeKind` keeps
            // subsequent `resolve_xref_nodes` passes idempotent.
            if let Some(rest) = content
                .strip_prefix('!')
                .or_else(|| raw_target.strip_prefix('!'))
            {
                let old_children: Vec<NodeId> = tree.node(id).children.clone();
                for child in old_children {
                    tree.detach(child);
                }
                let disabled_classes = if domain.is_empty() {
                    format!("std std-{reftype} docutils literal notranslate")
                } else {
                    format!("{domain} {domain}-{reftype} docutils literal notranslate")
                };
                tree.set_kind(
                    id,
                    NodeKind::Inline {
                        classes: disabled_classes,
                    },
                );
                tree.append(id, NodeKind::Text(rest.to_string()));
                continue;
            }
            let (target, shorten) = match raw_target.strip_prefix('~') {
                Some(rest) => (rest.to_string(), true),
                None => (raw_target.clone(), false),
            };
            if domain == "std" && reftype == "source" {
                if let Some((_resolved_path, out_uri, fragment)) =
                    self.resolve_source_target(docname, &target)
                {
                    let mut href = relative_uri(&base_uri, &out_uri);
                    if let Some(frag) = fragment {
                        href.push('#');
                        href.push_str(&frag);
                    }
                    let title = explicit_title.unwrap_or_else(|| target.clone());
                    let old_children: Vec<NodeId> = tree.node(id).children.clone();
                    for child in old_children {
                        tree.detach(child);
                    }
                    tree.set_kind(
                        id,
                        NodeKind::Reference {
                            name: out_uri,
                            refuri: href,
                            anonymous: false,
                            classes: "reference internal view-source".to_string(),
                        },
                    );
                    let span = tree.append(
                        id,
                        NodeKind::Inline {
                            classes: "std std-source".to_string(),
                        },
                    );
                    tree.append(span, NodeKind::Text(title));
                    continue;
                }
            }
            if domain == "std" && reftype == "download" {
                if target.contains("://") {
                    tree.set_kind(
                        id,
                        NodeKind::Reference {
                            name: String::new(),
                            refuri: target,
                            anonymous: false,
                            classes: "reference download external".to_string(),
                        },
                    );
                    continue;
                }
                if let Some(download) =
                    crate::downloads::DownloadTarget::resolve(&self.srcdir, docname, &target)
                {
                    let href = relative_uri(&base_uri, &download.output_uri());
                    tree.set_kind(
                        id,
                        NodeKind::Reference {
                            name: download.source_relative,
                            refuri: href,
                            anonymous: false,
                            classes: "reference download internal".to_string(),
                        },
                    );
                    continue;
                }
                eprintln!(
                    "Warning: download file not readable: {target:?} (referenced from {docname:?})"
                );
            }
            if matches!(domain.as_str(), "c" | "cpp")
                && matches!(reftype.as_str(), "expr" | "texpr")
            {
                let identifier_ranges = if domain == "cpp" {
                    cpp_expression_identifier_ranges(&content)
                } else {
                    c_expression_identifier_ranges(&content)
                };
                let resolved_identifiers = identifier_ranges
                    .into_iter()
                    .filter_map(|(start, end)| {
                        let identifier = &content[start..end];
                        let target = if domain == "cpp" {
                            self.cpp_domain
                                .resolve_xref_in_scope(self, docname, "any", identifier, &cpp_scope)
                        } else {
                            self.c_domain.resolve_xref(self, docname, "any", identifier)
                        }?;
                        Some((start, end, target))
                    })
                    .collect::<Vec<_>>();
                if !resolved_identifiers.is_empty() {
                    let old_children = tree.node(id).children.clone();
                    for child in old_children {
                        tree.detach(child);
                    }
                    tree.set_kind(
                        id,
                        NodeKind::Inline {
                            classes: format!("{domain}-{reftype} sig sig-inline {domain}"),
                        },
                    );
                    let mut cursor = 0;
                    for (start, end, resolved) in resolved_identifiers {
                        if cursor < start {
                            tree.append(id, NodeKind::Text(content[cursor..start].to_string()));
                        }
                        let target_uri = builder.get_target_uri(&resolved.docname);
                        let href = if resolved.docname == docname && !resolved.anchor.is_empty() {
                            format!("#{}", resolved.anchor)
                        } else {
                            let relative = relative_uri(&base_uri, &target_uri);
                            if resolved.anchor.is_empty() {
                                relative
                            } else {
                                format!("{relative}#{}", resolved.anchor)
                            }
                        };
                        let reference = tree.append(
                            id,
                            NodeKind::Reference {
                                name: String::new(),
                                refuri: href,
                                anonymous: false,
                                classes: "reference internal".to_string(),
                            },
                        );
                        tree.append(reference, NodeKind::Text(content[start..end].to_string()));
                        cursor = end;
                    }
                    if cursor < content.len() {
                        tree.append(id, NodeKind::Text(content[cursor..].to_string()));
                    }
                    continue;
                }
            }
            let contextual_target = (domain == "py"
                && matches!(
                    reftype.as_str(),
                    "meth" | "classmethod" | "staticmethod" | "attr"
                )
                && !target.starts_with('.')
                && !target.contains('.'))
            .then(|| Self::python_class_context(tree, id).map(|class| format!("{class}.{target}")))
            .flatten();
            let resolve_target = contextual_target.as_deref().unwrap_or(&target);
            let resolution_target = if domain == "cpp"
                && matches!(reftype.as_str(), "expr" | "texpr")
            {
                cpp_reference_candidates(&target)
                    .into_iter()
                    .find(|candidate| {
                        self.cpp_domain
                            .resolve_xref_in_scope(self, docname, &reftype, candidate, &cpp_scope)
                            .is_some()
                    })
                    .unwrap_or_else(|| target.clone())
            } else {
                target.clone()
            };

            let resolved = match domain.as_str() {
                "std" if reftype == "option" => self
                    .std_domain
                    .resolve_option_xref(program.as_deref(), &target),
                "std" | "" if reftype == "any" => self
                    .c_domain
                    .resolve_xref(self, docname, &reftype, &target)
                    .or_else(|| {
                        self.cpp_domain
                            .resolve_xref(self, docname, &reftype, &target)
                    })
                    .or_else(|| {
                        self.std_domain.resolve_xref_explicit(
                            self,
                            docname,
                            &reftype,
                            &target,
                            explicit_title.is_some(),
                        )
                    }),
                "std" | "" => self.std_domain.resolve_xref_explicit(
                    self,
                    docname,
                    &reftype,
                    &target,
                    explicit_title.is_some(),
                ),
                "js" => self
                    .js_domain
                    .resolve_xref(self, docname, &reftype, &target),
                "lean" => self
                    .lean_domain
                    .resolve_xref(self, docname, &reftype, &target),
                "py" => self
                    .py_domain
                    .resolve_xref(self, docname, &reftype, resolve_target),
                "c" => self.c_domain.resolve_xref(self, docname, &reftype, &target),
                "cpp" => self.cpp_domain.resolve_xref_in_scope(
                    self,
                    docname,
                    &reftype,
                    &resolution_target,
                    &cpp_scope,
                ),
                "rst" => self
                    .rst_domain
                    .resolve_xref(self, docname, &reftype, &target),
                "rust" => self
                    .rust_domain
                    .resolve_xref(self, docname, &reftype, &target),
                custom_domain => self
                    .custom_domains
                    .get(custom_domain)
                    .and_then(|custom| custom.resolve_xref(self, docname, &reftype, &target)),
            };
            let external = resolved
                .is_none()
                .then(|| self.resolve_external_xref(&domain, &reftype, &resolution_target))
                .flatten();

            let unresolved_class = match domain.as_str() {
                "js" => format!("xref js js-{reftype}"),
                "lean" => format!("xref lean lean-{reftype}"),
                "py" => format!("xref py py-{reftype}"),
                "rst" => format!("xref rst rst-{reftype}"),
                "rust" => format!("xref rust rust-{reftype}"),
                "c" => format!("xref c c-{reftype}"),
                "cpp" => format!("xref cpp cpp-{reftype}"),
                custom_domain if self.custom_domains.contains_key(custom_domain) => {
                    format!("xref {custom_domain} {custom_domain}-{reftype}")
                }
                _ if reftype == "doc" => {
                    if resolved.is_some() || external.is_some() {
                        "doc".to_string()
                    } else {
                        "xref doc".to_string()
                    }
                }
                _ => format!("xref std std-{reftype}"),
            };

            if resolved.is_none() && external.is_none() {
                if is_pending_xref {
                    let title = if let Some(t) = &explicit_title {
                        t.clone()
                    } else if shorten {
                        shorten_xref_target(&target, &domain)
                    } else {
                        target.clone()
                    };
                    let old_children: Vec<NodeId> = tree.node(id).children.clone();
                    for child in old_children {
                        tree.detach(child);
                    }
                    tree.set_kind(
                        id,
                        NodeKind::Inline {
                            classes: unresolved_class,
                        },
                    );
                    tree.append(id, NodeKind::Text(title));
                }
                continue;
            }

            let generic_any_classes = if domain == "std" && reftype == "any" {
                resolved.as_ref().and_then(|resolved| {
                    self.cpp_domain
                        .objects
                        .iter()
                        .find_map(|((objtype, _), (owner, anchor, _))| {
                            (owner == &resolved.docname && anchor == &resolved.anchor)
                                .then(|| format!("xref any cpp cpp-{objtype} docutils literal notranslate"))
                        })
                        .or_else(|| {
                            self.c_domain
                                .objects
                                .iter()
                                .find_map(|((objtype, _), (owner, anchor, _))| {
                                    (owner == &resolved.docname && anchor == &resolved.anchor)
                                        .then(|| format!("xref any c c-{objtype} docutils literal notranslate"))
                                })
                        })
                })
            } else {
                None
            };
            let resolved_class = match (domain.as_str(), reftype.as_str()) {
                ("c", _) => format!("c c-{reftype}"),
                ("cpp", "any") => "xref cpp-any cpp docutils literal notranslate".to_string(),
                ("cpp", _) => format!("cpp cpp-{reftype}"),
                ("js", _) => format!("js js-{reftype}"),
                ("lean", _) => format!("lean lean-{reftype}"),
                ("py", _) => format!("py py-{reftype}"),
                ("rst", _) => format!("rst rst-{reftype}"),
                ("rust", _) => format!("rust rust-{reftype}"),
                (custom_domain, _) if self.custom_domains.contains_key(custom_domain) => {
                    format!("{custom_domain} {custom_domain}-{reftype}")
                }
                ("std", "any") if generic_any_classes.is_some() => {
                    generic_any_classes.unwrap_or_default()
                }
                (_, "doc") => "doc".to_string(),
                _ => format!("std std-{reftype}"),
            };

            let title = if let Some(t) = &explicit_title {
                t.clone()
            } else if shorten {
                shorten_xref_target(&target, &domain)
            } else if domain == "cpp" && matches!(reftype.as_str(), "expr" | "texpr") {
                content.clone()
            } else if contextual_target.is_some() {
                target.clone()
            } else if let Some(resolved) = &resolved {
                resolved.title.clone()
            } else if let Some(external) = external {
                if external.display_name == "-" {
                    target.clone()
                } else {
                    external.display_name.clone()
                }
            } else {
                target.clone()
            };

            let href = if let Some(external) = external {
                external.uri.clone()
            } else {
                let resolved = resolved.as_ref().expect("local xref resolution exists");
                let target_uri = builder.get_target_uri(&resolved.docname);
                // Mirrors `sphinx.util.nodes.make_refnode`: a same-document
                // reference with a target id becomes a bare `#targetid`
                // fragment (docutils resolves `refid` this way at write
                // time), bypassing `relative_uri` entirely — which would
                // otherwise collapse a same-page `to` down to `''`,
                // silently dropping the fragment (see its own `b2 == t2`
                // special case, matched here on purpose since our `to` is
                // always fragment-stripped for that comparison too).
                //
                // For the cross-document case, `make_refnode` computes
                // `get_relative_uri(fromdocname, todocname)` on the *bare*
                // uri and only appends `'#' + targetid` to that *result*
                // afterwards — never feeding the anchor into `relative_uri`
                // itself. That ordering matters: `relative_uri` (both here
                // and upstream) strips any `#fragment` off `to` before
                // comparing paths, so embedding the anchor into `target_uri`
                // first (rather than after) would just have it silently
                // stripped back out again.
                if resolved.docname == docname && !resolved.anchor.is_empty() {
                    format!("#{}", resolved.anchor)
                } else {
                    let rel = relative_uri(&base_uri, &target_uri);
                    if resolved.anchor.is_empty() {
                        rel
                    } else {
                        format!("{rel}#{}", resolved.anchor)
                    }
                }
            };

            let old_children: Vec<NodeId> = tree.node(id).children.clone();
            for child in old_children {
                tree.detach(child);
            }
            tree.set_kind(
                id,
                NodeKind::Reference {
                    name: String::new(),
                    refuri: href,
                    anonymous: false,
                    classes: if external.is_some() {
                        "reference external".to_string()
                    } else {
                        "reference internal".to_string()
                    },
                },
            );
            if domain == "rst" {
                let literal = tree.append(id, NodeKind::Literal);
                tree.append(literal, NodeKind::Text(title));
            } else {
                let span = tree.append(
                    id,
                    NodeKind::Inline {
                        classes: resolved_class,
                    },
                );
                tree.append(span, NodeKind::Text(title));
            }
        }
        self.resolve_autosummary_nodes(tree, docname, builder);
        self.resolve_c_aliases(tree, docname, builder);
        self.resolve_cpp_aliases(tree, docname, builder);
        self.resolve_signature_references(tree, docname);
    }

    /// Expands every `docutilsrs::doctree::NodeKind::Toctree` placeholder
    /// node in `tree` into the real HTML5-visible subtree Sphinx renders
    /// inline in the body for a non-hidden `.. toctree::`: a
    /// `<div class="toctree-wrapper compound">` (mirrored here as a
    /// [`NodeKind::Container`]) containing an optional caption paragraph
    /// followed by a nested bullet list of [`NodeKind::Reference`]s,
    /// titled from `env.titles`/`env.longtitles` and linked with
    /// `docname`-relative hrefs (mirrors `sphinx.util.nodes.make_refnode`
    /// via the same `relative_uri`/`get_target_uri` pair
    /// `resolve_xref_nodes` uses).
    ///
    /// Must run after `resolve_xref_nodes` splices in `:ref:`/`:doc:`
    /// links (order doesn't actually matter between the two passes, but
    /// keeping this one second avoids the new nodes it appends being
    /// walked by the other pass's `0..nodes_len()` loop for no reason).
    ///
    /// **Accepted deviation** (see `crate::toctree`'s own module doc):
    /// nested entries are only resolved via `env.toctree_includes`
    /// (i.e. a listed document that itself contains a `.. toctree::`),
    /// never by pulling in a target document's own internal section
    /// structure the way upstream's `TocTree.resolve` does for
    /// `maxdepth` levels beyond 1 when no nested toctree exists.
    ///
    /// This convenience method uses flat HTML targets. Builders with a
    /// different output layout should use `resolve_toctree_nodes_with_builder`.
    pub fn resolve_toctree_nodes(&self, tree: &mut Doctree, docname: &str) {
        let builder = crate::builders::html::HtmlBuilder::new();
        self.resolve_toctree_nodes_with_builder(tree, docname, &builder);
    }

    /// Expand toctrees using target URIs from the active builder.
    pub(crate) fn resolve_toctree_nodes_with_builder<B: crate::builders::Builder>(
        &self,
        tree: &mut Doctree,
        docname: &str,
        builder: &B,
    ) {
        let base_uri = builder.get_target_uri(docname);

        for id in 0..tree.nodes_len() {
            let (caption, maxdepth, hidden, entries) = match &tree.node(id).kind {
                NodeKind::Toctree {
                    caption,
                    maxdepth,
                    hidden,
                    entries,
                } => (caption.clone(), *maxdepth, *hidden, entries.clone()),
                _ => continue,
            };
            if hidden {
                tree.set_kind(id, NodeKind::Comment);
                continue;
            }
            tree.set_kind(
                id,
                NodeKind::Container {
                    classes: "toctree-wrapper compound".to_string(),
                },
            );
            // Entries are written relative to the directory containing
            // *this* document (e.g. `usage/restructuredtext/index.rst`
            // listing `basics` really means `usage/restructuredtext/basics`),
            // matching `scan_toctree_entries`'s own qualification above.
            let entries: Vec<String> = entries
                .into_iter()
                .map(|entry| docname_join(docname, &entry))
                .collect();
            let resolve_depth = if maxdepth <= 0 { 0 } else { maxdepth as usize };
            let toc_depth = if maxdepth <= 0 {
                usize::MAX
            } else {
                maxdepth as usize
            };
            let mut resolved = crate::toctree::resolve_from_entries(self, &entries, resolve_depth);
            for entry in &mut resolved {
                Self::enrich_toc_entry_with_sections(self, entry, toc_depth.saturating_sub(1));
            }
            if !resolved.is_empty() {
                if let Some(caption) = caption {
                    let p = tree.append(id, NodeKind::Caption);
                    let span = tree.append(
                        p,
                        NodeKind::Inline {
                            classes: "caption-text".to_string(),
                        },
                    );
                    tree.append(span, NodeKind::Text(caption));
                }
                Self::append_toc_entries(builder, tree, id, &resolved, &base_uri);
            }
        }
    }

    /// Recursively append `entries` under `parent` as a
    /// `NodeKind::BulletList` of `NodeKind::ListItem`s, each holding a
    /// `NodeKind::Reference` (linked via `docname`-relative href) and,
    /// when the entry has children, a nested `BulletList` after it —
    /// mirrors the `<li><a href="...">Title</a><ul>...</ul></li>` shape
    /// `resolve_toctree_nodes` doc comment describes.
    fn append_toc_entries(
        builder: &impl crate::builders::Builder,
        tree: &mut Doctree,
        parent: NodeId,
        entries: &[crate::toctree::TocEntry],
        base_uri: &str,
    ) {
        use crate::util_osutil::relative_uri;

        let list = tree.append(parent, NodeKind::BulletList { bullet: '*' });
        for entry in entries {
            let item = tree.append(list, NodeKind::ListItem);
            let (docname, fragment) = entry
                .docname
                .split_once('#')
                .unwrap_or((&entry.docname, ""));
            let mut target_uri = builder.get_target_uri(docname);
            if !fragment.is_empty() {
                target_uri.push('#');
                target_uri.push_str(fragment);
            }
            let fragment = target_uri
                .split_once('#')
                .map(|(_, fragment)| fragment.to_string());
            let mut href = relative_uri(base_uri, &target_uri);
            if let Some(fragment) = fragment {
                if href.is_empty() {
                    href = format!("#{fragment}");
                } else {
                    href.push('#');
                    href.push_str(&fragment);
                }
            }
            let refnode = tree.append(
                item,
                NodeKind::Reference {
                    name: String::new(),
                    refuri: href,
                    anonymous: false,
                    classes: "reference internal".to_string(),
                },
            );
            Self::append_toc_title(tree, refnode, &entry.title);
            if !entry.children.is_empty() {
                Self::append_toc_entries(builder, tree, item, &entry.children, base_uri);
            }
        }
    }

    fn append_toc_title(tree: &mut Doctree, parent: NodeId, title: &str) {
        let mut remaining = title;
        while let Some(start) = remaining.find('\x01') {
            if start > 0 {
                tree.append(parent, NodeKind::Text(remaining[..start].to_string()));
            }
            let literal_start = start + '\x01'.len_utf8();
            let Some(end) = remaining[literal_start..].find('\x02') else {
                tree.append(parent, NodeKind::Text(remaining[start..].to_string()));
                return;
            };
            let literal = tree.append(parent, NodeKind::Literal);
            tree.append(
                literal,
                NodeKind::Text(remaining[literal_start..literal_start + end].to_string()),
            );
            remaining = &remaining[literal_start + end + '\x02'.len_utf8()..];
        }
        if !remaining.is_empty() {
            tree.append(parent, NodeKind::Text(remaining.to_string()));
        }
    }

    fn enrich_toc_entry_with_sections(
        env: &BuildEnvironment,
        entry: &mut crate::toctree::TocEntry,
        remaining_depth: usize,
    ) {
        if remaining_depth == 0 {
            entry.children.clear();
            return;
        }
        if !entry.docname.contains('#') {
            let sections = local_section_entries(env, &entry.docname);
            let nested = std::mem::take(&mut entry.children);
            entry.children = if sections.is_empty() {
                nested
            } else {
                sections
            };
        }
        for child in &mut entry.children {
            Self::enrich_toc_entry_with_sections(env, child, remaining_depth.saturating_sub(1));
        }
    }

    /// Record that `docname` contains a toctree with `entries` (already
    /// bare docnames, in document order).
    ///
    /// Mirrors `BuildEnvironment.note_toctree`: updates `toctree_includes`
    /// / `toc_num_entries` and marks `docname` as a rebuild-dependent of
    /// every entry (consulted by incremental rebuild, **H8**, to know which
    /// parent page's toctree needs regenerating when a child doc changes).
    pub fn note_toctree(&mut self, docname: impl Into<String>, entries: Vec<String>) {
        let docname = docname.into();
        self.toc_num_entries.insert(docname.clone(), entries.len());
        for entry in &entries {
            self.files_to_rebuild
                .entry(entry.clone())
                .or_default()
                .insert(docname.clone());
        }
        self.toctree_includes.insert(docname, entries);
    }

    pub fn note_hidden_toctree(&mut self, docname: impl Into<String>, entries: Vec<String>) {
        let docname = docname.into();
        if entries.is_empty() {
            self.hidden_toctree_includes.remove(&docname);
            return;
        }
        for entry in &entries {
            self.files_to_rebuild
                .entry(entry.clone())
                .or_default()
                .insert(docname.clone());
        }
        self.hidden_toctree_includes.insert(docname, entries);
    }

    /// # H2f: consistency check
    ///
    /// Return a warning for every found document that is not the root
    /// document and is not reachable from any toctree.
    ///
    /// Mirrors `BuildEnvironment.check_consistency`'s
    /// `"document isn't included in any toctree"` warning text.
    pub fn check_consistency(&self) -> Vec<String> {
        let root_doc = self.config.root_doc();
        let mut included: HashSet<&str> = HashSet::new();
        for entries in self.toctree_includes.values() {
            for e in entries {
                included.insert(e.as_str());
            }
        }
        for entries in self.hidden_toctree_includes.values() {
            for e in entries {
                included.insert(e.as_str());
            }
        }
        for entries in self.included.values() {
            for e in entries {
                included.insert(e.as_str());
            }
        }

        let mut warnings: Vec<String> = self
            .found_docs()
            .iter()
            .filter(|d| {
                d.as_str() != root_doc
                    && !included.contains(d.as_str())
                    && !self
                        .metadata
                        .get(d.as_str())
                        .and_then(|meta| meta.get("orphan"))
                        .is_some_and(|val| val.eq_ignore_ascii_case("true"))
            })
            .map(|d| {
                format!(
                    "{}: WARNING: document isn't included in any toctree [toc.not_included]",
                    self.doc2path(d).display()
                )
            })
            .collect();
        warnings.sort();
        warnings
    }

    /// Return Sphinx-compatible info messages for documents referenced by
    /// multiple visible or hidden toctrees.
    pub fn multiple_toctree_parent_messages(&self) -> Vec<String> {
        let mut parents_by_child = std::collections::BTreeMap::<String, Vec<String>>::new();
        for toctrees in [&self.toctree_includes, &self.hidden_toctree_includes] {
            for (parent, children) in toctrees {
                for child in children {
                    parents_by_child
                        .entry(child.clone())
                        .or_default()
                        .push(parent.clone());
                }
            }
        }

        parents_by_child
            .into_iter()
            .filter_map(|(docname, mut parents)| {
                if parents.len() < 2 {
                    return None;
                }
                parents.sort();
                let selected = parents.last()?;
                let parents = parents
                    .iter()
                    .map(|parent| sphinx_repr(parent))
                    .collect::<Vec<_>>()
                    .join(", ");
                Some(format!(
                    "document is referenced in multiple toctrees: [{parents}], selecting: {selected} <- {docname}"
                ))
            })
            .collect()
    }

    /// Return Sphinx-compatible warnings for circular references in every
    /// recorded visible or hidden toctree.
    pub fn toctree_cycle_warnings(&self) -> Vec<String> {
        let docnames: std::collections::BTreeSet<_> = self
            .toctree_includes
            .keys()
            .chain(self.hidden_toctree_includes.keys())
            .cloned()
            .collect();
        docnames
            .iter()
            .flat_map(|docname| crate::toctree::resolve_with_hidden_diagnostics(self, docname, 0).1)
            .collect()
    }

    /// # H8a: incremental rebuild — outdated detection
    ///
    /// Determine which documents need (re-)reading.
    ///
    /// Mirrors `BuildEnvironment.get_outdated_files(config_changed)`,
    /// returning `(added, changed, removed)` docname lists (each sorted).
    ///
    /// - `added`: found but never read before (no `all_docs` entry).
    /// - `changed`: previously read, but `config_changed` is `true`, the
    ///   docname is in [`reread_always`](Self) (mirrors upstream's
    ///   `env.reread_always`, e.g. documents using `today`/`now`), or its
    ///   source file (or any recorded dependency) has a newer mtime than
    ///   its last-read time.
    /// - `removed`: previously read (has an `all_docs` entry) but no
    ///   longer in [`found_docs`](Self::found_docs).
    ///
    /// `config_changed` should be `true` when the caller has determined
    /// the resolved config differs from what was persisted with this env
    /// (compare [`SphinxConfig::stable_hash`](crate::config::SphinxConfig::stable_hash)
    /// against [`EnvPersisted::config_hash`]) — every previously-read
    /// document is then reported as `changed` regardless of mtime,
    /// matching upstream's "config changed -> re-read everything"
    /// fallback.
    ///
    /// **Accepted deviation:** mtime resolution is whatever the
    /// filesystem/OS clock gives (the same source upstream's `os.stat`
    /// uses), not content hashing.
    pub fn get_outdated(&self, config_changed: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
        self.get_outdated_with_debug_logs(config_changed).0
    }

    /// Determine which documents need rereading and return Sphinx-compatible
    /// debug messages explaining each incremental-read decision.
    pub fn get_outdated_with_debug_logs(
        &self,
        config_changed: bool,
    ) -> OutdatedDocDetails {
        let found = self.found_docs();
        let mut removed: Vec<String> = self
            .all_docs
            .keys()
            .filter(|d| !found.contains(d.as_str()))
            .cloned()
            .collect();
        removed.sort();

        let mut added = Vec::new();
        let mut changed = Vec::new();
        let mut debug_messages = Vec::new();

        for docname in found {
            let Some(&last_read) = self.all_docs.get(docname) else {
                added.push(docname.clone());
                if !config_changed {
                    debug_messages.push(format!("[build target] added {}", sphinx_repr(docname)));
                }
                continue;
            };
            if config_changed {
                changed.push(docname.clone());
                continue;
            }
            if self.reread_always.contains(docname) {
                debug_messages.push(format!(
                    "[build target] changed {}: re-read forced",
                    sphinx_repr(docname)
                ));
                changed.push(docname.clone());
                continue;
            }
            if !self.has_stored_doctree(docname) {
                debug_messages.push(format!(
                    "[build target] changed {}: doctree file does not exist",
                    sphinx_repr(docname)
                ));
                changed.push(docname.clone());
                continue;
            }

            let src_path = self.doc2path(docname);
            let src_mtime = mtime_micros(&src_path);
            let mut outdated = src_mtime.map(|mtime| mtime > last_read).unwrap_or(true);
            if let Some(new_mtime) = src_mtime.filter(|mtime| *mtime > last_read) {
                debug_messages.push(format!(
                    "[build target] changed: {} is outdated ({} -> {})",
                    sphinx_repr(docname),
                    format_sphinx_timestamp(last_read),
                    format_sphinx_timestamp(new_mtime)
                ));
            }
            if !outdated {
                if let Some(deps) = self.dependencies.get(docname) {
                    for dep in deps {
                        let dep_path = self.srcdir.join(dep);
                        if !dep_path.is_file() {
                            debug_messages.push(format!(
                                "[build target] changed: {} is missing dependency {}",
                                sphinx_repr(docname),
                                sphinx_path_repr(&dep_path)
                            ));
                            outdated = true;
                            break;
                        }
                        let Some(dep_mtime) = mtime_micros(&dep_path) else {
                            outdated = true;
                            break;
                        };
                        if dep_mtime > last_read {
                            debug_messages.push(format!(
                                "[build target] changed: {} is outdated due to dependency {} ({} -> {})",
                                sphinx_repr(docname),
                                sphinx_path_repr(&dep_path),
                                format_sphinx_timestamp(last_read),
                                format_sphinx_timestamp(dep_mtime)
                            ));
                            outdated = true;
                            break;
                        }
                    }
                }
            }
            if outdated {
                changed.push(docname.clone());
            }
        }
        added.sort();
        changed.sort();
        ((added, changed, removed), debug_messages)
    }

    /// Purge every trace of `docname` from this environment (mirrors
    /// `BuildEnvironment.clear_doc`), including its persisted doctree
    /// file. Called for every docname [`get_outdated`](Self::get_outdated)
    /// reports as `removed`.
    pub fn remove_doc(&mut self, docname: &str) {
        use crate::domains::Domain as _;

        self.all_docs.remove(docname);
        self.dependencies.remove(docname);
        self.included.remove(docname);
        self.reread_always.remove(docname);
        self.metadata.remove(docname);
        self.titles.remove(docname);
        self.longtitles.remove(docname);
        self.toc_num_entries.remove(docname);
        self.toc_secnumbers.remove(docname);
        self.toctree_includes.remove(docname);
        self.hidden_toctree_includes.remove(docname);
        self.files_to_rebuild.remove(docname);
        for deps in self.files_to_rebuild.values_mut() {
            deps.remove(docname);
        }
        self.glob_toctrees.remove(docname);
        self.numbered_toctrees.remove(docname);
        self.pending_xrefs.remove(docname);
        self.indexentries.remove(docname);
        self.std_domain.clear_doc(docname);
        self.js_domain.clear_doc(docname);
        self.c_domain.clear_doc(docname);
        self.cpp_domain.clear_doc(docname);
        self.lean_domain.clear_doc(docname);
        self.py_domain.clear_doc(docname);
        self.rst_domain.clear_doc(docname);
        self.rust_domain.clear_doc(docname);
        for domain in self.custom_domains.values() {
            domain.clear_doc(docname);
        }
        self.source_snapshots.remove(docname);
        if let Ok(path) = self.doctree_path(docname) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// # H8b: environment persistence
    ///
    /// Snapshot the persistable subset of this environment. See
    /// [`EnvPersisted`] for exactly what is (and isn't) included.
    pub fn to_persisted(&self) -> EnvPersisted {
        let mut custom_domain_data = self.custom_domain_data.clone();
        for (name, domain) in &self.custom_domains {
            custom_domain_data.insert(name.clone(), domain.snapshot_json());
        }
        EnvPersisted {
            version: ENV_PERSISTED_VERSION,
            config_hash: self.config.stable_hash(),
            all_docs: self.all_docs.clone(),
            dependencies: self.dependencies.clone(),
            included: self.included.clone(),
            reread_always: self.reread_always.clone(),
            metadata: self.metadata.clone(),
            titles: self.titles.clone(),
            longtitles: self.longtitles.clone(),
            toc_num_entries: self.toc_num_entries.clone(),
            toc_secnumbers: self.toc_secnumbers.clone(),
            toctree_includes: self.toctree_includes.clone(),
            hidden_toctree_includes: self.hidden_toctree_includes.clone(),
            files_to_rebuild: self.files_to_rebuild.clone(),
            glob_toctrees: self.glob_toctrees.clone(),
            numbered_toctrees: self.numbered_toctrees.clone(),
            domaindata: self.domaindata.clone(),
            custom_domain_data,
            std_domain: self.std_domain.clone(),
            js_domain: self.js_domain.clone(),
            c_domain: self.c_domain.clone(),
            cpp_domain: self.cpp_domain.clone(),
            lean_domain: self.lean_domain.clone(),
            py_domain: self.py_domain.clone(),
            rst_domain: self.rst_domain.clone(),
            rust_domain: self.rust_domain.clone(),
            source_snapshots: self.source_snapshots.clone(),
            pending_xrefs: self.pending_xrefs.clone(),
            indexentries: self.indexentries.clone(),
        }
    }

    /// Apply a previously-saved snapshot onto this (freshly-constructed)
    /// environment, overwriting every field [`EnvPersisted`] carries.
    /// Returns the snapshot's `config_hash` so the caller can compare it
    /// against the current config's
    /// [`SphinxConfig::stable_hash`](crate::config::SphinxConfig::stable_hash)
    /// to decide whether a full re-read is needed anyway.
    pub fn apply_persisted(&mut self, p: EnvPersisted) -> u64 {
        let config_hash = p.config_hash;
        self.all_docs = p.all_docs;
        self.dependencies = p.dependencies;
        self.included = p.included;
        self.reread_always = p.reread_always;
        self.metadata = p.metadata;
        self.titles = p.titles;
        self.longtitles = p.longtitles;
        self.toc_num_entries = p.toc_num_entries;
        self.toc_secnumbers = p.toc_secnumbers;
        self.toctree_includes = p.toctree_includes;
        self.hidden_toctree_includes = p.hidden_toctree_includes;
        self.files_to_rebuild = p.files_to_rebuild;
        self.glob_toctrees = p.glob_toctrees;
        self.numbered_toctrees = p.numbered_toctrees;
        self.domaindata = p.domaindata;
        self.custom_domain_data = p.custom_domain_data;
        for (name, domain) in &self.custom_domains {
            if let Some(data) = self.custom_domain_data.get(name) {
                domain.restore_json(data);
            }
        }
        self.std_domain = p.std_domain;
        self.rst_domain = p.rst_domain;
        self.py_domain = p.py_domain;
        self.js_domain = p.js_domain;
        self.c_domain = p.c_domain;
        self.cpp_domain = p.cpp_domain;
        self.rust_domain = p.rust_domain;
        self.lean_domain = p.lean_domain;
        self.source_snapshots = p.source_snapshots;
        self.pending_xrefs = p.pending_xrefs;
        self.indexentries = p.indexentries;
        config_hash
    }

    /// Path to the persisted environment snapshot. Mirrors upstream's
    /// `doctreedir/environment.pickle`, using `.json` instead (see
    /// [`EnvPersisted`]'s doc comment for the format deviation).
    pub fn persisted_path(&self) -> PathBuf {
        self.doctreedir.join("environment.json")
    }

    /// Serialize [`to_persisted`](Self::to_persisted) to
    /// [`persisted_path`](Self::persisted_path).
    pub fn save_persisted(&self) -> Result<(), BuildError> {
        let path = self.persisted_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec(&self.to_persisted())
            .map_err(|e| BuildError::Other(format!("failed to serialize environment: {e}")))?;
        std::fs::write(&path, bytes)?;
        Ok(())
    }

    /// Load a previously-saved environment snapshot, if one exists at
    /// [`persisted_path`](Self::persisted_path) and its
    /// [`EnvPersisted::version`] matches [`ENV_PERSISTED_VERSION`].
    ///
    /// Returns `None` (never an error) for a missing file, an
    /// unreadable/corrupt file, or a version mismatch — all three are
    /// treated identically to upstream's `EnvironmentError` fallback:
    /// "no usable saved environment, start fresh".
    pub fn load_persisted(&self) -> Option<EnvPersisted> {
        let bytes = std::fs::read(self.persisted_path()).ok()?;
        let p: EnvPersisted = serde_json::from_slice(&bytes).ok()?;
        if p.version != ENV_PERSISTED_VERSION {
            return None;
        }
        Some(p)
    }
}

fn sphinx_myst_roles(registered_roles: &HashSet<String>) -> Vec<String> {
    let mut roles = crate::roles::GENERIC_DOCROLES
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .chain(
            crate::roles::SPECIFIC_DOCROLES
                .iter()
                .map(|name| (*name).to_owned()),
        )
        .collect::<Vec<_>>();
    roles.extend(registered_roles.iter().cloned());
    roles
}

fn cpp_expression_identifier_ranges(expression: &str) -> Vec<(usize, usize)> {
    let bytes = expression.as_bytes();
    let mut ranges = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if let Some(end) = expression_literal_end(bytes, cursor) {
            cursor = end;
            continue;
        }
        if !matches!(bytes[cursor], b'_' | b'a'..=b'z' | b'A'..=b'Z') {
            cursor += 1;
            continue;
        }
        let start = cursor;
        loop {
            while cursor < bytes.len()
                && matches!(bytes[cursor], b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9')
            {
                cursor += 1;
            }
            if cursor + 2 < bytes.len()
                && bytes[cursor] == b':'
                && bytes[cursor + 1] == b':'
                && matches!(bytes[cursor + 2], b'_' | b'a'..=b'z' | b'A'..=b'Z')
            {
                cursor += 2;
                continue;
            }
            break;
        }
        ranges.push((start, cursor));
    }
    ranges
}

fn shorten_xref_target(target: &str, domain: &str) -> String {
    let separator = match domain {
        "rust" => "::",
        _ => ".",
    };
    target
        .rsplit(separator)
        .next()
        .unwrap_or(target)
        .to_string()
}

fn local_section_entries(env: &BuildEnvironment, docname: &str) -> Vec<crate::toctree::TocEntry> {
    let Ok(tree) = env.get_doctree(docname) else {
        return Vec::new();
    };
    let mut sections = crate::theme_render::local_toc_from_doctree(Some(&tree), docname);
    if sections
        .first()
        .is_some_and(|entry| env.titles.get(docname) == Some(&entry.title))
    {
        let root = sections.remove(0);
        sections = root.children;
    }
    sections
}

fn is_non_smartquotable_node(kind: &NodeKind) -> bool {
    match kind {
        NodeKind::Image { .. }
        | NodeKind::Keyboard
        | NodeKind::Literal
        | NodeKind::LiteralBlock { .. }
        | NodeKind::Math { .. }
        | NodeKind::MathBlock { .. }
        | NodeKind::Problematic { .. }
        | NodeKind::Raw { .. } => true,
        NodeKind::Inline { classes } => classes.split_whitespace().any(|class| {
            matches!(
                class,
                "option"
                    | "c-expr"
                    | "c-texpr"
                    | "c:expr"
                    | "c:texpr"
                    | "cmd"
                    | "cmdoption"
                    | "code"
                    | "command"
                    | "confval"
                    | "cpp-expr"
                    | "cpp-texpr"
                    | "cpp:expr"
                    | "cpp:texpr"
                    | "download"
                    | "envvar"
                    | "file"
                    | "kbd"
                    | "literal"
                    | "makevar"
                    | "manpage"
                    | "not-smartquotable"
                    | "program"
                    | "regexp"
                    | "samp"
                    | "source"
                    | "token"
            ) || class.starts_with("c:")
                || class.starts_with("cpp:")
                || class.starts_with("js:")
                || class.starts_with("lean:")
                || class.starts_with("py:")
                || class.starts_with("rst:")
                || class.starts_with("rust:")
        }),
        NodeKind::PendingXref {
            refdomain, reftype, ..
        } => {
            matches!(
                refdomain.as_str(),
                "c" | "cpp" | "py" | "js" | "rust" | "lean" | "rst"
            ) || matches!(
                reftype.as_str(),
                "option"
                    | "cmdoption"
                    | "confval"
                    | "envvar"
                    | "makevar"
                    | "program"
                    | "command"
                    | "cmd"
                    | "file"
                    | "samp"
                    | "code"
                    | "kbd"
                    | "manpage"
                    | "regexp"
                    | "token"
                    | "expr"
                    | "texpr"
                    | "download"
                    | "source"
            )
        }
        _ => false,
    }
}

fn apply_smartquotes(tree: &mut Doctree) {
    fn visit(tree: &mut Doctree, id: NodeId, literal: bool) {
        let literal = literal || is_non_smartquotable_node(&tree.node(id).kind);
        if !literal {
            if let NodeKind::Text(text) = &mut tree.node_mut(id).kind {
                *text = smartquote_text(text);
            }
        }
        let children = tree.node(id).children.clone();
        for child in children {
            visit(tree, child, literal);
        }
    }

    visit(tree, tree.root(), false);
}

fn smartquote_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if index + 2 < chars.len() && chars[index..index + 3] == ['.', '.', '.'] {
            out.push('…');
            index += 3;
            continue;
        }
        if index + 1 < chars.len() && chars[index..index + 2] == ['-', '-'] {
            out.push('—');
            index += 2;
            continue;
        }
        let character = chars[index];
        if character == '\'' || character == '"' {
            let previous = chars.get(index.wrapping_sub(1)).copied();
            let next = chars.get(index + 1).copied();
            let apostrophe = character == '\''
                && previous.is_some_and(char::is_alphanumeric)
                && next.is_some_and(char::is_alphanumeric);
            if apostrophe || previous.is_some_and(|value| !value.is_whitespace()) {
                out.push(if character == '\'' { '’' } else { '”' });
            } else if next.is_some_and(|value| !value.is_whitespace()) {
                out.push(if character == '\'' { '‘' } else { '“' });
            } else {
                out.push(if character == '\'' { '’' } else { '”' });
            }
        } else {
            out.push(character);
        }
        index += 1;
    }
    out
}

/// Current [`EnvPersisted::version`]. Bump on any breaking change to that
/// struct's shape so an on-disk file saved by a previous `sphinxdocrs`
/// version is detected as stale (treated as absent) rather than
/// misinterpreted by `serde_json` (which would otherwise silently accept
/// a structurally-compatible-but-semantically-different old file).
pub const ENV_PERSISTED_VERSION: u32 = 5;

/// On-disk snapshot of the parts of [`BuildEnvironment`] that must
/// survive between separate `sphinx-build-rs` invocations for
/// incremental rebuild (**H8a**) to work: which documents were read and
/// when, their titles/toctree structure, and every domain's recovered
/// objects/labels/xrefs. Excludes anything cheaply recomputed every run
/// (`project`, `settings`) or inherently non-serializable (`events`,
/// which holds boxed closures).
///
/// Stored as JSON at `doctreedir/environment.json`
/// ([`BuildEnvironment::persisted_path`]), matching the existing
/// `Doctree::to_bytes`/`from_bytes` (**H2b**) precedent of a versioned
/// serde-json format instead of Python's pickle — an accepted deviation
/// recorded in the port plan (§3, `H8b` row).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvPersisted {
    /// Format version; see [`ENV_PERSISTED_VERSION`].
    pub version: u32,
    /// [`SphinxConfig::stable_hash`](crate::config::SphinxConfig::stable_hash)
    /// at the time this snapshot was saved.
    pub config_hash: u64,
    pub all_docs: HashMap<String, i64>,
    pub dependencies: HashMap<String, HashSet<String>>,
    pub included: HashMap<String, HashSet<String>>,
    pub reread_always: HashSet<String>,
    pub metadata: HashMap<String, HashMap<String, String>>,
    pub titles: HashMap<String, String>,
    pub longtitles: HashMap<String, String>,
    pub toc_num_entries: HashMap<String, usize>,
    pub toc_secnumbers: HashMap<String, HashMap<String, Vec<u32>>>,
    pub toctree_includes: HashMap<String, Vec<String>>,
    pub hidden_toctree_includes: HashMap<String, Vec<String>>,
    pub files_to_rebuild: HashMap<String, HashSet<String>>,
    pub glob_toctrees: HashSet<String>,
    pub numbered_toctrees: HashSet<String>,
    pub domaindata: HashMap<String, HashMap<String, String>>,
    /// JSON-only custom-domain snapshots. Keys never trigger code loading.
    #[serde(default)]
    pub custom_domain_data: BTreeMap<String, serde_json::Value>,
    pub std_domain: StdDomain,
    pub js_domain: JsDomain,
    #[serde(default)]
    pub c_domain: CDomain,
    #[serde(default)]
    pub cpp_domain: CPPDomain,
    pub lean_domain: LeanDomain,
    pub py_domain: PyDomain,
    pub rst_domain: RstDomain,
    pub rust_domain: RustDomain,
    pub source_snapshots: HashMap<String, AnalysisSnapshot>,
    pub pending_xrefs: HashMap<String, Vec<PendingXref>>,
    pub indexentries: HashMap<String, Vec<IndexEntry>>,
}

/// Always-excluded path patterns, matching upstream `sphinx.project.EXCLUDE_PATHS`.
const PROJECT_EXCLUDE_PATHS: &[&str] = &["**/_sources", ".#*", "**/.#*", "*.lproj/**"];

/// Validate a docname: no empty/`..`/absolute path components. Shared by
/// the doctree store so a malformed or hostile docname can't escape
/// `doctreedir`.
fn sanitize_docname(docname: &str) -> Result<(), BuildError> {
    if docname.is_empty() {
        return Err(BuildError::Other("docname must not be empty".into()));
    }
    for component in docname.split('/') {
        if component.is_empty() || component == ".." || component.starts_with('/') {
            return Err(BuildError::Other(format!(
                "invalid docname component {component:?} in {docname:?}"
            )));
        }
    }
    Ok(())
}

/// Current time in microseconds since the Unix epoch, for `all_docs`
/// read-time bookkeeping.
fn now_micros() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0)
}

/// `path`'s modification time in microseconds since the Unix epoch, for
/// [`BuildEnvironment::get_outdated`]'s mtime comparison. `None` when the
/// file doesn't exist or its mtime can't be read (treated as "always
/// outdated" by the caller, the safe default).
fn mtime_micros(path: &Path) -> Option<i64> {
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_micros() as i64)
}

fn sphinx_repr(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn sphinx_path_repr(path: &Path) -> String {
    format!("PosixPath({})", sphinx_repr(&path.to_string_lossy()))
}

fn format_sphinx_timestamp(timestamp: i64) -> String {
    let seconds = timestamp.div_euclid(1_000_000);
    let milliseconds = timestamp.rem_euclid(1_000_000) / 1_000;
    chrono::DateTime::<chrono::Utc>::from_timestamp(seconds, 0)
        .map(|datetime| format!("{}.{milliseconds:03}", datetime.format("%Y-%m-%d %H:%M:%S")))
        .unwrap_or_else(|| timestamp.to_string())
}

#[derive(Debug, Clone)]
struct YamlTocEntry {
    target: String,
    title: Option<String>,
}

fn yaml_toc_entries(source: &str) -> Result<Vec<YamlTocEntry>, BuildError> {
    let data: serde_yaml::Value = serde_yaml::from_str(source)
        .map_err(|e| BuildError::Other(format!("invalid YAML toctree: {e}")))?;
    let mapping = data
        .as_mapping()
        .ok_or_else(|| BuildError::Other("YAML toctree content must be a mapping".into()))?;
    let mut entries = Vec::new();
    for key in ["root", "chapters", "sections"] {
        if let Some(value) = mapping.get(serde_yaml::Value::String(key.into())) {
            collect_yaml_toc_entries(value, &mut entries);
        }
    }
    if let Some(parts) = mapping.get(serde_yaml::Value::String("parts".into())) {
        if let Some(parts) = parts.as_sequence() {
            for part in parts {
                if let Some(part_mapping) = part.as_mapping() {
                    for key in ["chapters", "sections"] {
                        if let Some(value) = part_mapping.get(serde_yaml::Value::String(key.into()))
                        {
                            collect_yaml_toc_entries(value, &mut entries);
                        }
                    }
                }
            }
        }
    }
    Ok(entries)
}

fn collect_yaml_toc_entries(value: &serde_yaml::Value, entries: &mut Vec<YamlTocEntry>) {
    if let Some(target) = value.as_str() {
        entries.push(YamlTocEntry {
            target: target.into(),
            title: None,
        });
        return;
    }
    if let Some(values) = value.as_sequence() {
        for value in values {
            collect_yaml_toc_entries(value, entries);
        }
        return;
    }
    let Some(mapping) = value.as_mapping() else {
        return;
    };
    if mapping
        .get(serde_yaml::Value::String("build".into()))
        .and_then(serde_yaml::Value::as_bool)
        == Some(false)
    {
        return;
    }
    let target = mapping
        .get(serde_yaml::Value::String("file".into()))
        .or_else(|| mapping.get(serde_yaml::Value::String("url".into())))
        .and_then(serde_yaml::Value::as_str);
    if let Some(target) = target {
        entries.push(YamlTocEntry {
            target: target.into(),
            title: mapping
                .get(serde_yaml::Value::String("title".into()))
                .and_then(serde_yaml::Value::as_str)
                .map(String::from),
        });
    }
    for key in ["sections", "subsections"] {
        if let Some(value) = mapping.get(serde_yaml::Value::String(key.into())) {
            collect_yaml_toc_entries(value, entries);
        }
    }
}

const KNOWN_TOCTREE_SOURCE_SUFFIXES: &[&str] = &[".ipynb", ".rst", ".md", ".txt", ".tex", ".latex"];

fn yaml_docname(target: &str) -> Option<String> {
    if target.starts_with('/') || target.contains("://") {
        return None;
    }
    KNOWN_TOCTREE_SOURCE_SUFFIXES
        .iter()
        .find_map(|suffix| target.strip_suffix(suffix))
        .or(Some(target))
        .map(|target| target.trim_start_matches("./").to_string())
}

fn yaml_toc_root_and_children(
    source: &str,
    default_root: &str,
) -> Result<Option<(String, Vec<String>)>, BuildError> {
    let data: serde_yaml::Value = serde_yaml::from_str(source)
        .map_err(|e| BuildError::Other(format!("invalid YAML toctree: {e}")))?;
    let has_root = data
        .as_mapping()
        .and_then(|mapping| mapping.get(serde_yaml::Value::String("root".into())))
        .is_some();
    let entries = yaml_toc_entries(source)?;
    if entries.is_empty() {
        return Ok(None);
    }
    let (root, children) = if has_root {
        let Some(root) = yaml_docname(&entries[0].target) else {
            return Ok(None);
        };
        (root, &entries[1..])
    } else {
        (default_root.to_string(), &entries[..])
    };
    let children = children
        .iter()
        .filter_map(|entry| yaml_docname(&entry.target))
        .collect();
    Ok(Some((root, children)))
}

fn yaml_option_lines(source: &str) -> Result<Vec<String>, BuildError> {
    let data: serde_yaml::Value = serde_yaml::from_str(source)
        .map_err(|e| BuildError::Other(format!("invalid YAML toctree: {e}")))?;
    let Some(mapping) = data.as_mapping() else {
        return Ok(Vec::new());
    };
    let mut lines = Vec::new();
    for options in [
        Some(mapping),
        mapping
            .get(serde_yaml::Value::String("options".into()))
            .and_then(serde_yaml::Value::as_mapping),
    ]
    .into_iter()
    .flatten()
    {
        for key in [
            "maxdepth",
            "caption",
            "glob",
            "hidden",
            "includehidden",
            "numbered",
            "titlesonly",
            "reversed",
        ] {
            let Some(value) = options.get(serde_yaml::Value::String(key.into())) else {
                continue;
            };
            if key != "maxdepth" && key != "caption" && value.as_bool() != Some(true) {
                continue;
            }
            let rendered = value
                .as_str()
                .map(String::from)
                .or_else(|| value.as_i64().map(|number| number.to_string()))
                .unwrap_or_else(|| "".into());
            lines.push(if rendered.is_empty() {
                format!(":{key}:")
            } else {
                format!(":{key}: {rendered}")
            });
        }
    }
    Ok(lines)
}

fn dedent_yaml(lines: &[&str]) -> String {
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| line.get(indent..).unwrap_or("").to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
fn expand_yaml_toctree_directives(source: &str, srcdir: &Path) -> Result<String, BuildError> {
    expand_yaml_toctree_directives_with_options(source, srcdir, true)
}

fn expand_yaml_toctree_directives_with_options(
    source: &str,
    srcdir: &Path,
    file_insertion_enabled: bool,
) -> Result<String, BuildError> {
    let lines: Vec<&str> = source.lines().collect();
    let mut output = String::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let Some(argument) = [".. toctreeyml::", ".. toctreeyaml::"]
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix))
        else {
            output.push_str(line);
            output.push('\n');
            index += 1;
            continue;
        };

        let body_start = index + 1;
        let mut body_end = body_start;
        while body_end < lines.len() {
            let body_line = lines[body_end];
            let body_indent = body_line.len() - body_line.trim_start().len();
            if !body_line.trim().is_empty() && body_indent <= indent {
                break;
            }
            body_end += 1;
        }
        let body = dedent_yaml(&lines[body_start..body_end]);
        let argument = argument.trim();
        let needs_external_file = !argument.is_empty() || body.trim().is_empty();
        if needs_external_file && !file_insertion_enabled {
            let prefix = &line[..indent];
            output.push_str(prefix);
            output.push_str(".. warning:: \"toctreeyml\" file insertion disabled.\n");
            index = body_end;
            continue;
        }
        let toc_source = if !argument.is_empty() {
            let path = srcdir.join(argument);
            std::fs::read_to_string(&path).map_err(|e| {
                BuildError::Other(format!(
                    "failed to read YAML toctree {}: {e}",
                    path.display()
                ))
            })?
        } else if !body.trim().is_empty() {
            body
        } else {
            let path = srcdir.join("_toc.yml");
            std::fs::read_to_string(&path).map_err(|e| {
                BuildError::Other(format!(
                    "failed to read YAML toctree {}: {e}",
                    path.display()
                ))
            })?
        };
        let entries = yaml_toc_entries(&toc_source)?;
        let prefix = &line[..indent];
        output.push_str(prefix);
        output.push_str(".. toctree::\n");
        for option in yaml_option_lines(&toc_source)? {
            output.push_str(prefix);
            output.push_str("   ");
            output.push_str(&option);
            output.push('\n');
        }
        output.push('\n');
        for entry in entries {
            output.push_str(prefix);
            output.push_str("   ");
            if let Some(title) = entry.title {
                output.push_str(&title);
                output.push_str(" <");
                output.push_str(&entry.target);
                output.push_str(">\n");
            } else {
                output.push_str(&entry.target);
                output.push('\n');
            }
        }
        index = body_end;
    }
    Ok(output)
}

/// Resolve a `.. toctree::` entry written relative to the directory
/// containing `base` into a full, project-root-relative docname.
///
/// Mirrors `sphinx.util.docname_join(base, other)`
/// (`posixpath.normpath(posixpath.join('#' + base, '..', other))[1:]`):
/// entries are relative to `base`'s *parent directory*, not the project
/// root, so `docname_join("tutorial/index", "getting-started")` is
/// `"tutorial/getting-started"` while `docname_join("index",
/// "usage/installation")` stays `"usage/installation"`. `..`/`.` segments
/// in `other` are normalized against `base`'s directory the same way.
pub(crate) fn docname_join(base: &str, other: &str) -> String {
    let mut segments: Vec<&str> = match base.rfind('/') {
        Some(idx) => base[..idx].split('/').collect(),
        None => Vec::new(),
    };
    for seg in other.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            seg => segments.push(seg),
        }
    }
    segments.join("/")
}

/// Recursive parent->child walk collecting every node reachable from
/// `id` (`id` itself first, then its subtree, pre-order) — the same
/// order [`BuildEnvironment::resolve_xref_nodes`]'s `0..nodes_len()`
/// forward pass visits, for a tree freshly parsed and never mutated.
/// Kept as a standalone helper (rather than folded back into
/// `resolve_xref_nodes`, which uses the cheaper `0..nodes_len()` range
/// directly — see that method's own doc comment for why) documenting
/// and test-verifying the difference between the two: unlike a raw
/// `0..nodes_len()` range, this only returns nodes still attached to the
/// tree, skipping detached/orphaned arena slots (e.g. old `Text`
/// children a prior `resolve_xref_nodes` pass left behind via
/// `Doctree::detach`). Test-only (see `tests::collect_ids_*` below) —
/// `#[cfg(test)]` rather than `#[allow(dead_code)]` since it has no
/// production caller.
#[cfg(test)]
fn collect_ids(tree: &Doctree, id: NodeId, out: &mut Vec<NodeId>) {
    out.push(id);
    for &child in &tree.node(id).children {
        collect_ids(tree, child, out);
    }
}

/// Directive names whose body is *not* recursively parsed as
/// reStructuredText by real docutils — source code / math text is taken
/// verbatim, so a nested-looking `.. toctree::`/`.. include::` shown
/// *inside* one of these (e.g. an example snippet in a
/// `.. code-block:: rst`) is just text, not a real directive.
const OPAQUE_LITERAL_DIRECTIVES: &[&str] =
    &["code-block", "code", "sourcecode", "math", "literalinclude"];

/// Blanks out (line-count-preserving, so this remains safe to run before
/// any line-indexed scan) every code-block/literal-block body in
/// `source`, so [`scan_toctree_entries`]/[`scan_include_entries`] never
/// mistake an *illustrative* directive shown inside one for a real one.
/// Handles both explicit opaque directives (`.. code-block:: rst`, ...)
/// and the plain `::` paragraph-literal-block marker docutils recognizes.
fn strip_opaque_literal_blocks(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut out: Vec<&str> = vec![""; lines.len()];
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();

        let is_tex_opaque_env = ["\\begin{verbatim}", "\\begin{lstlisting}"]
            .iter()
            .find(|&&prefix| trimmed.starts_with(prefix))
            .map(|&prefix| {
                if prefix.contains("verbatim") {
                    "\\end{verbatim}"
                } else {
                    "\\end{lstlisting}"
                }
            });
        if let Some(end_marker) = is_tex_opaque_env {
            out[i] = line;
            i += 1;
            while i < lines.len() {
                let cur_trimmed = lines[i].trim();
                if cur_trimmed == end_marker || cur_trimmed.ends_with(end_marker) {
                    out[i] = lines[i];
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }

        let is_opaque_directive = trimmed.strip_prefix("..").is_some_and(|rest| {
            let rest = rest.trim_start();
            OPAQUE_LITERAL_DIRECTIVES.iter().any(|name| {
                rest.strip_prefix(name)
                    .is_some_and(|r| r.trim_start().starts_with("::"))
            })
        });
        // A paragraph ending in `::` (and not itself a directive line)
        // also introduces a literal block for its following indented
        // lines — the standard rst "expanded marker" literal-block form.
        let is_literal_marker = !trimmed.starts_with("..") && trimmed.ends_with("::");

        if is_opaque_directive || is_literal_marker {
            out[i] = line;
            i += 1;
            while i < lines.len() && lines[i].trim().is_empty() {
                i += 1;
            }
            while i < lines.len() {
                let body_line = lines[i];
                if body_line.trim().is_empty() {
                    i += 1;
                    continue;
                }
                let body_indent = body_line.len() - body_line.trim_start().len();
                if body_indent <= indent {
                    break;
                }
                i += 1;
            }
            continue;
        }

        out[i] = line;
        i += 1;
    }
    out.join("\n")
}

/// Very small text-level scan for `.. toctree::` directive bodies,
/// extracting the listed docnames.
///
/// `docutilsrs`'s parser does not yet produce a structural toctree node
/// (planned alongside the domain work in **H3a**), so the read phase
/// recovers entries directly from source text: after a `.. toctree::`
/// line, every non-blank line indented further than the directive is
/// treated as an entry, except option lines (`:maxdepth:`, `:glob:`,
/// etc.) which start with `:`. Explicit `Title <docname>` entries retain
/// only the target, matching the native toctree resolver's data model.
fn scan_toctree_entries(source: &str) -> Vec<String> {
    scan_toctree_entries_with_titles(source)
        .into_iter()
        .map(|(entry, _)| entry)
        .collect()
}

fn scan_toctree_entries_with_titles(source: &str) -> Vec<(String, Option<String>)> {
    scan_toctree_entries_with_titles_mode(source, true)
}

fn scan_toctree_entries_preserving_suffixes(source: &str) -> Vec<String> {
    scan_toctree_entries_with_titles_mode(source, false)
        .into_iter()
        .map(|(entry, _)| entry)
        .collect()
}

fn scan_toctree_entries_with_titles_mode(
    source: &str,
    strip_source_suffixes: bool,
) -> Vec<(String, Option<String>)> {
    scan_toctree_entries_with_visibility(source, strip_source_suffixes, false)
}

fn scan_hidden_toctree_entries_with_titles_mode(
    source: &str,
    strip_source_suffixes: bool,
) -> Vec<(String, Option<String>)> {
    scan_toctree_entries_with_visibility(source, strip_source_suffixes, true)
}

pub(crate) fn scan_toctree_entries_with_visibility(
    source: &str,
    strip_source_suffixes: bool,
    hidden_only: bool,
) -> Vec<(String, Option<String>)> {
    let mut entries = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if let Some(rest) = trimmed.strip_prefix("..") {
            let rest = rest.trim_start();
            if rest.starts_with("toctree::") {
                let indent = lines[i].len() - trimmed.len();
                let mut directive_entries = Vec::new();
                let mut hidden = false;
                i += 1;
                while i < lines.len() {
                    let line = lines[i];
                    if line.trim().is_empty() {
                        i += 1;
                        continue;
                    }
                    let line_indent = line.len() - line.trim_start().len();
                    if line_indent <= indent {
                        break;
                    }
                    let body = line.trim();
                    if body == ":hidden:" {
                        hidden = true;
                    } else if !body.starts_with(':') {
                        let (target, title) = body
                            .strip_suffix('>')
                            .and_then(|body| {
                                body.rsplit_once(" <")
                                    .map(|(title, target)| (target, Some(title.to_string())))
                            })
                            .unwrap_or((body, None));
                        let target = if strip_source_suffixes {
                            KNOWN_TOCTREE_SOURCE_SUFFIXES
                                .iter()
                                .find_map(|suffix| target.strip_suffix(suffix))
                                .unwrap_or(target)
                        } else {
                            target
                        };
                        directive_entries.push((target.to_string(), title));
                    }
                    i += 1;
                }
                if hidden == hidden_only {
                    entries.extend(directive_entries);
                }
                continue;
            }
        } else if let Some(fence_len) = trimmed
            .bytes()
            .take_while(|&b| b == b'`')
            .count()
            .checked_sub(3)
            .map(|extra| extra + 3)
        {
            let after_fence = trimmed[fence_len..].trim_start();
            if after_fence.starts_with("{toctree}") {
                let mut directive_entries = Vec::new();
                let mut hidden = false;
                i += 1;
                while i < lines.len() {
                    let line = lines[i];
                    let body = line.trim();
                    if body.len() >= fence_len && body.bytes().all(|b| b == b'`') {
                        i += 1;
                        break;
                    }
                    if body.is_empty() {
                        i += 1;
                        continue;
                    }
                    if body == ":hidden:" {
                        hidden = true;
                    } else if !body.starts_with(':') {
                        let (target, title) = body
                            .strip_suffix('>')
                            .and_then(|b| {
                                b.rsplit_once(" <")
                                    .map(|(title, target)| (target, Some(title.to_string())))
                            })
                            .unwrap_or((body, None));
                        let target = if strip_source_suffixes {
                            KNOWN_TOCTREE_SOURCE_SUFFIXES
                                .iter()
                                .find_map(|suffix| target.strip_suffix(suffix))
                                .unwrap_or(target)
                        } else {
                            target
                        };
                        directive_entries.push((target.to_string(), title));
                    }
                    i += 1;
                }
                if hidden == hidden_only {
                    entries.extend(directive_entries);
                }
                continue;
            }
        } else if let Some(after_begin) = trimmed.strip_prefix("\\begin{toctree}") {
            let mut directive_entries = Vec::new();
            let mut hidden = false;
            let mut rest = after_begin.trim_start();
            if let Some(after_open) = rest.strip_prefix('[')
                && let Some(close) = after_open.find(']')
            {
                let opts = &after_open[..close];
                for part in opts.split(',').map(str::trim) {
                    if part == "hidden"
                        || part
                            .split_once('=')
                            .is_some_and(|(k, v)| k.trim() == "hidden" && v.trim() == "true")
                    {
                        hidden = true;
                    }
                }
                rest = after_open[close + 1..].trim_start();
            }
            let same_line_end = rest.contains("\\end{toctree}");
            if !same_line_end {
                i += 1;
                while i < lines.len() {
                    let line = lines[i];
                    let body_trimmed = line.trim();
                    if body_trimmed.starts_with("\\end{toctree}") {
                        i += 1;
                        break;
                    }
                    if body_trimmed.is_empty() || body_trimmed.starts_with('%') {
                        i += 1;
                        continue;
                    }
                    let body = body_trimmed
                        .split_once('%')
                        .map_or(body_trimmed, |(before, _)| before.trim());
                    if body == ":hidden:" {
                        hidden = true;
                    } else if !body.is_empty() && !body.starts_with(':') {
                        let (target, title) = body
                            .strip_suffix('>')
                            .and_then(|b| {
                                b.rsplit_once(" <")
                                    .map(|(title, target)| (target, Some(title.to_string())))
                            })
                            .unwrap_or((body, None));
                        let target = if strip_source_suffixes {
                            KNOWN_TOCTREE_SOURCE_SUFFIXES
                                .iter()
                                .find_map(|suffix| target.strip_suffix(suffix))
                                .unwrap_or(target)
                        } else {
                            target
                        };
                        directive_entries.push((target.to_string(), title));
                    }
                    i += 1;
                }
            } else {
                i += 1;
            }
            if hidden == hidden_only {
                entries.extend(directive_entries);
            }
            continue;
        }
        i += 1;
    }
    entries
}

/// Text-level scan for `.. include:: <path>` directives, used to record
/// extra read-phase dependencies (`env.dependencies`).
fn scan_include_entries(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|l| {
            l.trim_start()
                .strip_prefix(".. include::")
                .map(|rest| rest.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
fn expand_rst_includes(source: &str, base_dir: &Path, encoding: &str) -> String {
    expand_rst_includes_with_dependencies(source, base_dir, encoding).0
}

fn expand_rst_includes_with_dependencies(
    source: &str,
    base_dir: &Path,
    encoding: &str,
) -> (String, Vec<PathBuf>) {
    fn expand(
        source: &str,
        base_dir: &Path,
        encoding: &str,
        depth: usize,
        deps: &mut Vec<PathBuf>,
    ) -> String {
        if depth >= 16 {
            return source.to_string();
        }
        let mut out = Vec::new();
        let mut lines = source.lines().peekable();
        let mut literal_block_indent: Option<usize> = None;
        while let Some(line) = lines.next() {
            let trimmed = line.trim_start();
            let indent = line.len() - trimmed.len();
            if let Some(base_indent) = literal_block_indent {
                if trimmed.is_empty() || indent > base_indent {
                    out.push(line.to_string());
                    continue;
                }
                literal_block_indent = None;
            }
            if [
                ".. code-block::",
                ".. code::",
                ".. sourcecode::",
                ".. raw::",
            ]
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
            {
                literal_block_indent = Some(indent);
                out.push(line.to_string());
                continue;
            }
            let Some(path) = trimmed.strip_prefix(".. include::").map(str::trim) else {
                out.push(line.to_string());
                continue;
            };
            if path.is_empty() || (path.starts_with('<') && path.ends_with('>')) {
                out.push(line.to_string());
                continue;
            }
            let include_path = base_dir.join(path);
            if !deps.contains(&include_path) {
                deps.push(include_path.clone());
            }
            let Ok(included) = read_source_file(&include_path, encoding) else {
                out.push(line.to_string());
                continue;
            };
            let indent_str = &line[..indent];
            let expanded = expand(
                &included,
                include_path.parent().unwrap_or(base_dir),
                encoding,
                depth + 1,
                deps,
            );
            for included_line in expanded.lines() {
                if included_line.is_empty() {
                    out.push(String::new());
                } else {
                    out.push(format!("{indent_str}{included_line}"));
                }
            }
            if expanded.is_empty() && lines.peek().is_none() {
                out.push(String::new());
            }
        }
        out.join("\n")
    }

    let mut deps = Vec::new();
    let expanded = expand(source, base_dir, encoding, 0, &mut deps);
    (expanded, deps)
}

fn source_indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn normalize_confval_id(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_dash = true;
    for character in name.to_ascii_lowercase().chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            out.push(character);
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

fn qualify_rst_directive_options(source: &str) -> Option<String> {
    let scan_source = strip_opaque_literal_blocks(source);
    let scan_lines: Vec<_> = scan_source.lines().collect();
    let source_lines: Vec<_> = source.lines().collect();
    let mut output = Vec::with_capacity(source_lines.len());
    let mut owner: Option<(usize, String)> = None;
    let mut changed = false;

    for (line, scan_line) in source_lines.iter().zip(scan_lines) {
        let trimmed = scan_line.trim_start();
        let indent = source_indentation(scan_line);
        if !trimmed.is_empty() && owner.as_ref().is_some_and(|(base, _)| indent <= *base) {
            owner = None;
        }

        if let Some(signature) = trimmed.strip_prefix(".. rst:directive::") {
            let signature = signature.trim();
            let signature = signature.strip_prefix("..").unwrap_or(signature).trim();
            let directive = signature
                .split_once("::")
                .map(|(name, _)| name.trim())
                .unwrap_or(signature);
            if !directive.is_empty() {
                owner = Some((indent, directive.to_string()));
            }
            output.push((*line).to_string());
            continue;
        }

        if let (Some((_, owner)), Some(option)) = (
            owner.as_ref(),
            trimmed.strip_prefix(".. rst:directive:option::"),
        ) {
            let prefix = &line[..line.len() - scan_line.trim_start().len()];
            output.push(format!(
                "{prefix}.. rst:directive:option:: @{}@{}",
                owner,
                option.trim()
            ));
            changed = true;
        } else {
            output.push((*line).to_string());
        }
    }

    changed.then(|| {
        let mut rewritten = output.join("\n");
        if source.ends_with('\n') {
            rewritten.push('\n');
        }
        rewritten
    })
}

fn qualify_primary_domain_directives(source: &str, primary_domain: &str) -> Option<String> {
    const PYTHON_DIRECTIVES: &[&str] = &[
        "attribute",
        "class",
        "classmethod",
        "decorator",
        "decoratormethod",
        "exception",
        "function",
        "method",
        "property",
        "staticmethod",
        "type",
    ];

    if primary_domain != "py" {
        return None;
    }

    let scan_lines = strip_opaque_literal_blocks(source);
    let scan_lines = scan_lines.lines().collect::<Vec<_>>();
    let source_lines = source.lines().collect::<Vec<_>>();
    let mut output = Vec::with_capacity(source_lines.len());
    let mut changed = false;
    let mut alias_indent = None;
    let mut default_domain = primary_domain.to_ascii_lowercase();

    for (line, scan_line) in source_lines.iter().zip(scan_lines) {
        let trimmed = scan_line.trim_start();
        let indent = scan_line.len() - trimmed.len();
        if let Some(min_indent) = alias_indent {
            if trimmed.is_empty() {
                alias_indent = None;
                output.push((*line).to_string());
                continue;
            }
            if indent >= min_indent {
                output.push(format!("   {line}"));
                changed = true;
                continue;
            }
            alias_indent = None;
        }
        if let Some(domain) = trimmed.strip_prefix(".. default-domain::") {
            default_domain = domain.trim().to_ascii_lowercase();
            output.push((*line).to_string());
            continue;
        }
        if default_domain != "py" {
            output.push((*line).to_string());
            continue;
        }
        if let Some(args) = trimmed.strip_prefix(".. data::") {
            let prefix = &line[..line.len() - trimmed.len()];
            output.push(format!("{prefix}.. py:data::{args}"));
            alias_indent = Some(indent + ".. data:: ".len());
            changed = true;
        } else if let Some((directive, args)) = trimmed
            .strip_prefix(".. ")
            .and_then(|directive| directive.split_once("::"))
            .filter(|(directive, _)| PYTHON_DIRECTIVES.contains(directive))
        {
            let prefix = &line[..line.len() - trimmed.len()];
            output.push(format!("{prefix}.. py:{directive}::{args}"));
            changed = true;
        } else {
            output.push((*line).to_string());
        }
    }

    changed.then(|| {
        let mut rewritten = output.join("\n");
        if source.ends_with('\n') {
            rewritten.push('\n');
        }
        rewritten
    })
}

fn qualify_cpp_default_domain(source: &str) -> Option<String> {
    const CPP_DIRECTIVES: &[&str] = &[
        "alias",
        "class",
        "concept",
        "enum",
        "enum-class",
        "enum-struct",
        "enumerator",
        "function",
        "member",
        "namespace",
        "namespace-pop",
        "namespace-push",
        "struct",
        "type",
        "union",
        "var",
    ];
    const CPP_ROLES: &[&str] = &[
        "any",
        "class",
        "concept",
        "enum",
        "enumerator",
        "expr",
        "func",
        "function",
        "member",
        "struct",
        "templateparam",
        "texpr",
        "type",
        "union",
        "var",
    ];

    let scan_lines = strip_opaque_literal_blocks(source);
    let scan_lines = scan_lines.lines().collect::<Vec<_>>();
    if cpp_default_domain_has_multiline_signatures(&scan_lines, CPP_DIRECTIVES) {
        return None;
    }
    let source_lines = source.lines().collect::<Vec<_>>();
    let mut output = Vec::with_capacity(source_lines.len());
    let mut changed = false;
    let mut has_cpp_default_domain = false;
    let mut default_domain = None;

    for (line, scan_line) in source_lines.iter().zip(scan_lines) {
        let trimmed = scan_line.trim_start();
        let indent = scan_line.len() - trimmed.len();
        if let Some(argument) = trimmed.strip_prefix(".. default-domain::") {
            default_domain = Some(argument.trim().to_ascii_lowercase());
            has_cpp_default_domain |= default_domain.as_deref() == Some("cpp");
            output.push(String::new());
            changed = true;
            continue;
        }

        let mut qualified_line = (*line).to_string();
        if default_domain.as_deref() == Some("cpp") {
            if let Some(directive) = trimmed
                .strip_prefix(".. ")
                .and_then(|directive| directive.split_once("::"))
                .map(|(name, _)| name)
                .filter(|name| CPP_DIRECTIVES.contains(name))
            {
                let prefix = &line[..indent];
                qualified_line = format!(
                    "{prefix}.. cpp:{directive}::{}",
                    trimmed
                        .strip_prefix(".. ")
                        .and_then(|value| value.split_once("::"))
                        .map_or("", |(_, args)| args)
                );
            }

            for role in CPP_ROLES {
                let unqualified = format!(":{role}:`");
                let qualified = format!(":cpp:{role}:`");
                let mut cursor = 0;
                while let Some(offset) = qualified_line[cursor..].find(&unqualified) {
                    let start = cursor + offset;
                    let preceding = qualified_line[..start].chars().next_back();
                    if preceding.is_some_and(|character| {
                        character == ':' || character == '_' || character.is_ascii_alphanumeric()
                    }) {
                        cursor = start + 1;
                        continue;
                    }
                    qualified_line.replace_range(start..start + unqualified.len(), &qualified);
                    cursor = start + qualified.len();
                }
            }
        }
        changed |= qualified_line != *line;
        output.push(qualified_line);
    }

    if has_cpp_default_domain {
        changed |= expand_cpp_default_role_shorthands(&mut output);
    }

    changed.then(|| {
        let mut rewritten = output.join("\n");
        if source.ends_with('\n') {
            rewritten.push('\n');
        }
        rewritten
    })
}

fn cpp_default_domain_has_multiline_signatures(lines: &[&str], cpp_directives: &[&str]) -> bool {
    let mut default_domain = "";
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if let Some(argument) = trimmed.strip_prefix(".. default-domain::") {
            default_domain = argument.trim();
            continue;
        }
        if default_domain != "cpp" {
            continue;
        }
        let indent = line.len() - trimmed.len();
        let Some((directive, arguments)) = trimmed
            .strip_prefix(".. ")
            .and_then(|value| value.split_once("::"))
        else {
            continue;
        };
        if !cpp_directives.contains(&directive) || arguments.trim_end().ends_with('\\') {
            continue;
        }
        let signature_indent = indent + ".. ".len() + directive.len() + ":: ".len();
        if lines.get(index + 1).is_some_and(|next| {
            let next_trimmed = next.trim_start();
            !next_trimmed.is_empty() && next.len() - next_trimmed.len() >= signature_indent
        }) {
            return true;
        }
    }
    false
}

fn expand_cpp_default_role_shorthands(lines: &mut [String]) -> bool {
    const CPP_OBJECT_DIRECTIVES: &[&str] = &[
        "alias",
        "class",
        "concept",
        "enum",
        "enum-class",
        "enum-struct",
        "enumerator",
        "function",
        "member",
        "struct",
        "type",
        "union",
        "var",
    ];
    const CPP_ROLES: &[&str] = &[
        "any",
        "class",
        "concept",
        "enum",
        "enumerator",
        "expr",
        "func",
        "function",
        "member",
        "struct",
        "templateparam",
        "texpr",
        "type",
        "union",
        "var",
    ];

    fn expand_paragraph(lines: &mut [String], paragraph: &mut Vec<usize>) -> bool {
        let target = paragraph.iter().find_map(|&index| {
            crate::domains::scan::scan_xref_roles(&lines[index])
                .into_iter()
                .find(|xref| xref.domain == "cpp")
                .map(|xref| xref.target)
        });
        let Some(target) = target else {
            paragraph.clear();
            return false;
        };

        let mut changed = false;
        for &index in paragraph.iter() {
            let line = &lines[index];
            let role = line.trim();
            if !CPP_ROLES.contains(&role) {
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            lines[index] = format!("{}:cpp:{role}:`{target}`", &line[..indent]);
            changed = true;
        }
        paragraph.clear();
        changed
    }

    let source = lines.join("\n");
    let scan_lines = strip_opaque_literal_blocks(&source);
    let scan_lines = scan_lines.lines().collect::<Vec<_>>();
    let mut object_indent = None;
    let mut paragraph = Vec::new();
    let mut changed = false;

    for (index, scan_line) in scan_lines.iter().enumerate() {
        let trimmed = scan_line.trim_start();
        let indent = scan_line.len() - trimmed.len();
        if trimmed.is_empty() {
            changed |= expand_paragraph(lines, &mut paragraph);
            continue;
        }

        if let Some(directive) = trimmed.strip_prefix(".. cpp:") {
            changed |= expand_paragraph(lines, &mut paragraph);
            let name = directive
                .split_once("::")
                .map_or(directive, |(name, _)| name);
            if CPP_OBJECT_DIRECTIVES.contains(&name) {
                object_indent = Some(indent);
            } else if object_indent.is_some_and(|outer_indent| indent <= outer_indent) {
                object_indent = None;
            }
            continue;
        }

        if object_indent.is_some_and(|outer_indent| indent > outer_indent) {
            paragraph.push(index);
        } else {
            changed |= expand_paragraph(lines, &mut paragraph);
            object_indent = None;
        }
    }
    changed |= expand_paragraph(lines, &mut paragraph);
    changed
}

#[cfg(test)]
fn expand_rst_literalincludes(source: &str, base_dir: &Path, encoding: &str) -> String {
    expand_rst_literalincludes_with_dependencies(source, base_dir, encoding).0
}

fn expand_rst_literalincludes_with_dependencies(
    source: &str,
    base_dir: &Path,
    encoding: &str,
) -> (String, Vec<PathBuf>) {
    let lines: Vec<&str> = source.lines().collect();
    let mut output = Vec::new();
    let mut deps = Vec::new();
    let mut index = 0;
    let mut literal_block_indent = None;

    while index < lines.len() {
        let line = lines[index];
        let indent = source_indentation(line);
        if let Some(base_indent) = literal_block_indent {
            if line.trim().is_empty() || indent > base_indent {
                output.push(line.to_string());
                index += 1;
                continue;
            }
            literal_block_indent = None;
        }

        let trimmed = line.trim_start();
        if [
            ".. code-block::",
            ".. code::",
            ".. sourcecode::",
            ".. raw::",
        ]
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
        {
            literal_block_indent = Some(indent);
            output.push(line.to_string());
            index += 1;
            continue;
        }

        let Some(argument) = trimmed.strip_prefix(".. literalinclude::") else {
            output.push(line.to_string());
            index += 1;
            continue;
        };
        let directive_indent = indent;
        let mut options = HashMap::new();
        index += 1;
        while index < lines.len() {
            if lines[index].trim().is_empty() {
                index += 1;
                continue;
            }
            let option_indent = source_indentation(lines[index]);
            if option_indent <= directive_indent {
                break;
            }
            let option = lines[index].trim();
            let Some(option) = option.strip_prefix(':') else {
                break;
            };
            let Some((key, value)) = option.split_once(':') else {
                break;
            };
            options.insert(key.trim().to_string(), value.trim().to_string());
            index += 1;
        }

        let path = Path::new(argument.trim());
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            base_dir.join(path)
        };
        if !deps.contains(&path) {
            deps.push(path.clone());
        }
        let Ok(contents) = read_source_file(&path, encoding) else {
            output.push(line.to_string());
            continue;
        };
        let contents = options
            .get("pyobject")
            .and_then(|object| extract_python_object(&contents, object))
            .unwrap_or(contents);
        let contents = options
            .get("lines")
            .map(|ranges| select_literalinclude_lines(&contents, ranges))
            .unwrap_or(contents);

        let language = options
            .get("language")
            .map(String::as_str)
            .unwrap_or("text");
        let prefix = " ".repeat(directive_indent);
        output.push(format!("{prefix}.. code-block:: {language}"));
        if let Some(caption) = options.get("caption") {
            output.push(format!("{prefix}   :caption: {caption}"));
        }
        if options.contains_key("linenos") {
            output.push(format!("{prefix}   :linenos:"));
        }
        output.push(String::new());
        output.extend(contents.lines().map(|line| format!("{prefix}   {line}")));
        output.push(String::new());
    }

    (output.join("\n"), deps)
}

fn select_literalinclude_lines(source: &str, ranges: &str) -> String {
    let lines: Vec<_> = source.lines().collect();
    let mut selected: Vec<&str> = Vec::new();
    for range in ranges
        .split(',')
        .map(str::trim)
        .filter(|range| !range.is_empty())
    {
        let (start, end) = if let Some((start, end)) = range.split_once('-') {
            let start = start.trim().parse::<usize>().unwrap_or(1);
            let end = end.trim().parse::<usize>().unwrap_or(lines.len());
            (start, end)
        } else if let Ok(line) = range.parse::<usize>() {
            (line, line)
        } else {
            continue;
        };
        if start == 0 || end < start {
            continue;
        }
        selected.extend(lines.iter().skip(start - 1).take(end - start + 1));
    }
    selected.join("\n")
}

fn extract_python_object(source: &str, object_name: &str) -> Option<String> {
    let name = object_name.rsplit('.').next()?.trim();
    let lines: Vec<&str> = source.lines().collect();
    let declaration = lines.iter().position(|line| {
        let trimmed = line.trim_start();
        ["class ", "def ", "async def "].iter().any(|prefix| {
            trimmed
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.split(['(', ':', ' ']).next() == Some(name))
        })
    })?;
    let indent = source_indentation(lines[declaration]);
    let mut start = declaration;
    while start > 0 && lines[start - 1].trim_start().starts_with('@') {
        start -= 1;
    }
    let end = lines
        .iter()
        .enumerate()
        .skip(declaration + 1)
        .find(|(_, line)| !line.trim().is_empty() && source_indentation(line) <= indent)
        .map(|(index, _)| index)
        .unwrap_or(lines.len());
    Some(lines[start..end].join("\n").trim_end().to_string())
}

fn apply_module_section_ids(tree: &mut Doctree, source: &str) {
    let noindex_modules = source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let trimmed = line.trim_start();
            let name = trimmed
                .strip_prefix(".. module::")
                .or_else(|| trimmed.strip_prefix(".. py:module::"))?
                .trim()
                .to_string();
            if name.is_empty() {
                return None;
            }
            let noindex = source
                .lines()
                .skip(index + 1)
                .take_while(|option| option.trim().is_empty() || option.starts_with(' '))
                .any(|option| matches!(option.trim(), ":no-index:" | ":noindex:"));
            noindex.then_some(name)
        })
        .collect::<HashSet<_>>();

    fn module_name(tree: &Doctree, id: NodeId) -> Option<String> {
        match &tree.node(id).kind {
            NodeKind::Target { ids, .. } => ids.strip_prefix("module-").map(str::to_string),
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes.split_whitespace().any(|class| class == "module") => sig_text
                .split_once(' ')
                .map(|(_, name)| name.trim().to_string())
                .filter(|name| !name.is_empty())
                .or_else(|| ids.strip_prefix("module-").map(str::to_string)),
            _ => None,
        }
    }

    fn find_module_in_section(tree: &Doctree, section: NodeId) -> Option<String> {
        fn find(tree: &Doctree, id: NodeId) -> Option<String> {
            if let Some(module) = module_name(tree, id) {
                return Some(module);
            }
            if matches!(tree.node(id).kind, NodeKind::Section { .. }) {
                return None;
            }
            tree.node(id)
                .children
                .iter()
                .find_map(|&child| find(tree, child))
        }

        tree.node(section)
            .children
            .iter()
            .find_map(|&child| find(tree, child))
    }

    fn module_at_section_start(tree: &Doctree, section: NodeId) -> Option<String> {
        let first_content = tree
            .node(section)
            .children
            .iter()
            .find(|&&child| {
                !matches!(
                    tree.node(child).kind,
                    NodeKind::Title | NodeKind::Target { .. } | NodeKind::Comment
                )
            })
            .copied();
        let module_node = (0..tree.nodes_len()).find_map(|id| {
            (tree.node(id).parent == Some(section))
                .then(|| module_name(tree, id).map(|name| (id, name)))
                .flatten()
        })?;
        first_content
            .is_none_or(|first_content| module_node.0 < first_content)
            .then_some(module_node.1)
    }

    fn assign_module_section(tree: &mut Doctree, section: NodeId, module: &str) {
        let old_id = match &tree.node(section).kind {
            NodeKind::Section { ids, .. } => ids.clone(),
            _ => String::new(),
        };
        let has_explicit_section_target = tree.node(section).children.iter().any(|&id| {
            matches!(
                &tree.node(id).kind,
                NodeKind::Target {
                    ids,
                    names,
                    refuri,
                    anonymous: false
                } if !names.is_empty()
                    && refuri.is_empty()
                    && (ids == &old_id
                        || crate::domains::normalize_id(&names.replace("\\ ", " ")) == old_id)
            )
        });
        if has_explicit_section_target {
            return;
        }
        let module_id = format!("module-{module}");
        if !old_id.is_empty() && old_id != module_id {
            let already_has_alias = tree.node(section).children.iter().any(|&id| {
                matches!(
                    &tree.node(id).kind,
                    NodeKind::Target { ids, .. } if ids == &old_id
                )
            });
            if !already_has_alias {
                let title_index = tree
                    .node(section)
                    .children
                    .iter()
                    .position(|&id| matches!(tree.node(id).kind, NodeKind::Title))
                    .map_or(0, |index| index + 1);
                let alias = tree.append(
                    section,
                    NodeKind::Target {
                        ids: old_id,
                        names: String::new(),
                        refuri: String::new(),
                        anonymous: false,
                    },
                );
                let children = &mut tree.node_mut(section).children;
                children.pop();
                children.insert(title_index, alias);
            }
        }
        if let NodeKind::Section { ids, .. } = &mut tree.node_mut(section).kind {
            *ids = module_id;
        }
    }

    fn visit(
        tree: &mut Doctree,
        parent: NodeId,
        active_module: Option<String>,
        noindex_modules: &HashSet<String>,
    ) {
        let is_document = matches!(tree.node(parent).kind, NodeKind::Document { .. });
        let children = tree.node(parent).children.clone();
        let mut active_module = active_module;
        for child in children {
            if matches!(tree.node(child).kind, NodeKind::Section { .. }) {
                let module = active_module.clone().or_else(|| {
                    if is_document {
                        find_module_in_section(tree, child)
                    } else {
                        module_at_section_start(tree, child)
                    }
                });
                if let Some(module) = module.filter(|name| !noindex_modules.contains(name)) {
                    assign_module_section(tree, child, &module);
                }
                visit(tree, child, None, noindex_modules);
                active_module = None;
            } else if let Some(module) = module_name(tree, child) {
                if !noindex_modules.contains(&module) {
                    active_module = Some(module);
                }
            } else {
                active_module = None;
            }
        }
    }

    visit(tree, tree.root(), None, &noindex_modules);
}

fn apply_python_object_ids(tree: &mut Doctree, source: &str) {
    let objects = crate::domains::scan::scan_domain_objects(
        source,
        "py",
        crate::domains::py_domain::MODULE_TYPES,
        crate::domains::py_domain::CLASS_CONTEXT_TYPES,
        crate::domains::py_domain::CONTAINER_TYPES,
        crate::domains::py_domain::PLAIN_TYPES,
        crate::domains::py_domain::py_signature_of,
    );
    let mut next_object = 0;

    for node_id in 0..tree.nodes_len() {
        let (classes, ids, signature) = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes.split_whitespace().any(|class| class == "py") => {
                (classes.clone(), ids.clone(), sig_text.clone())
            }
            _ => continue,
        };
        if ids.is_empty() {
            continue;
        }
        let object_type = classes.split_whitespace().last().unwrap_or_default();
        let signature_name = signature
            .strip_prefix("class ")
            .unwrap_or(&signature)
            .split(['(', '[', '='])
            .next()
            .unwrap_or(&signature)
            .trim()
            .rsplit('.')
            .next()
            .unwrap_or(&signature)
            .trim();
        let object_index = objects
            .iter()
            .enumerate()
            .skip(next_object)
            .find(|(_, object)| {
                object.objtype == object_type
                    && object.fullname.rsplit('.').next() == Some(signature_name)
            })
            .map(|(index, _)| index);
        let Some(object_index) = object_index else {
            continue;
        };
        let object = &objects[object_index];
        if let NodeKind::ObjectDescription { ids, .. } = &mut tree.node_mut(node_id).kind {
            *ids = object.fullname.clone();
        }
        next_object = object_index + 1;
    }

    for node_id in 0..tree.nodes_len() {
        let Some(parent_id) = tree.node(node_id).parent else {
            continue;
        };
        let (child_classes, child_ids) = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription { classes, ids, .. }
                if classes.split_whitespace().any(|class| class == "py") && !ids.is_empty() =>
            {
                (classes.clone(), ids.clone())
            }
            _ => continue,
        };
        let (parent_classes, parent_ids) = match &tree.node(parent_id).kind {
            NodeKind::ObjectDescription { classes, ids, .. } => (classes.clone(), ids.clone()),
            _ => continue,
        };
        if !parent_classes.split_whitespace().any(|class| class == "py")
            || !parent_classes
                .split_whitespace()
                .any(|class| class == "class")
            || !child_classes.split_whitespace().any(|class| class == "py")
            || child_ids.starts_with(&format!("{parent_ids}."))
        {
            continue;
        }
        let member = child_ids
            .rsplit('.')
            .next()
            .unwrap_or(&child_ids)
            .to_string();
        if let NodeKind::ObjectDescription { ids, .. } = &mut tree.node_mut(node_id).kind {
            *ids = format!("{parent_ids}.{member}");
        }
    }
}

fn apply_js_object_ids(tree: &mut Doctree, source: &str) {
    let objects = crate::domains::scan::scan_domain_objects(
        source,
        "js",
        crate::domains::js_domain::MODULE_TYPES,
        crate::domains::js_domain::CLASS_CONTEXT_TYPES,
        crate::domains::js_domain::CONTAINER_TYPES,
        crate::domains::js_domain::PLAIN_TYPES,
        crate::domains::js_domain::js_signature_of,
    );
    let mut next_object = 0;

    for node_id in 0..tree.nodes_len() {
        let (object_type, signature, has_id) = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes.split_whitespace().any(|class| class == "js") => (
                classes
                    .split_whitespace()
                    .last()
                    .unwrap_or_default()
                    .to_string(),
                sig_text.clone(),
                !ids.is_empty(),
            ),
            _ => continue,
        };
        if !has_id {
            continue;
        }

        let prefix = format!("js:{object_type} ");
        let signature = signature.strip_prefix(&prefix).unwrap_or(&signature);
        let (signature_name, _) =
            crate::domains::js_domain::js_signature_of(&object_type, signature);
        let local_name = signature_name.rsplit('.').next().unwrap_or(&signature_name);
        let Some((object_index, object)) =
            objects
                .iter()
                .enumerate()
                .skip(next_object)
                .find(|(_, object)| {
                    object.objtype == object_type
                        && object.fullname.rsplit('.').next() == Some(local_name)
                })
        else {
            continue;
        };
        let id = if object_type == "module" {
            crate::domains::js_domain::js_object_id(&format!("module-{}", object.fullname))
        } else {
            crate::domains::js_domain::js_object_id(&object.fullname)
        };
        if let NodeKind::ObjectDescription { ids, .. } = &mut tree.node_mut(node_id).kind {
            *ids = id;
        }
        next_object = object_index + 1;
    }
}

fn strip_signature_backslash_escapes(tree: &mut Doctree) {
    for node_id in 0..tree.nodes_len() {
        let NodeKind::ObjectDescription { sig_text, .. } = &mut tree.node_mut(node_id).kind else {
            continue;
        };
        let mut stripped = String::with_capacity(sig_text.len());
        let mut characters = sig_text.chars();
        while let Some(character) = characters.next() {
            if character == '\\' {
                if let Some(escaped) = characters.next() {
                    stripped.push(escaped);
                } else {
                    stripped.push(character);
                }
            } else {
                stripped.push(character);
            }
        }
        *sig_text = stripped;
    }
}

fn signature_expression_fallback_warnings(docname: &str, tree: &Doctree) -> Vec<String> {
    let mut warnings = Vec::new();
    for node_id in 0..tree.nodes_len() {
        let NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(node_id).kind
        else {
            continue;
        };
        if !classes
            .split_whitespace()
            .any(|class| matches!(class, "c" | "cpp"))
            || !has_unterminated_signature_literal(sig_text)
        {
            continue;
        }
        let line = tree.node(node_id).line.unwrap_or(1);
        warnings.push(format!(
            "{docname}:{line}: WARNING: Parsing of expression failed. Using fallback parser."
        ));
    }
    warnings
}

fn has_unterminated_signature_literal(signature: &str) -> bool {
    let Some((_, declaration)) = signature.split_once(' ') else {
        return false;
    };
    let Some((_, expression)) = declaration.split_once('=') else {
        return false;
    };
    let (mut quote, mut escaped) = (None, false);
    for character in expression.chars() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
        } else if matches!(character, '"' | '\'') {
            quote = Some(character);
        }
    }
    quote.is_some()
}

fn apply_signature_line_wrapping(
    tree: &mut Doctree,
    source: &str,
    config: &SphinxConfig,
) -> Result<(), BuildError> {
    for node_id in 0..tree.nodes_len() {
        let candidate = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes
                .split_whitespace()
                .any(|class| matches!(class, "c" | "cpp")) =>
            {
                let domain = if classes.split_whitespace().any(|class| class == "c") {
                    "c"
                } else {
                    "cpp"
                };
                Some((domain, sig_text.clone(), tree.node(node_id).line))
            }
            _ => None,
        };
        let Some((domain, signature, line)) = candidate else {
            continue;
        };
        let maximum = config
            .signature_line_length(domain)
            .map_err(BuildError::Other)?;
        let Some(maximum) = maximum else {
            continue;
        };
        if has_single_line_parameter_option(source, line, &signature) {
            continue;
        }
        let Some(wrapped) = wrap_domain_function_signature(&signature, maximum) else {
            continue;
        };
        if let NodeKind::ObjectDescription { sig_text, .. } = &mut tree.node_mut(node_id).kind {
            *sig_text = wrapped;
        }
    }
    Ok(())
}

fn has_single_line_parameter_option(source: &str, line: Option<u32>, signature: &str) -> bool {
    let lines = source.lines().collect::<Vec<_>>();
    let line_index = line
        .and_then(|line| line.checked_sub(1))
        .and_then(|line| usize::try_from(line).ok())
        .or_else(|| {
            let (directive, declaration) = signature.split_once(' ')?;
            let marker = format!(".. {directive}::");
            lines.iter().position(|line| {
                line.trim_start()
                    .strip_prefix(&marker)
                    .is_some_and(|candidate| candidate.trim() == declaration.trim())
            })
        });
    let Some(line_index) = line_index else {
        return false;
    };
    let Some(directive_line) = lines.get(line_index) else {
        return false;
    };
    let directive_indent = directive_line.len() - directive_line.trim_start().len();
    for line in lines.iter().skip(line_index + 1) {
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent <= directive_indent {
            break;
        }
        if line.trim() == ":single-line-parameter-list:" {
            return true;
        }
    }
    false
}

fn wrap_domain_function_signature(signature: &str, maximum: usize) -> Option<String> {
    let (directive, declaration) = signature.split_once(' ')?;
    if !matches!(directive, "c:function" | "cpp:function") || declaration.chars().count() <= maximum
    {
        return None;
    }
    let (open, close) = crate::domains::function_parameter_range(declaration)?;
    let parameters = crate::domains::split_parameters(&declaration[open + 1..close]);
    if parameters.is_empty() {
        return None;
    }
    let indent = "   ";
    let parameters = parameters
        .iter()
        .map(|parameter| parameter.trim())
        .collect::<Vec<_>>()
        .join(&format!(",\n{indent}"));
    Some(format!(
        "{directive} {}(\n{indent}{parameters}\n{}",
        &declaration[..open],
        &declaration[close..]
    ))
}

fn configured_c_attributes(
    config: &SphinxConfig,
) -> Result<ConfiguredCAttributes, BuildError> {
    Ok((
        configured_c_attribute_names(config, "c_id_attributes")?,
        configured_c_attribute_names(config, "c_paren_attributes")?,
        configured_c_attribute_names(config, "c_extra_keywords")?,
    ))
}

fn configured_c_attribute_names(
    config: &SphinxConfig,
    option: &str,
) -> Result<Vec<String>, BuildError> {
    let value = config
        .get(option)
        .ok_or_else(|| BuildError::Other(format!("missing built-in C config option {option}")))?;
    let Some(values) = value.as_list() else {
        return Err(BuildError::Other(format!(
            "C config option {option} must be a list of identifiers"
        )));
    };
    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let Some(name) = value.as_str() else {
                return Err(BuildError::Other(format!(
                    "C config option {option}[{index}] must be a string identifier"
                )));
            };
            let mut characters = name.chars();
            if !characters
                .next()
                .is_some_and(|character| character == '_' || character.is_ascii_alphabetic())
                || !characters
                    .all(|character| character == '_' || character.is_ascii_alphanumeric())
            {
                return Err(BuildError::Other(format!(
                    "C config option {option}[{index}] is not a C identifier: {name:?}"
                )));
            }
            Ok(name.to_string())
        })
        .collect()
}

fn apply_c_family_object_ids(
    tree: &mut Doctree,
    source: &str,
    c_id_attributes: &[String],
    c_paren_attributes: &[String],
    c_extra_keywords: &[String],
) {
    normalize_cpp_signature_continuations(tree);
    normalize_cpp_placeholder_signatures(tree);
    normalize_cpp_class_specifiers(tree);
    normalize_cpp_member_storage_specifiers(tree);
    let c_namespaces = c_namespace_contexts(tree);
    let cpp_namespaces = cpp_namespace_contexts(tree);
    let cpp_parents = cpp_parent_contexts(tree, source);
    for node_id in 0..tree.nodes_len() {
        let (domain, object_type, signature, has_id) = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } => {
                let domain = if classes.split_whitespace().any(|class| class == "cpp") {
                    "cpp"
                } else if classes.split_whitespace().any(|class| class == "c") {
                    "c"
                } else {
                    continue;
                };
                (
                    domain,
                    classes
                        .split_whitespace()
                        .last()
                        .unwrap_or_default()
                        .to_string(),
                    sig_text.clone(),
                    !ids.is_empty(),
                )
            }
            _ => continue,
        };
        let c_scope = if domain == "c" {
            let mut scopes = c_namespaces.get(&node_id).cloned().unwrap_or_default();
            c_extend_scope(&mut scopes, &c_parent_scope(tree, node_id));
            (!scopes.is_empty()).then(|| scopes.join("."))
        } else {
            None
        };
        if domain == "c"
            && matches!(
                object_type.as_str(),
                "namespace" | "namespace-push" | "namespace-pop"
            )
        {
            if let NodeKind::ObjectDescription { ids, .. } = &mut tree.node_mut(node_id).kind {
                ids.clear();
            }
            continue;
        }
        if domain == "cpp"
            && matches!(
                object_type.as_str(),
                "namespace" | "namespace-push" | "namespace-pop"
            )
        {
            if object_type == "namespace-pop"
                && let NodeKind::ObjectDescription { ids, .. } = &mut tree.node_mut(node_id).kind
            {
                ids.clear();
            }
            continue;
        }
        if !has_id {
            continue;
        }

        let Some((_, declaration)) = signature.split_once(' ') else {
            continue;
        };
        let declaration = declaration.trim();
        let is_function =
            object_type == "function" || (object_type == "alias" && declaration.contains('('));
        let cpp_scope = if domain == "cpp" {
            let mut scopes = cpp_namespaces.get(&node_id).cloned().unwrap_or_default();
            cpp_extend_scope(&mut scopes, &cpp_parent_scope(tree, node_id));
            if let Some(parent_scope) = cpp_parents.get(&node_id) {
                cpp_extend_scope(&mut scopes, parent_scope);
            }
            (!scopes.is_empty()).then(|| scopes.join("::"))
        } else {
            None
        };
        if domain == "c" {
            let canonical_id = c_domain_id(
                declaration,
                &object_type,
                is_function,
                c_scope.as_deref(),
                c_id_attributes,
                c_paren_attributes,
                c_extra_keywords,
            );
            if let NodeKind::ObjectDescription { ids, .. } = &mut tree.node_mut(node_id).kind {
                match canonical_id {
                    Ok(Some(canonical_id)) => *ids = canonical_id,
                    Ok(None) => {}
                    Err(_) => ids.clear(),
                }
            }
        } else {
            let canonical_id = cpp_domain_id(declaration, is_function, cpp_scope.as_deref());
            if let Some(canonical_id) = canonical_id
                && let NodeKind::ObjectDescription { ids, .. } = &mut tree.node_mut(node_id).kind
            {
                *ids = canonical_id;
            }
        }
    }
}

fn normalize_cpp_signature_continuations(tree: &mut Doctree) {
    fn text_content(tree: &Doctree, root: NodeId) -> String {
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

    for node_id in 0..tree.nodes_len() {
        let (signature, continuation) = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes.split_whitespace().any(|class| class == "cpp")
                && sig_text.trim_end().ends_with('\\') =>
            {
                let Some(&continuation_id) = tree
                    .node(node_id)
                    .children
                    .iter()
                    .find(|&&child_id| matches!(tree.node(child_id).kind, NodeKind::Paragraph))
                else {
                    continue;
                };
                let continuation = text_content(tree, continuation_id);
                let continuation = continuation.trim();
                if continuation.is_empty() {
                    continue;
                }
                let signature = sig_text.trim_end();
                let Some(signature) = signature.strip_suffix('\\') else {
                    continue;
                };
                (
                    format!("{} {continuation}", signature.trim_end()),
                    continuation_id,
                )
            }
            _ => continue,
        };
        if let NodeKind::ObjectDescription { sig_text, .. } = &mut tree.node_mut(node_id).kind {
            *sig_text = signature;
        }
        tree.detach(continuation);
    }
}

fn normalize_cpp_decltype_auto(text: &str) -> String {
    fn skip_whitespace(text: &str, mut cursor: usize) -> usize {
        while cursor < text.len() {
            let character = text[cursor..].chars().next().expect("cursor is in bounds");
            if !character.is_whitespace() {
                break;
            }
            cursor += character.len_utf8();
        }
        cursor
    }

    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find("decltype") {
        let start = cursor + offset;
        output.push_str(&text[cursor..start]);
        let after_word = start + "decltype".len();
        let open = skip_whitespace(text, after_word);
        if text[open..].starts_with('(') {
            let auto_start = skip_whitespace(text, open + 1);
            if text[auto_start..].starts_with("auto") {
                let after_auto = auto_start + "auto".len();
                let close = skip_whitespace(text, after_auto);
                if text[close..].starts_with(')') {
                    output.push_str("decltype(auto)");
                    cursor = close + 1;
                    continue;
                }
            }
        }
        output.push_str("decltype");
        cursor = after_word;
    }
    output.push_str(&text[cursor..]);
    output
}

fn normalize_cpp_placeholder_signatures(tree: &mut Doctree) {
    for node_id in 0..tree.nodes_len() {
        let normalized = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes.split_whitespace().any(|class| class == "cpp") => {
                normalize_cpp_decltype_auto(sig_text)
            }
            _ => continue,
        };
        if let NodeKind::ObjectDescription { sig_text, .. } = &mut tree.node_mut(node_id).kind
            && *sig_text != normalized
        {
            *sig_text = normalized;
        }
    }
}

fn normalize_cpp_class_specifiers(tree: &mut Doctree) {
    for node_id in 0..tree.nodes_len() {
        let normalized = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes.split_whitespace().any(|class| class == "cpp")
                && matches!(classes.split_whitespace().last(), Some("class" | "struct")) =>
            {
                let Some((directive, declaration)) = sig_text.split_once(' ') else {
                    continue;
                };
                let declaration = declaration
                    .replace("virtual public ", "public virtual ")
                    .replace("virtual protected ", "protected virtual ")
                    .replace("virtual private ", "private virtual ")
                    .replace(" final :", " :");
                let declaration = declaration.strip_suffix(" final").unwrap_or(&declaration);
                format!("{directive} {declaration}")
            }
            _ => continue,
        };
        if let NodeKind::ObjectDescription { sig_text, .. } = &mut tree.node_mut(node_id).kind
            && *sig_text != normalized
        {
            *sig_text = normalized;
        }
    }
}

fn normalize_cpp_member_storage_specifiers(tree: &mut Doctree) {
    for node_id in 0..tree.nodes_len() {
        let normalized = match &tree.node(node_id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes.split_whitespace().any(|class| class == "cpp")
                && classes.split_whitespace().last() == Some("member") =>
            {
                sig_text.replace("thread_local extern ", "extern thread_local ")
            }
            _ => continue,
        };
        if let NodeKind::ObjectDescription { sig_text, .. } = &mut tree.node_mut(node_id).kind
            && *sig_text != normalized
        {
            *sig_text = normalized;
        }
    }
}

fn cpp_namespace_contexts(tree: &Doctree) -> HashMap<NodeId, Vec<String>> {
    let mut contexts = HashMap::new();
    let mut namespace = Vec::new();
    let mut stack = Vec::new();

    for node_id in 0..tree.nodes_len() {
        let NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(node_id).kind
        else {
            contexts.insert(node_id, namespace.clone());
            continue;
        };
        if !classes.split_whitespace().any(|class| class == "cpp") {
            contexts.insert(node_id, namespace.clone());
            continue;
        }
        let object_type = classes.split_whitespace().last().unwrap_or_default();
        match object_type {
            "namespace-pop" => namespace = stack.pop().unwrap_or_default(),
            "namespace-push" | "namespace" => {
                let Some((_, declaration)) = sig_text.split_once(' ') else {
                    continue;
                };
                let Some(name) = cpp_declaration_name(object_type, declaration) else {
                    continue;
                };
                if object_type == "namespace-push" {
                    stack.push(namespace.clone());
                    cpp_extend_scope(&mut namespace, &cpp_split_scope(&name));
                } else {
                    namespace = cpp_split_scope(&name);
                }
            }
            _ => {}
        }
        contexts.insert(node_id, namespace.clone());
    }

    contexts
}

fn cpp_parent_scope(tree: &Doctree, node_id: NodeId) -> Vec<String> {
    let mut scope = Vec::new();
    let mut parent = tree.node(node_id).parent;
    while let Some(parent_id) = parent {
        if let NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(parent_id).kind
            && classes.split_whitespace().any(|class| class == "cpp")
        {
            let object_type = classes.split_whitespace().last().unwrap_or_default();
            if matches!(
                object_type,
                "class" | "struct" | "union" | "enum" | "enum-class" | "enum-struct" | "concept"
            ) && let Some((_, declaration)) = sig_text.split_once(' ')
                && let Some(name) = cpp_declaration_name(object_type, declaration)
            {
                scope.push(name);
            }
        }
        parent = tree.node(parent_id).parent;
    }
    scope.reverse();
    scope
}

fn cpp_parent_contexts(tree: &Doctree, source: &str) -> HashMap<NodeId, Vec<String>> {
    let lines = source.lines().collect::<Vec<_>>();
    let mut objects = (0..tree.nodes_len())
        .filter_map(|node_id| {
            let NodeKind::ObjectDescription { classes, .. } = &tree.node(node_id).kind else {
                return None;
            };
            classes
                .split_whitespace()
                .any(|class| class == "cpp")
                .then_some((tree.node(node_id).line?, node_id))
        })
        .collect::<Vec<_>>();
    objects.sort_by_key(|(line, _)| *line);

    let mut contexts = HashMap::new();
    let mut scopes: Vec<(usize, String)> = Vec::new();
    for (line, node_id) in objects {
        let Some(source_line) = line
            .checked_sub(1)
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| lines.get(index))
        else {
            continue;
        };
        let indentation = source_line
            .chars()
            .take_while(|character| matches!(character, ' ' | '\t'))
            .count();
        while scopes
            .last()
            .is_some_and(|(scope_indentation, _)| *scope_indentation >= indentation)
        {
            scopes.pop();
        }

        let NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(node_id).kind
        else {
            continue;
        };
        let object_type = classes.split_whitespace().last().unwrap_or_default();
        if matches!(
            object_type,
            "namespace" | "namespace-push" | "namespace-pop"
        ) {
            continue;
        }
        contexts.insert(
            node_id,
            scopes
                .iter()
                .map(|(_, name)| name.clone())
                .collect::<Vec<_>>(),
        );
        if matches!(
            object_type,
            "class" | "struct" | "union" | "enum" | "enum-class" | "enum-struct" | "concept"
        ) && let Some((_, declaration)) = sig_text.split_once(' ')
            && let Some(name) = cpp_declaration_name(object_type, declaration)
        {
            scopes.push((indentation, name));
        }
    }
    contexts
}

fn cpp_extend_scope(scope: &mut Vec<String>, addition: &[String]) {
    for part in addition {
        if part.is_empty() {
            continue;
        }
        if part.starts_with("::") {
            *scope = cpp_split_scope(part);
            continue;
        }
        let parts = cpp_split_scope(part);
        if parts.is_empty() {
            continue;
        }
        if parts.starts_with(scope) {
            *scope = parts;
        } else {
            scope.extend(parts);
        }
    }
}

fn cpp_split_scope(scope: &str) -> Vec<String> {
    scope
        .trim_start_matches("::")
        .split("::")
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn cpp_declaration_name(object_type: &str, declaration: &str) -> Option<String> {
    let (_, declaration) = cpp_template_prefix(declaration);
    let declaration = declaration
        .split_once(" : ")
        .map_or(declaration, |(name, _)| name)
        .split_once('(')
        .map_or_else(
            || {
                declaration
                    .split_once(" : ")
                    .map_or(declaration, |(name, _)| name)
            },
            |(name, _)| name,
        )
        .split_once('=')
        .map_or_else(
            || {
                declaration
                    .split_once(" : ")
                    .map_or(declaration, |(name, _)| name)
            },
            |(name, _)| name,
        )
        .trim();
    let name = declaration.split_whitespace().last()?.trim_end_matches(';');
    (!name.is_empty() && object_type != "namespace-pop").then(|| name.to_string())
}

fn c_namespace_contexts(tree: &Doctree) -> HashMap<NodeId, Vec<String>> {
    let mut contexts = HashMap::new();
    let mut namespace = Vec::new();
    let mut stack = Vec::new();

    for node_id in 0..tree.nodes_len() {
        let NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(node_id).kind
        else {
            continue;
        };
        if !classes.split_whitespace().any(|class| class == "c") {
            continue;
        }
        let object_type = classes.split_whitespace().last().unwrap_or_default();
        match object_type {
            "namespace-pop" => namespace = stack.pop().unwrap_or_default(),
            "namespace" | "namespace-push" => {
                let Some((_, argument)) = sig_text.split_once(' ') else {
                    continue;
                };
                let argument = argument.trim();
                if argument.is_empty() || matches!(argument, "NULL" | "0") {
                    namespace.clear();
                } else if object_type == "namespace-push" {
                    stack.push(namespace.clone());
                    c_extend_scope(&mut namespace, &c_split_scope(argument));
                } else {
                    namespace = c_split_scope(argument);
                }
            }
            _ => {
                contexts.insert(node_id, namespace.clone());
            }
        }
    }

    contexts
}

fn c_parent_scope(tree: &Doctree, node_id: NodeId) -> Vec<String> {
    let mut scope = Vec::new();
    let mut parent = tree.node(node_id).parent;
    while let Some(parent_id) = parent {
        if let NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(parent_id).kind
            && classes.split_whitespace().any(|class| class == "c")
        {
            let object_type = classes.split_whitespace().last().unwrap_or_default();
            if matches!(object_type, "struct" | "union" | "enum")
                && let Some((_, declaration)) = sig_text.split_once(' ')
                && let Some(name) = declaration
                    .split(['(', '='])
                    .next()
                    .and_then(|name| name.split_whitespace().last())
                    .map(|name| name.trim_start_matches(['*', '&']))
                    .filter(|name| !name.is_empty())
            {
                scope.push(name.to_string());
            }
        }
        parent = tree.node(parent_id).parent;
    }
    scope.reverse();
    scope
}

fn c_split_scope(scope: &str) -> Vec<String> {
    scope
        .trim_start_matches('.')
        .split('.')
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn c_extend_scope(scope: &mut Vec<String>, addition: &[String]) {
    if addition.is_empty() {
        return;
    }
    if addition.starts_with(scope) {
        *scope = addition.to_vec();
    } else {
        scope.extend(addition.iter().cloned());
    }
}

fn c_domain_id(
    declaration: &str,
    objtype: &str,
    is_function: bool,
    namespace: Option<&str>,
    id_attributes: &[String],
    paren_attributes: &[String],
    extra_keywords: &[String],
) -> Result<Option<String>, String> {
    let declaration = crate::domains::strip_cpp_attributes(declaration);
    let attributed_declaration = declaration.clone();
    let declaration = crate::domains::strip_c_user_attributes(
        &declaration,
        objtype,
        id_attributes,
        paren_attributes,
    )?;
    let Some(name) = crate::domains::c_declared_identifier(&declaration, objtype, is_function)
    else {
        return if declaration != attributed_declaration {
            Err("expected declarator identifier after user-defined attribute".into())
        } else {
            Ok(None)
        };
    };
    if extra_keywords.iter().any(|keyword| keyword == name) {
        return Err(format!("user-defined keyword {name}"));
    }
    if is_function {
        let Some((open, close)) = crate::domains::function_parameter_range(&declaration) else {
            return Err("expected function parameter list".into());
        };
        for parameter in crate::domains::split_parameters(&declaration[open + 1..close]) {
            if let Some(name) = crate::domains::c_parameter_identifier(parameter)
                && extra_keywords.iter().any(|keyword| keyword == name)
            {
                return Err(format!("user-defined keyword {name}"));
            }
        }
    }
    let name = name.trim_start_matches('.');
    if name.is_empty() {
        return Ok(None);
    }
    let name = namespace
        .filter(|namespace| name != *namespace && !name.starts_with(&format!("{namespace}.")))
        .map_or_else(
            || name.to_string(),
            |namespace| format!("{namespace}.{name}"),
        );
    Ok(Some(format!("c.{name}")))
}

fn cpp_split_leading_requires(prefix: &str) -> (Option<&str>, &str) {
    let prefix = prefix.trim();
    let Some(expression_and_type) = prefix.strip_prefix("requires ") else {
        return (None, prefix);
    };
    let Some(return_type_start) = cpp_return_type_start(expression_and_type) else {
        return (None, prefix);
    };
    let expression = expression_and_type[..return_type_start].trim();
    if expression.is_empty() {
        return (None, prefix);
    }
    (
        Some(expression),
        expression_and_type[return_type_start..].trim(),
    )
}

fn cpp_return_type_start(source: &str) -> Option<usize> {
    const RETURN_TYPE_STARTS: &[&str] = &[
        "auto", "bool", "char", "char8_t", "char16_t", "char32_t", "class", "const", "double",
        "enum", "float", "int", "long", "short", "signed", "std::", "struct", "typename", "union",
        "unsigned", "using", "void", "volatile", "wchar_t",
    ];
    let mut at_token_start = true;
    for (index, character) in source.char_indices() {
        if character.is_whitespace() {
            at_token_start = true;
            continue;
        }
        if at_token_start {
            let token = source[index..].split_whitespace().next()?;
            if RETURN_TYPE_STARTS.iter().any(|ty| token.starts_with(ty)) {
                return Some(index);
            }
            at_token_start = false;
        }
    }
    None
}

fn cpp_split_trailing_requires(suffix: &str) -> (&str, Option<&str>, Option<&str>) {
    let suffix = suffix.trim();
    let (before, constraint) = if let Some(constraint) = suffix.strip_prefix("requires ") {
        ("", Some(constraint.trim()))
    } else if let Some((before, constraint)) = suffix.split_once(" requires ") {
        (before.trim(), Some(constraint.trim()))
    } else {
        (suffix, None)
    };
    let trailing_return = before
        .strip_prefix("->")
        .map(str::trim)
        .filter(|return_type| !return_type.is_empty());
    let qualifiers = if trailing_return.is_some() {
        ""
    } else {
        before
    };
    (qualifiers, trailing_return, constraint)
}

fn cpp_split_constraint_operator<'a>(
    source: &'a str,
    symbol: &str,
    alternative: &str,
) -> Option<(&'a str, &'a str)> {
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut quote = None;
    let mut escaped = false;

    for (index, character) in source.char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            continue;
        }

        if angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
            let rest = &source[index..];
            if let Some(stripped) = rest.strip_prefix(symbol) {
                return Some((&source[..index], stripped));
            }
            let before_is_boundary = source[..index]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            if rest.starts_with(alternative) && before_is_boundary {
                let after = &rest[alternative.len()..];
                if after.chars().next().is_none_or(char::is_whitespace) {
                    return Some((&source[..index], after));
                }
            }
        }

        match character {
            '"' | '\'' => quote = Some(character),
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            _ => {}
        }
    }
    None
}

fn cpp_encode_constraint_expression(expression: &str) -> Option<String> {
    let expression = expression.trim();
    if let Some((left, right)) = cpp_split_constraint_operator(expression, "||", "or") {
        return Some(format!(
            "oo{}{}",
            cpp_encode_constraint_expression(left)?,
            cpp_encode_constraint_expression(right)?
        ));
    }
    if let Some((left, right)) = cpp_split_constraint_operator(expression, "&&", "and") {
        return Some(format!(
            "aa{}{}",
            cpp_encode_constraint_expression(left)?,
            cpp_encode_constraint_expression(right)?
        ));
    }
    if expression.starts_with('(')
        && expression
            .len()
            .checked_sub(1)
            .is_some_and(|last| cpp_matching_paren(expression, 0) == Some(last))
    {
        return cpp_encode_constraint_expression(&expression[1..expression.len() - 1]);
    }
    cpp_encode_name(expression)
}

fn cpp_domain_id(declaration: &str, is_function: bool, scope: Option<&str>) -> Option<String> {
    let (template_id, declaration) = cpp_template_prefix(declaration);
    let declaration = crate::domains::strip_cpp_attributes(declaration);
    let (name, parameters, qualifiers, leading_constraint, return_type, trailing_constraint) =
        if is_function {
            let open = declaration.find('(')?;
            let close = cpp_matching_paren(&declaration, open)?;
            let name = declaration[..open].split_whitespace().last()?;
            let name_start = declaration[..open].rfind(name)?;
            let (leading_constraint, return_type) =
                cpp_split_leading_requires(&declaration[..name_start]);
            let (qualifiers, trailing_return, trailing_constraint) =
                cpp_split_trailing_requires(&declaration[close + 1..]);
            (
                name,
                Some(&declaration[open + 1..close]),
                qualifiers,
                leading_constraint,
                trailing_return.or_else(|| (!return_type.is_empty()).then_some(return_type)),
                trailing_constraint,
            )
        } else {
            let (leading_constraint, _) = cpp_split_leading_requires(&declaration);
            (
                crate::domains::parameter_name(&declaration)
                    .or_else(|| crate::domains::last_top_level_word(&declaration))?,
                None,
                "",
                leading_constraint,
                None,
                None,
            )
        };
    if is_function && name.contains("operator") {
        return None;
    }
    let requirement = match (leading_constraint, trailing_constraint) {
        (Some(leading), Some(trailing)) => Some(format!(
            "IQaa{}{}E",
            cpp_encode_constraint_expression(leading)?,
            cpp_encode_constraint_expression(trailing)?
        )),
        (Some(constraint), None) | (None, Some(constraint)) => Some(format!(
            "IQ{}E",
            cpp_encode_constraint_expression(constraint)?
        )),
        (None, None) => None,
    }
    .unwrap_or_default();

    let name = if name.contains("::") || scope.is_none_or(str::is_empty) {
        name.to_string()
    } else {
        format!("{}::{name}", scope.unwrap_or_default())
    };
    let name = if is_function && !template_id.is_empty() {
        cpp_strip_template_arguments_from_scope(&name)
    } else {
        name
    };
    let mut encoded_name = cpp_encode_name(name.trim_start_matches("::"))?;
    let mut member_qualifiers = String::new();
    if qualifiers
        .split_whitespace()
        .any(|qualifier| qualifier == "volatile")
    {
        member_qualifiers.push('V');
    }
    if qualifiers
        .split_whitespace()
        .any(|qualifier| qualifier == "const")
    {
        member_qualifiers.push('K');
    }
    if qualifiers
        .split_whitespace()
        .any(|qualifier| qualifier == "&")
    {
        member_qualifiers.push('R');
    } else if qualifiers
        .split_whitespace()
        .any(|qualifier| qualifier == "&&")
    {
        member_qualifiers.push('O');
    }
    if !member_qualifiers.is_empty() {
        if encoded_name.starts_with('N') {
            encoded_name.insert_str(1, &member_qualifiers);
        } else {
            encoded_name = format!("N{member_qualifiers}{encoded_name}E");
        }
    }
    let encoded_parameters = if let Some(parameters) = parameters {
        if parameters.trim().is_empty() {
            "v".to_string()
        } else {
            split_cpp_parameters(parameters)
                .into_iter()
                .map(cpp_encode_type)
                .collect::<Option<Vec<_>>>()?
                .concat()
        }
    } else {
        String::new()
    };
    let encoded_return_type = if is_function && !template_id.is_empty() {
        if let Some(return_type) = return_type {
            cpp_encode_type(return_type)?
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    Some(format!(
        "_CPPv4{template_id}{requirement}{encoded_name}{encoded_return_type}{encoded_parameters}"
    ))
}

fn cpp_strip_template_arguments_from_scope(qualified_name: &str) -> String {
    let Some((scope, name)) = qualified_name.rsplit_once("::") else {
        return qualified_name.to_string();
    };
    let mut unqualified_scope = String::new();
    let mut template_depth = 0usize;
    for character in scope.chars() {
        match character {
            '<' => template_depth += 1,
            '>' => template_depth = template_depth.saturating_sub(1),
            _ if template_depth == 0 => unqualified_scope.push(character),
            _ => {}
        }
    }
    format!("{unqualified_scope}::{name}")
}

fn cpp_template_prefix(declaration: &str) -> (String, &str) {
    let mut rest = declaration.trim_start();
    let mut template_id = String::new();
    loop {
        let Some(after_keyword) = rest.strip_prefix("template") else {
            if template_id.is_empty() {
                return cpp_template_introduction_prefix(rest)
                    .unwrap_or_else(|| (String::new(), declaration));
            }
            return (template_id, rest);
        };
        let Some(parameters_source) = after_keyword.trim_start().strip_prefix('<') else {
            return (template_id, declaration);
        };
        let mut depth = 1usize;
        let mut close = None;
        for (index, character) in parameters_source.char_indices() {
            match character {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            return (template_id, declaration);
        };
        let parameters = split_cpp_parameters(&parameters_source[..close]);
        let header_id = if parameters.is_empty() || parameters == [""] {
            "IE".to_string()
        } else if parameters.len() == 1 {
            cpp_template_template_parameter_id(parameters[0]).unwrap_or_else(|| "I0E".to_string())
        } else {
            let mut encoded = String::from("I");
            for index in 0..parameters.len() {
                encoded.push_str(&index.to_string());
            }
            encoded.push('E');
            encoded
        };
        let after_header = parameters_source[close + 1..].trim_start();
        template_id.push_str(&header_id);

        if let Some(after_requires) = after_header.strip_prefix("requires ")
            && let Some(next_template) = cpp_next_template_head_start(after_requires)
        {
            let constraint = after_requires[..next_template].trim();
            let Some(encoded_constraint) = cpp_encode_constraint_expression(constraint) else {
                return (String::new(), declaration);
            };
            template_id.push_str(&format!("IQ{encoded_constraint}E"));
            rest = after_requires[next_template..].trim_start();
            continue;
        }
        if cpp_starts_template_head(after_header) {
            rest = after_header;
            continue;
        }
        return (template_id, after_header);
    }
}

fn cpp_starts_template_head(source: &str) -> bool {
    source
        .trim_start()
        .strip_prefix("template")
        .is_some_and(|rest| rest.trim_start().starts_with('<'))
}

fn cpp_next_template_head_start(source: &str) -> Option<usize> {
    source.match_indices("template").find_map(|(index, _)| {
        let previous_is_boundary = source[..index]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        (previous_is_boundary && cpp_starts_template_head(&source[index..])).then_some(index)
    })
}

fn cpp_template_template_parameter_id(parameter: &str) -> Option<String> {
    let rest = parameter.trim().strip_prefix("template")?.trim_start();
    if !rest.starts_with('<') {
        return None;
    }

    let mut depth = 0usize;
    let mut close = None;
    for (index, character) in rest.char_indices() {
        match character {
            '<' => depth += 1,
            '>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let inner_parameters = split_cpp_parameters(&rest[1..close]);
    let (Some(constraint), _) = cpp_split_leading_requires(rest[close + 1..].trim_start()) else {
        return None;
    };
    let inner_id = match inner_parameters.len() {
        0 => "IE".to_string(),
        1 => "I0E".to_string(),
        count => format!(
            "I{}E",
            (0..count)
                .map(|index| index.to_string())
                .collect::<String>()
        ),
    };
    Some(format!(
        "I{inner_id}IQ{}E0E",
        cpp_encode_constraint_expression(constraint)?
    ))
}

fn cpp_template_introduction_prefix(declaration: &str) -> Option<(String, &str)> {
    let mut angle_depth = 0;
    let open = declaration.char_indices().find_map(|(index, character)| {
        match character {
            '<' => angle_depth += 1,
            '>' => angle_depth -= 1,
            '{' if angle_depth == 0 => return Some(index),
            _ => {}
        }
        None
    })?;
    let concept = declaration[..open].trim();
    if !is_cpp_concept_id(concept) {
        return None;
    }
    let concept_id = cpp_encode_name(concept)?;
    let close = cpp_matching_brace(declaration, open)?;
    let parameters = split_cpp_parameters(&declaration[open + 1..close]);
    if parameters.is_empty() {
        return None;
    }

    let mut template_parameters = String::new();
    let mut template_arguments = String::new();
    for parameter in parameters {
        let parameter = parameter.trim();
        let (is_pack, name) = parameter
            .strip_prefix("...")
            .map_or((false, parameter), |name| (true, name.trim()));
        if name.is_empty()
            || !name
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
            || !name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            return None;
        }
        template_parameters.push_str(if is_pack { "Dp" } else { "0" });
        if is_pack {
            template_arguments.push_str("sp");
        }
        template_arguments.push_str(&cpp_encode_name(name)?);
    }
    let prefix = format!("I{template_parameters}EX{concept_id}I{template_arguments}EE");
    Some((prefix, declaration[close + 1..].trim_start()))
}

fn is_cpp_concept_id(concept: &str) -> bool {
    let mut angle_depth = 0usize;
    for (index, character) in concept.char_indices() {
        match character {
            '<' => angle_depth += 1,
            '>' if angle_depth > 0 => angle_depth -= 1,
            '>' => return false,
            ':' if angle_depth == 0
                && !concept[..index].ends_with(':')
                && !concept[index + character.len_utf8()..].starts_with(':') =>
            {
                return false;
            }
            character if character.is_whitespace() && angle_depth == 0 => return false,
            _ => {}
        }
    }
    angle_depth == 0
}

fn cpp_matching_paren(source: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (offset, character) in source[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn cpp_matching_brace(source: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (offset, character) in source[open..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn cpp_encode_name(name: &str) -> Option<String> {
    let parts = split_cpp_scope_parts(name)?;
    let encoded = parts
        .iter()
        .map(|part| cpp_encode_name_part(part))
        .collect::<Option<Vec<_>>>()?
        .concat();
    Some(if parts.len() == 1 {
        encoded
    } else {
        format!("N{encoded}E")
    })
}

fn split_cpp_scope_parts(name: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut angle_depth = 0_usize;
    let mut bracket_depth = 0_usize;
    let mut parenthesis_depth = 0_usize;
    let mut start = 0;
    let mut index = 0;
    while index < name.len() {
        let character = name[index..].chars().next()?;
        match character {
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '(' => parenthesis_depth += 1,
            ')' => parenthesis_depth = parenthesis_depth.saturating_sub(1),
            '<' if bracket_depth == 0 && parenthesis_depth == 0 => angle_depth += 1,
            '>' if bracket_depth == 0 && parenthesis_depth == 0 => {
                if angle_depth == 0 {
                    return None;
                }
                angle_depth -= 1;
            }
            ':' if angle_depth == 0
                && bracket_depth == 0
                && parenthesis_depth == 0
                && name[index..].starts_with("::") =>
            {
                parts.push(&name[start..index]);
                index += 2;
                start = index;
                continue;
            }
            _ => {}
        }
        index += character.len_utf8();
    }
    if angle_depth != 0 {
        return None;
    }
    parts.push(&name[start..]);
    parts.iter().all(|part| !part.is_empty()).then_some(parts)
}

fn cpp_encode_name_part(part: &str) -> Option<String> {
    let (name, arguments) = if let Some(open) = part.find('<') {
        let mut depth = 0_usize;
        let mut bracket_depth = 0_usize;
        let mut parenthesis_depth = 0_usize;
        let mut close = None;
        for (index, character) in part[open..].char_indices() {
            match character {
                '[' => bracket_depth += 1,
                ']' => bracket_depth = bracket_depth.saturating_sub(1),
                '(' => parenthesis_depth += 1,
                ')' => parenthesis_depth = parenthesis_depth.saturating_sub(1),
                '<' if bracket_depth == 0 && parenthesis_depth == 0 => depth += 1,
                '>' if bracket_depth == 0 && parenthesis_depth == 0 => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(open + index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close?;
        if close + 1 != part.len() {
            return None;
        }
        (&part[..open], Some(&part[open + 1..close]))
    } else {
        (part, None)
    };
    if name.is_empty() {
        return None;
    }
    let mut encoded = match name {
        "std" => "St".to_string(),
        name if name.starts_with('@') => {
            format!("Ut{}_{}", name.len().saturating_sub(1), &name[1..])
        }
        name => format!("{}{name}", name.len()),
    };
    if let Some(arguments) = arguments {
        encoded.push('I');
        for argument in split_cpp_parameters(arguments) {
            encoded.push_str(&cpp_encode_template_argument(argument)?);
        }
        encoded.push('E');
    }
    Some(encoded)
}

fn cpp_encode_template_argument(argument: &str) -> Option<String> {
    let argument = argument.trim();
    if let Some((element_type, bound)) = cpp_array_template_argument(argument) {
        let bound = cpp_encode_expression_v2(bound).unwrap_or_else(|| bound.to_string());
        return Some(format!(
            "A{bound}_{}",
            cpp_encode_template_argument(element_type)?
        ));
    }
    if let Some((left, right)) = argument.split_once("!=") {
        let left = left.trim();
        let right = right.trim();
        let digits = right.trim_start_matches('-');
        if !left.is_empty()
            && !digits.is_empty()
            && digits.chars().all(|character| character.is_ascii_digit())
        {
            return Some(format!("Xne{}L{right}EE", cpp_encode_name(left)?));
        }
    }
    if !argument.is_empty()
        && argument
            .trim_start_matches('-')
            .chars()
            .all(|character| character.is_ascii_digit())
    {
        return Some(format!("Li{argument}E"));
    }
    cpp_encode_expression_v2(argument).or_else(|| cpp_encode_type(argument))
}

fn cpp_parenthesized_expression(expression: &str) -> Option<&str> {
    let expression = expression.trim();
    if !expression.starts_with('(') {
        return None;
    }
    let close = cpp_matching_paren(expression, 0)?;
    (close + 1 == expression.len()).then_some(&expression[1..close])
}

fn cpp_typeid_expression_parts(expression: &str) -> Option<(&str, Option<&str>)> {
    let rest = expression.strip_prefix("typeid")?;
    let rest = rest.trim_start();
    let operand = cpp_parenthesized_expression_prefix(rest)?;
    let after_operand = rest[operand.len() + 2..].trim_start();
    if after_operand.is_empty() {
        return Some((operand, None));
    }
    let member = after_operand.strip_prefix('.')?;
    (!member.is_empty()
        && member
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_'))
    .then_some((operand, Some(member)))
}

fn cpp_parenthesized_expression_prefix(expression: &str) -> Option<&str> {
    if !expression.starts_with('(') {
        return None;
    }
    let close = cpp_matching_paren(expression, 0)?;
    Some(&expression[1..close])
}

fn cpp_encode_expression_v2(expression: &str) -> Option<String> {
    let expression = expression.trim();
    if expression.is_empty() {
        return None;
    }
    if expression == "operator()" {
        return Some("cl".into());
    }
    if let Some(template_arguments) = expression
        .strip_prefix("operator()<")
        .and_then(|arguments| arguments.strip_suffix('>'))
    {
        let encoded_arguments = split_cpp_parameters(template_arguments)
            .iter()
            .map(|argument| cpp_encode_template_argument(argument))
            .collect::<Option<Vec<_>>>()?
            .concat();
        return Some(format!("clI{encoded_arguments}E"));
    }
    if let Some(pattern) = expression.strip_suffix("...")
        && !pattern.trim().is_empty()
    {
        return Some(format!("sp{}", cpp_encode_expression_v2(pattern)?));
    }
    if let Some(initializers) = cpp_braced_initializer_list(expression) {
        let encoded = split_cpp_parameters(initializers)
            .iter()
            .map(|initializer| cpp_encode_expression_v2(initializer))
            .collect::<Option<Vec<_>>>()?
            .concat();
        return Some(format!("il{encoded}E"));
    }
    if let Some(encoded) = cpp_encode_quoted_literal_v2(expression) {
        return Some(encoded);
    }
    if let Some(encoded) = cpp_encode_numeric_literal_v2(expression) {
        return Some(encoded);
    }
    if let Some(encoded) = cpp_encode_new_delete_expression(expression) {
        return Some(encoded);
    }
    if expression == "nullptr" {
        return Some("LDnE".into());
    }
    if expression == "true" {
        return Some("L1E".into());
    }
    if expression == "false" {
        return Some("L0E".into());
    }
    if let Some((operand, member)) = cpp_typeid_expression_parts(expression) {
        let is_type = cpp_fundamental_type_code(operand).is_some()
            || operand
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_uppercase());
        let encoded_operand = if is_type {
            cpp_encode_type(operand)?
        } else {
            cpp_encode_expression_v2(operand)?
        };
        let typeid = format!("t{}{encoded_operand}", if is_type { "i" } else { "e" });
        return Some(match member {
            Some(member) => format!("dt{typeid}{}{member}E", member.chars().count()),
            None => typeid,
        });
    }
    if expression.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(format!("L{expression}E"));
    }
    if expression.starts_with('(')
        && cpp_matching_paren(expression, 0) == Some(expression.len() - 1)
    {
        return cpp_encode_expression_v2(&expression[1..expression.len() - 1]);
    }
    if expression.starts_with('(')
        && let Some(close) = cpp_matching_paren(expression, 0)
        && close + 1 < expression.len()
    {
        let type_id = expression[1..close].trim();
        if cpp_fundamental_type_code(type_id).is_some() {
            let operand = expression[close + 1..].trim_start();
            return Some(format!(
                "cv{}{}",
                cpp_encode_type(type_id)?,
                cpp_encode_expression_v2(operand)?
            ));
        }
    }
    if let Some((kind, target_type, operand)) = cpp_named_cast_expression_parts(expression) {
        return Some(format!(
            "{kind}{}{}",
            cpp_encode_type(target_type)?,
            cpp_encode_expression_v2(operand)?
        ));
    }
    if let Some((left, right)) = cpp_split_expression_token(expression, ",", true) {
        return Some(format!(
            "cm{}{}",
            cpp_encode_expression_v2(left)?,
            cpp_encode_expression_v2(right)?
        ));
    }
    if let Some(rest) = expression.strip_prefix("sizeof...")
        && let Some(operand) = cpp_parenthesized_expression(rest)
    {
        return Some(format!("sZ{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(rest) = expression.strip_prefix("sizeof") {
        let rest = rest.trim_start();
        if let Some(operand) = cpp_parenthesized_expression(rest) {
            let is_type = cpp_fundamental_type_code(operand).is_some()
                || operand
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_uppercase());
            let encoded_type = cpp_encode_type(operand)?;
            return Some(format!(
                "{}{encoded_type}",
                if is_type { "st" } else { "sz" }
            ));
        }
        if !rest.is_empty() && !rest.starts_with('(') {
            return Some(format!("sz{}", cpp_encode_expression_v2(rest)?));
        }
    }
    if let Some(rest) = expression.strip_prefix("alignof")
        && let Some(operand) = cpp_parenthesized_expression(rest)
    {
        return Some(format!("at{}", cpp_encode_type(operand)?));
    }
    if let Some(rest) = expression.strip_prefix("noexcept")
        && let Some(operand) = cpp_parenthesized_expression(rest)
    {
        return Some(format!("nx{}", cpp_encode_expression_v2(operand)?));
    }

    let conditional = cpp_conditional_expression_parts(expression);
    let assignment = [
        (">>=", "rS"),
        ("<<=", "lS"),
        ("*=", "mL"),
        ("/=", "dV"),
        ("%=", "rM"),
        ("+=", "pL"),
        ("-=", "mI"),
        ("&=", "aN"),
        ("^=", "eO"),
        ("|=", "oR"),
        ("and_eq", "aN"),
        ("xor_eq", "eO"),
        ("or_eq", "oR"),
        ("=", "aS"),
    ]
    .into_iter()
    .find_map(|(operator, code)| {
        cpp_split_expression_token(expression, operator, false).map(|split| (split, code))
    });
    if let Some(((left, right), code)) = assignment
        && conditional
            .as_ref()
            .is_none_or(|(condition, _, _)| left.len() < condition.len())
    {
        return Some(format!(
            "{code}{}{}",
            cpp_encode_expression_v2(left)?,
            cpp_encode_expression_v2(right)?
        ));
    }
    if let Some((condition, consequent, alternative)) = conditional {
        return Some(format!(
            "qu{}{}{}",
            cpp_encode_expression_v2(condition)?,
            cpp_encode_expression_v2(consequent)?,
            cpp_encode_expression_v2(alternative)?
        ));
    }
    if let Some(((left, right), code)) = assignment {
        return Some(format!(
            "{code}{}{}",
            cpp_encode_expression_v2(left)?,
            cpp_encode_expression_v2(right)?
        ));
    }
    for (operator, code) in [
        ("||", "oo"),
        ("or", "oo"),
        ("&&", "aa"),
        ("and", "aa"),
        ("|", "or"),
        ("bitor", "or"),
        ("^", "eo"),
        ("xor", "eo"),
        ("&", "an"),
        ("bitand", "an"),
        ("==", "eq"),
        ("!=", "ne"),
        ("not_eq", "ne"),
        ("<=>", "ss"),
        ("<=", "le"),
        (">=", "ge"),
        ("<<", "ls"),
        (">>", "rs"),
        ("<", "lt"),
        (">", "gt"),
        ("->*", "pm"),
        (".*", "ds"),
    ] {
        if let Some((left, right)) = cpp_split_expression_token(expression, operator, true) {
            return Some(format!(
                "{code}{}{}",
                cpp_encode_expression_v2(left)?,
                cpp_encode_expression_v2(right)?
            ));
        }
    }
    if let Some((left, right)) = cpp_split_expression_operator(expression, '+') {
        return Some(format!(
            "pl{}{}",
            cpp_encode_expression_v2(left)?,
            cpp_encode_expression_v2(right)?
        ));
    }
    if let Some((left, right)) = cpp_split_expression_operator(expression, '-') {
        return Some(format!(
            "mi{}{}",
            cpp_encode_expression_v2(left)?,
            cpp_encode_expression_v2(right)?
        ));
    }
    for (operator, code) in [('*', "ml"), ('/', "dv"), ('%', "rm")] {
        if let Some((left, right)) = cpp_split_expression_operator(expression, operator) {
            return Some(format!(
                "{code}{}{}",
                cpp_encode_expression_v2(left)?,
                cpp_encode_expression_v2(right)?
            ));
        }
    }
    if let Some(operand) = expression.strip_prefix("++") {
        return Some(format!("pp_{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix("--") {
        return Some(format!("mm_{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix('+') {
        return Some(format!("ps{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix('-') {
        return Some(format!("ng{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix('*') {
        return Some(format!("de{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix('&') {
        return Some(format!("ad{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix('!') {
        return Some(format!("nt{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix('~') {
        return Some(format!("co{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix("not ") {
        return Some(format!("nt{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_prefix("compl ") {
        return Some(format!("co{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_suffix("++") {
        return Some(format!("pp{}", cpp_encode_expression_v2(operand)?));
    }
    if let Some(operand) = expression.strip_suffix("--") {
        return Some(format!("mm{}", cpp_encode_expression_v2(operand)?));
    }
    if expression.ends_with(')')
        && let Some((callee, arguments)) = cpp_call_expression_parts(expression)
    {
        let encoded_arguments = split_cpp_parameters(arguments)
            .iter()
            .map(|argument| cpp_encode_expression_v2(argument))
            .collect::<Option<Vec<_>>>()?
            .concat();
        return Some(format!(
            "cl{}{encoded_arguments}E",
            cpp_encode_expression_v2(callee)?
        ));
    }
    if expression.ends_with(']')
        && let Some((array, bound)) = cpp_subscript_expression_parts(expression)
    {
        return Some(format!(
            "ix{}{}",
            cpp_encode_expression_v2(array)?,
            cpp_encode_expression_v2(bound)?
        ));
    }
    for (operator, code) in [("->", "pt"), (".", "dt")] {
        if let Some((left, right)) = cpp_split_expression_token(expression, operator, true) {
            return Some(format!(
                "{code}{}{}",
                cpp_encode_expression_v2(left)?,
                cpp_encode_expression_v2(right)?
            ));
        }
    }
    if cpp_fundamental_type_code(expression).is_some() {
        return None;
    }
    let is_name = expression.split("::").all(|part| {
        let mut characters = part.chars();
        characters
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
    });
    if expression == "this" {
        return Some("fpT".into());
    }
    is_name.then(|| cpp_encode_name(expression)).flatten()
}

fn cpp_named_cast_expression_parts(expression: &str) -> Option<(&'static str, &str, &str)> {
    for (keyword, code) in [
        ("dynamic_cast", "dc"),
        ("static_cast", "sc"),
        ("reinterpret_cast", "rc"),
        ("const_cast", "cc"),
    ] {
        let Some(rest) = expression.strip_prefix(keyword) else {
            continue;
        };
        let rest = rest.trim_start();
        if !rest.starts_with('<') {
            continue;
        }
        let mut depth = 0usize;
        let mut type_end = None;
        for (index, character) in rest.char_indices() {
            match character {
                '<' => depth += 1,
                '>' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        type_end = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let type_end = type_end?;
        let target_type = rest[1..type_end].trim();
        let call = rest[type_end + 1..].trim_start();
        let operand = cpp_parenthesized_expression(call)?;
        return (!target_type.is_empty()).then_some((code, target_type, operand));
    }
    None
}

fn cpp_call_expression_parts(expression: &str) -> Option<(&str, &str)> {
    let close = expression.len().checked_sub(1)?;
    for (open, character) in expression.char_indices() {
        if character == '(' && cpp_matching_paren(expression, open) == Some(close) {
            let callee = expression[..open].trim_end();
            return (!callee.is_empty()).then_some((callee, &expression[open + 1..close]));
        }
    }
    None
}

fn cpp_subscript_expression_parts(expression: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    for (open, character) in expression.char_indices().rev() {
        match character {
            ']' => depth += 1,
            '[' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some((
                        &expression[..open],
                        &expression[open + 1..expression.len() - 1],
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

fn cpp_encode_quoted_literal_v2(expression: &str) -> Option<String> {
    let (prefix, rest) = ["u8", "u", "U", "L"]
        .into_iter()
        .find_map(|prefix| expression.strip_prefix(prefix).map(|rest| (prefix, rest)))
        .unwrap_or(("", expression));
    let quote = rest.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let close = cpp_quoted_literal_end(rest, quote)?;
    let content = &rest[1..close];
    let suffix = &rest[close + 1..];
    let code = match (prefix, quote) {
        ("", '\'') | ("u8", '\'') => "c",
        ("u", '\'') => "Ds",
        ("U", '\'') => "Di",
        ("L", '\'') => "w",
        ("", '"') => "Kc",
        ("u8", '"') => "Du",
        ("u", '"') => "Ds",
        ("U", '"') => "Di",
        ("L", '"') => "w",
        _ => return None,
    };
    if quote == '\'' {
        let value = cpp_unescape_literal_content(content)?;
        let value = value.first()?;
        let character = char::from_u32(*value)?;
        let literal = format!("{code}{}", character as u32);
        return cpp_encode_user_defined_literal(suffix, &literal)
            .or_else(|| suffix.is_empty().then_some(literal));
    }

    let decoded = cpp_unescape_literal_content(content)?
        .into_iter()
        .map(char::from_u32)
        .collect::<Option<String>>()?;
    let has_suffix = !suffix.is_empty();
    let size = decoded.len() + usize::from(!has_suffix);
    let literal = format!("LA{size}_{code}E");
    cpp_encode_user_defined_literal(suffix, &literal)
        .or_else(|| suffix.is_empty().then_some(literal))
}

fn cpp_encode_numeric_literal_v2(expression: &str) -> Option<String> {
    let body_end = cpp_numeric_literal_body_end(expression)?;
    let body = &expression[..body_end];
    let suffix = &expression[body_end..];
    let normalized_body = body.replace('\'', "");
    let literal = format!("L{normalized_body}E");
    if suffix.is_empty() || suffix.chars().all(|character| "uUlLfF".contains(character)) {
        return Some(format!("L{normalized_body}{suffix}E"));
    }
    let valid_suffix = suffix
        .strip_prefix('_')
        .is_some_and(|suffix| !suffix.is_empty())
        || suffix
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    valid_suffix
        .then(|| cpp_encode_user_defined_literal(suffix, &literal))
        .flatten()
}

fn cpp_encode_user_defined_literal(suffix: &str, literal: &str) -> Option<String> {
    if suffix.is_empty()
        || !suffix
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return None;
    }
    Some(format!(
        "clL_Zli{}{suffix}E{literal}E",
        suffix.chars().count()
    ))
}

fn cpp_numeric_literal_body_end(expression: &str) -> Option<usize> {
    let bytes = expression.as_bytes();
    let (mut cursor, radix, exponent_marker) =
        if expression.starts_with("0x") || expression.starts_with("0X") {
            (2, 16, Some([b'p', b'P']))
        } else if expression.starts_with("0b") || expression.starts_with("0B") {
            (2, 2, None)
        } else {
            (0, 10, Some([b'e', b'E']))
        };
    let mut digits = 0usize;
    while cursor < bytes.len() && (bytes[cursor] == b'\'' || byte_digit(bytes[cursor], radix)) {
        if bytes[cursor] != b'\'' {
            digits += 1;
        }
        cursor += 1;
    }
    if radix != 2 && bytes.get(cursor) == Some(&b'.') {
        cursor += 1;
        while cursor < bytes.len() && (bytes[cursor] == b'\'' || byte_digit(bytes[cursor], radix)) {
            if bytes[cursor] != b'\'' {
                digits += 1;
            }
            cursor += 1;
        }
    }
    if exponent_marker
        .is_some_and(|markers| bytes.get(cursor).is_some_and(|byte| markers.contains(byte)))
    {
        cursor += 1;
        if matches!(bytes.get(cursor), Some(b'+' | b'-')) {
            cursor += 1;
        }
        let exponent_start = cursor;
        while cursor < bytes.len() && (bytes[cursor] == b'\'' || byte_digit(bytes[cursor], radix)) {
            cursor += 1;
        }
        if cursor == exponent_start {
            return None;
        }
    }
    (digits > 0).then_some(cursor)
}

fn byte_digit(byte: u8, radix: u8) -> bool {
    match radix {
        2 => matches!(byte, b'0' | b'1'),
        10 => byte.is_ascii_digit(),
        16 => byte.is_ascii_hexdigit(),
        _ => false,
    }
}

fn cpp_quoted_literal_end(source: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (index, character) in source.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == quote {
            return Some(index);
        }
    }
    None
}

fn cpp_unescape_literal_content(content: &str) -> Option<Vec<u32>> {
    let bytes = content.as_bytes();
    let mut values = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor] != b'\\' {
            let character = content[cursor..].chars().next()?;
            values.push(character as u32);
            cursor += character.len_utf8();
            continue;
        }
        cursor += 1;
        let escape = *bytes.get(cursor)?;
        cursor += 1;
        let value = match escape {
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'n' => 10,
            b'r' => 13,
            b't' => 9,
            b'v' => 11,
            b'\\' => 92,
            b'\'' => 39,
            b'"' => 34,
            b'?' => 63,
            b'x' => {
                let start = cursor;
                while cursor < bytes.len() && bytes[cursor].is_ascii_hexdigit() {
                    cursor += 1;
                }
                u32::from_str_radix(content.get(start..cursor)?, 16).ok()?
            }
            b'u' | b'U' => {
                let digits = if escape == b'u' { 4 } else { 8 };
                let end = cursor.checked_add(digits)?;
                let value = u32::from_str_radix(content.get(cursor..end)?, 16).ok()?;
                cursor = end;
                value
            }
            b'0'..=b'7' => {
                let start = cursor - 1;
                let mut end = cursor;
                while end < bytes.len() && end - start < 3 && matches!(bytes[end], b'0'..=b'7') {
                    end += 1;
                }
                cursor = end;
                u32::from_str_radix(content.get(start..end)?, 8).ok()?
            }
            _ => return None,
        };
        values.push(value);
    }
    Some(values)
}

fn cpp_braced_initializer_list(expression: &str) -> Option<&str> {
    if !expression.starts_with('{') || cpp_matching_brace(expression, 0)? + 1 != expression.len() {
        return None;
    }
    let mut contents = expression[1..expression.len() - 1].trim();
    if contents.starts_with('{')
        && let Some(nested_close) = cpp_matching_brace(contents, 0)
        && nested_close + 1 == contents.len()
    {
        contents = contents[1..nested_close].trim();
    }
    Some(contents)
}

fn cpp_encode_new_delete_expression(expression: &str) -> Option<String> {
    let delete_rest = expression
        .strip_prefix("::delete")
        .or_else(|| expression.strip_prefix("delete"));
    if let Some(rest) = delete_rest {
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let rest = rest.trim_start();
        if let Some(operand) = rest.strip_prefix("[]") {
            return Some(format!(
                "da{}",
                cpp_encode_expression_v2(operand.trim_start())?
            ));
        }
        return Some(format!("dl{}", cpp_encode_expression_v2(rest)?));
    }

    let new_rest = expression
        .strip_prefix("::new")
        .or_else(|| expression.strip_prefix("new"))?;
    if !new_rest.starts_with(char::is_whitespace) {
        return None;
    }
    let declaration = new_rest.trim_start();
    if let Some(opening) = declaration.find('[') {
        let array = declaration.strip_suffix(']')?;
        let element_type = array[..opening].trim();
        let bound = array[opening + 1..].trim();
        let encoded_bound = cpp_encode_expression_v2(bound)?;
        return Some(format!(
            "nw_A{encoded_bound}_{}E",
            cpp_encode_type(element_type)?
        ));
    }
    if let Some(opening) = declaration.find('(') {
        let close = cpp_matching_paren(declaration, opening)?;
        if close + 1 != declaration.len() {
            return None;
        }
        let allocated_type = declaration[..opening].trim();
        let arguments = split_cpp_parameters(&declaration[opening + 1..close]);
        let encoded_arguments = arguments
            .iter()
            .map(|argument| cpp_encode_expression_v2(argument))
            .collect::<Option<Vec<_>>>()?
            .concat();
        return Some(format!(
            "nw_{}pi{encoded_arguments}E",
            cpp_encode_type(allocated_type)?
        ));
    }
    if let Some(opening) = declaration.find('{') {
        let close = cpp_matching_brace(declaration, opening)?;
        if close + 1 != declaration.len() {
            return None;
        }
        let allocated_type = declaration[..opening].trim();
        let mut contents = declaration[opening + 1..close].trim();
        if contents.starts_with('{')
            && let Some(nested_close) = cpp_matching_brace(contents, 0)
            && nested_close + 1 == contents.len()
        {
            contents = contents[1..nested_close].trim();
        }
        let arguments = split_cpp_parameters(contents);
        let encoded_arguments = arguments
            .iter()
            .map(|argument| cpp_encode_expression_v2(argument))
            .collect::<Option<Vec<_>>>()?
            .concat();
        return Some(format!(
            "nw_{}il{encoded_arguments}E",
            cpp_encode_type(allocated_type)?
        ));
    }
    Some(format!("nw_{}E", cpp_encode_type(declaration)?))
}

fn cpp_split_expression_token<'a>(
    expression: &'a str,
    token: &str,
    rightmost: bool,
) -> Option<(&'a str, &'a str)> {
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut quote = None;
    let mut escaped = false;
    let mut split = None;
    let mut cursor = 0;

    while cursor < expression.len() {
        let character = expression[cursor..].chars().next()?;
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            cursor += character.len_utf8();
            continue;
        }

        if character == '"' || character == '\'' {
            quote = Some(character);
            cursor += character.len_utf8();
            continue;
        }

        if angle == 0
            && paren == 0
            && bracket == 0
            && brace == 0
            && expression[cursor..].starts_with(token)
        {
            let end = cursor + token.len();
            let previous = expression[..cursor].chars().next_back();
            let previous_nonspace = expression[..cursor].trim_end().chars().next_back();
            let next = expression[end..].chars().next();
            let left_operand = expression[..cursor].trim_end();
            let decimal_point = token == "."
                && left_operand
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_digit() || character == '.');
            let word_token = token
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_');
            let word_boundary = !word_token
                || (!previous.is_some_and(|character| {
                    character.is_ascii_alphanumeric() || character == '_'
                }) && !next.is_some_and(|character| {
                    character.is_ascii_alphanumeric() || character == '_'
                }));
            let spaced_comparison = !matches!(token, "<" | ">")
                || (previous.is_some_and(char::is_whitespace)
                    && next.is_some_and(char::is_whitespace));
            let compound_operator = !matches!(token, "|" | "&" | "^")
                || (!matches!(previous, Some('|' | '&' | '^'))
                    && !matches!(next, Some('|' | '&' | '^' | '=')));
            let standalone_equal = token != "="
                || (!matches!(
                    previous,
                    Some('=' | '!' | '<' | '>' | '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^')
                ) && next != Some('='));
            let binary_left_operand = !matches!(token, "|" | "&" | "^")
                || previous_nonspace.is_some_and(|character| {
                    !matches!(
                        character,
                        '+' | '-'
                            | '*'
                            | '/'
                            | '%'
                            | '&'
                            | '|'
                            | '^'
                            | '!'
                            | '='
                            | '?'
                            | ':'
                            | '('
                            | ','
                    )
                });
            if word_boundary
                && spaced_comparison
                && compound_operator
                && standalone_equal
                && binary_left_operand
                && !decimal_point
            {
                if !rightmost {
                    return Some((&expression[..cursor], &expression[end..]));
                }
                split = Some((cursor, end));
                cursor = end;
                continue;
            }
        }

        match character {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            _ => {}
        }
        cursor += character.len_utf8();
    }

    let (start, end) = split?;
    Some((&expression[..start], &expression[end..]))
}

fn cpp_split_expression_operator(expression: &str, operator: char) -> Option<(&str, &str)> {
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut quote = None;
    let mut escaped = false;
    let mut split = None;

    for (index, character) in expression.char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            continue;
        }

        if character == '"' || character == '\'' {
            quote = Some(character);
        } else if character == operator && angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
            let previous_nonspace = expression[..index].trim_end().chars().next_back();
            let next = expression[index + character.len_utf8()..].chars().next();
            if previous_nonspace.is_none()
                || next.is_none()
                || matches!(
                    previous_nonspace,
                    Some(
                        '+' | '-'
                            | '*'
                            | '/'
                            | '%'
                            | '&'
                            | '|'
                            | '^'
                            | '!'
                            | '='
                            | '?'
                            | ':'
                            | '('
                            | ','
                    )
                )
                || matches!(next, Some('+' | '-' | '*' | '/' | '%'))
                || matches!(previous_nonspace, Some('e' | 'E' | 'p' | 'P'))
                || (operator == '-' && next == Some('>'))
            {
                continue;
            }
            split = Some(index);
        } else {
            match character {
                '<' => angle += 1,
                '>' => angle = angle.saturating_sub(1),
                '(' => paren += 1,
                ')' => paren = paren.saturating_sub(1),
                '[' => bracket += 1,
                ']' => bracket = bracket.saturating_sub(1),
                '{' => brace += 1,
                '}' => brace = brace.saturating_sub(1),
                _ => {}
            }
        }
    }

    let split = split?;
    Some((
        &expression[..split],
        &expression[split + operator.len_utf8()..],
    ))
}

fn cpp_conditional_expression_parts(expression: &str) -> Option<(&str, &str, &str)> {
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut quote = None;
    let mut escaped = false;
    let mut question = None;
    let mut nested_questions = 0usize;

    for (index, character) in expression.char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            continue;
        }

        if character == '"' || character == '\'' {
            quote = Some(character);
            continue;
        }
        if angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
            if character == '?' {
                question.get_or_insert(index);
                nested_questions += 1;
                continue;
            }
            if character == ':'
                && !expression[..index].ends_with(':')
                && !expression[index + 1..].starts_with(':')
                && question.is_some()
            {
                nested_questions = nested_questions.saturating_sub(1);
                if nested_questions == 0 {
                    let question = question?;
                    return Some((
                        &expression[..question],
                        &expression[question + 1..index],
                        &expression[index + 1..],
                    ));
                }
                continue;
            }
        }
        match character {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            _ => {}
        }
    }
    None
}

fn cpp_array_template_argument(argument: &str) -> Option<(&str, &str)> {
    let without_close = argument.strip_suffix(']')?;
    let mut depth = 0;
    let mut opening = None;
    for (index, character) in argument.char_indices().rev() {
        match character {
            ']' => depth += 1,
            '[' => {
                depth -= 1;
                if depth == 0 {
                    opening = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let opening = opening?;
    let element_type = argument[..opening].trim();
    let bound = argument[opening + 1..without_close.len()].trim();
    if element_type.is_empty()
        || bound.is_empty()
        || element_type.contains('[')
        || element_type.contains(']')
        || element_type.contains('(')
        || element_type.contains(')')
        || element_type.starts_with('"')
        || element_type.starts_with('\'')
    {
        return None;
    }
    Some((element_type, bound))
}

fn split_cpp_parameters(parameters: &str) -> Vec<&str> {
    crate::domains::split_parameters(parameters)
}

fn cpp_concept_placeholder_type(type_spelling: &str) -> Option<&str> {
    let constrained_type = type_spelling
        .strip_suffix(" decltype(auto)")
        .or_else(|| type_spelling.strip_suffix(" auto"))?;
    let has_concept = constrained_type
        .split_whitespace()
        .any(|word| !matches!(word, "const" | "volatile" | "restrict"));
    has_concept.then_some(constrained_type)
}

fn cpp_fundamental_type_code(ty: &str) -> Option<&'static str> {
    let mut words = ty.split_whitespace().collect::<Vec<_>>();
    words.sort_unstable();
    let canonical = words.join(" ");
    Some(match canonical.as_str() {
        "void" => "v",
        "bool" => "b",
        "char" => "c",
        "char signed" => "a",
        "char unsigned" => "h",
        "wchar_t" => "w",
        "char32_t" => "Di",
        "char16_t" => "Ds",
        "char8_t" => "Du",
        "short" | "int short" | "short signed" | "int short signed" => "s",
        "short unsigned" | "int short unsigned" => "t",
        "int" | "signed" | "int signed" => "i",
        "unsigned" | "int unsigned" => "j",
        "long" | "int long" | "long signed" | "int long signed" => "l",
        "long unsigned" | "int long unsigned" => "m",
        "long long" | "int long long" | "long long signed" | "int long long signed" => "x",
        "long long unsigned" | "int long long unsigned" => "y",
        "__int64" => "x",
        "__int128" | "__int128 signed" => "n",
        "__int128 unsigned" => "o",
        "float" => "f",
        "double" => "d",
        "double long" => "e",
        "__float80" | "_Float64x" => "e",
        "__float128" | "_Float128" => "g",
        "_Complex float" => "Cf",
        "_Complex double" => "Cd",
        "_Complex double long" => "Ce",
        "_Imaginary float" => "f",
        "_Imaginary double" => "d",
        "_Imaginary double long" => "e",
        "auto" => "Da",
        "decltype(auto)" => "Dc",
        _ => return None,
    })
}

fn cpp_encode_type(parameter: &str) -> Option<String> {
    let parameter = crate::domains::strip_initializer(parameter).trim();
    let parameter = parameter
        .strip_prefix("typename ")
        .unwrap_or(parameter)
        .trim();
    let words = parameter.split_whitespace().collect::<Vec<_>>();
    let mut type_words = words.as_slice();
    let mut declarator = String::new();
    if let Some(last) = type_words.last().copied()
        && type_words.len() > 1
    {
        let modifiers = last
            .chars()
            .take_while(|character| matches!(character, '*' | '&'))
            .collect::<String>();
        let identifier = &last[modifiers.len()..];
        let anonymous_identifier = identifier.strip_prefix('@').is_some_and(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '_')
        });
        if !identifier.is_empty()
            && (anonymous_identifier
                || identifier
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '_'))
            && !matches!(
                identifier,
                "char"
                    | "short"
                    | "int"
                    | "long"
                    | "float"
                    | "double"
                    | "bool"
                    | "void"
                    | "const"
                    | "volatile"
                    | "signed"
                    | "unsigned"
            )
        {
            type_words = &type_words[..type_words.len() - 1];
            declarator = modifiers;
        }
    }
    let type_spelling = normalize_cpp_decltype_auto(&type_words.join(" "));
    let type_spelling = cpp_concept_placeholder_type(&type_spelling).unwrap_or(&type_spelling);
    let mut ty = format!("{type_spelling}{declarator}");
    ty = ty.trim().to_string();
    if let Some(encoded) = cpp_encode_member_function_pointer_type(&ty) {
        return Some(encoded);
    }
    if let Some(encoded) = cpp_encode_function_pointer_type(&ty) {
        return Some(encoded);
    }
    if let Some(encoded) = cpp_encode_function_type(&ty) {
        return Some(encoded);
    }

    if let Some((member_type, class_name, pointer_qualifiers)) = cpp_member_pointer_type_parts(&ty)
    {
        let mut encoded = String::new();
        if pointer_qualifiers
            .split_whitespace()
            .any(|qualifier| qualifier == "volatile")
        {
            encoded.push('V');
        }
        if pointer_qualifiers
            .split_whitespace()
            .any(|qualifier| qualifier == "const")
        {
            encoded.push('K');
        }
        encoded.push('M');
        encoded.push_str(&cpp_encode_name(class_name.trim_start_matches("::"))?);
        encoded.push_str(&cpp_encode_type(member_type)?);
        return Some(encoded);
    }

    if let Some((pointed_to, pointer_qualifiers)) = cpp_pointer_type_parts(&ty) {
        let mut encoded = String::from("P");
        if pointer_qualifiers
            .split_whitespace()
            .any(|qualifier| qualifier == "volatile")
        {
            encoded.push('V');
        }
        if pointer_qualifiers
            .split_whitespace()
            .any(|qualifier| qualifier == "const")
        {
            encoded.push('C');
        }
        return Some(format!("{encoded}{}", cpp_encode_type(pointed_to)?));
    }

    let mut prefix = String::new();
    let mut is_const = false;
    let mut is_volatile = false;
    loop {
        if let Some(unqualified) = ty.strip_prefix("const ") {
            is_const = true;
            ty = unqualified.to_string();
        } else if let Some(unqualified) = ty.strip_prefix("volatile ") {
            is_volatile = true;
            ty = unqualified.to_string();
        } else {
            break;
        }
    }
    if is_volatile {
        prefix.push('V');
    }
    if is_const {
        prefix.push('K');
    }
    if let Some(referenced) = ty.strip_suffix("&&") {
        return Some(format!("O{prefix}{}", cpp_encode_type(referenced)?));
    }
    if let Some(referenced) = ty.strip_suffix('&') {
        return Some(format!("R{prefix}{}", cpp_encode_type(referenced)?));
    }
    if let Some(pointed_to) = ty.strip_suffix('*') {
        return Some(format!("{prefix}P{}", cpp_encode_type(pointed_to)?));
    }
    let encoded = cpp_fundamental_type_code(&ty)
        .map(str::to_string)
        .or_else(|| cpp_encode_name(ty.trim_start_matches("::")))?;
    Some(format!("{prefix}{encoded}"))
}

fn cpp_encode_function_pointer_type(ty: &str) -> Option<String> {
    let open = ty.find('(')?;
    let close = cpp_matching_paren(ty, open)?;
    let declarator = ty[open + 1..close].trim();
    let pointer_count = declarator
        .chars()
        .take_while(|character| *character == '*')
        .count();
    if pointer_count == 0 {
        return None;
    }
    let pointer_name = declarator[pointer_count..].trim();
    if !pointer_name.is_empty()
        && !pointer_name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return None;
    }

    let function_type = ty[close + 1..].trim_start();
    if !function_type.starts_with('(') {
        return None;
    }
    let parameters_close = cpp_matching_paren(function_type, 0)?;
    let return_type = ty[..open].trim();
    if return_type.is_empty() {
        return None;
    }

    let mut encoded = "P".repeat(pointer_count);
    encoded.push('F');
    encoded.push_str(&cpp_encode_type(return_type)?);
    let parameters = split_cpp_parameters(&function_type[1..parameters_close]);
    if parameters.is_empty() || parameters == [""] {
        encoded.push('v');
    } else {
        for parameter in parameters {
            encoded.push_str(&cpp_encode_type(parameter)?);
        }
    }
    encoded.push('E');
    Some(encoded)
}

fn cpp_encode_function_type(ty: &str) -> Option<String> {
    let (open, close) = crate::domains::function_parameter_range(ty)?;
    if !ty[close + 1..].trim().is_empty() {
        return None;
    }
    let return_type = ty[..open].trim();
    if return_type.is_empty() {
        return None;
    }
    let parameters = &ty[open + 1..close];
    if parameters.trim_start().starts_with(['*', '&']) {
        return None;
    }

    let mut encoded = format!("F{}", cpp_encode_type(return_type)?);
    let parameters = split_cpp_parameters(parameters);
    if parameters.is_empty() || parameters == [""] {
        encoded.push('v');
    } else {
        for parameter in parameters {
            encoded.push_str(&cpp_encode_type(parameter)?);
        }
    }
    encoded.push('E');
    Some(encoded)
}

fn cpp_encode_member_function_pointer_type(ty: &str) -> Option<String> {
    let member_pointer = ty.find("::*")?;
    let open = ty[..member_pointer].rfind('(')?;
    let close = cpp_matching_paren(ty, open)?;
    if member_pointer >= close {
        return None;
    }
    let declarator = ty[open + 1..close].trim();
    let declarator_pointer = declarator.find("::*")?;
    let class_name = declarator[..declarator_pointer].trim();
    if class_name.is_empty() {
        return None;
    }
    let mut pointer_qualifiers = declarator[declarator_pointer + "::*".len()..]
        .split_whitespace()
        .collect::<Vec<_>>();
    if pointer_qualifiers
        .last()
        .is_some_and(|name| !matches!(*name, "const" | "volatile"))
    {
        pointer_qualifiers.pop();
    }
    if pointer_qualifiers
        .iter()
        .any(|qualifier| !matches!(*qualifier, "const" | "volatile"))
    {
        return None;
    }

    let function_type = ty[close + 1..].trim_start();
    if !function_type.starts_with('(') {
        return None;
    }
    let parameters_close = cpp_matching_paren(function_type, 0)?;
    let parameters = &function_type[1..parameters_close];
    let function_qualifiers = &function_type[parameters_close + 1..];
    let mut encoded = String::new();
    if pointer_qualifiers.contains(&"volatile") {
        encoded.push('V');
    }
    if pointer_qualifiers.contains(&"const") {
        encoded.push('K');
    }
    encoded.push('M');
    encoded.push_str(&cpp_encode_name(class_name.trim_start_matches("::"))?);
    if function_qualifiers
        .split_whitespace()
        .any(|qualifier| qualifier == "volatile")
    {
        encoded.push('V');
    }
    if function_qualifiers
        .split_whitespace()
        .any(|qualifier| qualifier == "const")
    {
        encoded.push('K');
    }
    if function_qualifiers
        .split_whitespace()
        .any(|qualifier| qualifier == "&")
    {
        encoded.push('R');
    } else if function_qualifiers
        .split_whitespace()
        .any(|qualifier| qualifier == "&&")
    {
        encoded.push('O');
    }
    encoded.push('F');
    encoded.push_str(&cpp_encode_type(ty[..open].trim())?);
    let parameters = split_cpp_parameters(parameters);
    if parameters.is_empty() || parameters == [""] {
        encoded.push('v');
    } else {
        for parameter in parameters {
            encoded.push_str(&cpp_encode_type(parameter)?);
        }
    }
    encoded.push('E');
    Some(encoded)
}

fn cpp_member_pointer_type_parts(ty: &str) -> Option<(&str, &str, &str)> {
    let (mut angle_depth, mut paren_depth, mut bracket_depth) = (0usize, 0usize, 0usize);
    let mut member_pointer = None;
    for (index, character) in ty.char_indices() {
        if angle_depth == 0
            && paren_depth == 0
            && bracket_depth == 0
            && ty[index..].starts_with("::*")
        {
            member_pointer = Some(index);
        }
        match character {
            '<' => angle_depth += 1,
            '>' => angle_depth = angle_depth.saturating_sub(1),
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
    }
    let member_pointer = member_pointer?;
    let prefix = ty[..member_pointer].trim_end();
    let class_start = prefix
        .char_indices()
        .rev()
        .find_map(|(index, character)| character.is_whitespace().then_some(index + 1))
        .unwrap_or(0);
    let member_type = prefix[..class_start].trim();
    let class_name = prefix[class_start..].trim();
    if member_type.is_empty() || class_name.is_empty() {
        return None;
    }

    let pointer_qualifiers = ty[member_pointer + "::*".len()..].trim();
    pointer_qualifiers
        .split_whitespace()
        .all(|qualifier| matches!(qualifier, "const" | "volatile"))
        .then_some((member_type, class_name, pointer_qualifiers))
}

fn cpp_pointer_type_parts(ty: &str) -> Option<(&str, &str)> {
    let (mut angle_depth, mut paren_depth, mut bracket_depth) = (0usize, 0usize, 0usize);
    let mut pointer = None;
    for (index, character) in ty.char_indices() {
        match character {
            '<' => angle_depth += 1,
            '>' => angle_depth = angle_depth.saturating_sub(1),
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '*' if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 => {
                pointer = Some(index);
            }
            _ => {}
        }
    }
    let pointer = pointer?;
    let pointed_to = ty[..pointer].trim_end();
    if pointed_to.ends_with(':') {
        return None;
    }
    let qualifiers = ty[pointer + 1..].trim();
    qualifiers
        .split_whitespace()
        .all(|qualifier| matches!(qualifier, "const" | "volatile"))
        .then_some((pointed_to, qualifiers))
}

fn cpp_reference_candidates(expression: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut current = String::new();
    let mut chars = expression.chars().peekable();
    while let Some(character) = chars.next() {
        if character.is_ascii_alphanumeric() || character == '_' {
            current.push(character);
        } else if character == ':' && chars.peek() == Some(&':') {
            chars.next();
            current.push_str("::");
        } else if !current.is_empty() {
            candidates.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        candidates.push(current);
    }
    candidates.reverse();
    candidates
}

fn c_expression_identifier_ranges(expression: &str) -> Vec<(usize, usize)> {
    let bytes = expression.as_bytes();
    let mut ranges = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if let Some(end) = expression_literal_end(bytes, cursor) {
            cursor = end;
            continue;
        }
        if bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_' {
            let start = cursor;
            cursor += 1;
            while cursor < bytes.len()
                && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_')
            {
                cursor += 1;
            }
            ranges.push((start, cursor));
        } else {
            cursor += 1;
        }
    }
    ranges
}

fn expression_literal_end(bytes: &[u8], start: usize) -> Option<usize> {
    let quote_start = if matches!(bytes.get(start), Some(b'\'' | b'"')) {
        start
    } else {
        [b"u8".as_slice(), b"u", b"U", b"L"]
            .into_iter()
            .find_map(|prefix| {
                let quote = start.checked_add(prefix.len())?;
                (bytes.get(start..quote) == Some(prefix)
                    && matches!(bytes.get(quote), Some(b'\'' | b'"')))
                .then_some(quote)
            })?
    };
    let quote = bytes[quote_start];
    let mut cursor = quote_start + 1;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'\\' => cursor = (cursor + 2).min(bytes.len()),
            byte if byte == quote => return Some(cursor + 1),
            _ => cursor += 1,
        }
    }
    Some(bytes.len())
}

fn c_signature_type_references(signature: &str) -> Vec<crate::autodoc::SignatureTypeReference> {
    let Some(declaration_offset) = signature.find(' ').map(|index| index + 1) else {
        return Vec::new();
    };
    let declaration = &signature[declaration_offset..];
    let Some(open) = declaration.find('(') else {
        return Vec::new();
    };

    let mut depth = 0usize;
    let mut close = None;
    for (offset, character) in declaration[open + 1..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' if depth == 0 => {
                close = Some(open + 1 + offset);
                break;
            }
            ')' => depth -= 1,
            _ => {}
        }
    }
    let Some(close) = close else {
        return Vec::new();
    };

    let mut references = Vec::new();
    let mut return_type_tokens = c_expression_identifier_ranges(&declaration[..open]);
    return_type_tokens.pop();
    for (start, end) in return_type_tokens {
        references.push(crate::autodoc::SignatureTypeReference {
            start: declaration_offset + start,
            end: declaration_offset + end,
            target: declaration[start..end].to_string(),
            reftype: "type".to_string(),
        });
    }

    let parameters = &declaration[open + 1..close];
    let mut parameter_start = 0;
    let mut depth = 0usize;
    for (index, character) in parameters.char_indices() {
        match character {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                append_c_parameter_type_references(
                    &parameters[parameter_start..index],
                    declaration_offset + open + 1 + parameter_start,
                    &mut references,
                );
                parameter_start = index + 1;
            }
            _ => {}
        }
    }
    append_c_parameter_type_references(
        &parameters[parameter_start..],
        declaration_offset + open + 1 + parameter_start,
        &mut references,
    );
    references
}

fn append_c_parameter_type_references(
    parameter: &str,
    offset: usize,
    references: &mut Vec<crate::autodoc::SignatureTypeReference>,
) {
    let mut tokens = c_expression_identifier_ranges(parameter);
    if tokens.len() > 1 {
        tokens.pop();
    }
    for (start, end) in tokens {
        references.push(crate::autodoc::SignatureTypeReference {
            start: offset + start,
            end: offset + end,
            target: parameter[start..end].to_string(),
            reftype: "type".to_string(),
        });
    }
}

fn cpp_template_parameter_type_reference(
    tree: &Doctree,
    node_id: NodeId,
    signature: &str,
) -> Option<(usize, usize, String)> {
    let (objtype, declaration) = signature.split_once(' ')?;
    if !matches!(objtype, "cpp:var" | "cpp:member") {
        return None;
    }
    let tokens = declaration.split_whitespace().collect::<Vec<_>>();
    if tokens.len() < 2 {
        return None;
    }
    let type_name = tokens[..tokens.len() - 1].iter().find_map(|token| {
        let name = token.trim_matches(['*', '&']);
        (!matches!(
            name,
            "const"
                | "volatile"
                | "typename"
                | "class"
                | "struct"
                | "enum"
                | "signed"
                | "unsigned"
                | "short"
                | "long"
                | "int"
                | "char"
                | "float"
                | "double"
                | "void"
                | "auto"
        ) && !name.is_empty())
        .then_some(name)
    })?;
    let scope = cpp_parent_scope(tree, node_id).join("::");
    if scope.is_empty() {
        return None;
    }
    let start = signature.find(type_name)?;
    Some((
        start,
        start + type_name.len(),
        format!("{scope}::{type_name}"),
    ))
}

fn cpp_template_introduction_parameter_references(signature: &str) -> Vec<(usize, usize)> {
    let Some(opening_brace) = signature.find('{') else {
        return Vec::new();
    };
    let Some(closing_brace) = signature[opening_brace + 1..]
        .find('}')
        .map(|offset| opening_brace + 1 + offset)
    else {
        return Vec::new();
    };
    let parameters = signature[opening_brace + 1..closing_brace]
        .split(',')
        .map(str::trim)
        .filter(|parameter| !parameter.is_empty())
        .collect::<Vec<_>>();
    if parameters.is_empty() {
        return Vec::new();
    }
    let Some(opening_paren) = signature[closing_brace + 1..]
        .find('(')
        .map(|offset| closing_brace + 1 + offset)
    else {
        return Vec::new();
    };
    let Some(closing_paren) = signature[opening_paren + 1..]
        .find(')')
        .map(|offset| opening_paren + 1 + offset)
    else {
        return Vec::new();
    };
    let declaration_parameters = &signature[opening_paren + 1..closing_paren];
    let mut references = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    for (offset, character) in declaration_parameters
        .char_indices()
        .chain(std::iter::once((declaration_parameters.len(), ',')))
    {
        match character {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let parameter = &declaration_parameters[start..offset];
                let mut identifiers = c_expression_identifier_ranges(parameter);
                if identifiers.len() > 1 {
                    identifiers.pop();
                }
                for (identifier_start, identifier_end) in identifiers {
                    if parameters
                        .iter()
                        .any(|name| *name == &parameter[identifier_start..identifier_end])
                    {
                        let absolute_start = opening_paren + 1 + start + identifier_start;
                        references.push((
                            absolute_start,
                            absolute_start + identifier_end - identifier_start,
                        ));
                    }
                }
                start = offset + character.len_utf8();
            }
            _ => {}
        }
    }
    references
}

fn cpp_template_declaration_parameter_references(signature: &str) -> Vec<(usize, usize)> {
    let names = crate::domains::cpp_template_parameter_names(signature);
    if names.is_empty() {
        return Vec::new();
    }
    let Some(template_start) = signature.find("template") else {
        return Vec::new();
    };
    let Some(open_angle) = signature[template_start..]
        .find('<')
        .map(|offset| template_start + offset)
    else {
        return Vec::new();
    };
    let mut depth = 1usize;
    let mut close_angle = None;
    for (offset, character) in signature[open_angle + 1..].char_indices() {
        match character {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    close_angle = Some(open_angle + 1 + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close_angle) = close_angle else {
        return Vec::new();
    };
    let declaration = &signature[close_angle + 1..];
    c_expression_identifier_ranges(declaration)
        .into_iter()
        .filter_map(|(start, end)| {
            names
                .iter()
                .any(|name| name == &declaration[start..end])
                .then_some((close_angle + 1 + start, close_angle + 1 + end))
        })
        .collect()
}

fn cpp_template_introduction_signature_reference(
    signature: &str,
) -> Option<(usize, usize, String)> {
    let opening_brace = signature.find('{')?;
    let prefix = signature[..opening_brace].trim_end();
    let token_start = prefix
        .rfind(char::is_whitespace)
        .map_or(0, |index| index + 1);
    let concept = &prefix[token_start..];
    let concept_end = concept.find('<').unwrap_or(concept.len());
    let target = concept[..concept_end].trim();
    let name_start = target.rfind("::").map_or(0, |index| index + 2);
    if target.is_empty() || name_start >= target.len() {
        return None;
    }
    Some((
        token_start + name_start,
        token_start + concept_end,
        target.to_string(),
    ))
}

fn apply_python_docfield_transform(tree: &mut Doctree) {
    fn text_content(tree: &Doctree, root: NodeId) -> String {
        let mut text = String::new();
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            let node = tree.node(id);
            if let NodeKind::Text(value) = &node.kind {
                text.push_str(value);
            }
            pending.extend(node.children.iter().rev().copied());
        }
        text
    }

    fn move_children(tree: &mut Doctree, source: NodeId, destination: NodeId) {
        let children = tree.node(source).children.clone();
        for child in children {
            tree.detach(child);
            tree.node_mut(child).parent = Some(destination);
            tree.node_mut(destination).children.push(child);
        }
    }

    fn set_field_name(tree: &mut Doctree, field_name: NodeId, value: &str) {
        for child in tree.node(field_name).children.clone() {
            tree.detach(child);
        }
        tree.append(field_name, NodeKind::Text(value.to_string()));
    }

    fn append_python_type_text(tree: &mut Doctree, parent: NodeId, text: &str) {
        let mut cursor = 0;
        while cursor < text.len() {
            let character = text[cursor..].chars().next().unwrap();
            if character.is_ascii_alphabetic() || character == '_' {
                let start = cursor;
                cursor += character.len_utf8();
                while cursor < text.len() {
                    let next = text[cursor..].chars().next().unwrap();
                    if next.is_ascii_alphanumeric()
                        || next == '_'
                        || (next == '.'
                        && text[cursor + next.len_utf8()..].chars().next().is_some_and(
                            |after_dot| after_dot.is_ascii_alphanumeric() || after_dot == '_',
                        ))
                    {
                        cursor += next.len_utf8();
                    } else {
                        break;
                    }
                }
                let name = &text[start..cursor];
                if matches!(name, "or" | "and" | "None") {
                    tree.append(parent, NodeKind::Text(name.to_string()));
                } else {
                    let xref = tree.append(
                        parent,
                        NodeKind::PendingXref {
                            reftype: "class".into(),
                            reftarget: name.to_string(),
                            refdoc: String::new(),
                            refdomain: "py".into(),
                            refprogram: None,
                            refexplicit: false,
                            warn_missing: true,
                        },
                    );
                    tree.append(xref, NodeKind::Text(name.to_string()));
                }
            } else {
                let end = cursor + character.len_utf8();
                tree.append(parent, NodeKind::Text(text[cursor..end].to_string()));
                cursor = end;
            }
        }
    }

    fn replace_type_field_body(tree: &mut Doctree, body: NodeId, text: &str) {
        for child in tree.node(body).children.clone() {
            tree.detach(child);
        }
        let paragraph = tree.append(body, NodeKind::Paragraph);
        append_python_type_text(tree, paragraph, text);
    }

    let field_lists = (0..tree.nodes_len())
        .filter(|&id| {
            let parent = tree.node(id).parent;
            matches!(tree.node(id).kind, NodeKind::FieldList)
                && parent.is_some_and(|parent_id| {
                    matches!(
                        &tree.node(parent_id).kind,
                        NodeKind::ObjectDescription { classes, .. }
                            if classes.split_whitespace().any(|class| class == "py")
                    )
                })
        })
        .collect::<Vec<_>>();

    for field_list in field_lists {
        let original_fields = tree.node(field_list).children.clone();
        let type_fields = original_fields
            .iter()
            .filter_map(|&field| {
                let children = &tree.node(field).children;
                let (&name_id, &body_id) = (children.first()?, children.get(1)?);
                if !matches!(tree.node(name_id).kind, NodeKind::FieldName)
                    || !matches!(tree.node(body_id).kind, NodeKind::FieldBody)
                {
                    return None;
                }
                let parts = text_content(tree, name_id)
                    .split_whitespace()
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                if parts.len() != 2 || parts[0] != "type" {
                    return None;
                }
                Some((
                    field,
                    parts[1].clone(),
                    text_content(tree, body_id).trim().to_string(),
                    body_id,
                ))
            })
            .collect::<Vec<_>>();
        let type_fields_by_argument = type_fields
            .iter()
            .map(|(field, argument, value, _)| (argument.clone(), (*field, value.clone())))
            .collect::<std::collections::HashMap<_, _>>();
        let parent = tree.node(field_list).parent;
        let is_python_type_alias = parent.is_some_and(|parent_id| {
            matches!(
                &tree.node(parent_id).kind,
                NodeKind::ObjectDescription { classes, .. }
                    if classes.split_whitespace().any(|class| class == "py")
                        && classes.split_whitespace().any(|class| class == "type")
            )
        });
        let canonical_field = if is_python_type_alias {
            original_fields.iter().find_map(|&field| {
                let children = &tree.node(field).children;
                let (&name_id, &body_id) = (children.first()?, children.get(1)?);
                if !matches!(tree.node(name_id).kind, NodeKind::FieldName)
                    || !matches!(tree.node(body_id).kind, NodeKind::FieldBody)
                    || text_content(tree, name_id).trim() != "canonical"
                {
                    return None;
                }
                let canonical = text_content(tree, body_id).trim().to_string();
                (!canonical.is_empty()).then_some((field, canonical))
            })
        } else {
            None
        };
        if let (Some(parent_id), Some((_, canonical))) = (parent, canonical_field.as_ref())
            && let NodeKind::ObjectDescription { sig_text, .. } = &mut tree.node_mut(parent_id).kind
        {
            sig_text.push_str(" = ");
            sig_text.push_str(canonical);
        }

        let parameters = original_fields
            .iter()
            .filter_map(|&field| {
                let children = &tree.node(field).children;
                let (&name_id, &body_id) = (children.first()?, children.get(1)?);
                if !matches!(tree.node(name_id).kind, NodeKind::FieldName)
                    || !matches!(tree.node(body_id).kind, NodeKind::FieldBody)
                {
                    return None;
                }
                let name = text_content(tree, name_id);
                let parts = name.split_whitespace().collect::<Vec<_>>();
                let field_kind = *parts.first()?;
                if !matches!(
                    field_kind,
                    "param" | "parameter" | "arg" | "argument" | "keyword" | "kwarg" | "kwparam"
                ) {
                    return None;
                }
                let (field_type, argument) = match parts.as_slice() {
                    [_, argument] => (None, (*argument).to_string()),
                    [_, field_type, argument] => {
                        (Some((*field_type).to_string()), (*argument).to_string())
                    }
                    _ => return None,
                };
                let field_type = field_type.or_else(|| {
                    type_fields_by_argument
                        .get(&argument)
                        .map(|(_, value)| value.clone())
                });
                Some((field, argument, field_type, body_id))
            })
            .collect::<Vec<_>>();
        let merged_type_fields = parameters
            .iter()
            .filter_map(|(_, argument, _, _)| {
                type_fields_by_argument
                    .get(argument)
                    .map(|(field, _)| *field)
            })
            .collect::<std::collections::HashSet<_>>();
        let raised_exceptions = original_fields
            .iter()
            .filter_map(|&field| {
                let children = &tree.node(field).children;
                let (&name_id, &body_id) = (children.first()?, children.get(1)?);
                if !matches!(tree.node(name_id).kind, NodeKind::FieldName)
                    || !matches!(tree.node(body_id).kind, NodeKind::FieldBody)
                {
                    return None;
                }
                let parts = text_content(tree, name_id)
                    .split_whitespace()
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                if !matches!(
                    parts.first().map(String::as_str),
                    Some("raise" | "raises" | "exception")
                ) || parts.len() != 2
                {
                    return None;
                }
                Some((field, parts[1].clone(), body_id))
            })
            .collect::<Vec<_>>();
        let raised_exception_ids = raised_exceptions
            .iter()
            .map(|(field, _, _)| *field)
            .collect::<std::collections::HashSet<_>>();

        let parameter_list = if parameters.is_empty() {
            None
        } else {
            let field = tree.append(field_list, NodeKind::Field);
            let field_name = tree.append(field, NodeKind::FieldName);
            tree.append(field_name, NodeKind::Text("Parameters:".into()));
            let body = tree.append(field, NodeKind::FieldBody);
            let bullet_list = tree.append(body, NodeKind::BulletList { bullet: '-' });

            for (_, argument, field_type, source_body) in &parameters {
                let item = tree.append(bullet_list, NodeKind::ListItem);
                let paragraph = tree.append(item, NodeKind::Paragraph);
                let strong = tree.append(paragraph, NodeKind::Strong);
                tree.append(strong, NodeKind::Text(argument.clone()));
                if let Some(field_type) = field_type {
                    tree.append(paragraph, NodeKind::Text(" (".into()));
                    append_python_type_text(tree, paragraph, field_type);
                    tree.append(paragraph, NodeKind::Text(")".into()));
                }
                tree.append(paragraph, NodeKind::Text(" -- ".into()));

                let source_children = tree.node(*source_body).children.clone();
                if source_children.len() == 1
                    && matches!(tree.node(source_children[0]).kind, NodeKind::Paragraph)
                {
                    move_children(tree, source_children[0], paragraph);
                } else {
                    for child in source_children {
                        tree.detach(child);
                        tree.node_mut(child).parent = Some(item);
                        tree.node_mut(item).children.push(child);
                    }
                }
            }
            Some(field)
        };

        let raises_list = if raised_exceptions.is_empty() {
            None
        } else {
            let field = tree.append(field_list, NodeKind::Field);
            let field_name = tree.append(field, NodeKind::FieldName);
            tree.append(field_name, NodeKind::Text("Raises:".into()));
            let body = tree.append(field, NodeKind::FieldBody);
            let bullet_list = tree.append(body, NodeKind::BulletList { bullet: '-' });

            for (_, exception, source_body) in &raised_exceptions {
                let item = tree.append(bullet_list, NodeKind::ListItem);
                let paragraph = tree.append(item, NodeKind::Paragraph);
                let xref = tree.append(
                    paragraph,
                    NodeKind::PendingXref {
                        reftype: "exc".into(),
                        reftarget: exception.clone(),
                        refdoc: String::new(),
                        refdomain: "py".into(),
                        refprogram: None,
                        refexplicit: false,
                        warn_missing: true,
                    },
                );
                let strong = tree.append(xref, NodeKind::Strong);
                tree.append(strong, NodeKind::Text(exception.clone()));
                tree.append(paragraph, NodeKind::Text(" – ".into()));

                let source_children = tree.node(*source_body).children.clone();
                if source_children.len() == 1
                    && matches!(tree.node(source_children[0]).kind, NodeKind::Paragraph)
                {
                    move_children(tree, source_children[0], paragraph);
                } else {
                    for child in source_children {
                        tree.detach(child);
                        tree.node_mut(child).parent = Some(item);
                        tree.node_mut(item).children.push(child);
                    }
                }
            }
            Some(field)
        };

        let parameter_ids = parameters
            .iter()
            .map(|(field, _, _, _)| *field)
            .collect::<std::collections::HashSet<_>>();
        let mut ordered_fields =
            Vec::with_capacity(original_fields.len() - parameter_ids.len() + 1);
        let mut inserted_parameters = false;
        let mut inserted_raises = false;
        for field in original_fields {
            if let Some((canonical_id, _)) = &canonical_field
                && *canonical_id == field
            {
                tree.detach(field);
                continue;
            }
            if raised_exception_ids.contains(&field) {
                if !inserted_raises {
                    ordered_fields.push(raises_list.expect("raised exceptions have a group"));
                    inserted_raises = true;
                }
                tree.detach(field);
                continue;
            }
            if parameter_ids.contains(&field) {
                if !inserted_parameters {
                    ordered_fields.push(parameter_list.expect("parameter fields have a group"));
                    inserted_parameters = true;
                }
                tree.detach(field);
                continue;
            }
            if merged_type_fields.contains(&field) {
                tree.detach(field);
                continue;
            }
            if let Some(&field_name) = tree.node(field).children.first()
                && matches!(tree.node(field_name).kind, NodeKind::FieldName)
            {
                match text_content(tree, field_name).trim() {
                    "return" | "returns" => set_field_name(tree, field_name, "Returns:"),
                    "rtype" => {
                        set_field_name(tree, field_name, "Return type:");
                        if let Some(&body) = tree.node(field).children.get(1) {
                            let value = text_content(tree, body).trim().to_string();
                            replace_type_field_body(tree, body, &value);
                        }
                    }
                    field_name if field_name.starts_with("type ") => {
                        if let Some(&body) = tree.node(field).children.get(1) {
                            let value = text_content(tree, body).trim().to_string();
                            replace_type_field_body(tree, body, &value);
                        }
                    }
                    _ => {}
                }
            }
            ordered_fields.push(field);
        }
        tree.node_mut(field_list).children = ordered_fields;
        if tree.node(field_list).children.is_empty() {
            tree.detach(field_list);
        }
    }
}

fn apply_rst_directive_option_type(tree: &mut Doctree) {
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

    let options = (0..tree.nodes_len())
        .filter(|&node_id| {
            matches!(
                &tree.node(node_id).kind,
                NodeKind::ObjectDescription { classes, .. } if classes == "rst directive:option"
            )
        })
        .collect::<Vec<_>>();

    for option in options {
        let field_lists = tree
            .node(option)
            .children
            .iter()
            .copied()
            .filter(|&child| matches!(tree.node(child).kind, NodeKind::FieldList))
            .collect::<Vec<_>>();
        for field_list in field_lists {
            for field in tree.node(field_list).children.clone() {
                let children = &tree.node(field).children;
                let (Some(&name), Some(&body)) = (children.first(), children.get(1)) else {
                    continue;
                };
                if !matches!(tree.node(name).kind, NodeKind::FieldName)
                    || text_content(tree, name).trim() != "type"
                {
                    continue;
                }
                let type_text = text_content(tree, body);
                let type_text = type_text.trim();
                if type_text.is_empty() {
                    continue;
                }

                let suffix = format!(" ({type_text})");
                if let NodeKind::ObjectDescription { sig_text, .. } =
                    &mut tree.node_mut(option).kind
                    && !sig_text.ends_with(&suffix)
                {
                    sig_text.push_str(&suffix);
                }
                tree.detach(field);
            }
            if tree.node(field_list).children.is_empty() {
                tree.detach(field_list);
            }
        }
    }
}

fn apply_c_family_docfield_transform(tree: &mut Doctree) {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum Group {
        Parameters,
        Throws,
        ReturnValues,
        TemplateParameters,
    }

    struct GroupItem {
        name: String,
        body: usize,
    }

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

    fn set_field_name(tree: &mut Doctree, field_name: usize, value: &str) {
        for child in tree.node(field_name).children.clone() {
            tree.detach(child);
        }
        tree.append(field_name, NodeKind::Text(value.to_string()));
    }

    fn move_field_body(tree: &mut Doctree, body: usize, item: usize, paragraph: usize) {
        let children = tree.node(body).children.clone();
        if children.len() == 1 && matches!(tree.node(children[0]).kind, NodeKind::Paragraph) {
            for child in tree.node(children[0]).children.clone() {
                tree.detach(child);
                tree.node_mut(child).parent = Some(paragraph);
                tree.node_mut(paragraph).children.push(child);
            }
        } else {
            for child in children {
                tree.detach(child);
                tree.node_mut(child).parent = Some(item);
                tree.node_mut(item).children.push(child);
            }
        }
    }

    let field_lists = (0..tree.nodes_len())
        .filter(|&node_id| {
            let Some(parent_id) = tree.node(node_id).parent else {
                return false;
            };
            if !matches!(tree.node(node_id).kind, NodeKind::FieldList) {
                return false;
            }
            matches!(
                &tree.node(parent_id).kind,
                NodeKind::ObjectDescription { classes, .. }
                    if classes.split_whitespace().any(|class| matches!(class, "c" | "cpp"))
            )
        })
        .collect::<Vec<_>>();

    for field_list in field_lists {
        let parent = tree
            .node(field_list)
            .parent
            .expect("field list has a parent");
        let (domain, object_type) = match &tree.node(parent).kind {
            NodeKind::ObjectDescription { classes, .. } => {
                let mut classes = classes.split_whitespace();
                let domain = classes
                    .find(|class| matches!(*class, "c" | "cpp"))
                    .unwrap_or_default();
                let object_type = classes.last().unwrap_or_default();
                (domain, object_type)
            }
            _ => continue,
        };
        let is_function = matches!(object_type, "function" | "macro");
        let original_fields = tree.node(field_list).children.clone();
        let mut groups = HashMap::<Group, Vec<GroupItem>>::new();
        let mut field_groups = HashMap::<usize, Group>::new();
        let mut renamed_fields = Vec::<(usize, String)>::new();

        for &field in &original_fields {
            let children = &tree.node(field).children;
            let (Some(&name_id), Some(&body_id)) = (children.first(), children.get(1)) else {
                continue;
            };
            if !matches!(tree.node(name_id).kind, NodeKind::FieldName)
                || !matches!(tree.node(body_id).kind, NodeKind::FieldBody)
            {
                continue;
            }
            let parts = text_content(tree, name_id)
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>();
            let Some(field_kind) = parts.first().map(String::as_str) else {
                continue;
            };
            let (group, item_name) = match field_kind {
                "param" | "parameter" | "arg" | "argument" if is_function => {
                    (Group::Parameters, parts[1..].join(" "))
                }
                "throws" | "throw" | "exception" if domain == "cpp" && is_function => {
                    (Group::Throws, parts[1..].join(" "))
                }
                "retval" | "retvals" if is_function => (Group::ReturnValues, parts[1..].join(" ")),
                "tparam" if domain == "cpp" => (Group::TemplateParameters, parts[1..].join(" ")),
                "template" if domain == "cpp" && parts.get(1).is_some_and(|p| p == "parameter") => {
                    (Group::TemplateParameters, parts[2..].join(" "))
                }
                "return" | "returns" if is_function => {
                    renamed_fields.push((name_id, "Returns".to_string()));
                    continue;
                }
                "rtype" if domain == "c" && is_function => {
                    renamed_fields.push((name_id, "Return type".to_string()));
                    continue;
                }
                _ => continue,
            };
            groups.entry(group).or_default().push(GroupItem {
                name: item_name,
                body: body_id,
            });
            field_groups.insert(field, group);
        }

        for (name_id, label) in renamed_fields {
            set_field_name(tree, name_id, &label);
        }

        let labels = [
            (Group::Parameters, "Parameters"),
            (Group::Throws, "Throws"),
            (Group::ReturnValues, "Return values"),
            (Group::TemplateParameters, "Template Parameters"),
        ]
        .into_iter()
        .collect::<HashMap<_, _>>();
        let mut ordered_fields = Vec::with_capacity(original_fields.len());
        let mut inserted_groups = std::collections::HashSet::new();
        for field in original_fields {
            if let Some(&group) = field_groups.get(&field) {
                if inserted_groups.insert(group) {
                    let group_field = tree.append(field_list, NodeKind::Field);
                    let field_name = tree.append(group_field, NodeKind::FieldName);
                    tree.append(field_name, NodeKind::Text(labels[&group].to_string()));
                    let field_body = tree.append(group_field, NodeKind::FieldBody);
                    let bullet_list = tree.append(field_body, NodeKind::BulletList { bullet: '-' });
                    for entry in &groups[&group] {
                        let item = tree.append(bullet_list, NodeKind::ListItem);
                        let paragraph = tree.append(item, NodeKind::Paragraph);
                        if !entry.name.is_empty() {
                            let strong = tree.append(paragraph, NodeKind::Strong);
                            tree.append(strong, NodeKind::Text(entry.name.clone()));
                            if !tree.node(entry.body).children.is_empty() {
                                tree.append(paragraph, NodeKind::Text(" – ".to_string()));
                            }
                        }
                        move_field_body(tree, entry.body, item, paragraph);
                    }
                    ordered_fields.push(group_field);
                }
                tree.detach(field);
            } else {
                ordered_fields.push(field);
            }
        }
        tree.node_mut(field_list).children = ordered_fields;
        if tree.node(field_list).children.is_empty() {
            tree.detach(field_list);
        }
    }
}

fn normalize_source_fragment(fragment: &str) -> String {
    let trimmed = fragment.trim().trim_start_matches('#');
    if let Some((left, right)) = trimmed.split_once('-')
        && let Some(start_str) = left.strip_prefix('L')
        && !start_str.is_empty()
        && start_str.bytes().all(|b| b.is_ascii_digit())
    {
        let end_str = right.strip_prefix('L').unwrap_or(right);
        if !end_str.is_empty() && end_str.bytes().all(|b| b.is_ascii_digit()) {
            return format!("L{start_str}-L{end_str}");
        }
    }
    trimmed.to_string()
}

fn extract_rust_doc_comment(lines: &[&str], decl_line: usize) -> String {
    let mut idx = decl_line;
    while idx > 0 {
        let prev = lines[idx - 1].trim();
        if prev.starts_with("#[") {
            idx -= 1;
            continue;
        }
        break;
    }
    let mut doc_lines = Vec::new();
    while idx > 0 {
        let prev = lines[idx - 1].trim();
        if let Some(after) = prev.strip_prefix("///") {
            doc_lines.push(after.strip_prefix(' ').unwrap_or(after).to_string());
            idx -= 1;
        } else {
            break;
        }
    }
    doc_lines.reverse();
    doc_lines.join("\n")
}

fn rust_visibility_at(lines: &[&str], decl_line: usize) -> crate::source_analysis::Visibility {
    let trimmed = lines.get(decl_line).map_or("", |l| l.trim_start());
    if trimmed.starts_with("pub(") {
        crate::source_analysis::Visibility::Restricted("crate".to_string())
    } else if trimmed.starts_with("pub ") || trimmed == "pub" {
        crate::source_analysis::Visibility::Public
    } else {
        crate::source_analysis::Visibility::Private
    }
}

fn extract_rust_source_snapshot(
    workspace_root: &Path,
    rel_source: &str,
    module_name: &str,
    rust_source: &str,
    include_private: bool,
    include_tests: bool,
) -> AnalysisSnapshot {
    use crate::source_analysis::{
        DeclarationKind, SourceDeclaration, SourceLanguage, SourcePosition, SourceSpan, Visibility,
    };

    let mut snapshot = AnalysisSnapshot::new(
        SourceLanguage::Rust,
        "rust-static-symbols",
        "1",
        workspace_root,
        crate::source_analysis::hash_bytes(rust_source.as_bytes()),
        Vec::new(),
        Vec::new(),
    );

    let lines: Vec<&str> = rust_source.lines().collect();
    let symbols = crate::source_docs::embedded_lsp::rust_document_symbols(rust_source);

    let mut module_docs = Vec::new();
    for line in &lines {
        let trimmed = line.trim();
        if let Some(after) = trimmed.strip_prefix("//!") {
            module_docs.push(after.strip_prefix(' ').unwrap_or(after).to_string());
        } else if !trimmed.is_empty() && !trimmed.starts_with("//") {
            break;
        }
    }
    let mod_span = SourceSpan::new(
        rel_source,
        SourcePosition {
            byte: 0,
            line: 1,
            column: 0,
        },
        Some(SourcePosition {
            byte: rust_source.len(),
            line: lines.len().max(1),
            column: 0,
        }),
    );
    let mut mod_decl = SourceDeclaration::new(
        SourceLanguage::Rust,
        "rust-static-symbols",
        module_name,
        "::",
        DeclarationKind::Module,
        None,
        None,
        module_docs.join("\n"),
        Visibility::Public,
        mod_span,
    );
    mod_decl
        .attributes
        .insert("definition_path".into(), rel_source.to_string());
    mod_decl
        .attributes
        .insert("definition_start_line".into(), "1".into());
    mod_decl
        .attributes
        .insert("definition_end_line".into(), lines.len().max(1).to_string());
    snapshot.declarations.push(mod_decl);

    #[allow(clippy::too_many_arguments)]
    fn visit_symbols(
        symbols: &[serde_json::Value],
        prefix: &str,
        lines: &[&str],
        rel_source: &str,
        include_private: bool,
        include_tests: bool,
        in_trait: bool,
        declarations: &mut Vec<SourceDeclaration>,
    ) {
        for sym in symbols {
            let Some(name) = sym.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let sym_kind = sym
                .get("kind")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let detail = sym
                .get("detail")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(name);
            let is_test = sym
                .get("isTest")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let in_test_mod = sym
                .get("inTestMod")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if (is_test || in_test_mod) && !include_tests {
                continue;
            }
            let start_line = sym
                .pointer("/range/start/line")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as usize;
            let end_line = sym
                .pointer("/range/end/line")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(start_line as u64) as usize;

            if sym_kind == 5 {
                // `impl` block: recurse into methods without emitting the `impl` itself
                // unless methods are public.
                if let Some(children) = sym.get("children").and_then(serde_json::Value::as_array) {
                    let next_prefix = if prefix.is_empty() {
                        name.to_string()
                    } else {
                        format!("{prefix}::{name}")
                    };
                    visit_symbols(
                        children,
                        &next_prefix,
                        lines,
                        rel_source,
                        include_private,
                        include_tests,
                        false,
                        declarations,
                    );
                }
                continue;
            }

            let vis = if in_trait {
                Visibility::Public
            } else {
                rust_visibility_at(lines, start_line)
            };
            if matches!(vis, Visibility::Private) && !include_private && !is_test {
                continue;
            }

            let decl_kind = match sym_kind {
                2 => DeclarationKind::Module,
                6 => DeclarationKind::Method,
                10 => DeclarationKind::Enum,
                11 => DeclarationKind::Trait,
                12 if detail.starts_with("macro_rules!") => DeclarationKind::Macro,
                12 => DeclarationKind::Function,
                14 if detail.contains("static ") => DeclarationKind::Static,
                14 => DeclarationKind::Constant,
                23 => DeclarationKind::Struct,
                26 => DeclarationKind::TypeAlias,
                _ => continue,
            };

            let qualified = if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}::{name}")
            };
            let docs = extract_rust_doc_comment(lines, start_line);
            let span = SourceSpan::new(
                rel_source,
                SourcePosition {
                    byte: 0,
                    line: start_line + 1,
                    column: 0,
                },
                Some(SourcePosition {
                    byte: 0,
                    line: end_line + 1,
                    column: 0,
                }),
            );
            let mut decl = SourceDeclaration::new(
                SourceLanguage::Rust,
                "rust-static-symbols",
                &qualified,
                "::",
                decl_kind,
                Some(detail.to_string()),
                None,
                docs,
                vis,
                span,
            );
            decl.add_alias(name);
            decl.attributes
                .insert("definition_path".into(), rel_source.to_string());
            decl.attributes
                .insert("definition_start_line".into(), (start_line + 1).to_string());
            decl.attributes
                .insert("definition_end_line".into(), (end_line + 1).to_string());
            declarations.push(decl);

            if let Some(children) = sym.get("children").and_then(serde_json::Value::as_array)
                && !children.is_empty()
            {
                visit_symbols(
                    children,
                    &qualified,
                    lines,
                    rel_source,
                    include_private,
                    include_tests,
                    sym_kind == 11,
                    declarations,
                );
            }
        }
    }

    visit_symbols(
        &symbols,
        module_name,
        &lines,
        rel_source,
        include_private,
        include_tests,
        false,
        &mut snapshot.declarations,
    );
    snapshot
}

/// # inline tests
///
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SphinxConfig;
    use crate::source_analysis::{
        DeclarationKind, SourceAnalysisRequest, SourceDeclaration, SourcePosition, SourceSpan,
        Visibility,
    };

    fn make_env() -> BuildEnvironment {
        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
        BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees")
    }

    #[test]
    fn sphinx_docinfo_fields_are_removed_from_rendered_content() {
        let env = make_env();
        let mut tree = env
            .parse_source("guide", ":orphan:\n:tocdepth: 2\n\nGuide\n=====\n\nBody.\n")
            .unwrap();
        let metadata = take_sphinx_docinfo_fields(&mut tree);

        assert_eq!(metadata.get("orphan").map(String::as_str), Some("true"));
        assert_eq!(metadata.get("tocdepth").map(String::as_str), Some("2"));
        assert!(
            tree.node(tree.root())
                .children
                .iter()
                .all(|id| !matches!(&tree.node(*id).kind, NodeKind::FieldList))
        );
    }

    #[test]
    fn cpp_member_ids_keep_initialized_bit_field_names() {
        for (declaration, expected) in [
            ("int compact:3", "_CPPv4N7Storage7compactE"),
            ("int braced:8{42}", "_CPPv4N7Storage6bracedE"),
            (
                "int expression:1 || new int{0}",
                "_CPPv4N7Storage10expressionE",
            ),
        ] {
            assert_eq!(
                cpp_domain_id(declaration, false, Some("Storage")).as_deref(),
                Some(expected),
                "{declaration}"
            );
        }
    }

    #[test]
    fn cpp_expression_v2_encodes_calls_subscripts_and_member_chains() {
        assert_eq!(
            cpp_encode_expression_v2("A(2)").as_deref(),
            Some("cl1AL2EE")
        );
        assert_eq!(cpp_encode_expression_v2("A[2]").as_deref(), Some("ix1AL2E"));
        assert_eq!(
            cpp_encode_expression_v2("a[A[2]]").as_deref(),
            Some("ix1aix1AL2E")
        );
        assert_eq!(
            cpp_encode_expression_v2("a.b.c").as_deref(),
            Some("dtdt1a1b1c")
        );
        assert_eq!(
            cpp_encode_expression_v2("a->b->c").as_deref(),
            Some("ptpt1a1b1c")
        );
        assert_eq!(
            cpp_encode_expression_v2("typeid(T).name").as_deref(),
            Some("dtti1T4nameE")
        );
        assert_eq!(
            cpp_encode_expression_v2("typeid(a + b).name").as_deref(),
            Some("dttepl1a1b4nameE")
        );
        assert_eq!(
            cpp_encode_expression_v2(r#"u8'\U0001F34C'"#).as_deref(),
            Some("c127820")
        );
        assert_eq!(
            cpp_encode_template_argument(r#"a[u8'\U0001F34C']"#).as_deref(),
            Some("Ac127820_1a")
        );
        assert_eq!(
            cpp_encode_expression_v2("operator()()").as_deref(),
            Some("clclE")
        );
        assert_eq!(
            cpp_encode_expression_v2("operator()<int>()").as_deref(),
            Some("clclIiEE")
        );
        assert_eq!(
            cpp_encode_expression_v2("a(b(c, 1 + d...)..., e(f..., g))").as_deref(),
            Some("cl1aspcl1b1cspplL1E1dEcl1esp1f1gEE")
        );
    }

    #[cfg(not(feature = "csl-citeproc"))]
    #[test]
    fn no_csl_fallback_resolves_footbibliography_placeholder() {
        crate::extensions::bibtex::register_parser_components();
        let mut tree = docutilsrs::parse_rst_for_sphinx(
            "See :footcite:t:`1987:nelson`.\n\n.. footbibliography::\n",
            "index",
            docutilsrs::TitlePromotion::Preserve,
            true,
        );

        BuildEnvironment::resolve_bibtex_placeholders_without_csl(&mut tree);

        assert!(!(0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Extension { class_name, .. }
                if matches!(class_name.as_str(), "BibtexCitation" | "BibtexFootBibliography")
        )));
        assert!((0..tree.nodes_len()).any(|id| matches!(
            tree.node(id).kind,
            NodeKind::SystemMessage { ty: "WARNING", .. }
        )));
    }

    #[cfg(not(feature = "csl-citeproc"))]
    #[test]
    fn no_csl_fallback_keeps_cite_empty_invisible() {
        crate::extensions::bibtex::register_parser_components();
        let mut tree = docutilsrs::parse_rst_for_sphinx(
            "Before :cite:empty:`key` after.\n",
            "index",
            docutilsrs::TitlePromotion::Preserve,
            true,
        );

        BuildEnvironment::resolve_bibtex_placeholders_without_csl(&mut tree);

        let text = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Text(value) => Some(value.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert!(text.contains("Before "), "rendered text: {text}");
        assert!(text.contains(" after."), "rendered text: {text}");
        assert!(!text.contains("key"), "rendered text: {text}");
    }

    #[test]
    fn literalinclude_resolves_relative_paths_and_selects_python_objects() {
        let temp = tempfile::tempdir().unwrap();
        let doc_dir = temp.path().join("guide");
        let examples = doc_dir.join("examples");
        std::fs::create_dir_all(&examples).unwrap();
        std::fs::write(
            examples.join("sample.py"),
            "class Wanted:\n    value = 1\n\nclass Other:\n    value = 2\n",
        )
        .unwrap();

        let expanded = expand_rst_literalincludes(
            ".. literalinclude:: examples/sample.py\n   :language: python\n   :pyobject: Wanted\n   :linenos:\n",
            &doc_dir,
            "utf-8",
        );

        assert!(expanded.contains(".. code-block:: python"));
        assert!(expanded.contains(":linenos:"));
        assert!(expanded.contains("class Wanted:"));
        assert!(!expanded.contains("class Other:"));
    }

    #[test]
    fn literalinclude_selects_inclusive_line_ranges() {
        let source = "one\ntwo\nthree\nfour\nfive\n";
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("sample.py");
        std::fs::write(&path, source).unwrap();
        let expanded = expand_rst_literalincludes(
            ".. literalinclude:: sample.py\n   :language: python\n   :lines: 2-3,5\n",
            temp.path(),
            "utf-8",
        );

        assert!(expanded.contains("two\n   three\n   five"), "{expanded}");
    }

    #[test]
    fn literalinclude_line_selection_skips_invalid_and_empty_ranges() {
        let source = "one\ntwo\nthree";
        assert_eq!(
            select_literalinclude_lines(source, " , 0, 3-2, invalid, 99, 2 "),
            "two"
        );
        assert_eq!(
            select_literalinclude_lines(source, "1-2,3"),
            "one\ntwo\nthree"
        );
    }

    #[test]
    fn extract_python_object_includes_decorators_and_stops_at_next_definition() {
        let source =
            "@first\n@second(1)\ndef wanted(value):\n    return value\n\ndef other():\n    pass\n";
        assert_eq!(
            extract_python_object(source, "package.wanted").as_deref(),
            Some("@first\n@second(1)\ndef wanted(value):\n    return value")
        );
        assert_eq!(extract_python_object(source, "missing"), None);
    }

    #[test]
    fn nested_python_method_signatures_strip_receivers() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(
                ".. module:: pkg\n\n.. py:class:: Widget\n\n   .. py:method:: get(self) -> int\n",
            )
            .expect("nested Python method should be expanded");

        assert!(
            expanded.contains(".. py:method:: get() -> int"),
            "{expanded}"
        );
    }

    #[test]
    fn autoattribute_without_module_or_class_context_is_unchanged() {
        let env = make_env();
        assert_eq!(
            env.expand_autoattribute_docs(".. autoattribute:: value\n"),
            None
        );
        assert_eq!(
            env.expand_autoattribute_docs(".. module:: example\n\n.. autoattribute:: value\n"),
            None
        );
    }

    #[test]
    fn autoattribute_expansion_preserves_literal_directives_and_resets_context() {
        let env = make_env();
        let source = concat!(
            ".. module:: example\n\n",
            ".. class:: Thing\n\n",
            "   .. method:: run()\n",
            "      :param value: Input\n\n",
            "   .. code-block:: rst\n\n",
            "      .. method:: literal()\n\n",
            "Outside the class.\n\n",
            ".. method:: orphan()\n",
        );

        let expanded = env
            .expand_autoattribute_docs(source)
            .expect("the class and method declarations should be qualified");

        assert!(expanded.contains(".. py:class:: example.Thing"));
        assert!(expanded.contains("   .. py:method:: run()"));
        assert!(expanded.contains("         :param value: Input"));
        assert!(expanded.contains("      .. method:: literal()"));
        assert!(expanded.contains(".. method:: orphan()"));
        assert!(!expanded.contains(".. py:method:: literal()"));
        assert!(!expanded.contains(".. py:method:: orphan()"));
    }

    #[test]
    fn autoattribute_after_literal_block_is_expanded() {
        let env = make_env();
        let source = concat!(
            ".. module:: sphinx.builders.latex\n\n",
            ".. class:: LaTeXBuilder\n\n",
            "   .. code-block:: text\n\n",
            "      literal content\n\n",
            "   .. autoattribute:: name\n",
        );

        let expanded = env
            .expand_autoattribute_docs(source)
            .expect("the class and attribute should be expanded");

        assert!(expanded.contains(".. py:class:: sphinx.builders.latex.LaTeXBuilder"));
        assert!(expanded.contains(".. py:attribute:: name = 'latex'"));
        assert!(!expanded.contains(".. autoattribute:: name"));

        let tree = env.parse_source("usage/builders/index", &expanded).unwrap();
        assert!((0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::ObjectDescription { ids, .. }
                if ids == "sphinx.builders.latex.LaTeXBuilder.name"
        )));
    }

    #[test]
    fn autoattribute_expansion_qualifies_members_without_class_context() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(concat!(
                ".. module:: pkg.api\n\n",
                ".. method:: Widget.run(value)\n",
                ".. attribute:: Widget.name\n\n",
                ".. autoattribute:: pkg.api.Widget.name\n",
            ))
            .expect("qualified member directives should be normalized");

        assert!(expanded.contains(".. py:method:: pkg.api.Widget.run(value)"));
        assert!(expanded.contains(".. py:attribute:: pkg.api.Widget.name"));
        assert_eq!(
            expanded
                .matches(".. py:attribute:: pkg.api.Widget.name")
                .count(),
            2
        );
    }

    #[test]
    fn autoattribute_expansion_handles_autoclass_and_automethod_aliases() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(concat!(
                ".. module:: pkg.api\n\n",
                ".. autoclass:: Widget\n\n",
                "   .. automethod:: run\n\n",
                "   .. autoattribute::\n\n",
                ".. method:: orphan()\n",
            ))
            .expect("the method alias should be qualified");

        assert!(expanded.contains(".. autoclass:: Widget"));
        assert!(expanded.contains("   .. py:method:: run"));
        assert!(expanded.contains("   .. autoattribute::"));
        assert!(expanded.contains(".. method:: orphan()"));
        assert!(!expanded.contains(".. py:method:: orphan()"));
    }

    #[test]
    fn autoattribute_expansion_strips_class_signatures_from_member_context() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(
                ".. module:: pkg.api\n\n.. autoclass:: Widget(Base)\n\n   .. automethod:: Widget.run\n",
            )
            .expect("autoclass members should be qualified");

        assert!(expanded.contains(".. py:method:: run"), "{expanded}");
        assert!(!expanded.contains(".. py:method:: Widget.run"), "{expanded}");
    }

    #[test]
    fn autoattribute_expansion_qualifies_python_classes_from_currentmodule() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(
                ".. module:: pkg.api\n\n.. py:class:: Widget(Base)\n\n   .. automethod:: Widget.run\n",
            )
            .expect("the Python class should be qualified from currentmodule");

        assert!(
            expanded.contains(".. py:class:: pkg.api.Widget(Base)"),
            "{expanded}"
        );
        assert!(expanded.contains(".. py:method:: run"), "{expanded}");
    }

    #[test]
    fn autoattribute_expansion_qualifies_prefixed_python_members() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(
                ".. module:: pkg.api\n\n.. py:class:: Widget\n\n   .. py:method:: Widget.run()\n",
            )
            .expect("prefixed Python methods should use class context");

        assert!(expanded.contains(".. py:method:: run()"), "{expanded}");
        assert!(!expanded.contains(".. py:method:: Widget.run()"), "{expanded}");
    }

    #[test]
    fn autoattribute_expansion_preserves_multiline_attribute_docs() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(concat!(
                ".. module:: sphinx.domains._index\n\n",
                ".. class:: IndexEntry\n\n",
                "   .. autoattribute:: subtype\n",
            ))
            .expect("the documented attribute should be expanded");

        assert!(expanded.contains(".. py:attribute:: subtype"));
        assert!(expanded.contains("One of:\n\n      ``0``"));
        assert!(expanded.contains("A normal entry."));
    }

    #[test]
    fn autoattribute_expansion_includes_inherited_source_comments() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(
                ".. module:: sphinx.builders.html\n\n.. class:: StandaloneHTMLBuilder\n\n   .. autoattribute:: name\n",
            )
            .expect("the inherited attribute comment should be expanded");

        assert!(expanded.contains(".. py:attribute:: name"));
        assert!(expanded.contains(".. py:class:: sphinx.builders.html.StandaloneHTMLBuilder"));
        assert_eq!(expanded.matches(".. py:attribute::").count(), 1);
        assert!(expanded.contains("The builder's name."));
        assert!(expanded.contains("select builders on the command line."));
        let tree = env.parse_source("standalone-builder", &expanded).unwrap();
        assert!((0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::ObjectDescription { ids, .. }
                if ids == "sphinx.builders.html.StandaloneHTMLBuilder.name"
        )));
    }

    #[test]
    fn markup_api_class_members_are_qualified_without_attribute_docs() {
        let env = make_env();
        let expanded = env
            .expand_autoattribute_docs(
                ".. module:: docutils.parsers.rst\n\n.. class:: Directive\n\n   .. method:: run()\n\n   .. attribute:: name\n\n   .. attribute:: state\n                  state_machine\n\n   .. autoattribute:: required_arguments\n",
            )
            .expect("bare markup API declarations should be qualified");

        assert!(expanded.contains(".. module:: docutils.parsers.rst"));
        assert!(expanded.contains(".. py:class:: docutils.parsers.rst.Directive"));
        assert!(expanded.contains(".. py:method:: run()"));
        assert!(expanded.contains(".. py:attribute:: name"));
        assert!(expanded.contains("                  state_machine"));
        assert!(expanded.contains(".. py:attribute:: required_arguments = 0"));
        let tree = env.parse_source("markupapi", &expanded).unwrap();
        let parsed_ids = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::ObjectDescription {
                    classes,
                    ids,
                    sig_text,
                    ..
                } => Some((classes.clone(), ids.clone(), sig_text.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            (0..tree.nodes_len()).any(|id| matches!(
                &tree.node(id).kind,
                NodeKind::ObjectDescription { ids, .. }
                    if ids == "docutils.parsers.rst.Directive.state_machine"
            )),
            "expanded:\n{expanded}\nparsed IDs: {parsed_ids:?}"
        );

        let tree = env
            .parse_source(
                "extdev/markupapi",
                include_str!("../../sphinx/doc/extdev/markupapi.rst"),
            )
            .unwrap();
        assert!((0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Section { ids, names, .. }
                if ids == "directives" && names == "directives"
        )));
    }

    #[test]
    fn autodoc_member_directives_lower_to_python_domain_objects() {
        let (_temp, mut env) = make_env_with_sphinx_doc_src();
        let source = include_str!("../../sphinx/doc/extdev/appapi.rst");
        let autodoc_expanded = env
            .expand_autodoc(source)
            .expect("appapi autodoc directives should be expanded");
        let expanded = env
            .expand_autoattribute_docs(&autodoc_expanded)
            .expect("appapi autodoc member directives should be lowered");

        assert!(
            expanded.contains(".. py:method:: sphinx.application.Sphinx.add_role("),
            "expanded source:\n{expanded}"
        );
        assert!(
            expanded.contains(".. py:method:: sphinx.application.Sphinx.add_object_type"),
            "expanded source:\n{expanded}"
        );
        assert!(
            expanded.contains(".. py:attribute:: sphinx.application.Sphinx.project"),
            "expanded source:\n{expanded}"
        );
        assert!(
            expanded.contains("Register a new builder."),
            "automethod docstrings should be expanded:\n{expanded}"
        );
        assert!(
            expanded.contains("event: Literal['config-inited']"),
            "{expanded}"
        );
        assert!(
            expanded.contains("True/False as to whether a new environment was created"),
            "autoattribute property docstrings should be expanded:\n{expanded}"
        );
        assert!(
            expanded.contains(".. py:exception:: sphinx.errors.SphinxError"),
            "autoexception directives should retain their Python-domain kind:\n{expanded}"
        );
        assert!(
            expanded.contains(".. py:attribute:: category"),
            "autoattributes inside exceptions should be expanded:\n{expanded}"
        );
        assert!(
            !expanded.contains(".. autoattribute:: category"),
            "autoattributes inside exceptions should not remain generic:\n{expanded}"
        );
        assert!(!expanded.contains(".. automethod:: Sphinx.add_role"));
        assert!(
            expanded.contains(
                ".. py:method:: sphinx.application.Sphinx.connect(event: Literal['config-inited']"
            ),
            "{expanded}"
        );
        assert!(
            expanded.contains("event: Literal['config-inited']"),
            "{expanded}"
        );
        assert!(
            expanded.contains("event: Literal['builder-inited']"),
            "{expanded}"
        );

        let mut tree = env.parse_source("extdev/appapi", &expanded).unwrap();
        env.note_domain_data("extdev/appapi", &expanded);
        env.qualify_python_object_ids(&mut tree, "extdev/appapi");
        assert!(
            (0..tree.nodes_len()).any(|id| matches!(
                &tree.node(id).kind,
                NodeKind::ObjectDescription { classes, sig_text, .. }
                    if classes.split_whitespace().any(|class| class == "method")
                        && sig_text.contains("add_object_type")
            )),
            "expanded source:\n{expanded}"
        );
        let connect_signatures = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::ObjectDescription {
                    classes, sig_text, ..
                } if classes.split_whitespace().any(|class| class == "method")
                    && sig_text.contains("Sphinx.connect") =>
                {
                    Some(sig_text)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(connect_signatures.len(), 1, "{expanded}");
        assert!(connect_signatures[0].contains("Literal['config-inited']"));
        assert!(connect_signatures[0].contains("Literal['builder-inited']"));
        assert!(
            (0..tree.nodes_len()).any(|id| matches!(
                &tree.node(id).kind,
                NodeKind::ObjectDescription { ids, .. }
                    if ids == "sphinx.errors.SphinxError.category"
            )),
            "SphinxError.category should have a qualified Python-domain target"
        );
        let html = docutilsrs::html5_writer::html5(
            &tree,
            &docutilsrs::cli::Html5Options {
                sphinx_compat: true,
                ..Default::default()
            },
            &docutilsrs::cli::CommonOptions::default(),
        );
        assert!(
            html.contains("exception sphinx.errors.SphinxError"),
            "{html}"
        );
        assert!(html.contains("Sphinx.connect("), "{html}");
        assert!(html.matches("Sphinx.connect(").count() >= 20, "{html}");
    }

    #[test]
    fn autodoc_class_members_keep_annotations_defaults_and_property_kinds() {
        let (_temp, env) = make_env_with_sphinx_doc_src();
        let autodoc = env
            .expand_autodoc(".. module:: sphinx.domains\n\n.. autoclass:: Domain\n   :members:\n")
            .expect("Domain members should expand");
        let domain = env
            .expand_autoattribute_docs(&autodoc)
            .expect("Domain member signatures should expand");
        let class_signature = domain
            .lines()
            .find(|line| line.starts_with(".. py:class::"))
            .expect("expanded Domain class signature");
        assert!(
            !class_signature.contains(" -> "),
            "class signatures should not show a constructor return annotation: {class_signature}"
        );
        assert!(
            domain.contains(".. py:attribute:: dangling_warnings: ClassVar[dict[str, str]] = {}"),
            "{domain}"
        );
        let object_description = env
            .expand_autodoc(
                ".. module:: sphinx.directives\n\n.. autoclass:: ObjectDescription\n   :members:\n",
            )
            .expect("ObjectDescription members should expand");
        for attribute in [
            ".. py:attribute:: has_content = True",
            ".. py:attribute:: required_arguments = 1",
            ".. py:attribute:: optional_arguments = 0",
            ".. py:attribute:: final_argument_whitespace = True",
        ] {
            assert!(
                object_description.contains(attribute),
                "{object_description}"
            );
        }
        let domain_tree = env.parse_source("extdev/domainapi", &domain).unwrap();
        assert!(
            (0..domain_tree.nodes_len()).any(|id| matches!(
                &domain_tree.node(id).kind,
                NodeKind::ObjectDescription { ids, .. }
                    if ids == "sphinx.domains.Domain.dangling_warnings"
            )),
            "{}",
            docutilsrs::pseudo_xml(&domain_tree)
        );

        let index_entry = env
            .expand_autodoc(
                ".. module:: sphinx.domains\n\n.. autoclass:: IndexEntry\n   :members:\n",
            )
            .expect("IndexEntry members should expand");
        assert!(
            index_entry.contains(".. py:attribute:: name: str"),
            "{index_entry}"
        );
        assert!(!index_entry.contains("_tuplegetter"), "{index_entry}");

        let index_entry = env
            .expand_autodoc(
                ".. module:: sphinx.domains\n\n.. autoclass:: IndexEntry\n   :members:\n",
            )
            .expect("IndexEntry members should expand");
        assert!(
            index_entry.contains(".. py:attribute:: name: str"),
            "{index_entry}"
        );
        assert!(!index_entry.contains("_tuplegetter"), "{index_entry}");

        let transform = env
            .expand_autodoc(
                ".. module:: sphinx.transforms\n\n.. autoclass:: SphinxTransform\n   :members:\n",
            )
            .expect("SphinxTransform members should expand");
        assert!(
            transform.contains(".. py:property:: app: Sphinx"),
            "{transform}"
        );

        let metadata = env
            .expand_autodoc(
                ".. module:: sphinx.util.typing\n\n.. autoclass:: ExtensionMetadata\n   :members:\n",
            )
            .expect("ExtensionMetadata members should expand");
        let metadata_members =
            crate::autodoc_runtime::introspect_class("sphinx.util.typing", "ExtensionMetadata", &[])
                .expect("ExtensionMetadata should be introspected");
        assert!(
            metadata_members
                .members
                .iter()
                .any(|member| member.name == "env_version"),
            "{metadata_members:?}"
        );
        assert!(
            metadata.contains(".. py:attribute:: env_version: int"),
            "{metadata}"
        );
    }

    #[test]
    fn python_attribute_signature_types_resolve_external_xrefs() {
        let mut env = make_env();
        env.py_domain
            .note_object("class", "dict", "api", "dict", "");
        let mut tree = env
            .parse_source("api", ".. py:attribute:: Widget.data: dict[str, str]\n")
            .unwrap();
        env.resolve_signature_references(&mut tree, "api");

        let references = (0..tree.nodes_len())
            .find_map(|id| match &tree.node(id).kind {
                NodeKind::ObjectDescription {
                    classes,
                    signature_references,
                    ..
                } if classes.split_whitespace().any(|class| class == "attribute") => {
                    Some(signature_references)
                }
                _ => None,
            })
            .expect("Python attribute should produce an object description");
        assert!(
            references.iter().any(|reference| reference.uri == "#dict"),
            "{references:?}"
        );
    }

    #[test]
    fn autoclass_member_anchors_do_not_repeat_the_class_name() {
        let (_temp, mut env) = make_env_with_sphinx_doc_src();
        let source = include_str!("../../sphinx/doc/extdev/logging.rst");
        env.read_one_with_source("extdev/logging", source).unwrap();
        let mut tree = env.get_doctree("extdev/logging").unwrap();
        env.resolve_xref_nodes(&mut tree, "extdev/logging");
        let html = docutilsrs::html5_writer::html5(
            &tree,
            &docutilsrs::cli::Html5Options {
                sphinx_compat: true,
                ..Default::default()
            },
            &docutilsrs::cli::CommonOptions::default(),
        );

        assert!(
            html.contains("id=\"sphinx.util.logging.SphinxLoggerAdapter.error\""),
            "{html}"
        );
        assert!(
            !html.contains("SphinxLoggerAdapter.SphinxLoggerAdapter.error"),
            "{html}"
        );
    }

    #[test]
    fn no_index_python_class_members_keep_canonical_anchors() {
        let (_temp, mut env) = make_env_with_sphinx_doc_src();
        let source = include_str!("../../sphinx/doc/extdev/appapi.rst");
        env.read_one_with_source("extdev/appapi", source).unwrap();
        let mut tree = env.get_doctree("extdev/appapi").unwrap();
        env.resolve_xref_nodes(&mut tree, "extdev/appapi");
        let html = docutilsrs::html5_writer::html5(
            &tree,
            &docutilsrs::cli::Html5Options {
                sphinx_compat: true,
                ..Default::default()
            },
            &docutilsrs::cli::CommonOptions::default(),
        );

        assert!(
            html.contains("id=\"sphinx.application.Sphinx.emit\""),
            "{html}"
        );
    }

    #[test]
    fn rst_directive_options_are_qualified_by_their_owner() {
        let source = ".. rst:directive:: .. py:function:: name(parameters)\n\n   .. rst:directive:option:: single-line-parameter-list\n";
        let expanded = qualify_rst_directive_options(source)
            .expect("nested directive options should be qualified");

        assert!(
            expanded.contains(".. rst:directive:option:: @py:function@single-line-parameter-list")
        );
    }

    #[test]
    fn rst_directive_option_no_value_is_rendered_in_its_signature() {
        let env = make_env();
        let source = "\
.. rst:directive:option:: @cpp:function@single-line-parameter-list
   :type: no value

   Keeps the parameter list on one line.
";
        let tree = env.parse_source("options", source).unwrap();
        let html = docutilsrs::html5_writer::html5(
            &tree,
            &docutilsrs::cli::Html5Options::default(),
            &docutilsrs::cli::CommonOptions::default(),
        );

        assert!(
            html.contains(":single-line-parameter-list: (no value)"),
            "{html}"
        );
        assert!(!html.contains("<dt>type</dt>"), "{html}");
    }

    #[test]
    fn rst_directive_option_any_type_is_rendered_in_its_signature() {
        let env = make_env();
        let source = "\
.. rst:directive:: confval

   .. rst:directive:option:: type
      :type: text

      Describes the type.
";
        let tree = env.parse_source("options", source).unwrap();
        let html = docutilsrs::html5_writer::html5(
            &tree,
            &docutilsrs::cli::Html5Options::default(),
            &docutilsrs::cli::CommonOptions::default(),
        );

        assert!(html.contains(":type: (text)"), "{html}");
        assert!(!html.contains("<dt>type</dt>"), "{html}");
    }

    fn source_snapshot() -> AnalysisSnapshot {
        let declaration = SourceDeclaration::new(
            SourceLanguage::Rust,
            "test-backend",
            "crate::api::answer",
            "::",
            DeclarationKind::Function,
            Some("answer() -> i32".to_owned()),
            Some("i32".to_owned()),
            "Returns the answer.",
            Visibility::Public,
            SourceSpan::new(
                "src/lib.rs",
                SourcePosition {
                    byte: 0,
                    line: 1,
                    column: 0,
                },
                None,
            ),
        );
        AnalysisSnapshot::new(
            SourceLanguage::Rust,
            "test-backend",
            "1",
            "/tmp/src",
            "hash",
            vec![declaration],
            Vec::new(),
        )
    }

    #[test]
    fn new_env_config_status_unset() {
        let env = make_env();
        assert_eq!(env.config_status, CONFIG_UNSET);
    }

    #[test]
    fn new_env_all_docs_empty() {
        let env = make_env();
        assert!(env.all_docs.is_empty());
    }

    #[test]
    fn parse_source_accepts_builtin_sphinx_roles_but_rejects_unknown_roles() {
        let env = make_env();
        let roles = [
            "class", "confval", "data", "dfn", "doc", "dudir", "dupage", "duref", "durole", "file",
            "mod", "py:mod", "ref", "rst:dir", "term",
        ];
        let source = roles
            .iter()
            .map(|role| format!(":{role}:`target`"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let tree = env.parse_source("roles", &source).unwrap();
        let output = docutilsrs::pseudo_xml(&tree);
        assert!(
            !output.contains("Unknown interpreted text role"),
            "built-in Sphinx roles should not produce unknown-role errors:\n{output}"
        );

        let tree = env
            .parse_source("unknown-role", ":not-a-role:`target`")
            .unwrap();
        let output = docutilsrs::pseudo_xml(&tree);
        assert!(
            output.contains("Unknown interpreted text role") && output.contains("not-a-role"),
            "unknown role should retain its diagnostic:\n{output}"
        );
    }

    #[test]
    fn parse_source_docutils_links_are_opt_in() {
        let source = ":dudir:`contents <table-of-contents>` and :duref:`ref <directives>`";
        let default_tree = make_env().parse_source("refs", source).unwrap();
        let default_links: Vec<_> = (0..default_tree.nodes_len())
            .filter_map(|id| match &default_tree.node(id).kind {
                NodeKind::Reference { name, refuri, .. } => Some((name.clone(), refuri.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(default_links[0].0, "contents");
        assert_eq!(default_links[1].0, "ref");

        let mut raw_config = HashMap::new();
        raw_config.insert(
            "html_show_docutils_links".to_owned(),
            crate::config::ConfigVal::Bool(true),
        );
        let config = SphinxConfig::new(raw_config, HashMap::new());
        let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        let linked_tree = env.parse_source("refs", source).unwrap();
        let links: Vec<_> = (0..linked_tree.nodes_len())
            .filter_map(|id| match &linked_tree.node(id).kind {
                NodeKind::Reference { name, refuri, .. } => Some((name.clone(), refuri.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            links
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            vec!["contents <table-of-contents>", "ref <directives>"]
        );
    }

    #[test]
    fn source_snapshots_feed_domains_and_persist_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let srcdir = dir.path().join("src");
        let doctreedir = dir.path().join("doctrees");
        std::fs::create_dir_all(&srcdir).unwrap();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project.clone(),
            &srcdir,
            &doctreedir,
        );
        let request = SourceAnalysisRequest::new(&srcdir);
        let json_path = srcdir.join("fixture.json");
        std::fs::write(&json_path, b"initial source input").unwrap();
        let mut request = request;
        request.selected.push(json_path.clone());
        let mut snapshot = source_snapshot();
        snapshot.source_root = srcdir.to_string_lossy().into_owned();
        snapshot.source_hash = source_input_hash(&request, SourceLanguage::Rust).unwrap();
        snapshot.set_request_identity(&request);
        env.note_source_snapshot("api", snapshot).unwrap();
        assert_eq!(env.rust_domain.source_objects().len(), 1);
        assert_eq!(env.source_snapshots.len(), 1);
        assert_eq!(env.domaindata["rust"]["backend"], "test-backend");
        assert!(env.source_snapshot_matches_request("api", &request));
        let mut changed_request = request.clone();
        changed_request.include_private = true;
        assert!(!env.source_snapshot_matches_request("api", &changed_request));

        let persisted = env.to_persisted();
        let mut restored =
            BuildEnvironment::new(SphinxConfig::new_defaults(), project, &srcdir, &doctreedir);
        restored.apply_persisted(persisted);
        assert_eq!(restored.rust_domain.source_objects().len(), 1);
        assert!(restored.source_snapshots.contains_key("api"));
        assert!(restored.source_snapshot_matches_request("api", &request));

        std::fs::write(&json_path, b"changed source input").unwrap();
        assert!(!restored.source_snapshot_matches_request("api", &request));

        restored.remove_doc("api");
        assert!(restored.rust_domain.source_objects().is_empty());
        assert!(restored.source_snapshots.is_empty());
    }

    #[test]
    fn source_snapshot_rejects_empty_source_root() {
        let mut env = make_env();
        let mut snapshot = source_snapshot();
        snapshot.source_root.clear();

        let error = env.note_source_snapshot("api", snapshot).unwrap_err();

        match error {
            AnalysisError::InvalidRequest(message) => {
                assert_eq!(message, "source analysis snapshot has an empty source root")
            }
            other => panic!("unexpected analysis error: {other:?}"),
        }
        assert!(env.source_snapshots.is_empty());
    }

    #[test]
    fn source_snapshot_rejects_python_language() {
        let mut env = make_env();
        let mut snapshot = source_snapshot();
        snapshot.language = SourceLanguage::Python;

        let error = env.note_source_snapshot("api", snapshot).unwrap_err();

        match error {
            AnalysisError::InvalidRequest(message) => assert_eq!(
                message,
                "Python snapshots are not registered by the Rust/Lean source domains"
            ),
            other => panic!("unexpected analysis error: {other:?}"),
        }
        assert!(env.source_snapshots.is_empty());
    }

    #[test]
    fn source_snapshot_registers_lean_domain_metadata() {
        let mut env = make_env();
        let snapshot = AnalysisSnapshot::new(
            SourceLanguage::Lean,
            "lean-test",
            "1",
            "/tmp/lean",
            "lean-hash",
            Vec::new(),
            Vec::new(),
        );
        env.note_source_snapshot("lean-api", snapshot).unwrap();
        assert_eq!(env.domaindata["lean"]["backend"], "lean-test");
        assert_eq!(env.domaindata["lean"]["source_hash"], "lean-hash");
    }

    #[test]
    fn read_one_expands_lean_module_source_and_resolves_lean_xrefs_with_matching_anchors() {
        let dir = tempfile::tempdir().unwrap();
        let srcdir = dir.path().join("src");
        let doctreedir = dir.path().join("doctrees");
        std::fs::create_dir_all(&srcdir).unwrap();

        let demo_lean =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/lean/Demo.lean");
        std::fs::copy(&demo_lean, srcdir.join("Demo.lean")).unwrap();

        let api_rst = ".. lean:module:: Demo\n\n   :source: Demo.lean\n";
        let index_rst = "\
Lean Docs
=========

See :lean:thm:`Demo.Arithmetic.add_zero`, :lean:def:`Demo.Arithmetic.add`, :lean:decl:`Demo.Arithmetic.Point`, and :lean:mod:`Demo`.
";
        std::fs::write(srcdir.join("Demo.rst"), api_rst).unwrap();
        std::fs::write(srcdir.join("index.rst"), index_rst).unwrap();

        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let mut env =
            BuildEnvironment::new(SphinxConfig::new_defaults(), project, &srcdir, &doctreedir);
        env.read_one("Demo").unwrap();
        env.read_one("index").unwrap();

        let resolutions = env.resolve_references("index");
        assert_eq!(resolutions.len(), 4);
        for res in &resolutions {
            match res {
                XrefResolution::Resolved { target, .. } => {
                    assert_eq!(target.docname, "Demo");
                }
                XrefResolution::Unresolved { warning, .. } => {
                    panic!("unexpected unresolved Lean xref: {warning}");
                }
            }
        }

        // Verify the rendered HTML `<dt id="...">` matches the resolved anchor exactly!
        let mut demo_tree = env.get_doctree("Demo").unwrap();
        env.resolve_xref_nodes(&mut demo_tree, "Demo");
        let demo_html = docutilsrs::html5_writer::html5(
            &demo_tree,
            &docutilsrs::cli::Html5Options::default(),
            &docutilsrs::cli::CommonOptions::default(),
        );
        let thm_target = match &resolutions[0] {
            XrefResolution::Resolved { target, .. } => target,
            _ => unreachable!(),
        };
        assert!(
            demo_html.contains(&format!(r#"id="{}""#, thm_target.anchor)),
            "expected anchor {} in rendered HTML:\n{demo_html}",
            thm_target.anchor
        );

        // Exercise multiple `.. lean:module::` directives, `:noindex:` option skipping,
        // `self.srcdir` fallback when doc is in a subdir, missing `:source:`, absolute `:source:`,
        // and hand-written `.. lean:theorem::` mixed with `:source:` expansion.
        let sub_dir = srcdir.join("sub");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let extra_lean = srcdir.join("Extra.lean");
        std::fs::write(&extra_lean, "def extraFn : Nat := 7\n").unwrap();
        let multi_rst = format!(
            "\
.. lean:module:: Demo
   :noindex:
   :source: Demo.lean

.. lean:module:: Extra
   :source: {}

.. lean:module:: Missing
   :source: does_not_exist.lean

.. lean:theorem:: ManualExtra

   Hand-written theorem alongside module snapshots.
",
            extra_lean.display()
        );
        std::fs::write(sub_dir.join("multi.rst"), multi_rst).unwrap();
        env.read_one("sub/multi").unwrap();
        use crate::domains::Domain as _;
        assert!(
            env.lean_domain
                .resolve_xref(&env, "index", "def", "Extra.extraFn")
                .is_some()
        );
        assert!(
            env.lean_domain
                .resolve_xref(&env, "index", "thm", "ManualExtra")
                .is_some()
        );
    }

    #[cfg(all(feature = "lsp-source-analysis", unix))]
    #[test]
    fn expand_lean_module_supports_hybrid_lsp_backend_setting() {
        use crate::domains::Domain as _;
        let dir = tempfile::tempdir().unwrap();
        let srcdir = dir.path().join("src");
        let doctreedir = dir.path().join("doctrees");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::write(srcdir.join("Demo.lean"), "def answer : Nat := 42\n").unwrap();
        std::fs::write(
            srcdir.join("api.rst"),
            ".. lean:module:: Demo\n\n   :source: Demo.lean\n",
        )
        .unwrap();
        let fake_lsp = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let mut raw = HashMap::new();
        raw.insert("source_backend".into(), ConfigVal::Str("hybrid".into()));
        raw.insert(
            "source_lsp_sandbox".into(),
            ConfigVal::Str("trusted-local".into()),
        );
        raw.insert(
            "source_lsp_servers".into(),
            ConfigVal::Map(vec![(
                "lean".into(),
                ConfigVal::List(vec![
                    ConfigVal::Str("python3".into()),
                    ConfigVal::Str(fake_lsp.to_string_lossy().into_owned()),
                    ConfigVal::Str("lean-progress".into()),
                ]),
            )]),
        );
        let config = SphinxConfig::new(raw, HashMap::new());
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(config, project, &srcdir, &doctreedir);
        env.read_one("api").unwrap();
        assert!(
            env.lean_domain
                .resolve_xref(&env, "index", "def", "Demo.answer")
                .is_some()
        );
    }

    #[test]
    fn expand_lean_module_handles_abs_srcdir_missing_and_multi_module_merging() {
        let dir = tempfile::tempdir().unwrap();
        let srcdir = dir.path().join("src");
        let doctreedir = dir.path().join("doctrees");
        std::fs::create_dir_all(srcdir.join("sub")).unwrap();
        let abs_lean = dir.path().join("Abs.lean");
        std::fs::write(&abs_lean, "def absFn : Nat := 1\n").unwrap();
        std::fs::write(srcdir.join("FromRoot.lean"), "def rootFn : Nat := 2\n").unwrap();
        std::fs::write(srcdir.join("Empty.lean"), "-- no declarations\n").unwrap();
        let rst = format!(
            ".. lean:module:: Abs\n   :noindex:\n   :source: {}\n\nProse after.\n\n.. lean:module:: FromRoot\n\n   :source: FromRoot.lean\n\n.. lean:module:: Empty\n   :source: Empty.lean\n\n.. lean:module:: Missing\n   :source: does_not_exist.lean",
            abs_lean.display()
        );
        std::fs::write(srcdir.join("sub/multi.rst"), &rst).unwrap();

        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(config, project, &srcdir, &doctreedir);
        env.read_one("sub/multi").unwrap();
        assert!(env.source_snapshots.contains_key("sub/multi"));
    }

    #[test]
    fn expand_lean_module_preserves_trailing_newline_after_prose() {
        let (_tmp, env) = make_env_with_tempdir();
        write_src_file(&env, "Demo.lean", "def answer : Nat := 42\n");
        let source = ".. lean:module:: Demo\n   :source: Demo.lean\n\nFollowing text.\n";

        let (rewritten, _) = env
            .expand_lean_module_directives("index", source)
            .unwrap();
        let rewritten = rewritten.unwrap();

        assert!(rewritten.ends_with('\n'));
        assert!(rewritten.contains("Following text.\n"));
    }

    #[test]
    fn expand_lean_module_respects_file_insertion_setting() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.config
            .set("file_insertion_enabled", ConfigVal::Bool(false));
        let source = ".. lean:module:: Demo\n   :source: module.lean\n";

        let (rewritten, snapshots) = env
            .expand_lean_module_directives("index", source)
            .unwrap();

        assert!(rewritten.unwrap().contains("file insertion disabled."));
        assert!(snapshots.is_empty());
    }

    #[test]
    fn source_snapshot_persists_provider_and_toolchain_metadata() {
        let mut env = make_env();
        let mut snapshot = source_snapshot();
        snapshot.request_identity = "request-id".into();
        snapshot.provider_identity = "provider-id".into();
        snapshot.toolchain = Some("rustc test".into());

        env.note_source_snapshot("api", snapshot).unwrap();

        let metadata = &env.domaindata["rust"];
        assert_eq!(metadata["request_identity"], "request-id");
        assert_eq!(metadata["provider_identity"], "provider-id");
        assert_eq!(metadata["toolchain"], "rustc test");
    }

    #[test]
    fn source_snapshot_omits_empty_optional_cache_metadata() {
        let mut env = make_env();
        let mut snapshot = source_snapshot();
        snapshot.request_identity.clear();
        snapshot.provider_identity.clear();
        snapshot.toolchain = None;

        env.note_source_snapshot("api", snapshot).unwrap();

        let metadata = &env.domaindata["rust"];
        assert!(!metadata.contains_key("request_identity"));
        assert!(!metadata.contains_key("provider_identity"));
        assert!(!metadata.contains_key("toolchain"));
    }

    #[test]
    fn source_snapshot_match_helpers_treat_unknown_docs_as_cache_misses() {
        let directory = tempfile::tempdir().unwrap();
        let json_path = directory.path().join("fixture.json");
        std::fs::write(&json_path, b"source input").unwrap();
        let mut request = SourceAnalysisRequest::new(directory.path());
        request.selected.push(json_path);
        struct FixtureProvider {
            identity: Option<String>,
            fail_preparation: bool,
        }

        impl SourceSnapshotProvider for FixtureProvider {
            fn analyze(
                &self,
                _request: &SourceAnalysisRequest,
            ) -> Result<AnalysisSnapshot, AnalysisError> {
                unreachable!("cache matching must not analyze source")
            }

            fn prepare_for_cache(&self) -> Result<(), AnalysisError> {
                if self.fail_preparation {
                    Err(AnalysisError::InvalidRequest("provider unavailable".into()))
                } else {
                    Ok(())
                }
            }

            fn cache_identity(&self, request: &SourceAnalysisRequest) -> String {
                self.identity
                    .clone()
                    .unwrap_or_else(|| request.cache_identity())
            }
        }

        let provider = FixtureProvider {
            identity: None,
            fail_preparation: false,
        };
        let mut env = make_env();

        assert!(!env.source_snapshot_matches_request("missing", &request));
        assert!(!env.source_snapshot_matches_provider("missing", &provider, &request));

        let mut snapshot = source_snapshot();
        snapshot.source_root = directory.path().to_string_lossy().into_owned();
        snapshot.source_hash = source_input_hash(&request, SourceLanguage::Rust).unwrap();
        snapshot.request_identity = request.cache_identity();
        env.note_source_snapshot("api", snapshot).unwrap();

        assert!(env.source_snapshot_matches_request("api", &request));
        assert!(env.source_snapshot_matches_provider("api", &provider, &request));

        let explicit_identity = "provider-specific".to_string();
        env.source_snapshots
            .get_mut("api")
            .unwrap()
            .provider_identity = explicit_identity.clone();
        let explicit_provider = FixtureProvider {
            identity: Some(explicit_identity.clone()),
            fail_preparation: false,
        };
        assert!(env.source_snapshot_matches_provider("api", &explicit_provider, &request));
        assert!(!env.source_snapshot_matches_provider(
            "api",
            &FixtureProvider {
                identity: Some("different-provider".into()),
                fail_preparation: false,
            },
            &request,
        ));
        assert!(!env.source_snapshot_matches_provider(
            "api",
            &FixtureProvider {
                identity: Some(explicit_identity.clone()),
                fail_preparation: true,
            },
            &request,
        ));

        let snapshot = env.source_snapshots.get_mut("api").unwrap();
        snapshot.provider_identity.clear();
        snapshot.request_identity.clear();
        assert!(!env.source_snapshot_matches_request("api", &request));
        assert!(!env.source_snapshot_matches_provider(
            "api",
            &FixtureProvider {
                identity: Some(String::new()),
                fail_preparation: false,
            },
            &request,
        ));

        let snapshot = env.source_snapshots.get_mut("api").unwrap();
        snapshot.request_identity = request.cache_identity();
        snapshot.source_hash = "different-hash".into();
        assert!(!env.source_snapshot_matches_provider("api", &provider, &request));

        std::fs::remove_file(directory.path().join("fixture.json")).unwrap();
        assert!(!env.source_snapshot_matches_provider("api", &provider, &request));
    }

    #[cfg(feature = "rust-source-analysis")]
    #[test]
    fn provider_cache_identity_preserves_request_identity_and_toolchain_invalidation() {
        use crate::source_analysis::rust::RustdocJsonAnalyzer;

        let fixture_root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/rust");
        let json_path = fixture_root.parent().unwrap().join("rustdoc.json");
        let mut request = SourceAnalysisRequest::new(&fixture_root);
        request.selected.push(json_path);
        let analyzer = RustdocJsonAnalyzer::new(Some("fixture-toolchain-a".into()));
        let mut env = make_env();

        env.analyze_source("api", &analyzer, &request).unwrap();

        let snapshot = env.source_snapshots.get("api").unwrap();
        assert_eq!(snapshot.request_identity, request.cache_identity());
        assert_eq!(
            snapshot.provider_identity,
            analyzer.cache_identity(&request)
        );
        assert_eq!(
            env.domaindata["rust"]["provider_identity"],
            analyzer.cache_identity(&request)
        );
        assert!(env.source_snapshot_matches_request("api", &request));
        assert!(env.source_snapshot_matches_provider("api", &analyzer, &request));
        let changed_toolchain = RustdocJsonAnalyzer::new(Some("fixture-toolchain-b".into()));
        assert!(!env.source_snapshot_matches_provider("api", &changed_toolchain, &request));

        let mut restored = make_env();
        restored.apply_persisted(env.to_persisted());
        assert!(restored.source_snapshot_matches_request("api", &request));
        assert!(restored.source_snapshot_matches_provider("api", &analyzer, &request));
        assert!(!restored.source_snapshot_matches_provider("api", &changed_toolchain, &request));
    }

    #[cfg(all(
        feature = "rust-source-analysis",
        feature = "lsp-source-analysis",
        unix
    ))]
    #[test]
    fn cold_lsp_provider_initializes_identity_before_persisted_cache_match() {
        use crate::source_analysis::SourceLanguage;
        use crate::source_docs::lsp_backend::{LspServerConfig, LspSnapshotProvider};

        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().join("workspace");
        let doctreedir = directory.path().join("doctrees");
        std::fs::create_dir_all(&workspace).unwrap();
        let source = workspace.join("lib.rs");
        std::fs::write(&source, "pub fn answer() -> i32 { 42 }\n").unwrap();
        let fake_server =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/fake_lsp.py");
        let config = LspServerConfig {
            command: vec![
                "python3".into(),
                fake_server.to_string_lossy().into_owned(),
                "symbols".into(),
            ],
            workspace_root: workspace.clone(),
            language: SourceLanguage::Rust,
            request_timeout: std::time::Duration::from_secs(10),
            allow_fallback: false,
            environment: Vec::new(),
            server_environment: Vec::new(),
            max_message_bytes: 1024 * 1024,
        };
        let request = {
            let mut request = SourceAnalysisRequest::new(&workspace);
            request.selected.push(source);
            request
        };
        let project = EnvProject::new(&workspace, &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project.clone(),
            &workspace,
            &doctreedir,
        );
        let original_provider = LspSnapshotProvider::new(config.clone());
        env.analyze_source("api", &original_provider, &request)
            .unwrap();
        let persisted = env.to_persisted();
        let mut restored = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project,
            &workspace,
            &doctreedir,
        );
        restored.apply_persisted(persisted);

        let cold_provider = LspSnapshotProvider::new(config);
        assert!(restored.source_snapshot_matches_provider("api", &cold_provider, &request));
    }

    #[test]
    fn module_directive_assigns_following_section_anchor() {
        let env = make_env();
        let tree = env
            .parse_source(
                "sandbox",
                ".. module:: jinja2.seccomp\n\nSeccomp Filtering API\n~~~~~~~~~~~~~~~~~~~~~\n",
            )
            .unwrap();
        let section = tree
            .node(tree.root())
            .children
            .iter()
            .find(|&&id| matches!(tree.node(id).kind, NodeKind::Section { .. }))
            .copied()
            .expect("section node");
        assert!(match &tree.node(section).kind {
            NodeKind::Section { ids, .. } => ids == "module-jinja2.seccomp",
            _ => false,
        });
    }

    fn section_ids(tree: &Doctree) -> Vec<&str> {
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Section { ids, .. } => Some(ids.as_str()),
                _ => None,
            })
            .collect()
    }

    fn target_ids(tree: &Doctree) -> Vec<&str> {
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Target { ids, .. } => Some(ids.as_str()),
                _ => None,
            })
            .collect()
    }

    fn reference_uris(tree: &Doctree) -> Vec<&str> {
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
                _ => None,
            })
            .collect()
    }

    fn object_ids(tree: &Doctree) -> Vec<&str> {
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::ObjectDescription { ids, .. } => Some(ids.as_str()),
                _ => None,
            })
            .collect()
    }

    fn inline_classes(tree: &Doctree) -> Vec<&str> {
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Inline { classes } => Some(classes.as_str()),
                _ => None,
            })
            .collect()
    }

    fn text_content(tree: &Doctree) -> String {
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn module_directive_preserves_explicit_section_anchor() {
        let env = make_env();
        let tree = env
            .parse_source(
                "builders",
                ".. _builders:\n\nBuilders\n========\n\n.. module:: sphinx.builders\n",
            )
            .unwrap();

        assert!(section_ids(&tree).contains(&"builders"));
        assert!(target_ids(&tree).contains(&"module-sphinx.builders"));
    }

    #[test]
    fn no_index_module_directive_keeps_the_document_title_anchor() {
        let source = include_str!("../../sphinx/doc/development/howtos/setup_extension.rst");
        let mut tree = docutilsrs::parse_rst_for_sphinx(
            source,
            "development/howtos/setup_extension",
            docutilsrs::TitlePromotion::Preserve,
            true,
        );
        apply_module_section_ids(&mut tree, source);

        assert!(section_ids(&tree).contains(&"depend-on-another-extension"));
    }

    #[test]
    fn module_directive_inside_title_section_sets_module_anchor() {
        let source = include_str!("../../sphinx/doc/usage/extensions/imgconverter.rst");
        let mut tree = docutilsrs::parse_rst_for_sphinx(
            source,
            "usage/extensions/imgconverter",
            docutilsrs::TitlePromotion::Preserve,
            true,
        );
        apply_module_section_ids(&mut tree, source);

        assert!(section_ids(&tree).contains(&"module-sphinx.ext.imgconverter"));
    }

    #[test]
    fn nested_module_directives_assign_their_section_anchors() {
        let env = make_env();
        let tree = env
            .parse_source(
                "usage/extensions/math",
                include_str!("../../sphinx/doc/usage/extensions/math.rst"),
            )
            .unwrap();

        for module in [
            "sphinx.ext.imgmath",
            "sphinx.ext.mathjax",
            "sphinxcontrib.jsmath",
        ] {
            let expected = format!("module-{module}");
            assert!(
                section_ids(&tree).contains(&expected.as_str()),
                "missing section id {expected}"
            );
        }
    }

    #[test]
    fn nested_confval_sections_keep_their_heading_anchors() {
        let env = make_env();
        let tree = env
            .parse_source(
                "usage/configuration",
                include_str!("../../sphinx/doc/usage/configuration.rst"),
            )
            .unwrap();

        assert!(section_ids(&tree).contains(&"examples"));
    }

    #[test]
    fn eventapi_module_target_promotes_title_section_and_preserves_alias() {
        let env = make_env();
        let tree = env
            .parse_source(
                "extdev/eventapi",
                include_str!("../../sphinx/doc/extdev/eventapi.rst"),
            )
            .unwrap();
        let section = (0..tree.nodes_len())
            .find(|&id| {
                match &tree.node(id).kind {
                    NodeKind::Section { ids, .. } => ids == "module-sphinx.events",
                    _ => false,
                }
            })
            .expect("module target should anchor the document-title section");

        let target_ids = tree
            .node(section)
            .children
            .iter()
            .filter_map(|&id| match &tree.node(id).kind {
                NodeKind::Target { ids, .. } => Some(ids.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(target_ids.contains(&"event-manager-api"));
    }

    #[test]
    fn module_section_assignment_handles_empty_and_already_assigned_ids() {
        for initial_id in ["", "module-pkg.mod"] {
            let mut tree = Doctree::new_document("api");
            let root = tree.root();
            tree.append(
                root,
                NodeKind::ObjectDescription {
                    classes: "module".into(),
                    ids: String::new(),
                    no_contents_entry: false,
                    sig_text: "module pkg.mod".into(),
                    signature_references: Vec::new(),
                    source_link: None,
                },
            );
            let section = tree.append(
                root,
                NodeKind::Section {
                    ids: initial_id.into(),
                    names: String::new(),
                    classes: String::new(),
                },
            );

            apply_module_section_ids(&mut tree, ".. module:: pkg.mod\n");

            match &tree.node(section).kind {
                NodeKind::Section { ids, .. } => assert_eq!(ids, "module-pkg.mod"),
                _ => panic!("expected the module section"),
            }
            assert!(
                !tree
                    .node(section)
                    .children
                    .iter()
                    .any(|&id| matches!(&tree.node(id).kind, NodeKind::Target { .. }))
            );
        }
    }

    #[test]
    fn py_module_directive_assigns_module_anchor_to_its_section() {
        let env = make_env();
        let tree = env
            .parse_source("api", "API\n===\n\n.. py:module:: pkg.mod\n")
            .unwrap();

        assert!(section_ids(&tree).contains(&"module-pkg.mod"));
    }

    #[test]
    fn python_object_ids_inherit_module_and_class_context() {
        let env = make_env();
        let tree = env
            .parse_source(
                "api",
                ".. py:module:: package.mod\n\n.. py:class:: Widget\n\n   .. py:method:: render(self)\n\n   .. py:attribute:: state\n                      state_machine\n",
            )
            .unwrap();
        let ids = object_ids(&tree);

        assert_eq!(
            ids,
            [
                "package.mod",
                "package.mod.Widget",
                "package.mod.Widget.render",
                "package.mod.Widget.state",
                "package.mod.Widget.state_machine"
            ]
        );
    }

    #[test]
    fn qualified_python_class_preserves_module_context_in_anchor() {
        let env = make_env();
        let tree = env
            .parse_source(
                "usage/extensions/inheritance",
                include_str!("../../sphinx/doc/usage/extensions/inheritance.rst"),
            )
            .unwrap();

        assert!(object_ids(&tree)
            .contains(&"sphinx.ext.inheritance_diagram.sphinx.ext.inheritance_diagram.InheritanceDiagram"));
    }

    #[test]
    fn automodule_docstring_code_block_is_highlighted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("demo.py"),
            "\"\"\"Demo.\n\n.. code-block:: python\n\n   def f():\n       return 1\n\"\"\"\n",
        )
        .unwrap();
        let project = EnvProject::new(dir.path(), &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project,
            dir.path(),
            dir.path().join("doctrees"),
        );

        env.read_one_with_source("index", ".. automodule:: demo\n")
            .unwrap();
        let tree = env.get_doctree("index").unwrap();
        assert!(inline_classes(&tree).contains(&"k"));
    }

    #[test]
    fn expand_autodoc_handles_missing_modules_and_package_modules() {
        let dir = tempfile::tempdir().unwrap();
        let project = EnvProject::new(dir.path(), &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project,
            dir.path(),
            dir.path().join("doctrees"),
        );

        assert!(env.expand_autodoc(".. automodule:: missing\n").is_none());
        assert!(
            env.expand_autodoc(".. autoclass:: missing.Widget\n")
                .is_none()
        );
        assert!(
            env.expand_autodoc(".. autofunction:: missing.run\n")
                .is_none()
        );

        std::fs::create_dir(dir.path().join("package")).unwrap();
        std::fs::write(
            dir.path().join("package/__init__.py"),
            "\"\"\"Package docs.\"\"\"\n\ndef answer():\n    return 42\n",
        )
        .unwrap();
        let expanded = env
            .expand_autodoc(".. automodule:: package\n   :members:\n\n")
            .expect("package automodule should expand");
        assert!(expanded.contains("Package docs."));
    }

    #[test]
    fn expand_autodoc_preserves_directives_when_python_source_is_invalid() {
        let (_tmp, env) = make_env_with_tempdir();
        write_src_file(&env, "autodoc_invalid_fixture.py", "def broken(:\n");

        for directive in [
            ".. automodule:: autodoc_invalid_fixture\n",
            ".. autoclass:: autodoc_invalid_fixture.Widget\n",
            ".. autofunction:: autodoc_invalid_fixture.run\n",
        ] {
            assert_eq!(env.expand_autodoc(directive), None, "{directive}");
        }
    }

    #[test]
    fn expand_autodoc_leaves_empty_targets_unchanged() {
        let env = make_env();

        for directive in [
            ".. automodule::\n",
            ".. autoclass::\n",
            ".. autofunction::\n",
        ] {
            assert_eq!(env.expand_autodoc(directive), None, "{directive}");
        }
    }

    #[test]
    fn expand_autodoc_rejects_empty_class_and_function_targets_in_module_context() {
        let env = make_env();
        let source = concat!(
            ".. currentmodule:: pkg.api\n\n",
            ".. autoclass::\n\n",
            ".. autofunction::\n",
        );

        assert_eq!(env.expand_autodoc(source), None);
    }

    #[test]
    fn expand_autodoc_preserves_unparseable_option_lines() {
        let (_tmp, env) = make_env_with_tempdir();
        write_src_file(
            &env,
            "autodoc_options_fixture.py",
            concat!(
                "\"\"\"Fixture docs.\"\"\"\n\n",
                "class Widget:\n",
                "    \"\"\"Widget docs.\"\"\"\n\n",
                "    def run(self):\n",
                "        \"\"\"Run docs.\"\"\"\n",
                "        pass\n\n",
                "def run():\n",
                "    \"\"\"Standalone docs.\"\"\"\n",
                "    pass\n",
            ),
        );
        let source = concat!(
            ".. automodule:: autodoc_options_fixture\n",
            "   :members:\n",
            "   :broken-module-option\n\n",
            ".. autoclass:: autodoc_options_fixture.Widget\n",
            "   :members:\n\n",
            "   :broken-class-option\n\n",
            ".. autofunction:: autodoc_options_fixture.run\n",
            "   :noindex:\n\n",
            "   not-an-option\n",
        );

        let expanded = env
            .expand_autodoc(source)
            .expect("the valid Python objects should expand");

        assert!(expanded.contains(".. py:module:: autodoc_options_fixture"));
        assert!(expanded.contains(".. py:class:: autodoc_options_fixture.Widget"));
        assert!(expanded.contains(".. py:function:: autodoc_options_fixture.run"));
        assert!(expanded.contains("   :broken-module-option"));
        assert!(expanded.contains("   :broken-class-option"));
        assert!(expanded.contains("   not-an-option"));
    }

    #[test]
    fn expand_autoclass_renders_members_from_the_project_python_root() {
        let workspace = tempfile::tempdir().unwrap();
        let srcdir = workspace.path().join("doc");
        let module_dir = workspace.path().join("sphinx");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::create_dir_all(&module_dir).unwrap();
        std::fs::write(
            module_dir.join("events.py"),
            include_str!("../../sphinx/sphinx/events.py"),
        )
        .unwrap();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project,
            &srcdir,
            workspace.path().join("doctrees"),
        );
        let expanded = env
            .expand_autodoc(
                ".. module:: sphinx.events\n\n.. autoclass:: EventManager\n   :members:\n",
            )
            .expect("autoclass should expand from the project Python root");

        assert!(expanded.contains(".. py:class:: sphinx.events.EventManager"));
        assert!(expanded.contains(".. py:method:: add("));
        assert!(expanded.contains(".. py:method:: connect("));
        assert!(expanded.contains(".. py:method:: emit_firstresult("));
        assert!(!expanded.contains(".. autoclass::"));
    }

    #[test]
    fn expand_autofunction_renders_qualified_function_docs() {
        let workspace = tempfile::tempdir().unwrap();
        let srcdir = workspace.path().join("doc");
        let module_dir = workspace.path().join("sphinx");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::create_dir_all(&module_dir).unwrap();
        std::fs::write(
            module_dir.join("locale.py"),
            include_str!("../../sphinx/sphinx/locale/__init__.py"),
        )
        .unwrap();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project,
            &srcdir,
            workspace.path().join("doctrees"),
        );
        let module_path = env
            .resolve_python_module("sphinx.locale")
            .expect("test module should resolve from the workspace root");
        let function_rst = crate::autodoc::document_function_auto(
            &module_path,
            "sphinx.locale",
            "init",
            "sphinx.locale.init",
            &[],
        )
        .expect("test function should render");
        assert!(function_rst.contains(
            "sphinx.locale.init(locale_dirs: Iterable[str | os.PathLike[str] | None], language: str | None, catalog: str = 'sphinx', namespace: str = 'general') -> tuple[NullTranslations, bool]"
        ));

        let expanded = env
            .expand_autodoc(".. module:: sphinx.locale\n\n.. autofunction:: init\n")
            .expect("autofunction should expand from the project Python root");

        assert!(expanded.contains(
            ".. py:function:: sphinx.locale.init(locale_dirs: Iterable[str | os.PathLike[str] | None], language: str | None, catalog: str = 'sphinx', namespace: str = 'general') -> tuple[NullTranslations, bool]"
        ));
        assert!(expanded.contains("Look for message catalogs"));
        assert!(!expanded.contains(".. autofunction::"));
        for (name, expected) in [
            ("_", "Translation function for messages on documentation"),
            ("__", "Translation function for console messages"),
        ] {
            let alias_rst = crate::autodoc::document_function_auto(
                &module_path,
                "sphinx.locale",
                name,
                &format!("sphinx.locale.{name}"),
                &[],
            )
            .expect("callable alias should be runtime-introspected");
            assert!(alias_rst.contains(expected), "{name}: {alias_rst}");
            assert!(alias_rst.contains("message: str"), "{name}: {alias_rst}");
        }

        let i18n_source = include_str!("../../sphinx/doc/extdev/i18n.rst");
        let qualified_i18n = i18n_source.replace(".. autofunction::", ".. py:autofunction::");
        let expanded_i18n = env
            .expand_autodoc(&qualified_i18n)
            .expect("real i18n API directives should expand");
        assert!(expanded_i18n.contains(
            ".. py:function:: sphinx.locale.init(locale_dirs: Iterable[str | os.PathLike[str] | None]"
        ));
        assert!(!expanded_i18n.contains(".. autofunction::"));

        let tree = env
            .parse_source("extdev/i18n", &expanded_i18n)
            .expect("expanded i18n source should parse");
        let signatures_by_id = (0..tree.nodes_len())
            .filter_map(|node_id| match &tree.node(node_id).kind {
                NodeKind::ObjectDescription { ids, sig_text, .. } => {
                    Some((ids.as_str(), sig_text.as_str()))
                }
                _ => None,
            })
            .collect::<std::collections::HashMap<_, _>>();
        let init_signature = signatures_by_id
            .get("sphinx.locale.init")
            .expect("parsed init directive should have an object node");
        assert!(
            init_signature.contains("Iterable[str | os.PathLike[str] | None]"),
            "signature should be unquoted before HTML rendering: {init_signature}"
        );
    }

    #[test]
    fn expand_autofunction_resolves_targets_with_explicit_signatures() {
        let workspace = tempfile::tempdir().unwrap();
        let srcdir = workspace.path().join("doc");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::write(
            workspace.path().join("pkg.py"),
            "def run(name):\n    \"\"\"Run the named task.\"\"\"\n",
        )
        .unwrap();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project,
            &srcdir,
            workspace.path().join("doctrees"),
        );

        let expanded = env
            .expand_autodoc(".. currentmodule:: pkg\n\n.. autofunction:: run(name)\n")
            .expect("autofunction target should ignore its explicit signature for lookup");
        assert!(expanded.contains(".. py:function:: pkg.run("), "{expanded}");
        assert!(expanded.contains("Run the named task."), "{expanded}");
    }

    #[test]
    fn expand_autodata_qualifies_targets_from_currentmodule() {
        let (_temp, env) = make_env_with_sphinx_doc_src();
        let expanded = env
            .expand_autodoc(".. currentmodule:: sphinx\n\n.. autodata:: version_info\n")
            .expect("autodata should be rewritten to its Python-domain target");

        assert!(expanded.contains(".. py:data:: sphinx.version_info"));
        assert!(
            expanded.contains(".. py:data:: sphinx.version_info: Final = (9, 1, 1, 'beta', 0)"),
            "{expanded}"
        );
        assert!(expanded.contains("Version info for better programmatic use."));
        assert!(!expanded.contains(".. autodata::"));
    }

    #[test]
    fn expand_autoclass_resolves_explicit_base_signatures() {
        let workspace = tempfile::tempdir().unwrap();
        let srcdir = workspace.path().join("doc");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::write(
            workspace.path().join("pkg.py"),
            "class Base:\n    pass\n\nclass Widget(Base):\n    \"\"\"Widget documentation.\"\"\"\n",
        )
        .unwrap();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project,
            &srcdir,
            workspace.path().join("doctrees"),
        );

        let expanded = env
            .expand_autodoc(".. currentmodule:: pkg\n\n.. autoclass:: Widget(Base)\n")
            .expect("autoclass should resolve its name separately from its signature");
        assert!(expanded.contains(".. py:class:: pkg.Widget(Base)"), "{expanded}");
        assert!(expanded.contains("Widget documentation."), "{expanded}");
    }

    #[test]
    fn document_title_prefers_document_title_and_skips_empty_titles() {
        let mut tree = Doctree::new_document("title");
        tree.set_kind(
            tree.root(),
            NodeKind::Document {
                source: String::new(),
                ids: String::new(),
                names: String::new(),
                title: "Document title".into(),
            },
        );
        assert_eq!(
            BuildEnvironment::document_title_from_tree(&tree).as_deref(),
            Some("Document title")
        );

        let mut empty = Doctree::new_document("empty");
        let section = empty.append(
            empty.root(),
            NodeKind::Section {
                ids: String::new(),
                names: String::new(),
                classes: String::new(),
            },
        );
        empty.append(section, NodeKind::Paragraph);
        assert_eq!(BuildEnvironment::document_title_from_tree(&empty), None);

        let mut fallback = Doctree::new_document("fallback");
        let empty_section = fallback.append(
            fallback.root(),
            NodeKind::Section {
                ids: "empty".into(),
                names: String::new(),
                classes: String::new(),
            },
        );
        fallback.append(empty_section, NodeKind::Title);
        let titled_section = fallback.append(
            fallback.root(),
            NodeKind::Section {
                ids: "title".into(),
                names: String::new(),
                classes: String::new(),
            },
        );
        let title = fallback.append(titled_section, NodeKind::Title);
        fallback.append(title, NodeKind::Text("Fallback title".into()));

        assert_eq!(
            BuildEnvironment::document_title_from_tree(&fallback).as_deref(),
            Some("Fallback title")
        );
    }

    #[test]
    fn highlight_directive_sets_language_for_unlabeled_code_block() {
        let mut env = make_env();
        env.read_one_with_source(
            "index",
            ".. highlight:: python\n\n.. code-block::\n\n   return 1\n",
        )
        .unwrap();
        let tree = env.get_doctree("index").unwrap();
        assert!(inline_classes(&tree).contains(&"k"));
    }

    #[test]
    fn highlighting_matrix_produces_token_classes_for_representative_languages() {
        let cases = [
            ("python", "def answer():\n    return 42"),
            ("javascript", "function answer() { return 42; }"),
            ("rust", "fn answer() -> i32 { 42 }"),
            ("json", "{\"answer\": 42}"),
            ("html", "<p>answer</p>"),
            ("css", "body { color: red; }"),
            ("bash", "echo answer"),
            ("sql", "SELECT 42;"),
            ("yaml", "answer: 42"),
            ("markdown", "**answer**"),
        ];

        for (language, code) in cases {
            let mut env = make_env();
            let source = format!(".. code-block:: {language}\n\n   {code}\n");
            env.read_one_with_source(language, &source).unwrap();
            let tree = env.get_doctree(language).unwrap();
            let max_class_length = inline_classes(&tree)
                .iter()
                .map(|classes| classes.len())
                .max()
                .unwrap_or_default();
            assert_ne!(
                max_class_length,
                0,
                "no token classes produced for {language}"
            );
        }
    }

    #[test]
    fn highlight_state_applies_until_replaced_and_preserves_trailing_newline() {
        let env = make_env();
        let rewritten = env
            .apply_highlight_language(
                ".. highlight:: python\n\n.. code-block::\n\n   return 1\n\n.. highlight:: rust\n\n.. code-block::\n\n   fn main() {}\n",
            )
            .unwrap();
        assert!(rewritten.contains(".. code-block:: python"));
        assert!(rewritten.contains(".. code-block:: rust"));
        assert!(rewritten.ends_with('\n'));
    }

    #[test]
    fn highlight_state_ignores_nested_directive_examples() {
        let env = make_env();
        let rewritten = env
            .apply_highlight_language(
                ".. highlight:: python\n\n.. code-block:: rst\n\n   .. code-block::\n\n      return 1\n",
            )
            .unwrap();
        assert!(rewritten.contains("   .. code-block::\n"));
    }

    #[test]
    fn highlight_state_handles_none_and_noop_inputs() {
        let env = make_env();
        assert!(env.apply_highlight_language("Plain text").is_none());

        let rewritten = env
            .apply_highlight_language(".. highlight:: none\n\n.. code-block::\n\n   text")
            .unwrap();
        assert!(rewritten.contains(".. code-block::\n"));
        assert!(!rewritten.contains(".. code-block:: none"));
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn parse_source_rejects_invalid_notebooks() {
        docutilsrs::notebook_parser::register_notebook_parser().unwrap();
        let (_tmp, mut env) = make_env_with_tempdir();
        env.config.set(
            "source_suffix",
            ConfigVal::Map(vec![(".ipynb".into(), ConfigVal::Str("notebook".into()))]),
        );
        env.project
            .docname_to_path
            .insert("broken".into(), "broken.ipynb".into());
        let error = env
            .parse_source("broken", "not json")
            .unwrap_err()
            .to_string();
        assert!(error.contains("notebook error"));
    }

    #[test]
    fn read_one_reports_missing_source() {
        let (_tmp, mut env) = make_env_with_tempdir();
        let error = env.read_one("missing").unwrap_err().to_string();
        assert!(error.contains("failed to read"));
    }

    #[test]
    fn read_docs_with_empty_selection_keeps_existing_state() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.read_one_with_source("index", "Index\n=====\n").unwrap();
        let read = env.read_docs(Vec::new(), None).unwrap();
        assert!(read.is_empty());
        assert!(env.is_doc_read("index"));
        assert!(env.has_stored_doctree("index"));
    }

    #[test]
    fn record_doc_read() {
        let mut env = make_env();
        env.record_doc_read("index", 1_000_000);
        assert!(env.is_doc_read("index"));
        assert!(!env.is_doc_read("other"));
    }

    #[test]
    fn set_and_get_title() {
        let mut env = make_env();
        env.set_title("index", "Welcome");
        assert_eq!(env.get_title("index"), Some("Welcome"));
        assert!(env.get_title("missing").is_none());
    }

    #[test]
    fn note_dependency() {
        let mut env = make_env();
        env.note_dependency("index", "api/module.rst");
        assert!(env.dependencies["index"].contains("api/module.rst"));
    }

    #[test]
    fn check_consistency_ignores_root_and_visible_or_hidden_toc_entries() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.project.docnames.extend([
            "index".to_string(),
            "chapter".to_string(),
            "hidden".to_string(),
            "orphan".to_string(),
        ]);
        env.note_toctree("index", vec!["chapter".to_string()]);
        env.note_hidden_toctree("index", vec!["hidden".to_string()]);

        let warnings = env.check_consistency();

        assert_eq!(warnings.len(), 1);
        assert_eq!(
            warnings[0],
            format!(
                "{}: WARNING: document isn't included in any toctree [toc.not_included]",
                env.doc2path("orphan").display()
            )
        );
    }

    #[test]
    fn multiple_toctree_parents_are_sorted_and_select_the_greatest_parent() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.note_toctree("delta", vec!["charlie".to_string()]);
        env.note_toctree("bravo", vec!["charlie".to_string()]);

        assert_eq!(
            env.multiple_toctree_parent_messages(),
            vec![
                "document is referenced in multiple toctrees: ['bravo', 'delta'], selecting: delta <- charlie"
            ]
        );
    }

    #[test]
    fn reciprocal_toctree_cycle_reports_both_sphinx_warning_chains() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.note_toctree("index", vec!["sub".to_string()]);
        env.note_toctree("sub", vec!["index".to_string()]);

        let warnings = env.toctree_cycle_warnings();

        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].ends_with(
            "WARNING: circular toctree references detected, ignoring: index <- sub <- index [toc.circular]"
        ));
        assert!(warnings[1].ends_with(
            "WARNING: circular toctree references detected, ignoring: sub <- index <- sub [toc.circular]"
        ));
    }

    #[test]
    fn toctree_cycle_diagnostics_include_hidden_edges() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.note_hidden_toctree("index", vec!["sub".to_string()]);
        env.note_toctree("sub", vec!["index".to_string()]);

        assert_eq!(env.toctree_cycle_warnings().len(), 2);
    }

    #[test]
    fn clear_temp_data() {
        let mut env = make_env();
        env.temp_data.insert("key".into(), "val".into());
        env.ref_context.insert("module".into(), "os".into());
        env.clear_temp_data();
        assert!(env.temp_data.is_empty());
        assert!(env.ref_context.is_empty());
    }

    #[test]
    fn config_status_label_unset() {
        let env = make_env();
        assert_eq!(env.config_status_label(), "config unset");
    }

    #[test]
    fn set_config_status() {
        let mut env = make_env();
        env.set_config_status(CONFIG_NEW, "new config");
        assert_eq!(env.config_status, CONFIG_NEW);
        assert_eq!(env.config_status_label(), "new config");
    }

    #[test]
    fn config_status_changed() {
        let mut env = make_env();
        env.set_config_status(CONFIG_CHANGED, "");
        assert_eq!(env.config_status_label(), "config changed");
    }

    #[test]
    fn default_settings_has_halt_level() {
        let settings = default_settings();
        assert_eq!(settings.get("halt_level").map(String::as_str), Some("5"));
    }

    #[test]
    fn default_settings_has_input_encoding() {
        let settings = default_settings();
        assert_eq!(
            settings.get("input_encoding").map(String::as_str),
            Some("utf-8-sig")
        );
    }

    #[test]
    fn parse_doc_accepts_latin1_source() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.rst"), b"Caf\xFC\n====\n").unwrap();
        let project = EnvProject::new(dir.path(), &[(".rst", "restructuredtext")]);
        let mut raw_config = HashMap::new();
        raw_config.insert(
            "source_encoding".to_string(),
            crate::config::ConfigVal::Str("latin-1".to_string()),
        );
        let env = BuildEnvironment::new(
            SphinxConfig::new(raw_config, HashMap::new()),
            project,
            dir.path(),
            dir.path().join("doctrees"),
        );

        let tree = env.parse_doc("index").unwrap();
        assert!(
            tree.node(tree.root())
                .children
                .iter()
                .any(|&id| matches!(tree.node(id).kind, NodeKind::Section { .. }))
        );
    }

    #[test]
    fn srcdir_and_doctreedir() {
        let env = make_env();
        assert_eq!(env.srcdir, PathBuf::from("/tmp/src"));
        assert_eq!(env.doctreedir, PathBuf::from("/tmp/doctrees"));
    }

    #[test]
    fn toc_num_entries_starts_empty() {
        let env = make_env();
        assert!(env.toc_num_entries.is_empty());
    }

    #[test]
    fn glob_toctrees_starts_empty() {
        let env = make_env();
        assert!(env.glob_toctrees.is_empty());
    }

    #[test]
    fn domaindata_starts_empty() {
        let env = make_env();
        assert!(env.domaindata.is_empty());
    }

    /// # H8a: get_outdated / remove_doc
    ///
    fn make_env_with_tempdir() -> (tempfile::TempDir, BuildEnvironment) {
        let tmp = tempfile::TempDir::new().unwrap();
        let srcdir = tmp.path().join("src");
        let doctreedir = tmp.path().join("doctrees");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::create_dir_all(&doctreedir).unwrap();
        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(config, project, &srcdir, &doctreedir);
        (tmp, env)
    }

    fn make_env_with_sphinx_doc_src() -> (tempfile::TempDir, BuildEnvironment) {
        let tmp = tempfile::TempDir::new().unwrap();
        let srcdir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sphinx/doc");
        let doctreedir = tmp.path().join("doctrees");
        std::fs::create_dir_all(&doctreedir).unwrap();
        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(config, project, &srcdir, &doctreedir);
        (tmp, env)
    }

    fn write_src_file(env: &BuildEnvironment, relative_path: &str, contents: &str) {
        std::fs::write(env.srcdir.join(relative_path), contents).unwrap();
    }

    #[cfg(feature = "notebooks")]
    fn write_toc(env: &BuildEnvironment, contents: &str) {
        write_src_file(env, "_toc.yml", contents);
    }

    #[cfg(feature = "notebooks")]
    fn enable_notebook_suffix(env: &mut BuildEnvironment) {
        env.config.set(
            "source_suffix",
            ConfigVal::Map(vec![
                (".rst".into(), ConfigVal::Str("restructuredtext".into())),
                (".ipynb".into(), ConfigVal::Str("notebook".into())),
            ]),
        );
    }

    fn write_stored_doctree(env: &BuildEnvironment, docname: &str) {
        let path = env.doctree_path(docname).unwrap();
        let parent = path.parent().expect("doctree path has a parent");
        std::fs::create_dir_all(parent).unwrap();
        std::fs::write(path, b"persisted doctree").unwrap();
    }

    #[test]
    fn find_files_prefers_longest_suffix_and_skips_unknown_files() {
        let (_tmp, mut env) = make_env_with_tempdir();
        std::fs::write(env.srcdir.join("guide.rst.txt"), "Guide\n=====\n").unwrap();
        std::fs::write(env.srcdir.join("guide.txt"), "Duplicate\n=========\n").unwrap();
        std::fs::write(env.srcdir.join("ignored.md"), "ignored").unwrap();
        env.config.set(
            "source_suffix",
            ConfigVal::Map(vec![
                (".txt".into(), ConfigVal::Str("restructuredtext".into())),
                (".rst.txt".into(), ConfigVal::Str("myst".into())),
            ]),
        );

        env.find_files().unwrap();

        assert_eq!(env.found_docs().len(), 1);
        assert!(env.found_docs().contains("guide"));
        assert_eq!(
            env.project.docname_to_path.get("guide").map(String::as_str),
            Some("guide.rst.txt")
        );
    }

    #[test]
    fn find_files_reports_invalid_patterns() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.config.set(
            "include_patterns",
            ConfigVal::List(vec![ConfigVal::Str("[z-a]".into())]),
        );

        let error = env.find_files().unwrap_err().to_string();

        assert!(error.contains("invalid exclude/include pattern"));
    }

    #[test]
    fn path2doc_resolves_relative_paths_and_rejects_unknown_suffixes() {
        let (_tmp, mut env) = make_env_with_tempdir();

        assert_eq!(
            env.path2doc(Path::new("guide.rst")).as_deref(),
            Some("guide")
        );
        assert_eq!(
            env.path2doc(&env.srcdir.join("guide.rst")).as_deref(),
            Some("guide")
        );
        assert_eq!(env.path2doc(Path::new("guide.md")), None);
        env.note_included("index", Path::new("guide.rst"));

        let outside_source = _tmp.path().join("outside.rst");
        std::fs::write(&outside_source, "").unwrap();
        assert_eq!(env.path2doc(&outside_source), None);
        env.note_included("index", &outside_source);
        assert_eq!(env.included["index"].len(), 1);
        assert!(env.included["index"].contains("guide"));
    }

    #[test]
    fn path2doc_returns_none_when_external_paths_cannot_be_canonicalized() {
        let (tmp, env) = make_env_with_tempdir();

        assert_eq!(env.path2doc(&tmp.path().join("missing.rst")), None);

        std::fs::remove_dir_all(&env.srcdir).unwrap();
        let outside_source = tmp.path().join("outside.rst");
        std::fs::write(&outside_source, "").unwrap();
        assert_eq!(env.path2doc(&outside_source), None);
    }

    #[cfg(unix)]
    #[test]
    fn path2doc_resolves_external_symlinks_into_srcdir() {
        use std::os::unix::fs::symlink;

        let (tmp, env) = make_env_with_tempdir();
        let source = env.srcdir.join("guide.rst");
        std::fs::write(&source, "").unwrap();
        let external_link = tmp.path().join("guide-link.rst");
        symlink(&source, &external_link).unwrap();

        assert_eq!(env.path2doc(&external_link).as_deref(), Some("guide"));
    }

    #[test]
    fn relative_dep_path_normalizes_current_and_parent_segments() {
        let (_tmp, env) = make_env_with_tempdir();

        assert_eq!(env.relative_dep_path(Path::new("./..")), "..");
        let included_source = env.srcdir.join("included.rst");
        std::fs::write(&included_source, "").unwrap();
        assert_eq!(env.relative_dep_path(&included_source), "included.rst");
        assert_eq!(
            env.relative_dep_path(&env.srcdir.join("guide/../other.rst")),
            "other.rst"
        );
    }

    #[test]
    fn source_link_workspace_root_uses_git_ancestor_and_resolves_absolute_targets() {
        let (tmp, env) = make_env_with_tempdir();
        std::fs::create_dir(tmp.path().join(".git")).unwrap();
        let source = env.srcdir.join("guide/source.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "pub fn answer() {}\n").unwrap();

        assert_eq!(env.workspace_root_for_source_links(), tmp.path());
        let (_, uri, fragment) = env
            .resolve_source_target("guide/page", &source.to_string_lossy())
            .unwrap();
        assert_eq!(uri, "_sources/src/guide/source.rs.html");
        assert_eq!(fragment, None);
    }

    #[test]
    fn source_link_workspace_root_skips_non_workspace_cargo_manifest() {
        let tmp = tempfile::TempDir::new().unwrap();
        let project_root = tmp.path().join("project");
        let srcdir = project_root.join("src");
        let doctreedir = project_root.join(".doctrees");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::create_dir_all(&doctreedir).unwrap();
        std::fs::write(
            project_root.join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            project,
            &srcdir,
            &doctreedir,
        );

        assert_eq!(env.workspace_root_for_source_links(), srcdir);
    }

    #[test]
    fn source_link_resolver_rejects_empty_and_remote_targets() {
        let (_tmp, env) = make_env_with_tempdir();

        assert_eq!(env.resolve_source_target("index", ""), None);
        assert_eq!(
            env.resolve_source_target("index", "https://example.invalid/page"),
            None
        );
    }

    #[test]
    fn configured_bibliography_dependencies_skip_empty_and_non_string_values() {
        let mut env = make_env();
        env.config.set(
            "bibtex_bibfiles",
            ConfigVal::List(vec![
                ConfigVal::Str("z.bib".into()),
                ConfigVal::Str(String::new()),
                ConfigVal::Int(42),
            ]),
        );
        env.config.set(
            "bibtex_linked_data_sources",
            ConfigVal::List(vec![
                ConfigVal::Str("a.json".into()),
                ConfigVal::Str(String::new()),
            ]),
        );
        env.config
            .set("bibtex_csl_style", ConfigVal::Str("  ".into()));

        assert_eq!(
            env.configured_bibliography_dependencies(),
            vec!["a.json".to_string(), "z.bib".to_string()]
        );

        env.config
            .set("bibtex_csl_style", ConfigVal::Str("style.csl".into()));
        assert_eq!(
            env.configured_bibliography_dependencies(),
            vec![
                "a.json".to_string(),
                "style.csl".to_string(),
                "z.bib".to_string()
            ]
        );

        env.config.set(
            "bibtex_linked_data_sources",
            ConfigVal::Str("not a list".into()),
        );
        assert_eq!(
            env.configured_bibliography_dependencies(),
            vec!["style.csl".to_string(), "z.bib".to_string()]
        );
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn register_yaml_notebooks_adds_targets_titles_and_root_toctree() {
        let (_tmp, mut env) = make_env_with_tempdir();
        enable_notebook_suffix(&mut env);
        write_toc(
            &env,
            r#"root: index
chapters:
  - file: notebook.ipynb
    title: Notebook Chapter
"#,
        );
        write_src_file(
            &env,
            "notebook.ipynb",
            r##"{"cells":[],"metadata":{},"nbformat":4,"nbformat_minor":5}"##,
        );

        env.register_yaml_notebooks().unwrap();

        assert!(env.found_docs().contains("notebook"));
        assert_eq!(
            env.project
                .docname_to_path
                .get("notebook")
                .map(String::as_str),
            Some("notebook.ipynb")
        );
        assert_eq!(
            env.toctree_includes.get("index"),
            Some(&vec!["notebook".to_string()])
        );
        assert_eq!(
            env.longtitles.get("notebook").map(String::as_str),
            Some("Notebook Chapter")
        );

        // A second registration sees the existing docname and exercises the
        // duplicate-target branch without changing the recorded path.
        env.register_yaml_notebooks().unwrap();
        assert_eq!(
            env.found_docs()
                .iter()
                .filter(|doc| *doc == "notebook")
                .count(),
            1
        );
    }

    #[cfg(all(unix, feature = "notebooks"))]
    #[test]
    fn register_yaml_notebooks_skips_invalid_and_out_of_root_targets() {
        use std::os::unix::fs::symlink;

        let (tmp, mut env) = make_env_with_tempdir();
        enable_notebook_suffix(&mut env);
        let outside = tmp.path().join("outside.ipynb");
        std::fs::write(&outside, "outside").unwrap();
        write_src_file(&env, "target.txt", "not a notebook");
        write_toc(
            &env,
            r#"root: index
chapters:
  - file: valid.ipynb
  - file: valid.ipynb
  - file: ignored.rst
  - file: /absolute.ipynb
  - file: https://example.invalid/remote.ipynb
  - file: missing.ipynb
  - file: non-notebook.ipynb
  - file: directory.ipynb
  - file: outside.ipynb
"#,
        );
        write_src_file(&env, "valid.ipynb", "valid");
        std::fs::create_dir(env.srcdir.join("directory.ipynb")).unwrap();
        symlink(
            env.srcdir.join("target.txt"),
            env.srcdir.join("non-notebook.ipynb"),
        )
        .unwrap();
        symlink(&outside, env.srcdir.join("outside.ipynb")).unwrap();

        env.register_yaml_notebooks().unwrap();

        assert_eq!(env.found_docs(), &HashSet::from(["valid".to_string()]));
        assert_eq!(
            env.project.docname_to_path.get("valid").map(String::as_str),
            Some("valid.ipynb")
        );
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn register_yaml_notebooks_keeps_chapters_with_external_root() {
        let (_tmp, mut env) = make_env_with_tempdir();
        enable_notebook_suffix(&mut env);
        write_toc(
            &env,
            r#"root: https://example.invalid/root
chapters:
  - file: notebook.ipynb
"#,
        );
        write_src_file(&env, "notebook.ipynb", "notebook");

        env.register_yaml_notebooks().unwrap();

        assert!(env.found_docs().contains("notebook"));
        assert!(env.toctree_includes.is_empty());
    }

    #[cfg(all(unix, feature = "notebooks"))]
    #[test]
    fn register_yaml_notebooks_sphinx_compat_skips_out_of_root_symlinks() {
        use std::os::unix::fs::symlink;

        let (tmp, mut env) = make_env_with_tempdir();
        enable_notebook_suffix(&mut env);
        env.config.set("sphinx_compat", ConfigVal::Bool(true));

        let outside = tmp.path().join("outside.ipynb");
        std::fs::write(&outside, "outside").unwrap();
        write_src_file(&env, "inside.ipynb", "inside");
        write_src_file(&env, "index.rst", "");
        env.project.docnames.insert("index".into());
        env.project
            .docname_to_path
            .insert("index".into(), "index.rst".into());
        symlink(&outside, env.srcdir.join("outside.ipynb")).unwrap();
        write_toc(
            &env,
            r#"root: index
chapters:
  - file: inside.ipynb
  - file: outside.ipynb
"#,
        );

        assert!(env.config.sphinx_compat());
        env.register_yaml_notebooks().unwrap();

        assert!(env.found_docs().contains("inside"));
        assert!(!env.found_docs().contains("outside"));
    }

    #[cfg(unix)]
    #[test]
    fn register_yaml_notebooks_rejects_out_of_root_toc_symlink() {
        use std::os::unix::fs::symlink;

        let (tmp, mut env) = make_env_with_tempdir();
        let outside_toc = tmp.path().join("outside.yml");
        std::fs::write(&outside_toc, "chapters: []\n").unwrap();
        symlink(&outside_toc, env.srcdir.join("_toc.yml")).unwrap();

        let error = env.register_yaml_notebooks().unwrap_err().to_string();

        assert!(error.contains("escapes source root"));
    }

    #[cfg(unix)]
    #[test]
    fn register_yaml_notebooks_rejects_out_of_root_source_symlink() {
        use std::os::unix::fs::symlink;

        let (tmp, mut env) = make_env_with_tempdir();
        let outside_source = tmp.path().join("outside.rst");
        std::fs::write(&outside_source, "outside").unwrap();
        symlink(&outside_source, env.srcdir.join("linked.rst")).unwrap();
        env.project
            .docname_to_path
            .insert("linked".into(), "linked.rst".into());

        let error = env.register_yaml_notebooks().unwrap_err().to_string();

        assert!(error.contains("escapes source root"));
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn register_yaml_notebooks_reads_source_directives_and_reports_read_errors() {
        let (_tmp, mut env) = make_env_with_tempdir();
        enable_notebook_suffix(&mut env);
        std::fs::write(
            env.srcdir.join("custom.yml"),
            "root: index\nchapters:\n  - file: inline.ipynb\n",
        )
        .unwrap();
        std::fs::write(env.srcdir.join("index.rst"), ".. toctreeyml:: custom.yml\n").unwrap();
        std::fs::write(
            env.srcdir.join("inline.ipynb"),
            r##"{"cells":[],"metadata":{},"nbformat":4,"nbformat_minor":5}"##,
        )
        .unwrap();
        env.project
            .docname_to_path
            .insert("index".into(), "index.rst".into());

        env.register_yaml_notebooks().unwrap();
        assert!(env.found_docs().contains("inline"));

        let (_tmp, mut env) = make_env_with_tempdir();
        env.project
            .docname_to_path
            .insert("missing".into(), "missing.rst".into());
        let error = env.register_yaml_notebooks().unwrap_err().to_string();
        assert!(error.contains("failed to read"));
    }

    #[test]
    fn register_yaml_notebooks_reports_unreadable_toc() {
        let (_tmp, mut env) = make_env_with_tempdir();
        std::fs::create_dir(env.srcdir.join("_toc.yml")).unwrap();
        let error = env.register_yaml_notebooks().unwrap_err().to_string();
        assert!(error.contains("failed to read"));
    }

    #[test]
    fn register_yaml_notebooks_reports_missing_source_directory() {
        let (_tmp, mut env) = make_env_with_tempdir();
        std::fs::remove_dir_all(&env.srcdir).unwrap();

        let error = env.register_yaml_notebooks().unwrap_err().to_string();

        assert!(error.contains("failed to resolve source directory"));
    }

    #[test]
    fn get_outdated_reports_found_but_unread_docname_as_added() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.project.docnames.insert("index".to_string());
        let ((added, changed, removed), debug_messages) = env.get_outdated_with_debug_logs(false);
        assert_eq!(added, vec!["index".to_string()]);
        assert!(changed.is_empty());
        assert!(removed.is_empty());
        assert_eq!(debug_messages, vec!["[build target] added 'index'"]);
    }

    #[test]
    fn get_outdated_reports_unchanged_read_docname_as_neither() {
        let (_tmp, mut env) = make_env_with_tempdir();
        std::fs::write(env.srcdir.join("index.rst"), "Index\n=====\n").unwrap();
        write_stored_doctree(&env, "index");
        env.project.docnames.insert("index".to_string());
        // Record a read time far in the future so the file's real mtime
        // is never newer than it, regardless of test execution speed.
        let far_future = now_micros() + 60_000_000_000; // +60,000s
        env.record_doc_read("index", far_future);
        let (added, changed, removed) = env.get_outdated(false);
        assert!(added.is_empty());
        assert!(changed.is_empty(), "got changed: {changed:?}");
        assert!(removed.is_empty());
    }

    #[test]
    fn get_outdated_reports_source_newer_than_last_read_as_changed() {
        let (_tmp, mut env) = make_env_with_tempdir();
        std::fs::write(env.srcdir.join("index.rst"), "Index\n=====\n").unwrap();
        write_stored_doctree(&env, "index");
        env.project.docnames.insert("index".to_string());
        // Record a read time far in the past so the file's real mtime is
        // always newer than it.
        env.record_doc_read("index", 0);
        let ((added, changed, removed), debug_messages) = env.get_outdated_with_debug_logs(false);
        assert!(added.is_empty());
        assert_eq!(changed, vec!["index".to_string()]);
        assert!(removed.is_empty());
        assert_eq!(debug_messages.len(), 1);
        assert!(debug_messages[0].starts_with(
            "[build target] changed: 'index' is outdated (1970-01-01 00:00:00.000 -> "
        ));
        assert!(debug_messages[0].ends_with(')'));
    }

    #[test]
    fn get_outdated_logs_missing_doctree_before_checking_source_mtime() {
        let (_tmp, mut env) = make_env_with_tempdir();
        write_src_file(&env, "index.rst", "Index\n=====\n");
        env.project.docnames.insert("index".to_string());
        env.record_doc_read("index", now_micros() + 60_000_000_000);

        let ((added, changed, removed), debug_messages) = env.get_outdated_with_debug_logs(false);

        assert!(added.is_empty());
        assert_eq!(changed, vec!["index".to_string()]);
        assert!(removed.is_empty());
        assert_eq!(
            debug_messages,
            vec!["[build target] changed 'index': doctree file does not exist"]
        );
    }

    #[test]
    fn get_outdated_checks_dependencies_after_a_current_source() {
        let (_tmp, mut env) = make_env_with_tempdir();
        write_src_file(&env, "index.rst", "Index\n=====\n");
        write_src_file(&env, "api.rst", "API\n===\n");
        write_stored_doctree(&env, "index");
        env.project.docnames.insert("index".to_string());
        env.note_dependency("index", "api.rst");
        env.record_doc_read("index", now_micros() + 60_000_000_000);

        assert!(env.get_outdated(false).1.is_empty());

        env.note_dependency("index", "missing.rst");
        let ((_, changed, _), debug_messages) = env.get_outdated_with_debug_logs(false);
        assert_eq!(changed, vec!["index".to_string()]);
        assert_eq!(debug_messages.len(), 1);
        assert!(
            debug_messages[0]
                .starts_with("[build target] changed: 'index' is missing dependency PosixPath('",)
        );
        assert!(debug_messages[0].ends_with("/src/missing.rst')"));
    }

    #[test]
    fn get_outdated_logs_a_newer_dependency_with_sphinx_timestamps() {
        let (_tmp, mut env) = make_env_with_tempdir();
        write_src_file(&env, "index.rst", "Index\n=====\n");
        write_src_file(&env, "api.rst", "API\n===\n");
        write_stored_doctree(&env, "index");
        env.project.docnames.insert("index".to_string());
        env.note_dependency("index", "api.rst");

        let source = env.srcdir.join("index.rst");
        let dependency = env.srcdir.join("api.rst");
        let epoch = std::time::UNIX_EPOCH;
        std::fs::File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(epoch + std::time::Duration::from_secs(1)),
            )
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(&dependency)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(epoch + std::time::Duration::from_secs(2)),
            )
            .unwrap();
        env.record_doc_read("index", 1_500_000);

        let ((_, changed, _), debug_messages) = env.get_outdated_with_debug_logs(false);

        assert_eq!(changed, vec!["index".to_string()]);
        assert_eq!(debug_messages.len(), 1);
        assert_eq!(
            debug_messages[0],
            format!(
                "[build target] changed: 'index' is outdated due to dependency {} (1970-01-01 00:00:01.500 -> 1970-01-01 00:00:02.000)",
                sphinx_path_repr(&dependency)
            )
        );
    }

    #[test]
    fn get_outdated_reports_previously_read_now_unfound_as_removed() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.record_doc_read("gone", now_micros());
        let (added, changed, removed) = env.get_outdated(false);
        assert!(added.is_empty());
        assert!(changed.is_empty());
        assert_eq!(removed, vec!["gone".to_string()]);
    }

    #[test]
    fn get_outdated_config_changed_forces_every_read_doc_as_changed() {
        let (_tmp, mut env) = make_env_with_tempdir();
        std::fs::write(env.srcdir.join("index.rst"), "Index\n=====\n").unwrap();
        env.project.docnames.insert("index".to_string());
        env.record_doc_read("index", now_micros() + 60_000_000_000);
        let (added, changed, removed) = env.get_outdated(true);
        assert!(added.is_empty());
        assert_eq!(changed, vec!["index".to_string()]);
        assert!(removed.is_empty());
    }

    #[test]
    fn get_outdated_reread_always_forces_changed() {
        let (_tmp, mut env) = make_env_with_tempdir();
        std::fs::write(env.srcdir.join("index.rst"), "Index\n=====\n").unwrap();
        env.project.docnames.insert("index".to_string());
        env.record_doc_read("index", now_micros() + 60_000_000_000);
        env.reread_always.insert("index".to_string());
        let ((_, changed, _), debug_messages) = env.get_outdated_with_debug_logs(false);
        assert_eq!(changed, vec!["index".to_string()]);
        assert_eq!(
            debug_messages,
            vec!["[build target] changed 'index': re-read forced"]
        );
    }

    #[test]
    fn sphinx_log_timestamp_uses_utc_milliseconds() {
        assert_eq!(format_sphinx_timestamp(0), "1970-01-01 00:00:00.000");
        assert_eq!(
            format_sphinx_timestamp(1_234_567),
            "1970-01-01 00:00:01.234"
        );
    }

    #[test]
    fn remove_doc_purges_titles_and_toctree_state() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.record_doc_read("index", 0);
        env.set_title("index", "Welcome");
        env.note_toctree("index", vec!["guide".to_string()]);
        env.remove_doc("index");
        assert!(!env.all_docs.contains_key("index"));
        assert!(env.get_title("index").is_none());
        assert!(!env.toctree_includes.contains_key("index"));
        assert!(
            !env.files_to_rebuild
                .get("guide")
                .is_some_and(|s| s.contains("index"))
        );
    }

    /// # docname_join / toctree entry qualification

    #[test]
    fn docname_join_qualifies_entry_against_base_directory() {
        assert_eq!(
            docname_join("tutorial/index", "getting-started"),
            "tutorial/getting-started"
        );
        assert_eq!(
            docname_join("tutorial/index", "more/details"),
            "tutorial/more/details"
        );
    }

    #[test]
    fn docname_join_root_level_base_leaves_entry_unqualified() {
        assert_eq!(
            docname_join("index", "usage/installation"),
            "usage/installation"
        );
        assert_eq!(docname_join("index", "about"), "about");
    }

    #[test]
    fn docname_join_normalizes_dotdot_segments() {
        assert_eq!(
            docname_join("tutorial/sub/index", "../other"),
            "tutorial/other"
        );
    }

    #[test]
    fn read_one_with_source_qualifies_toctree_entries_relative_to_docname() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.read_one_with_source(
            "tutorial/index",
            "Build your first project\n========================\n\n.. toctree::\n\n   getting-started\n   first-steps\n",
        )
        .unwrap();
        assert_eq!(
            env.toctree_includes.get("tutorial/index"),
            Some(&vec![
                "tutorial/getting-started".to_string(),
                "tutorial/first-steps".to_string(),
            ])
        );
    }

    #[test]
    fn read_one_with_source_records_hidden_toctree_entries_separately() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.read_one_with_source(
            "usage/restructuredtext/index",
            "Title\n=====\n\n.. toctree::\n\n   visible\n\n.. toctree::\n   :hidden:\n\n   domains\n",
        )
        .unwrap();

        assert_eq!(
            env.toctree_includes.get("usage/restructuredtext/index"),
            Some(&vec!["usage/restructuredtext/visible".to_string()])
        );
        assert_eq!(
            env.hidden_toctree_includes
                .get("usage/restructuredtext/index"),
            Some(&vec!["usage/restructuredtext/domains".to_string()])
        );
    }

    #[test]
    fn read_one_without_heading_records_titled_toctrees_and_falls_back_to_docname() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.read_one_with_source(
            "guide/index",
            concat!(
                ".. toctree::\n\n",
                "   Visible page <visible>\n\n",
                ".. toctree::\n",
                "   :hidden:\n\n",
                "   Hidden page <hidden>\n",
            ),
        )
        .unwrap();

        assert_eq!(
            env.titles.get("guide/index").map(String::as_str),
            Some("index")
        );
        assert_eq!(
            env.toctree_includes.get("guide/index"),
            Some(&vec!["guide/visible".to_string()])
        );
        assert_eq!(
            env.hidden_toctree_includes.get("guide/index"),
            Some(&vec!["guide/hidden".to_string()])
        );
        assert_eq!(
            env.longtitles.get("guide/visible").map(String::as_str),
            Some("Visible page")
        );
        assert_eq!(
            env.longtitles.get("guide/hidden").map(String::as_str),
            Some("Hidden page")
        );
    }

    #[test]
    fn read_one_with_source_root_level_toctree_entries_unqualified() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.read_one_with_source(
            "index",
            "Welcome\n=======\n\n.. toctree::\n\n   usage/installation\n",
        )
        .unwrap();
        assert_eq!(
            env.toctree_includes.get("index"),
            Some(&vec!["usage/installation".to_string()])
        );
    }

    #[test]
    fn read_one_with_source_ignores_toctree_shown_inside_code_block_example() {
        // Regression test: a documentation page that *illustrates*
        // `.. toctree::` syntax inside a `.. code-block:: rst` example
        // (exactly as `sphinx/doc/usage/quickstart.rst` does) must not
        // have that example misread as a second, real toctree.
        let (_tmp, mut env) = make_env_with_tempdir();
        env.read_one_with_source(
            "usage/quickstart",
            "Quickstart\n==========\n\nReal content here.\n\n.. code-block:: rst\n\n   .. toctree::\n      :maxdepth: 2\n\n      usage/installation\n      usage/quickstart\n      ...\n\nMore real content.\n",
        )
        .unwrap();
        assert!(
            !env.toctree_includes.contains_key("usage/quickstart"),
            "toctree example inside a code-block must not be recorded as real: {:?}",
            env.toctree_includes.get("usage/quickstart")
        );
    }

    /// # H8b: environment persistence

    #[test]
    fn load_persisted_returns_none_when_absent() {
        let (_tmp, env) = make_env_with_tempdir();
        assert!(env.load_persisted().is_none());
    }

    #[test]
    fn save_and_load_persisted_round_trips_core_state() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.record_doc_read("index", 42);
        env.set_title("index", "Welcome");
        env.note_toctree("index", vec!["guide".to_string()]);
        env.save_persisted().unwrap();

        let loaded = env.load_persisted().expect("just-saved env should load");
        assert_eq!(loaded.all_docs.get("index"), Some(&42));
        assert_eq!(
            loaded.titles.get("index").map(String::as_str),
            Some("Welcome")
        );
        assert_eq!(
            loaded.toctree_includes.get("index"),
            Some(&vec!["guide".to_string()])
        );
        assert_eq!(loaded.config_hash, env.config.stable_hash());
    }

    #[test]
    fn apply_persisted_restores_state_onto_a_fresh_env() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.record_doc_read("index", 42);
        env.set_title("index", "Welcome");
        env.note_hidden_toctree("index", vec!["hidden".to_string()]);
        let persisted = env.to_persisted();

        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new(&env.srcdir, &[(".rst", "restructuredtext")]);
        let mut fresh = BuildEnvironment::new(config, project, &env.srcdir, &env.doctreedir);
        assert!(fresh.all_docs.is_empty());

        let hash = fresh.apply_persisted(persisted);
        assert_eq!(hash, env.config.stable_hash());
        assert_eq!(fresh.all_docs.get("index"), Some(&42));
        assert_eq!(fresh.get_title("index"), Some("Welcome"));
        assert_eq!(
            fresh.hidden_toctree_includes.get("index"),
            Some(&vec!["hidden".to_string()])
        );
    }

    #[test]
    fn load_persisted_returns_none_for_version_mismatch() {
        let (_tmp, env) = make_env_with_tempdir();
        let mut persisted = env.to_persisted();
        persisted.version = ENV_PERSISTED_VERSION + 1;
        let bytes = serde_json::to_vec(&persisted).unwrap();
        std::fs::write(env.persisted_path(), bytes).unwrap();
        assert!(env.load_persisted().is_none());
    }

    #[test]
    fn collect_ids_visits_root_then_children_preorder() {
        let mut tree = Doctree::new_document("test");
        let root = tree.root();
        let p1 = tree.append(root, NodeKind::Paragraph);
        let t1 = tree.append(p1, NodeKind::Text("hello".into()));
        let p2 = tree.append(root, NodeKind::Paragraph);
        let t2 = tree.append(p2, NodeKind::Text("world".into()));

        let mut ids = Vec::new();
        collect_ids(&tree, root, &mut ids);

        assert_eq!(ids, vec![root, p1, t1, p2, t2]);
    }

    #[test]
    fn collect_ids_excludes_detached_subtrees() {
        let mut tree = Doctree::new_document("test");
        let root = tree.root();
        let p1 = tree.append(root, NodeKind::Paragraph);
        let t1 = tree.append(p1, NodeKind::Text("kept".into()));
        let p2 = tree.append(root, NodeKind::Paragraph);
        tree.append(p2, NodeKind::Text("dropped".into()));

        // Detaching `p2` removes it (and its child) from `root`'s
        // children, so a reachability walk from `root` must not surface
        // either of them — unlike a raw `0..nodes_len()` arena scan,
        // which still visits their (now-orphaned) slots.
        tree.detach(p2);

        let mut ids = Vec::new();
        collect_ids(&tree, root, &mut ids);

        assert_eq!(ids, vec![root, p1, t1]);
    }

    #[test]
    fn parser_for_path_prefers_longest_suffix_and_defaults_to_rst() {
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![
                (".txt".into(), ConfigVal::Str("restructuredtext".into())),
                (".rst.txt".into(), ConfigVal::Str("myst".into())),
            ]),
        );
        let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        assert_eq!(env.parser_for_path(Path::new("guide.rst.txt")), "myst");
        assert_eq!(
            env.parser_for_path(Path::new("guide.unknown")),
            "restructuredtext"
        );
    }

    #[test]
    fn parse_source_rejects_unknown_parser() {
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(".foo".into(), ConfigVal::Str("unknown".into()))]),
        );
        let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        assert!(env.parse_source("guide", "body").is_err());
    }

    #[test]
    fn parse_source_supports_tex_document_format() {
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(".tex".into(), ConfigVal::Str("tex".into()))]),
        );
        let project = EnvProject::new("/tmp/src", &[(".tex", "tex")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        let tree = env
            .parse_source(
                "content",
                "\\title{Blueprint}\n\\section{Intro}\nHello world.\n",
            )
            .unwrap();
        let xml = docutilsrs::pseudo_xml(&tree);
        assert!(xml.contains("Intro"), "{xml}");
        assert!(xml.contains("Hello world."), "{xml}");
    }

    #[test]
    fn parse_source_respects_disabled_smartquotes() {
        let mut config = SphinxConfig::new_defaults();
        config.set("smartquotes", ConfigVal::Bool(false));
        let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");

        let tree = env.parse_source("guide", "one--two").unwrap();
        assert!(text_content(&tree).contains("one--two"));
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn recognizes_nbconvertrs_parser_format_ids() {
        assert!(is_nbconvertrs_parser("notebook"));
        assert!(is_nbconvertrs_parser("nbconvertrs"));
        assert!(is_nbconvertrs_parser("ipynb"));
        assert!(is_nbconvertrs_parser("py:percent"));
        assert!(is_nbconvertrs_parser("py:light"));
        assert!(!is_nbconvertrs_parser("rst"));
        assert!(!is_nbconvertrs_parser("py:unknown"));
        assert!(!is_nbconvertrs_parser("unknown:percent"));
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn parse_source_rejects_invalid_notebook_json() {
        docutilsrs::notebook_parser::register_notebook_parser().unwrap();
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(".ipynb".into(), ConfigVal::Str("notebook".into()))]),
        );
        let project = EnvProject::new("/tmp/src", &[(".ipynb", "notebook")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        let error = env
            .parse_source("broken.ipynb", "not-json")
            .unwrap_err()
            .to_string();
        assert!(error.contains("notebook error"));
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn parse_source_dispatches_ipynb_through_the_configured_parser() {
        docutilsrs::notebook_parser::register_notebook_parser().unwrap();
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(".ipynb".into(), ConfigVal::Str("notebook".into()))]),
        );
        let project = EnvProject::new("/tmp/src", &[(".ipynb", "notebook")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        let source = r##"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"cell_type":"markdown","id":"md-0","metadata":{},"source":"# Notebook title\n\nNotebook body.\n"}]}"##;
        let tree = env.parse_source("guide", source).unwrap();
        let text = text_content(&tree);
        assert!(text.contains("Notebook title"));
        assert!(text.contains("Notebook body."));
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn notebook_text_mode_keeps_markdown_literal_and_honors_raw_policy() {
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(".ipynb".into(), ConfigVal::Str("notebook".into()))]),
        );
        config.set("nb_markdown_format", ConfigVal::Str("txt".into()));
        config.set("raw_enabled", ConfigVal::Bool(false));
        let project = EnvProject::new("/tmp/src", &[(".ipynb", "notebook")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        let source = r##"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[{"cell_type":"markdown","id":"md-0","metadata":{},"source":".. raw:: html\n\n<script>literal</script>\n```python\nnot code\n```"},{"cell_type":"raw","id":"raw-0","metadata":{},"source":"unsafe raw cell"}]}"##;
        let tree = env.parse_source("guide", source).unwrap();
        assert!(
            !(0..tree.nodes_len()).any(|id| matches!(tree.node(id).kind, NodeKind::Raw { .. }))
        );
        assert!(
            !(0..tree.nodes_len())
                .any(|id| matches!(tree.node(id).kind, NodeKind::LiteralBlock { .. }))
        );
        assert!(text_content(&tree).contains(".. raw:: html"));
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn notebook_parser_uses_script_format_override_and_reports_unknown_markdown_mode() {
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(".py".into(), ConfigVal::Str("py:percent".into()))]),
        );
        config.set("nb_input_format", ConfigVal::Str("py:percent".into()));
        config.set("nb_markdown_format", ConfigVal::Str("text".into()));
        let project = EnvProject::new("/tmp/src", &[(".py", "py:percent")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        let tree = env
            .parse_source("script", "# %%\nprint('script')\n")
            .unwrap();
        assert!(
            (0..tree.nodes_len())
                .any(|id| matches!(tree.node(id).kind, NodeKind::LiteralBlock { .. }))
        );

        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(".ipynb".into(), ConfigVal::Str("notebook".into()))]),
        );
        config.set("nb_markdown_format", ConfigVal::Str("invalid".into()));
        let project = EnvProject::new("/tmp/src", &[(".ipynb", "notebook")]);
        let env = BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees");
        let error = env
            .parse_source(
                "guide",
                r#"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[]}"#,
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown nb_markdown_format"));
    }

    #[test]
    fn read_one_and_read_all_report_missing_sources() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.project.docnames.insert("missing".into());
        assert!(env.read_one("missing").is_err());
        assert!(env.read_all().is_err());
    }

    #[test]
    fn read_all_with_events_emits_source_and_doctree_payloads() {
        use crate::app_events::{AppEventManager, EventArg};
        use std::cell::RefCell;
        use std::rc::Rc;

        let (_tmp, mut env) = make_env_with_tempdir();
        write_src_file(&env, "index.rst", "Index\n=====\n\nBody.\n");
        env.find_files().unwrap();
        let events = AppEventManager::shared();
        let source_count = Rc::new(RefCell::new(0usize));
        let source_count_ref = Rc::clone(&source_count);
        events.borrow_mut().connect("source-read", 0, move |args| {
            if matches!(args.get(1), Some(EventArg::StrList(_))) {
                *source_count_ref.borrow_mut() += 1;
            }
            Ok(())
        });
        let doctree_count = Rc::new(RefCell::new(0usize));
        let doctree_count_ref = Rc::clone(&doctree_count);
        events.borrow_mut().connect("doctree-read", 0, move |args| {
            if matches!(args.first(), Some(EventArg::Doctree(_))) {
                *doctree_count_ref.borrow_mut() += 1;
            }
            Ok(())
        });

        let read = env.read_all_with_events(&events).unwrap();
        assert_eq!(read, vec!["index"]);
        assert_eq!(*source_count.borrow(), 1);
        assert_eq!(*doctree_count.borrow(), 1);
        assert_eq!(events.borrow().emitted(), &["source-read", "doctree-read"]);
    }

    #[test]
    fn read_all_without_events_processes_and_persists_found_docs() {
        let (_tmp, mut env) = make_env_with_tempdir();
        write_src_file(&env, "index.rst", "Index\n=====\n");
        write_src_file(&env, "other.rst", "Other\n=====\n");
        env.find_files().unwrap();

        let read = env.read_all().unwrap();

        assert_eq!(read, vec!["index", "other"]);
        assert!(env.has_stored_doctree("index"));
        assert!(env.has_stored_doctree("other"));
    }

    #[test]
    fn read_all_with_events_propagates_source_listener_errors() {
        use crate::app_events::AppEventManager;

        let (_tmp, mut env) = make_env_with_tempdir();
        write_src_file(&env, "index.rst", "Index\n=====\n");
        env.find_files().unwrap();
        let events = AppEventManager::shared();
        events.borrow_mut().connect("source-read", 0, |_args| {
            Err(crate::app_events::EventError("listener failed".into()))
        });

        let error = env.read_all_with_events(&events).unwrap_err().to_string();
        assert!(error.contains("listener failed"));
        assert!(!env.has_stored_doctree("index"));
    }

    #[test]
    fn read_all_with_events_propagates_doctree_listener_errors_after_persisting() {
        use crate::app_events::AppEventManager;

        let (_tmp, mut env) = make_env_with_tempdir();
        write_src_file(&env, "index.rst", "Index\n=====\n");
        env.find_files().unwrap();
        let events = AppEventManager::shared();
        events.borrow_mut().connect("doctree-read", 0, |_args| {
            Err(crate::app_events::EventError(
                "doctree listener failed".into(),
            ))
        });

        let error = env.read_all_with_events(&events).unwrap_err().to_string();

        assert!(error.contains("doctree listener failed"));
        assert!(env.has_stored_doctree("index"));
    }

    #[test]
    fn read_one_populates_domain_inventories_from_source() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.read_one_with_source(
            "index",
            ".. _label:\n\n.. rst:directive:: toctree\n\n.. glossary::\n\n   widget\n      A thing.\n\n.. py:module:: pkg.mod\n\n.. py:function:: greet(name)\n\n.. js:module:: widgets\n\n.. js:function:: render(el)\n\n.. index:: pair: foo; bar\n\nSee :ref:`label`.\n",
        )
        .unwrap();

        assert!(env.std_domain.anonlabels.contains_key("label"));
        assert!(env.std_domain.terms.contains_key("widget"));
        let domain_objects = env.domain_objects();
        let object_names = domain_objects
            .iter()
            .map(|(domain, entry)| (domain.as_str(), entry.name.as_str()))
            .collect::<Vec<_>>();
        assert!(object_names.contains(&("rst", "toctree")));
        assert!(object_names.contains(&("py", "pkg.mod.greet")));
        assert!(object_names.contains(&("js", "widgets.render")));
        assert!(!env.indexentries.get("index").unwrap().is_empty());
        assert_eq!(env.pending_xrefs.get("index").unwrap().len(), 1);
    }

    #[test]
    fn event_xref_resolves_to_declared_event_anchor() {
        let (_tmp, mut env) = make_env_with_tempdir();
        let source = "Events\n======\n\n.. event:: env-purge-doc (app, env, docname)\n\nSee :event:`env-purge-doc`.\n";
        env.read_one_with_source("events", source).unwrap();

        let mut tree = env.get_doctree("events").unwrap();
        env.resolve_xref_nodes(&mut tree, "events");
        env.resolve_xref_nodes(&mut tree, "events");

        let links = (0..tree.nodes_len())
            .filter(|&id| {
                matches!(
                    &tree.node(id).kind,
                    NodeKind::Reference { refuri, .. } if refuri == "#event-env-purge-doc"
                )
            })
            .count();
        assert_eq!(links, 1, "repeated xref resolution must be idempotent");
    }

    #[test]
    fn pep_role_renders_padded_external_url_with_title_and_fragment() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.config.set(
            "pep_base_url",
            ConfigVal::Str("https://peps.example.test/".to_string()),
        );
        let source = "See :pep:`695` and :pep:`Type parameters <440#type-parameters>`.\n";
        env.read_one_with_source("peps", source).unwrap();

        let mut tree = env.get_doctree("peps").unwrap();
        env.resolve_xref_nodes(&mut tree, "peps");

        let references = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Reference {
                    refuri, classes, ..
                } if classes == "pep reference external" => {
                    let strong = tree.node(id).children.first().copied()?;
                    let title = tree.node(strong).children.first().copied()?;
                    let NodeKind::Text(title) = &tree.node(title).kind else {
                        return None;
                    };
                    Some((refuri.as_str(), title.as_str()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            references,
            [
                ("https://peps.example.test/pep-0695/", "PEP 695"),
                (
                    "https://peps.example.test/pep-0440/#type-parameters",
                    "Type parameters",
                ),
            ]
        );
    }

    #[test]
    fn rfc_role_renders_external_url_with_title_and_fragment() {
        let (_tmp, mut env) = make_env_with_tempdir();
        env.config.set(
            "rfc_base_url",
            ConfigVal::Str("https://rfc.example.test/".to_string()),
        );
        let source = "See :rfc:`RFC 3986 section 4.4 <3986#section-4.4>` and :rfc:`2324`.\n";
        env.read_one_with_source("rfcs", source).unwrap();

        let mut tree = env.get_doctree("rfcs").unwrap();
        env.resolve_xref_nodes(&mut tree, "rfcs");

        let references = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Reference {
                    refuri, classes, ..
                } if classes == "rfc reference external" => {
                    let title = tree.node(id).children.first().copied()?;
                    let NodeKind::Text(title) = &tree.node(title).kind else {
                        return None;
                    };
                    Some((refuri.as_str(), title.as_str()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            references,
            [
                (
                    "https://rfc.example.test/rfc3986.html#section-4.4",
                    "RFC 3986 section 4.4",
                ),
                ("https://rfc.example.test/rfc2324.html", "RFC 2324"),
            ]
        );
    }

    #[test]
    fn resolve_references_covers_explicit_shortened_and_unresolved_targets() {
        let mut env = make_env();
        env.std_domain
            .note_label("target", "index", "target-id", "Target title");
        env.std_domain
            .note_label("pkg.target", "index", "pkg-target-id", "Package target");
        env.pending_xrefs.insert(
            "index".into(),
            vec![
                crate::domains::PendingXref {
                    domain: "std".into(),
                    reftype: "ref".into(),
                    target: "target".into(),
                    program: None,
                    explicit_title: Some("Custom title".into()),
                    line: 1,
                    shorten: false,
                },
                crate::domains::PendingXref {
                    domain: "std".into(),
                    reftype: "ref".into(),
                    target: "pkg.target".into(),
                    program: None,
                    explicit_title: None,
                    line: 2,
                    shorten: true,
                },
                crate::domains::PendingXref {
                    domain: "std".into(),
                    reftype: "ref".into(),
                    target: "pkg.missing".into(),
                    program: None,
                    explicit_title: None,
                    line: 3,
                    shorten: true,
                },
                crate::domains::PendingXref {
                    domain: "unknown".into(),
                    reftype: "ref".into(),
                    target: "missing".into(),
                    program: None,
                    explicit_title: None,
                    line: 4,
                    shorten: false,
                },
            ],
        );
        let resolutions = env.resolve_references("index");
        match &resolutions[0] {
            crate::domains::XrefResolution::Resolved { target, .. } => {
                assert_eq!(target.title, "Custom title")
            }
            _ => panic!("expected a resolved reference"),
        }
        match &resolutions[1] {
            crate::domains::XrefResolution::Resolved { target, .. } => {
                assert_eq!(target.title, "target")
            }
            _ => panic!("expected a resolved reference"),
        }
        assert!(matches!(
            &resolutions[2],
            crate::domains::XrefResolution::Unresolved { .. }
        ));
        match &resolutions[3] {
            crate::domains::XrefResolution::Unresolved { warning, .. } => {
                assert!(warning.contains("missing"))
            }
            _ => panic!("expected an unresolved reference with a warning"),
        }
        assert!(env.resolve_references("absent").is_empty());
        assert_eq!(env.resolve_all_references().len(), 1);
    }

    #[test]
    fn resolve_xref_nodes_rewrites_links_and_honors_disabled_and_extlinks() {
        let mut env = make_env();
        env.std_domain
            .note_label("target", "index", "target-id", "Target title");
        env.config.set(
            "extlinks",
            ConfigVal::Map(vec![(
                "issue".into(),
                ConfigVal::List(vec![
                    ConfigVal::Str("https://tracker.test/%s".into()),
                    ConfigVal::Str("Issue %s".into()),
                ]),
            )]),
        );

        let mut tree = Doctree::new_document("index");
        let root = tree.root();
        let ref_id = tree.append(
            root,
            NodeKind::Inline {
                classes: "ref".into(),
            },
        );
        tree.append(ref_id, NodeKind::Text("target".into()));
        let disabled = tree.append(
            root,
            NodeKind::Inline {
                classes: "ref".into(),
            },
        );
        tree.append(disabled, NodeKind::Text("!target".into()));
        let external = tree.append(
            root,
            NodeKind::Inline {
                classes: "issue".into(),
            },
        );
        tree.append(external, NodeKind::Text("42".into()));
        let unknown = tree.append(
            root,
            NodeKind::Inline {
                classes: "unknown".into(),
            },
        );
        tree.append(unknown, NodeKind::Text("text".into()));
        let unknown_rst = tree.append(
            root,
            NodeKind::Inline {
                classes: "rst:unknown".into(),
            },
        );
        tree.append(unknown_rst, NodeKind::Text("directive".into()));

        env.resolve_xref_nodes(&mut tree, "index");
        match &tree.node(ref_id).kind {
            NodeKind::Reference { refuri, .. } => assert_eq!(refuri, "#target-id"),
            _ => panic!("expected a local reference"),
        }
        let span_id = tree.node(ref_id).children[0];
        match &tree.node(span_id).kind {
            NodeKind::Inline { classes } => assert_eq!(classes, "std std-ref"),
            _ => panic!("expected an inline reference label"),
        }
        assert!(matches!(tree.node(disabled).kind, NodeKind::Inline { .. }));
        match &tree.node(external).kind {
            NodeKind::Reference { refuri, classes, .. } => {
                assert_eq!(refuri, "https://tracker.test/42");
                assert!(classes.contains("extlink-issue"));
            }
            _ => panic!("expected an external issue reference"),
        }
        assert!(matches!(tree.node(unknown).kind, NodeKind::Inline { .. }));
        assert!(matches!(
            tree.node(unknown_rst).kind,
            NodeKind::Inline { .. }
        ));
    }

    #[test]
    fn resolve_xref_nodes_keeps_bang_disabled_roles_disabled_across_repeated_passes() {
        let mut env = make_env();
        env.std_domain.note_object(
            "confval",
            "html_sidebars",
            "config",
            "confval-html_sidebars",
        );
        env.py_domain
            .note_object("data", "root_doc", "templating", "root_doc", "");

        let mut tree = Doctree::new_document("index");
        let root = tree.root();
        let confval = tree.append(
            root,
            NodeKind::Inline {
                classes: "confval".into(),
            },
        );
        tree.append(confval, NodeKind::Text("!html_sidebars".into()));
        let py_data = tree.append(
            root,
            NodeKind::PendingXref {
                reftype: "data".into(),
                reftarget: "!root_doc".into(),
                refdoc: "index".into(),
                refdomain: "py".into(),
                refprogram: None,
                refexplicit: false,
                warn_missing: true,
            },
        );
        tree.append(py_data, NodeKind::Text("!root_doc".into()));

        env.resolve_xref_nodes(&mut tree, "index");
        env.resolve_xref_nodes(&mut tree, "index");

        assert!(matches!(tree.node(confval).kind, NodeKind::Inline { .. }));
        assert!(matches!(tree.node(py_data).kind, NodeKind::Inline { .. }));
        let html = docutilsrs::html5_writer::html5(
            &tree,
            &docutilsrs::cli::Html5Options::default(),
            &docutilsrs::cli::CommonOptions::default(),
        );
        assert!(!html.contains("<a "), "{html}");
        assert!(!html.contains("!html_sidebars"), "{html}");
        assert!(!html.contains("!root_doc"), "{html}");
        assert!(html.contains("html_sidebars"), "{html}");
        assert!(html.contains("root_doc"), "{html}");
    }

    #[test]
    fn resolve_doc_pending_xrefs_handles_resolved_and_unresolved_titles() {
        let add_doc_xref = |tree: &mut Doctree, target: &str, text: &str, explicit: bool| {
            let root = tree.root();
            let id = tree.append(
                root,
                NodeKind::PendingXref {
                    reftype: "doc".into(),
                    reftarget: target.into(),
                    refdoc: "index".into(),
                    refdomain: String::new(),
                    refprogram: None,
                    refexplicit: explicit,
                    warn_missing: false,
                },
            );
            tree.append(id, NodeKind::Text(text.into()));
            id
        };

        let mut env = make_env();
        env.project.docnames.insert("guide".into());
        env.set_title("guide", "Guide");

        let mut tree = Doctree::new_document("index");
        let resolved = add_doc_xref(&mut tree, "guide", "guide", false);
        let explicit = add_doc_xref(&mut tree, "missing", "Friendly guide", true);
        let shortened = add_doc_xref(&mut tree, "~pkg.Widget", "pkg.Widget", false);
        let unchanged = add_doc_xref(&mut tree, "missing", "missing", false);

        env.resolve_xref_nodes(&mut tree, "index");

        assert!(matches!(
            tree.node(resolved).kind,
            NodeKind::Reference { .. }
        ));
        for (id, expected_text) in [
            (explicit, "Friendly guide"),
            (shortened, "Widget"),
            (unchanged, "missing"),
        ] {
            match &tree.node(id).kind {
                NodeKind::Inline { classes } => assert_eq!(classes, "xref doc"),
                _ => panic!("expected an unresolved document reference placeholder"),
            }
            let title_id = tree.node(id).children[0];
            match &tree.node(title_id).kind {
                NodeKind::Text(text) => assert_eq!(text, expected_text),
                _ => panic!("expected document reference title text"),
            }
        }
    }

    #[test]
    fn resolve_python_method_xrefs_relative_to_the_enclosing_class() {
        let mut env = make_env();
        let source = ".. py:module:: pkg\n\n.. py:class:: Widget\n\n   .. py:method:: connect()\n\n      See :meth:`disconnect`.\n\n   .. py:method:: disconnect()\n";
        env.note_domain_data("api", source);
        let mut tree = env.parse_source("api", source).unwrap();

        env.resolve_xref_nodes(&mut tree, "api");

        let reference_uris = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Reference { refuri, .. } => Some(refuri.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(reference_uris.contains(&"#pkg.Widget.disconnect"));
    }

    #[test]
    fn javascript_object_ids_preserve_case_and_follow_module_context() {
        let env = make_env();
        let tree = env
            .parse_source(
                "api",
                ".. js:module:: widgets\n\n.. js:function:: getJSON(url)\n\n.. js:class:: MyAnimal(name)\n",
            )
            .unwrap();
        let ids = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::ObjectDescription { classes, ids, .. }
                    if classes.split_whitespace().any(|class| class == "js") =>
                {
                    Some(ids.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>();

        assert!(ids.contains(&"widgets.getJSON"), "JavaScript ids: {ids:?}");
        assert!(ids.contains(&"widgets.MyAnimal"), "JavaScript ids: {ids:?}");
    }

    #[test]
    fn resolve_signature_references_links_local_types_to_same_document_fragments() {
        let mut env = make_env();
        let source = ".. py:module:: pkg\n\n.. py:class:: Widget\n\n.. py:function:: consume(value: Widget)\n";
        env.note_domain_data("api", source);
        let mut tree = env.parse_source("api", source).unwrap();

        env.resolve_xref_nodes(&mut tree, "api");

        let reference_uris = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::ObjectDescription {
                    signature_references,
                    ..
                } => Some(signature_references),
                _ => None,
            })
            .flatten()
            .map(|reference| reference.uri.as_str())
            .collect::<Vec<_>>();
        assert!(reference_uris.contains(&"#pkg.Widget"));
    }

    #[test]
    fn attribute_string_defaults_are_not_resolved_as_type_aliases() {
        let mut env = make_env();
        env.py_domain
            .note_object("module", "latex", "latex", "module-latex", "");
        let mut tree = Doctree::new_document("api");
        let attribute = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py attribute".into(),
                ids: "sphinx.builders.latex.LaTeXBuilder.name".into(),
                no_contents_entry: false,
                sig_text: "name = 'latex'".into(),
                signature_references: Vec::new(),
                source_link: None,
            },
        );

        env.resolve_xref_nodes(&mut tree, "api");

        match &tree.node(attribute).kind {
            NodeKind::ObjectDescription {
                signature_references,
                ..
            } => assert!(signature_references.is_empty()),
            _ => panic!("expected an attribute object description"),
        }
    }

    #[test]
    fn resolve_signature_references_links_types_from_other_documents() {
        let mut env = make_env();
        env.note_domain_data(
            "types",
            ".. py:module:: pkg.types\n\n.. py:class:: Widget\n",
        );
        let source = ".. py:module:: pkg.client\n\n.. py:function:: consume(value: Widget)\n";
        env.note_domain_data("consumer", source);
        let mut tree = env.parse_source("consumer", source).unwrap();

        env.resolve_xref_nodes(&mut tree, "consumer");

        let reference = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::ObjectDescription {
                    sig_text,
                    signature_references,
                    ..
                } if sig_text.contains("consume") => Some(signature_references),
                _ => None,
            })
            .flatten()
            .find(|reference| reference.uri.ends_with("#pkg.types.Widget"))
            .expect("consume should reference the external Widget type");
        assert!(!reference.uri.starts_with('#'));
    }

    #[test]
    fn resolve_local_signature_xref_uses_only_unambiguous_short_names() {
        let mut env = make_env();
        env.note_domain_data(
            "first",
            ".. py:module:: pkg.first\n\n.. py:class:: Widget\n\n.. py:class:: Gadget\n",
        );

        let unique = env.resolve_local_signature_xref("consumer", "unknown", "Widget");
        let target = unique.expect("Widget should resolve while its name is unambiguous");
        assert_eq!(target.docname, "first");

        env.note_domain_data(
            "second",
            ".. py:module:: pkg.second\n\n.. py:class:: Widget\n",
        );
        assert!(
            env.resolve_local_signature_xref("consumer", "unknown", "Widget")
                .is_none()
        );
    }

    #[test]
    fn python_docfields_group_parameters_and_normalize_returns() {
        let env = make_env();
        let source = ".. py:module:: pkg\n\n.. py:class:: Widget\n\n   :param first: First description.\n   :param second: Second description.\n   :return: Result description.\n   :type result: pkg.Widget\n   :type leading_underscore: _Widget\n   :type dotted_underscore: pkg._Widget\n   :type underscore_member: Widget_Name\n   :type hyphenated: Widget-type\n   :type invalid_separator: pkg. Widget\n   :type trailing_dot: pkg.\n";
        let tree = env.parse_source("api", source).unwrap();
        let field_list = (0..tree.nodes_len())
            .find(|&id| matches!(tree.node(id).kind, NodeKind::FieldList))
            .expect("Python docfield list should remain in the doctree");
        let fields = &tree.node(field_list).children;

        assert_eq!(fields.len(), 9);
        let parameter_name = tree.node(fields[0]).children[0];
        assert!(matches!(
            tree.node(parameter_name).kind,
            NodeKind::FieldName
        ));
        assert_eq!(
            tree.node(tree.node(parameter_name).children[0]).kind,
            NodeKind::Text("Parameters:".into())
        );
        let parameter_body = tree.node(fields[0]).children[1];
        let bullet_list = tree.node(parameter_body).children[0];
        assert!(matches!(
            tree.node(bullet_list).kind,
            NodeKind::BulletList { .. }
        ));
        assert_eq!(tree.node(bullet_list).children.len(), 2);
        let visible_parameter_text = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert!(visible_parameter_text.contains("first"));
        assert!(visible_parameter_text.contains("First description."));
        assert!(visible_parameter_text.contains("second"));
        assert!(visible_parameter_text.contains("Second description."));

        let return_name = tree.node(fields[1]).children[0];
        let return_text = tree.node(return_name).children[0];
        assert_eq!(
            tree.node(return_text).kind,
            NodeKind::Text("Returns:".into())
        );

        let type_field = fields[2];
        let type_field_name = tree.node(type_field).children[0];
        assert_eq!(
            tree.node(tree.node(type_field_name).children[0]).kind,
            NodeKind::Text("type result".into())
        );
        let type_field_body = tree.node(type_field).children[1];
        let type_paragraph = tree.node(type_field_body).children[0];
        let type_reference = tree.node(type_paragraph).children[0];
        let expected_xref = |target: &str| NodeKind::PendingXref {
            reftype: "class".into(),
            reftarget: target.into(),
            refdoc: String::new(),
            refdomain: "py".into(),
            refprogram: None,
            refexplicit: false,
            warn_missing: true,
        };
        assert_eq!(tree.node(type_reference).kind, expected_xref("pkg.Widget"));

        for (field_index, target) in [
            (3, "_Widget"),
            (4, "pkg._Widget"),
            (5, "Widget_Name"),
        ] {
            let body = tree.node(fields[field_index]).children[1];
            let paragraph = tree.node(body).children[0];
            let reference = tree.node(paragraph).children[0];
            assert_eq!(tree.node(reference).kind, expected_xref(target));
        }

        let hyphenated = tree.node(fields[6]).children[1];
        let hyphenated_paragraph = tree.node(hyphenated).children[0];
        let hyphenated_children = &tree.node(hyphenated_paragraph).children;
        assert_eq!(
            tree.node(hyphenated_children[0]).kind,
            expected_xref("Widget")
        );
        assert_eq!(
            tree.node(hyphenated_children[1]).kind,
            NodeKind::Text("-".into())
        );
        assert_eq!(
            tree.node(hyphenated_children[2]).kind,
            expected_xref("type")
        );

        let invalid_separator = tree.node(fields[7]).children[1];
        let invalid_separator_paragraph = tree.node(invalid_separator).children[0];
        let invalid_separator_children = &tree.node(invalid_separator_paragraph).children;
        assert_eq!(
            tree.node(invalid_separator_children[0]).kind,
            expected_xref("pkg")
        );
        assert_eq!(
            tree.node(invalid_separator_children[1]).kind,
            NodeKind::Text(".".into())
        );
        assert_eq!(
            tree.node(invalid_separator_children[2]).kind,
            NodeKind::Text(" ".into())
        );

        let trailing_dot = tree.node(fields[8]).children[1];
        let trailing_dot_paragraph = tree.node(trailing_dot).children[0];
        let trailing_dot_children = &tree.node(trailing_dot_paragraph).children;
        assert_eq!(
            tree.node(trailing_dot_children[0]).kind,
            expected_xref("pkg")
        );
        assert_eq!(
            tree.node(trailing_dot_children[1]).kind,
            NodeKind::Text(".".into())
        );
    }

    #[test]
    fn python_docfields_preserve_type_field_without_body() {
        let mut tree = Doctree::new_document("api");
        let object = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py class".into(),
                ids: String::new(),
                no_contents_entry: false,
                sig_text: "Widget".into(),
                signature_references: Vec::new(),
                source_link: None,
            },
        );
        let field_list = tree.append(object, NodeKind::FieldList);
        let field = tree.append(field_list, NodeKind::Field);
        let field_name = tree.append(field, NodeKind::FieldName);
        tree.append(field_name, NodeKind::Text("type result".into()));

        apply_python_docfield_transform(&mut tree);

        assert_eq!(tree.node(field).children, vec![field_name]);
    }

    #[test]
    fn python_type_alias_docfield_updates_signature() {
        let env = make_env();
        let source = "\
.. py:type:: Alias

   :type target: pkg.Widget
   :canonical: pkg.Widget
";
        let tree = env.parse_source("type-alias", source).unwrap();
        let html = docutilsrs::html5_writer::html5(
            &tree,
            &docutilsrs::cli::Html5Options::default(),
            &docutilsrs::cli::CommonOptions::default(),
        );

        assert!(html.contains("Alias = pkg.Widget"), "{html}");
        assert!(!html.contains("<dt>canonical</dt>"), "{html}");
    }

    #[test]
    fn python_type_alias_ignores_malformed_docfields() {
        let mut tree = Doctree::new_document("type-alias");
        let object = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py type".into(),
                ids: String::new(),
                no_contents_entry: false,
                sig_text: "Alias".into(),
                signature_references: Vec::new(),
                source_link: None,
            },
        );
        let field_list = tree.append(object, NodeKind::FieldList);

        let invalid_name = tree.append(field_list, NodeKind::Field);
        tree.append(invalid_name, NodeKind::Text("not a field name".into()));
        tree.append(invalid_name, NodeKind::FieldBody);

        let invalid_body = tree.append(field_list, NodeKind::Field);
        let name = tree.append(invalid_body, NodeKind::FieldName);
        tree.append(name, NodeKind::Text("ordinary".into()));
        let body = tree.append(invalid_body, NodeKind::Paragraph);
        tree.append(body, NodeKind::Text("description".into()));

        let canonical = tree.append(field_list, NodeKind::Field);
        let canonical_name = tree.append(canonical, NodeKind::FieldName);
        tree.append(canonical_name, NodeKind::Text("canonical".into()));
        let canonical_body = tree.append(canonical, NodeKind::FieldBody);
        let paragraph = tree.append(canonical_body, NodeKind::Paragraph);
        tree.append(paragraph, NodeKind::Text("pkg.Widget".into()));

        apply_python_docfield_transform(&mut tree);

        assert_eq!(
            tree.node(object).kind,
            NodeKind::ObjectDescription {
                classes: "py type".into(),
                ids: String::new(),
                no_contents_entry: false,
                sig_text: "Alias = pkg.Widget".into(),
                signature_references: Vec::new(),
                source_link: None,
            }
        );
        assert_eq!(tree.node(field_list).children, vec![invalid_name, invalid_body]);
    }

    #[test]
    fn resolve_signature_references_link_quoted_builtin_types() {
        let (_temp, mut env) = make_env_with_tempdir();
        let base_url = "https://docs.python.org/3/";
        let inventory_url = format!("{base_url}objects.inv");
        env.config.set(
            "extensions",
            ConfigVal::List(vec![ConfigVal::Str("sphinx.ext.intersphinx".into())]),
        );
        env.config.set(
            "intersphinx_mapping",
            ConfigVal::Map(vec![(
                "python".into(),
                ConfigVal::List(vec![
                    ConfigVal::Str(base_url.into()),
                    ConfigVal::Str(inventory_url),
                ]),
            )]),
        );
        let cache_dir = env.doctreedir.join("__intersphinx_cache__");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let inventory = crate::intersphinx::dumps(
            "Python",
            "3",
            &[crate::intersphinx::InventoryEntry {
                name: "str".into(),
                item_type: "py:class".into(),
                priority: 1,
                uri: "library/stdtypes.html#str".into(),
                display_name: "-".into(),
            }],
        )
        .unwrap();
        std::fs::write(cache_dir.join("python_objects.inv"), inventory).unwrap();

        env.read_one_with_source(
            "api",
            ".. py:module:: pkg\n\n.. py:function:: parse(value: 'str') -> 'str'\n",
        )
        .unwrap();
        let mut tree = env.get_doctree("api").unwrap();
        env.resolve_xref_nodes(&mut tree, "api");

        let references = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::ObjectDescription {
                    classes,
                    signature_references,
                    ..
                } if classes.split_whitespace().any(|class| class == "py") => {
                    Some(signature_references)
                }
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        assert_eq!(references.len(), 2, "{references:?}");
        assert!(
            references.iter().all(|reference| {
                reference.uri == "https://docs.python.org/3/library/stdtypes.html#str"
            }),
            "{references:?}"
        );
    }

    #[test]
    fn resolve_xref_nodes_uses_cached_intersphinx_objects() {
        let temp = tempfile::tempdir().unwrap();
        let doctreedir = temp.path().join("doctrees");
        let cache_dir = doctreedir.join("__intersphinx_cache__");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "extensions",
            ConfigVal::List(vec![ConfigVal::Str("sphinx.ext.intersphinx".into())]),
        );
        config.set(
            "intersphinx_mapping",
            ConfigVal::Map(vec![
                (
                    "python".into(),
                    ConfigVal::List(vec![
                        ConfigVal::Str("https://docs.python.org/3/".into()),
                        ConfigVal::Str("objects.inv".into()),
                    ]),
                ),
                (
                    "readthedocs".into(),
                    ConfigVal::List(vec![
                        ConfigVal::Str("https://docs.readthedocs.io/en/stable".into()),
                        ConfigVal::Str("objects.inv".into()),
                    ]),
                ),
            ]),
        );
        let project = EnvProject::new(temp.path(), &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(config, project, temp.path(), &doctreedir);
        env.py_domain.note_object(
            "module",
            "sphinx.builders.gettext",
            "usage/builders/index",
            "module-sphinx.builders.gettext",
            "",
        );
        let inventory = crate::intersphinx::dumps(
            "Python",
            "3",
            &[
                crate::intersphinx::InventoryEntry {
                    name: "str".into(),
                    item_type: "py:class".into(),
                    priority: 1,
                    uri: "builtins/stdtypes.html#str".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "re.Pattern".into(),
                    item_type: "py:class".into(),
                    priority: 1,
                    uri: "library/re.html#re.Pattern".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "int".into(),
                    item_type: "py:class".into(),
                    priority: 1,
                    uri: "builtins/functions.html#int".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "sys.path".into(),
                    item_type: "py:data".into(),
                    priority: 1,
                    uri: "library/sys.html#sys.path".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "None".into(),
                    item_type: "py:data".into(),
                    priority: 1,
                    uri: "library/constants.html#None".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "list".into(),
                    item_type: "py:class".into(),
                    priority: 1,
                    uri: "builtins/stdtypes.html#list".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "tuple".into(),
                    item_type: "py:class".into(),
                    priority: 1,
                    uri: "builtins/stdtypes.html#tuple".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "type".into(),
                    item_type: "py:class".into(),
                    priority: 1,
                    uri: "builtins/functions.html#type".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "Exception".into(),
                    item_type: "py:exception".into(),
                    priority: 1,
                    uri: "builtins/exceptions.html#Exception".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "specialnames".into(),
                    item_type: "std:label".into(),
                    priority: 1,
                    uri: "reference/datamodel.html#specialnames".into(),
                    display_name: "'dunder' names".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "type".into(),
                    item_type: "std:label".into(),
                    priority: 1,
                    uri: "reference/simple_stmts.html#type".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "-v".into(),
                    item_type: "std:cmdoption".into(),
                    priority: 1,
                    uri: "using/cmdline.html#cmdoption-v".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "PendingDeprecationWarning".into(),
                    item_type: "py:exception".into(),
                    priority: 1,
                    uri: "builtins/exceptions.html#PendingDeprecationWarning".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "DeprecationWarning".into(),
                    item_type: "py:exception".into(),
                    priority: 1,
                    uri: "builtins/exceptions.html#DeprecationWarning".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "typing.Annotated".into(),
                    item_type: "py:data".into(),
                    priority: 1,
                    uri: "library/typing.html#typing.Annotated".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "gettext".into(),
                    item_type: "py:module".into(),
                    priority: 0,
                    uri: "library/gettext.html#module-gettext".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "PyObject".into(),
                    item_type: "c:type".into(),
                    priority: 1,
                    uri: "c-api/structures.html#c.PyObject".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "PyTypeObject".into(),
                    item_type: "c:type".into(),
                    priority: 1,
                    uri: "c-api/type.html#c.PyTypeObject".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "Py_ssize_t".into(),
                    item_type: "c:type".into(),
                    priority: 1,
                    uri: "c-api/intro.html#c.Py_ssize_t".into(),
                    display_name: "-".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "tutorial/index".into(),
                    item_type: "std:doc".into(),
                    priority: 1,
                    uri: "tutorial/index.html".into(),
                    display_name: "Tutorial".into(),
                },
            ],
        )
        .unwrap();
        std::fs::write(cache_dir.join("python_objects.inv"), inventory).unwrap();
        let readthedocs_inventory = crate::intersphinx::dumps(
            "Read the Docs",
            "stable",
            &[
                crate::intersphinx::InventoryEntry {
                    name: "tutorial/index".into(),
                    item_type: "std:doc".into(),
                    priority: 1,
                    uri: "tutorial/index.html".into(),
                    display_name: "Tutorial".into(),
                },
                crate::intersphinx::InventoryEntry {
                    name: "tutorial/index:creating a read the docs account".into(),
                    item_type: "std:label".into(),
                    priority: 1,
                    uri: "tutorial/index.html#creating-a-read-the-docs-account".into(),
                    display_name: "Creating a Read the Docs account".into(),
                },
            ],
        )
        .unwrap();
        std::fs::write(
            cache_dir.join("readthedocs_objects.inv"),
            readthedocs_inventory,
        )
        .unwrap();

        let alias_source = ".. py:type:: StrPattern\n   :canonical: str | re.Pattern[str]\n";
        let mut alias_tree = env.parse_source("type-alias", alias_source).unwrap();
        env.resolve_xref_nodes(&mut alias_tree, "type-alias");
        let (alias_signature, alias_references) = (0..alias_tree.nodes_len())
            .find_map(|id| match &alias_tree.node(id).kind {
                NodeKind::ObjectDescription {
                    sig_text,
                    signature_references,
                    ..
                } => Some((sig_text, signature_references)),
                _ => None,
            })
            .expect("canonical Python type alias should be an object description");
        assert_eq!(alias_signature, "StrPattern = str | re.Pattern[str]");
        assert!(alias_references.iter().any(|reference| {
            reference.uri == "https://docs.python.org/3/builtins/stdtypes.html#str"
        }));
        assert!(alias_references.iter().any(|reference| {
            reference.uri == "https://docs.python.org/3/library/re.html#re.Pattern"
        }));

        let parameter_source =
            ".. py:function:: send_message(sender)\n\n   :param str sender: The sender.\n";
        let mut parameter_tree = env
            .parse_source("typed-parameter", parameter_source)
            .unwrap();
        env.resolve_xref_nodes(&mut parameter_tree, "typed-parameter");
        assert!(reference_uris(&parameter_tree)
            .contains(&"https://docs.python.org/3/builtins/stdtypes.html#str"));

        let label_source = "See :ref:`'dunder' names <python:specialnames>`.\n";
        let mut label_tree = env.parse_source("external-label", label_source).unwrap();
        env.resolve_xref_nodes(&mut label_tree, "external-label");
        assert!(reference_uris(&label_tree)
            .contains(&"https://docs.python.org/3/reference/datamodel.html#specialnames"));

        let doc_source = "See :doc:`readthedocs:tutorial/index`.\n";
        let mut doc_tree = env.parse_source("external-python-doc", doc_source).unwrap();
        env.resolve_xref_nodes(&mut doc_tree, "external-python-doc");
        assert!(reference_uris(&doc_tree)
            .contains(&"https://docs.readthedocs.io/en/stable/tutorial/index.html"));

        let external_label_source =
            "See :ref:`readthedocs:tutorial/index:Creating a Read the Docs account`.\n";
        let mut external_label_tree = env
            .parse_source("external-rtd-label", external_label_source)
            .unwrap();
        env.resolve_xref_nodes(&mut external_label_tree, "external-rtd-label");
        assert!(reference_uris(&external_label_tree)
            .contains(&"https://docs.readthedocs.io/en/stable/tutorial/index.html#creating-a-read-the-docs-account"));

        let standard_source = "See :keyword:`type` and :option:`-v`.\n";
        let mut standard_tree = env
            .parse_source("external-standard-roles", standard_source)
            .unwrap();
        env.resolve_xref_nodes(&mut standard_tree, "external-standard-roles");
        let standard_uris = reference_uris(&standard_tree);
        for uri in [
            "https://docs.python.org/3/reference/simple_stmts.html#type",
            "https://docs.python.org/3/using/cmdline.html#cmdoption-v",
        ] {
            assert!(
                standard_uris.contains(&uri),
                "{uri}: {}",
                docutilsrs::pseudo_xml(&standard_tree)
            );
        }

        let exception_source =
            "See :exc:`python:PendingDeprecationWarning` and :exc:`python:DeprecationWarning`.\n";
        let mut exception_tree = env
            .parse_source("external-python-exceptions", exception_source)
            .unwrap();
        env.resolve_xref_nodes(&mut exception_tree, "external-python-exceptions");
        let exception_uris = reference_uris(&exception_tree);
        for warning in ["PendingDeprecationWarning", "DeprecationWarning"] {
            let expected_uri =
                format!("https://docs.python.org/3/builtins/exceptions.html#{warning}");
            assert!(exception_uris.contains(&expected_uri.as_str()));
        }

        let annotated_source = "See :py:class:`~typing.Annotated`.\n";
        let mut annotated_tree = env
            .parse_source("unresolved-python-class", annotated_source)
            .unwrap();
        env.resolve_xref_nodes(&mut annotated_tree, "unresolved-python-class");
        assert!(reference_uris(&annotated_tree)
            .iter()
            .all(|uri| !uri.contains("typing.html#typing.Annotated")));

        let module_source = "See :mod:`gettext`.\n";
        let mut module_tree = env
            .parse_source("external-python-module", module_source)
            .unwrap();
        env.resolve_xref_nodes(&mut module_tree, "external-python-module");
        assert!(reference_uris(&module_tree)
            .contains(&"https://docs.python.org/3/library/gettext.html#module-gettext"));

        let c_source = ".. c:function:: PyObject *PyType_GenericAlloc(PyTypeObject *type, Py_ssize_t nitems)\n";
        let mut c_tree = env.parse_source("external-c-signature", c_source).unwrap();
        env.resolve_xref_nodes(&mut c_tree, "external-c-signature");
        let (c_signature, c_references) = (0..c_tree.nodes_len())
            .find_map(|id| match &c_tree.node(id).kind {
                NodeKind::ObjectDescription {
                    sig_text,
                    signature_references,
                    ..
                } => Some((sig_text, signature_references)),
                _ => None,
            })
            .expect("C function signature should be registered");
        assert!(c_signature.contains("PyType_GenericAlloc"));
        let resolved_types = c_references
            .iter()
            .map(|reference| {
                (
                    &c_signature[reference.start..reference.end],
                    reference.uri.as_str(),
                )
            })
            .collect::<Vec<_>>();
        for (type_name, uri) in [
            (
                "PyObject",
                "https://docs.python.org/3/c-api/structures.html#c.PyObject",
            ),
            (
                "PyTypeObject",
                "https://docs.python.org/3/c-api/type.html#c.PyTypeObject",
            ),
            (
                "Py_ssize_t",
                "https://docs.python.org/3/c-api/intro.html#c.Py_ssize_t",
            ),
        ] {
            assert!(resolved_types.contains(&(type_name, uri)));
        }

        let mut tree = Doctree::new_document("index");
        let builtin = tree.append(
            tree.root(),
            NodeKind::Inline {
                classes: "py:class".into(),
            },
        );
        tree.append(builtin, NodeKind::Text("builtins.str".into()));
        let path = tree.append(
            tree.root(),
            NodeKind::Inline {
                classes: "py:data".into(),
            },
        );
        tree.append(path, NodeKind::Text("sys.path".into()));
        let signature = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py function".into(),
                ids: "sample".into(),
                no_contents_entry: false,
                sig_text: "sample(value: str) -> None".into(),
                signature_references: Vec::new(),
                source_link: None,
            },
        );
        let event_signature = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py method".into(),
                ids: "sphinx.events.EventManager.emit".into(),
                no_contents_entry: false,
                sig_text: "emit(name: str, *args: Any, allowed_exceptions: tuple[type[Exception], ...] = ()) -> list[Any]".into(),
                signature_references: Vec::new(),
                source_link: None,
            },
        );
        let forward_signature = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py py function".into(),
                ids: "cut_lines".into(),
                no_contents_entry: false,
                sig_text: "cut_lines(pre: 'int', post: 'int' = 0)".into(),
                signature_references: Vec::new(),
                source_link: None,
            },
        );

        env.resolve_xref_nodes(&mut tree, "index");

        match &tree.node(builtin).kind {
            NodeKind::Reference { refuri, classes, .. } => assert_eq!(
                (refuri.as_str(), classes.as_str()),
                (
                    "https://docs.python.org/3/builtins/stdtypes.html#str",
                    "reference external"
                ),
                "builtins.str resolved as {:?}",
                tree.node(builtin).kind
            ),
            _ => panic!("builtins.str resolved as {:?}", tree.node(builtin).kind),
        }
        match &tree.node(path).kind {
            NodeKind::Reference { refuri, classes, .. } => assert_eq!(
                (refuri.as_str(), classes.as_str()),
                (
                    "https://docs.python.org/3/library/sys.html#sys.path",
                    "reference external"
                ),
                "sys.path resolved as {:?}",
                tree.node(path).kind
            ),
            _ => panic!("sys.path resolved as {:?}", tree.node(path).kind),
        }
        let signature_references = match &tree.node(signature).kind {
            NodeKind::ObjectDescription {
                signature_references,
                ..
            } => signature_references,
            _ => panic!("signature object description changed node kind"),
        };
        assert_eq!(signature_references.len(), 2);
        assert!(signature_references.iter().any(|reference| {
            reference.uri == "https://docs.python.org/3/builtins/stdtypes.html#str"
        }));
        assert!(signature_references.iter().any(|reference| {
            reference.uri == "https://docs.python.org/3/library/constants.html#None"
        }));
        let event_references = match &tree.node(event_signature).kind {
            NodeKind::ObjectDescription {
                signature_references,
                ..
            } => signature_references,
            _ => panic!("event signature object description changed node kind"),
        };
        for (target, uri) in [
            (
                "str",
                "https://docs.python.org/3/builtins/stdtypes.html#str",
            ),
            (
                "list",
                "https://docs.python.org/3/builtins/stdtypes.html#list",
            ),
            (
                "tuple",
                "https://docs.python.org/3/builtins/stdtypes.html#tuple",
            ),
            (
                "type",
                "https://docs.python.org/3/builtins/functions.html#type",
            ),
            (
                "Exception",
                "https://docs.python.org/3/builtins/exceptions.html#Exception",
            ),
        ] {
            assert!(
                event_references
                    .iter()
                    .any(|reference| reference.uri == uri),
                "{target} should resolve from the nested event signature: {event_references:?}"
            );
        }
        let forward_references = match &tree.node(forward_signature).kind {
            NodeKind::ObjectDescription {
                signature_references,
                ..
            } => signature_references,
            _ => panic!("forward-reference signature changed node kind"),
        };
        assert_eq!(forward_references.len(), 2);
        assert!(
            forward_references.iter().all(|reference| {
                reference.uri == "https://docs.python.org/3/builtins/functions.html#int"
            }),
            "quoted int annotations should resolve externally: {forward_references:?}"
        );
    }

    #[test]
    fn c_and_cpp_expression_identifier_ranges_skip_quoted_literals() {
        let expression = r#"a + "b\"f" + 'c' + u8'd' + U"e" + L'f'
            + '\n' + '\012' + '\0' + '\x0a' + '\x0A' + '\u0a42' + '\u0A42'
            + '\U0001f34c' + '\U0001F34C' + u'\n' + U'\x0a' + L'\u0a42' + f(a)"#;
        for ranges in [
            c_expression_identifier_ranges(expression),
            cpp_expression_identifier_ranges(expression),
        ] {
            let names = ranges
                .iter()
                .map(|(start, end)| &expression[*start..*end])
                .collect::<Vec<_>>();
            assert_eq!(names, ["a", "f", "a"]);
        }
    }

    #[test]
    fn c_signature_type_references_ignore_missing_or_empty_prototypes() {
        for signature in ["invalid", "c:function int", "c:function int f("] {
            assert!(c_signature_type_references(signature).is_empty());
        }
        assert!(c_signature_type_references("c:function f()").is_empty());
        assert!(
            c_signature_type_references("c:function void f(PyTypeObject (*type))")
                .iter()
                .any(|reference| reference.target == "PyTypeObject")
        );
    }

    #[test]
    fn resolve_toctree_nodes_handles_hidden_caption_depth_and_nested_entries() {
        let mut env = make_env();
        env.set_title("guide", "Guide");
        env.set_title("guide/intro", "Introduction");
        env.note_toctree("index", vec!["guide".into()]);
        env.note_toctree("guide", vec!["guide/intro".into()]);

        let mut tree = Doctree::new_document("index");
        let visible = tree.append(
            tree.root(),
            NodeKind::Toctree {
                caption: Some("Contents".into()),
                maxdepth: 0,
                hidden: false,
                entries: vec!["guide".into()],
            },
        );
        let shallow = tree.append(
            tree.root(),
            NodeKind::Toctree {
                caption: None,
                maxdepth: 1,
                hidden: false,
                entries: vec!["guide".into()],
            },
        );
        let hidden = tree.append(
            tree.root(),
            NodeKind::Toctree {
                caption: Some("Hidden".into()),
                maxdepth: 1,
                hidden: true,
                entries: vec!["guide".into()],
            },
        );

        env.resolve_toctree_nodes(&mut tree, "index");
        assert!(matches!(
            tree.node(visible).kind,
            NodeKind::Container { .. }
        ));
        assert!(
            tree.node(visible)
                .children
                .iter()
                .any(|id| matches!(tree.node(*id).kind, NodeKind::Caption))
        );
        assert!(
            tree.node(visible)
                .children
                .iter()
                .any(|id| matches!(tree.node(*id).kind, NodeKind::BulletList { .. }))
        );
        assert!(matches!(
            tree.node(shallow).kind,
            NodeKind::Container { .. }
        ));
        assert!(matches!(tree.node(hidden).kind, NodeKind::Comment));
    }

    #[test]
    fn local_section_entries_handles_missing_and_promoted_document_titles() {
        let (_tmp, mut env) = make_env_with_tempdir();

        let mut guide = Doctree::new_document("guide");
        let root_section = guide.append(
            guide.root(),
            NodeKind::Section {
                ids: "guide".into(),
                names: String::new(),
                classes: String::new(),
            },
        );
        let root_title = guide.append(root_section, NodeKind::Title);
        guide.append(root_title, NodeKind::Text("Guide".into()));
        let child_section = guide.append(
            root_section,
            NodeKind::Section {
                ids: "intro".into(),
                names: String::new(),
                classes: String::new(),
            },
        );
        let child_title = guide.append(child_section, NodeKind::Title);
        guide.append(child_title, NodeKind::Text("Introduction".into()));
        env.store_doctree("guide", &guide).unwrap();
        env.set_title("guide", "Guide");

        assert!(local_section_entries(&env, "missing").is_empty());
        let promoted = local_section_entries(&env, "guide");
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0].docname, "guide#intro");
        assert_eq!(promoted[0].title, "Introduction");

        let mut reference = Doctree::new_document("reference");
        let section = reference.append(
            reference.root(),
            NodeKind::Section {
                ids: "contents".into(),
                names: String::new(),
                classes: String::new(),
            },
        );
        let title = reference.append(section, NodeKind::Title);
        reference.append(title, NodeKind::Text("Contents".into()));
        env.store_doctree("reference", &reference).unwrap();
        env.set_title("reference", "Reference");

        let retained = local_section_entries(&env, "reference");
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[0].title, "Contents");
    }

    #[test]
    fn local_section_entries_uses_module_targets_for_sections() {
        let (_tmp, mut env) = make_env_with_tempdir();
        let tree = env
            .parse_source(
                "sandbox",
                "Sandbox\n=======\n\nAPI\n---\n\n.. module:: jinja2.sandbox\n\n.. py:class:: SandboxedEnvironment\n\nSeccomp Filtering API\n~~~~~~~~~~~~~~~~~~~~~\n\n.. module:: jinja2.seccomp\n\n.. py:function:: apply_seccomp_filter()\n",
            )
            .unwrap();
        env.store_doctree("sandbox", &tree).unwrap();
        env.set_title("sandbox", "Sandbox");

        fn find_entry<'a>(
            entries: &'a [crate::toctree::TocEntry],
            title: &str,
        ) -> Option<&'a crate::toctree::TocEntry> {
            entries.iter().find_map(|entry| {
                if entry.title == title {
                    Some(entry)
                } else {
                    find_entry(&entry.children, title)
                }
            })
        }

        let entries = local_section_entries(&env, "sandbox");
        let api = find_entry(&entries, "API").expect("API section is in local TOC");
        assert_eq!(api.docname, "sandbox#module-jinja2.sandbox");
        let sandboxed_environment = find_entry(&entries, "SandboxedEnvironment")
            .expect("Python class descriptions are in local TOC");
        assert_eq!(
            sandboxed_environment.docname,
            "sandbox#jinja2.sandbox.SandboxedEnvironment"
        );
        let seccomp =
            find_entry(&entries, "Seccomp Filtering API").expect("Seccomp section is in local TOC");
        assert_eq!(seccomp.docname, "sandbox#module-jinja2.seccomp");
    }

    #[test]
    fn append_toc_entries_preserves_fragments_and_literal_title_markers() {
        let mut tree = Doctree::new_document("index");
        let root = tree.root();
        let builder = crate::builders::html::HtmlBuilder::new();
        let entries = vec![
            crate::toctree::TocEntry {
                docname: "index#section".into(),
                title: "Read \x01important\x02 now".into(),
                children: Vec::new(),
            },
            crate::toctree::TocEntry {
                docname: "guide#details".into(),
                title: "broken \x01literal".into(),
                children: Vec::new(),
            },
        ];

        BuildEnvironment::append_toc_entries(&builder, &mut tree, root, &entries, "index.html");

        let references = (0..tree.nodes_len())
            .filter(|&id| matches!(tree.node(id).kind, NodeKind::Reference { .. }))
            .collect::<Vec<_>>();
        assert_eq!(references.len(), 2);
        match &tree.node(references[0]).kind {
            NodeKind::Reference { refuri, .. } => assert_eq!(refuri, "#section"),
            _ => panic!("expected the section reference"),
        }
        match &tree.node(references[1]).kind {
            NodeKind::Reference { refuri, .. } => assert_eq!(refuri, "guide.html#details"),
            _ => panic!("expected the guide reference"),
        }

        let literal = tree.node(references[0]).children[1];
        assert!(matches!(tree.node(literal).kind, NodeKind::Literal));
        match &tree.node(tree.node(literal).children[0]).kind {
            NodeKind::Text(text) => assert_eq!(text, "important"),
            _ => panic!("expected emphasized title text"),
        }
        let malformed_title = tree
            .node(references[1])
            .children
            .iter()
            .map(|&id| match &tree.node(id).kind {
                NodeKind::Text(text) => text.as_str(),
                _ => "",
            })
            .collect::<String>();
        assert_eq!(malformed_title, "broken \x01literal");
    }

    #[test]
    fn doctree_store_rejects_traversal_and_corruption() {
        let (_tmp, env) = make_env_with_tempdir();
        assert!(env.doctree_path("../escape").is_err());
        std::fs::create_dir_all(&env.doctreedir).unwrap();
        std::fs::write(env.doctree_path("broken").unwrap(), b"not-json").unwrap();
        let error = env.get_doctree("broken").unwrap_err().to_string();
        assert!(error.contains("corrupt doctree"));
    }
}

#[cfg(test)]
mod yaml_and_scan_helper_tests {
    use super::*;

    fn make_rust_module_test_env() -> (tempfile::TempDir, BuildEnvironment) {
        let tmp = tempfile::TempDir::new().unwrap();
        let srcdir = tmp.path().join("src");
        let doctreedir = tmp.path().join("doctrees");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::create_dir_all(&doctreedir).unwrap();
        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(config, project, &srcdir, &doctreedir);
        (tmp, env)
    }

    #[test]
    fn sanitize_docname_rejects_empty_and_traversal_and_absolute() {
        assert!(sanitize_docname("index").is_ok());
        assert!(sanitize_docname("guide/intro").is_ok());
        assert!(sanitize_docname("").is_err());
        assert!(sanitize_docname("guide/../etc").is_err());
        assert!(sanitize_docname("/etc/passwd").is_err());
        assert!(sanitize_docname("guide//intro").is_err());
    }

    #[test]
    fn mtime_micros_returns_none_for_missing_file() {
        assert!(mtime_micros(Path::new("/no/such/file/anywhere")).is_none());
    }

    #[test]
    fn mtime_micros_returns_some_for_existing_file() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        assert!(mtime_micros(tmp.path()).is_some());
    }

    #[test]
    fn yaml_toc_entries_reads_root_chapters_sections_and_parts() {
        let src = r#"
root: intro
chapters:
  - guide
  - file: reference
    sections:
      - reference/api
parts:
  - caption: Part One
    chapters:
      - part1/ch1
"#;
        let entries = yaml_toc_entries(src).unwrap();
        let targets: Vec<&str> = entries.iter().map(|e| e.target.as_str()).collect();
        assert!(targets.contains(&"intro"));
        assert!(targets.contains(&"guide"));
        assert!(targets.contains(&"reference"));
        assert!(targets.contains(&"reference/api"));
        assert!(targets.contains(&"part1/ch1"));
    }

    #[test]
    fn yaml_toc_entries_requires_mapping() {
        let err = yaml_toc_entries("- just\n- a\n- list\n").unwrap_err();
        assert!(err.to_string().contains("must be a mapping"));
    }

    #[test]
    fn yaml_toc_entries_rejects_invalid_yaml() {
        let err = yaml_toc_entries("chapters: [unterminated\n").unwrap_err();
        assert!(err.to_string().contains("invalid YAML toctree"));
    }

    #[test]
    fn collect_yaml_toc_entries_skips_build_false_and_reads_title_and_subsections() {
        let src = r#"
root: index
sections:
  - file: skip-me
    build: false
  - file: keep-me
    title: Keep Me
    subsections:
      - nested/page
"#;
        let entries = yaml_toc_entries(src).unwrap();
        let targets: Vec<&str> = entries.iter().map(|e| e.target.as_str()).collect();
        assert!(!targets.contains(&"skip-me"));
        assert!(targets.contains(&"keep-me"));
        assert!(targets.contains(&"nested/page"));
        let keep = entries.iter().find(|e| e.target == "keep-me").unwrap();
        assert_eq!(keep.title.as_deref(), Some("Keep Me"));
    }

    #[test]
    fn collect_yaml_toc_entries_prefers_file_over_url() {
        let src = "root: index\nsections:\n  - file: from-file\n    url: from-url\n";
        let entries = yaml_toc_entries(src).unwrap();
        assert!(entries.iter().any(|e| e.target == "from-file"));
        assert!(!entries.iter().any(|e| e.target == "from-url"));
    }

    #[test]
    fn collect_yaml_toc_entries_uses_url_when_file_absent() {
        let src = "root: index\nsections:\n  - url: from-url\n";
        let entries = yaml_toc_entries(src).unwrap();
        assert!(entries.iter().any(|e| e.target == "from-url"));
    }

    #[test]
    fn yaml_helpers_skip_non_mapping_values_and_report_missing_default_file() {
        let entries =
            yaml_toc_entries("parts:\n  - 7\n  - chapters: [guide]\nsections:\n  - 42\n").unwrap();
        assert!(entries.iter().any(|entry| entry.target == "guide"));

        let tmp = tempfile::TempDir::new().unwrap();
        let source = ".. toctreeyml::\n   root: index\noutside\n";
        let expanded = expand_yaml_toctree_directives(source, tmp.path()).unwrap();
        assert!(expanded.contains(".. toctree::"));

        let err = expand_yaml_toctree_directives(".. toctreeyml::\n", tmp.path()).unwrap_err();
        assert!(err.to_string().contains("_toc.yml"));
    }

    #[test]
    fn collect_yaml_toc_entries_ignores_mapping_without_file_or_url() {
        let src = "root: index\nsections:\n  - title: No target here\n";
        let entries = yaml_toc_entries(src).unwrap();
        assert_eq!(entries.len(), 1); // just the root
    }

    #[test]
    fn yaml_docname_strips_known_suffixes_and_dot_slash() {
        assert_eq!(yaml_docname("./guide.rst").as_deref(), Some("guide"));
        assert_eq!(yaml_docname("guide.md").as_deref(), Some("guide"));
        assert_eq!(yaml_docname("guide.ipynb").as_deref(), Some("guide"));
        assert_eq!(yaml_docname("guide.txt").as_deref(), Some("guide"));
        assert_eq!(yaml_docname("paper.tex").as_deref(), Some("paper"));
        assert_eq!(yaml_docname("paper.latex").as_deref(), Some("paper"));
        assert_eq!(yaml_docname("guide").as_deref(), Some("guide"));
        assert_eq!(
            scan_toctree_entries(".. toctree::\n\n   paper.tex\n   notes.latex\n"),
            vec!["paper".to_string(), "notes".to_string()]
        );
        assert_eq!(
            scan_toctree_entries("```{toctree}\npaper.tex\nnotes.latex\n```\n"),
            vec!["paper".to_string(), "notes".to_string()]
        );
    }

    #[test]
    fn yaml_docname_rejects_absolute_and_external_targets() {
        assert_eq!(yaml_docname("/etc/passwd"), None);
        assert_eq!(yaml_docname("https://example.org/page"), None);
    }

    #[test]
    fn yaml_toc_root_and_children_uses_explicit_root() {
        let src = "root: intro\nchapters:\n  - guide\n  - reference\n";
        let (root, children) = yaml_toc_root_and_children(src, "fallback")
            .unwrap()
            .unwrap();
        assert_eq!(root, "intro");
        assert_eq!(children, vec!["guide".to_string(), "reference".to_string()]);
    }

    #[test]
    fn yaml_toc_root_and_children_falls_back_to_default_root_without_root_key() {
        let src = "chapters:\n  - guide\n  - reference\n";
        let (root, children) = yaml_toc_root_and_children(src, "fallback")
            .unwrap()
            .unwrap();
        assert_eq!(root, "fallback");
        assert_eq!(children, vec!["guide".to_string(), "reference".to_string()]);
    }

    #[test]
    fn yaml_toc_root_and_children_returns_none_for_empty_toc() {
        assert!(
            yaml_toc_root_and_children("chapters: []\n", "fallback")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn yaml_toc_root_and_children_returns_none_when_root_entry_is_external() {
        let src = "root: https://example.org\nchapters:\n  - guide\n";
        assert!(
            yaml_toc_root_and_children(src, "fallback")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn yaml_option_lines_reads_top_level_and_nested_options_block() {
        let src = r#"
root: index
maxdepth: 2
caption: My Caption
glob: true
hidden: false
options:
  numbered: true
  titlesonly: true
"#;
        let lines = yaml_option_lines(src).unwrap();
        assert!(lines.contains(&":maxdepth: 2".to_string()));
        assert!(lines.contains(&":caption: My Caption".to_string()));
        assert!(lines.contains(&":glob:".to_string()));
        assert!(!lines.iter().any(|l| l.starts_with(":hidden")));
        assert!(lines.contains(&":numbered:".to_string()));
        assert!(lines.contains(&":titlesonly:".to_string()));
    }

    #[test]
    fn yaml_option_lines_handles_supported_keys_with_unexpected_scalar_types() {
        let src = r#"
maxdepth: true
caption: 42
glob: "true"
hidden: null
options:
  numbered: 1
  reversed: false
"#;

        assert_eq!(
            yaml_option_lines(src).unwrap(),
            vec![":maxdepth:", ":caption: 42"]
        );
    }

    #[test]
    fn yaml_option_lines_returns_empty_for_non_mapping() {
        assert_eq!(
            yaml_option_lines("- a\n- b\n").unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn dedent_yaml_uses_minimum_indent_and_ignores_blank_lines() {
        let lines = vec!["    root: index", "", "    chapters:", "      - guide"];
        let out = dedent_yaml(&lines);
        assert_eq!(out, "root: index\n\nchapters:\n  - guide");
    }

    #[test]
    fn dedent_yaml_handles_all_blank_lines() {
        assert_eq!(dedent_yaml(&["", "  ", ""]), "\n  \n");
    }

    #[test]
    fn expand_yaml_toctree_directives_reads_referenced_file() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(
            tmp.path().join("_toc.yml"),
            "root: index\nchapters:\n  - guide\n",
        )
        .unwrap();
        let source = ".. toctreeyml::\n";
        let expanded = expand_yaml_toctree_directives(source, tmp.path()).unwrap();
        assert!(expanded.contains(".. toctree::"));
        assert!(expanded.contains("guide"));
    }

    #[test]
    fn expand_yaml_toctree_directives_reads_named_argument_file() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(
            tmp.path().join("custom.yml"),
            "root: index\nchapters:\n  - guide\n",
        )
        .unwrap();
        let source = ".. toctreeyaml:: custom.yml\n";
        let expanded = expand_yaml_toctree_directives(source, tmp.path()).unwrap();
        assert!(expanded.contains("guide"));
    }

    #[test]
    fn expand_yaml_toctree_directives_uses_inline_body_with_titles() {
        let tmp = tempfile::TempDir::new().unwrap();
        let source = ".. toctreeyml::\n\n   root: index\n   chapters:\n     - title: Guide Title\n       file: guide\n";
        let expanded = expand_yaml_toctree_directives(source, tmp.path()).unwrap();
        assert!(expanded.contains("Guide Title <guide>"));
    }

    #[test]
    fn expand_yaml_toctree_directives_errors_when_referenced_file_missing() {
        let tmp = tempfile::TempDir::new().unwrap();
        let source = ".. toctreeyml:: missing.yml\n";
        let err = expand_yaml_toctree_directives(source, tmp.path()).unwrap_err();
        assert!(err.to_string().contains("failed to read YAML toctree"));
    }

    #[test]
    fn expand_yaml_toctree_directives_passes_through_non_directive_lines() {
        let tmp = tempfile::TempDir::new().unwrap();
        let source = "Some text\n\nMore text\n";
        let expanded = expand_yaml_toctree_directives(source, tmp.path()).unwrap();
        assert_eq!(expanded, source);
    }

    #[test]
    fn strip_opaque_literal_blocks_blanks_code_block_body_but_keeps_directive_line() {
        let source = "before\n\n.. code-block:: rst\n\n   .. toctree::\n      hidden\n\nafter\n";
        let stripped = strip_opaque_literal_blocks(source);
        assert!(stripped.contains(".. code-block:: rst"));
        assert!(!stripped.contains("hidden"));
        assert!(stripped.contains("before"));
        assert!(stripped.contains("after"));
    }

    #[test]
    fn strip_opaque_literal_blocks_handles_plain_literal_marker() {
        let source = "Example::\n\n   .. toctree::\n      fake-entry\n\nafter\n";
        let stripped = strip_opaque_literal_blocks(source);
        assert!(!stripped.contains("fake-entry"));
        assert!(stripped.contains("after"));
    }

    #[test]
    fn strip_opaque_literal_blocks_ignores_non_opaque_directives() {
        let source = ".. note::\n\n   still here\n";
        let stripped = strip_opaque_literal_blocks(source);
        assert!(stripped.contains("still here"));
    }

    #[test]
    fn scan_toctree_entries_with_titles_strips_suffixes_and_explicit_titles() {
        let source =
            ".. toctree::\n   :maxdepth: 2\n\n   guide.rst\n   Custom Title <reference.md>\n";
        let entries = scan_toctree_entries_with_titles(source);
        assert_eq!(entries[0], ("guide".to_string(), None));
        assert_eq!(
            entries[1],
            ("reference".to_string(), Some("Custom Title".to_string()))
        );
        assert_eq!(scan_toctree_entries(source), vec!["guide", "reference"]);
    }

    #[test]
    fn scan_toctree_entries_stops_at_dedented_line() {
        let source = ".. toctree::\n\n   guide\n\nnot-an-entry\n";
        assert_eq!(scan_toctree_entries(source), vec!["guide"]);
    }

    #[test]
    fn scan_toctree_entries_omits_hidden_entries() {
        let source = ".. toctree::\n   visible\n\n.. toctree::\n   :hidden:\n\n   hidden\n";
        assert_eq!(scan_toctree_entries(source), vec!["visible"]);
        assert_eq!(
            scan_hidden_toctree_entries_with_titles_mode(source, true),
            vec![("hidden".to_string(), None)]
        );
    }

    #[test]
    fn scan_include_entries_extracts_paths_and_ignores_unrelated_lines() {
        let source = "text\n.. include:: shared/header.rst\nmore text\n   .. include::  shared/footer.rst  \n";
        let entries = scan_include_entries(source);
        assert_eq!(entries, vec!["shared/header.rst", "shared/footer.rst"]);
    }

    #[test]
    fn scan_include_entries_returns_empty_when_none_present() {
        assert!(scan_include_entries("just some text\n").is_empty());
    }

    #[test]
    fn expand_rst_includes_preserves_missing_paths_and_empty_file_position() {
        let tmp = tempfile::TempDir::new().unwrap();
        let unresolved = ".. include::\n.. include:: missing.rst";
        assert_eq!(
            expand_rst_includes(unresolved, tmp.path(), "utf-8"),
            unresolved
        );

        std::fs::write(tmp.path().join("empty.rst"), "").unwrap();
        assert_eq!(
            expand_rst_includes("Before\n.. include:: empty.rst", tmp.path(), "utf-8"),
            "Before\n"
        );

        let recursive = ".. include:: recursive.rst";
        std::fs::write(tmp.path().join("recursive.rst"), recursive).unwrap();
        assert_eq!(
            expand_rst_includes(recursive, tmp.path(), "utf-8"),
            recursive
        );
    }

    #[test]
    fn normalize_confval_id_collapses_punctuation_and_preserves_underscores() {
        assert_eq!(
            normalize_confval_id("---Foo__BAR...Baz-..."),
            "foo__bar-baz"
        );
        assert_eq!(normalize_confval_id("..."), "");
    }

    #[test]
    fn smartquote_text_handles_quotes_apostrophes_and_punctuation() {
        assert_eq!(
            smartquote_text("\"Open\" and it's \"closed\"... -- yes"),
            "“Open” and it’s “closed”… — yes"
        );
        assert_eq!(smartquote_text("'Single' and ' "), "‘Single’ and ’ ");
        assert_eq!(smartquote_text("\""), "”");
    }

    #[test]
    fn smartquotes_and_preprocessors_cover_domain_skips_includes_literalincludes_and_toctrees() {
        // apply_smartquotes skips c:, cpp:, js:, py:, rst: inline/object classes.
        let mut sq_tree = Doctree::new_document("sq");
        for cls in ["c:func", "cpp:func", "js:func", "py:func", "rst:dir"] {
            let id = sq_tree.append(
                sq_tree.root(),
                NodeKind::Inline {
                    classes: cls.into(),
                },
            );
            sq_tree.append(id, NodeKind::Text("\"quoted\"--kept".into()));
        }
        let plain = sq_tree.append(sq_tree.root(), NodeKind::Paragraph);
        sq_tree.append(plain, NodeKind::Text("\"quoted\"--changed".into()));
        apply_smartquotes(&mut sq_tree);
        let texts: Vec<String> = (0..sq_tree.nodes_len())
            .filter_map(|id| match &sq_tree.node(id).kind {
                NodeKind::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert!(texts[..5].iter().all(|t| t == "\"quoted\"--kept"));
        assert_eq!(texts[5], "“quoted”—changed");

        // Standard include `<...>` is preserved; normal include works.
        let tmp = tempfile::TempDir::new().unwrap();
        assert_eq!(
            expand_rst_includes(".. include:: <isonum.txt>\n", tmp.path(), "utf-8"),
            ".. include:: <isonum.txt>"
        );

        // LaTeX toctree with hidden=true, comment, empty line, and single-line end.
        let latex_src = "\\begin{toctree}[hidden=true]\n% comment\n\n  hidden_doc\n\\end{toctree}\n\\begin{toctree}[]\\end{toctree}\n";
        assert!(scan_toctree_entries_with_titles(latex_src).is_empty());
        assert_eq!(
            scan_hidden_toctree_entries_with_titles_mode(latex_src, true),
            vec![("hidden_doc".into(), None)]
        );

        // qualify_primary_domain_directives
        assert!(qualify_primary_domain_directives(".. data:: X\n", "cpp").is_none());
        let qualified = qualify_primary_domain_directives(".. data:: X\n", "py").unwrap();
        assert!(qualified.contains(".. py:data:: X"));

        // literalinclude with :caption:, absolute path, and missing colon option.
        let abs_sample = tmp.path().join("sample.py");
        std::fs::write(&abs_sample, "x = 1\n").unwrap();
        let lit = expand_rst_literalincludes(
            &format!(
                ".. literalinclude:: {}\n   :caption: Sample Code\n   ignored\n",
                abs_sample.display()
            ),
            tmp.path(),
            "utf-8",
        );
        assert!(lit.contains("Sample Code"));
        assert!(lit.contains("x = 1"));
    }

    #[test]
    fn signature_warnings_wrapping_and_cpp_mangling_cover_expression_and_type_variants() {
        // Fallback warning with unterminated literal & escaped quote.
        let mut tree = Doctree::new_document("sig");
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "c var".into(),
                ids: "x".into(),
                no_contents_entry: false,
                sig_text: r#"c:var int x = "unterminated\""#.into(),
                signature_references: vec![],
                source_link: None,
            },
        );
        tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "py function".into(),
                ids: "y".into(),
                no_contents_entry: false,
                sig_text: "py:function f()".into(),
                signature_references: vec![],
                source_link: None,
            },
        );
        let warns = signature_expression_fallback_warnings("sig", &tree);
        assert_eq!(warns.len(), 1);
        assert!(warns[0].contains("Parsing of expression failed"));

        // Wrapping skips empty params, short signatures, and :single-line-parameter-list:.
        assert!(wrap_domain_function_signature("py:function f(int a)", 5).is_none());
        assert!(wrap_domain_function_signature("c:function f(int a)", 100).is_none());
        assert!(wrap_domain_function_signature("c:function f()", 5).is_none());
        assert!(has_single_line_parameter_option(
            ".. c:function:: void f(int a)\n   :single-line-parameter-list:\n",
            Some(1),
            "c:function void f(int a)"
        ));

        // C++ expression and type encodings.
        for expr in [
            "123",
            "this",
            "(int)x",
            "sizeof(x)",
            "sizeof x",
            "sizeof...(Args)",
            "alignof(int)",
            "noexcept(f())",
            "typeid(int)",
            "static_cast<int>(x)",
            "a += 1",
            "a ? b : c",
            "a, b",
            "f(1)",
            "arr[0]",
            "new int[3]{1}",
            "delete[] p",
            "1.5f",
            "'a'",
            r#""hi\x41\101""#,
        ] {
            let _ = cpp_encode_expression_v2(expr);
        }
        assert!(cpp_encode_type("int&&").is_some());
        assert!(cpp_encode_type("int*").is_some());
        assert!(cpp_encode_type("int (*fp)(int, char)").is_some());
        assert!(cpp_encode_type("int (int)").is_some());
        assert!(cpp_encode_type("int (Cls::*mp)(double) const volatile").is_some());
        assert!(cpp_reference_candidates("ns::Cls::fn()").contains(&"ns::Cls::fn".to_string()));
    }

    #[test]
    fn primary_domain_function_directives_are_qualified_for_python() {
        let qualified = qualify_primary_domain_directives(
            ".. function:: pathto(document)\n",
            "py",
        )
        .expect("unqualified Python function directive should be rewritten");
        assert!(qualified.contains(".. py:function:: pathto(document)"));
        assert!(
            qualify_primary_domain_directives(
                ".. default-domain:: std\n\n.. function:: generic\n",
                "py"
            )
            .is_none()
        );
        assert!(qualify_primary_domain_directives(".. module:: pkg.mod\n", "py").is_none());
    }

    #[test]
    fn primary_domain_function_xrefs_resolve_to_local_python_objects() {
        let temp = tempfile::TempDir::new().unwrap();
        let srcdir = temp.path().join("src");
        let doctreedir = temp.path().join("doctrees");
        std::fs::create_dir_all(&srcdir).unwrap();
        std::fs::create_dir_all(&doctreedir).unwrap();
        let project = EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(
            crate::config::SphinxConfig::new_defaults(),
            project,
            &srcdir,
            &doctreedir,
        );
        env.read_one_with_source(
            "api",
            "API\n===\n\n.. function:: pathto(document)\n\n   Return the path.\n\nUse :func:`pathto`.\n",
        )
        .unwrap();
        let mut tree = env.get_doctree("api").unwrap();
        env.resolve_xref_nodes(&mut tree, "api");

        assert!(
            (0..tree.nodes_len()).any(|id| matches!(
                &tree.node(id).kind,
                NodeKind::Reference { refuri, .. } if refuri == "#pathto"
            )),
            "the Python function role should resolve locally"
        );
    }

    #[test]
    fn c_family_docfields_skip_malformed_fields() {
        let mut tree = Doctree::new_document("api");
        let object = tree.append(
            tree.root(),
            NodeKind::ObjectDescription {
                classes: "c function".into(),
                ids: String::new(),
                no_contents_entry: false,
                sig_text: "f(int value)".into(),
                signature_references: Vec::new(),
                source_link: None,
            },
        );
        let field_list = tree.append(object, NodeKind::FieldList);
        let empty_field_list = tree.append(object, NodeKind::FieldList);
        let empty_field = tree.append(field_list, NodeKind::Field);

        let invalid_name = tree.append(field_list, NodeKind::Field);
        tree.append(invalid_name, NodeKind::Text("not a field name".into()));
        tree.append(invalid_name, NodeKind::FieldBody);

        let invalid_body = tree.append(field_list, NodeKind::Field);
        let name = tree.append(invalid_body, NodeKind::FieldName);
        tree.append(name, NodeKind::Text("ordinary".into()));
        let body = tree.append(invalid_body, NodeKind::Paragraph);
        tree.append(body, NodeKind::Text("description".into()));

        let parameter = tree.append(field_list, NodeKind::Field);
        let parameter_name = tree.append(parameter, NodeKind::FieldName);
        tree.append(parameter_name, NodeKind::Text("param value".into()));
        let parameter_body = tree.append(parameter, NodeKind::FieldBody);
        let paragraph = tree.append(parameter_body, NodeKind::Paragraph);
        tree.append(paragraph, NodeKind::Text("description".into()));

        let empty_parameter = tree.append(field_list, NodeKind::Field);
        let empty_parameter_name = tree.append(empty_parameter, NodeKind::FieldName);
        tree.append(empty_parameter_name, NodeKind::Text("param empty".into()));
        tree.append(empty_parameter, NodeKind::FieldBody);

        apply_c_family_docfield_transform(&mut tree);

        let fields = &tree.node(field_list).children;
        assert_eq!(&fields[..3], &[empty_field, invalid_name, invalid_body]);
        let grouped_field_name = tree.node(fields[3]).children[0];
        assert_eq!(
            tree.node(tree.node(grouped_field_name).children[0]).kind,
            NodeKind::Text("Parameters".into())
        );
        assert_eq!(tree.node(empty_field_list).parent, None);
    }

    #[test]
    fn c_family_docfields_and_rust_snapshot_extraction_cover_all_groups_and_visibilities() {
        let rst = "\
.. cpp:function:: template<typename T> void f(T x)

   :param T x: input
   :tparam T: type param
   :template parameter U: extra template
   :throws Error: failure
   :retval 0: success
   :returns: status

.. c:function:: int g(int a)

   :rtype: int

.. c:function:: int h(int value)

   :param value: First paragraph.

      Second paragraph.
   :param nested:

      * first option
      * second option
   :param:
";
        let mut tree = docutilsrs::parse_rst_for_sphinx(
            rst,
            "api",
            docutilsrs::TitlePromotion::Preserve,
            true,
        );
        apply_c_family_docfield_transform(&mut tree);
        let html = docutilsrs::html5(
            &tree,
            &docutilsrs::cli::Html5Options::default(),
            &docutilsrs::cli::CommonOptions::default(),
        );
        assert!(html.contains("Parameters"));
        assert!(html.contains("Throws"));
        assert!(html.contains("Return values"));
        assert!(html.contains("Template Parameters"));
        assert!(html.contains("Return type"));
        assert!(html.contains("First paragraph"));
        assert!(html.contains("Second paragraph"));
        assert!(html.contains("first option"));
        assert!(html.contains("second option"));

        // Rust source snapshot extraction: pub, pub(crate), private, static, macro_rules!, impl, test.
        let tmp = tempfile::TempDir::new().unwrap();
        let rust_code = r#"
/// Public macro doc
#[allow(unused)]
macro_rules! my_mac { () => {}; }

pub static MY_STAT: i32 = 1;

pub(crate) struct Boxed {
    pub field: i32,
}

impl Boxed {
    pub fn method(&self) {}
    fn priv_method(&self) {}
}

#[test]
fn unit_case() {}
"#;
        let snap_no_tests =
            extract_rust_source_snapshot(tmp.path(), "src/lib.rs", "demo", rust_code, false, false);
        assert!(
            snap_no_tests
                .declarations
                .iter()
                .any(|d| d.short_name == "MY_STAT")
        );
        assert!(
            !snap_no_tests
                .declarations
                .iter()
                .any(|d| d.short_name == "unit_case")
        );

        let snap_with_tests =
            extract_rust_source_snapshot(tmp.path(), "src/lib.rs", "demo", rust_code, true, true);
        assert!(
            snap_with_tests
                .declarations
                .iter()
                .any(|d| d.short_name == "my_mac")
        );
        assert!(
            snap_with_tests
                .declarations
                .iter()
                .any(|d| d.short_name == "unit_case")
        );
        assert!(
            snap_with_tests
                .declarations
                .iter()
                .any(|d| d.short_name == "priv_method")
        );
    }

    #[test]
    fn environment_parse_and_resolve_cover_highlight_disabled_xrefs_and_sphinxgrep_errors() {
        let tmp = tempfile::TempDir::new().unwrap();
        let src = tmp.path().join("src");
        let dt = tmp.path().join("dt");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dt).unwrap();
        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new(&src, &[(".rst", "restructuredtext")]);
        let mut env = BuildEnvironment::new(config, project, &src, &dt);
        let rst = "\
Title
=====

   .. highlight:: ignored_indented

.. highlight:: none

.. code-block::

   plain

See :!ref:`disabled`, :!py:func:`disabled_py`, :!rst:dir:`disabled_rst`, and `dl <https://example.test/f.zip>`_.
";
        let mut tree = env.parse_source("index", rst).unwrap();
        let builder = crate::builders::html::HtmlBuilder::new();
        env.resolve_xref_nodes_with_builder(&mut tree, "index", &builder);
        assert!(env.apply_highlight_language(rst).is_some());

        // sphinxgrep :docindex: without docindex-search feature returns BuildError.
        #[cfg(not(feature = "docindex-search"))]
        {
            let sg_rst = ".. sphinxgrep:: query\n   :doctrees: dt\n   :docindex:\n   :docindex-path: idx.json\n   :docindex-type: rst\n";
            std::fs::write(src.join("sg.rst"), sg_rst).unwrap();
            assert!(env.read_one_with_source("sg", sg_rst).is_err());
        }
    }

    #[test]
    fn autosummary_first_sentence_normalizes_paragraphs_and_whitespace() {
        assert_eq!(
            BuildEnvironment::autosummary_first_sentence(
                "  First\t sentence.  Second sentence.\n\nSecond paragraph."
            ),
            "First sentence."
        );
        assert_eq!(
            BuildEnvironment::autosummary_first_sentence("  One line without a sentence end  "),
            "One line without a sentence end"
        );
        assert_eq!(BuildEnvironment::autosummary_first_sentence(""), "");
    }

    #[test]
    fn python_class_context_requires_a_python_class_ancestor() {
        let object = |classes: &str, ids: &str| NodeKind::ObjectDescription {
            classes: classes.into(),
            ids: ids.into(),
            no_contents_entry: false,
            sig_text: String::new(),
            signature_references: Vec::new(),
            source_link: None,
        };
        let mut tree = Doctree::new_document("api");
        let root = tree.root();
        assert_eq!(BuildEnvironment::python_class_context(&tree, root), None);

        let non_python = tree.append(root, object("class", "Widget"));
        let non_python_child = tree.append(non_python, NodeKind::Text("child".into()));
        assert_eq!(
            BuildEnvironment::python_class_context(&tree, non_python_child),
            None
        );

        let method = tree.append(root, object("py method", "pkg.Widget.run"));
        let method_child = tree.append(method, NodeKind::Text("child".into()));
        assert_eq!(
            BuildEnvironment::python_class_context(&tree, method_child),
            None
        );

        let class = tree.append(root, object("py class", "pkg.Widget"));
        let nested_method = tree.append(class, object("py method", "pkg.Widget.run"));
        let nested_child = tree.append(nested_method, NodeKind::Text("child".into()));
        assert_eq!(
            BuildEnvironment::python_class_context(&tree, nested_child).as_deref(),
            Some("pkg.Widget")
        );
    }

    #[test]
    fn environment_covers_sphinxgrep_c_alias_and_cpp_constraint_expressions() {
        let tmp = tempfile::TempDir::new().unwrap();
        let src = tmp.path().join("src");
        let dt = tmp.path().join("dt");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dt).unwrap();
        std::fs::write(src.join("conf.py"), "").unwrap();
        std::fs::write(src.join("demo.rst"), "Demo\n====\n\nfind_this_token\n").unwrap();

        let mut env = BuildEnvironment::new(
            SphinxConfig::new_defaults(),
            EnvProject::new(&src, &[(".rst", "restructuredtext")]),
            &src,
            &dt,
        );
        let sg_doc = ".. sg:: find_this_token\n   :tool: grep\n   :format: table\n   :no-sandbox:\n   :exclude-build:\n   :include-downloads:\n   :exclude-drafts:\n   :include-static:\n   :args: -n\n   :limit: 5\n";
        env.read_one_with_source("sg", sg_doc).unwrap();
        assert!(
            env.expand_sphinxgrep_directives("sg", "Plain source.\n")
                .unwrap()
                .is_none()
        );
        assert!(
            env.expand_sphinxgrep_directives("sg", "  .. sphinxgrep:: find_this_token")
                .unwrap()
                .is_none()
        );
        assert!(
            env.expand_sphinxgrep_directives(
                "sg",
                "A sphinxgrep:: token in ordinary prose.",
            )
            .unwrap()
            .is_none()
        );
        let toggles = "\
.. sg:: find_this_token
   :tool: grep
   :conf: conf.py
   :path: demo.rst
   :doctrees: dt
   :language: en
   :search-index:
   :index:
   :no-sandbox:
   :include-build:
   :exclude-build:
   :include-downloads:
   :exclude-downloads:
   :include-drafts:
   :exclude-drafts:
   :include-static:
   :exclude-static:
   :format: text
   :table:
   :limit: invalid
   :unknown: ignored

   +---+
   | result |
   * - result

Outside the directive.
";
        let expanded = env
            .expand_sphinxgrep_directives("sg", toggles)
            .unwrap()
            .unwrap();
        assert!(expanded.contains("find_this_token"), "{expanded}");
        assert!(expanded.contains("Outside the directive."), "{expanded}");
        assert!(expanded.ends_with('\n'));

        let absolute_path = src.join("demo.rst");
        let default_tool_source = format!(
            ".. sg:: find_this_token\n   :tool:\n   :path: {}\n   :no-sandbox:\n",
            absolute_path.display()
        );
        let default_tool_output = env
            .expand_sphinxgrep_directives("sg", &default_tool_source)
            .unwrap()
            .unwrap();
        assert!(default_tool_output.contains("find_this_token"));

        let no_matches = env
            .expand_sphinxgrep_directives(
                "sg",
                ".. sg:: definitely_absent_coverage_token\n   :tool: grep\n",
            )
            .unwrap()
            .unwrap();
        assert!(no_matches.contains("(no matches)"), "{no_matches}");
        assert!(no_matches.ends_with('\n'));

        for invalid in [
            ".. sphinxgrep:: query\n   :format: unknown\n",
            ".. sphinxgrep:: query\n   :sandbox: unknown\n",
            ".. sphinxgrep:: query\n   :tool: unknown\n",
            ".. sphinxgrep:: [\n   :tool: grep\n",
        ] {
            assert!(env.expand_sphinxgrep_directives("sg", invalid).is_err());
        }

        // c:alias empty and missing targets, plus python docfields (:canonical:, :type:).
        let alias_doc = "\
.. c:alias::

.. c:alias:: missing_c_sym

.. py:class:: Widget
   :canonical: pkg.Widget

   :param int x: value
   :type x: int
   :rtype: bool
";
        let mut tree = env.parse_source("alias", alias_doc).unwrap();
        let builder = crate::builders::html::HtmlBuilder::new();
        env.resolve_xref_nodes_with_builder(&mut tree, "alias", &builder);

        // cpp constraint expressions (&&, ||, casts, new/delete, requires).
        assert!(cpp_encode_constraint_expression("A && B || C").is_some());
        assert!(cpp_encode_expression_v2("dynamic_cast<int*>(p)").is_some());
        assert!(cpp_encode_expression_v2("const_cast<int*>(p)").is_some());
        assert!(cpp_encode_expression_v2("reinterpret_cast<char*>(p)").is_some());
        assert!(cpp_encode_expression_v2("new int").is_some());
        assert!(cpp_encode_expression_v2("delete p").is_some());
        assert!(cpp_encode_member_function_pointer_type("bad").is_none());
    }

    #[test]
    fn rust_module_directives_expand_sources_with_visibility_and_path_options() {
        let (tmp, env) = make_rust_module_test_env();
        std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\n").unwrap();
        let doc_dir = env.srcdir.join("guide");
        std::fs::create_dir_all(&doc_dir).unwrap();
        std::fs::write(
            doc_dir.join("local.rs"),
            "pub fn visible() {}\nfn private_fn() {}\n#[test]\nfn unit_case() {}\n",
        )
        .unwrap();
        std::fs::write(doc_dir.join("private.rs"), "// no declarations\n").unwrap();
        std::fs::write(env.srcdir.join("root.rs"), "pub fn root_source() {}\n").unwrap();
        std::fs::write(tmp.path().join("workspace.rs"), "pub fn workspace_source() {}\n")
            .unwrap();
        let absolute_source = env.srcdir.join("absolute.rs");
        std::fs::write(&absolute_source, "pub fn absolute_source() {}\n").unwrap();

        let source = format!(
            "\
.. rust:module:: demo
   :source: local.rs
   :include-private:
   :include-tests:

.. rust:module:: demo_again
   :source: local.rs

.. rust:module:: root_mod
   :source: root.rs

.. rust:module:: workspace_mod
   :source: workspace.rs

.. rust:module:: absolute_mod
   :source: {}

.. rust:module:: missing
   :source: missing.rs

.. rust:module:: empty

.. rust:module:: private_only
   :source: private.rs

```{{eval-rst}}
.. rust:module:: eval_rst_mod
   :source: local.rs
``` trailing text
```

```rust
``` trailing text
.. rust:module:: fenced
   :source: local.rs
```

~~~rust
.. rust:module:: tilde_fenced
   :source: local.rs
~~~
",
            absolute_source.display()
        );
        let (rewritten, snapshots, dependencies) =
            env.expand_rust_module_directives("guide/page", &source)
                .unwrap();

        let rewritten = rewritten.unwrap();
        assert!(rewritten.contains(".. rust:module:: missing"));
        assert!(rewritten.contains(".. rust:module:: empty"));
        assert!(rewritten.contains(".. rust:module:: private_only"));
        assert!(rewritten.contains(".. rust:module:: fenced"));
        assert!(rewritten.contains(".. rust:module:: tilde_fenced"));
        assert_eq!(snapshots.len(), 1);
        assert!(snapshots[0]
            .declarations
            .iter()
            .any(|declaration| declaration.qualified_name == "eval_rst_mod"));
        assert_eq!(dependencies.len(), 5);
        assert!(dependencies.contains(&doc_dir.join("local.rs")));
        assert!(dependencies.contains(&doc_dir.join("private.rs")));
        assert!(dependencies.contains(&env.srcdir.join("root.rs")));
        assert!(dependencies.contains(&tmp.path().join("workspace.rs")));
        assert!(dependencies.contains(&absolute_source));
        assert!(snapshots[0]
            .declarations
            .iter()
            .any(|declaration| declaration.short_name == "private_fn"));
        assert!(snapshots[0]
            .declarations
            .iter()
            .any(|declaration| declaration.short_name == "unit_case"));
    }

    #[test]
    fn rust_module_directives_respect_file_insertion_setting() {
        let (_tmp, mut env) = make_rust_module_test_env();
        env.config
            .set("file_insertion_enabled", crate::config::ConfigVal::Bool(false));

        let (unchanged, snapshots, dependencies) = env
            .expand_rust_module_directives("index", "Plain source.\n")
            .unwrap();
        assert!(unchanged.is_none());
        assert!(snapshots.is_empty());
        assert!(dependencies.is_empty());

        let source = ".. rust:module:: demo\n   :source: module.rs\n";
        let (rewritten, snapshots, dependencies) =
            env.expand_rust_module_directives("index", source).unwrap();

        assert!(rewritten
            .unwrap()
            .contains("\"rust:module\" :source: file insertion disabled."));
        assert!(snapshots.is_empty());
        assert!(dependencies.is_empty());
    }

    #[test]
    fn rust_module_directives_without_resolvable_sources_remain_unchanged() {
        let (_tmp, env) = make_rust_module_test_env();
        for source in [
            ".. rust:module:: missing\n   :source: missing.rs\n",
            ".. rust:module:: empty\n   :source:\n",
            ".. rust:module:: unknown\n   :other: ignored\n   following text\n",
        ] {
            let (rewritten, snapshots, dependencies) =
                env.expand_rust_module_directives("index", source).unwrap();
            assert_eq!(rewritten, None);
            assert!(snapshots.is_empty());
            assert!(dependencies.is_empty());
        }
    }

    #[test]
    fn rust_module_directives_preserve_missing_trailing_newline() {
        let (_tmp, env) = make_rust_module_test_env();
        std::fs::write(env.srcdir.join("module.rs"), "pub fn visible() {}\n").unwrap();
        let source = ".. rust:module:: demo\n   :source: module.rs\nFollowing text.";

        let (rewritten, _, _) = env
            .expand_rust_module_directives("index", source)
            .unwrap();

        assert!(!rewritten.unwrap().ends_with('\n'));
    }

    #[test]
    fn rust_module_directives_report_source_decode_errors() {
        let (_tmp, mut env) = make_rust_module_test_env();
        env.config.set(
            "source_encoding",
            crate::config::ConfigVal::Str("unknown-encoding".into()),
        );
        std::fs::write(env.srcdir.join("module.rs"), "pub fn visible() {}\n").unwrap();
        let source = ".. rust:module:: demo\n   :source: module.rs\n";

        let error = env
            .expand_rust_module_directives("index", source)
            .unwrap_err()
            .to_string();

        assert!(error.contains("failed to read"));
        assert!(error.contains("module.rs"));
    }

    #[test]
    fn outline_expansion_handles_plain_source_and_invalid_options() {
        let (_tmp, env) = make_rust_module_test_env();
        assert!(
            env.expand_outline_directives("index", "Plain source.\n")
                .unwrap()
                .is_none()
        );
        assert!(
            env.expand_outline_directives("index", "  .. outline::\n")
                .unwrap()
                .is_none()
        );
        assert!(
            env.expand_outline_directives("index", ".. outline::\n   :kind: unknown\n")
                .is_err()
        );
        assert!(
            env.expand_outline_directives("index", ".. outline::\n   :format: unknown\n")
                .is_err()
        );
        let blocked_output = env.srcdir.join("blocked-output");
        std::fs::create_dir_all(&blocked_output).unwrap();
        assert!(
            env.expand_outline_directives(
                "index",
                ".. outline::\n   :kind: doctrees\n   :output: blocked-output\n"
            )
            .is_err()
        );
        assert!(
            env.expand_outline_directives("index", ".. outline::\n   :language: unknown\n")
                .is_err()
        );
    }

    #[test]
    fn outline_expansion_applies_options_and_writes_relative_output() {
        let (_tmp, env) = make_rust_module_test_env();
        let doc_dir = env.srcdir.join("guide");
        std::fs::create_dir_all(doc_dir.join("code")).unwrap();
        std::fs::create_dir_all(doc_dir.join("trees")).unwrap();
        let source = format!(
            "\
.. sphinx-outline::
   :kind: doctrees
   :format: tree
   :source: code
   :doctrees: trees
   :language: rust
   :maxdepth: 2
   :filter: index
   :hidden:
   :private:
   :output: outline.txt
   :unknown: ignored

.. graph-outline::
   :format:
   :source: {}
   :doctrees: missing
   :language: auto
   :depth: invalid
   :filter:
   :include-hidden:
   :include-private:
   :output:

.. outline::
   :kind: doctrees
   :language: py

.. graph-outline::
   :kind: doctrees
   :language: lean4

.. outline::
   :kind: doctrees
   :output: {}

Following text.
",
            doc_dir.join("absolute-code").display(),
            _tmp.path().join("absolute-outline.txt").display()
        );

        let expanded = env
            .expand_outline_directives("guide/index", &source)
            .unwrap()
            .unwrap();

        assert!(expanded.contains("Following text."));
        assert!(env.srcdir.join("outline.txt").is_file());
        assert!(_tmp.path().join("absolute-outline.txt").is_file());
        let expanded_source_without_trailing_newline = env
            .expand_outline_directives(
                "guide/index",
                ".. outline::\n   :kind: doctrees",
            )
            .unwrap()
            .unwrap();
        assert!(expanded_source_without_trailing_newline.ends_with('\n'));
    }
}
