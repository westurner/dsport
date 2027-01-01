//! myst-md-rs — Rust port of MyST-Parser built on `pulldown-cmark`.
//!
//! Phase 0 surface mirrors `pygmentsrs` / `docutilsrs`: a `version()` +
//! `features()` pair, plus `parse_to_html()` for the end-to-end pipeline and
//! `parse_front_matter()` for just the YAML header.
//!
//! Pipeline:
//!
//! ```text
//! source ─▶ frontmatter::split ─▶ preprocess::preprocess ─▶ render::render
//!                  │
//!                  └─▶ Option<serde_yaml::Value>
//! ```
//!
//! MyST extensions covered in this phase:
//!
//! * YAML front matter (`---` fences).
//! * Colon fences `:::name … :::` → directive blocks.
//! * Inline roles `` {name}`content` `` → `<span class="myst-role">`.
//! * Inline math `$…$` and block math `$$…$$`.
//!
//! Larger features (substitutions, field lists, include/eval-rst, and full
//! directive option parity) are tracked in `README.md` and the port plans.

use pyo3::prelude::*;

pub mod directives;
pub mod doctree;
pub mod frontmatter;
pub mod options;
pub mod preprocess;
pub mod render;
pub mod role;

/// Crate version string. Mirrors `Cargo.toml` `[package].version`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[pyfunction(name = "version")]
fn py_version() -> &'static str {
    version()
}

/// Coarse capability flags advertised by the Rust port.
pub fn features() -> &'static [&'static str] {
    &[
        "core:commonmark",
        "core:gfm",
        "myst:front_matter",
        "myst:colon_fence",
        "myst:roles_inline",
        "myst:dollarmath_inline",
        "myst:dollarmath_block",
        "myst:definition_lists",
        "render:doctree",
        "render:html",
    ]
}

#[pyfunction(name = "features")]
fn py_features() -> Vec<&'static str> {
    features().to_vec()
}

#[pyfunction(name = "supports")]
fn py_supports(feature: &str) -> bool {
    features().contains(&feature)
}

/// Result of a full parse: HTML body plus optional front matter YAML
/// serialised back to a string (so the FFI surface stays string-only).
#[derive(Debug, Clone)]
pub struct ParseResult {
    pub html: String,
    pub front_matter_yaml: Option<String>,
}

/// Parse a MyST source document to HTML.
pub fn parse_to_html(source: &str) -> ParseResult {
    parse_to_html_with(source, MathBackend::default())
}

/// Parse a MyST source document to HTML, choosing the math backend.
pub fn parse_to_html_with(source: &str, math_backend: MathBackend) -> ParseResult {
    parse_to_html_with_options(source, math_backend, &DoctreeOptions::default())
}

/// Parse a MyST source document to HTML with an explicit [`MathBackend`] and
/// [`DoctreeOptions`].
pub fn parse_to_html_with_options(
    source: &str,
    math_backend: MathBackend,
    options: &DoctreeOptions,
) -> ParseResult {
    let split = frontmatter::split(source);
    let preprocessed = preprocess::preprocess(split.body);
    let html = render::render_with_options(&preprocessed, math_backend, options);
    let fm = split
        .front_matter
        .as_ref()
        .and_then(|v| serde_yaml::to_string(v).ok());
    ParseResult {
        html,
        front_matter_yaml: fm,
    }
}

/// Convenience: just the HTML body, ignoring front matter. Uses the
/// default math backend ([`MathBackend::Ratex`]).
pub fn render_html(source: &str) -> String {
    parse_to_html(source).html
}

/// Like [`render_html`] but picks the math backend explicitly.
pub fn render_html_with(source: &str, math_backend: MathBackend) -> String {
    parse_to_html_with(source, math_backend).html
}

/// Like [`render_html`] but applies explicit [`DoctreeOptions`].
pub fn render_html_with_options(source: &str, options: &DoctreeOptions) -> String {
    parse_to_html_with_options(source, MathBackend::default(), options).html
}

/// Re-exported from [`mathrenderrs`] so downstream callers don't need to
/// depend on it directly to pick a math rendering backend.
pub use mathrenderrs::MathBackend;

pub use doctree::{
    DoctreeOptions, IncludedFile, ParsedMystDoctree, parse_to_doctree,
    parse_to_doctree_with_registered_roles,
    parse_to_doctree_with_registered_roles_and_dependencies,
};

