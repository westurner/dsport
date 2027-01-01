//! `sphinxdocrs::theme_static` — copy theme static assets from the installed
//! Sphinx / theme packages at build time.
//!
//! Instead of vendoring (forking) theme CSS/JS into sphinxdocrs, this module
//! locates the **active theme's static directories from the Sphinx source**
//! (and any external theme package such as `alabaster`) via a small PyO3
//! bootstrap, then:
//!
//! 1. Copies verbatim static files (`.js`, `.png`, `.svg`, plain `.css`) into
//!    `outdir/_static/`.
//! 2. Renders Jinja2 template assets (`*.jinja`, `*_t` — e.g. `basic.css.jinja`,
//!    `alabaster.css_t`, `documentation_options.js.jinja`) through the
//!    [`jinja2rs`] engine, stripping the template suffix.
//! 3. Copies the search-language stemmer JS (`base-stemmer.js`,
//!    `<lang>-stemmer.js`) from `sphinx/search/minified-js/`.
//! 4. Generates `pygments.css` via Pygments.
//!
//! Theme resolution (inheritance chain, `[options]`) is done in Python because
//! it must import theme packages and parse `theme.conf` / `theme.toml`; the
//! actual file copying and template rendering happen in Rust.
//!
//! Theme asset copying is best-effort: if Sphinx/theme packages are
//! unavailable, a pure-Rust build still succeeds with only theme assets absent.
//! Explicit theme discovery reports metadata errors instead of returning an
//! empty-looking result.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::builders::html::HtmlOutputLayout;

use crate::config::SphinxConfig;

/// One available HTML theme and its discovery origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeInfo {
    /// Theme name accepted by `html_theme`.
    pub name: String,
    /// Discovery source (`native`, `registered`, `html_theme_path`, `sphinx`,
    /// or `entry-point`).
    pub source: String,
    /// Theme directory when it exists on disk.
    pub path: Option<PathBuf>,
}

/// List available themes without importing unrequested entry-point modules.
pub fn list_available_themes(
    config: Option<&SphinxConfig>,
    registered: &[(String, PathBuf)],
    confdir: Option<&Path>,
) -> Result<Vec<ThemeInfo>, String> {
    let mut themes = BTreeMap::new();
    themes.insert(
        "sphinxdocrs_basic".to_owned(),
        ThemeInfo {
            name: "sphinxdocrs_basic".into(),
            source: "native".into(),
            path: None,
        },
    );
    for (name, path) in registered {
        themes.entry(name.clone()).or_insert_with(|| ThemeInfo {
            name: name.clone(),
            source: "registered".into(),
            path: Some(path.clone()),
        });
    }

    let confdir = confdir.unwrap_or_else(|| Path::new("."));
    let confdir_canonical = confdir.canonicalize().ok();
    let roots = config
        .map(|config| resolve_theme_path_dirs(confdir, &config.html_theme_path()))
        .unwrap_or_default();
    for root in roots {
        let root = PathBuf::from(root);
        let Ok(canonical_root) = root.canonicalize() else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(&canonical_root) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry.path();
            let Ok(path) = candidate.canonicalize() else {
                continue;
            };
            if !path.starts_with(&canonical_root)
                || config.is_some_and(|config| {
                    !config.sphinx_compat()
                        && confdir_canonical
                            .as_ref()
                            .is_some_and(|source_root| !path.starts_with(source_root))
                })
                || !(path.join("theme.conf").is_file() || path.join("theme.toml").is_file())
            {
                continue;
            }
            if let Some(name) = candidate.file_name().and_then(|name| name.to_str()) {
                themes.entry(name.to_owned()).or_insert_with(|| ThemeInfo {
                    name: name.to_owned(),
                    source: "html_theme_path".into(),
                    path: Some(path),
                });
            }
        }
    }

    for theme in python_available_themes()? {
        themes.entry(theme.name.clone()).or_insert(theme);
    }
    Ok(themes.into_values().collect())
}

fn python_available_themes() -> Result<Vec<ThemeInfo>, String> {
    Python::attach(|py| -> PyResult<Vec<ThemeInfo>> {
        let globals = PyDict::new(py);
        py.run(
            c"import importlib.metadata
from pathlib import Path

themes = []
try:
    import sphinx
    builtin_root = Path(sphinx.__file__).parent / 'themes'
    if builtin_root.is_dir():
        for child in builtin_root.iterdir():
            if child.is_dir() and ((child / 'theme.conf').is_file() or (child / 'theme.toml').is_file()):
                themes.append((child.name, 'sphinx', str(child)))
except ImportError:
    pass

try:
    entries = importlib.metadata.entry_points(group='sphinx.html_themes')
except TypeError:
    entries = importlib.metadata.entry_points().get('sphinx.html_themes', [])
for entry in entries:
    distribution = getattr(entry, 'dist', None)
    if distribution is None:
        continue
    for package_file in distribution.files or []:
        if str(package_file).endswith(('theme.conf', 'theme.toml')):
            theme_file = Path(distribution.locate_file(package_file))
            if theme_file.is_file():
                themes.append((entry.name, 'entry-point', str(theme_file.parent)))
",
            Some(&globals),
            None,
        )?;
        let values = globals.get_item("themes")?.unwrap();
        let values = values.extract::<Vec<(String, String, String)>>()?;
        Ok(values
            .into_iter()
            .map(|(name, source, path)| ThemeInfo {
                name,
                source,
                path: Some(PathBuf::from(path)),
            })
            .collect())
    })
    .map_err(|error| error.to_string())
}

