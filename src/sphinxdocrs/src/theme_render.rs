//! `sphinxdocrs::theme_render` — Tier **H6c**: full per-page context for
//! rendering *real* Sphinx theme templates through `jinja2rs`.
//!
//! [`crate::theme`] ships a small, self-contained placeholder theme
//! (`sphinxdocrs_basic`) for when no real theme can be resolved. This module
//! is the opposite: it loads the *actual* theme's own `.html` templates
//! (found on disk via [`crate::theme_static::resolve_theme_templates`], the
//! same Python-assisted resolution `copy_theme_static_files` already uses
//! for static assets) and renders them through a real `jinja2rs::Environment`
//! — real `layout.html`/`page.html`, real macros (`relbar()`, `sidebar()`,
//! `css()`, `script()`), real `{% trans %}`/`_()` calls, real
//! `{% extends %}`/`{% include %}` inheritance.
//!
//! ## What is ported
//!
//! | upstream context key | source here |
//! | --- | --- |
//! | `pathto` | [`PathtoGlobal`] — `crate::util_osutil::relative_uri` between two `get_target_uri` results |
//! | `hasdoc` | [`HasdocGlobal`] — `env.all_docs` / `use_index` / a fixed `has_search = true` |
//! | `toctree()` | [`ToctreeGlobal`] — the *global* toctree from `crate::toctree::global_toctree_for_doc` (H5d), rendered fresh to HTML on every call with hrefs relative to the current page (see [`render_toc_html`]) |
//! | `toc` (per-page) | rendered from the current document's section tree, distinct from the global `toctree()` above |
//! | `sidebars` | [`resolve_sidebars`] — `html_sidebars` pattern-matched per docname via `crate::util_matching` (the same `fnmatch`-style glob translator `exclude_patterns`/`include_patterns` use), mirroring `StandaloneHTMLBuilder._get_sidebars`'s wildcard-precedence rule |
//! | `parents`/`next`/`prev`/`rellinks` | [`collect_relations`] — a pre-order flatten of the global toctree, mirroring `BuildEnvironment.collect_relations` |
//! | `pageurl` | per-page absolute URL from `html_baseurl` and the builder target URI |
//! | `theme_<option>` | merged `theme.conf`/`theme.toml` options + `html_theme_options` (config wins) |
//! | `html_context` | merged last (highest precedence), matching `self.globalcontext |= self.config.html_context` |
//! | `html-page-context` event | emitted per page via `BuildEnvironment::events_handle` (H4a), best-effort no-op when absent |
//!
//! **Accepted deviations** (see also `crate::toctree`'s own module doc):
//! - `toctree()` accepts `maxdepth`/`collapse`/`titles_only` kwargs; hidden
//!   node provenance is not retained, so `includehidden` is accepted but has
//!   no additional effect.
//! - `css_files`/`script_files` are primarily discovered by scanning
//!   `outdir/_static/` for top-level `*.css`/`*.js` files after static
//!   assets are copied (every copied asset gets linked, in the order
//!   `read_dir` returns them, sorted for determinism), with any files a
//!   Python extension registered via `app.add_css_file`/`app.add_js_file`
//!   (**H4c** — `crate::app_facade::PyAppFacade`) appended afterward if not
//!   already present. Registered attributes, loading methods, and local-file
//!   checksum query strings are rendered by the asset tag globals. Registered
//!   files are **not** copied into `_static/` themselves — a registered file
//!   renders correctly only when it already lands there through
//!   `html_static_path` or the active theme's own static files.
//! - `meta` (per-page docinfo) is not modeled. The default docutils viewport
//!   metatag is supplied through `metatags`; themes that declare their own
//!   viewport therefore receive both upstream viewport tags.
//! - `sphinx_version` comes from the vendored Sphinx runtime when available,
//!   matching the value exposed by upstream theme contexts.
//! - A theme building `titlesuffix`-style values via Jinja string
//!   concatenation (`" — "|safe + docstitle|e`) needs the `+` operator to
//!   propagate markup-safety the way Python MarkupSafe's `Markup.__add__`
//!   does; this is **not** a `theme_render`-level workaround — it's fixed
//!   in the vendored `minijinja` fork itself (`value::ops::add`), so every
//!   theme benefits without any theme-side or call-site change here.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use jinja2rs::Environment;
use markupsafers::Markup;
use minijinja::value::{Kwargs, Object, ObjectRepr, Value, from_args};
use minijinja::{Error, ErrorKind, State};

use crate::app_events::EventArg;
use crate::builders::html::PathStyle;
use crate::environment::BuildEnvironment;
use crate::toctree::{self, TocEntry};
use crate::util_osutil::relative_uri;
use crate::util_strypes::{html_escape_attr, html_escape_text, is_safe_html_attribute_name};
use crate::util_uri::is_url;

// ── PageState (shared, per-build) ─────────────────────────────────────────────

/// State shared by the `pathto`/`hasdoc`/`toctree` globals, built once per
/// [`ThemeRenderer`] (i.e. once per `build_all` call) and mutated only for
/// the "current page" between renders.
struct PageState {
    /// The docname currently being rendered (updated before each
    /// [`ThemeRenderer::render_page`] call).
    current_docname: Mutex<String>,
    /// Every docname discovered/read this build — backs `hasdoc(name)`.
    all_docs: HashSet<String>,
    /// Root document used by singlehtml's root-page link.
    root_doc: String,
    /// Whether a `genindex` page will be generated — backs
    /// `hasdoc('genindex')`.
    use_index: bool,
    /// The global toctree structure, re-rendered to HTML on every
    /// `toctree()` call (not just once at build start) because each link's
    /// href must be relative to whichever page is currently being
    /// rendered — a page nested under a subdirectory (e.g.
    /// `tutorial/foo.html`) needs `../usage/bar.html`, not the root-relative
    /// `usage/bar.html` a page at the root would need. Mirrors upstream's
    /// `toctree()` Jinja global, which is itself a per-page call computing
    /// fresh `pathto()`-relativized hrefs every time, not a fixed string.
    toc_entries: Vec<TocEntry>,
    /// Root-document toctree directives, preserving their captions and
    /// directive-local maxdepth values for real theme `toctree()` calls.
    toc_groups: Vec<TocGroup>,
    /// Toctree groups including hidden directives and descendants.
    toc_groups_with_hidden: Vec<TocGroup>,
    /// Output layout used to resolve page URIs and asset roots.
    path_style: PathStyle,
    /// Output directory used for local asset checksums.
    outdir: PathBuf,
    /// Attributes registered for CSS and JavaScript assets, keyed by filename.
    css_attributes: HashMap<String, HashMap<String, String>>,
    js_attributes: HashMap<String, HashMap<String, String>>,
    /// Access keys already emitted while rendering the current page.
    accesskeys: Mutex<HashSet<String>>,
}

#[derive(Debug, Clone)]
struct TocGroup {
    caption: Option<String>,
    entries: Vec<TocEntry>,
    max_depth: usize,
}

impl PageState {
    /// Return the `get_target_uri`-style URI for the page currently being
    /// rendered.
    fn current_target_uri(&self) -> String {
        let docname = self.current_docname.lock().unwrap().clone();
        state_target_uri(self, &docname)
    }
}

fn state_target_uri(state: &PageState, docname: &str) -> String {
    if state.path_style == PathStyle::Single {
        let (docname, fragment) = docname.split_once('#').unwrap_or((docname, ""));
        if docname == state.root_doc {
            return if fragment.is_empty() {
                String::new()
            } else {
                format!("#{fragment}")
            };
        }
        let uri = if state.all_docs.contains(docname) {
            PathStyle::Single.target_uri(docname, PathStyle::Single.link_suffix())
        } else {
            format!("{docname}.html")
        };
        if fragment.is_empty() {
            uri
        } else if uri.ends_with(".html") {
            format!("{uri}#{fragment}")
        } else {
            uri
        }
    } else {
        target_uri(state.path_style, docname)
    }
}

fn target_uri(path_style: PathStyle, docname: &str) -> String {
    let has_fragment = docname.contains('#');
    let (docname, fragment) = docname.split_once('#').unwrap_or((docname, ""));
    let uri = path_style.target_uri(docname, path_style.link_suffix());
    if !has_fragment {
        uri
    } else {
        format!("{uri}#{fragment}")
    }
}

fn content_root(path_style: PathStyle, docname: &str) -> String {
    let depth = path_style.content_root_depth(docname);
    if depth == 0 {
        "./".to_string()
    } else {
        "../".repeat(depth)
    }
}

fn page_relative_asset_url(path_style: PathStyle, docname: &str, path: &str) -> String {
    let path = basename_or_url(path);
    if path.is_empty() || path.contains("://") || path.starts_with('/') {
        return path;
    }
    let asset = if path.starts_with("_static/") {
        path
    } else {
        format!("_static/{path}")
    };
    let root = content_root(path_style, docname);
    if root == "./" {
        asset
    } else {
        format!("{root}{asset}")
    }
}

// ── pathto / hasdoc / toctree globals ─────────────────────────────────────────

/// `pathto(otheruri, resource=False)` — mirrors
/// `StandaloneHTMLBuilder.handle_page`'s inner `pathto` closure.
struct PathtoGlobal(Arc<PageState>);

impl std::fmt::Debug for PathtoGlobal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<pathto>")
    }
}

impl Object for PathtoGlobal {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn call(self: &Arc<Self>, _state: &State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        let otheruri = args
            .first()
            .map(|v| v.to_string())
            .ok_or_else(|| Error::new(ErrorKind::MissingArgument, "pathto() requires a name"))?;
        let resource = args.get(1).map(|v| v.is_true()).unwrap_or(false);

        if resource && otheruri.contains("://") {
            return Ok(Value::from_safe_string(otheruri));
        }
        let target_uri = if resource {
            otheruri
        } else {
            state_target_uri(&self.0, &otheruri)
        };
        let base_uri = self.0.current_target_uri();
        let uri = if self.0.path_style == PathStyle::Single {
            target_uri
        } else {
            relative_uri(&base_uri, &target_uri)
        };
        let uri = if uri.is_empty() { "#".to_string() } else { uri };
        // Mark the URI as already-safe markup: real templates apply this
        // through `{{ pathto(...)|e }}` (see e.g. `basic/layout.html`), and
        // real MarkupSafe's `escape()` is a no-op on values that are
        // already `Markup` — which real Sphinx relies on since a raw
        // path/URL string is never meant to have its `/` characters
        // HTML-entity-encoded. `Value::from_safe_string` gives the same
        // behavior here (the `|e` filter short-circuits on `is_safe()`).
        Ok(Value::from_safe_string(uri))
    }
}

/// `hasdoc(name)` — mirrors `StandaloneHTMLBuilder.handle_page`'s inner
/// `hasdoc` closure.
struct HasdocGlobal(Arc<PageState>);

impl std::fmt::Debug for HasdocGlobal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<hasdoc>")
    }
}

impl Object for HasdocGlobal {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn call(self: &Arc<Self>, _state: &State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        let name = args.first().map(|v| v.to_string()).unwrap_or_default();
        let found = self.0.all_docs.contains(&name)
            || name == "search"
            || (name == "genindex" && self.0.use_index);
        Ok(Value::from(found))
    }
}

/// `toctree(**kwargs)` — mirrors
/// `StandaloneHTMLBuilder._get_local_toctree` for the native global toctree.
struct ToctreeGlobal(Arc<PageState>);

impl std::fmt::Debug for ToctreeGlobal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<toctree>")
    }
}

impl Object for ToctreeGlobal {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn call(self: &Arc<Self>, _state: &State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        let (_, kwargs) = from_args::<(&[Value], Kwargs)>(args)?;
        let requested_max_depth = kwargs.get::<Option<Value>>("maxdepth")?.and_then(|value| {
            let text = value.to_string();
            (!text.is_empty())
                .then(|| text.parse::<usize>().ok())
                .flatten()
        });
        let collapse = kwargs
            .get::<Option<Value>>("collapse")?
            .map(|value| matches!(value.to_string().as_str(), "true" | "True" | "1"))
            .unwrap_or(true);
        let titles_only = kwargs
            .get::<Option<Value>>("titles_only")?
            .map(|value| matches!(value.to_string().as_str(), "true" | "True" | "1"))
            .unwrap_or(false);
        let include_hidden = kwargs
            .get::<Option<Value>>("includehidden")?
            .map(|value| matches!(value.to_string().as_str(), "true" | "True" | "1"))
            .unwrap_or(false);
        let base_uri = self.0.current_target_uri();
        let current_docname = self.0.current_docname.lock().unwrap().clone();
        let html = render_toc_groups(
            if include_hidden {
                &self.0.toc_groups_with_hidden
            } else {
                &self.0.toc_groups
            },
            &self.0.toc_entries,
            &base_uri,
            self.0.path_style,
            requested_max_depth,
            collapse,
            titles_only,
            &current_docname,
        );
        Ok(markupsafers::minijinja_compat::markup_to_value(
            Markup::from_safe(html),
        ))
    }
}

/// `js_tag(js)` / `css_tag(css)` — mirrors `handle_page`'s inner
/// `js_tag`/`css_tag` closures for the case our asset lists always hit
/// (plain filename strings, not `_JavaScript`/`_CascadingStyleSheet`
/// objects with extra attributes/priority): a plain `<script src=... >`
/// or `<link rel="stylesheet" ...>` tag with a `pathto(..., resource=True)`
/// href. Asset metadata is resolved from [`PageState`] by filename, including
/// local-file checksum query strings and registered tag attributes.
struct JsTagGlobal(Arc<PageState>);

impl std::fmt::Debug for JsTagGlobal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<js_tag>")
    }
}

impl Object for JsTagGlobal {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn call(self: &Arc<Self>, _state: &State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        let js = args.first().map(asset_filename).unwrap_or_default();
        let uri = append_checksum(
            resource_pathto(&self.0, &js),
            file_checksum(&self.0.outdir, &js).as_deref(),
        );
        let mut asset_attributes = self.0.js_attributes.get(&js).cloned().unwrap_or_default();
        let body = asset_attributes.remove("body").unwrap_or_default();
        if let Some(loading_method) = asset_attributes.remove("loading_method") {
            if matches!(loading_method.as_str(), "async" | "defer") {
                asset_attributes.insert(loading_method.clone(), loading_method);
            }
        }
        let attributes = render_attributes(&asset_attributes);
        let prefix = if attributes.is_empty() {
            "<script".to_string()
        } else {
            format!("<script {attributes}")
        };
        Ok(markupsafers::minijinja_compat::markup_to_value(
            Markup::from_safe(format!(
                "{prefix} src=\"{}\">{body}</script>",
                html_escape_attr(&uri),
            )),
        ))
    }
}

struct CssTagGlobal(Arc<PageState>);

impl std::fmt::Debug for CssTagGlobal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<css_tag>")
    }
}

/// `accesskey(key)` — mirrors Sphinx's context-aware helper by emitting each
/// access key at most once during a page render.
struct AccesskeyGlobal(Arc<PageState>);

impl std::fmt::Debug for AccesskeyGlobal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<accesskey>")
    }
}

impl Object for AccesskeyGlobal {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn call(self: &Arc<Self>, _state: &State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        let key = args.first().map(Value::to_string).unwrap_or_default();
        Ok(Value::from_safe_string(accesskey_markup(
            &mut self.0.accesskeys.lock().unwrap(),
            &key,
        )))
    }
}

fn accesskey_markup(seen: &mut HashSet<String>, key: &str) -> String {
    if key.is_empty() || !seen.insert(key.to_string()) {
        return String::new();
    }
    format!("accesskey=\"{}\"", html_escape_attr(key))
}

impl Object for CssTagGlobal {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Plain
    }

    fn call(self: &Arc<Self>, _state: &State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        let css = args.first().map(asset_filename).unwrap_or_default();
        let uri = append_checksum(
            resource_pathto(&self.0, &css),
            file_checksum(&self.0.outdir, &css).as_deref(),
        );
        let attributes = self
            .0
            .css_attributes
            .get(&css)
            .map(render_attributes)
            .unwrap_or_default();
        let prefix = if attributes.is_empty() {
            "<link".to_string()
        } else {
            format!("<link {attributes}")
        };
        Ok(markupsafers::minijinja_compat::markup_to_value(
            Markup::from_safe(format!(
                "{prefix} rel=\"stylesheet\" type=\"text/css\" href=\"{}\" />",
                html_escape_attr(&uri)
            )),
        ))
    }
}