/// Extract the front matter (if any), returning it as a YAML string.
pub fn parse_front_matter(source: &str) -> Option<String> {
    let split = frontmatter::split(source);
    split
        .front_matter
        .as_ref()
        .and_then(|v| serde_yaml::to_string(v).ok())
}

fn py_any_to_yaml(obj: &Bound<'_, PyAny>) -> PyResult<serde_yaml::Value> {
    if obj.is_none() {
        return Ok(serde_yaml::Value::Null);
    }
    if obj.is_instance_of::<pyo3::types::PyBool>() {
        return Ok(serde_yaml::Value::Bool(obj.extract::<bool>()?));
    }
    if obj.is_instance_of::<pyo3::types::PyInt>() {
        return Ok(serde_yaml::Value::Number(obj.extract::<i64>()?.into()));
    }
    if obj.is_instance_of::<pyo3::types::PyFloat>() {
        let f = obj.extract::<f64>()?;
        return Ok(serde_yaml::to_value(f).unwrap_or(serde_yaml::Value::Null));
    }
    if let Ok(s) = obj.extract::<String>() {
        return Ok(serde_yaml::Value::String(s));
    }
    if let Ok(dict) = obj.cast::<pyo3::types::PyDict>() {
        let mut map = serde_yaml::Mapping::new();
        for (k, v) in dict.iter() {
            let ky = py_any_to_yaml(&k)?;
            let vy = py_any_to_yaml(&v)?;
            map.insert(ky, vy);
        }
        return Ok(serde_yaml::Value::Mapping(map));
    }
    if obj.is_instance_of::<pyo3::types::PyList>()
        || obj.is_instance_of::<pyo3::types::PyTuple>()
        || obj.is_instance_of::<pyo3::types::PySet>()
        || obj.is_instance_of::<pyo3::types::PyFrozenSet>()
    {
        let mut seq = Vec::new();
        for item in obj.try_iter()? {
            seq.push(py_any_to_yaml(&item?)?);
        }
        return Ok(serde_yaml::Value::Sequence(seq));
    }
    Ok(serde_yaml::Value::String(obj.str()?.to_string()))
}

fn doctree_options_from_py(
    settings_overrides: Option<&Bound<'_, PyAny>>,
) -> PyResult<DoctreeOptions> {
    let mut options = DoctreeOptions::default();
    let Some(raw) = settings_overrides else {
        return Ok(options);
    };
    if raw.is_none() {
        return Ok(options);
    }
    // Accept `dict`, `MdParserConfig` (via `.as_dict()`), or `docutils.frontend.Values` (`__dict__`).
    let dict_owned;
    let dict: &Bound<'_, pyo3::types::PyDict> = if let Ok(d) = raw.cast::<pyo3::types::PyDict>() {
        d
    } else if raw.hasattr("as_dict")? {
        dict_owned = raw.call_method0("as_dict")?.cast_into::<pyo3::types::PyDict>()?;
        &dict_owned
    } else if raw.hasattr("__dict__")? {
        dict_owned = raw.getattr("__dict__")?.cast_into::<pyo3::types::PyDict>()?;
        &dict_owned
    } else {
        return Err(pyo3::exceptions::PyTypeError::new_err(
            "settings_overrides must be a dict, MdParserConfig, or docutils settings object",
        ));
    };

    for (k, v) in dict.iter() {
        let key = k.extract::<String>()?;
        if v.repr()
            .is_ok_and(|repr| repr.to_str().is_ok_and(|value| value == "UNSET"))
        {
            continue;
        }
        let yaml_val = py_any_to_yaml(&v)?;
        options
            .apply_python_config_entry(&key, &yaml_val)
            .map_err(pyo3::exceptions::PyValueError::new_err)?;
    }
    Ok(options)
}

#[pyfunction(name = "render_html", signature = (source, *, settings_overrides = None))]
fn py_render_html(
    source: &str,
    settings_overrides: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let options = doctree_options_from_py(settings_overrides)?;
    Ok(render_html_with_options(source, &options))
}