/// One theme in the resolved inheritance chain.
#[derive(Debug, Clone)]
struct ThemeLayer {
    /// Absolute path to this theme's `static/` directory (may not exist).
    static_dir: String,
}

/// Result of resolving a theme: static dirs (base-first) + merged options.
#[derive(Debug, Clone, Default)]
struct ResolvedTheme {
    layers: Vec<ThemeLayer>,
    /// Merged `theme_<option>` → value map (child overrides parent).
    options: BTreeMap<String, String>,
    /// Stylesheets declared by the active theme.
    stylesheets: Vec<String>,
    /// Default sidebar templates declared by the active theme.
    sidebars: Vec<String>,
    /// Directory holding the minified stemmer JS (`sphinx/search/minified-js`).
    search_js_dir: String,
    /// Pygments stylesheet text from the PyO3 fallback (empty when unused).
    pygments_css: String,
    /// Pygments style name used by the theme (informational).
    #[allow(dead_code)]
    pygments_style: String,
    /// JSON-encoded stopwords for the active search language.
    search_language_stop_words: String,
    /// Minified stemmer code embedded in `language_data.js`.
    search_language_stemming_code: String,
    /// Theme directories (not `static/` subdirs), child-first — the order
    /// real Jinja2 template loading searches in (H6c/H6b), so a child
    /// theme's own template overrides its base's while unmodified
    /// templates fall through to the base.
    template_dirs: Vec<String>,
}

/// Python bootstrap that resolves a theme's inheritance chain, merged options,
/// the stemmer-JS directory, and generates the Pygments stylesheet.
///
/// Returns a JSON-ish `dict` extracted into [`ResolvedTheme`].
const RESOLVE_PY: &str = r#"
import os, json, configparser

def _locate_theme_dir(name, theme_path_dirs, registered_themes):
    for registered_name, registered_path in registered_themes:
        if registered_name == name and os.path.isdir(registered_path):
            return registered_path
    # `html_theme_path` — project-local theme directories (e.g. sphinx/doc's
    # `_themes/sphinx13`) take priority, matching `Theme.load_extra_theme`'s
    # `html_theme_path` handling: a project can shadow a builtin theme name.
    for base in theme_path_dirs:
        candidate = os.path.join(base, name)
        if os.path.isdir(candidate):
            return candidate
    import sphinx
    builtin = os.path.join(os.path.dirname(sphinx.__file__), 'themes', name)
    if os.path.isdir(builtin):
        return builtin
    # External theme via entry points.
    try:
        from importlib.metadata import entry_points
        for ep in entry_points(group='sphinx.html_themes'):
            if ep.name == name:
                mod = ep.load()
                # Convention: module exposes get_path() returning the parent dir.
                if hasattr(mod, 'get_path'):
                    return os.path.join(mod.get_path(), name)
                return os.path.dirname(mod.__file__)
    except Exception:
        pass
    return None

def _parse_conf(theme_dir):
    inherit = None
    options = {}
    sidebars = None
    stylesheets = []
    conf = os.path.join(theme_dir, 'theme.conf')
    toml = os.path.join(theme_dir, 'theme.toml')
    if os.path.isfile(conf):
        cp = configparser.RawConfigParser()
        cp.read(conf)
        if cp.has_option('theme', 'inherit'):
            inherit = cp.get('theme', 'inherit')
        if cp.has_option('theme', 'sidebars'):
            sidebars = [item.strip() for item in cp.get('theme', 'sidebars').split(',') if item.strip()]
        if cp.has_option('theme', 'stylesheet'):
            stylesheets = [item.strip() for item in cp.get('theme', 'stylesheet').split(',') if item.strip()]
        if cp.has_section('options'):
            for k, v in cp.items('options'):
                options[k] = v
        pyg = cp.get('theme', 'pygments_style', fallback=None) if cp.has_section('theme') else None
    elif os.path.isfile(toml):
        try:
            import tomllib
            with open(toml, 'rb') as f:
                data = tomllib.load(f)
            theme = data.get('theme', {})
            inherit = theme.get('inherit')
            sidebars = theme.get('sidebars')
            if isinstance(sidebars, str):
                sidebars = [item.strip() for item in sidebars.split(',') if item.strip()]
            stylesheets = theme.get('stylesheets', [])
            if isinstance(stylesheets, str):
                stylesheets = [item.strip() for item in stylesheets.split(',') if item.strip()]
            if isinstance(inherit, str) and inherit == 'none':
                inherit = None
            options = {str(k): str(v) for k, v in data.get('options', {}).items()}
            pyg = theme.get('pygments_style')
            if isinstance(pyg, dict):
                pyg = pyg.get('default')
        except Exception:
            pyg = None
    else:
        pyg = None
    if inherit == 'none':
        inherit = None
    return inherit, options, pyg, sidebars, stylesheets

