#![cfg_attr(coverage_nightly, feature(coverage_attribute))]

//! sphinxdocrs — Rust port of Sphinx.
//!
//! Phase 4 surface:
//!
//! * [`errors`] — `SphinxError` and its subclasses, exposed as proper
//!   Python `Exception` types via `pyo3::create_exception!`.
//! * [`events`] — `EventManager`, mirroring `sphinx.events.EventManager`
//!   for the core-event surface (connect / disconnect / emit /
//!   emit_firstresult, priority ordering, `allowed_exceptions`,
//!   `app.pdb` short-circuit, `ExtensionError` wrapping).
//! * [`project`] — minimal `Project` with `path2doc` / `doc2path`.
//!
//! See [docs/sphinxdocrs-port-plan.md](../../../docs/sphinxdocrs-port-plan.md)
//! for the full port plan and per-test triage.

use pyo3::prelude::*;

pub mod addnodes;
pub mod apidoc;
pub mod app_events;
pub mod app_facade;
pub mod application;
pub mod assets;
pub mod autodoc;
pub mod autodoc_runtime;
pub mod autogen;
pub mod build;
pub mod builders;
pub mod cli;
pub mod config;
pub mod domains;
pub(crate) mod downloads;
pub mod environment;
#[cfg(feature = "sqlite-error-db")]
pub mod error_log;
#[cfg(not(feature = "sqlite-error-db"))]
#[path = "error_log_disabled.rs"]
pub mod error_log;
pub mod errors;
pub mod events;
pub mod extension;
pub mod extensions;
pub mod genindex;
pub mod grep;
pub mod http_client;
pub mod intersphinx;
pub mod intl;
pub mod locale;
pub mod outline;
pub mod project;
pub mod plugin_discovery;
pub mod quickstart;
pub mod registry;
pub mod roles;
pub mod scan;
pub mod search;
pub mod source_analysis;
pub mod source_docs;
#[cfg(feature = "search-stemming")]
pub mod stemmer;
pub mod theme;
pub mod theme_render;
pub mod theme_static;
pub mod toctree;
pub mod util_console;
pub mod util_display;
pub mod util_docstrings;
pub mod util_lines;
pub mod util_matching;
pub mod util_md;
pub mod util_osutil;
pub mod util_rst;
pub mod util_strypes;
pub mod util_uri;
pub mod versioning;

/// Crate version string. Mirrors `Cargo.toml` `[package].version`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[pyfunction(name = "version")]
fn py_version() -> &'static str {
    version()
}

