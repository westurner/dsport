//! `sphinxdocrs::builders::html` — Rust port of
//! `sphinx.builders.html.StandaloneHTMLBuilder` (minimal path).
//!
//! Reads RST source files, parses them with `docutilsrs::parse_rst_with_source`,
//! renders to HTML5 fragments via `docutilsrs::html5`, wraps in a minimal
//! HTML5 page, and writes `.html` output files.
//!
//! ## What is ported (minimal path)
//!
//! | upstream symbol | Rust target | notes |
//! | --- | --- | --- |
//! | `StandaloneHTMLBuilder.name` | `"html"` | constant |
//! | `StandaloneHTMLBuilder.format` | `"html"` | constant |
//! | `StandaloneHTMLBuilder.out_suffix` | `".html"` | constant |
//! | `StandaloneHTMLBuilder.get_target_uri` | [`HtmlBuilder::get_target_uri`] | `docname + link_suffix` |
//! | `StandaloneHTMLBuilder.write_doc` | [`HtmlBuilder::build_doc`] | parse RST → HTML5 → write file |
//! | `Builder.build_all` | [`HtmlBuilder::build_all`] | iterate env docs, call `build_doc` |
//!
//! **Deferred**: theming, Jinja2 page templates, search index, CSS/JS assets,
//! image handling, domain indices, i18n.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use docutilsrs::cli::{CommonOptions, Html5Options};
use docutilsrs::doctree::{Doctree, NodeKind};
use docutilsrs::html5;

use super::{BuildError, BuildResult, Builder};
use crate::config::SphinxConfig;
use crate::environment::BuildEnvironment;
use crate::genindex::{GenIndexTerm, ModIndexEntry};
use crate::util_strypes::html_escape_text;

// ── HtmlBuilder ───────────────────────────────────────────────────────────────

/// Minimal HTML5 builder.
///
/// Mirrors `sphinx.builders.html.StandaloneHTMLBuilder` core path:
/// RST source → `docutilsrs` parse → `docutilsrs::html5` fragment →
/// minimal HTML5 page → `.html` output file.
pub struct HtmlBuilder {
    /// File suffix for output files.
    ///
    /// Mirrors `StandaloneHTMLBuilder.out_suffix` (default `".html"`).
    pub out_suffix: String,

    /// Link suffix used in URIs.
    ///
    /// Mirrors `StandaloneHTMLBuilder.link_suffix` (defaults to
    /// `out_suffix`).
    pub link_suffix: String,

    /// Output layout: one flat `<docname>.html` file per document (the
    /// default, matching `StandaloneHTMLBuilder`), or one
    /// `<docname>/index.html` per document (matching
    /// `sphinx.builders.dirhtml.DirectoryHTMLBuilder`, used by
    /// [`crate::builders::dirhtml::DirhtmlBuilder`]).
    layout: HtmlOutputLayout,

    /// docutilsrs HTML5 writer options.
    html5_options: Html5Options,

    /// docutilsrs common options.
    common_options: CommonOptions,
}

#[derive(Default)]
struct ViewCodeModule {
    source: String,
    tags: HashMap<String, (String, usize, usize)>,
    used: HashMap<String, (String, String)>,
}

/// Shared output contract for the HTML-family builders.
///
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HtmlOutputLayout {
    /// `<docname>.html`.
    #[default]
    Flat,
    /// `<docname>/index.html` (`index` docname itself stays at the root).
    Dir,
    /// One merged page with one anchor per source document.
    Single,
}

/// Compatibility name retained while existing builder helpers migrate.
pub(crate) type PathStyle = HtmlOutputLayout;

impl HtmlOutputLayout {
    pub(crate) const fn builder_name(self) -> &'static str {
        match self {
            Self::Flat => "html",
            Self::Dir => "dirhtml",
            Self::Single => "singlehtml",
        }
    }

    pub(crate) const fn file_suffix(self) -> &'static str {
        ".html"
    }

    pub(crate) const fn link_suffix(self) -> &'static str {
        ".html"
    }

    pub(crate) fn page_path(self, docname: &str) -> PathBuf {
        let output = match self {
            Self::Flat => format!("{docname}.html"),
            Self::Dir if docname == "index" || docname.ends_with("/index") => {
                format!("{docname}.html")
            }
            Self::Dir => format!("{docname}/index.html"),
            Self::Single => "index.html".into(),
        };
        output.split('/').collect()
    }

    pub(crate) fn target_uri(self, docname: &str, flat_link_suffix: &str) -> String {
        match self {
            Self::Flat => format!("{}{flat_link_suffix}", percent_encode_path(docname)),
            Self::Dir if docname == "index" => String::new(),
            Self::Dir => {
                let path = docname.strip_suffix("/index").unwrap_or(docname);
                format!("{}/", percent_encode_path(path))
            }
            Self::Single => format!("#document-{docname}"),
        }
    }

    pub(crate) fn content_root_depth(self, docname: &str) -> usize {
        match self {
            Self::Flat => docname.split('/').count().saturating_sub(1),
            Self::Single => 0,
            Self::Dir if docname == "index" => 0,
            Self::Dir if docname.ends_with("/index") => {
                docname.split('/').count().saturating_sub(1)
            }
            Self::Dir => docname.split('/').count(),
        }
    }

    pub(crate) fn for_builder_name(name: &str) -> Option<Self> {
        match name {
            "html" => Some(Self::Flat),
            "dirhtml" => Some(Self::Dir),
            "singlehtml" => Some(Self::Single),
            _ => None,
        }
    }
}

impl HtmlBuilder {
    /// Construct with default settings.
    pub fn new() -> Self {
        Self {
            out_suffix: ".html".into(),
            link_suffix: ".html".into(),
            layout: HtmlOutputLayout::Flat,
            html5_options: Html5Options {
                sphinx_compat: true,
                suppress_system_messages: true,
                ..Html5Options::default()
            },
            common_options: CommonOptions::default(),
        }
    }

    pub(crate) fn with_external_link_class(mut self, enabled: bool) -> Self {
        self.html5_options.add_external_link_class = enabled;
        self
    }

    pub(crate) fn with_object_signature_highlighting(mut self, enabled: bool) -> Self {
        self.html5_options.highlight_object_signatures = enabled;
        self
    }

    /// Construct configured for `sphinx.builders.dirhtml.DirectoryHTMLBuilder`-style
    /// output: `<docname>/index.html` files and a matching `get_target_uri`.
    ///
    /// Used by [`crate::builders::dirhtml::DirhtmlBuilder`], which otherwise
    /// delegates every [`Builder`] method to a plain [`HtmlBuilder`]
    /// constructed this way — reusing the entire theming/search-index/
    /// static-asset pipeline unchanged.
    pub(crate) fn new_dir_style() -> Self {
        Self {
            out_suffix: "/index.html".into(),
            link_suffix: "/".into(),
            layout: HtmlOutputLayout::Dir,
            html5_options: Html5Options {
                sphinx_compat: true,
                suppress_system_messages: true,
                ..Html5Options::default()
            },
            common_options: CommonOptions::default(),
        }
    }

    /// Same as `render_fragment`, but starting from an already-parsed
    /// [`Doctree`] instead of RST source text.
    ///
    /// Renders RST to an HTML5 body fragment and also extracts the document
    /// title promoted by `promote_document_title`. Returns `(title, body_html)`.
    ///
    /// Used by the **H2d** two-phase write path (`write_doc` /
    /// `build_all`), where the read phase
    /// ([`BuildEnvironment::read_all`]) has already parsed and stored the
    /// doctree, so the write phase never re-parses the source.
    pub(crate) fn render_fragment_from_tree(
        &self,
        docname: &str,
        tree: &Doctree,
    ) -> (String, String) {
        let title = Self::document_title(tree)
            .unwrap_or_else(|| docname.rsplit('/').next().unwrap_or(docname).to_owned());
        let body = html5(tree, &self.html5_options, &self.common_options);
        (title, body)
    }