def resolve(theme_name, theme_path_dirs, registered_themes, configured_pygments_style=None):
    requested_theme = theme_name
    chain = []
    seen = set()
    name = theme_name
    pygments_style = configured_pygments_style
    sidebars = []
    stylesheets = []
    while name and name not in seen:
        seen.add(name)
        d = _locate_theme_dir(name, theme_path_dirs, registered_themes)
        if not d:
            break
        inherit, options, pyg, declared_sidebars, declared_stylesheets = _parse_conf(d)
        if pyg and not pygments_style:
            pygments_style = pyg
        chain.append({'static': os.path.join(d, 'static'), 'options': options, 'dir': d})
        if not sidebars and declared_sidebars:
            sidebars = declared_sidebars
        if not stylesheets and declared_stylesheets:
            stylesheets = declared_stylesheets
        name = inherit
    chain.reverse()  # base-first
    merged = {}
    for c in chain:
        merged.update(c['options'])
    # Alabaster's setup hook adds this value to every page context.
    if requested_theme == 'alabaster':
        try:
            from importlib.metadata import version
            merged['alabaster_version'] = version('alabaster')
        except Exception:
            pass
    static_dirs = [c['static'] for c in chain]
    # Child-first (the order templates should be searched in, so a child
    # theme's own template overrides its base's, while unmodified templates
    # fall through to the base): reverse the now-base-first chain back.
    template_dirs = [c['dir'] for c in reversed(chain)]

    # Stemmer JS dir. Sphinx copies the readable versions here while the
    # minified files are embedded in language_data.js.
    import sphinx
    search_root = os.path.join(os.path.dirname(sphinx.__file__), 'search')
    search_js = os.path.join(search_root, 'non-minified-js')
    minified_js = os.path.join(search_root, 'minified-js')
    try:
        from sphinx.search.en import SearchEnglish
        search_language_stop_words = json.dumps(sorted(SearchEnglish.stopwords))
        search_language_stemming_code = '\n'.join([
            open(os.path.join(minified_js, 'base-stemmer.js'), encoding='utf-8').read(),
            open(os.path.join(minified_js, 'english-stemmer.js'), encoding='utf-8').read(),
            'window.Stemmer = EnglishStemmer;'
        ])
    except Exception:
        search_language_stop_words = '[]'
        search_language_stemming_code = ''

    # Pygments stylesheet — FALLBACK only.  The primary path renders this from
    # the native `pygmentsrs` crate; this Python output is used only if the
    # native generator yields an empty string.
    pyg_css = ''
    try:
        from pygments.formatters import HtmlFormatter
        from sphinx.pygments_styles import NoneStyle
        style = pygments_style or 'default'
        if isinstance(style, str) and '.' in style:
            module_name, class_name = style.rsplit('.', 1)
            module = __import__(module_name, fromlist=[class_name])
            style = getattr(module, class_name)
        if style == 'none':
            style = NoneStyle
        try:
            pyg_css = HtmlFormatter(style=style).get_style_defs('.highlight')
        except Exception:
            pyg_css = HtmlFormatter(style='default').get_style_defs('.highlight')
    except Exception:
        pyg_css = ''

    return {
        'static_dirs': static_dirs,
        'template_dirs': template_dirs,
        'options': {
            (k if k == 'alabaster_version' else f'theme_{k}'): v
            for k, v in merged.items()
        },
        'sidebars': sidebars,
        'stylesheets': stylesheets,
        'search_js_dir': search_js,
        'pygments_css': pyg_css,
        'pygments_style': pygments_style or 'default',
        'search_language_stop_words': search_language_stop_words,
        'search_language_stemming_code': search_language_stemming_code,
    }
"#;