/// Coarse capability flags advertised by the Rust port. Mirrors
/// docutilsrs' `features()` pattern so a hybrid wrapper can probe
/// without importing internals.
pub fn features() -> &'static [&'static str] {
    &[
        "assets:fetch_and_cache",
        "assets:fetch_with_integrity",
        "assets:sri_hash",
        "assets:sri_hash_file",
        "config:imgmath",
        "config:mathjax_path",
        "config:read_conf_py",
        "errors:sphinx_hierarchy",
        "events:emit_firstresult",
        "events:event_manager",
        "extension:builtin_docindex",
        "extension:builtin_webmcp",
        "extension:verify_needs_extensions",
        "extension:wrapper",
        "intl:catalog_info",
        "intl:catalog_repository",
        "intl:docname_to_domain",
        "locale:admonition_labels",
        "locale:get_translation",
        "locale:init",
        "locale:po_parse",
        "locale:tr",
        "math:imgmath",
        "math:mathjax",
        "math:ratex",
        "project:discover",
        "project:doc2path",
        "project:path2doc",
        "util:console",
        "util:matching",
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

#[pyfunction(name = "parse_bibtex")]
fn py_parse_bibtex(py: Python<'_>, source: &str) -> PyResult<Py<PyAny>> {
    let bibliography = extensions::bibtex::Bibliography::parse(source)
        .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
    let entries = pyo3::types::PyList::empty(py);
    for record in bibliography.records() {
        let entry = pyo3::types::PyDict::new(py);
        entry.set_item("id", &record.id)?;
        entry.set_item("entry_type", &record.entry_type)?;
        entry.set_item("fields", &record.fields)?;
        let people = pyo3::types::PyList::empty(py);
        for person in &record.authors {
            let name = pyo3::types::PyDict::new(py);
            name.set_item("family", &person.family)?;
            name.set_item("given", &person.given)?;
            name.set_item("prefix", &person.prefix)?;
            name.set_item("suffix", &person.suffix)?;
            name.set_item(
                "name",
                [
                    person.given.as_str(),
                    person.prefix.as_str(),
                    person.family.as_str(),
                    person.suffix.as_str(),
                ]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            )?;
            people.append(name)?;
        }
        entry.set_item("authors", people)?;
        entries.append(entry)?;
    }
    Ok(entries.into_any().unbind())
}

#[pymodule]
fn sphinxdocrs(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(py_version, m)?)?;
    m.add_function(wrap_pyfunction!(py_features, m)?)?;
    m.add_function(wrap_pyfunction!(py_supports, m)?)?;
    m.add_function(wrap_pyfunction!(py_parse_bibtex, m)?)?;
    m.add_class::<events::EventManager>()?;
    m.add_class::<app_facade::PyAppFacade>()?;
    m.add_class::<project::Project>()?;
    m.add_class::<extension::Extension>()?;
    m.add_function(wrap_pyfunction!(extension::py_verify_needs_extensions, m)?)?;
    util_matching::register(m)?;
    util_console::register(m)?;
    m.add_function(wrap_pyfunction!(config::py_read_conf_py, m)?)?;
    m.add_function(wrap_pyfunction!(assets::py_cache_path_for, m)?)?;
    m.add_function(wrap_pyfunction!(assets::py_fetch_and_cache, m)?)?;
    m.add_function(wrap_pyfunction!(assets::py_sri_hash, m)?)?;
    m.add_function(wrap_pyfunction!(assets::py_sri_hash_file, m)?)?;
    m.add_function(wrap_pyfunction!(assets::py_fetch_with_integrity, m)?)?;

    // Exception types
    m.add("SphinxError", py.get_type::<errors::SphinxError>())?;
    m.add("SphinxWarning", py.get_type::<errors::SphinxWarning>())?;
    m.add(
        "ApplicationError",
        py.get_type::<errors::ApplicationError>(),
    )?;
    m.add("ExtensionError", py.get_type::<errors::ExtensionError>())?;
    m.add(
        "BuildEnvironmentError",
        py.get_type::<errors::BuildEnvironmentError>(),
    )?;
    m.add("ConfigError", py.get_type::<errors::ConfigError>())?;
    m.add("DocumentError", py.get_type::<errors::DocumentError>())?;
    m.add("ThemeError", py.get_type::<errors::ThemeError>())?;
    m.add(
        "VersionRequirementError",
        py.get_type::<errors::VersionRequirementError>(),
    )?;
    m.add(
        "SphinxParallelError",
        py.get_type::<errors::SphinxParallelError>(),
    )?;
    m.add("PycodeError", py.get_type::<errors::PycodeError>())?;
    m.add("NoUri", py.get_type::<errors::NoUri>())?;
    m.add(
        "FiletypeNotFoundError",
        py.get_type::<errors::FiletypeNotFoundError>(),
    )?;
    m.add_function(wrap_pyfunction!(py_main, m)?)?;
    m.add_function(wrap_pyfunction!(py_sphinx_quickstart, m)?)?;
    m.add_function(wrap_pyfunction!(py_sphinx_apidoc, m)?)?;
    m.add_function(wrap_pyfunction!(py_sphinx_autogen, m)?)?;
    Ok(())
}

// TODO: implement instead of "sub running" or delete?

#[pyfunction(name = "main")]
fn py_main() {
    println!("stub running");
}
#[pyfunction(name = "sphinx_quickstart")]
fn py_sphinx_quickstart() {
    println!("stub running");
}
#[pyfunction(name = "sphinx_apidoc")]
fn py_sphinx_apidoc() {
    println!("stub running");
}
#[pyfunction(name = "sphinx_autogen")]
fn py_sphinx_autogen() {
    println!("stub running");
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyo3::types::PyModule;

    #[test]
    fn python_module_registers_and_dispatches_public_surface() {
        Python::attach(|py| -> PyResult<()> {
            let module = PyModule::new(py, "sphinxdocrs_test")?;
            sphinxdocrs(py, &module)?;

            let module_version: String = module.getattr("version")?.call0()?.extract()?;
            assert_eq!(module_version, version());

            let module_features: Vec<String> = module.getattr("features")?.call0()?.extract()?;
            assert_eq!(module_features.len(), features().len());
            assert!(
                module
                    .getattr("supports")?
                    .call1(("util:matching",))?
                    .extract::<bool>()?
            );
            assert!(
                !module
                    .getattr("supports")?
                    .call1(("missing:feature",))?
                    .extract::<bool>()?
            );

            module.getattr("main")?.call0()?;
            module.getattr("sphinx_quickstart")?.call0()?;
            module.getattr("sphinx_apidoc")?.call0()?;
            module.getattr("sphinx_autogen")?.call0()?;
            Ok(())
        })
        .unwrap();
    }
}