#[pyfunction(name = "parse_to_html", signature = (source, *, settings_overrides = None))]
fn py_parse_to_html<'py>(
    py: Python<'py>,
    source: &str,
    settings_overrides: Option<&Bound<'_, PyAny>>,
) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    let options = doctree_options_from_py(settings_overrides)?;
    let r = parse_to_html_with_options(source, MathBackend::default(), &options);
    let dict = pyo3::types::PyDict::new(py);
    dict.set_item("html", r.html)?;
    dict.set_item("front_matter_yaml", r.front_matter_yaml)?;
    Ok(dict)
}

#[pyfunction(name = "parse_to_pseudoxml", signature = (source, source_path = "<string>", *, settings_overrides = None))]
fn py_parse_to_pseudoxml(
    source: &str,
    source_path: &str,
    settings_overrides: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let options = doctree_options_from_py(settings_overrides)?;
    let tree = parse_to_doctree(source, source_path, &options);
    Ok(docutilsrs::pseudo_xml(&tree))
}

#[pyfunction(name = "parse_to_xml", signature = (source, source_path = "<string>", *, settings_overrides = None))]
fn py_parse_to_xml(
    source: &str,
    source_path: &str,
    settings_overrides: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let options = doctree_options_from_py(settings_overrides)?;
    let tree = parse_to_doctree(source, source_path, &options);
    Ok(docutilsrs::to_xml(&tree))
}

#[pyfunction(name = "parse_front_matter")]
fn py_parse_front_matter(source: &str) -> Option<String> {
    parse_front_matter(source)
}

#[pymodule]
fn myst_md_rs(_py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(py_version, m)?)?;
    m.add_function(wrap_pyfunction!(py_features, m)?)?;
    m.add_function(wrap_pyfunction!(py_supports, m)?)?;
    m.add_function(wrap_pyfunction!(py_render_html, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_to_html, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_to_pseudoxml, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_to_xml, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_front_matter, m)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_settings_overrides_support_docutils_and_upstream_myst_config() {
        Python::attach(|py| -> PyResult<()> {
            let locals = pyo3::types::PyDict::new(py);
            py.run(
                cr#"
class UnsetSentinel:
    def __repr__(self):
        return "UNSET"

class FakeMdParserConfig:
    def as_dict(self):
        return {
            "substitutions": {"pkg": "myst_md_rs"},
            "enable_extensions": ["deflist", "substitution"],
            "dmath_double_inline": True,
        }

class FakeDocutilsValues:
    def __init__(self):
        self.file_insertion_enabled = False
        self.raw_enabled = False
        self.root_prefix = "/tmp/sandbox"
        self.myst_title_to_header = UnsetSentinel()
        self.myst_substitutions = {"from_docutils": "yes"}

dict_cfg = {"raw_enabled": False, "myst_substitutions": {"k": "v"}}
md_cfg = FakeMdParserConfig()
docutils_cfg = FakeDocutilsValues()
"#,
                Some(&locals),
                Some(&locals),
            )?;

            let dict_cfg = locals.get_item("dict_cfg")?.unwrap();
            let rendered = py_render_html("<script>x</script>\n\n{raw}`<b>y</b>`", Some(&dict_cfg))?;
            assert!(!rendered.contains("<script>"), "{rendered}");
            assert!(rendered.contains("HTML disabled."), "{rendered}");
            assert!(rendered.contains("problematic"), "{rendered}");

            let md_cfg = locals.get_item("md_cfg")?.unwrap();
            let pxml = py_parse_to_pseudoxml("Using {{ pkg }}.\n", "<string>", Some(&md_cfg))?;
            assert!(pxml.contains("Using myst_md_rs."), "{pxml}");

            let docutils_cfg = locals.get_item("docutils_cfg")?.unwrap();
            let xml = py_parse_to_xml(
                "{{ from_docutils }}\n\n<div>blocked</div>\n",
                "<string>",
                Some(&docutils_cfg),
            )?;
            assert!(xml.contains("yes"), "{xml}");
            assert!(!xml.contains("<div>blocked</div>"), "{xml}");

            let opts = doctree_options_from_py(Some(&docutils_cfg))?;
            assert!(!opts.file_insertion_enabled);
            assert!(!opts.raw_enabled);
            assert_eq!(
                opts.root_prefix.as_deref(),
                Some(std::path::Path::new("/tmp/sandbox"))
            );
            Ok(())
        })
        .unwrap();
    }
}