/// Resolve the active theme via PyO3. `theme_path_dirs` are absolute
/// directories (already resolved against `confdir`) from the project's
/// `html_theme_path` config value, searched before builtin/entry-point
/// themes. Returns `None` if Python or Sphinx is unavailable (build
/// proceeds without theme assets).
fn resolve_theme(
    theme_name: &str,
    theme_path_dirs: &[String],
    registered_themes: &[(String, std::path::PathBuf)],
    configured_pygments_style: Option<&str>,
) -> Option<ResolvedTheme> {
    type ThemeCacheKey = (String, Vec<String>, Vec<(String, String)>, Option<String>);
    static CACHE: OnceLock<Mutex<HashMap<ThemeCacheKey, Option<ResolvedTheme>>>> = OnceLock::new();

    let key = (
        theme_name.to_owned(),
        theme_path_dirs.to_vec(),
        registered_themes
            .iter()
            .map(|(name, path)| (name.clone(), path.to_string_lossy().into_owned()))
            .collect(),
        configured_pygments_style.map(str::to_owned),
    );
    let cacheable = theme_path_dirs.is_empty() && registered_themes.is_empty();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if cacheable
        && let Ok(entries) = cache.lock()
        && let Some(theme) = entries.get(&key)
    {
        return theme.clone();
    }

    let resolved = Python::attach(|py| -> PyResult<ResolvedTheme> {
        let cwd = std::env::current_dir().unwrap_or_default();
        crate::config::add_vendored_import_paths(py, &cwd)?;
        let globals = PyDict::new(py);
        py.run(
            &std::ffi::CString::new(RESOLVE_PY).unwrap(),
            Some(&globals),
            None,
        )?;
        let resolve = globals.get_item("resolve")?.unwrap();
        let registered: Vec<(String, String)> = registered_themes
            .iter()
            .map(|(name, path)| (name.clone(), path.to_string_lossy().into_owned()))
            .collect();
        let result = resolve.call1((
            theme_name,
            theme_path_dirs.to_vec(),
            registered,
            configured_pygments_style,
        ))?;
        let dict = result.cast::<PyDict>()?;

        let static_dirs: Vec<String> = dict
            .get_item("static_dirs")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();
        let template_dirs: Vec<String> = dict
            .get_item("template_dirs")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();
        let options: BTreeMap<String, String> = dict
            .get_item("options")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();
        let sidebars: Vec<String> = dict
            .get_item("sidebars")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();
        let stylesheets: Vec<String> = dict
            .get_item("stylesheets")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();
        let search_js_dir: String = dict
            .get_item("search_js_dir")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();
        let pygments_css: String = dict
            .get_item("pygments_css")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();
        let pygments_style: String = dict
            .get_item("pygments_style")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();
        let search_language_stop_words: String = dict
            .get_item("search_language_stop_words")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_else(|| "[]".into());
        let search_language_stemming_code: String = dict
            .get_item("search_language_stemming_code")?
            .map(|v| v.extract())
            .transpose()?
            .unwrap_or_default();

        Ok(ResolvedTheme {
            layers: static_dirs
                .into_iter()
                .map(|static_dir| ThemeLayer { static_dir })
                .collect(),
            options,
            sidebars,
            stylesheets,
            search_js_dir,
            pygments_css,
            pygments_style,
            search_language_stop_words,
            search_language_stemming_code,
            template_dirs,
        })
    })
    .ok();

    if cacheable && let Ok(mut entries) = cache.lock() {
        entries.insert(key, resolved.clone());
    }
    resolved
}

/// Resolve the real theme's template directory chain (child-first) for
/// [`crate::theme_render`] to load actual Sphinx theme templates through
/// `jinja2rs`, plus its merged `theme_<option>` map. `confdir` and
/// `theme_path` mirror `html_theme_path` config entries (resolved relative
/// to `confdir`) so project-local themes (e.g. sphinx/doc's `_themes/
/// sphinx13`) can be located, not just builtin/installed ones. Returns
/// `None` if Python/Sphinx is unavailable or the theme can't be located —
/// callers should fall back to the embedded placeholder theme in that case.
pub type ResolvedThemeTemplates = (
    Vec<std::path::PathBuf>,
    BTreeMap<String, String>,
    Vec<String>,
    Vec<String>,
);

pub fn resolve_theme_templates(
    theme_name: &str,
    confdir: &Path,
    theme_path: &[String],
    registered_themes: &[(String, std::path::PathBuf)],
) -> Option<ResolvedThemeTemplates> {
    let theme_path_dirs = resolve_theme_path_dirs(confdir, theme_path);
    let theme = resolve_theme(theme_name, &theme_path_dirs, registered_themes, None)?;
    if theme.template_dirs.is_empty() {
        return None;
    }
    Some((
        theme
            .template_dirs
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect(),
        theme.options,
        theme.sidebars,
        theme.stylesheets,
    ))
}

/// Resolve `html_theme_path` entries (relative to `confdir`) into absolute,
/// existing-directory path strings for the embedded Python resolver.
/// Non-existent entries are skipped with a warning (matching
/// `copy_html_static_path`'s handling of missing `html_static_path` dirs).
fn resolve_theme_path_dirs(confdir: &Path, theme_path: &[String]) -> Vec<String> {
    theme_path
        .iter()
        .filter_map(|entry| {
            let dir = confdir.join(entry);
            if dir.is_dir() {
                Some(dir.to_string_lossy().into_owned())
            } else {
                eprintln!(
                    "Warning: html_theme_path entry {:?} does not exist",
                    dir.display()
                );
                None
            }
        })
        .collect()
}

/// Return `true` for asset file names that are Jinja2 templates.
fn is_template_asset(name: &str) -> bool {
    name.ends_with(".jinja") || name.ends_with("_t")
}

/// Strip a template suffix (`.jinja` or `_t`) from `name`.
fn strip_template_suffix(name: &str) -> String {
    if let Some(stripped) = name.strip_suffix(".jinja") {
        stripped.to_owned()
    } else if let Some(stripped) = name.strip_suffix("_t") {
        stripped.to_owned()
    } else {
        name.to_owned()
    }
}

