//! docutilsrs — Rust port of docutils.
//!
//! Phase 1 surface: a paragraph + inline-markup parser slice, with a
//! pseudo-XML writer for parity comparison against vendored docutils.

use pyo3::prelude::*;
use pyo3::types::PyBytes;

pub mod code_block;
pub mod doctree;
pub mod encoding;
pub mod html5_writer;
pub mod latex_ast;
pub mod latex_writer;
pub mod manpage_writer;
#[cfg(feature = "notebooks")]
pub mod notebook_parser;
#[cfg(feature = "notebooks")]
pub mod notebook_writer;
pub mod odt_writer;
pub mod parser;
pub mod pdf;
pub mod plugins;
pub mod python;
pub mod roles;
pub(crate) mod signature;
pub mod text_writer;
pub mod transforms;
pub mod writer;
pub mod xml_writer;
pub mod zip_writer;

pub use cli::{ParserOptions, check_include_source_root};
pub use doctree::{Doctree, NodeAttributeValue, NodeKind};
pub use encoding::{SourceDecodeError, decode_source, decode_source_auto};
pub use html5_writer::html5;
pub use latex_ast::{
    LatexDocumentAst, LatexItem, LatexMetadata, LatexSectionNode, TexFrontmatterSplit,
    TexIncludedFile, parse_tex_file, parse_tex_file_with_options, parse_tex_str,
    parse_tex_str_with_options, parse_tex_to_doctree, parse_tex_to_doctree_with_dependencies,
    parse_tex_to_doctree_with_dependencies_and_options, parse_tex_to_doctree_with_options,
    split_tex_frontmatter,
};
pub use latex_writer::{latex, latex_body};
pub use manpage_writer::manpage;
#[cfg(feature = "notebooks")]
pub use notebook_parser::{
    NotebookMarkdownMode, NotebookParseOptions, NotebookSourceParser, parse_notebook_to_doctree,
    parse_notebook_to_doctree_with_options, register_notebook_parser,
};
#[cfg(feature = "notebooks")]
pub use notebook_writer::{
    notebook as write_notebook, notebook_from_doctree, notebook_with_format,
};
pub use odt_writer::odt;
pub use parser::{
    TitlePromotion, command_option_id, parse_rst, parse_rst_for_sphinx,
    parse_rst_for_sphinx_with_options, parse_rst_with_common_options, parse_rst_with_options,
    parse_rst_with_options_and_docutils_links, parse_rst_with_security_options,
    parse_rst_with_source,
};
pub use pdf::{
    PdfBackend, PdfError, RatexPreflightReport, SystemTexRunner, TexProcessRunner,
    compile_tex_to_pdf, compile_tex_to_pdf_with_runner, preflight_tex_for_ratex,
};

/// Input document formats supported by `docutilsrs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentFormat {
    Rst,
    Tex,
    /// A native extension parser registered with [`plugins`].
    Custom(String),
}

impl DocumentFormat {
    /// Detect document format from file path extension (`.tex`/`.latex` -> [`Self::Tex`],
    /// otherwise [`Self::Rst`]). A registered parser may claim an
    /// otherwise unknown suffix.
    pub fn from_path(path: &std::path::Path) -> Self {
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .unwrap_or_default();
        match extension.as_str() {
            "tex" | "latex" => Self::Tex,
            _ => {
                let suffix = format!(".{extension}");
                plugins::discover_parser_for_suffix(&suffix)
                    .map(Self::Custom)
                    .unwrap_or(Self::Rst)
            }
        }
    }
}

/// Parse source text into a [`Doctree`] according to [`DocumentFormat`].
pub fn parse_document(source: &str, source_path: &str, format: DocumentFormat) -> Doctree {
    parse_document_with_options(source, source_path, format, &ParserOptions::default())
}

/// Parse source text into a [`Doctree`] according to [`DocumentFormat`],
/// enforcing [`ParserOptions`].
pub fn parse_document_with_options(
    source: &str,
    source_path: &str,
    format: DocumentFormat,
    options: &ParserOptions,
) -> Doctree {
    match format {
        DocumentFormat::Rst => parse_rst_with_security_options(
            source,
            source_path,
            TitlePromotion::Promote,
            true,
            false,
            options,
        ),
        DocumentFormat::Tex => parse_tex_to_doctree_with_options(source, source_path, options),
        DocumentFormat::Custom(filetype) => {
            match plugins::invoke_native_parser(&filetype, source, source_path, options) {
                Ok(Some(parsed)) => parsed.tree,
                Ok(None) => custom_parser_error(
                    source_path,
                    format!("no native parser is registered for {filetype:?}"),
                ),
                Err(error) => custom_parser_error(source_path, error),
            }
        }
    }
}

