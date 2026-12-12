//! Built-in native Sphinx extensions.
//!
//! These extensions use the same application lifecycle as Python extensions,
//! but are resolved before Python import so native builds do not require the
//! reference packages to be installed.

use crate::application::{AppError, SphinxApp};
use std::path::Path;

pub mod bibtex;
#[cfg(feature = "csl-citeproc")]
pub mod csl;
pub mod docindex;
pub mod lean_blueprint;
pub mod linked_data;
#[cfg(feature = "notebooks")]
pub mod nbconvertrs;
pub mod webmcp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinMetadata {
    pub name: &'static str,
    pub version: &'static str,
    pub parallel_read_safe: bool,
    pub parallel_write_safe: bool,
}

pub(crate) fn bibtex_enabled() -> bool {
    let setting = std::env::var("SPHINXDOCRS_BIBTEX").ok();
    bibliography_extension_enabled(setting.as_deref())
}

fn bibliography_extension_enabled(setting: Option<&str>) -> bool {
    let Some(setting) = setting else {
        return true;
    };
    !matches!(
        setting.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

pub(crate) fn lean_blueprint_enabled() -> bool {
    let setting = std::env::var("SPHINXDOCRS_LEAN_BLUEPRINT").ok();
    bibliography_extension_enabled(setting.as_deref())
}

#[cfg(feature = "notebooks")]
pub(crate) fn nbconvertrs_enabled() -> bool {
    nbconvertrs_enabled_with_env(std::env::var("SPHINXDOCRS_NBCONVERTRS").ok().as_deref())
}

#[cfg(feature = "notebooks")]
fn nbconvertrs_enabled_with_env(setting: Option<&str>) -> bool {
    extension_enabled(setting)
}

#[cfg(feature = "notebooks")]
fn extension_enabled(setting: Option<&str>) -> bool {
    let Some(setting) = setting else {
        return true;
    };
    !matches!(
        setting.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

pub fn metadata(name: &str) -> Option<BuiltinMetadata> {
    metadata_with_flags(
        name,
        bibtex_enabled(),
        lean_blueprint_enabled(),
        true,
    )
}

fn metadata_with_flags(
    name: &str,
    bibtex_enabled: bool,
    lean_blueprint_enabled: bool,
    nbconvertrs_enabled: bool,
) -> Option<BuiltinMetadata> {
    #[cfg(not(feature = "notebooks"))]
    let _ = nbconvertrs_enabled;

    match name {
        "sphinxdocrs::extensions::bibtex"
        | "sphinxdocrs.extensions.bibtex"
        | "sphinxcontrib.bibtex"
            if bibtex_enabled =>
        {
            Some(bibtex::METADATA)
        }
        "sphinxdocrs::extensions::docindex" | "sphinxdocrs.extensions.docindex" => {
            Some(docindex::METADATA)
        }
        #[cfg(feature = "notebooks")]
        "sphinxdocrs::extensions::nbconvertrs"
        | "sphinxdocrs.extensions.nbconvertrs"
        | "nbconvertrs"
            if nbconvertrs_enabled =>
        {
            Some(nbconvertrs::METADATA)
        }
        "sphinxdocrs::extensions::webmcp" | "sphinxdocrs.extensions.webmcp" => {
            Some(webmcp::METADATA)
        }
        "sphinxdocrs::extensions::lean_blueprint"
        | "sphinxdocrs.extensions.lean_blueprint"
        | "sphinxcontrib_lean_blueprint_rs"
        | "sphinxcontrib.lean_blueprint"
            if lean_blueprint_enabled =>
        {
            Some(lean_blueprint::METADATA)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{bibliography_extension_enabled, metadata_with_flags};

    #[test]
    fn bibliography_extension_setting_defaults_on_and_can_be_disabled() {
        assert!(bibliography_extension_enabled(None));
        assert!(bibliography_extension_enabled(Some("1")));
        assert!(!bibliography_extension_enabled(Some("0")));
    }

    #[test]
    fn disabled_extensions_fall_back_to_the_python_extension_path() {
        assert!(metadata_with_flags("sphinxdocrs.bibtex", false, true, true).is_none());
        assert!(metadata_with_flags("sphinxcontrib.bibtex", false, true, true).is_none());
        assert!(
            metadata_with_flags("sphinxdocrs.extensions.docindex", false, true, true).is_some()
        );
        assert!(metadata_with_flags("sphinxcontrib.lean_blueprint", true, false, true).is_none());
        assert!(metadata_with_flags("sphinxcontrib_lean_blueprint_rs", true, true, true).is_some());
        #[cfg(feature = "notebooks")]
        {
            assert!(metadata_with_flags("nbconvertrs", true, true, false).is_none());
            assert!(metadata_with_flags("nbconvertrs", true, true, true).is_some());
        }
    }

    #[cfg(feature = "notebooks")]
    #[test]
    fn notebook_extension_toggle_defaults_on_and_recognizes_false_values() {
        assert!(super::nbconvertrs_enabled_with_env(None));
        assert!(super::nbconvertrs_enabled_with_env(Some("1")));
        assert!(!super::nbconvertrs_enabled_with_env(Some("0")));
        assert!(!super::nbconvertrs_enabled_with_env(Some("false")));
        assert!(!super::nbconvertrs_enabled_with_env(Some("off")));
    }
}

pub fn setup(name: &str, app: &mut SphinxApp) -> Result<bool, AppError> {
    match name {
        "sphinxdocrs::extensions::bibtex"
        | "sphinxdocrs.extensions.bibtex"
        | "sphinxcontrib.bibtex" => {
            bibtex::setup(app)?;
            Ok(true)
        }
        "sphinxdocrs::extensions::docindex" | "sphinxdocrs.extensions.docindex" => {
            docindex::setup(app)?;
            Ok(true)
        }
        #[cfg(feature = "notebooks")]
        "sphinxdocrs::extensions::nbconvertrs"
        | "sphinxdocrs.extensions.nbconvertrs"
        | "nbconvertrs" => {
            nbconvertrs::setup(app)?;
            Ok(true)
        }
        "sphinxdocrs::extensions::webmcp" | "sphinxdocrs.extensions.webmcp" => {
            webmcp::setup(app)?;
            Ok(true)
        }
        "sphinxdocrs::extensions::lean_blueprint"
        | "sphinxdocrs.extensions.lean_blueprint"
        | "sphinxcontrib_lean_blueprint_rs"
        | "sphinxcontrib.lean_blueprint" => {
            lean_blueprint::setup(app)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub fn build_finished(app: &SphinxApp) -> Result<(), AppError> {
    let bibliography_requested = app.config.extensions().iter().any(|name| {
        matches!(
            name.as_str(),
            "sphinxdocrs::extensions::bibtex"
                | "sphinxdocrs.extensions.bibtex"
                | "sphinxcontrib.bibtex"
        )
    });
    if !bibtex_enabled()
        && !bibliography_requested
        && !app
            .native_extensions
            .contains("sphinxdocrs::extensions::bibtex")
    {
        remove_stale_bibliography_exports(&app.outdir)?;
    }
    #[cfg(feature = "csl-citeproc")]
    if app
        .native_extensions
        .contains("sphinxdocrs::extensions::bibtex")
    {
        bibtex::build_finished(app)?;
    }
    if app
        .native_extensions
        .contains("sphinxdocrs::extensions::docindex")
    {
        docindex::build_finished(app)?;
    }
    if app
        .native_extensions
        .contains("sphinxdocrs::extensions::webmcp")
    {
        webmcp::build_finished(app)?;
    }
    if app
        .native_extensions
        .contains("sphinxdocrs::extensions::lean_blueprint")
        || app
            .native_extensions
            .contains("sphinxcontrib_lean_blueprint_rs")
        || app
            .native_extensions
            .contains("sphinxcontrib.lean_blueprint")
    {
        lean_blueprint::build_finished(app)?;
    }
    Ok(())
}

fn remove_stale_bibliography_exports(outdir: &Path) -> std::io::Result<()> {
    for filename in ["bibliography.tex", "bibliography.jsonld"] {
        match std::fs::remove_file(outdir.join(filename)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod stale_export_tests {
    use super::remove_stale_bibliography_exports;

    #[test]
    fn removes_only_generated_bibliography_exports() {
        let outdir = tempfile::tempdir().unwrap();
        for filename in [
            "bibliography.html",
            "bibliography.tex",
            "bibliography.jsonld",
        ] {
            std::fs::write(outdir.path().join(filename), "stale").unwrap();
        }

        remove_stale_bibliography_exports(outdir.path()).unwrap();

        assert!(outdir.path().join("bibliography.html").exists());
        assert!(!outdir.path().join("bibliography.tex").exists());
        assert!(!outdir.path().join("bibliography.jsonld").exists());

        // Calling again when exports are absent hits the NotFound arm cleanly.
        remove_stale_bibliography_exports(outdir.path()).unwrap();

        // When bibliography.tex is a non-empty directory, remove_file fails with an error.
        let dir_conflict = outdir.path().join("bibliography.tex");
        std::fs::create_dir(&dir_conflict).unwrap();
        std::fs::write(dir_conflict.join("keep"), "x").unwrap();
        assert!(remove_stale_bibliography_exports(outdir.path()).is_err());
    }

    #[test]
    fn build_finished_dispatches_docindex_and_lean_blueprint_aliases() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("index.rst"), "Hi\n==\n").unwrap();
        let out = tempfile::tempdir().unwrap();
        let dt = tempfile::tempdir().unwrap();
        let mut app = crate::application::SphinxApp::new(
            src.path(),
            out.path(),
            dt.path(),
            "html",
            std::collections::HashMap::new(),
        )
        .unwrap();
        app.native_extensions
            .insert("sphinxdocrs::extensions::docindex".to_string());
        app.native_extensions
            .insert("sphinxcontrib_lean_blueprint_rs".to_string());
        super::build_finished(&app).unwrap();

        app.native_extensions
            .remove("sphinxcontrib_lean_blueprint_rs");
        app.native_extensions
            .insert("sphinxcontrib.lean_blueprint".to_string());
        super::build_finished(&app).unwrap();
    }
}