/// Build the render context for theme templates: merged `theme_*` options plus
/// the standard variables Sphinx exposes to static templates.
fn build_render_context(
    config: &SphinxConfig,
    theme: &ResolvedTheme,
    builder: &str,
) -> BTreeMap<String, serde_json::Value> {
    use serde_json::Value;
    let mut ctx: BTreeMap<String, Value> = BTreeMap::new();
    for (k, v) in &theme.options {
        ctx.insert(k.clone(), Value::String(v.clone()));
    }
    ctx.insert("release".into(), Value::String(config.release()));
    ctx.insert("version".into(), Value::String(config.version()));
    ctx.insert("language".into(), Value::String(config.language()));
    // `link_suffix` always equals `out_suffix` (`.html`) for html, dirhtml,
    // and singlehtml alike: real `DirectoryHTMLBuilder` never overrides
    // `link_suffix`, only `get_target_uri`/`get_output_path` (verified
    // against a real `sphinx-build -b dirhtml` run's `documentation_options.js`).
    let html_layout = HtmlOutputLayout::for_builder_name(builder);
    let file_suffix = html_layout.map_or_else(
        || match builder {
            "json" => ".fjson",
            "epub" => ".xhtml",
            _ => ".html",
        },
        HtmlOutputLayout::file_suffix,
    );
    let link_suffix = html_layout.map_or_else(
        || if builder == "epub" { ".xhtml" } else { ".html" },
        HtmlOutputLayout::link_suffix,
    );
    ctx.insert("builder".into(), Value::String(builder.into()));
    ctx.insert("file_suffix".into(), Value::String(file_suffix.into()));
    ctx.insert("link_suffix".into(), Value::String(link_suffix.into()));
    if builder == "epub" {
        let writing_mode = config
            .get("epub_writing_mode")
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| "horizontal".into());
        let writing_mode = match writing_mode.as_str() {
            "vertical" => "vertical-rl",
            _ => "horizontal-tb",
        };
        ctx.insert(
            "theme_writing_mode".into(),
            Value::String(writing_mode.into()),
        );
    }
    ctx.insert(
        "sourcelink_suffix".into(),
        Value::String(config.html_sourcelink_suffix()),
    );
    ctx.insert("has_source".into(), Value::Bool(config.html_copy_source()));
    ctx.insert("show_search_summary".into(), Value::Bool(true));
    let (stop_words, stemming_code) = if builder == "epub" {
        (String::new(), String::new())
    } else {
        (
            theme.search_language_stop_words.clone(),
            theme.search_language_stemming_code.clone(),
        )
    };
    ctx.insert(
        "search_language_stop_words".into(),
        Value::String(stop_words),
    );
    ctx.insert(
        "search_language_stemming_code".into(),
        Value::String(stemming_code),
    );
    ctx
}

/// Copy (and render) all static assets of the active theme into
/// `outdir/_static/`, plus stemmer JS and `pygments.css`.
///
/// `confdir` is the project's source/config directory, used (together with
/// `config.html_theme_path()`) to locate project-local themes such as
/// sphinx/doc's own `_themes/sphinx13`.
///
/// Best-effort: returns `Ok(())` even when Python/Sphinx are unavailable.
pub fn copy_theme_static_files(
    config: &SphinxConfig,
    outdir: &Path,
    confdir: &Path,
) -> std::io::Result<()> {
    copy_theme_static_files_for_builder(config, outdir, confdir, "html")
}

/// Copy theme assets using the output metadata for a specific HTML-family
/// builder.  The generated `documentation_options.js` must identify the
/// builder and its suffixes because Sphinx's search runtime uses those values
/// to resolve document URLs.
pub fn copy_theme_static_files_for_builder(
    config: &SphinxConfig,
    outdir: &Path,
    confdir: &Path,
    builder: &str,
) -> std::io::Result<()> {
    copy_theme_static_files_for_theme(config, outdir, confdir, &config.html_theme(), builder)
}

/// Copy theme assets for a builder whose theme setting is independent of
/// `html_theme`, such as the EPUB builder's `epub_theme`.
pub fn copy_theme_static_files_for_named_theme(
    config: &SphinxConfig,
    outdir: &Path,
    confdir: &Path,
    theme_name: &str,
    builder: &str,
) -> std::io::Result<()> {
    copy_theme_static_files_for_theme(config, outdir, confdir, theme_name, builder)
}