fn custom_parser_error(source_path: &str, message: String) -> Doctree {
    let mut tree = Doctree::new_document(source_path);
    let system = tree.append(
        tree.root(),
        doctree::NodeKind::SystemMessage {
            level: 3,
            line: None,
            ty: "ERROR",
            ids: String::new(),
            backrefs: String::new(),
        },
    );
    let paragraph = tree.append(system, doctree::NodeKind::Paragraph);
    tree.append(paragraph, doctree::NodeKind::Text(message));
    tree
}
pub use text_writer::text;
pub use writer::pseudo_xml;
pub use xml_writer::to_xml;

/// Crate version string. Mirrors `Cargo.toml` `[package].version`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[pyfunction(name = "version")]
fn py_version() -> &'static str {
    version()
}

/// Parse rST `source` and return its pseudo-XML representation.
///
/// Only the phase 1 grammar slice is supported (paragraphs + inline
/// emphasis/strong/literal). See `docs/compat.md`.
#[pyfunction(name = "parse_to_pseudoxml", signature = (source, source_path = "<string>"))]
fn py_parse_to_pseudoxml(source: &str, source_path: &str) -> String {
    let tree = parse_rst_with_source(source, source_path);
    pseudo_xml(&tree)
}

/// Parse rST `source` and return a minimal HTML5 fragment.
///
/// This output is not parity-tested against docutils; it is a small,
/// predictable subset suitable for downstream rendering. See
/// `docs/compat.md`.
#[pyfunction(name = "parse_to_html5", signature = (source, source_path = "<string>"))]
fn py_parse_to_html5(source: &str, source_path: &str) -> String {
    let tree = parse_rst_with_source(source, source_path);
    html5(
        &tree,
        &crate::cli::Html5Options::default(),
        &crate::cli::CommonOptions::default(),
    )
}

/// Parse rST `source` and return a minimal LaTeX document.
///
/// Not parity-tested against `docutils.writers.latex2e`; produces a
/// small, predictable subset suitable for downstream rendering. See
/// `docs/compat.md`.
#[pyfunction(name = "parse_to_latex", signature = (source, source_path = "<string>"))]
fn py_parse_to_latex(source: &str, source_path: &str) -> String {
    let tree = parse_rst_with_source(source, source_path);
    latex(
        &tree,
        &crate::cli::LatexOptions::default(),
        &crate::cli::CommonOptions::default(),
    )
}

/// Parse rST `source` and return a minimal manpage (troff) document.
///
/// Not parity-tested against `docutils.writers.manpage`. See
/// `docs/compat.md`.
#[pyfunction(name = "parse_to_manpage", signature = (source, source_path = "<string>"))]
fn py_parse_to_manpage(source: &str, source_path: &str) -> String {
    let tree = parse_rst_with_source(source, source_path);
    manpage(
        &tree,
        &crate::cli::ManOptions::default(),
        &crate::cli::CommonOptions::default(),
    )
}

/// Parse rST `source` and return a binary ODT (`.odt`) document.
///
/// By default this uses the native Rust writer
/// (`docutilsrs::odt_writer`), which produces a valid `.odt` ZIP
/// container with a minimal style set. It is structurally correct but
/// *not* byte-for-byte identical to the vendored Python writer.
///
/// Pass `compat=True` to delegate to the vendored
/// `docutils.writers.odf_odt` writer instead. In compat mode the output
/// is byte-for-byte identical to upstream (gated by
/// `tests/test_writer_odt_parity.py`, which mirrors upstream's
/// `content.xml`-after-`ET.tostring` normalization).
#[pyfunction(name = "parse_to_odt", signature = (source, source_path = "<string>", *, compat = false, settings_overrides = None))]
fn py_parse_to_odt<'py>(
    py: Python<'py>,
    source: &str,
    source_path: &str,
    compat: bool,
    settings_overrides: Option<Bound<'py, pyo3::types::PyDict>>,
) -> PyResult<Bound<'py, PyBytes>> {
    if compat {
        let core = py.import("docutils.core")?;
        let odf = py.import("docutils.writers.odf_odt")?;
        let writer = odf.getattr("Writer")?.call0()?;
        let overrides = pyo3::types::PyDict::new(py);
        overrides.set_item("_disable_config", true)?;
        overrides.set_item("language_code", "en-US")?;
        if let Some(user) = settings_overrides {
            for (k, v) in user.iter() {
                overrides.set_item(k, v)?;
            }
        }
        let kwargs = pyo3::types::PyDict::new(py);
        kwargs.set_item("source", source.as_bytes())?;
        kwargs.set_item("source_path", source_path)?;
        kwargs.set_item("writer", writer)?;
        kwargs.set_item("settings_overrides", overrides)?;
        let result = core
            .getattr("publish_string")?
            .call((), Some(&kwargs))?
            .extract::<Vec<u8>>()?;
        return Ok(PyBytes::new(py, &result));
    }
    let tree = parse_rst_with_source(source, source_path);
    let bytes = odt(
        &tree,
        &crate::cli::OdtOptions::default(),
        &crate::cli::CommonOptions::default(),
    );
    Ok(PyBytes::new(py, &bytes))
}