    pub(crate) fn document_title(tree: &Doctree) -> Option<String> {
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
    /// Wrap an HTML5 fragment in a minimal full HTML5 page.
    ///
    /// Includes a link to `_static/sphinxdocrs.css` so pages have basic
    /// styling without requiring the full Jinja2 theme pipeline.
    fn wrap_page(title: &str, body: &str, project: &str) -> String {
        let title_esc = html_escape_text(title);
        let page_title = if project.is_empty() {
            title_esc.clone()
        } else {
            format!("{title_esc} &#8212; {}", html_escape_text(project))
        };
        format!(
            "<!DOCTYPE html>\n\
             <html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\" lang=\"en\">\n\
             <head>\n\
             <meta charset=\"utf-8\" />\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n\
             <title>{page_title}</title>\n\
             <link rel=\"stylesheet\" type=\"text/css\" href=\"_static/sphinxdocrs.css\" />\n\
             </head>\n\
             <body>\n\
             <main id=\"content\">\n\
             {body}\n\
             </main>\n\
             </body>\n\
             </html>\n"
        )
    }

    /// Render `docname` through the Jinja2 theme pipeline and write the full
    /// HTML page to `outdir/{docname}.html`.
    ///
    /// Falls back to [`wrap_page`](Self::wrap_page) if the theme renderer
    /// cannot be constructed or a template fails to render, so a build never
    /// fails solely because of a template error.
    fn build_doc_themed(
        &self,
        docname: &str,
        source: &str,
        outdir: &Path,
        meta: &PageMeta,
    ) -> Result<(), BuildError> {
        let tree = docutilsrs::parse_rst_with_options(
            source,
            docname,
            docutilsrs::TitlePromotion::Preserve,
        );
        self.build_doc_themed_from_tree(docname, &tree, outdir, meta)
    }

    /// Same as [`build_doc_themed`](Self::build_doc_themed), but starting
    /// from an already-parsed [`Doctree`] instead of RST source text.
    ///
    /// This is the core of the **H2d** write phase: [`write_doc`](Builder::write_doc)
    /// and the doctree-available branch of `build_all` both funnel through
    /// here so a document is rendered from the tree persisted during the
    /// read phase, never re-parsed from source.
    fn build_doc_themed_from_tree(
        &self,
        docname: &str,
        tree: &Doctree,
        outdir: &Path,
        meta: &PageMeta,
    ) -> Result<(), BuildError> {
        sanitize_docname(docname)?;

        let (title, body) = self.render_fragment_from_tree(docname, tree);
        let page = Self::render_embedded_or_wrap(docname, &title, &body, meta);
        self.write_page(docname, &page, outdir)
    }

    /// Render `docname` through the embedded placeholder theme
    /// ([`crate::theme::ThemeRenderer`]), falling back to
    /// [`wrap_page`](Self::wrap_page) if the theme cannot be constructed or
    /// a template fails to render, so a build never fails solely because of
    /// a template error.
    pub(crate) fn render_embedded_or_wrap(
        docname: &str,
        title: &str,
        body: &str,
        meta: &PageMeta,
    ) -> String {
        match crate::theme::ThemeRenderer::new() {
            Ok(renderer) => {
                let mut ctx = crate::theme::PageContext::new(docname, title, body);
                ctx.project = meta.project.clone();
                ctx.docstitle = meta.docstitle.clone();
                ctx.copyright = meta.copyright.clone();
                ctx.show_copyright = !meta.copyright.is_empty();
                ctx.language = meta.language.clone();
                // `genindex`/`py-modindex` are synthetic pages with no
                // backing `.rst` source file (mirrors real Sphinx, whose
                // `write_genindex`/`write_domain_indices` never set a
                // `sourcename` in their page context, so `sourcelink.html`'s
                // `{%- if ... and sourcename %}` guard hides the link) —
                // clear the docname-derived default so the "Page source"
                // link isn't rendered pointing at a `_sources/*.rst.txt`
                // file that doesn't exist.
                if matches!(docname, "genindex" | "py-modindex") {
                    ctx.sourcename.clear();
                }
                // Theme stylesheet + legacy sphinxdocrs stylesheet.
                ctx.css_files = vec![
                    "_static/basic.css".to_string(),
                    "_static/sphinxdocrs.css".to_string(),
                    "_static/pygments.css".to_string(),
                ];
                match renderer.render_page(&ctx) {
                    Ok(html) => html,
                    Err(e) => {
                        eprintln!(
                            "Warning: theme render failed for {docname:?}: {e}; using fallback"
                        );
                        Self::wrap_page(title, body, &meta.project)
                    }
                }
            }
            Err(e) => {
                eprintln!("Warning: theme init failed: {e}; using fallback wrapper");
                Self::wrap_page(title, body, &meta.project)
            }
        }
    }

    /// Render `docname` through the *real* resolved Sphinx theme (**H6c**),
    /// falling back to [`render_embedded_or_wrap`](Self::render_embedded_or_wrap)
    /// if the real theme fails to render this particular page (a template
    /// error on one page should not fail the whole build).
    fn build_doc_real_themed_from_tree(
        &self,
        env: &BuildEnvironment,
        docname: &str,
        tree: &Doctree,
        outdir: &Path,
        meta: &PageMeta,
        renderer: &crate::theme_render::ThemeRenderer,
    ) -> Result<(), BuildError> {
        sanitize_docname(docname)?;

        let (title, body) = self.render_fragment_from_tree(docname, tree);
        let source_suffix = env
            .doc2path(docname)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_else(|| ".rst".to_string());
        let page = match renderer.render_page(
            env,
            docname,
            &title,
            &body,
            &source_suffix,
            Some(tree),
        ) {
            Ok(html) => html,
            Err(e) => {
                eprintln!(
                    "Warning: real theme render failed for {docname:?}: {e}; using embedded fallback"
                );
                Self::render_embedded_or_wrap(docname, &title, &body, meta)
            }
        };
        self.write_page(docname, &page, outdir)
    }

    /// Write a fully-rendered page string to the output path implied by this
    /// builder's [`PathStyle`]: `outdir/{docname}.html` for
    /// [`PathStyle::Flat`], `outdir/{docname}/index.html` for
    /// [`PathStyle::Dir`] (with the `index` docname itself staying at the
    /// directory root: `outdir/index.html`, and any `*/index` docname
    /// staying at its own directory root, matching upstream
    /// `DirectoryHTMLBuilder.get_outfilename`).
    fn write_page(&self, docname: &str, page: &str, outdir: &Path) -> Result<(), BuildError> {
        let out_path = outdir.join(self.layout.page_path(docname));
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&out_path, page.as_bytes())?;
        Ok(())
    }

    /// Render a link to `docname` (optionally `#anchor`, empty when H5e's
    /// anchors-are-page-level deviation applies), using this builder's
    /// [`PathStyle`]-aware [`Builder::get_target_uri`].
    fn index_link(&self, docname: &str, anchor: &str) -> String {
        let uri = self.get_target_uri(docname);
        let href = if anchor.is_empty() {
            uri
        } else {
            format!("{uri}#{anchor}")
        };
        format!(
            "<a href=\"{}\">{}</a>",
            html_escape_text(&href),
            html_escape_text(docname)
        )
    }

    /// Render [`crate::genindex::build_genindex`]'s alphabetical buckets as a
    /// real navigable HTML page (H5e).
    ///
    /// **Accepted deviation:** link text is the docname rather than the
    /// real page title (title lookup isn't threaded through here) and, per
    /// `genindex.rs`'s own accepted deviation, anchors are page-level only
    /// (no in-page id tracking), so every link for a term simply points at
    /// its containing document.
    fn render_genindex_page(
        &self,
        buckets: &[(String, Vec<GenIndexTerm>)],
        meta: &PageMeta,
    ) -> String {
        let mut body = String::new();
        body.push_str("<h1 id=\"index\">Index</h1>\n");
        if buckets.is_empty() {
            body.push_str("<div class=\"genindex-jumpbox\">\n \n</div>\n");
            return Self::render_embedded_or_wrap("genindex", "Index", &body, meta);
        }
        body.push_str("<div class=\"genindex-jumpbox\">\n");
        for (letter, _) in buckets {
            let l = html_escape_text(letter);
            body.push_str(&format!("<a href=\"#{l}\"><strong>{l}</strong></a> | "));
        }
        body.push_str("\n</div>\n");
        for (letter, terms) in buckets {
            let l = html_escape_text(letter);
            body.push_str(&format!("<h2 id=\"{l}\">{l}</h2>\n<ul>\n"));
            for term in terms {
                body.push_str("<li>");
                if let Some((target, is_seealso)) = &term.see {
                    let label = if *is_seealso { "see also" } else { "see" };
                    body.push_str(&format!(
                        "{} <em>({label} {})</em>",
                        html_escape_text(&term.name),
                        html_escape_text(target)
                    ));
                } else if term.subterms.is_empty() {
                    let links: Vec<String> = term
                        .links
                        .iter()
                        .map(|(d, a)| self.index_link(d, a))
                        .collect();
                    body.push_str(&format!(
                        "{}: {}",
                        html_escape_text(&term.name),
                        links.join(", ")
                    ));
                } else {
                    let direct = if term.links.is_empty() {
                        String::new()
                    } else {
                        let links: Vec<String> = term
                            .links
                            .iter()
                            .map(|(d, a)| self.index_link(d, a))
                            .collect();
                        format!(" ({})", links.join(", "))
                    };
                    body.push_str(&format!("{}{direct}\n<ul>\n", html_escape_text(&term.name)));
                    for (sub, sublinks) in &term.subterms {
                        let links: Vec<String> = sublinks
                            .iter()
                            .map(|(d, a)| self.index_link(d, a))
                            .collect();
                        body.push_str(&format!(
                            "<li>{}: {}</li>\n",
                            html_escape_text(sub),
                            links.join(", ")
                        ));
                    }
                    body.push_str("</ul>\n");
                }
                body.push_str("</li>\n");
            }
            body.push_str("</ul>\n");
        }
        Self::render_embedded_or_wrap("genindex", "Index", &body, meta)
    }

    /// Render [`crate::genindex::build_modindex`]'s alphabetical buckets as
    /// a real Python module index page (H5e). Same accepted deviations as
    /// [`render_genindex_page`](Self::render_genindex_page).
    fn render_modindex_page(
        &self,
        buckets: &[(String, Vec<ModIndexEntry>)],
        meta: &PageMeta,
    ) -> String {
        let mut body = String::new();
        body.push_str("<h1 id=\"module-index\">Python Module Index</h1>\n");
        if buckets.is_empty() {
            body.push_str("<p><em>No modules recorded.</em></p>\n");
            return Self::render_embedded_or_wrap(
                "py-modindex",
                "Python Module Index",
                &body,
                meta,
            );
        }
        body.push_str("<table>\n");
        for (letter, modules) in buckets {
            body.push_str(&format!(
                "<tr><td colspan=\"2\"><strong>{}</strong></td></tr>\n",
                html_escape_text(letter)
            ));
            for module in modules {
                let link = self.index_link(&module.docname, &module.anchor);
                body.push_str(&format!(
                    "<tr><td></td><td><code>{}</code> {link}</td></tr>\n",
                    html_escape_text(&module.name)
                ));
            }
        }
        body.push_str("</table>\n");
        Self::render_embedded_or_wrap("py-modindex", "Python Module Index", &body, meta)
    }
}