fn copy_theme_static_files_for_theme(
    config: &SphinxConfig,
    outdir: &Path,
    confdir: &Path,
    theme_name: &str,
    builder: &str,
) -> std::io::Result<()> {
    let theme_path_dirs = resolve_theme_path_dirs(confdir, &config.html_theme_path());
    let pygments_style = config
        .get("pygments_style")
        .and_then(|value| value.as_str().map(str::to_owned));
    let Some(theme) = resolve_theme(
        theme_name,
        &theme_path_dirs,
        config.registered_themes(),
        pygments_style.as_deref(),
    ) else {
        // No Python/Sphinx — skip theme assets silently.
        return Ok(());
    };

    let static_out = outdir.join("_static");
    std::fs::create_dir_all(&static_out)?;

    // Render context + jinja2rs environment (reused for every template asset).
    let ctx = build_render_context(config, &theme, builder);
    let renderer = ThemeAssetRenderer::new();

    // Copy each theme layer's static dir (base-first so child files override).
    for layer in &theme.layers {
        let dir = Path::new(&layer.static_dir);
        if !dir.is_dir() {
            continue;
        }
        copy_static_dir(dir, &static_out, &renderer, &ctx)?;
    }

    // Stemmer assets are used by the HTML search runtime, not by EPUB output.
    if builder != "epub" {
        let search_dir = Path::new(&theme.search_js_dir);
        for js in ["base-stemmer.js", "english-stemmer.js"] {
            let from = search_dir.join(js);
            if from.is_file() {
                let _ = std::fs::copy(&from, static_out.join(js));
            }
        }
    }

    // Pygments stylesheet — render from the native `pygmentsrs` crate; fall
    // back to the Python-generated CSS only if the native output is empty.
    let native_pygments_css = pygmentsrs::formatters::html::css_style_defs(".highlight");
    let pygments_css = if theme.pygments_css.trim().is_empty() {
        native_pygments_css
    } else {
        theme.pygments_css.clone()
    };
    if !pygments_css.is_empty() {
        std::fs::write(static_out.join("pygments.css"), pygments_css.as_bytes())?;
    }

    if config
        .extensions()
        .iter()
        .any(|extension| extension == "sphinx.ext.graphviz")
    {
        let graphviz_css = Path::new(&theme.search_js_dir)
            .parent()
            .and_then(Path::parent)
            .map(|sphinx_dir| sphinx_dir.join("templates/graphviz/graphviz.css"));
        if let Some(source) = graphviz_css.filter(|path| path.is_file()) {
            std::fs::copy(source, static_out.join("graphviz.css"))?;
        }
    }

    Ok(())
}

/// Return Sphinx's console log messages for the rendered theme template assets.
pub fn rendered_template_asset_log_messages(
    config: &SphinxConfig,
    outdir: &Path,
    confdir: &Path,
) -> Vec<String> {
    let theme_name = config.html_theme();
    let theme_path_dirs = resolve_theme_path_dirs(confdir, &config.html_theme_path());
    let pygments_style = config
        .get("pygments_style")
        .and_then(|value| value.as_str().map(str::to_owned));
    let Some(theme) = resolve_theme(
        &theme_name,
        &theme_path_dirs,
        config.registered_themes(),
        pygments_style.as_deref(),
    ) else {
        return Vec::new();
    };

    let mut messages = Vec::new();
    let static_out = outdir.join("_static");
    for layer in &theme.layers {
        collect_template_asset_log_messages(
            Path::new(&layer.static_dir),
            &static_out,
            &mut messages,
        );
    }
    messages
}

fn collect_template_asset_log_messages(src: &Path, dst: &Path, messages: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(src) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let from = entry.path();
        if from.is_dir() {
            collect_template_asset_log_messages(&from, &dst.join(&name), messages);
        } else if is_template_asset(&name) {
            let destination = dst.join(strip_template_suffix(&name));
            let mut message = crate::locale::tr_console("Writing evaluated template result to %s");
            message = message.replacen("%s", &destination.to_string_lossy(), 1);
            messages.push(message);
        }
    }
}

/// Recursively copy a theme `static/` directory into `dst`, rendering template
/// assets through `renderer`.
fn copy_static_dir(
    src: &Path,
    dst: &Path,
    renderer: &ThemeAssetRenderer,
    ctx: &BTreeMap<String, serde_json::Value>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let from = entry.path();
        if from.is_dir() {
            let sub = dst.join(&name);
            std::fs::create_dir_all(&sub)?;
            copy_static_dir(&from, &sub, renderer, ctx)?;
            continue;
        }
        if is_template_asset(&name) {
            let out_name = strip_template_suffix(&name);
            let raw = std::fs::read_to_string(&from).unwrap_or_default();
            let rendered = renderer.render(&raw, ctx).unwrap_or_else(|_| {
                // Fall back to the raw template text so the filename still
                // exists; better a slightly-templated file than a missing one.
                raw.clone()
            });
            std::fs::write(dst.join(out_name), rendered.as_bytes())?;
        } else {
            copy_file_preserving_modified_time(&from, &dst.join(&name))?;
        }
    }
    Ok(())
}

pub(crate) fn copy_file_preserving_modified_time(
    source: &Path,
    destination: &Path,
) -> std::io::Result<()> {
    let modified = std::fs::metadata(source)?.modified()?;
    std::fs::write(destination, std::fs::read(source)?)?;
    std::fs::File::options()
        .write(true)
        .open(destination)?
        .set_times(std::fs::FileTimes::new().set_modified(modified))
}