/// List of feature flags supported by the Rust port at runtime.
///
/// Used by the hybrid wrapper to decide whether to dispatch a given input
/// to the Rust pipeline. Each name corresponds to a coarse compatibility
/// claim documented in `docs/compat.md`.
pub fn features() -> &'static [&'static str] {
    &[
        "parser:admonition",
        "parser:block_quote",
        "parser:bullet_list",
        "parser:citation_named",
        "parser:code_block",
        "parser:comment",
        "parser:definition_list",
        "parser:enumerated_list",
        "parser:field_list",
        "parser:figure",
        "parser:footnote_numbered",
        "parser:image",
        "parser:inline",
        "parser:literal_block",
        "parser:paragraphs",
        "parser:raw",
        "parser:reference_anonymous",
        "parser:reference_embedded_uri",
        "parser:reference_named",
        "parser:reference_phrase",
        "parser:role",
        "parser:sections",
        "parser:substitution",
        "parser:table",
        "parser:table_colspan",
        "parser:table_multipara_cells",
        "parser:table_rowspan",
        "parser:transitions",
        "plugin:python_directives",
        "plugin:python_transforms",
        "transform:promote_docinfo",
        "transform:promote_document_title",
        "transform:resolve_references",
        "writer:html5",
        "writer:latex",
        "writer:manpage",
        "writer:odt",
        "writer:odt_compat",
        "writer:pseudoxml",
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

#[pymodule]
fn docutilsrs(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(py_version, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_to_pseudoxml, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_to_html5, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_to_latex, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_to_manpage, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_to_odt, m)?)?;
    m.add_function(wrap_pyfunction!(py_features, m)?)?;
    m.add_function(wrap_pyfunction!(py_supports, m)?)?;
    m.add_function(wrap_pyfunction!(python::py_parse_rst, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_register_directive, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_unregister_directive, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_registered_directives, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_clear_directives, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_register_role, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_unregister_role, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_register_transform, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_unregister_transform, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_registered_transforms, m)?)?;
    m.add_function(wrap_pyfunction!(plugins::py_clear_transforms, m)?)?;
    m.add_class::<python::PyDoctree>()?;
    m.add_class::<python::PyNode>()?;
    m.add_function(wrap_pyfunction!(py_main, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2html, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2html4, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2html5, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2latex, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2man, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2odt, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2pseudoxml, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2s5, m)?)?;
    m.add_function(wrap_pyfunction!(py_rst2xetex, m)?)?;
    Ok(())
}

#[pyfunction(name = "main")]
fn py_main() {
    println!("stub running");
}
#[pyfunction(name = "rst2html")]
fn py_rst2html() {
    println!("stub running");
}
#[pyfunction(name = "rst2html4")]
fn py_rst2html4() {
    println!("stub running");
}
#[pyfunction(name = "rst2html5")]
fn py_rst2html5() {
    println!("stub running");
}
#[pyfunction(name = "rst2latex")]
fn py_rst2latex() {
    println!("stub running");
}
#[pyfunction(name = "rst2man")]
fn py_rst2man() {
    println!("stub running");
}
#[pyfunction(name = "rst2odt")]
fn py_rst2odt() {
    println!("stub running");
}
#[pyfunction(name = "rst2pseudoxml")]
fn py_rst2pseudoxml() {
    println!("stub running");
}
#[pyfunction(name = "rst2s5")]
fn py_rst2s5() {
    println!("stub running");
}
#[pyfunction(name = "rst2xetex")]
fn py_rst2xetex() {
    println!("stub running");
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::PyDict;

    #[test]
    fn py_parse_to_odt_covers_native_and_compat_settings() {
        Python::attach(|py| {
            let native = py_parse_to_odt(py, "Native output.", "<string>", false, None).unwrap();
            assert!(native.as_bytes().starts_with(b"PK"));

            let compatible =
                py_parse_to_odt(py, "Compat output.", "<string>", true, None).unwrap();
            assert!(compatible.as_bytes().starts_with(b"PK"));

            let overrides = PyDict::new(py);
            overrides.set_item("language_code", "en-US").unwrap();
            let compatible_with_overrides =
                py_parse_to_odt(py, "Compat output.", "<string>", true, Some(overrides)).unwrap();
            assert!(compatible_with_overrides.as_bytes().starts_with(b"PK"));
        });
    }
}

pub mod cli;