/// Page-level metadata passed to the theme when rendering a document.
#[derive(Debug, Clone, Default)]
pub(crate) struct PageMeta {
    pub(crate) project: String,
    pub(crate) docstitle: String,
    pub(crate) copyright: String,
    pub(crate) language: String,
}

impl Default for HtmlBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder for HtmlBuilder {
    fn name(&self) -> &str {
        "html"
    }

    fn format(&self) -> &str {
        "html"
    }

    fn out_suffix(&self) -> &str {
        &self.out_suffix
    }

    /// Return the output URI for `docname`.
    ///
    /// Mirrors `StandaloneHTMLBuilder.get_target_uri`
    /// (`quote(docname) + self.link_suffix`) for [`PathStyle::Flat`], and
    /// `DirectoryHTMLBuilder.get_target_uri` for [`PathStyle::Dir`]: `""`
    /// for the `index` docname, the docname with a trailing `/index`
    /// stripped for any other `*/index` docname, else `"{docname}/"`.
    ///
    /// ```rust
    /// use sphinxdocrs::builders::{Builder, html::HtmlBuilder};
    /// let b = HtmlBuilder::new();
    /// assert_eq!(b.get_target_uri("index"), "index.html");
    /// assert_eq!(b.get_target_uri("guide/intro"), "guide/intro.html");
    /// ```
    fn get_target_uri(&self, docname: &str) -> String {
        self.layout.target_uri(docname, &self.link_suffix)
    }

    /// Parse `source` and write the resulting HTML to `outdir/{docname}.html`.
    ///
    /// Mirrors `StandaloneHTMLBuilder.write_doc`.
    fn build_doc(&self, docname: &str, source: &str, outdir: &Path) -> Result<(), BuildError> {
        // Standalone single-doc build: no project metadata available.
        self.build_doc_themed(docname, source, outdir, &PageMeta::default())
    }

    /// Render an already-parsed doctree (from the **H2** read phase) to
    /// `outdir/{docname}.html`.
    ///
    /// Mirrors [`build_doc`](Builder::build_doc) but skips re-parsing the
    /// RST source, since `doctree` was already produced and persisted by
    /// [`BuildEnvironment::read_all`].
    fn write_doc(&self, docname: &str, doctree: &Doctree, outdir: &Path) -> Result<(), BuildError> {
        // Standalone single-doc write: no project metadata available.
        self.build_doc_themed_from_tree(docname, doctree, outdir, &PageMeta::default())
    }

    /// Build all RST documents in `srcdir` into `outdir`.
    ///
    /// Documents are taken from `env.all_docs` if populated, otherwise
    /// discovered by walking `srcdir` for `*.rst` files.
    fn build_all(
        &self,
        srcdir: &Path,
        outdir: &Path,
        env: &BuildEnvironment,
    ) -> Result<BuildResult, BuildError> {
        let mut result = BuildResult::default();

        // Collect docnames — from env.all_docs if populated, else discover.
        let docnames: Vec<String> = if !env.all_docs.is_empty() {
            env.all_docs.keys().cloned().collect()
        } else {
            discover_docnames(srcdir, &env.config)
        };

        std::fs::create_dir_all(outdir)?;
        // Write static assets (minimal CSS, objects.inv stub, genindex stub, .buildinfo)
        write_static_files(outdir, self.layout, true)?;

        // Copy user static files (html_static_path) into outdir/_static/.
        copy_html_static_path(srcdir, outdir, &env.config)?;

        // Copy the active theme's static assets (CSS/JS/images) from the
        // installed Sphinx / theme packages, plus stemmer JS and pygments.css.
        let asset_builder = self.layout.builder_name();
        if let Err(e) = crate::theme_static::copy_theme_static_files_for_builder(
            &env.config,
            outdir,
            srcdir,
            asset_builder,
        ) {
            eprintln!("Warning: failed to copy theme static files: {e}");
        }

        // Fetch intersphinx inventory files (no-op when extension is absent).
        crate::intersphinx::fetch_inventories(&env.config, &env.doctreedir);

        // H6c: resolve the real Sphinx theme's own templates (child-first
        // inheritance chain) and build a per-build renderer over them, now
        // that static assets are in place (needed for css/js discovery).
        // `None` when the theme can't be resolved (no Python/Sphinx
        // available, theme not found, ...) — every document then falls
        // back to the embedded placeholder theme, same as before H6c.
        //
        // Pass the docnames actually being built here (`docnames`, above)
        // rather than letting `ThemeRenderer::new` derive `hasdoc()`'s set
        // from `env.all_docs` internally: when this is a single-phase
        // build (env.all_docs never populated because the H2 read phase
        // was skipped), env.all_docs is empty even though `docnames` is
        // not, which previously made `hasdoc()` silently disagree between
        // the single-phase and two-phase paths for the exact same project.
        let real_theme =
            crate::theme_render::ThemeRenderer::new(env, outdir, &docnames, self.layout);
        if let Some(renderer) = &real_theme {
            let _ = std::fs::remove_file(outdir.join("_static/sphinxdocrs.css"));
            if let Ok(search_page) = renderer.render_search_page(env) {
                let search_path = match self.layout {
                    PathStyle::Flat | PathStyle::Single => outdir.join("search.html"),
                    PathStyle::Dir => outdir.join("search/index.html"),
                };
                if let Some(parent) = search_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(search_path, search_page.as_bytes())?;
            }
        }

        // Page metadata shared by every document (from conf.py).
        let meta = PageMeta {
            project: env.config.project(),
            docstitle: env.config.project(),
            copyright: env
                .config
                .get("project_copyright")
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default(),
            language: env.config.language(),
        };
        let viewcode_enabled = env
            .config
            .extensions()
            .iter()
            .any(|extension| extension == "sphinx.ext.viewcode");
        let highlight_language = env.config.highlight_language();
        let mut viewcode_modules = HashMap::new();

        for docname in &docnames {
            sanitize_docname(docname)?;
            let src_path = src_path_for_docname_with_suffixes(srcdir, docname, &env.config)?;
            // Prefer the doctree persisted by the H2 read phase
            // (`BuildEnvironment::read_all`) so we never parse a document's
            // RST source twice. Builds that skip the read phase (e.g. older
            // callers / tests invoking `build_all` directly) fall back to
            // parsing from source here, keeping output byte-identical
            // either way.
            let mut tree = match env.get_and_resolve_doctree(docname) {
                Ok(tree) => tree,
                Err(_) => {
                    let source = crate::environment::read_source_file(
                        &src_path,
                        &env.config.source_encoding(),
                    )
                    .map_err(|e| {
                        BuildError::Other(format!("failed to read {}: {e}", src_path.display()))
                    })?;
                    env.parse_source(docname, &source)?
                }
            };
            // Keep the resolution call as an idempotent compatibility fallback
            // for callers that bypass `read_all`; normal builds already have
            // persisted references from the post-read phase.
            env.resolve_xref_nodes_with_builder(&mut tree, docname, self);
            // Expand `.. toctree::` placeholders into their real
            // caption + nested bullet-list-of-links subtree (see
            // `BuildEnvironment::resolve_toctree_nodes`).
            env.resolve_toctree_nodes_with_builder(&mut tree, docname, self);
            if viewcode_enabled {
                self.attach_viewcode_links(env, &mut tree, docname, &mut viewcode_modules);
            }
            let image_prefix =
                crate::util_osutil::relative_uri(&self.get_target_uri(docname), "_images");
            copy_image_assets(&mut tree, srcdir, outdir, docname, &image_prefix)?;
            match &real_theme {
                Some(renderer) => {
                    self.build_doc_real_themed_from_tree(
                        env, docname, &tree, outdir, &meta, renderer,
                    )?;
                }
                None => {
                    self.build_doc_themed_from_tree(docname, &tree, outdir, &meta)?;
                }
            }
            // Copy source to _sources/{docname}.rst.txt when enabled, matching
            // StandaloneHTMLBuilder's html_copy_source setting.
            if env.config.html_copy_source() {
                copy_source_file(&src_path, docname, outdir)?;
            }
            result.written += 1;
        }

        for (module_name, module) in &viewcode_modules {
            let page_docname = format!("_modules/{}", module_name.replace('.', "/"));
            let page = self.render_viewcode_page(
                &page_docname,
                module_name,
                module,
                &highlight_language,
                env,
                real_theme.as_ref(),
                &meta,
            );
            self.write_page(&page_docname, &page, outdir)?;
        }
        if !viewcode_modules.is_empty() {
            let index_docname = "_modules/index";
            let index_uri = self.get_target_uri(index_docname);
            let mut modules = viewcode_modules.keys().cloned().collect::<Vec<_>>();
            modules.sort();
            let mut body = String::from("<h1>All modules for which code is available</h1>\n<ul>\n");
            for module_name in modules {
                let module_docname = format!("_modules/{}", module_name.replace('.', "/"));
                let href = crate::util_osutil::relative_uri(
                    &index_uri,
                    &self.get_target_uri(&module_docname),
                );
                body.push_str(&format!(
                    "<li><a href=\"{}\">{}</a></li>\n",
                    crate::util_strypes::html_escape_text(&href),
                    crate::util_strypes::html_escape_text(&module_name)
                ));
            }
            body.push_str("</ul>\n");
            let page =
                Self::render_embedded_or_wrap(index_docname, "Overview: module code", &body, &meta);
            self.write_page(index_docname, &page, outdir)?;
        }

        // genindex.html / py-modindex.html (H5e): real pages built from
        // `env.indexentries`/`env.py_domain` via `crate::genindex`, rather
        // than the placeholder stub `write_static_files` used to write
        // unconditionally.
        if env.config.html_use_index() {
            let genindex_buckets = crate::genindex::build_genindex(env);
            let page = if let Some(renderer) = &real_theme {
                match renderer.render_genindex_page(env, &genindex_buckets) {
                    Ok(html) => html,
                    Err(error) => {
                        eprintln!(
                            "Warning: real theme render failed for \"genindex\": {error}; using embedded fallback"
                        );
                        self.render_genindex_page(&genindex_buckets, &meta)
                    }
                }
            } else {
                self.render_genindex_page(&genindex_buckets, &meta)
            };
            self.write_page("genindex", &page, outdir)?;
        }
        if env.config.html_domain_indices() {
            let modindex_buckets = crate::genindex::build_modindex(env);
            if !modindex_buckets.is_empty() {
                self.write_page(
                    "py-modindex",
                    &self.render_modindex_page(&modindex_buckets, &meta),
                    outdir,
                )?;
            }
        }

        // Generate the JS search index (searchindex.js) over all built docs,
        // including any domain objects/index-entries the read phase noted.
        if let Err(e) =
            crate::search::SearchIndex::build_and_write_with_env(env, srcdir, outdir, &docnames)
        {
            eprintln!("Warning: failed to write searchindex.js: {e}");
        }

        write_objects_inventory(self, env, outdir, &docnames)?;

        Ok(result)
    }
}

