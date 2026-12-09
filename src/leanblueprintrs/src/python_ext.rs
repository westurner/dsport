//! Drop-in PyO3 Python Sphinx extension (`sphinxcontrib_lean_blueprint_rs`).

use std::path::PathBuf;

use pyo3::prelude::*;

use crate::cache::{BuildRequest, build_blueprint_site};

#[pyfunction]
#[pyo3(signature = (json_dir, outdir, content_tex=None, docgen_sqlite=None, cache_manifest=None, force=false))]
pub fn build_blueprint(
    json_dir: String,
    outdir: String,
    content_tex: Option<String>,
    docgen_sqlite: Option<String>,
    cache_manifest: Option<String>,
    force: bool,
) -> PyResult<Vec<String>> {
    let manifest = cache_manifest
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&outdir).join(".leanblueprintrs-cache.json"));
    let report = build_blueprint_site(&BuildRequest {
        blueprint_json_dir: PathBuf::from(json_dir),
        content_tex: content_tex.map(PathBuf::from),
        docgen_sqlite: docgen_sqlite.map(PathBuf::from),
        outdir: PathBuf::from(outdir),
        cache_manifest: manifest,
        toolchain: None,
        force_rebuild: force,
    })
    .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))?;
    Ok(report
        .generated_files
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

#[pymodule]
pub fn sphinxcontrib_lean_blueprint_rs(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(build_blueprint, m)?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