fn render_attributes(attributes: &HashMap<String, String>) -> String {
    let mut entries: Vec<_> = attributes
        .iter()
        .filter(|(key, _)| key.as_str() != "priority" && key.as_str() != "loading_method")
        .collect();
    entries.sort_by_key(|(left, _)| *left);
    entries
        .into_iter()
        .filter(|(key, _)| is_safe_html_attribute_name(key))
        .map(|(key, value)| format!("{}=\"{}\"", key, html_escape_attr(value)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn append_checksum(uri: String, checksum: Option<&str>) -> String {
    match checksum {
        Some(checksum) => format!("{uri}?v={checksum}"),
        None => uri,
    }
}

fn file_checksum(outdir: &Path, filename: &str) -> Option<String> {
    if filename.contains("://") || filename.contains('?') {
        return None;
    }
    let path = if filename.starts_with("_static/") {
        outdir.join(filename)
    } else {
        outdir.join("_static").join(filename)
    };
    let content = std::fs::read(path).ok()?;
    if content.is_empty() {
        return None;
    }
    let mut crc = 0xffff_ffffu32;
    for byte in content.into_iter().filter(|byte| *byte != b'\r') {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    Some(format!("{:08x}", !crc))
}

fn asset_filename(value: &Value) -> String {
    value
        .get_item(&Value::from("filename"))
        .map(|filename| filename.to_string())
        .unwrap_or_else(|_| value.to_string())
}

/// Shared `pathto(name, resource=True)` computation used by
/// [`JsTagGlobal`]/[`CssTagGlobal`].
fn resource_pathto(state: &PageState, name: &str) -> String {
    if name.contains("://") {
        return name.to_string();
    }
    let name = if name.starts_with("_static/") {
        name.to_string()
    } else {
        format!("_static/{name}")
    };
    let base_uri = state.current_target_uri();
    let uri = relative_uri(&base_uri, &name);
    if uri.is_empty() { "#".to_string() } else { uri }
}

/// Render a [`TocEntry`] tree as nested `<ul>`/`<li>` HTML, mirroring the
/// shape (not the exact class names/IDs) of
/// `sphinx.environment.adapters.toctree`'s `compact_paragraph`/`bullet_list`
/// output. `base_uri` is the `get_target_uri`-style URI of the page this
/// HTML is being rendered *for*, so every link can be relativized against
/// it (mirrors upstream's `pathto()`-based link construction) — a raw
/// `get_target_uri` result is root-relative and 404s from any page not at
/// the project root.
fn global_toc_groups(
    env: &BuildEnvironment,
    root_doc: &str,
    include_hidden: bool,
) -> Option<Vec<TocGroup>> {
    let tree = env.get_doctree(root_doc).ok()?;
    let mut groups = Vec::new();
    for id in 0..tree.nodes_len() {
        let docutilsrs::doctree::NodeKind::Toctree {
            caption,
            maxdepth,
            hidden,
            entries,
            ..
        } = &tree.node(id).kind
        else {
            continue;
        };
        if *hidden && !include_hidden {
            continue;
        }
        let entries: Vec<String> = entries
            .iter()
            .map(|entry| crate::environment::docname_join(root_doc, entry))
            .collect();
        let resolved = if include_hidden {
            toctree::resolve_from_entries_with_hidden(env, &entries, 0)
        } else {
            toctree::resolve_from_entries(env, &entries, 0)
        };
        if !resolved.is_empty() {
            groups.push(TocGroup {
                caption: caption.clone(),
                entries: resolved,
                max_depth: (*maxdepth).max(0) as usize,
            });
        }
    }
    Some(groups)
}

fn enrich_toc_entries_with_sections(env: &BuildEnvironment, entries: &mut [TocEntry]) {
    for entry in entries {
        enrich_toc_entries_with_sections(env, &mut entry.children);
        let Some(tree) = env.get_doctree(&entry.docname).ok() else {
            continue;
        };
        let mut sections = local_toc_from_doctree(Some(&tree), &entry.docname);
        if sections
            .first()
            .is_some_and(|section| env.titles.get(&entry.docname) == Some(&section.title))
        {
            let root = sections.remove(0);
            sections = root.children;
        }
        sections.extend(std::mem::take(&mut entry.children));
        entry.children = sections;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_toc_groups(
    groups: &[TocGroup],
    fallback_entries: &[TocEntry],
    base_uri: &str,
    path_style: PathStyle,
    requested_max_depth: Option<usize>,
    collapse: bool,
    titles_only: bool,
    current_docname: &str,
) -> String {
    if groups.is_empty() {
        return render_toc_html_with_options(
            fallback_entries,
            base_uri,
            path_style,
            requested_max_depth.unwrap_or(0),
            collapse,
            titles_only,
            true,
            current_docname,
        );
    }

    let mut out = String::new();
    for group in groups {
        if group.entries.is_empty() {
            continue;
        }
        if let Some(caption) = &group.caption {
            out.push_str(&format!(
                "<p class=\"caption\" role=\"heading\"><span class=\"caption-text\">{}</span></p>\n",
                html_escape_text(caption)
            ));
        }
        let max_depth = requested_max_depth
            .filter(|depth| *depth != 0)
            .unwrap_or(group.max_depth);
        out.push_str(&render_toc_html_with_options(
            &group.entries,
            base_uri,
            path_style,
            max_depth,
            collapse,
            titles_only,
            true,
            current_docname,
        ));
    }
    out
}

fn render_toc_html(entries: &[TocEntry], base_uri: &str, path_style: PathStyle) -> String {
    render_toc_html_with_options(entries, base_uri, path_style, 0, false, false, false, "")
}

#[allow(clippy::too_many_arguments)]
fn render_toc_html_with_options(
    entries: &[TocEntry],
    base_uri: &str,
    path_style: PathStyle,
    max_depth: usize,
    collapse: bool,
    titles_only: bool,
    depth_classes: bool,
    current_docname: &str,
) -> String {
    render_toc_html_at_depth(
        entries,
        base_uri,
        path_style,
        max_depth,
        collapse,
        titles_only,
        depth_classes,
        current_docname,
        1,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_toc_html_at_depth(
    entries: &[TocEntry],
    base_uri: &str,
    path_style: PathStyle,
    max_depth: usize,
    collapse: bool,
    titles_only: bool,
    depth_classes: bool,
    current_docname: &str,
    depth: usize,
) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let list_is_current = !current_docname.is_empty()
        && entries
            .iter()
            .any(|entry| toc_branch_contains(entry, current_docname));
    let mut out = if list_is_current {
        String::from("<ul class=\"current\">\n")
    } else {
        String::from("<ul>\n")
    };
    for entry in entries {
        let target_uri = target_uri(path_style, &entry.docname);
        let href = relative_uri(base_uri, &target_uri);
        let href = if href.is_empty() {
            target_uri
                .split_once('#')
                .map(|(_, fragment)| format!("#{fragment}"))
                .unwrap_or_else(|| "#".to_string())
        } else {
            href
        };
        let is_current = !current_docname.is_empty() && entry.docname == current_docname;
        let is_current_branch =
            !current_docname.is_empty() && toc_branch_contains(entry, current_docname);
        let current_anchor_class = if is_current { "current " } else { "" };
        if depth_classes {
            let current_item_class = if is_current_branch { " current" } else { "" };
            out.push_str(&format!(
                "<li class=\"toctree-l{depth}{current_item_class}\"><a class=\"{current_anchor_class}reference internal\" href=\"{}\">{}</a>",
                html_escape_attr(&href),
                html_escape_text(&entry.title)
            ));
        } else {
            out.push_str(&format!(
                "<li><a class=\"{current_anchor_class}reference internal\" href=\"{}\">{}</a>",
                html_escape_attr(&href),
                html_escape_text(&entry.title)
            ));
        }
        let within_depth = max_depth == 0 || depth < max_depth;
        let on_current_branch = !collapse || toc_branch_contains(entry, current_docname);
        if !entry.children.is_empty() && within_depth && on_current_branch {
            let children = if titles_only {
                entry
                    .children
                    .iter()
                    .filter(|child| !child.docname.contains('#'))
                    .cloned()
                    .collect::<Vec<_>>()
            } else {
                entry.children.clone()
            };
            out.push_str(&render_toc_html_at_depth(
                &children,
                base_uri,
                path_style,
                max_depth,
                collapse,
                titles_only,
                depth_classes,
                current_docname,
                depth + 1,
            ));
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ul>\n");
    out
}

fn toc_branch_contains(entry: &TocEntry, docname: &str) -> bool {
    entry.docname == docname
        || entry
            .children
            .iter()
            .any(|child| toc_branch_contains(child, docname))
}

/// Extract section headings for a page-local TOC. Unlike the global
/// toctree, this never follows document-level `.. toctree::` entries.
pub(crate) fn local_toc_from_doctree(
    doctree: Option<&docutilsrs::doctree::Doctree>,
    docname: &str,
) -> Vec<TocEntry> {
    fn text_content(
        tree: &docutilsrs::doctree::Doctree,
        id: docutilsrs::doctree::NodeId,
    ) -> String {
        let node = tree.node(id);
        match &node.kind {
            docutilsrs::doctree::NodeKind::Text(text) => text.clone(),
            _ => node
                .children
                .iter()
                .map(|&child| text_content(tree, child))
                .collect(),
        }
    }

    fn module_target_in_section(
        tree: &docutilsrs::doctree::Doctree,
        section_id: docutilsrs::doctree::NodeId,
    ) -> Option<String> {
        let mut pending = tree
            .node(section_id)
            .children
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>();
        while let Some(node_id) = pending.pop() {
            let node = tree.node(node_id);
            match &node.kind {
                docutilsrs::doctree::NodeKind::Target { ids, .. } if ids.starts_with("module-") => {
                    return Some(ids.clone());
                }
                docutilsrs::doctree::NodeKind::Section { .. } => continue,
                docutilsrs::doctree::NodeKind::ObjectDescription { classes, .. }
                    if classes.split_whitespace().any(|class| class == "py") =>
                {
                    continue;
                }
                _ => pending.extend(node.children.iter().rev().copied()),
            }
        }
        None
    }

    fn cpp_member_toc_title(
        tree: &docutilsrs::doctree::Doctree,
        node_id: docutilsrs::doctree::NodeId,
        sig_text: &str,
    ) -> Option<String> {
        let (_, declaration) = sig_text.split_once(' ')?;
        let name = crate::domains::parameter_name(declaration)
            .or_else(|| crate::domains::last_top_level_word(declaration))?;
        let mut scopes = Vec::new();
        let mut parent = tree.node(node_id).parent;
        while let Some(parent_id) = parent {
            if let docutilsrs::doctree::NodeKind::ObjectDescription {
                classes, sig_text, ..
            } = &tree.node(parent_id).kind
                && classes.split_whitespace().any(|class| class == "cpp")
                && let Some((directive, declaration)) = sig_text.split_once(' ')
                && matches!(
                    directive,
                    "cpp:class"
                        | "cpp:struct"
                        | "cpp:union"
                        | "cpp:enum"
                        | "cpp:enum-class"
                        | "cpp:enum-struct"
                        | "cpp:concept"
                        | "cpp:namespace"
                )
                && let Some(scope) = crate::domains::last_top_level_word(declaration)
            {
                scopes.push(scope.rsplit("::").next().unwrap_or(scope).to_string());
            }
            parent = tree.node(parent_id).parent;
        }
        scopes.reverse();
        scopes.push(name.rsplit("::").next().unwrap_or(name).to_string());
        Some(scopes.join("::"))
    }

    fn c_function_toc_title(sig_text: &str) -> Option<String> {
        let (_, declaration) = sig_text.split_once(' ')?;
        let (open, _) = crate::domains::function_parameter_range(declaration)?;
        let name = crate::domains::last_top_level_word(&declaration[..open])?;
        Some(format!("{}()", name.trim_start_matches(['*', '&'])))
    }

    fn sections(
        tree: &docutilsrs::doctree::Doctree,
        parent: docutilsrs::doctree::NodeId,
        docname: &str,
        level: usize,
        document_title: &str,
    ) -> Vec<TocEntry> {
        let mut entries = Vec::new();
        let mut current_module = None;
        for &id in &tree.node(parent).children {
            let node = tree.node(id);
            if let docutilsrs::doctree::NodeKind::Target { ids, .. } = &node.kind {
                current_module = ids.strip_prefix("module-").map(str::to_string);
                continue;
            }
            let mut object_type = "";
            let mut has_c = false;
            let mut has_cpp = false;
            let mut has_py = false;
            let mut has_confval = false;
            let mut has_envvar = false;
            let mut has_module = false;
            let mut has_autoattribute = false;
            let mut has_namespace_control = false;
            if let docutilsrs::doctree::NodeKind::ObjectDescription { classes, .. } = &node.kind {
                for class in classes.split_whitespace() {
                    object_type = class;
                    match class {
                        "c" => has_c = true,
                        "cpp" => has_cpp = true,
                        "py" => has_py = true,
                        "confval" => has_confval = true,
                        "envvar" => has_envvar = true,
                        "module" => has_module = true,
                        "autoattribute" => has_autoattribute = true,
                        "namespace-push" | "namespace-pop" => has_namespace_control = true,
                        _ => {}
                    }
                }
            }
            let entry = match &node.kind {
                docutilsrs::doctree::NodeKind::ObjectDescription { .. }
                    if (has_cpp || has_c)
                        && has_namespace_control
                        && matches!(object_type, "namespace-push" | "namespace-pop") =>
                {
                    entries.extend(sections(tree, id, docname, level, document_title));
                    continue;
                }
                docutilsrs::doctree::NodeKind::ObjectDescription {
                    no_contents_entry: true,
                    ..
                } => {
                    entries.extend(sections(
                        tree,
                        id,
                        docname,
                        level,
                        document_title,
                    ));
                    continue;
                }
                docutilsrs::doctree::NodeKind::Section { ids, .. } => {
                    let Some(title) = node.children.iter().find_map(|&child| {
                        let title_node = tree.node(child);
                        matches!(title_node.kind, docutilsrs::doctree::NodeKind::Title)
                            .then(|| text_content(tree, child))
                    }) else {
                        continue;
                    };
                    let module_target = module_target_in_section(tree, id);
                    Some(TocEntry {
                        docname: if level == 0
                            && entries.is_empty()
                            && (document_title.is_empty() || title == document_title)
                        {
                            format!("{docname}#")
                        } else if let Some(module_target) = module_target {
                            format!("{docname}#{module_target}")
                        } else if let Some(module) = current_module.as_deref() {
                            format!("{docname}#module-{module}")
                        } else {
                            format!("{docname}#{ids}")
                        },
                        title,
                        children: sections(
                            tree,
                            id,
                            docname,
                            level + 1,
                            document_title,
                        ),
                    })
                }
                docutilsrs::doctree::NodeKind::ObjectDescription {
                    ids,
                    sig_text,
                    ..
                } if has_confval => {
                    let title = sig_text.strip_prefix("confval ").unwrap_or(sig_text).trim();
                    Some(TocEntry {
                        docname: format!("{docname}#{ids}"),
                        title: title.to_string(),
                        children: Vec::new(),
                    })
                }
                docutilsrs::doctree::NodeKind::ObjectDescription {
                    classes,
                    ids,
                    sig_text,
                    ..
                } if !ids.is_empty()
                    && classes != "std option"
                    && classes != "std event"
                    && classes != "describe"
                    && classes != "object"
                    && !has_envvar
                    && !has_module =>
                {
                    let title = if has_autoattribute {
                        current_module
                            .as_deref()
                            .and_then(|module| ids.strip_prefix(&format!("{module}.")))
                            .unwrap_or(ids)
                            .to_string()
                    } else if has_py && sig_text.starts_with("class ") {
                        sig_text
                            .strip_prefix("class ")
                            .unwrap_or(sig_text)
                            .split_once('(')
                            .map(|(name, _)| name)
                            .unwrap_or_else(|| sig_text.strip_prefix("class ").unwrap_or(sig_text))
                            .rsplit('.')
                            .next()
                            .unwrap_or(sig_text)
                            .to_string()
                    } else if has_py {
                        let name = if matches!(object_type, "attribute" | "property" | "data") {
                            sig_text
                                .split([':', '='])
                                .next()
                                .map(str::trim)
                                .unwrap_or(sig_text)
                        } else {
                            sig_text
                                .split_once('(')
                                .map(|(name, _)| name.trim())
                                .unwrap_or_else(|| {
                                    sig_text
                                        .split_once('=')
                                        .map(|(name, _)| name.trim())
                                        .unwrap_or(sig_text.trim())
                                })
                        };
                        let short_name = name.rsplit('.').next().unwrap_or(name);
                        let parent_class =
                            node.parent
                                .and_then(|parent_id| match &tree.node(parent_id).kind {
                                    docutilsrs::doctree::NodeKind::ObjectDescription {
                                        classes,
                                        sig_text,
                                        ..
                                    } if classes.split_whitespace().any(|class| class == "py")
                                        && sig_text.starts_with("class ") =>
                                    {
                                        Some(
                                            sig_text
                                                .strip_prefix("class ")
                                                .unwrap_or(sig_text)
                                                .split_once('(')
                                                .map(|(name, _)| name)
                                                .unwrap_or_else(|| {
                                                    sig_text
                                                        .strip_prefix("class ")
                                                        .unwrap_or(sig_text)
                                                })
                                                .rsplit('.')
                                                .next()
                                                .unwrap_or(sig_text)
                                                .to_string(),
                                        )
                                    }
                                    _ => None,
                                })
                                .or_else(|| {
                                    if !matches!(
                                        object_type,
                                        "method" | "classmethod" | "staticmethod" | "property"
                                    ) {
                                        return None;
                                    }
                                    let (owner, _) = name.rsplit_once('.')?;
                                    Some(owner.rsplit('.').next().unwrap_or(owner).to_string())
                                });
                        let member = if sig_text.contains('(') {
                            format!("{short_name}()")
                        } else {
                            short_name.to_string()
                        };
                        parent_class
                            .map(|class_name| format!("{class_name}.{member}"))
                            .unwrap_or(member)
                    } else if has_cpp
                        && let Some((directive, _)) = sig_text.split_once(' ')
                        && matches!(directive, "cpp:member" | "cpp:var")
                    {
                        cpp_member_toc_title(tree, id, sig_text).unwrap_or_else(|| {
                            sig_text
                                .split_once(' ')
                                .map(|(_, signature)| signature.trim())
                                .unwrap_or(sig_text)
                                .to_string()
                        })
                    } else if has_c && sig_text.starts_with("c:function ")
                    {
                        c_function_toc_title(sig_text).unwrap_or_else(|| {
                            sig_text
                                .split_once(' ')
                                .map(|(_, signature)| signature.trim())
                                .unwrap_or(sig_text)
                                .to_string()
                        })
                    } else if classes == "rst directive" {
                        if ids == "directive-rst-directive" {
                            ".. rst:directive::".to_string()
                        } else if sig_text.starts_with(".. ") {
                            sig_text
                                .split_once("::")
                                .map(|(signature, _)| format!("{signature}::"))
                                .unwrap_or_else(|| sig_text.to_string())
                        } else {
                            format!(".. {sig_text}::")
                        }
                    } else if classes == "rst directive:option" {
                        if ids == "directive-rst-directive-option" {
                            ".. rst:directive:option::".to_string()
                        } else {
                            sig_text
                                .split_whitespace()
                                .next()
                                .unwrap_or(sig_text)
                                .to_string()
                        }
                    } else {
                        sig_text
                            .split_once(' ')
                            .map(|(_, signature)| signature.trim())
                            .unwrap_or(sig_text)
                            .to_string()
                    };
                    Some(TocEntry {
                        docname: format!("{docname}#{ids}"),
                        title,
                        children: sections(
                            tree,
                            id,
                            docname,
                            level,
                            document_title,
                        ),
                    })
                }
                docutilsrs::doctree::NodeKind::Container { classes }
                    if classes.chars().next().is_some_and(char::is_uppercase)
                        && current_module.is_some() =>
                {
                    let class_name = classes.split_whitespace().next().unwrap_or(classes);
                    Some(TocEntry {
                        docname: format!(
                            "{docname}#{}.{class_name}",
                            current_module.as_deref().unwrap_or_default()
                        ),
                        title: class_name.to_string(),
                        children: sections(
                            tree,
                            id,
                            docname,
                            level + 1,
                            document_title,
                        ),
                    })
                }
                _ => None,
            };
            if let Some(entry) = entry {
                entries.push(entry);
            }
        }
        entries
    }

    doctree
        .map(|tree| {
            let document_title = match &tree.node(tree.root()).kind {
                docutilsrs::doctree::NodeKind::Document { title, .. } => title.as_str(),
                _ => "",
            };
            let mut entries = sections(tree, tree.root(), docname, 0, document_title);
            let hidden_root = tree
                .node(tree.root())
                .children
                .iter()
                .find_map(|&id| match &tree.node(id).kind {
                    docutilsrs::doctree::NodeKind::Section { classes, .. } => Some(
                        classes
                            .split_whitespace()
                            .any(|class| class == "hide-header"),
                    ),
                    _ => None,
                })
                .unwrap_or(false);
            if hidden_root && !entries.is_empty() {
                let root_entry = entries.remove(0);
                entries = root_entry.children;
            }
            entries
        })
        .unwrap_or_default()
}

fn local_toc_for_theme(
    theme_name: &str,
    docname: &str,
    document_title: Option<&str>,
    mut entries: Vec<TocEntry>,
) -> Vec<TocEntry> {
    let document_target = format!("{docname}#");
    let has_document_title = entries
        .first()
        .is_some_and(|entry| entry.docname == document_target);
    if entries.len() == 1 && has_document_title && entries[0].children.is_empty() {
        return Vec::new();
    }
    if theme_name == "sphinx13" {
        if !has_document_title
            && !entries.is_empty()
            && let Some(title) = document_title
        {
            entries = vec![TocEntry {
                docname: document_target,
                title: title.to_string(),
                children: entries,
            }];
        }
        entries
    } else if has_document_title {
        entries.remove(0).children
    } else {
        entries
    }
}

// ── relations (parents / prev / next) ─────────────────────────────────────────

/// One document's position in the global toctree's pre-order reading
/// sequence. Mirrors the tuple `BuildEnvironment.collect_relations()` stores
/// per docname (`parent`, `prev`, `next`), simplified to plain docnames.
#[derive(Debug, Clone, Default)]
struct Relation {
    parent: Option<String>,
    prev: Option<String>,
    next: Option<String>,
}

/// Flatten the global toctree into pre-order `(docname, parent)` pairs, then
/// derive `prev`/`next` from adjacency in that flattened order — mirrors
/// `BuildEnvironment.collect_relations`'s traversal shape.
#[cfg(test)]
fn collect_relations(entries: &[TocEntry]) -> HashMap<String, Relation> {
    let mut flat: Vec<(String, Option<String>)> = Vec::new();
    let mut paths: Vec<(String, Option<String>)> = Vec::new();
    let mut seen = HashSet::new();
    let mut active = HashSet::new();
    fn walk(
        entries: &[TocEntry],
        parent: Option<&str>,
        flat: &mut Vec<(String, Option<String>)>,
        paths: &mut Vec<(String, Option<String>)>,
        seen: &mut HashSet<String>,
        active: &mut HashSet<String>,
    ) {
        for entry in entries {
            if !active.insert(entry.docname.clone()) {
                continue;
            }
            let parent = parent.map(str::to_owned);
            paths.push((entry.docname.clone(), parent.clone()));
            if seen.insert(entry.docname.clone()) {
                flat.push((entry.docname.clone(), parent));
            }
            walk(
                &entry.children,
                Some(&entry.docname),
                flat,
                paths,
                seen,
                active,
            );
            active.remove(&entry.docname);
        }
    }
    walk(entries, None, &mut flat, &mut paths, &mut seen, &mut active);

    let mut relations = HashMap::new();
    for (i, (docname, parent)) in flat.iter().enumerate() {
        let prev = if i > 0 {
            Some(flat[i - 1].0.clone())
        } else {
            None
        };
        let next = flat.get(i + 1).map(|(d, _)| d.clone());
        relations.entry(docname.clone()).or_insert(Relation {
            parent: parent.clone(),
            prev,
            next,
        });
    }
    for (docname, parent) in paths {
        let relation = relations.entry(docname).or_default();
        if parent.as_ref().is_some_and(|candidate| {
            relation
                .parent
                .as_ref()
                .is_none_or(|selected| candidate > selected)
        }) {
            relation.parent = parent;
        }
    }
    relations
}

fn collect_environment_relations(
    env: &crate::environment::BuildEnvironment,
) -> HashMap<String, Relation> {
    let root_doc = env.config.root_doc();
    let mut flat = Vec::new();
    let mut paths = Vec::new();
    let mut traversed = HashSet::new();
    let mut active = HashSet::new();

    fn walk(
        env: &crate::environment::BuildEnvironment,
        docname: &str,
        parent: Option<&str>,
        flat: &mut Vec<(String, Option<String>)>,
        paths: &mut Vec<(String, Option<String>)>,
        traversed: &mut HashSet<String>,
        active: &mut HashSet<String>,
    ) {
        if parent == Some(docname) || !active.insert(docname.to_string()) {
            return;
        }
        let parent = parent.map(str::to_owned);
        paths.push((docname.to_string(), parent.clone()));
        if traversed.insert(docname.to_string()) {
            flat.push((docname.to_string(), parent));
        }
        let children = env
            .toctree_includes
            .get(docname)
            .into_iter()
            .flatten()
            .chain(
                env.hidden_toctree_includes
                    .get(docname)
                    .into_iter()
                    .flatten(),
            );
        for child in children {
            walk(env, child, Some(docname), flat, paths, traversed, active);
        }
        active.remove(docname);
    }

    walk(
        env,
        &root_doc,
        None,
        &mut flat,
        &mut paths,
        &mut traversed,
        &mut active,
    );

    let mut relations = HashMap::new();
    for (index, (docname, parent)) in flat.iter().enumerate() {
        relations.entry(docname.clone()).or_insert(Relation {
            parent: parent.clone(),
            prev: index
                .checked_sub(1)
                .map(|previous| flat[previous].0.clone()),
            next: flat.get(index + 1).map(|(next, _)| next.clone()),
        });
    }
    for (docname, parent) in paths {
        let relation = relations.entry(docname).or_default();
        if parent.as_ref().is_some_and(|candidate| {
            relation
                .parent
                .as_ref()
                .is_none_or(|selected| candidate > selected)
        }) {
            relation.parent = parent;
        }
    }
    relations
}

fn append_relation_rellinks(
    rellinks: &mut Vec<serde_json::Value>,
    relation: &Relation,
    title_of: impl Fn(&str) -> String,
) {
    if let Some(docname) = &relation.next {
        rellinks.push(serde_json::json!([docname, title_of(docname), "N", "next"]));
    }
    if let Some(docname) = &relation.prev {
        rellinks.push(serde_json::json!([
            docname,
            title_of(docname),
            "P",
            "previous"
        ]));
    }
}

fn parent_chain(
    docname: &str,
    relations: &HashMap<String, Relation>,
    root_doc: &str,
) -> Vec<String> {
    let mut parents = Vec::new();
    let mut current = docname;
    while let Some(parent) = relations
        .get(current)
        .and_then(|relation| relation.parent.as_deref())
    {
        if parent == root_doc {
            break;
        }
        parents.push(parent.to_string());
        current = parent;
    }
    parents.reverse();
    parents
}

// ── sidebars (html_sidebars pattern matching) ─────────────────────────────────

/// `sphinx.util.matching.patmatch(name, pattern)`: does `pattern` (a
/// shell-glob using the same syntax as `exclude_patterns`/
/// `include_patterns` — `*`, `**`, `?`, `[...]`) match `name`? Reuses
/// `crate::util_matching::translate_pattern`, the same glob-to-regex
/// translator `Matcher`/`Project::discover` are built on.
fn patmatch(name: &str, pattern: &str) -> bool {
    let Ok(re) = regex::Regex::new(&format!(
        "^{}",
        crate::util_matching::translate_pattern(pattern)
    )) else {
        return false;
    };
    re.is_match(name)
}

/// `sphinx.builders.html._has_wildcard`: does `pattern` contain any glob
/// metacharacter?
fn has_wildcard(pattern: &str) -> bool {
    pattern.contains(['*', '?', '['])
}

/// Resolve the sidebar template list for `docname`, mirroring
/// `StandaloneHTMLBuilder._get_sidebars`'s precedence rule: iterate
/// `html_sidebars` in declaration order; every matching pattern overwrites
/// the previous match *unless* the previous match was non-wildcarded and
/// the new one is wildcarded (so an exact-docname pattern always wins over
/// a glob, regardless of which was declared first or last; among multiple
/// non-wildcarded or multiple wildcarded matches, the last one declared
/// wins). Falls back to `default_sidebars` when nothing matches.
fn resolve_sidebars(
    docname: &str,
    html_sidebars: &[(String, Vec<String>)],
    default_sidebars: &[String],
) -> Vec<String> {
    let mut matched: Option<&str> = None;
    let mut sidebars: Vec<String> = default_sidebars.to_vec();
    for (pattern, templates) in html_sidebars {
        if !patmatch(docname, pattern) {
            continue;
        }
        if matched.is_some() && has_wildcard(pattern) {
            // An exact pattern already matched; a later wildcard pattern
            // does not override it (matches upstream's `continue`).
            continue;
        }
        matched = Some(pattern);
        sidebars = templates.clone();
    }
    sidebars
}

// ── ThemeRenderer ──────────────────────────────────────────────────────────────

/// Renders pages through the *real* resolved Sphinx theme's own templates.
///
/// Construct once per `build_all` call via [`ThemeRenderer::new`] (`None`
/// when the theme can't be resolved — e.g. no Python/Sphinx available —
/// callers should fall back to [`crate::theme::ThemeRenderer`] in that
/// case), then call [`render_page`](Self::render_page) once per document.
pub struct ThemeRenderer {
    env: Environment,
    state: Arc<PageState>,
    /// Global (build-wide) context shared by every page: theme options,
    /// `html_context`, project metadata, relations, css/script file lists.
    global_ctx: serde_json::Map<String, serde_json::Value>,
    relations: HashMap<String, Relation>,
    /// Raw `html_sidebars` pattern table (pattern, template list), matched
    /// per docname in [`render_page`](Self::render_page) via
    /// [`resolve_sidebars`].
    html_sidebars: Vec<(String, Vec<String>)>,
    /// Sidebar templates to use when no `html_sidebars` pattern matches a
    /// page — mirrors `self.theme.sidebar_templates` (the classic `basic`
    /// theme's own default list; see the module accepted-deviation note).
    default_sidebars: Vec<String>,
    /// The default Sphinx viewport tag rendered through the theme's
    /// `metatags` context. Themes such as basic may also emit their own
    /// viewport in the surrounding template; upstream keeps both tags.
    default_metatags: String,
}

impl ThemeRenderer {
    /// Attempt to resolve the active theme's real templates and build a
    /// renderer for `env`. `outdir` must already contain the copied static
    /// assets (`copy_theme_static_files`/`copy_html_static_path` should run
    /// first) so `css_files`/`script_files` can be discovered.
    ///
    /// `all_docs` is the set of docnames actually being built in this run
    /// (backs the `hasdoc()` Jinja2 global). Callers should pass the same
    /// docname list they're about to iterate in their write phase, **not**
    /// necessarily `env.all_docs.keys()` — a caller that skipped the H2
    /// read phase (`BuildEnvironment::find_files`/`read_all`) and instead
    /// discovered docnames by walking the filesystem directly would
    /// otherwise get an empty `hasdoc()` for every name, producing output
    /// that silently differs from the two-phase path (e.g. a themed
    /// `{% if hasdoc('about') %}` link present in one build but not the
    /// other for the exact same project).
    ///
    /// Returns `None` on any resolution failure (no Python, theme not
    /// found, ...) — always a soft failure, never a build error.
    pub(crate) fn new<'a>(
        env: &BuildEnvironment,
        outdir: &Path,
        all_docs: impl IntoIterator<Item = &'a String>,
        path_style: PathStyle,
    ) -> Option<Self> {
        let theme_name = env.config.html_theme();
        let (template_dirs, theme_conf_options, theme_sidebars, theme_stylesheets) =
            crate::theme_static::resolve_theme_templates(
                &theme_name,
                &env.srcdir,
                &env.config.html_theme_path(),
                env.config.registered_themes(),
            )?;

        // Mirrors upstream `BuiltinTemplateLoader.init`'s
        // `loaderchain = pathchain + [p.parent for p in pathchain]`: a
        // theme that inherits another via a sibling-relative reference
        // (e.g. `alabaster`'s `page.html` does `{% extends
        // "basic/layout.html" %}`, naming its base by *directory name*
        // rather than just `layout.html`) can only resolve that reference
        // if each theme dir's *parent* is also in the search chain.
        let mut loader_chain = template_dirs.clone();
        for dir in &template_dirs {
            if let Some(parent) = dir.parent() {
                if !loader_chain.iter().any(|d| d == parent) {
                    loader_chain.push(parent.to_path_buf());
                }
            }
        }

        let jinja_env = Environment::with_loader_paths(loader_chain);

        let mut all_docs: HashSet<String> = all_docs.into_iter().cloned().collect();
        if env.config.html_domain_indices() && !crate::genindex::build_modindex(env).is_empty() {
            all_docs.insert("py-modindex".to_string());
        }
        let toc_entries = toctree::global_toctree_for_doc(env, 0);
        let root_doc = env.config.root_doc();
        let mut toc_groups = global_toc_groups(env, &root_doc, false).unwrap_or_else(|| {
            vec![TocGroup {
                caption: None,
                entries: toc_entries.clone(),
                max_depth: 0,
            }]
        });
        let mut toc_groups_with_hidden =
            global_toc_groups(env, &root_doc, true).unwrap_or_else(|| {
                vec![TocGroup {
                    caption: None,
                    entries: toc_entries.clone(),
                    max_depth: 0,
                }]
            });
        for group in &mut toc_groups {
            enrich_toc_entries_with_sections(env, &mut group.entries);
        }
        for group in &mut toc_groups_with_hidden {
            enrich_toc_entries_with_sections(env, &mut group.entries);
        }
        let mut relations = collect_environment_relations(env);
        if !relations.contains_key(&root_doc) {
            if let Some(first) = toc_entries.first() {
                relations.insert(
                    root_doc.clone(),
                    Relation {
                        next: Some(first.docname.clone()),
                        ..Relation::default()
                    },
                );
                if let Some(first_relation) = relations.get_mut(&first.docname) {
                    first_relation.prev = Some(root_doc);
                }
            }
        }

        let state = Arc::new(PageState {
            current_docname: Mutex::new(String::new()),
            all_docs,
            root_doc: env.config.root_doc(),
            use_index: env.config.html_use_index(),
            toc_entries: toc_entries.clone(),
            toc_groups,
            toc_groups_with_hidden,
            path_style,
            outdir: outdir.to_path_buf(),
            css_attributes: env
                .added_css_files
                .iter()
                .map(|asset| (asset.filename.clone(), asset.attributes.clone()))
                .collect(),
            js_attributes: env
                .added_js_files
                .iter()
                .filter_map(|asset| {
                    asset
                        .filename
                        .as_ref()
                        .map(|filename| (filename.clone(), asset.attributes.clone()))
                })
                .collect(),
            accesskeys: Mutex::new(HashSet::new()),
        });

        let mut jinja_env = jinja_env;
        jinja_env.add_global("pathto", Value::from_object(PathtoGlobal(state.clone())));
        jinja_env.add_global("hasdoc", Value::from_object(HasdocGlobal(state.clone())));
        jinja_env.add_global("toctree", Value::from_object(ToctreeGlobal(state.clone())));
        jinja_env.add_global("js_tag", Value::from_object(JsTagGlobal(state.clone())));
        jinja_env.add_global("css_tag", Value::from_object(CssTagGlobal(state.clone())));
        jinja_env.add_global(
            "accesskey",
            Value::from_object(AccesskeyGlobal(state.clone())),
        );

        let global_ctx = build_global_context(
            env,
            outdir,
            &theme_conf_options,
            &theme_stylesheets,
            &toc_entries,
            path_style,
        );
        let default_metatags = if theme_name == "jinja" {
            ""
        } else {
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n"
        }
        .into();

        Some(Self {
            env: jinja_env,
            state,
            global_ctx,
            relations,
            html_sidebars: env.config.html_sidebars(),
            default_sidebars: theme_sidebars,
            default_metatags,
        })
    }

    /// Render `docname` (already-rendered `title`/`body_html` from the
    /// H5/HTML5 write path) through the real theme's `page.html`, emitting
    /// `html-page-context` first if `env` has an event bus installed
    /// (H4a/H6c).
    pub fn render_page(
        &self,
        env: &BuildEnvironment,
        docname: &str,
        title: &str,
        body_html: &str,
        source_suffix: &str,
        doctree: Option<&docutilsrs::doctree::Doctree>,
    ) -> Result<String, String> {
        self.render_page_with_template(
            env,
            docname,
            title,
            body_html,
            source_suffix,
            doctree,
            "page.html",
            serde_json::Map::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_page_with_template(
        &self,
        env: &BuildEnvironment,
        docname: &str,
        title: &str,
        body_html: &str,
        source_suffix: &str,
        doctree: Option<&docutilsrs::doctree::Doctree>,
        template_name: &str,
        extra_context: serde_json::Map<String, serde_json::Value>,
    ) -> Result<String, String> {
        *self.state.current_docname.lock().unwrap() = docname.to_string();
        self.state.accesskeys.lock().unwrap().clear();

        let singlehtml = self.state.path_style == PathStyle::Single;
        let mut ctx = self.global_ctx.clone();
        ctx.insert("pagename".into(), docname.into());
        ctx.insert("current_page_name".into(), docname.into());
        ctx.insert("title".into(), title.into());
        if singlehtml {
            ctx.insert("docstitle".into(), serde_json::Value::Null);
        }
        ctx.insert("body".into(), body_html.into());
        ctx.insert("meta".into(), serde_json::Value::Null);
        ctx.insert(
            "pageurl".into(),
            canonical_page_url(
                &env.config.html_baseurl(),
                &state_target_uri(&self.state, docname),
            )
            .map(serde_json::Value::from)
            .unwrap_or(serde_json::Value::Null),
        );
        ctx.insert("metatags".into(), self.default_metatags.clone().into());
        ctx.insert("has_maths_elements".into(), false.into());

        let relation = self.relations.get(docname).cloned().unwrap_or_default();
        let titles = &env.titles;
        let base_uri = self.state.current_target_uri();
        let link_of = |d: &str| {
            let target = state_target_uri(&self.state, d);
            if singlehtml {
                target
            } else {
                relative_uri(&base_uri, &target)
            }
        };
        let title_of = |d: &str| titles.get(d).cloned().unwrap_or_else(|| d.to_string());
        ctx.insert(
            "next".to_string(),
            if singlehtml {
                serde_json::Value::Null
            } else {
                relation
                    .next
                    .as_deref()
                    .map(|d| serde_json::json!({"link": link_of(d), "title": title_of(d)}))
                    .unwrap_or(serde_json::Value::Null)
            },
        );
        ctx.insert(
            "prev".to_string(),
            if singlehtml {
                serde_json::Value::Null
            } else {
                relation
                    .prev
                    .as_deref()
                    .map(|d| serde_json::json!({"link": link_of(d), "title": title_of(d)}))
                    .unwrap_or(serde_json::Value::Null)
            },
        );
        let mut rellinks = if singlehtml {
            Vec::new()
        } else {
            self.global_ctx
                .get("rellinks")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        if !singlehtml {
            append_relation_rellinks(&mut rellinks, &relation, title_of);
        }
        ctx.insert("rellinks".into(), rellinks.into());
        let parents: Vec<serde_json::Value> = if singlehtml {
            Vec::new()
        } else if docname.starts_with("_modules/") {
            vec![serde_json::json!({
                "link": link_of("_modules/index"),
                "title": "Module code"
            })]
        } else {
            parent_chain(docname, &self.relations, &env.config.root_doc())
                .iter()
                .map(|d| serde_json::json!({"link": link_of(d), "title": title_of(d)}))
                .collect()
        };
        ctx.insert("parents".into(), parents.into());

        let mut toc_entries_for_doc = if singlehtml {
            self.state.toc_entries.clone()
        } else {
            local_toc_from_doctree(doctree, docname)
        };
        if !singlehtml {
            let theme_name = env.config.html_theme();
            let document_title = env.titles.get(docname).map(String::as_str);
            toc_entries_for_doc =
                local_toc_for_theme(&theme_name, docname, document_title, toc_entries_for_doc);
        }
        // Local TOC: section headings from this document only. The global
        // `toctree()` remains backed by the environment's document tree.
        let toc_html = if singlehtml {
            render_toc_html_with_options(
                &toc_entries_for_doc,
                &base_uri,
                self.state.path_style,
                0,
                false,
                false,
                true,
                docname,
            )
        } else {
            render_toc_html(&toc_entries_for_doc, &base_uri, self.state.path_style)
        };
        ctx.insert("toc".into(), toc_html.into());
        ctx.insert(
            "display_toc".into(),
            (!toc_entries_for_doc.is_empty()).into(),
        );

        // Sidebars are resolved per-page: `html_sidebars` patterns are
        // matched against this specific docname (mirrors
        // `StandaloneHTMLBuilder._get_sidebars`).
        ctx.insert(
            "sidebars".into(),
            resolve_sidebars(docname, &self.html_sidebars, &self.default_sidebars).into(),
        );

        let sourcename = if singlehtml
            || docname.starts_with("_modules/")
            || matches!(docname, "genindex" | "py-modindex")
        {
            String::new()
        } else if env.config.html_copy_source() {
            format!(
                "{docname}{source_suffix}{}",
                env.config.html_sourcelink_suffix()
            )
        } else {
            String::new()
        };
        ctx.insert("sourcename".into(), sourcename.into());
        ctx.insert(
            "content_root".into(),
            content_root(self.state.path_style, docname).into(),
        );
        ctx.extend(extra_context);
        for (key, value) in [
            ("logo_url", env.config.html_logo()),
            ("favicon_url", env.config.html_favicon()),
        ] {
            if let Some(path) = value {
                ctx.insert(
                    key.into(),
                    page_relative_asset_url(self.state.path_style, docname, &path).into(),
                );
            }
        }

        // `html-page-context` (H4a): let any connected listener mutate the
        // page before render. Best-effort in the sense that it's a no-op if
        // no app owns this env; a *connected* listener that raises now does
        // propagate as a render error (closing the former "listener errors
        // are swallowed" deviation — see `crate::app_events`'s module docs).
        if let Some(events) = env.events_handle() {
            let context = Rc::new(RefCell::new(
                ctx.iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect::<BTreeMap<_, _>>(),
            ));
            events
                .borrow_mut()
                .emit(
                    "html-page-context",
                    &[EventArg::HtmlPageContext {
                        pagename: docname.to_string(),
                        templatename: template_name.to_string(),
                        context: context.clone(),
                        doctree: doctree.cloned(),
                    }],
                )
                .map_err(|e| e.0)?;
            for (key, value) in context.borrow().iter() {
                ctx.insert(key.clone(), value.clone());
            }
        }

        self.env
            .get_template(template_name)
            .map_err(|e| e.to_string())?
            .render(to_minijinja_context(ctx))
            .map_err(|e| e.to_string())
    }

    /// Render Sphinx's general index using the active theme's own template.
    pub(crate) fn render_genindex_page(
        &self,
        env: &BuildEnvironment,
        buckets: &[(String, Vec<crate::genindex::GenIndexTerm>)],
    ) -> Result<String, String> {
        let base_uri = state_target_uri(&self.state, "genindex");
        let link_for = |docname: &str, anchor: &str| {
            let target = state_target_uri(&self.state, docname);
            let uri = relative_uri(&base_uri, &target);
            if anchor.is_empty() {
                uri
            } else {
                format!("{uri}#{anchor}")
            }
        };
        let entries = buckets
            .iter()
            .map(|(letter, terms)| {
                let terms = terms
                    .iter()
                    .map(|term| {
                        let links = term
                            .links
                            .iter()
                            .map(|(docname, anchor)| {
                                serde_json::json!([false, link_for(docname, anchor)])
                            })
                            .collect::<Vec<_>>();
                        let mut subitems = term
                            .subterms
                            .iter()
                            .map(|(name, links)| {
                                serde_json::json!([
                                    name,
                                    links
                                        .iter()
                                        .map(|(docname, anchor)| {
                                            serde_json::json!([false, link_for(docname, anchor)])
                                        })
                                        .collect::<Vec<_>>()
                                ])
                            })
                            .collect::<Vec<_>>();
                        if let Some((target, is_seealso)) = &term.see {
                            let relation = if *is_seealso { "see also" } else { "see" };
                            subitems.push(serde_json::json!([format!("{relation} {target}"), []]));
                        }
                        serde_json::json!([term.name, [links, subitems, serde_json::Value::Null]])
                    })
                    .collect::<Vec<_>>();
                serde_json::json!([letter, terms])
            })
            .collect::<Vec<_>>();
        let counts = buckets
            .iter()
            .map(|(_, terms)| {
                terms
                    .iter()
                    .map(|term| 1 + term.subterms.len() + usize::from(term.see.is_some()))
                    .sum::<usize>()
            })
            .collect::<Vec<_>>();
        let mut extra_context = serde_json::Map::new();
        extra_context.insert("genindexentries".into(), serde_json::Value::Array(entries));
        extra_context.insert("genindexcounts".into(), serde_json::json!(counts));
        extra_context.insert("split_index".into(), false.into());
        extra_context.insert("metatags".into(), String::new().into());
        self.render_page_with_template(
            env,
            "genindex",
            "Index",
            "",
            "",
            None,
            "genindex.html",
            extra_context,
        )
    }

    /// Render the real theme's synthetic search page with page-relative
    /// asset links and the theme's configured sidebar templates.
    pub(crate) fn render_search_page(&self, env: &BuildEnvironment) -> Result<String, String> {
        *self.state.current_docname.lock().unwrap() = "search".to_string();
        self.state.accesskeys.lock().unwrap().clear();
        let mut ctx = self.global_ctx.clone();
        ctx.insert("pagename".into(), "search".into());
        ctx.insert("current_page_name".into(), "search".into());
        ctx.insert("title".into(), "Search".into());
        ctx.insert("body".into(), "".into());
        ctx.insert("meta".into(), serde_json::Value::Null);
        ctx.insert(
            "pageurl".into(),
            canonical_page_url(
                &env.config.html_baseurl(),
                &state_target_uri(&self.state, "search"),
            )
            .map(serde_json::Value::from)
            .unwrap_or(serde_json::Value::Null),
        );
        ctx.insert("metatags".into(), String::new().into());
        ctx.insert("has_maths_elements".into(), false.into());
        ctx.insert("next".into(), serde_json::Value::Null);
        ctx.insert("prev".into(), serde_json::Value::Null);
        ctx.insert("parents".into(), Vec::<serde_json::Value>::new().into());
        ctx.insert("toc".into(), "".into());
        ctx.insert("display_toc".into(), false.into());
        ctx.insert(
            "sidebars".into(),
            resolve_sidebars("search", &self.html_sidebars, &self.default_sidebars).into(),
        );
        ctx.insert("sourcename".into(), "".into());
        ctx.insert(
            "content_root".into(),
            content_root(self.state.path_style, "search").into(),
        );

        if let Some(events) = env.events_handle() {
            let context = Rc::new(RefCell::new(
                ctx.iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect::<BTreeMap<_, _>>(),
            ));
            events
                .borrow_mut()
                .emit(
                    "html-page-context",
                    &[EventArg::HtmlPageContext {
                        pagename: "search".to_string(),
                        templatename: "search.html".to_string(),
                        context: context.clone(),
                        doctree: None,
                    }],
                )
                .map_err(|e| e.0)?;
            for (key, value) in context.borrow().iter() {
                ctx.insert(key.clone(), value.clone());
            }
        }

        self.env
            .get_template("search.html")
            .map_err(|e| e.to_string())?
            .render(to_minijinja_context(ctx))
            .map_err(|e| e.to_string())
    }
}

fn canonical_page_url(baseurl: &str, target_uri: &str) -> Option<String> {
    if baseurl.is_empty() {
        return None;
    }
    Some(format!(
        "{}/{}",
        baseurl.trim_end_matches('/'),
        target_uri.trim_start_matches('/')
    ))
}

/// Convert a `serde_json`-built context into a
/// `HashMap<String, minijinja::Value>`, marking already-rendered-HTML
/// fields (`body`, `toc`) as native minijinja "safe strings"
/// ([`Value::from_safe_string`]) so the auto-escaper doesn't re-escape
/// them, and marking the `link` sub-field of `next`/`prev`/`parents` (each
/// a `pathto()`-style href — see [`relation_link_value`]) safe the same
/// way, since real templates render these with `{{ prev.link|e }}` /
/// `{{ next.link|e }}` (e.g. `haiku/layout.html`) and a raw path/URL is
/// never meant to have its `/` characters HTML-entity-encoded. Plain
/// values go through `Value::from_serialize`; since `minijinja::Value`
/// special-cases serializing *itself*, each field's safety marker
/// round-trips correctly through this per-field `HashMap<String, Value>`
/// context — passing the whole context as a single `serde_json::Value`
/// instead would have no way to mark any individual field safe at all.
fn to_minijinja_context(ctx: serde_json::Map<String, serde_json::Value>) -> HashMap<String, Value> {
    let mut out = HashMap::with_capacity(ctx.len());
    for (key, value) in ctx {
        let converted = match key.as_str() {
            "body" | "content_root" | "metatags" | "toc" => {
                Value::from_safe_string(value.as_str().unwrap_or_default().to_string())
            }
            "sphinx_version" => Value::from_safe_string(
                Markup::escape(value.as_str().unwrap_or_default()).into_string(),
            ),
            "genindexentries" => genindex_entries_value(&value),
            "next" | "prev" => relation_link_value(&value),
            "parents" => Value::from_serialize(
                value
                    .as_array()
                    .map(|items| items.iter().map(relation_link_value).collect::<Vec<_>>())
                    .unwrap_or_default(),
            ),
            "project_links" => value
                .as_array()
                .map(|items| Value::from_iter(items.iter().map(project_link_value)))
                .unwrap_or_else(|| Value::from_iter(std::iter::empty::<Value>())),
            "css_files" | "script_files" => value
                .as_array()
                .map(|items| Value::from_iter(items.iter().map(asset_value)))
                .unwrap_or_else(|| Value::from_iter(std::iter::empty::<Value>())),
            _ => Value::from_serialize(&value),
        };
        out.insert(key, converted);
    }
    out
}

fn genindex_entries_value(value: &serde_json::Value) -> Value {
    let empty = serde_json::Value::Null;
    let Some(buckets) = value.as_array() else {
        return Value::from_iter(std::iter::empty::<Value>());
    };
    Value::from_iter(buckets.iter().map(|bucket| {
        let bucket = bucket.as_array();
        let key = bucket
            .and_then(|values| values.first())
            .map(Value::from_serialize)
            .unwrap_or_default();
        let entries = bucket
            .and_then(|values| values.get(1))
            .and_then(serde_json::Value::as_array)
            .map(|entries| {
                Value::from_iter(entries.iter().map(|entry| {
                    let entry = entry.as_array();
                    let name = entry
                        .and_then(|values| values.first())
                        .map(Value::from_serialize)
                        .unwrap_or_default();
                    let details = entry
                        .and_then(|values| values.get(1))
                        .and_then(serde_json::Value::as_array);
                    let links = details
                        .and_then(|values| values.first())
                        .map(genindex_links_value)
                        .unwrap_or_else(|| Value::from_iter(std::iter::empty::<Value>()));
                    let subitems = details
                        .and_then(|values| values.get(1))
                        .and_then(serde_json::Value::as_array)
                        .map(|subitems| {
                            Value::from_iter(subitems.iter().map(|subitem| {
                                let subitem = subitem.as_array();
                                let name = subitem
                                    .and_then(|values| values.first())
                                    .map(Value::from_serialize)
                                    .unwrap_or_default();
                                let links = subitem
                                    .and_then(|values| values.get(1))
                                    .map(genindex_links_value)
                                    .unwrap_or_else(|| {
                                        Value::from_iter(std::iter::empty::<Value>())
                                    });
                                Value::from_iter([name, links])
                            }))
                        })
                        .unwrap_or_else(|| Value::from_iter(std::iter::empty::<Value>()));
                    let category = details.and_then(|values| values.get(2)).unwrap_or(&empty);
                    Value::from_iter([
                        name,
                        Value::from_iter([links, subitems, Value::from_serialize(category)]),
                    ])
                }))
            })
            .unwrap_or_else(|| Value::from_iter(std::iter::empty::<Value>()));
        Value::from_iter([key, entries])
    }))
}

fn genindex_links_value(value: &serde_json::Value) -> Value {
    let Some(links) = value.as_array() else {
        return Value::from_iter(std::iter::empty::<Value>());
    };
    Value::from_iter(links.iter().map(|link| {
        let link = link.as_array();
        let is_main = link
            .and_then(|values| values.first())
            .map(Value::from_serialize)
            .unwrap_or_default();
        let uri = link
            .and_then(|values| values.get(1))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        Value::from_iter([is_main, Value::from_safe_string(uri.to_string())])
    }))
}

fn asset_value(value: &serde_json::Value) -> Value {
    let filename = value.as_str().unwrap_or_default();
    Value::from_iter([("filename", Value::from_safe_string(filename.to_string()))])
}

/// Convert one `{"link": ..., "title": ...}` relation object (built by
/// [`ThemeRenderer::render_page`]'s `link_of`/`title_of` closures) into a
/// minijinja `Value`, marking `link` as already-safe markup — mirrors
/// [`PathtoGlobal::call`]'s same reasoning, since these hrefs are computed
/// with the exact same `relative_uri`/`get_target_uri` pair. `title` stays
/// a plain (auto-escaped) string. `serde_json::Value::Null` (no
/// next/prev/parent) maps to minijinja's undefined-like `()`.
fn relation_link_value(value: &serde_json::Value) -> Value {
    let Some(obj) = value.as_object() else {
        return Value::from_serialize(value);
    };
    let mut out: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    for (k, v) in obj {
        let converted = if k == "link" {
            Value::from_safe_string(v.as_str().unwrap_or_default().to_string())
        } else {
            Value::from_serialize(v)
        };
        out.insert(k.clone(), converted);
    }
    Value::from_iter(out)
}

fn project_link_value(value: &serde_json::Value) -> Value {
    let Some(obj) = value.as_object() else {
        return Value::from_serialize(value);
    };
    let mut out = std::collections::BTreeMap::new();
    for (key, value) in obj {
        let converted = if key == "url" {
            Value::from_safe_string(value.as_str().unwrap_or_default().to_string())
        } else {
            Value::from_serialize(value)
        };
        out.insert(key.clone(), converted);
    }
    Value::from_iter(out)
}

/// Build the context shared by every page of this build: theme options,
/// `html_context`, project/version metadata, static asset lists, and the
/// global rellinks list (genindex).
fn build_global_context(
    env: &BuildEnvironment,
    outdir: &Path,
    theme_conf_options: &std::collections::BTreeMap<String, String>,
    theme_stylesheets: &[String],
    toc_entries: &[TocEntry],
    path_style: PathStyle,
) -> serde_json::Map<String, serde_json::Value> {
    let config = &env.config;
    let mut ctx = serde_json::Map::new();

    ctx.insert("embedded".into(), false.into());
    ctx.insert("project".into(), config.project().into());
    ctx.insert("release".into(), config.release().into());
    ctx.insert("version".into(), config.version().into());
    ctx.insert(
        "copyright".into(),
        config
            .get("project_copyright")
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default()
            .into(),
    );
    ctx.insert("master_doc".into(), config.root_doc().into());
    ctx.insert("root_doc".into(), config.root_doc().into());
    ctx.insert(
        "use_opensearch".into(),
        (!config.html_use_opensearch().is_empty()).into(),
    );
    ctx.insert("docstitle".into(), config.html_title().into());
    ctx.insert("shorttitle".into(), config.html_short_title().into());
    ctx.insert("show_copyright".into(), config.html_show_copyright().into());
    ctx.insert(
        "show_search_summary".into(),
        config.html_show_search_summary().into(),
    );
    ctx.insert("show_sphinx".into(), config.html_show_sphinx().into());
    ctx.insert("has_source".into(), config.html_copy_source().into());
    ctx.insert("show_source".into(), config.html_show_sourcelink().into());
    ctx.insert(
        "sourcelink_suffix".into(),
        config.html_sourcelink_suffix().into(),
    );
    // Real `DirectoryHTMLBuilder` never overrides `link_suffix` (only
    // `get_target_uri`/`get_output_path`) — it stays `self.out_suffix`
    // (`.html`) for html, dirhtml, and singlehtml alike (verified against a
    // real `sphinx-build -b dirhtml` run; `sphinx/builders/html/__init__.py`
    // sets `link_suffix = self.out_suffix` in `init_templates`, and
    // `sphinx/builders/dirhtml.py`'s `DirectoryHTMLBuilder` doesn't touch it).
    let builder = path_style.builder_name();
    ctx.insert("file_suffix".into(), path_style.file_suffix().into());
    ctx.insert("link_suffix".into(), path_style.link_suffix().into());
    ctx.insert("language".into(), config.language().into());
    ctx.insert(
        "sphinx_version".into(),
        crate::application::display_sphinx_version().into(),
    );
    ctx.insert("builder".into(), builder.into());
    ctx.insert("html5_doctype".into(), true.into());
    ctx.insert("html_tag".into(), serde_json::Value::Null);
    ctx.insert("pageurl".into(), serde_json::Value::Null);
    // Flat HTML pages resolve assets from the output root, matching Sphinx's
    // `data-content_root="./"` value. DirectoryHTML overrides this per-page
    // once the renderer receives the builder path style.
    ctx.insert("content_root".into(), "./".into());
    ctx.insert("encoding".into(), "utf-8".into());

    let last_updated = config.html_last_updated_fmt();
    ctx.insert(
        "last_updated".into(),
        last_updated
            .map(serde_json::Value::from)
            .unwrap_or(serde_json::Value::Null),
    );

    // Logo / favicon (basename when a local file, verbatim when a URL).
    let logo = config
        .html_logo()
        .map(|p| basename_or_url(&p))
        .unwrap_or_default();
    let favicon = config
        .html_favicon()
        .map(|p| basename_or_url(&p))
        .unwrap_or_default();
    ctx.insert("logo_url".into(), logo.into());
    ctx.insert(
        "logo_alt".into(),
        format!("Logo of {}", config.project()).into(),
    );
    ctx.insert("favicon_url".into(), favicon.into());

    // rellinks: advertise generated index pages just as the standard domain
    // does, including the Python module index when it has entries.
    let mut rellinks: Vec<serde_json::Value> = Vec::new();
    if config.html_use_index() {
        rellinks.push(serde_json::json!([
            "genindex",
            "General Index",
            "I",
            "index"
        ]));
    }
    if config.html_domain_indices() && !crate::genindex::build_modindex(env).is_empty() {
        rellinks.push(serde_json::json!([
            "py-modindex",
            "Python Module Index",
            "",
            "modules"
        ]));
    }
    ctx.insert("rellinks".into(), rellinks.into());

    // Static assets actually present in outdir/_static (see module doc),
    // plus any files a Python extension registered via
    // `app.add_css_file`/`app.add_js_file` (H4c) that aren't already in
    // that discovered list (e.g. a name the extension expects
    // `html_static_path`/the active theme to have already copied in).
    let (mut css_files, mut script_files) = discover_static_assets(outdir, theme_stylesheets);
    for css in &env.added_css_files {
        if !css_files.contains(&css.filename) {
            css_files.push(css.filename.clone());
        }
    }
    for css in config.html_css_files() {
        if !css_files.contains(&css) {
            css_files.push(css);
        }
    }
    for js in &env.added_js_files {
        if let Some(name) = &js.filename {
            if !script_files.contains(name) {
                script_files.push(name.clone());
            }
        }
    }
    ctx.insert("css_files".into(), css_files.into());
    ctx.insert("script_files".into(), script_files.into());
    ctx.insert("theme_nosidebar".into(), false.into());

    // `sidebars` itself is per-page (see `resolve_sidebars`, called from
    // `render_page`) since `html_sidebars` patterns are matched against
    // each docname individually — not inserted here.

    // Theme options: theme.conf/theme.toml defaults first, html_theme_options
    // wins (matches `theme.get_options(self.theme_options)`).
    for (k, v) in theme_conf_options {
        ctx.insert(k.clone(), v.clone().into());
    }
    for (k, v) in config.html_theme_options() {
        ctx.insert(format!("theme_{k}"), config_val_to_json(&v));
    }

    // `html_context` merges last (highest precedence), matching
    // `self.globalcontext |= self.config.html_context`.
    for (k, v) in config.html_context() {
        ctx.insert(k, config_val_to_json(&v));
    }

    let _ = toc_entries; // reserved for a future numfig-aware rellinks pass
    ctx
}

fn basename_or_url(path: &str) -> String {
    if is_url(path) || path.starts_with("_static/") {
        path.to_string()
    } else {
        Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path)
            .to_string()
    }
}

/// Scan `outdir/_static` for top-level `*.css`/`*.js` files (sorted for
/// determinism). See the module accepted-deviation note.
fn discover_static_assets(
    outdir: &Path,
    theme_stylesheets: &[String],
) -> (Vec<String>, Vec<String>) {
    let static_dir = outdir.join("_static");
    let mut available_css = HashSet::new();
    let mut js = Vec::new();
    let Ok(entries) = std::fs::read_dir(&static_dir) else {
        return (Vec::new(), js);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.ends_with(".css") {
            available_css.insert(name.to_string());
        } else if name.ends_with(".js") {
            js.push(format!("_static/{name}"));
        }
    }
    let mut css = Vec::new();
    if available_css.contains("pygments.css") {
        css.push("_static/pygments.css".to_string());
    }
    for stylesheet in theme_stylesheets {
        if available_css.contains(stylesheet) {
            let asset = format!("_static/{stylesheet}");
            if !css.contains(&asset) {
                css.push(asset);
            }
        }
    }
    let js_order = [
        "documentation_options.js",
        "doctools.js",
        "sphinx_highlight.js",
    ];
    js.retain(|name| js_order.iter().any(|expected| name.ends_with(expected)));
    js.sort_by_key(|name| {
        js_order
            .iter()
            .position(|expected| name.ends_with(expected))
            .unwrap_or(js_order.len())
    });
    (css, js)
}

fn config_val_to_json(v: &crate::config::ConfigVal) -> serde_json::Value {
    use crate::config::ConfigVal;
    match v {
        ConfigVal::Null => serde_json::Value::Null,
        ConfigVal::Bool(b) => (*b).into(),
        ConfigVal::Int(i) => (*i).into(),
        ConfigVal::Float(f) => (*f).into(),
        ConfigVal::Str(s) => s.clone().into(),
        ConfigVal::List(items) => items
            .iter()
            .map(config_val_to_json)
            .collect::<Vec<_>>()
            .into(),
        ConfigVal::Map(pairs) => pairs
            .iter()
            .map(|(k, v)| (k.clone(), config_val_to_json(v)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use docutilsrs::parse_rst_with_source;

    #[test]
    fn collect_environment_relations_deduplicates_toctree_documents() {
        let src = tempfile::TempDir::new().unwrap();
        let doctrees = tempfile::TempDir::new().unwrap();
        let config = crate::config::SphinxConfig::new_defaults();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let mut env =
            crate::environment::BuildEnvironment::new(config, project, src.path(), doctrees.path());
        env.note_toctree("index", vec!["a".into(), "b".into()]);
        env.note_toctree("a", vec!["b".into()]);
        env.note_toctree("b", vec!["c".into()]);
        env.note_hidden_toctree("c", vec!["hidden".into()]);

        let relations = collect_environment_relations(&env);
        assert_eq!(relations["a"].next.as_deref(), Some("b"));
        assert_eq!(relations["b"].next.as_deref(), Some("c"));
        assert_eq!(relations["c"].prev.as_deref(), Some("b"));
        assert_eq!(relations["c"].next.as_deref(), Some("hidden"));
    }

    #[test]
    fn canonical_page_url_joins_base_url_and_target() {
        assert_eq!(canonical_page_url("", "index.html"), None);
        assert_eq!(
            canonical_page_url("https://docs.example.test/guide/", "index.html"),
            Some("https://docs.example.test/guide/index.html".into())
        );
        assert_eq!(
            canonical_page_url("/guide", "/reference.html"),
            Some("/guide/reference.html".into())
        );
    }

    #[test]
    fn render_attributes_rejects_markup_and_event_attribute_names() {
        let attributes = HashMap::from([
            ("data-label".to_string(), "safe\"value".to_string()),
            ("onerror".to_string(), "alert(1)".to_string()),
            ("bad name".to_string(), "ignored".to_string()),
        ]);
        let rendered = render_attributes(&attributes);
        assert_eq!(rendered, "data-label=\"safe&quot;value\"");
    }

    #[test]
    fn render_toc_html_nested() {
        let entries = vec![TocEntry {
            docname: "guide/intro".into(),
            title: "Intro".into(),
            children: vec![TocEntry {
                docname: "guide/sub".into(),
                title: "Sub".into(),
                children: vec![],
            }],
        }];
        let html = render_toc_html(&entries, "index.html", PathStyle::Flat);
        assert!(html.contains("guide/intro.html"), "got: {html}");
        assert!(
            html.contains("<a class=\"reference internal\" href=\"guide/intro.html\">"),
            "toctree links should be internal references, got: {html}"
        );
        assert!(html.contains("Intro"), "got: {html}");
        assert!(html.contains("guide/sub.html"), "got: {html}");
    }

    #[test]
    fn render_toc_html_marks_current_page_and_its_branch() {
        let entries = vec![
            TocEntry {
                docname: "guide".into(),
                title: "Guide".into(),
                children: vec![TocEntry {
                    docname: "guide/current".into(),
                    title: "Current page".into(),
                    children: vec![],
                }],
            },
            TocEntry {
                docname: "reference".into(),
                title: "Reference".into(),
                children: vec![],
            },
        ];

        let html = render_toc_html_with_options(
            &entries,
            "index.html",
            PathStyle::Flat,
            0,
            false,
            false,
            true,
            "guide/current",
        );

        assert!(html.starts_with("<ul class=\"current\">"), "got: {html}");
        assert!(
            html.contains("<li class=\"toctree-l1 current\"><a class=\"reference internal\" href=\"guide.html\">Guide</a>"),
            "current page should mark its parent branch, got: {html}"
        );
        assert!(
            html.contains("<li class=\"toctree-l2 current\"><a class=\"current reference internal\" href=\"guide/current.html\">Current page</a>"),
            "current page should mark its list item and link, got: {html}"
        );
        assert!(
            html.contains("<li class=\"toctree-l1\"><a class=\"reference internal\" href=\"reference.html\">Reference</a>"),
            "unrelated entries should not be marked current, got: {html}"
        );
    }

    #[test]
    fn render_toc_html_relativizes_links_from_a_nested_page() {
        // The bug this guards against: links rendered for a page nested in
        // a subdirectory (e.g. `tutorial/foo.html`) must climb back out
        // (`../usage/bar.html`), not reuse the root-relative
        // `get_target_uri` result (`usage/bar.html`) verbatim — the latter
        // 404s because it resolves relative to `tutorial/` instead of the
        // site root.
        let entries = vec![
            TocEntry {
                docname: "tutorial/index".into(),
                title: "Tutorial".into(),
                children: vec![],
            },
            TocEntry {
                docname: "usage/installation".into(),
                title: "Installing".into(),
                children: vec![],
            },
        ];
        let html = render_toc_html(&entries, "tutorial/foo.html", PathStyle::Flat);
        assert!(
            html.contains("href=\"index.html\""),
            "same-directory link should have no ../ prefix, got: {html}"
        );
        assert!(
            html.contains("href=\"../usage/installation.html\""),
            "cross-directory link should climb back out, got: {html}"
        );
    }

    #[test]
    fn render_toc_html_uses_fragment_link_for_current_document() {
        let entries = vec![TocEntry {
            docname: "usage/extensions/autodoc".into(),
            title: "Current page".into(),
            children: Vec::new(),
        }];

        let html = render_toc_html(&entries, "usage/extensions/autodoc.html", PathStyle::Flat);

        assert!(html.contains("href=\"#\">Current page</a>"), "got: {html}");
    }

    #[test]
    fn render_toc_html_dir_style_uses_directory_targets() {
        let entries = vec![TocEntry {
            docname: "guide/intro".into(),
            title: "Intro".into(),
            children: vec![],
        }];
        let html = render_toc_html(&entries, "guide/", PathStyle::Dir);

        assert!(html.contains("href=\"intro/\""), "got: {html}");
        assert!(!html.contains(".html"), "got: {html}");
    }

    #[test]
    fn render_toc_html_honors_depth_and_collapse_options() {
        let entries = vec![
            TocEntry {
                docname: "guide".into(),
                title: "Guide".into(),
                children: vec![TocEntry {
                    docname: "guide/intro".into(),
                    title: "Introduction".into(),
                    children: vec![TocEntry {
                        docname: "guide/details".into(),
                        title: "Details".into(),
                        children: vec![],
                    }],
                }],
            },
            TocEntry {
                docname: "reference".into(),
                title: "Reference".into(),
                children: vec![TocEntry {
                    docname: "reference/api".into(),
                    title: "API".into(),
                    children: vec![],
                }],
            },
        ];

        let bounded = render_toc_html_with_options(
            &entries,
            "index.html",
            PathStyle::Flat,
            2,
            false,
            false,
            false,
            "",
        );
        assert!(bounded.contains("Introduction"));
        assert!(!bounded.contains("Details"));

        let collapsed = render_toc_html_with_options(
            &entries,
            "index.html",
            PathStyle::Flat,
            0,
            true,
            false,
            false,
            "guide/intro",
        );
        assert!(collapsed.contains("Introduction"));
        assert!(collapsed.contains("Details"));
        assert!(!collapsed.contains("API"));
    }

    #[test]
    fn render_toc_groups_preserves_nested_document_entries() {
        let groups = vec![TocGroup {
            caption: Some("Contents".into()),
            entries: vec![TocEntry {
                docname: "guide".into(),
                title: "Guide".into(),
                children: vec![
                    TocEntry {
                        docname: "guide/intro".into(),
                        title: "Introduction".into(),
                        children: vec![TocEntry {
                            docname: "guide/intro#details".into(),
                            title: "Details".into(),
                            children: vec![],
                        }],
                    },
                    TocEntry {
                        docname: "guide#overview".into(),
                        title: "Overview".into(),
                        children: vec![],
                    },
                ],
            }],
            max_depth: 0,
        }];
        let html = render_toc_groups(
            &groups,
            &[],
            "index.html",
            PathStyle::Flat,
            None,
            false,
            true,
            "",
        );
        assert!(html.contains("caption-text\">Contents</span>"));
        assert!(html.contains("toctree-l1"));
        assert!(html.contains("toctree-l2"));
        assert!(html.contains("guide/intro.html"));
        assert!(!html.contains("#details"));
        assert!(!html.contains("Overview"));
    }

    #[test]
    fn local_toc_ignores_document_level_toctree() {
        let doctree = parse_rst_with_source(
            ".. toctree::\n\n   guide/intro\n   guide/reference\n",
            "index",
        );

        assert!(local_toc_from_doctree(Some(&doctree), "index").is_empty());
        assert!(local_toc_from_doctree(None, "index").is_empty());
    }

    #[test]
    fn local_toc_uses_module_target_for_nested_module_section() {
        let env = make_test_env(
            "/tmp/theme-render-module-toc-src",
            "/tmp/theme-render-module-toc-doctrees",
        );
        let tree = env
            .parse_source(
                "sandbox",
                "Sandbox\n=======\n\nAPI\n---\n\n.. module:: jinja2.sandbox\n\n.. py:class:: SandboxedEnvironment\n\nSeccomp Filtering API\n~~~~~~~~~~~~~~~~~~~~~\n\n.. module:: jinja2.seccomp\n\n.. py:function:: apply_seccomp_filter()\n",
            )
            .unwrap();
        let entries = local_toc_from_doctree(Some(&tree), "sandbox");

        fn find_entry<'a>(entries: &'a [TocEntry], title: &str) -> Option<&'a TocEntry> {
            entries.iter().find_map(|entry| {
                if entry.title == title {
                    Some(entry)
                } else {
                    find_entry(&entry.children, title)
                }
            })
        }

        let api = find_entry(&entries, "API").expect("API section is in local TOC");
        assert_eq!(api.docname, "sandbox#module-jinja2.sandbox");
        let seccomp =
            find_entry(&entries, "Seccomp Filtering API").expect("Seccomp section is in local TOC");
        assert_eq!(seccomp.docname, "sandbox#module-jinja2.seccomp");
    }

    #[test]
    fn local_toc_uses_heading_anchor_when_module_target_is_inside_python_object() {
            let doctree = docutilsrs::parse_rst_with_options(
                "Application API\n===============\n\nExceptions\n----------\n\n.. module:: sphinx.errors\n\n.. py:class:: sphinx.errors.SphinxError\n",
                "extdev/appapi",
                docutilsrs::TitlePromotion::Preserve,
            );
            let entries = local_toc_from_doctree(Some(&doctree), "extdev/appapi");

            assert_eq!(
                entries[0].children[0].docname,
                "extdev/appapi#exceptions",
                "{entries:?}"
            );
    }

    #[test]
    fn local_toc_uses_module_target_for_module_section() {
        let env = make_test_env(
            "/tmp/theme-render-module-toc-src",
            "/tmp/theme-render-module-toc-doctrees",
        );
        let tree = env
            .parse_source(
                "sandbox",
                "Sandbox\n=======\n\nSeccomp Filtering API\n---------------------\n\n.. module:: jinja2.seccomp\n",
            )
            .unwrap();
        let entries = local_toc_from_doctree(Some(&tree), "sandbox");

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Sandbox");
        assert_eq!(entries[0].children.len(), 1);
        assert_eq!(entries[0].children[0].title, "Seccomp Filtering API");
        assert_eq!(
            entries[0].children[0].docname,
            "sandbox#module-jinja2.seccomp"
        );
    }

    #[test]
    fn local_toc_contains_ordered_nested_sections() {
        let doctree = parse_rst_with_source(
            "Guide\n=====\n\nFirst\n-----\n\nNested\n~~~~~~\n\nSecond\n------\n",
            "guide",
        );

        let entries = local_toc_from_doctree(Some(&doctree), "guide");
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.title.as_str())
                .collect::<Vec<_>>(),
            vec!["First", "Second"]
        );
        assert_eq!(entries[0].children[0].title, "Nested");

        let html = render_toc_html(&entries, "guide.html", PathStyle::Flat);
        assert!(html.contains("href=\"#first\""), "got: {html}");
        assert!(html.contains("href=\"#nested\""), "got: {html}");
        assert!(html.contains("href=\"#second\""), "got: {html}");
        assert!(html.find("First").unwrap() < html.find("Second").unwrap());
        assert!(html.find("Nested").unwrap() > html.find("First").unwrap());
    }

    #[test]
    fn local_toc_qualifies_cpp_members_with_parent_names() {
        let doctree = docutilsrs::parse_rst_with_options(
            ".. cpp:concept:: template<typename It> std::Iterator\n\n   .. cpp:var:: It r\n",
            "index",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "index");

        assert_eq!(entries[0].children[0].title, "Iterator::r");
    }

    #[test]
    fn rst_directive_same_name_signatures_render_without_duplicate_toc_entries() {
        let source = "\
.. rst:directive:: .. cpp:type:: typedef declaration
                   .. cpp:type:: name
                   .. cpp:type:: type alias declaration

   Describes C++ types.
";
        let doctree = docutilsrs::parse_rst_with_options(
            source,
            "usage/domains/cpp",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "usage/domains/cpp");
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].title, ".. cpp:type::");

        let html = docutilsrs::html5_writer::html5(
            &doctree,
            &docutilsrs::cli::Html5Options::default(),
            &docutilsrs::cli::CommonOptions::default(),
        );
        for signature in [
            ".. cpp:type:: typedef declaration",
            ".. cpp:type:: name",
            ".. cpp:type:: type alias declaration",
        ] {
            assert!(html.contains(signature), "{html}");
        }
        assert_eq!(
            html.matches("id=\"directive-cpp-type\"").count(),
            1,
            "{html}"
        );
    }

    #[test]
    fn local_toc_uses_short_titles_for_c_function_declarations() {
        let doctree = docutilsrs::parse_rst_with_options(
            ".. c:function:: PyObject *PyType_GenericAlloc(PyTypeObject *type, Py_ssize_t nitems)\n",
            "usage/domains/c",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "usage/domains/c");

        assert_eq!(entries[0].title, "PyType_GenericAlloc()");
    }

    #[test]
    fn local_toc_ignores_cpp_namespace_control_directives() {
        let doctree = docutilsrs::parse_rst_with_options(
            ".. cpp:namespace-push:: overload_example\n\n.. cpp:namespace-pop::\n",
            "index",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "index");

        assert!(entries.is_empty(), "{entries:?}");
    }

    #[test]
    fn local_toc_includes_confval_object_descriptions() {
        let doctree = docutilsrs::parse_rst_with_options(
            "Configuration\n=============\n\nProject information\n-------------------\n\n.. confval:: project\n\n   Project name.\n\n.. confval:: copyright\n             project_copyright\n   Copyright statement.\n",
            "usage/configuration",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "usage/configuration");
        let confval = &entries[0].children[0].children[0];
        assert_eq!(confval.title, "project");
        assert_eq!(confval.docname, "usage/configuration#confval-project");
        let aliases = &entries[0].children[0].children[1..];
        assert_eq!(
            aliases
                .iter()
                .map(|entry| entry.title.as_str())
                .collect::<Vec<_>>(),
            vec!["copyright", "project_copyright"]
        );
        assert_eq!(
            aliases[1].docname,
            "usage/configuration#confval-project_copyright"
        );
        let html = render_toc_html(&entries, "usage/configuration.html", PathStyle::Flat);
        assert!(
            html.contains("href=\"#confval-project\">project</a>"),
            "got: {html}"
        );
        assert!(
            html.contains("href=\"#confval-project_copyright\">project_copyright</a>"),
            "got: {html}"
        );
    }

    #[test]
    fn local_toc_includes_class_and_attribute_descriptions() {
        let doctree = docutilsrs::parse_rst_with_options(
            "Builders\n========\n\n.. module:: sphinx.builders\n\n.. py:class:: sphinx.builders.ExampleBuilder\n\n   .. py:attribute:: sphinx.builders.ExampleBuilder.name = None\n\n.. option:: --example\n\n.. rst:directive:: foo\n\n.. rst:directive:: .. rst:directive:: name\n\n.. rst:directive:: .. rst:directive:option:: name\n",
            "usage/builders",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "usage/builders");

        assert_eq!(entries[0].title, "Builders");
        assert_eq!(entries[0].children[0].title, "ExampleBuilder");
        assert_eq!(
            entries[0].children[0].docname,
            "usage/builders#sphinx.builders.ExampleBuilder"
        );
        assert_eq!(
            entries[0].children[0].children[0].title,
            "ExampleBuilder.name"
        );
        assert_eq!(
            entries[0].children[0].children[0].docname,
            "usage/builders#sphinx.builders.ExampleBuilder.name"
        );
        let titles = entries[0]
            .children
            .iter()
            .map(|entry| entry.title.as_str())
            .collect::<Vec<_>>();
        assert!(titles.contains(&".. foo::"), "got: {titles:?}");
        assert!(titles.contains(&".. rst:directive::"), "got: {titles:?}");
        assert!(
            titles.contains(&".. rst:directive:option::"),
            "got: {titles:?}"
        );
        assert!(!titles.contains(&"--example"), "got: {titles:?}");
    }

    #[test]
    fn local_toc_attribute_labels_omit_annotation_and_default() {
        let doctree = docutilsrs::parse_rst_with_options(
            "API\n===\n\n.. py:module:: pkg\n\n.. py:class:: pkg.Widget\n\n   .. py:attribute:: pkg.Widget.name: str = 'value'\n",
            "api",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "api");

        assert_eq!(
            entries[0].children[0].children[0].title,
            "Widget.name",
            "{entries:?}"
        );
    }

    #[test]
    fn local_toc_omits_objects_marked_no_contents_entry() {
        let doctree = docutilsrs::parse_rst_with_options(
            ".. cpp:class:: Widget\n   :no-contents-entry:\n   :no-index-entry:\n",
            "usage/domains/cpp",
            docutilsrs::TitlePromotion::Preserve,
        );
        assert!(
            (0..doctree.nodes_len()).any(|id| matches!(
                &doctree.node(id).kind,
                docutilsrs::doctree::NodeKind::ObjectDescription { ids, .. } if !ids.is_empty()
            )),
            "the declaration remains linkable"
        );
        assert!(
            local_toc_from_doctree(Some(&doctree), "usage/domains/cpp").is_empty(),
            "no-contents-entry declarations must not appear in the local TOC"
        );
    }

    #[test]
    fn local_toc_omits_non_toc_description_objects() {
        let doctree = docutilsrs::parse_rst_with_options(
            "Guide\n=====\n\n.. py:class:: Example\n\n.. describe:: MAKE\n\n.. envvar:: NO_COLOR\n",
            "guide",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "guide");

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Guide");
        let object_titles = entries[0]
            .children
            .iter()
            .map(|entry| entry.title.as_str())
            .collect::<Vec<_>>();
        assert!(object_titles.contains(&"Example"), "got: {object_titles:?}");
        assert!(!object_titles.contains(&"MAKE"), "got: {object_titles:?}");
        assert!(!object_titles.contains(&"NO_COLOR"), "got: {object_titles:?}");
    }

    #[test]
    fn local_toc_omits_standard_event_descriptions() {
        let doctree = docutilsrs::parse_rst_with_options(
            "Guide\n=====\n\n.. event:: app-started (app)\n\n   Emitted when the app starts.\n",
            "guide",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "guide");

        assert_eq!(entries.len(), 1);
        assert!(entries[0].children.is_empty(), "got: {entries:?}");
    }

    #[test]
    fn local_toc_includes_autoclass_members() {
        let doctree = docutilsrs::parse_rst_with_options(
            "Event Manager API\n=================\n\n.. py:module:: sphinx.events\n\n.. py:class:: sphinx.events.EventManager\n\n   .. py:method:: add(name)\n",
            "extdev/eventapi",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "extdev/eventapi");

        assert_eq!(entries.len(), 1, "got: {entries:?}");
        assert_eq!(entries[0].title, "Event Manager API");
        assert_eq!(entries[0].children[0].title, "EventManager");
        assert_eq!(
            entries[0].children[0].children[0].title,
            "EventManager.add()"
        );
        assert_eq!(
            entries[0].children[0].children[0].docname,
            "extdev/eventapi#add"
        );
    }

    #[test]
    fn local_toc_qualifies_fully_qualified_python_methods_without_parent_class() {
        let doctree = docutilsrs::parse_rst_with_options(
            "Web Support API\n===============\n\n.. py:module:: sphinxcontrib.websupport\n\n.. py:method:: WebSupport.build()\n",
            "usage/advanced/websupport/api",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(
            Some(&doctree),
            "usage/advanced/websupport/api",
        );

        assert_eq!(
            entries[0].children[0].title,
            "WebSupport.build()",
            "{entries:?}"
        );
    }

    #[test]
    fn local_toc_document_title_uses_page_anchor() {
        let doctree = docutilsrs::parse_rst_with_options(
            "======\nSphinx\n======\n\nGet started\n-----------\n",
            "index",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "index");
        assert_eq!(entries[0].title, "Sphinx");
        assert_eq!(entries[0].docname, "index#");
        let html = render_toc_html(&entries, "index.html", PathStyle::Flat);
        assert!(html.contains("href=\"#\">Sphinx</a>"), "got: {html}");
    }

    #[test]
    fn local_toc_document_title_uses_page_anchor_after_leading_target() {
        let doctree = docutilsrs::parse_rst_with_options(
            ".. highlight:: rst\n\n.. _page:\n\n======\nSphinx\n======\n\nGet started\n-----------\n",
            "index",
            docutilsrs::TitlePromotion::Preserve,
        );
        let entries = local_toc_from_doctree(Some(&doctree), "index");

        assert_eq!(entries[0].title, "Sphinx");
        assert_eq!(entries[0].docname, "index#");
    }

    #[test]
    fn local_toc_suppresses_a_title_without_sections() {
        let entries = vec![TocEntry {
            docname: "usage/index#".into(),
            title: "Using Sphinx".into(),
            children: Vec::new(),
        }];

        assert!(
            local_toc_for_theme("sphinx13", "usage/index", Some("Using Sphinx"), entries)
                .is_empty()
        );
    }

    #[test]
    fn real_theme_local_toc_omits_document_title() {
        let src = tempfile::TempDir::new().unwrap();
        let doctrees = tempfile::TempDir::new().unwrap();
        let outdir = tempfile::TempDir::new().unwrap();
        let mut env = make_test_env(
            src.path().to_str().unwrap(),
            doctrees.path().to_str().unwrap(),
        );
        env.config
            .set("html_theme", crate::config::ConfigVal::Str("basic".into()));
        let docnames = vec!["guide".to_string()];
        let renderer = ThemeRenderer::new(&env, outdir.path(), &docnames, PathStyle::Flat)
            .expect("basic theme should resolve");
        let doctree = docutilsrs::parse_rst_with_options(
            "======\nSphinx\n======\n\nGet started\n-----------\n\nText.\n",
            "guide",
            docutilsrs::TitlePromotion::Preserve,
        );
        let html = renderer
            .render_page(
                &env,
                "guide",
                "Sphinx",
                "<p>Text</p>",
                ".rst",
                Some(&doctree),
            )
            .expect("basic page should render");

        assert!(
            html.contains("href=\"#get-started\">Get started</a>"),
            "{html}"
        );
        assert!(!html.contains("href=\"#\">Sphinx</a>"), "{html}");
    }

    #[test]
    fn collect_relations_prev_next_parent() {
        let entries = vec![
            TocEntry {
                docname: "a".into(),
                title: "A".into(),
                children: vec![TocEntry {
                    docname: "a1".into(),
                    title: "A1".into(),
                    children: vec![],
                }],
            },
            TocEntry {
                docname: "b".into(),
                title: "B".into(),
                children: vec![],
            },
        ];
        let rel = collect_relations(&entries);
        assert_eq!(rel["a"].prev, None);
        assert_eq!(rel["a"].next.as_deref(), Some("a1"));
        assert_eq!(rel["a1"].parent.as_deref(), Some("a"));
        assert_eq!(rel["a1"].prev.as_deref(), Some("a"));
        assert_eq!(rel["a1"].next.as_deref(), Some("b"));
        assert_eq!(rel["b"].prev.as_deref(), Some("a1"));
        assert_eq!(rel["b"].next, None);
    }

    #[test]
    fn collect_relations_skips_duplicate_documents_in_next_prev_order() {
        let entries = vec![
            TocEntry {
                docname: "a".into(),
                title: "A".into(),
                children: vec![TocEntry {
                    docname: "b".into(),
                    title: "B".into(),
                    children: vec![],
                }],
            },
            TocEntry {
                docname: "b".into(),
                title: "B".into(),
                children: vec![],
            },
            TocEntry {
                docname: "c".into(),
                title: "C".into(),
                children: vec![],
            },
        ];

        let relations = collect_relations(&entries);
        assert_eq!(relations["a"].next.as_deref(), Some("b"));
        assert_eq!(relations["b"].prev.as_deref(), Some("a"));
        assert_eq!(relations["b"].next.as_deref(), Some("c"));
        assert_eq!(relations["c"].prev.as_deref(), Some("b"));
    }

    #[test]
    fn collect_relations_keeps_first_path_for_duplicate_documents() {
        let entries = vec![
            TocEntry {
                docname: "guide".into(),
                title: "Guide".into(),
                children: vec![TocEntry {
                    docname: "guide/extensions".into(),
                    title: "Extensions".into(),
                    children: vec![TocEntry {
                        docname: "guide/extensions/autodoc".into(),
                        title: "Autodoc".into(),
                        children: vec![],
                    }],
                }],
            },
            TocEntry {
                docname: "guide/extensions".into(),
                title: "Extensions".into(),
                children: vec![TocEntry {
                    docname: "guide/extensions/autodoc".into(),
                    title: "Autodoc".into(),
                    children: vec![],
                }],
            },
        ];

        let relations = collect_relations(&entries);

        assert_eq!(
            relations["guide/extensions/autodoc"].parent.as_deref(),
            Some("guide/extensions")
        );
        assert_eq!(
            relations["guide/extensions"].parent.as_deref(),
            Some("guide")
        );
    }

    #[test]
    fn collect_relations_selects_greatest_parent_for_duplicate_documents() {
        let entries = vec![
            TocEntry {
                docname: "bravo".into(),
                title: "Bravo".into(),
                children: vec![TocEntry {
                    docname: "charlie".into(),
                    title: "Charlie".into(),
                    children: vec![],
                }],
            },
            TocEntry {
                docname: "delta".into(),
                title: "Delta".into(),
                children: vec![TocEntry {
                    docname: "charlie".into(),
                    title: "Charlie".into(),
                    children: vec![],
                }],
            },
        ];

        let relations = collect_relations(&entries);

        assert_eq!(relations["charlie"].parent.as_deref(), Some("delta"));
        assert_eq!(parent_chain("charlie", &relations, "index"), vec!["delta"]);
    }

    #[test]
    fn relation_rellinks_append_next_then_previous() {
        let relation = Relation {
            prev: Some("a".into()),
            next: Some("b".into()),
            ..Relation::default()
        };
        let mut rellinks = vec![serde_json::json!([
            "genindex",
            "General Index",
            "I",
            "index"
        ])];

        append_relation_rellinks(&mut rellinks, &relation, |docname| {
            format!("{docname} title")
        });

        assert_eq!(
            rellinks,
            vec![
                serde_json::json!(["genindex", "General Index", "I", "index"]),
                serde_json::json!(["b", "b title", "N", "next"]),
                serde_json::json!(["a", "a title", "P", "previous"]),
            ]
        );
    }

    #[test]
    fn accesskey_markup_emits_each_key_once() {
        let mut seen = HashSet::new();
        assert_eq!(accesskey_markup(&mut seen, "I"), "accesskey=\"I\"");
        assert_eq!(accesskey_markup(&mut seen, "I"), "");
        assert_eq!(accesskey_markup(&mut seen, "N"), "accesskey=\"N\"");
        assert_eq!(accesskey_markup(&mut seen, ""), "");
    }

    #[test]
    fn parent_chain_omits_root_and_preserves_ancestor_order() {
        let entries = vec![TocEntry {
            docname: "index".into(),
            title: "Root".into(),
            children: vec![TocEntry {
                docname: "guide".into(),
                title: "Guide".into(),
                children: vec![TocEntry {
                    docname: "guide/intro".into(),
                    title: "Introduction".into(),
                    children: vec![TocEntry {
                        docname: "guide/intro/details".into(),
                        title: "Details".into(),
                        children: vec![],
                    }],
                }],
            }],
        }];
        let relations = collect_relations(&entries);

        assert_eq!(
            parent_chain("index", &relations, "index"),
            Vec::<String>::new()
        );
        assert_eq!(
            parent_chain("guide", &relations, "index"),
            Vec::<String>::new()
        );
        assert_eq!(
            parent_chain("guide/intro/details", &relations, "index"),
            vec!["guide", "guide/intro"]
        );
    }

    #[test]
    fn basename_or_url_variants() {
        assert_eq!(basename_or_url("img/logo.png"), "logo.png");
        assert_eq!(
            basename_or_url("https://example.com/logo.png"),
            "https://example.com/logo.png"
        );
        assert_eq!(basename_or_url("_static/logo.png"), "_static/logo.png");
        assert_eq!(basename_or_url(""), "");
    }

    #[test]
    fn path_and_asset_helpers_cover_flat_dir_fragments_and_checksums() {
        assert_eq!(
            target_uri(PathStyle::Flat, "guide/page#intro"),
            "guide/page.html#intro"
        );
        assert_eq!(
            target_uri(PathStyle::Dir, "guide/page#intro"),
            "guide/page/#intro"
        );
        assert_eq!(content_root(PathStyle::Flat, "index"), "./");
        assert_eq!(content_root(PathStyle::Flat, "guide/page"), "../");
        assert_eq!(content_root(PathStyle::Flat, "guide/api/page"), "../../");
        assert_eq!(content_root(PathStyle::Dir, "index"), "./");
        assert_eq!(content_root(PathStyle::Dir, "guide/index"), "../");
        assert_eq!(content_root(PathStyle::Dir, "guide/page"), "../../");
        assert_eq!(
            page_relative_asset_url(
                PathStyle::Flat,
                "usage/configuration",
                "_static/favicon.svg"
            ),
            "../_static/favicon.svg"
        );
        assert_eq!(
            page_relative_asset_url(PathStyle::Flat, "index", "favicon.svg"),
            "_static/favicon.svg"
        );
        assert_eq!(
            page_relative_asset_url(
                PathStyle::Flat,
                "usage/configuration",
                "https://example.test/favicon.svg"
            ),
            "https://example.test/favicon.svg"
        );
        assert_eq!(
            append_checksum("asset.js".into(), Some("abc")),
            "asset.js?v=abc"
        );
        assert_eq!(append_checksum("asset.js".into(), None), "asset.js");

        let outdir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(outdir.path().join("_static")).unwrap();
        std::fs::write(outdir.path().join("_static/app.js"), "console.log(1);").unwrap();
        let state = PageState {
            current_docname: Mutex::new("guide/page".into()),
            all_docs: HashSet::new(),
            root_doc: "index".into(),
            use_index: true,
            toc_entries: Vec::new(),
            toc_groups: Vec::new(),
            toc_groups_with_hidden: Vec::new(),
            path_style: PathStyle::Flat,
            outdir: outdir.path().to_path_buf(),
            css_attributes: HashMap::new(),
            js_attributes: HashMap::new(),
            accesskeys: Mutex::new(HashSet::new()),
        };
        assert!(resource_pathto(&state, "https://example.test/app.js").starts_with("https://"));
        assert!(resource_pathto(&state, "app.js").contains("../_static/app.js"));
        assert!(file_checksum(outdir.path(), "app.js").is_some());
        assert!(file_checksum(outdir.path(), "missing.js").is_none());
        assert!(file_checksum(outdir.path(), "https://example.test/app.js").is_none());
    }

    #[test]
    fn context_and_static_asset_conversion_cover_all_value_families() {
        let mut ctx = serde_json::Map::new();
        ctx.insert("body".into(), "<p>body</p>".into());
        ctx.insert(
            "next".into(),
            serde_json::json!({"link": "next.html", "title": "Next"}),
        );
        ctx.insert("prev".into(), serde_json::Value::Null);
        ctx.insert(
            "parents".into(),
            serde_json::json!([{"link": "../", "title": "Root"}]),
        );
        ctx.insert(
            "project_links".into(),
            serde_json::json!([{"url": "https://example.test", "title": "Docs"}, "bad"]),
        );
        ctx.insert(
            "css_files".into(),
            serde_json::json!(["_static/site.css", 42]),
        );
        ctx.insert("script_files".into(), serde_json::json!("not-a-list"));
        let converted = to_minijinja_context(ctx);
        assert!(converted.contains_key("body"));
        assert!(converted.contains_key("next"));
        assert!(converted.contains_key("parents"));
        assert!(converted.contains_key("project_links"));
        assert!(converted.contains_key("css_files"));
        assert!(converted.contains_key("script_files"));

        use crate::config::ConfigVal;
        let json = config_val_to_json(&ConfigVal::Map(vec![
            ("none".into(), ConfigVal::Null),
            ("bool".into(), ConfigVal::Bool(true)),
            ("int".into(), ConfigVal::Int(1)),
            ("float".into(), ConfigVal::Float(1.5)),
            ("str".into(), ConfigVal::Str("value".into())),
            ("list".into(), ConfigVal::List(vec![ConfigVal::Int(2)])),
        ]));
        assert_eq!(json["bool"], true);
        assert_eq!(json["list"][0], 2);
    }

    #[test]
    fn discover_static_assets_filters_unknown_files_and_orders_known_scripts() {
        let outdir = tempfile::TempDir::new().unwrap();
        let static_dir = outdir.path().join("_static");
        std::fs::create_dir_all(static_dir.join("nested")).unwrap();
        for name in [
            "sphinx_highlight.js",
            "documentation_options.js",
            "doctools.js",
            "ignored.js",
            "site.css",
            "theme.css",
            "readme.txt",
        ] {
            std::fs::write(static_dir.join(name), "x").unwrap();
        }
        let (css, js) =
            discover_static_assets(outdir.path(), &["theme.css".into(), "missing.css".into()]);
        assert_eq!(css, vec!["_static/theme.css"]);
        assert_eq!(
            js,
            vec![
                "_static/documentation_options.js",
                "_static/doctools.js",
                "_static/sphinx_highlight.js"
            ]
        );
    }

    #[test]
    fn theme_renderer_returns_none_for_unresolvable_theme() {
        let mut env = make_test_env(
            "/tmp/theme-render-missing-src",
            "/tmp/theme-render-missing-doctrees",
        );
        env.config.set(
            "html_theme",
            crate::config::ConfigVal::Str("definitely_missing_theme".into()),
        );
        let outdir = tempfile::TempDir::new().unwrap();
        assert!(
            ThemeRenderer::new(&env, outdir.path(), std::iter::empty(), PathStyle::Flat).is_none()
        );
    }

    #[test]
    fn patmatch_supports_globs_like_sphinx() {
        assert!(patmatch("index", "index"));
        assert!(!patmatch("guide/index", "index"));
        assert!(patmatch("guide/index", "guide/*"));
        assert!(!patmatch("guide/sub/index", "guide/*"));
        assert!(patmatch("guide/sub/index", "guide/**"));
        assert!(patmatch("anything", "**"));
        assert!(patmatch("a", "?"));
        assert!(!patmatch("ab", "?"));
    }

    #[test]
    fn has_wildcard_detects_glob_metacharacters() {
        assert!(!has_wildcard("index"));
        assert!(!has_wildcard("guide/intro"));
        assert!(has_wildcard("**"));
        assert!(has_wildcard("guide/*"));
        assert!(has_wildcard("a?c"));
        assert!(has_wildcard("[abc]"));
    }

    #[test]
    fn resolve_sidebars_falls_back_to_default() {
        let sidebars = resolve_sidebars("index", &[], &["localtoc.html".into()]);
        assert_eq!(sidebars, vec!["localtoc.html".to_string()]);
    }

    #[test]
    fn resolve_sidebars_wildcard_match() {
        let html_sidebars = vec![("**".to_string(), vec!["custom.html".to_string()])];
        let sidebars = resolve_sidebars("anything", &html_sidebars, &["default.html".into()]);
        assert_eq!(sidebars, vec!["custom.html".to_string()]);
    }

    #[test]
    fn resolve_sidebars_glob_pattern_like_sphinx() {
        // Mirrors a real Sphinx `html_sidebars` config using a directory
        // glob, e.g. `html_sidebars = {'guide/*': ['localtoc.html']}`.
        let html_sidebars = vec![("guide/*".to_string(), vec!["localtoc.html".to_string()])];
        assert_eq!(
            resolve_sidebars("guide/intro", &html_sidebars, &["default.html".into()]),
            vec!["localtoc.html".to_string()]
        );
        assert_eq!(
            resolve_sidebars("other/intro", &html_sidebars, &["default.html".into()]),
            vec!["default.html".to_string()]
        );
    }

    #[test]
    fn resolve_sidebars_exact_pattern_wins_over_wildcard() {
        // Mirrors `StandaloneHTMLBuilder._get_sidebars`: an exact-docname
        // pattern always wins over a wildcard, regardless of declaration
        // order.
        let html_sidebars = vec![
            ("**".to_string(), vec!["wildcard.html".to_string()]),
            ("index".to_string(), vec!["exact.html".to_string()]),
        ];
        assert_eq!(
            resolve_sidebars("index", &html_sidebars, &["default.html".into()]),
            vec!["exact.html".to_string()]
        );

        // Order reversed: exact declared first, wildcard second — exact
        // still wins.
        let html_sidebars_reversed = vec![
            ("index".to_string(), vec!["exact.html".to_string()]),
            ("**".to_string(), vec!["wildcard.html".to_string()]),
        ];
        assert_eq!(
            resolve_sidebars("index", &html_sidebars_reversed, &["default.html".into()]),
            vec!["exact.html".to_string()]
        );
    }

    #[test]
    fn resolve_sidebars_last_non_wildcard_match_wins() {
        let html_sidebars = vec![
            ("index".to_string(), vec!["first.html".to_string()]),
            ("index".to_string(), vec!["second.html".to_string()]),
        ];
        assert_eq!(
            resolve_sidebars("index", &html_sidebars, &["default.html".into()]),
            vec!["second.html".to_string()]
        );
    }

    #[test]
    fn local_toc_differs_from_global_toctree() {
        // The `toc` context key (local, per-document) must be built from
        // `toctree::get_toc_for`, not the global `toctree()` tree — a
        // subtree rooted elsewhere in a multi-document project should not
        // leak into a page whose own toctree doesn't reach it.
        let root_entries = vec![TocEntry {
            docname: "guide".into(),
            title: "Guide".into(),
            children: vec![TocEntry {
                docname: "guide/intro".into(),
                title: "Intro".into(),
                children: vec![],
            }],
        }];
        let global_html = render_toc_html(&root_entries, "index.html", PathStyle::Flat);
        // The document "guide/intro" has no nested toctree of its own.
        let local_html = render_toc_html(&[], "index.html", PathStyle::Flat);
        assert!(global_html.contains("guide/intro.html"));
        assert!(local_html.is_empty());
        assert_ne!(global_html, local_html);
    }

    #[test]
    fn discover_static_assets_preserves_theme_stylesheet_order() {
        let outdir = tempfile::TempDir::new().unwrap();
        let static_dir = outdir.path().join("_static");
        std::fs::create_dir_all(&static_dir).unwrap();
        for name in ["alabaster.css", "basic.css", "pygments.css", "custom.css"] {
            std::fs::write(static_dir.join(name), "/* css */").unwrap();
        }

        let (css_files, _) =
            discover_static_assets(outdir.path(), &["basic.css".into(), "alabaster.css".into()]);

        assert_eq!(
            css_files,
            vec![
                "_static/pygments.css",
                "_static/basic.css",
                "_static/alabaster.css",
            ]
        );
    }

    #[test]
    fn real_theme_genindex_uses_template_without_source_or_duplicate_viewport() {
        let mut env = make_test_env(
            "/tmp/theme-render-genindex-src",
            "/tmp/theme-render-genindex-doctrees",
        );
        env.config
            .set("html_theme", crate::config::ConfigVal::Str("basic".into()));
        let outdir = tempfile::TempDir::new().unwrap();
        let renderer = ThemeRenderer::new(
            &env,
            outdir.path(),
            std::iter::once(&"index".to_string()),
            PathStyle::Flat,
        )
        .expect("basic theme should resolve");

        let empty = renderer
            .render_genindex_page(&env, &[])
            .expect("basic genindex should render");
        assert!(
            empty.contains("<div class=\"genindex-jumpbox\">"),
            "{empty}"
        );
        assert_eq!(empty.matches("name=\"viewport\"").count(), 1, "{empty}");
        assert!(!empty.contains("_sources/genindex"), "{empty}");

        let entries = vec![(
            "G".to_string(),
            vec![crate::genindex::GenIndexTerm {
                name: "Guide".to_string(),
                links: vec![("guide/intro".to_string(), "ref-guide".to_string())],
                ..Default::default()
            }],
        )];
        let indexed = renderer
            .render_genindex_page(&env, &entries)
            .expect("basic genindex with entries should render");
        assert!(
            indexed.contains("href=\"guide/intro.html#ref-guide\""),
            "{indexed}"
        );
        assert!(!indexed.contains("guide&#x2f;intro"), "{indexed}");
        assert!(
            indexed.contains("<table style=\"width: 100%\" class=\"indextable genindextable\">"),
            "{indexed}"
        );
    }

    #[test]
    fn real_theme_search_uses_configured_sidebar_templates() {
        let mut env = make_test_env(
            "/tmp/theme-render-search-sidebar-src",
            "/tmp/theme-render-search-sidebar-doctrees",
        );
        env.config.set(
            "html_theme",
            crate::config::ConfigVal::Str("alabaster".into()),
        );
        let outdir = tempfile::TempDir::new().unwrap();
        let renderer = ThemeRenderer::new(
            &env,
            outdir.path(),
            std::iter::once(&"index".to_string()),
            PathStyle::Flat,
        )
        .expect("Alabaster theme should resolve");

        let html = renderer
            .render_search_page(&env)
            .expect("Alabaster search page should render");
        assert!(html.contains("<h3>Navigation</h3>"), "{html}");
        assert!(html.contains("sphinxsidebarwrapper"), "{html}");
    }

    #[test]
    fn real_theme_keeps_default_metatags_alongside_theme_viewport() {
        let mut env = make_test_env(
            "/tmp/theme-render-viewport-src",
            "/tmp/theme-render-viewport-doctrees",
        );
        env.config
            .set("html_theme", crate::config::ConfigVal::Str("basic".into()));
        let outdir = tempfile::TempDir::new().unwrap();
        let renderer = ThemeRenderer::new(
            &env,
            outdir.path(),
            std::iter::once(&"index".to_string()),
            PathStyle::Flat,
        )
        .expect("basic theme should resolve");
        let html = renderer
            .render_page(&env, "index", "Title", "<p>Body</p>", ".rst", None)
            .expect("basic theme should render");

        assert!(html.contains("initial-scale=1.0"));
        assert!(html.contains("initial-scale=1\" />"));
        assert!(
            html.contains("initial-scale=1.0\" /><meta name=\"viewport\""),
            "{}",
            html
        );
        assert!(
            html.contains("initial-scale=1\" />\n\n    <title>"),
            "{}",
            html
        );

        let search = renderer
            .render_search_page(&env)
            .expect("basic search page should render");
        assert!(search.contains("initial-scale=1.0\" />"), "{search}");
        assert!(
            !search.contains("initial-scale=1.0\" /><meta name=\"viewport\""),
            "{search}"
        );
    }

    fn make_test_env(srcdir: &str, doctreedir: &str) -> crate::environment::BuildEnvironment {
        let config = crate::config::SphinxConfig::new_defaults();
        let project = crate::environment::EnvProject::new(srcdir, &[(".rst", "restructuredtext")]);
        crate::environment::BuildEnvironment::new(config, project, srcdir, doctreedir)
    }

    /// `app.add_css_file`/`app.add_js_file` registrations (H4c, synced onto
    /// `BuildEnvironment::added_css_files`/`added_js_files` by
    /// `SphinxApp::build`) must appear in the theme's `css_files`/
    /// `script_files` template lists even when `_static/` doesn't contain
    /// them (e.g. the outdir doesn't exist at all in this test).
    #[test]
    fn build_global_context_includes_extension_registered_assets() {
        let mut env = make_test_env(
            "/tmp/theme-render-test-assets-src",
            "/tmp/theme-render-test-assets-doctrees",
        );
        env.added_css_files.push(crate::registry::CssFile {
            filename: "extra.css".into(),
            attributes: HashMap::new(),
        });
        env.added_js_files.push(crate::registry::JsFile {
            filename: Some("extra.js".into()),
            attributes: HashMap::new(),
        });

        let outdir = Path::new("/tmp/theme-render-test-assets-outdir-does-not-exist");
        let ctx =
            build_global_context(&env, outdir, &Default::default(), &[], &[], PathStyle::Flat);

        let css_files: Vec<String> = ctx["css_files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert!(
            css_files.contains(&"extra.css".to_string()),
            "{css_files:?}"
        );

        let script_files: Vec<String> = ctx["script_files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert!(
            script_files.contains(&"extra.js".to_string()),
            "{script_files:?}"
        );
    }

    #[test]
    fn build_global_context_uses_sphinx_display_version() {
        let env = make_test_env(
            "/tmp/theme-render-test-version-src",
            "/tmp/theme-render-test-version-doctrees",
        );
        let outdir = Path::new("/tmp/theme-render-test-version-outdir-does-not-exist");
        let ctx =
            build_global_context(&env, outdir, &Default::default(), &[], &[], PathStyle::Flat);

        let sphinx_version = crate::application::display_sphinx_version();
        assert_eq!(ctx["sphinx_version"], sphinx_version);
        let converted = to_minijinja_context(ctx);
        assert!(converted["sphinx_version"].is_safe());
        assert_eq!(converted["sphinx_version"].to_string(), sphinx_version);
        assert!(sphinx_version.starts_with("9.1.1"), "{sphinx_version}");
    }

    /// Regression test: real `DirectoryHTMLBuilder` never overrides
    /// `link_suffix` (only `get_target_uri`/`get_output_path`), so the
    /// dirhtml page context's `link_suffix` is `.html`, never `/` (verified
    /// against a real `sphinx-build -b dirhtml` run).
    #[test]
    fn build_global_context_link_suffix_is_html_for_dirhtml_too() {
        let env = make_test_env(
            "/tmp/theme-render-test-link-suffix-src",
            "/tmp/theme-render-test-link-suffix-doctrees",
        );
        let outdir = Path::new("/tmp/theme-render-test-link-suffix-outdir-does-not-exist");
        for style in [PathStyle::Flat, PathStyle::Dir] {
            let ctx = build_global_context(&env, outdir, &Default::default(), &[], &[], style);
            assert_eq!(
                ctx["link_suffix"], ".html",
                "path_style {style:?} should report link_suffix = .html"
            );
        }
    }

    /// A registered asset whose filename is already present in the
    /// discovered `_static/` listing must not be duplicated.
    #[test]
    fn build_global_context_dedupes_registered_asset_already_on_disk() {
        let outdir = tempfile::TempDir::new().unwrap();
        let static_dir = outdir.path().join("_static");
        std::fs::create_dir_all(&static_dir).unwrap();
        std::fs::write(static_dir.join("shared.css"), "/* css */").unwrap();

        let mut env = make_test_env(
            "/tmp/theme-render-test-dedupe-src",
            "/tmp/theme-render-test-dedupe-doctrees",
        );
        env.added_css_files.push(crate::registry::CssFile {
            filename: "_static/shared.css".into(),
            attributes: HashMap::new(),
        });

        let ctx = build_global_context(
            &env,
            outdir.path(),
            &Default::default(),
            &[],
            &[],
            PathStyle::Flat,
        );
        let css_files: Vec<String> = ctx["css_files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            css_files
                .iter()
                .filter(|f| f.as_str() == "_static/shared.css")
                .count(),
            1,
            "{css_files:?}"
        );
    }

    #[test]
    fn pathto_genindex_and_theme_metatags_cover_edge_branches() {
        let mut env = make_test_env("/tmp/tr-src", "/tmp/tr-dt");
        let dir = tempfile::tempdir().unwrap();

        // pathto edge paths: empty, external URL, root-relative, resource with URL, and html_theme=jinja.
        env.config
            .set("html_theme", crate::config::ConfigVal::Str("jinja".into()));
        let jinja_ctx =
            build_global_context(&env, dir.path(), &Default::default(), &[], &[], PathStyle::Single);
        assert!(jinja_ctx.contains_key("project"));
        if let Some(jinja_renderer) =
            ThemeRenderer::new(&env, dir.path(), &["index".into()], PathStyle::Single)
        {
            let rendered = jinja_renderer
                .render_page(&env, "index", "Title", "<p>Body</p>", ".rst", None)
                .unwrap();
            assert!(rendered.contains("<p>Body</p>"));
        }

        assert_eq!(
            page_relative_asset_url(PathStyle::Flat, "index", "https://example.test/x"),
            "https://example.test/x"
        );
        assert_eq!(
            page_relative_asset_url(PathStyle::Flat, "index", ""),
            ""
        );
        assert_eq!(
            page_relative_asset_url(PathStyle::Flat, "index", "/abs.css"),
            "_static/abs.css"
        );

        let pathto = Arc::new(PathtoGlobal(Arc::new(PageState {
            current_docname: std::sync::Mutex::new("guide/intro".into()),
            path_style: PathStyle::Single,
            root_doc: "index".into(),
            all_docs: std::collections::HashSet::from(["index".into(), "guide/intro".into()]),
            use_index: true,
            toc_entries: vec![],
            toc_groups: vec![],
            toc_groups_with_hidden: vec![],
            outdir: dir.path().to_path_buf(),
            css_attributes: HashMap::new(),
            js_attributes: HashMap::new(),
            accesskeys: std::sync::Mutex::new(std::collections::HashSet::new()),
        })));
        let minijinja_env = minijinja::Environment::new();
        let state = minijinja_env.empty_state();
        assert_eq!(
            pathto
                .call(
                    &state,
                    &[
                        minijinja::Value::from("https://example.test/x"),
                        minijinja::Value::from(true),
                    ],
                )
                .unwrap()
                .as_str()
                .unwrap(),
            "https://example.test/x"
        );
        assert_eq!(
            pathto
                .call(&state, &[minijinja::Value::from("index")])
                .unwrap()
                .as_str()
                .unwrap(),
            "#"
        );
        assert_eq!(
            pathto
                .call(&state, &[minijinja::Value::from("missing#frag")])
                .unwrap()
                .as_str()
                .unwrap(),
            "missing.html#frag"
        );

        // render_genindex_page with see / seealso terms.
        env.config
            .set("html_theme", crate::config::ConfigVal::Str("alabaster".into()));
        if let Some(renderer) = ThemeRenderer::new(&env, dir.path(), &["index".into()], PathStyle::Flat) {
            let buckets = vec![(
                "A".into(),
                vec![
                    crate::genindex::GenIndexTerm {
                        name: "alpha".into(),
                        links: vec![],
                        subterms: vec![],
                        see: Some(("beta".into(), false)),
                    },
                    crate::genindex::GenIndexTerm {
                        name: "apricot".into(),
                        links: vec![],
                        subterms: vec![],
                        see: Some(("fruit".into(), true)),
                    },
                ],
            )];
            let html = renderer.render_genindex_page(&env, &buckets).unwrap();
            assert!(html.contains("see beta"));
            assert!(html.contains("see also fruit"));
        }
    }
}