// ── helpers ───────────────────────────────────────────────────────────────────

/// Validate a docname, returning `Err` if any component is `..`, empty, or
/// begins with `/` (which would escape the intended directory).
///
/// This guards against path-traversal attacks when docnames are derived from
/// untrusted sources (e.g. `env.all_docs` populated from user input).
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

impl HtmlBuilder {
    fn attach_viewcode_links(
        &self,
        env: &BuildEnvironment,
        tree: &mut Doctree,
        docname: &str,
        modules: &mut HashMap<String, ViewCodeModule>,
    ) {
        use crate::builders::Builder as _;
        use crate::util_osutil::relative_uri;

        let source_uri = self.get_target_uri(docname);
        for node_id in 0..tree.nodes_len() {
            let (ids, source_link) = match &tree.node(node_id).kind {
                NodeKind::ObjectDescription {
                    classes,
                    ids,
                    source_link,
                    ..
                } if classes.split_whitespace().any(|class| class == "py") => {
                    (ids.clone(), source_link.clone())
                }
                _ => continue,
            };
            if ids.is_empty() || source_link.is_some() {
                continue;
            }

            let components = ids.split('.').collect::<Vec<_>>();
            let Some((module_name, object_name, source_path)) =
                (1..components.len()).rev().find_map(|count| {
                    let module_name = components[..count].join(".");
                    env.resolve_python_module(&module_name)
                        .map(|path| (module_name, components[count..].join("."), path))
                })
            else {
                continue;
            };

            if !modules.contains_key(&module_name) {
                let Ok((source, tags)) =
                    crate::autodoc_runtime::analyze_python_source_file(&module_name, &source_path)
                else {
                    continue;
                };
                if !tags.contains_key(&object_name) {
                    continue;
                }
                modules.insert(
                    module_name.clone(),
                    ViewCodeModule {
                        source,
                        tags,
                        used: HashMap::new(),
                    },
                );
            }
            let module = modules
                .get_mut(&module_name)
                .expect("module inserted above");
            if !module.tags.contains_key(&object_name) {
                continue;
            }
            let page_docname = format!("_modules/{}", module_name.replace('.', "/"));
            let target_uri = self.get_target_uri(&page_docname);
            let href = relative_uri(&source_uri, &target_uri);
            let href = format!("{href}#{object_name}");
            module
                .used
                .insert(object_name, (docname.to_string(), ids.clone()));
            if let NodeKind::ObjectDescription { source_link, .. } =
                &mut tree.node_mut(node_id).kind
            {
                *source_link = Some(href);
            }
        }
    }

    fn render_viewcode_page(
        &self,
        page_docname: &str,
        module_name: &str,
        module: &ViewCodeModule,
        highlight_language: &str,
        env: &BuildEnvironment,
        real_theme: Option<&crate::theme_render::ThemeRenderer>,
        meta: &PageMeta,
    ) -> String {
        use crate::builders::Builder as _;
        use crate::util_osutil::relative_uri;

        let mut starts: HashMap<usize, Vec<(&str, usize)>> = HashMap::new();
        let mut ends: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for name in module.used.keys() {
            let Some((_, start, end)) = module.tags.get(name) else {
                continue;
            };
            starts.entry(*start).or_default().push((name, *end));
            ends.entry(*end).or_default().push(name);
        }
        for tags in starts.values_mut() {
            tags.sort_by_key(|(_, end)| std::cmp::Reverse(*end));
        }

        let lexer = if highlight_language == "none" {
            "text"
        } else {
            "python"
        };
        let highlighted = pygmentsrs::highlight_with_backend(
            &module.source,
            lexer,
            "html",
            pygmentsrs::Backend::Python,
        )
        .or_else(|| pygmentsrs::highlight(&module.source, lexer, "html"))
        .unwrap_or_else(|| {
            format!(
                "<div class=\"highlight\"><pre>{}</pre></div>\n",
                crate::util_strypes::html_escape_text(&module.source)
            )
        });
        let mut lines = highlighted.lines().map(str::to_owned).collect::<Vec<_>>();
        if let Some(first_line) = lines.first().cloned()
            && let Some((before_pre, after_pre)) = first_line.split_once("<pre>")
        {
            lines[0] = format!("{before_pre}<pre>");
            lines.insert(1, after_pre.to_string());
        }
        let max_index = lines.len().saturating_sub(1);
        for (line_number, tags) in &starts {
            let index = *line_number;
            if index >= lines.len() {
                continue;
            }
            let mut prefix = String::new();
            for (name, _) in tags {
                let (docname, anchor) = &module.used[*name];
                let back_uri = relative_uri(
                    &self.get_target_uri(page_docname),
                    &self.get_target_uri(docname),
                );
                let back_href = format!(
                    "{back_uri}#{}",
                    crate::util_strypes::html_escape_text(anchor)
                );
                let id = crate::util_strypes::html_escape_text(name);
                prefix.push_str(&format!(
                    "<div class=\"viewcode-block\" id=\"{id}\">\n<a class=\"viewcode-back\" href=\"{back_href}\">[docs]</a>\n"
                ));
            }
            lines[index].insert_str(0, &prefix);
        }
        for (line_number, tags) in &ends {
            let index = (*line_number).min(max_index);
            for _ in tags {
                lines[index].push_str("</div>\n");
            }
        }
        let body = format!(
            "<h1>Source code for {}</h1>\n{}\n",
            crate::util_strypes::html_escape_text(module_name),
            lines.join("\n")
        );
        let title = format!("Source code for {module_name}");
        if let Some(renderer) = real_theme {
            match renderer.render_page(env, page_docname, module_name, &body, "", None) {
                Ok(page) => page,
                Err(error) => {
                    eprintln!(
                        "Warning: real theme render failed for {page_docname:?}: {error}; using embedded fallback"
                    );
                    Self::render_embedded_or_wrap(page_docname, &title, &body, meta)
                }
            }
        } else {
            Self::render_embedded_or_wrap(page_docname, &title, &body, meta)
        }
    }
}

// ── static file helpers ─────────────────────────────────────────────────────