/// Thin wrapper around a `jinja2rs::Environment` for rendering theme asset
/// templates (CSS/JS) from source strings.
struct ThemeAssetRenderer {
    env: jinja2rs::Environment,
}

impl ThemeAssetRenderer {
    fn new() -> Self {
        let mut env = jinja2rs::Environment::new();
        // Sphinx theme templates use the `tobool` filter.  jinja2rs'
        // `add_filter` requires a `Value`-returning filter, so wrap the
        // bool-returning `tobool` in a closure.
        env.add_filter("tobool", |v: minijinja::Value| {
            minijinja::Value::from(jinja2rs::filters::tobool(v))
        });
        Self { env }
    }

    /// Render a template `source` with `ctx`.
    fn render(
        &self,
        source: &str,
        ctx: &BTreeMap<String, serde_json::Value>,
    ) -> Result<String, jinja2rs::Jinja2Error> {
        self.env.render_str(source, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigVal;
    use std::collections::HashMap;

    #[test]
    fn template_suffix_detection() {
        assert!(is_template_asset("basic.css.jinja"));
        assert!(is_template_asset("alabaster.css_t"));
        assert!(!is_template_asset("doctools.js"));
        assert!(!is_template_asset("custom.css"));
    }

    #[test]
    fn strip_suffix_variants() {
        assert_eq!(strip_template_suffix("basic.css.jinja"), "basic.css");
        assert_eq!(strip_template_suffix("alabaster.css_t"), "alabaster.css");
        assert_eq!(strip_template_suffix("plain.css"), "plain.css");
    }

    #[test]
    fn theme_listing_includes_native_registered_and_confined_local_themes() {
        let _entry_points = crate::plugin_discovery::entry_points_test_guard();
        let confdir = tempfile::tempdir().unwrap();
        let local = confdir.path().join("themes/local");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::write(local.join("theme.conf"), "[theme]\ninherit = basic\n").unwrap();
        let registered_path = confdir.path().join("registered");
        std::fs::create_dir_all(&registered_path).unwrap();

        let config = SphinxConfig::new(
            HashMap::from([(
                "html_theme_path".into(),
                ConfigVal::List(vec![ConfigVal::Str("themes".into())]),
            )]),
            HashMap::new(),
        );
        let themes = list_available_themes(
            Some(&config),
            &[("registered-theme".into(), registered_path.clone())],
            Some(confdir.path()),
        )
        .unwrap();
        let source = themes
            .iter()
            .map(|theme| (theme.name.as_str(), theme.source.as_str()))
            .collect::<HashMap<_, _>>();
        assert_eq!(source.get("sphinxdocrs_basic"), Some(&"native"));
        assert_eq!(source.get("registered-theme"), Some(&"registered"));
        assert_eq!(source.get("local"), Some(&"html_theme_path"));
        assert!(!source.contains_key("registered"));
    }

    #[cfg(unix)]
    #[test]
    fn theme_listing_rejects_symlink_escapes_from_project_theme_roots() {
        use std::os::unix::fs::symlink;

        let _entry_points = crate::plugin_discovery::entry_points_test_guard();
        let confdir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let themes = confdir.path().join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        std::fs::write(outside.path().join("theme.conf"), "[theme]\n").unwrap();
        symlink(outside.path(), themes.join("escape")).unwrap();
        let config = SphinxConfig::new(
            HashMap::from([(
                "html_theme_path".into(),
                ConfigVal::List(vec![ConfigVal::Str("themes".into())]),
            )]),
            HashMap::new(),
        );

        let listed = list_available_themes(Some(&config), &[], Some(confdir.path())).unwrap();
        assert!(!listed.iter().any(|theme| theme.name == "escape"));
    }

    #[test]
    fn theme_entry_point_listing_uses_distribution_metadata_without_loading() {
        let package = tempfile::tempdir().unwrap();
        std::fs::write(package.path().join("theme.conf"), "[theme]\n").unwrap();
        let _entry_points = crate::plugin_discovery::entry_points_test_guard();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            globals
                .set_item("_theme_dir", package.path().to_string_lossy().as_ref())
                .unwrap();
            py.run(
                c"import importlib.metadata
from pathlib import Path

class Distribution:
    files = [Path('theme.conf')]
    def locate_file(self, value):
        return Path(_theme_dir) / value

class Entry:
    name = 'metadata-only-theme'
    dist = Distribution()
    loads = 0
    def load(self):
        self.loads += 1
        raise AssertionError('theme entry point modules must not be loaded')

entry = Entry()
importlib.metadata.entry_points = lambda *, group: [entry] if group == 'sphinx.html_themes' else []
",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();

            let themes = list_available_themes(None, &[], None).unwrap();
            let entry = globals.get_item("entry").unwrap().unwrap();
            assert_eq!(entry.getattr("loads").unwrap().extract::<usize>().unwrap(), 0);
            assert!(themes.iter().any(|theme| {
                theme.name == "metadata-only-theme" && theme.source == "entry-point"
            }));
        });
    }

    #[test]
    fn theme_listing_surfaces_entry_point_metadata_errors() {
        let _entry_points = crate::plugin_discovery::entry_points_test_guard();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"import importlib.metadata\n\ndef fail_entry_points(**kwargs):\n    raise RuntimeError('theme metadata unavailable')\nimportlib.metadata.entry_points = fail_entry_points\n",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let result = python_available_themes();
            assert!(result.unwrap_err().contains("theme metadata unavailable"));
        });
    }

    #[test]
    fn renderer_substitutes_theme_options() {
        let r = ThemeAssetRenderer::new();
        let mut ctx: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        ctx.insert(
            "theme_link".into(),
            serde_json::Value::String("#004B6B".into()),
        );
        let out = r.render("a { color: {{ theme_link }}; }", &ctx).unwrap();
        assert_eq!(out, "a { color: #004B6B; }");
    }

    #[test]
    fn renderer_handles_tobool_filter() {
        let r = ThemeAssetRenderer::new();
        let mut ctx: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        ctx.insert(
            "theme_navigation_with_keys".into(),
            serde_json::Value::String("true".into()),
        );
        let out = r
            .render(
                "X: {{ 'true' if theme_navigation_with_keys|tobool else 'false' }}",
                &ctx,
            )
            .unwrap();
        assert_eq!(out, "X: true");
    }

    #[test]
    fn copy_is_ok_even_without_theme() {
        // With an obviously-nonexistent theme name, resolution may still find
        // basic via inheritance=None; the call must not error regardless.
        use tempfile::TempDir;
        let out = TempDir::new().unwrap();
        let mut raw = std::collections::HashMap::new();
        raw.insert(
            "html_theme".to_string(),
            crate::config::ConfigVal::Str("nonexistent_theme_xyz".into()),
        );
        let cfg = SphinxConfig::new(raw, std::collections::HashMap::new());
        // Must not panic or error.
        copy_theme_static_files(&cfg, out.path(), out.path()).unwrap();
    }

    /// Regression test: real `DirectoryHTMLBuilder` never overrides
    /// `link_suffix` (only `get_target_uri`/`get_output_path`), so
    /// `documentation_options.js`'s `LINK_SUFFIX` is `.html` for dirhtml too,
    /// never `/` (verified against a real `sphinx-build -b dirhtml` run).
    #[test]
    fn link_suffix_is_html_for_every_html_family_builder() {
        let cfg = SphinxConfig::new_defaults();
        for builder in ["html", "dirhtml", "singlehtml"] {
            let theme = ResolvedTheme::default();
            let ctx = build_render_context(&cfg, &theme, builder);
            assert_eq!(
                ctx.get("link_suffix"),
                Some(&serde_json::Value::String(".html".into())),
                "builder `{builder}` should report link_suffix = .html"
            );
        }
    }

    #[test]
    fn epub_context_omits_html_search_stemmer_data() {
        let cfg = SphinxConfig::new_defaults();
        let theme = ResolvedTheme {
            search_language_stop_words: "[\"the\"]".into(),
            search_language_stemming_code: "window.Stemmer = EnglishStemmer;".into(),
            ..Default::default()
        };

        let ctx = build_render_context(&cfg, &theme, "epub");

        assert_eq!(
            ctx["search_language_stop_words"],
            serde_json::Value::String(String::new())
        );
        assert_eq!(
            ctx["search_language_stemming_code"],
            serde_json::Value::String(String::new())
        );
    }

    #[test]
    fn discover_and_copy_cover_missing_dirs_invalid_themes_and_pygments_css() {
        use tempfile::TempDir;
        let dir = TempDir::new().unwrap();
        let bad_theme_dir = dir.path().join("bad_theme");
        let good_theme_dir = dir.path().join("good_theme");
        std::fs::create_dir_all(&bad_theme_dir).unwrap();
        std::fs::create_dir_all(good_theme_dir.join("static")).unwrap();
        std::fs::write(good_theme_dir.join("theme.conf"), "[theme]\ninherit = none\npygments_style = friendly\n").unwrap();
        std::fs::write(good_theme_dir.join("static/site.css"), "body{}\n").unwrap();

        let missing = dir.path().join("missing_theme_root");
        let mut cfg = SphinxConfig::new_defaults();
        cfg.set("html_theme", crate::config::ConfigVal::Str("good_theme".into()));
        cfg.set(
            "html_theme_path",
            crate::config::ConfigVal::List(vec![
                crate::config::ConfigVal::Str(missing.to_string_lossy().into_owned()),
                crate::config::ConfigVal::Str(dir.path().to_string_lossy().into_owned()),
            ]),
        );
        let themes = list_available_themes(Some(&cfg), &[], Some(dir.path())).unwrap();
        assert!(themes.iter().any(|t| t.name == "good_theme"));
        let out = dir.path().join("out");
        copy_theme_static_files(&cfg, &out, dir.path()).unwrap();
        assert!(out.join("_static/site.css").is_file());
    }
}
