//! Optional Jupyter notebook source integration.

use crate::application::{AppError, SphinxApp};

pub const METADATA: super::BuiltinMetadata = super::BuiltinMetadata {
    name: "sphinxdocrs::extensions::nbconvertrs",
    version: env!("CARGO_PKG_VERSION"),
    parallel_read_safe: true,
    parallel_write_safe: true,
};

pub fn setup(app: &mut SphinxApp) -> Result<(), AppError> {
    docutilsrs::notebook_parser::register_notebook_parser().map_err(AppError::Extension)?;
    let mut registry = app.registry.borrow_mut();
    let suffix = ".ipynb";
    if !app.config.source_suffix().contains_key(suffix)
        && !registry.source_suffix.contains_key(suffix)
    {
        registry
            .add_source_suffix(suffix, "notebook", false)
            .map_err(|error| AppError::Extension(error.to_string()))?;
    }
    for filetype in [
        "notebook",
        "nbconvertrs",
        "ipynb",
        "myst",
        "md",
        "markdown",
        "qmd",
        "quarto",
        "pandoc",
        "python:percent",
        "python:light",
        "py:percent",
        "py:light",
        "r:percent",
        "r:light",
        "julia:percent",
        "julia:light",
        "jl:percent",
        "jl:light",
        "matlab:percent",
        "matlab:light",
        "m:percent",
        "m:light",
    ] {
        if !registry.source_parsers.contains_key(filetype) {
            registry
                .add_source_parser("nbconvertrs", &[filetype], false)
                .map_err(|error| AppError::Extension(error.to_string()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use pyo3::types::PyAnyMethods;
    use super::setup;
    use crate::application::SphinxApp;
    use std::collections::HashMap;
    use tempfile::TempDir;

    #[test]
    fn setup_registers_notebook_suffix_and_source_parsers() {
        let src = TempDir::new().unwrap();
        std::fs::write(src.path().join("conf.py"), "").unwrap();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();

        setup(&mut app).unwrap();

        let registry = app.registry.borrow();
        assert_eq!(
            registry.source_suffix.get(".ipynb").map(String::as_str),
            Some("notebook")
        );
        assert_eq!(
            registry
                .source_parsers
                .get("notebook")
                .map(String::as_str),
            Some("nbconvertrs")
        );
        assert_eq!(
            registry.source_parsers.get("md").map(String::as_str),
            Some("nbconvertrs")
        );
    }

    #[test]
    fn setup_preserves_pre_registered_notebook_suffix() {
        let src = TempDir::new().unwrap();
        std::fs::write(src.path().join("conf.py"), "").unwrap();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        app.registry
            .borrow_mut()
            .add_source_suffix(".ipynb", "custom-notebook", true)
            .unwrap();
        app.config = crate::config::SphinxConfig::new_defaults();

        setup(&mut app).unwrap();

        assert_eq!(
            app.registry
                .borrow()
                .source_suffix
                .get(".ipynb")
                .map(String::as_str),
            Some("custom-notebook")
        );
    }

    #[test]
    fn setup_preserves_pre_registered_suffix_and_parsers() {
        let ext_dir = TempDir::new().unwrap();
        std::fs::write(
            ext_dir.path().join("cov_pre_ipynb_ext.py"),
            "def setup(app):\n    app.add_source_suffix('.ipynb', 'custom_nb', override_=True)\n    return {'version': '0.1'}\n",
        )
        .unwrap();
        pyo3::Python::attach(|py| {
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
            "extensions = ['cov_pre_ipynb_ext']\n",
        )
        .unwrap();
        let out = TempDir::new().unwrap();
        let dt = TempDir::new().unwrap();
        let mut app =
            SphinxApp::new(src.path(), out.path(), dt.path(), "html", HashMap::new()).unwrap();
        assert_eq!(
            app.config.source_suffix().get(".ipynb").map(String::as_str),
            Some("custom_nb")
        );

        {
            let mut reg = app.registry.borrow_mut();
            let _ = reg.add_source_parser("custom_parser", &["notebook"], true);
        }
        setup(&mut app).unwrap();
        assert_eq!(
            app.registry
                .borrow()
                .source_parsers
                .get("notebook")
                .map(String::as_str),
            Some("custom_parser")
        );
    }
}
