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