/// Minimal embedded CSS for sphinxdocrs pages.
///
/// This gives the output a usable appearance without the full Jinja2
/// theme pipeline.  The selector names mirror Sphinx's default theme
/// so a future theme upgrade is a drop-in replacement.
const MINIMAL_CSS: &str = r#"/* sphinxdocrs minimal stylesheet */
body { font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
       max-width: 900px; margin: 0 auto; padding: 1em 2em; line-height: 1.6;
       color: #333; background: #fff; }
h1, h2, h3, h4 { color: #1a1a2e; }
a { color: #0057a8; text-decoration: none; }
a:hover { text-decoration: underline; }
pre, code { background: #f5f5f5; border-radius: 3px;
            font-family: 'SFMono-Regular', Consolas, 'Liberation Mono', Menlo, monospace; }
pre { padding: 0.8em; overflow-x: auto; }
code { padding: 0.1em 0.3em; }
.highlight pre { margin: 0; }
table { border-collapse: collapse; width: 100%; }
td, th { border: 1px solid #ccc; padding: 0.4em 0.6em; }
th { background: #f0f0f0; }
.note, .warning, .tip, .caution {
  border-left: 4px solid #0057a8; padding: 0.5em 1em; margin: 1em 0;
  background: #f0f7ff; }
.warning { border-color: #e0a000; background: #fffbe0; }
"#;

/// Write static assets into `outdir/_static/` and top-level build artefacts.
///
/// Currently emits:
/// - `.buildinfo` — sphinx build fingerprint (mirrors StandaloneHTMLBuilder)
/// - `_static/sphinxdocrs.css` — minimal embedded stylesheet
/// - `objects.inv` — empty intersphinx inventory stub
/// - `search.html` — minimal search-page stub
///
/// `genindex.html`/`py-modindex.html` are written separately by
/// [`Builder::build_all`] (via [`HtmlBuilder::render_genindex_page`]/
/// [`HtmlBuilder::render_modindex_page`]), since they need `env` data
/// unavailable here.
///
/// These are the minimum set needed so that HTML pages render usably and
/// parity-checking tools do not flag absent mandatory files.
pub(crate) fn write_static_files(
    outdir: &Path,
    path_style: PathStyle,
    include_search: bool,
) -> Result<(), BuildError> {
    let static_dir = outdir.join("_static");
    std::fs::create_dir_all(&static_dir)?;
    std::fs::write(static_dir.join("sphinxdocrs.css"), MINIMAL_CSS.as_bytes())?;
    let pygments_css = pygmentsrs::formatters::html::css_style_defs(".highlight");
    std::fs::write(static_dir.join("pygments.css"), pygments_css.as_bytes())?;
    // Jinja2 theme stylesheet (referenced by the theme's layout.html).
    std::fs::write(
        static_dir.join("basic.css"),
        crate::theme::THEME_CSS.as_bytes(),
    )?;

    // .buildinfo — sphinx build fingerprint written by StandaloneHTMLBuilder.
    let buildinfo = "# Sphinx build info version 1\n\
                     # This file records the configuration used when building these files. When it is not found, a full rebuild will be done.\n\
                     config: sphinxdocrs\n\
                     tags: head\n";
    std::fs::write(outdir.join(".buildinfo"), buildinfo.as_bytes())?;

    // objects.inv — Sphinx intersphinx inventory (version 2 header only).
    // Real entries are added by the domain pipeline (deferred).
    let inv = "# Sphinx inventory version 2\n\
               # Project: sphinxdocrs\n\
               # Version: \n\
               # The remainder of this file is compressed using zlib.\n";
    let inv_path = outdir.join("objects.inv");
    if !inv_path.exists() {
        std::fs::write(&inv_path, inv.as_bytes())?;
    }

    // search.html — minimal search page stub (mirrors StandaloneHTMLBuilder).
    if include_search {
        let search = HtmlBuilder::wrap_page(
            "Search",
            "<p><em>Search not yet implemented by the native builder.</em></p>",
            "",
        );
        let search_path = match path_style {
            PathStyle::Flat | PathStyle::Single => outdir.join("search.html"),
            PathStyle::Dir => outdir.join("search/index.html"),
        };
        if let Some(parent) = search_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if !search_path.exists() {
            std::fs::write(&search_path, search.as_bytes())?;
        }
    }

    Ok(())
}

pub(crate) fn write_objects_inventory<B: Builder>(
    builder: &B,
    env: &BuildEnvironment,
    outdir: &Path,
    docnames: &[String],
) -> Result<(), BuildError> {
    let mut entries = env
        .domain_objects()
        .into_iter()
        .map(|(domain, object)| crate::intersphinx::InventoryEntry {
            name: object.name.clone(),
            item_type: format!("{domain}:{}", object.obj_type),
            priority: 0,
            uri: {
                let target = inventory_target_uri(builder, &object.docname);
                if object.anchor.is_empty() {
                    target
                } else {
                    format!("{target}#{}", object.anchor)
                }
            },
            display_name: object.name,
        })
        .collect::<Vec<_>>();
    for (name, target, display_name) in [
        ("genindex", "genindex", "Index"),
        ("modindex", "py-modindex", "Module Index"),
        ("py-modindex", "py-modindex", "Python Module Index"),
        ("search", "search", "Search Page"),
    ] {
        entries.push(crate::intersphinx::InventoryEntry {
            name: name.to_string(),
            item_type: "std:label".to_string(),
            priority: -1,
            uri: builder.get_target_uri(target),
            display_name: display_name.to_string(),
        });
    }
    for docname in docnames {
        entries.push(crate::intersphinx::InventoryEntry {
            name: docname.clone(),
            item_type: "std:doc".to_string(),
            priority: -1,
            uri: inventory_target_uri(builder, docname),
            display_name: env.titles.get(docname).cloned().unwrap_or_default(),
        });
    }
    entries.sort_by(|left, right| {
        (&left.name, &left.item_type, &left.uri).cmp(&(&right.name, &right.item_type, &right.uri))
    });
    let content =
        crate::intersphinx::dumps(&env.config.project(), &env.config.version(), &entries)?;
    std::fs::write(outdir.join("objects.inv"), content)?;
    Ok(())
}

fn inventory_target_uri(builder: &impl Builder, docname: &str) -> String {
    if builder.name() == "singlehtml" {
        format!("#document-{docname}")
    } else {
        builder.get_target_uri(docname)
    }
}

/// Copy every directory listed in `html_static_path` into `outdir/_static/`.
///
/// Mirrors `StandaloneHTMLBuilder.copy_static_files` for the user-provided
/// static path.  Each configured directory is resolved relative to `srcdir`;
/// its **contents** (not the directory itself) are copied into `_static/`,
/// matching Sphinx.  Missing directories are skipped with a warning.
///
/// Theme-provided assets (alabaster.css, doctools.js, …) are **not** produced
/// because the Jinja2 theme pipeline is not ported — only user files are copied.
pub(crate) fn copy_html_static_path(
    srcdir: &Path,
    outdir: &Path,
    config: &SphinxConfig,
) -> Result<(), BuildError> {
    let static_out = outdir.join("_static");
    for entry in config.html_static_path() {
        let src_dir = srcdir.join(&entry);
        if !src_dir.is_dir() {
            eprintln!(
                "Warning: html_static_path entry {:?} does not exist",
                src_dir.display()
            );
            continue;
        }
        std::fs::create_dir_all(&static_out)?;
        copy_dir_contents(&src_dir, &static_out)?;
    }
    Ok(())
}

/// Recursively copy the *contents* of `src` into `dst`.
///
/// Files whose names begin with `.` are skipped (matching Sphinx's exclusion
/// of dotfiles from static-path copies).
fn copy_dir_contents(src: &Path, dst: &Path) -> Result<(), BuildError> {
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        // Skip dotfiles / dot-directories (e.g. `.gitignore`, `.svn`).
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if from.is_dir() {
            std::fs::create_dir_all(&to)?;
            copy_dir_contents(&from, &to)?;
        } else {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&from, &to).map_err(|e| {
                BuildError::Other(format!(
                    "failed to copy static file {} → {}: {e}",
                    from.display(),
                    to.display()
                ))
            })?;
        }
    }
    Ok(())
}

/// Copy local image directive sources to Sphinx's shared `_images` directory
/// and rewrite their doctree URIs to the emitted asset path.
pub(crate) fn copy_image_assets(
    tree: &mut Doctree,
    srcdir: &Path,
    outdir: &Path,
    docname: &str,
    image_prefix: &str,
) -> Result<(), BuildError> {
    let source_dir = docname
        .rsplit_once('/')
        .map(|(parent, _)| srcdir.join(parent))
        .unwrap_or_else(|| srcdir.to_path_buf());
    let image_dir = outdir.join("_images");
    let mut images = Vec::new();
    for id in 0..tree.nodes_len() {
        let NodeKind::Image { uri, .. } = &tree.node(id).kind else {
            continue;
        };
        if uri.starts_with("#")
            || uri.contains("://")
            || uri.starts_with("data:")
            || uri.starts_with("_images/")
        {
            continue;
        }
        images.push((id, uri.clone()));
    }

    for (id, uri) in images {
        let relative = uri.trim_start_matches('/');
        let source = if relative.starts_with("_static/") {
            srcdir.join(relative)
        } else {
            source_dir.join(relative)
        };
        let Some(filename) = Path::new(relative).file_name() else {
            continue;
        };
        if !source.is_file() {
            continue;
        }
        std::fs::create_dir_all(&image_dir)?;
        let destination = image_dir.join(filename);
        std::fs::copy(&source, &destination).map_err(|e| {
            BuildError::Other(format!(
                "failed to copy image {} -> {}: {e}",
                source.display(),
                destination.display()
            ))
        })?;
        let (alt, width, height, classes) = match &tree.node(id).kind {
            NodeKind::Image {
                alt,
                width,
                height,
                classes,
                ..
            } => (alt.clone(), width.clone(), height.clone(), classes.clone()),
            _ => continue,
        };
        tree.node_mut(id).kind = NodeKind::Image {
            uri: format!("{image_prefix}/{}", filename.to_string_lossy()),
            alt,
            width,
            height,
            classes,
        };
    }
    Ok(())
}

/// Copy `src_path` to `outdir/_sources/{docname}.rst.txt`.
///
/// Mirrors `StandaloneHTMLBuilder._get_source_suffix` / the source-copy step.
/// The `.txt` extension is used by Python sphinx so browsers serve the files
/// as plain text rather than triggering a download.
fn copy_source_file(src_path: &Path, docname: &str, outdir: &Path) -> Result<(), BuildError> {
    // Determine the original extension (default ".rst").
    let ext = src_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("rst");
    // Output path: _sources/{docname}.{ext}.txt
    // (docname may contain '/' → collect into PathBuf sub-dirs)
    let rel: PathBuf = format!("{docname}.{ext}.txt").split('/').collect();
    let dest = outdir.join("_sources").join(rel);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(src_path, &dest).map_err(|e| {
        BuildError::Other(format!(
            "failed to copy source {} → {}: {e}",
            src_path.display(),
            dest.display()
        ))
    })?;
    Ok(())
}

/// Walk `srcdir` and return all configured-source docnames (relative, no
/// extension), `/`-separated. Public for use by other builders.
pub fn discover_docnames_pub(srcdir: &Path, config: &SphinxConfig) -> Vec<String> {
    discover_docnames(srcdir, config)
}

/// Walk `srcdir` and return all `.rst` docnames (relative, no extension,
/// `/`-separated). Public for callers that intentionally use the default
/// source suffix.
pub fn discover_rst_docnames_pub(srcdir: &Path) -> Vec<String> {
    let mut docnames = Vec::new();
    collect_docnames(srcdir, srcdir, &[".rst".to_string()], &mut docnames);
    docnames.sort();
    docnames
}

fn discover_docnames(srcdir: &Path, config: &SphinxConfig) -> Vec<String> {
    let mut suffixes: Vec<String> = config.source_suffix().into_keys().collect();
    suffixes.sort_by_key(|suffix| (std::cmp::Reverse(suffix.len()), suffix.clone()));
    let mut docnames = Vec::new();
    collect_docnames(srcdir, srcdir, &suffixes, &mut docnames);
    docnames.sort();
    docnames
}

fn collect_docnames(root: &Path, dir: &Path, suffixes: &[String], out: &mut Vec<String>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_docnames(root, &path, suffixes, out);
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                let s = rel.to_string_lossy();
                if let Some(suffix) = suffixes.iter().find(|suffix| s.ends_with(suffix.as_str())) {
                    let docname = s.strip_suffix(suffix).unwrap_or(&s).replace('\\', "/");
                    out.push(docname);
                }
            }
        }
    }
}

// /// Return the `.rst` source path for a docname.
// ///
// /// NOTE: We must not use `Path::with_extension` here because it strips the
// /// *last* component's existing extension first.  A docname like `changes/0.1`
// /// would become `changes/0.rst` instead of `changes/0.1.rst`.
// ///
// /// # Panics
// /// Callers must have already validated `docname` with [`sanitize_docname`].
// fn src_path_for_docname(srcdir: &Path, docname: &str) -> PathBuf {
//     // Append `.rst` as a string — do NOT use Path::with_extension which
//     // would replace an existing extension component (e.g. "changes/0.1" →
//     // "changes/0.rst" instead of "changes/0.1.rst").
//     let rel: PathBuf = docname.split('/').collect::<PathBuf>();
//     let rel_str = rel.display().to_string();

//     // Only add .rst if it's not already there
//     let path_str = if rel_str.ends_with(".rst") {
//         rel_str
//     } else {
//         format!("{}.rst", rel_str)
//     };

//     srcdir.join(path_str)
// }

/// Return the source path for a docname, trying multiple suffixes in order.
///
/// Given a config with `source_suffix` mapping (e.g., `{".rst": "restructuredtext",
/// ".md": "markdown", ".myst.md": "myst"}`), this function tries each suffix in the
/// order they appear in the config. If a file exists with any of the suffixes, returns
/// that path. Otherwise returns an error.
///
/// # Errors
/// Returns `BuildError` if no source file exists with any configured suffix, or if
/// the config has no suffixes defined.
///
/// # Panics
/// Callers must have already validated `docname` with [`sanitize_docname`].
pub(crate) fn src_path_for_docname_with_suffixes(
    srcdir: &Path,
    docname: &str,
    config: &SphinxConfig,
) -> Result<PathBuf, BuildError> {
    let rel: PathBuf = docname.split('/').collect::<PathBuf>();
    let rel_str = rel.display().to_string();

    let source_suffix = config.source_suffix();

    // If docname already has an extension, just use it as-is
    for ext in source_suffix.keys() {
        if rel_str.ends_with(ext) {
            return Ok(srcdir.join(&rel_str));
        }
    }

    // Try each suffix in order; return the first that exists
    for ext in source_suffix.keys() {
        let path_str = format!("{}{}", rel_str, ext);
        let path = srcdir.join(&path_str);
        if path.exists() {
            return Ok(path);
        }
    }

    // No file found with any configured suffix
    if source_suffix.is_empty() {
        Err(BuildError::Other(
            "no source suffixes configured in source_suffix".into(),
        ))
    } else {
        let suffixes = source_suffix
            .keys()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Err(BuildError::Other(format!(
            "source file for docname '{}' not found with any configured suffix: {}",
            docname, suffixes
        )))
    }
}

/// Percent-encode a path for use in a URL, preserving `/`.
fn percent_encode_path(s: &str) -> String {
    // Preserve unreserved chars + `/`; encode everything else.
    s.chars()
        .flat_map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '/') {
                vec![c]
            } else {
                c.to_string()
                    .bytes()
                    .flat_map(|b| vec!['%', hex_hi(b), hex_lo(b)])
                    .collect()
            }
        })
        .collect()
}

fn hex_hi(b: u8) -> char {
    hex_digit((b >> 4) & 0xF)
}
fn hex_lo(b: u8) -> char {
    hex_digit(b & 0xF)
}
fn hex_digit(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + n - 10) as char,
        _ => unreachable!(),
    }
}

// ── inline tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn builder() -> HtmlBuilder {
        HtmlBuilder::new()
    }

    #[test]
    fn wrap_page_handles_empty_and_escaped_project_titles() {
        let empty_project = HtmlBuilder::wrap_page("<Title>", "<p>Body</p>", "");
        assert!(empty_project.contains("<title>&lt;Title&gt;</title>"));
        assert!(empty_project.contains("<p>Body</p>"));

        let project = HtmlBuilder::wrap_page("Title", "Body", "Docs & More");
        assert!(project.contains("<title>Title &#8212; Docs &amp; More</title>"));
    }

    #[test]
    fn dir_style_target_and_static_files_cover_layout_variants() {
        let b = HtmlBuilder::new_dir_style();
        assert_eq!(b.get_target_uri("index"), "");
        assert_eq!(b.get_target_uri("guide/index"), "guide/");
        assert_eq!(b.get_target_uri("guide/intro"), "guide/intro/");

        let out = TempDir::new().unwrap();
        write_static_files(out.path(), PathStyle::Dir, true).unwrap();
        assert!(out.path().join("search/index.html").is_file());
        assert!(out.path().join("_static/basic.css").is_file());
        write_static_files(out.path(), PathStyle::Flat, false).unwrap();
        assert!(!out.path().join("search.html").exists());
    }

    // ── get_target_uri ────────────────────────────────────────────────────────

    #[test]
    fn get_target_uri_index() {
        assert_eq!(builder().get_target_uri("index"), "index.html");
    }

    #[test]
    fn get_target_uri_subdir() {
        assert_eq!(builder().get_target_uri("guide/intro"), "guide/intro.html");
    }

    #[test]
    fn get_target_uri_nested() {
        assert_eq!(
            builder().get_target_uri("api/module/foo"),
            "api/module/foo.html"
        );
    }

    #[test]
    fn html_output_layout_contract_covers_all_html_builders() {
        for (layout, name, page, uri, depth) in [
            (
                HtmlOutputLayout::Flat,
                "html",
                "guide/intro.html",
                "guide/intro.html",
                1,
            ),
            (
                HtmlOutputLayout::Dir,
                "dirhtml",
                "guide/intro/index.html",
                "guide/intro/",
                2,
            ),
            (
                HtmlOutputLayout::Single,
                "singlehtml",
                "index.html",
                "#document-guide/intro",
                0,
            ),
        ] {
            assert_eq!(layout.builder_name(), name);
            assert_eq!(layout.file_suffix(), ".html");
            assert_eq!(layout.link_suffix(), ".html");
            assert_eq!(layout.page_path("guide/intro"), PathBuf::from(page));
            assert_eq!(layout.target_uri("guide/intro", ".html"), uri);
            assert_eq!(layout.content_root_depth("guide/intro"), depth);
            assert_eq!(HtmlOutputLayout::for_builder_name(name), Some(layout));
        }
        assert_eq!(HtmlOutputLayout::for_builder_name("epub"), None);

        for layout in [
            HtmlOutputLayout::Flat,
            HtmlOutputLayout::Dir,
            HtmlOutputLayout::Single,
        ] {
            let guide_index_path = if layout == HtmlOutputLayout::Single {
                "index.html"
            } else {
                "guide/index.html"
            };
            assert_eq!(layout.page_path("index"), PathBuf::from("index.html"));
            assert_eq!(
                layout.page_path("guide/index"),
                PathBuf::from(guide_index_path)
            );
            assert_eq!(layout.content_root_depth("index"), 0);
        }
        assert_eq!(
            HtmlOutputLayout::Flat.target_uri("index", ".html"),
            "index.html"
        );
        assert_eq!(HtmlOutputLayout::Dir.target_uri("index", ".html"), "");
        assert_eq!(
            HtmlOutputLayout::Single.target_uri("guide/a b", ".html"),
            "#document-guide/a b"
        );
        for docname in ["search", "genindex", "py-modindex"] {
            assert_eq!(
                HtmlOutputLayout::Flat.page_path(docname),
                PathBuf::from(format!("{docname}.html"))
            );
            assert_eq!(
                HtmlOutputLayout::Flat.target_uri(docname, ".html"),
                format!("{docname}.html")
            );
            assert_eq!(
                HtmlOutputLayout::Dir.page_path(docname),
                PathBuf::from(format!("{docname}/index.html"))
            );
            assert_eq!(
                HtmlOutputLayout::Dir.target_uri(docname, ".html"),
                format!("{docname}/")
            );
        }
    }

    // ── build_doc ─────────────────────────────────────────────────────────────

    #[test]
    fn build_doc_creates_file() {
        let tmp = TempDir::new().unwrap();
        let b = builder();
        b.build_doc(
            "index",
            "Hello World\n===========\n\nA paragraph.\n",
            tmp.path(),
        )
        .unwrap();
        let out = tmp.path().join("index.html");
        assert!(out.exists(), "output file should exist");
        let contents = std::fs::read_to_string(out).unwrap();
        assert!(contents.contains("<!DOCTYPE html>"));
        assert!(contents.contains("Hello World") || contents.contains("paragraph"));
    }

    #[test]
    fn build_doc_creates_subdirs() {
        let tmp = TempDir::new().unwrap();
        let b = builder();
        b.build_doc("guide/intro", "Intro\n=====\n\nContent.\n", tmp.path())
            .unwrap();
        let out = tmp.path().join("guide").join("intro.html");
        assert!(out.exists(), "subdirectory output should be created");
    }

    #[test]
    fn build_doc_output_is_html5() {
        let tmp = TempDir::new().unwrap();
        let b = builder();
        b.build_doc("test", "Test\n====\n\nParagraph.\n", tmp.path())
            .unwrap();
        let contents = std::fs::read_to_string(tmp.path().join("test.html")).unwrap();
        assert!(contents.contains("<!DOCTYPE html>"));
        assert!(contents.contains("<html"));
        assert!(contents.contains("</html>"));
    }

    #[test]
    fn build_doc_contains_body_content() {
        let tmp = TempDir::new().unwrap();
        let b = builder();
        let rst = "Intro\n=====\n\nThis is a **bold** word and an *italic* one.\n";
        b.build_doc("intro", rst, tmp.path()).unwrap();
        let contents = std::fs::read_to_string(tmp.path().join("intro.html")).unwrap();
        // RST bold → <strong>, italic → <em>
        assert!(contents.contains("<strong>") || contents.contains("bold"));
    }

    #[test]
    fn build_doc_lists_rendered() {
        let tmp = TempDir::new().unwrap();
        let b = builder();
        let rst = "Items\n=====\n\n- one\n- two\n- three\n";
        b.build_doc("items", rst, tmp.path()).unwrap();
        let contents = std::fs::read_to_string(tmp.path().join("items.html")).unwrap();
        assert!(contents.contains("<ul>") || contents.contains("one"));
    }

    // ── build_all ─────────────────────────────────────────────────────────────

    #[test]
    fn build_all_empty_srcdir() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        let config = crate::config::SphinxConfig::new_defaults();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env =
            crate::environment::BuildEnvironment::new(config, project, src.path(), out.path());
        let b = builder();
        let result = b.build_all(src.path(), out.path(), &env).unwrap();
        assert_eq!(result.written, 0);
    }

    #[test]
    fn build_all_discovers_rst_files() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        // Write two .rst files.
        std::fs::write(src.path().join("index.rst"), "Index\n=====\n\nWelcome.\n").unwrap();
        std::fs::write(src.path().join("about.rst"), "About\n=====\n\nInfo.\n").unwrap();

        let config = crate::config::SphinxConfig::new_defaults();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env =
            crate::environment::BuildEnvironment::new(config, project, src.path(), out.path());

        let b = builder();
        let result = b.build_all(src.path(), out.path(), &env).unwrap();
        assert_eq!(result.written, 2);
        assert!(out.path().join("index.html").exists());
        assert!(out.path().join("about.html").exists());
    }

    #[test]
    fn build_all_with_subdirectory() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::create_dir(src.path().join("guide")).unwrap();
        std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();
        std::fs::write(src.path().join("guide").join("intro.rst"), "Intro\n=====\n").unwrap();

        let config = crate::config::SphinxConfig::new_defaults();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env =
            crate::environment::BuildEnvironment::new(config, project, src.path(), out.path());

        let b = builder();
        let result = b.build_all(src.path(), out.path(), &env).unwrap();
        assert_eq!(result.written, 2);
        assert!(out.path().join("index.html").exists());
        assert!(out.path().join("guide").join("intro.html").exists());
    }

    #[test]
    fn build_all_respects_html_copy_source() {
        use crate::config::{ConfigVal, SphinxConfig};

        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Home\n====\n\nText.\n").unwrap();

        let mut raw = std::collections::HashMap::new();
        raw.insert("html_copy_source".into(), ConfigVal::Bool(false));
        raw.insert("html_use_index".into(), ConfigVal::Bool(false));
        raw.insert("html_domain_indices".into(), ConfigVal::List(vec![]));
        let config = SphinxConfig::new(raw, std::collections::HashMap::new());
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env =
            crate::environment::BuildEnvironment::new(config, project, src.path(), out.path());

        builder().build_all(src.path(), out.path(), &env).unwrap();

        assert!(out.path().join("index.html").exists());
        assert!(!out.path().join("_sources").exists());
        assert!(!out.path().join("genindex.html").exists());
        assert!(!out.path().join("py-modindex.html").exists());
    }

    #[test]
    fn build_all_copies_html_static_path_and_writes_searchindex() {
        use crate::config::{ConfigVal, SphinxConfig};
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(
            src.path().join("index.rst"),
            "Home\n====\n\nWidget content.\n",
        )
        .unwrap();
        // User static files.
        std::fs::create_dir(src.path().join("_static")).unwrap();
        std::fs::write(src.path().join("_static").join("custom.css"), b"body{}").unwrap();
        std::fs::write(src.path().join("_static").join("app.js"), b"//js").unwrap();
        // A dotfile that must be skipped.
        std::fs::write(src.path().join("_static").join(".hidden"), b"x").unwrap();

        let mut raw = std::collections::HashMap::new();
        raw.insert(
            "html_static_path".into(),
            ConfigVal::List(vec![ConfigVal::Str("_static".into())]),
        );
        let config = SphinxConfig::new(raw, std::collections::HashMap::new());
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env =
            crate::environment::BuildEnvironment::new(config, project, src.path(), out.path());

        builder().build_all(src.path(), out.path(), &env).unwrap();

        // User static files copied.
        assert!(out.path().join("_static").join("custom.css").exists());
        assert!(out.path().join("_static").join("app.js").exists());
        // Dotfiles skipped.
        assert!(!out.path().join("_static").join(".hidden").exists());
        // searchindex.js written and valid.
        let si = std::fs::read_to_string(out.path().join("searchindex.js")).unwrap();
        assert!(si.starts_with("Search.setIndex("));
        assert!(si.contains("\"widget\"") || si.contains("\"content\""));
    }

    // ── render fragment ───────────────────────────────────────────────────────

    #[test]
    fn render_fragment_section_title() {
        let b = builder();
        let tree = docutilsrs::parse_rst_with_source("Hello\n=====\n\nWorld.\n", "test");
        let (_title, html) = b.render_fragment_from_tree("test", &tree);
        // html5 writer produces <section ...> and heading elements
        assert!(html.contains("Hello") || html.contains("section"));
    }

    #[test]
    fn render_fragment_empty_source() {
        let b = builder();
        let tree = docutilsrs::parse_rst_with_source("", "empty");
        let (_title, html) = b.render_fragment_from_tree("empty", &tree);
        // Empty source → empty or minimal output, no panic.
        let _ = html; // just ensure it doesn't panic
    }

    // ── helpers ───────────────────────────────────────────────────────────────

    #[test]
    fn percent_encode_plain_path() {
        assert_eq!(percent_encode_path("index"), "index");
    }

    #[test]
    fn percent_encode_path_with_slash() {
        assert_eq!(percent_encode_path("guide/intro"), "guide/intro");
    }

    #[test]
    fn html_escape_special_chars() {
        assert_eq!(
            html_escape_text("A & B < C > D \"E\""),
            "A &amp; B &lt; C &gt; D &quot;E&quot;"
        );
    }

    #[test]
    fn html_escape_plain_text() {
        assert_eq!(html_escape_text("Hello World"), "Hello World");
    }

    #[test]
    fn discover_rst_finds_files() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("a.rst"), "").unwrap();
        std::fs::write(tmp.path().join("b.txt"), "").unwrap(); // not rst
        let docs = discover_rst_docnames_pub(tmp.path());
        assert_eq!(docs, vec!["a"]);
    }

    // ── sanitize_docname ──────────────────────────────────────────────────────

    #[test]
    fn sanitize_docname_rejects_dotdot() {
        assert!(sanitize_docname("../etc/passwd").is_err());
        assert!(sanitize_docname("foo/../../etc").is_err());
    }

    #[test]
    fn sanitize_docname_rejects_empty() {
        assert!(sanitize_docname("").is_err());
    }

    #[test]
    fn sanitize_docname_rejects_double_slash() {
        assert!(sanitize_docname("foo//bar").is_err());
    }

    #[test]
    fn sanitize_docname_accepts_valid() {
        assert!(sanitize_docname("index").is_ok());
        assert!(sanitize_docname("guide/intro").is_ok());
        assert!(sanitize_docname("api/v1/ref").is_ok());
    }

    #[test]
    fn build_doc_rejects_path_traversal() {
        let tmp = TempDir::new().unwrap();
        let b = builder();
        let err = b.build_doc("../../evil", "x", tmp.path());
        assert!(err.is_err(), "path traversal docname must be rejected");
    }

    #[test]
    fn src_path_for_docname_with_suffixes_prefers_existing_file() {
        let tmp = TempDir::new().unwrap();

        // Create a .rst file
        std::fs::write(tmp.path().join("index.rst"), "").unwrap();

        // Mock a config with default suffixes
        let config = SphinxConfig::new_defaults();

        let path = src_path_for_docname_with_suffixes(tmp.path(), "index", &config)
            .expect("should find index.rst");

        assert!(path.ends_with("index.rst"));
    }

    #[test]
    fn src_path_for_docname_handles_already_extended_docname() {
        let tmp = TempDir::new().unwrap();

        // Create a file with extension already in the docname
        std::fs::write(tmp.path().join("index.rst"), "").unwrap();

        let config = SphinxConfig::new_defaults();

        let path = src_path_for_docname_with_suffixes(tmp.path(), "index.rst", &config)
            .expect("should find index.rst");

        // Should just use the docname as-is (not add another extension)
        assert!(path.ends_with("index.rst"));
        assert!(!path.ends_with("index.rst.rst"));
    }

    #[test]
    fn src_path_for_docname_with_suffixes_errors_on_missing_file() {
        let tmp = TempDir::new().unwrap();

        // Don't create any files
        let config = SphinxConfig::new_defaults();

        let result = src_path_for_docname_with_suffixes(tmp.path(), "missing", &config);

        assert!(result.is_err(), "should error when no source file exists");
    }

    // ── index_link ────────────────────────────────────────────────────────────

    #[test]
    fn index_link_without_anchor() {
        let link = builder().index_link("guide/intro", "");
        assert_eq!(link, "<a href=\"guide/intro.html\">guide/intro</a>");
    }

    #[test]
    fn index_link_with_anchor() {
        let link = builder().index_link("index", "term-1");
        assert_eq!(link, "<a href=\"index.html#term-1\">index</a>");
    }

    // ── render_genindex_page ──────────────────────────────────────────────────

    #[test]
    fn render_genindex_page_empty_buckets() {
        let html = builder().render_genindex_page(&[], &PageMeta::default());
        assert!(html.contains("<div class=\"genindex-jumpbox\">"));
        assert!(!html.contains("No index entries"));
    }

    #[test]
    fn render_genindex_page_simple_term_with_links() {
        let buckets = vec![(
            "A".to_string(),
            vec![GenIndexTerm {
                name: "apple".to_string(),
                links: vec![("fruit".to_string(), String::new())],
                subterms: vec![],
                see: None,
            }],
        )];
        let html = builder().render_genindex_page(&buckets, &PageMeta::default());
        assert!(html.contains("apple"));
        assert!(html.contains("fruit.html"));
        assert!(html.contains("<h2 id=\"A\">A</h2>"));
    }

    #[test]
    fn render_genindex_page_see_and_seealso_terms() {
        let buckets = vec![(
            "B".to_string(),
            vec![
                GenIndexTerm {
                    name: "banana".to_string(),
                    links: vec![],
                    subterms: vec![],
                    see: Some(("fruit".to_string(), false)),
                },
                GenIndexTerm {
                    name: "berry".to_string(),
                    links: vec![],
                    subterms: vec![],
                    see: Some(("fruit".to_string(), true)),
                },
            ],
        )];
        let html = builder().render_genindex_page(&buckets, &PageMeta::default());
        assert!(html.contains("(see fruit)"));
        assert!(html.contains("(see also fruit)"));
    }

    #[test]
    fn render_genindex_page_subterms_with_and_without_direct_links() {
        let buckets = vec![(
            "C".to_string(),
            vec![
                GenIndexTerm {
                    name: "cherry".to_string(),
                    links: vec![],
                    subterms: vec![(
                        "pie".to_string(),
                        vec![("desserts".to_string(), String::new())],
                    )],
                    see: None,
                },
                GenIndexTerm {
                    name: "citrus".to_string(),
                    links: vec![("fruit".to_string(), String::new())],
                    subterms: vec![(
                        "orange".to_string(),
                        vec![("fruit".to_string(), "orange".to_string())],
                    )],
                    see: None,
                },
            ],
        )];
        let html = builder().render_genindex_page(&buckets, &PageMeta::default());
        // No-direct-links term: name has no "(...)" summary before its subterm list.
        assert!(html.contains("cherry\n<ul>"));
        assert!(html.contains("pie: "));
        // Direct-links term: name is followed by "(links)" then its subterm list.
        assert!(html.contains("citrus ("));
        assert!(html.contains("orange: "));
        assert!(html.contains("fruit.html#orange"));
    }

    // ── render_modindex_page ──────────────────────────────────────────────────

    #[test]
    fn render_modindex_page_empty_buckets() {
        let html = builder().render_modindex_page(&[], &PageMeta::default());
        assert!(html.contains("No modules recorded"));
    }

    #[test]
    fn render_modindex_page_with_modules() {
        let buckets = vec![(
            "M".to_string(),
            vec![ModIndexEntry {
                name: "mypkg.mod".to_string(),
                docname: "api/mypkg".to_string(),
                anchor: "module-mypkg.mod".to_string(),
            }],
        )];
        let html = builder().render_modindex_page(&buckets, &PageMeta::default());
        assert!(html.contains("<code>mypkg.mod</code>"));
        assert!(html.contains("api/mypkg.html#module-mypkg.mod"));
        assert!(html.contains("<strong>M</strong>"));
    }

    // ── build_all: genindex/modindex integration ──────────────────────────────

    #[test]
    fn build_all_writes_genindex_page_by_default() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Home\n====\n\nText.\n").unwrap();
        let config = crate::config::SphinxConfig::new_defaults();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env =
            crate::environment::BuildEnvironment::new(config, project, src.path(), out.path());
        builder().build_all(src.path(), out.path(), &env).unwrap();
        assert!(out.path().join("genindex.html").exists());
    }

    #[test]
    fn build_all_skips_modindex_page_when_no_modules_recorded() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Home\n====\n\nText.\n").unwrap();
        let config = crate::config::SphinxConfig::new_defaults();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env =
            crate::environment::BuildEnvironment::new(config, project, src.path(), out.path());
        builder().build_all(src.path(), out.path(), &env).unwrap();
        // html_domain_indices defaults to enabled, but no Python modules
        // were recorded, so the (empty) modindex page must be skipped.
        assert!(!out.path().join("py-modindex.html").exists());
    }

    // ── document_title fallback (no single top-level title promoted) ────────

    #[test]
    fn render_fragment_falls_back_to_first_section_title_when_multiple_top_level_sections() {
        let b = builder();
        let source = ".. note::\n\n   Not a section.\n\nSection One\n===========\n\nBody.\n\nSection Two\n===========\n\nMore.\n";
        let tree = docutilsrs::parse_rst_with_source(source, "multi");
        let (title, _html) = b.render_fragment_from_tree("multi", &tree);
        assert_eq!(title, "Section One");
    }

    // ── trait-method plumbing ─────────────────────────────────────────────────

    #[test]
    fn default_builder_matches_new() {
        let b = HtmlBuilder::default();
        assert_eq!(b.name(), "html");
        assert_eq!(b.format(), "html");
        assert_eq!(b.out_suffix(), ".html");
    }

    #[test]
    fn write_doc_renders_persisted_doctree() {
        let tmp = TempDir::new().unwrap();
        let b = builder();
        let tree = docutilsrs::parse_rst_with_source("Title\n=====\n\nBody.\n", "index");
        b.write_doc("index", &tree, tmp.path()).unwrap();
        assert!(tmp.path().join("index.html").exists());
    }

    // ── copy_html_static_path / copy_dir_contents ─────────────────────────────

    #[test]
    fn copy_html_static_path_warns_and_skips_missing_directory() {
        use crate::config::{ConfigVal, SphinxConfig};
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        let mut raw = std::collections::HashMap::new();
        raw.insert(
            "html_static_path".into(),
            ConfigVal::List(vec![ConfigVal::Str("does-not-exist".into())]),
        );
        let config = SphinxConfig::new(raw, std::collections::HashMap::new());
        // Must not error even though the configured directory is missing.
        copy_html_static_path(src.path(), out.path(), &config).unwrap();
        assert!(!out.path().join("_static").exists());
    }

    #[test]
    fn copy_dir_contents_recurses_into_nested_directories() {
        let src = TempDir::new().unwrap();
        let dst = TempDir::new().unwrap();
        std::fs::create_dir_all(src.path().join("nested")).unwrap();
        std::fs::write(src.path().join("nested").join("deep.txt"), b"x").unwrap();
        copy_dir_contents(src.path(), dst.path()).unwrap();
        assert!(dst.path().join("nested").join("deep.txt").exists());
    }

    // ── copy_source_file ───────────────────────────────────────────────────────

    #[test]
    fn copy_source_file_errors_when_source_missing() {
        let tmp = TempDir::new().unwrap();
        let err = copy_source_file(&tmp.path().join("missing.rst"), "missing", tmp.path());
        assert!(err.is_err());
    }

    #[test]
    fn copy_source_file_defaults_extension_when_source_has_none() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        let src_path = src.path().join("noext");
        std::fs::write(&src_path, b"content").unwrap();
        copy_source_file(&src_path, "noext", out.path()).unwrap();
        assert!(out.path().join("_sources").join("noext.rst.txt").exists());
    }

    // ── collect_docnames / discover_docnames_pub ──────────────────────────────

    #[test]
    fn discover_docnames_pub_returns_empty_for_unreadable_dir() {
        let tmp = TempDir::new().unwrap();
        let config = SphinxConfig::new_defaults();
        let docs = discover_docnames_pub(&tmp.path().join("does-not-exist"), &config);
        assert!(docs.is_empty());
    }

    // ── percent_encode_path / hex helpers ──────────────────────────────────────

    #[test]
    fn percent_encode_path_escapes_special_characters() {
        // Space (0x20) and '#' need escaping; hex digits span both the
        // 0-9 and A-F halves of `hex_digit`.
        assert_eq!(percent_encode_path("a b#c"), "a%20b%23c");
    }

    // ── src_path_for_docname_with_suffixes: no suffixes configured ────────────

    #[test]
    fn src_path_for_docname_with_suffixes_errors_when_no_suffixes_configured() {
        use crate::config::{ConfigVal, SphinxConfig};
        let tmp = TempDir::new().unwrap();
        let mut raw = std::collections::HashMap::new();
        raw.insert("source_suffix".into(), ConfigVal::Map(vec![]));
        let config = SphinxConfig::new(raw, std::collections::HashMap::new());
        let err = src_path_for_docname_with_suffixes(tmp.path(), "index", &config).unwrap_err();
        assert!(matches!(err, BuildError::Other(_)));
    }
}
