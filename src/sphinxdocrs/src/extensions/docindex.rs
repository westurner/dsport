//! Native DocIndex Sphinx extension.

use std::fs;

use docindexrs_native::NativeDocIndex;

use crate::application::{AppError, SphinxApp};

pub const METADATA: super::BuiltinMetadata = super::BuiltinMetadata {
    name: "sphinxdocrs::extensions::docindex",
    version: "0.1.0",
    parallel_read_safe: true,
    parallel_write_safe: true,
};

pub fn setup(app: &mut SphinxApp) -> Result<(), AppError> {
    let _ = app;
    Ok(())
}

pub fn build_finished(app: &SphinxApp) -> Result<(), AppError> {
    if !matches!(app.buildername.as_str(), "html" | "singlehtml" | "dirhtml") {
        return Ok(());
    }
    if !app
        .config
        .get("docindex_enabled")
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
    {
        return Ok(());
    }
    let mut index = NativeDocIndex::new();
    index
        .index_directory(&app.outdir)
        .map_err(|error| AppError::Extension(error.to_string()))?;
    index.add_documents(&app.docindex_contributions());
    if app
        .config
        .get("docindex_artifact_enabled")
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
    {
        let artifact_path = app
            .config
            .get("docindex_artifact_path")
            .and_then(|value| value.as_str().map(std::path::PathBuf::from))
            .unwrap_or_else(|| std::path::PathBuf::from("_static/docindex.json"));
        let artifact_path = if artifact_path.is_absolute() {
            artifact_path
        } else {
            app.outdir.join(artifact_path)
        };
        if let Some(parent) = artifact_path.parent() {
            fs::create_dir_all(parent)?;
        }
        index
            .write_artifact(artifact_path)
            .map_err(|error| AppError::Extension(error.to_string()))?;
    }
    if app
        .config
        .get("docindex_rdf_hdt_enabled")
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
    {
        let static_dir = app.outdir.join("_static");
        fs::create_dir_all(&static_dir)?;
        index
            .write_hdt(static_dir.join("docindex.hdt"))
            .map_err(|error| AppError::Extension(error.to_string()))?;
    }
    Ok(())
}

/// A search result returned by querying a built DocIndex JSON artifact
/// (`_static/docindex.json`), gated behind the `docindex-search` feature.
#[cfg(feature = "docindex-search")]
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DocIndexHit {
    pub id: String,
    pub document_type: String,
    pub title: String,
    pub url: Option<String>,
    pub source_uri: Option<String>,
    pub content_snippet: String,
    pub relevance_score: f64,
    pub matched_fields: Vec<String>,
    pub artifact_path: String,
}

#[cfg(feature = "docindex-search")]
pub fn parse_docindex_document_type(
    raw: &str,
) -> Result<docindexrs_native::DocumentType, String> {
    use docindexrs_native::DocumentType;
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "chat" => Ok(DocumentType::Chat),
        "chat_input" => Ok(DocumentType::ChatInput),
        "chat_thinking" => Ok(DocumentType::ChatThinking),
        "chat_output" => Ok(DocumentType::ChatOutput),
        "sphinx_rst" | "rst" => Ok(DocumentType::SphinxRst),
        "sphinx_md" | "md" | "markdown" => Ok(DocumentType::SphinxMd),
        "sphinx_nb" | "nb" | "notebook" => Ok(DocumentType::SphinxNb),
        "sphinx_html" | "html" => Ok(DocumentType::SphinxHtml),
        "bibliography_entry" | "bibtex" | "bib" => Ok(DocumentType::BibliographyEntry),
        "docling" => Ok(DocumentType::Docling),
        "json" => Ok(DocumentType::Json),
        _ => Err(format!("unknown docindex document type: {raw:?}")),
    }
}

/// Discover a built `docindexrs` artifact (`_static/docindex.json`), returning
/// `Ok(None)` when no explicit path was passed and no artifact exists.
#[cfg(feature = "docindex-search")]
pub fn discover_docindex_artifact(
    explicit: Option<&std::path::Path>,
    srcdir: Option<&std::path::Path>,
    doctreedir: Option<&std::path::Path>,
    configured_artifact_path: Option<&str>,
) -> Result<Option<std::path::PathBuf>, String> {
    let artifact_rel = configured_artifact_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("_static/docindex.json");

    if let Some(p) = explicit {
        if p.is_file() {
            return Ok(Some(p.to_path_buf()));
        }
        if p.is_dir() {
            for rel in [
                artifact_rel,
                "_static/docindex.json",
                "docindex.json",
                "_build/html/_static/docindex.json",
                "html/_static/docindex.json",
            ] {
                let candidate = p.join(rel);
                if candidate.is_file() {
                    return Ok(Some(candidate));
                }
            }
            return Err(format!("no docindex.json artifact found in {}", p.display()));
        }
        return Err(format!("docindex artifact path not found: {}", p.display()));
    }

    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    let cfg_path = std::path::Path::new(artifact_rel);
    if cfg_path.is_absolute() {
        candidates.push(cfg_path.to_path_buf());
    }

    if let Some(dt) = doctreedir
        && let Some(parent) = dt.parent()
    {
        for dir_name in ["html", "dirhtml", "singlehtml"] {
            candidates.push(parent.join(dir_name).join(artifact_rel));
            candidates.push(parent.join(dir_name).join("_static/docindex.json"));
        }
    }

    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Some(src) = srcdir {
        roots.push(src.to_path_buf());
        if let Some(parent) = src.parent() {
            roots.push(parent.to_path_buf());
        }
    } else if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.clone());
        roots.push(cwd.join("docs"));
    }

    for root in roots {
        candidates.push(root.join(artifact_rel));
        candidates.push(root.join("docindex.json"));
        for prefix in [
            "_build/html",
            "_build/dirhtml",
            "_build/singlehtml",
            "build/html",
            ".build/html",
        ] {
            candidates.push(root.join(prefix).join(artifact_rel));
            candidates.push(root.join(prefix).join("_static/docindex.json"));
        }
    }

    Ok(candidates.into_iter().find(|p| p.is_file()))
}

/// Read and query a built `docindex.json` artifact via `docindexrs-native`.
#[cfg(feature = "docindex-search")]
pub fn search_docindex_artifact(
    artifact_path: &std::path::Path,
    query: &str,
    document_type: Option<docindexrs_native::DocumentType>,
    limit: usize,
) -> Result<Vec<DocIndexHit>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let index = NativeDocIndex::read_artifact(artifact_path)
        .map_err(|e| format!("failed to read docindex artifact {}: {e}", artifact_path.display()))?;
    let q = docindexrs_native::SearchQuery {
        text: trimmed.to_string(),
        limit,
        offset: 0,
        document_type,
    };
    let artifact_display = artifact_path.to_string_lossy().replace('\\', "/");
    Ok(index
        .search(&q)
        .into_iter()
        .map(|res| {
            let doc_type = serde_json::to_value(res.document_type)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| format!("{:?}", res.document_type).to_ascii_lowercase());
            DocIndexHit {
                id: res.id,
                document_type: doc_type,
                title: res.title,
                url: res.url,
                source_uri: res.source_uri,
                content_snippet: res.content_snippet,
                relevance_score: res.relevance_score,
                matched_fields: res.matched_fields,
                artifact_path: artifact_display.clone(),
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigVal;
    use std::collections::HashMap;

    fn app(builder: &str) -> (tempfile::TempDir, tempfile::TempDir, SphinxApp) {
        let src = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let doctrees = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("index.rst"), "Index\n=====\n").unwrap();
        let app = SphinxApp::new(
            src.path(),
            out.path(),
            doctrees.path(),
            builder,
            HashMap::new(),
        )
        .unwrap();
        (src, out, app)
    }

    #[test]
    fn setup_is_a_successful_noop() {
        let (_src, _out, mut app) = app("html");
        setup(&mut app).unwrap();
    }

    #[test]
    fn build_finished_skips_non_html_and_disabled_index() {
        let (_src, _out, latex_app) = app("latex");
        build_finished(&latex_app).unwrap();

        let (_src, _out, mut app) = app("html");
        app.config.set("docindex_enabled", ConfigVal::Bool(false));
        build_finished(&app).unwrap();
    }

    #[test]
    fn build_finished_writes_relative_artifact_and_hdt() {
        let (_src, out, mut app) = app("html");
        app.config.set(
            "docindex_artifact_path",
            ConfigVal::Str("metadata/index.json".into()),
        );
        build_finished(&app).unwrap();
        assert!(out.path().join("metadata/index.json").is_file());
        assert!(out.path().join("_static/docindex.hdt").is_file());
    }

    #[test]
    fn build_finished_writes_absolute_artifact_without_hdt() {
        let (_src, out, mut app) = app("singlehtml");
        let artifact = out.path().join("absolute.json");
        app.config.set(
            "docindex_artifact_path",
            ConfigVal::Str(artifact.to_string_lossy().into_owned()),
        );
        app.config
            .set("docindex_rdf_hdt_enabled", ConfigVal::Bool(false));
        build_finished(&app).unwrap();
        assert!(artifact.is_file());
        assert!(!out.path().join("_static/docindex.hdt").exists());
    }

    #[test]
    fn build_finished_can_disable_artifact_but_keep_hdt() {
        let (_src, out, mut app) = app("html");
        app.config
            .set("docindex_artifact_enabled", ConfigVal::Bool(false));
        build_finished(&app).unwrap();
        assert!(!out.path().join("_static/docindex.json").exists());
        assert!(out.path().join("_static/docindex.hdt").is_file());
    }

    #[test]
    fn build_finished_indexes_structured_extension_contributions() {
        let (_src, out, app) = app("html");
        let mut metadata = docindexrs_native::DocumentMetadata::default();
        metadata
            .identifiers
            .insert("doi".into(), "10.1000/example".into());
        metadata
            .relationships
            .insert("cited_by".into(), vec!["index.html".into()]);
        app.contribute_docindex_document(docindexrs_native::Document {
            id: "bibtex:sample".into(),
            document_type: docindexrs_native::DocumentType::BibliographyEntry,
            title: "A Sample Work".into(),
            content: "A Sample Work\nAda Lovelace\n1843".into(),
            filename: "bibtex:sample".into(),
            url: Some("https://doi.org/10.1000/example".into()),
            summary: None,
            code_snippets: Vec::new(),
            metadata,
            build_id: None,
        });

        build_finished(&app).unwrap();

        let index =
            NativeDocIndex::read_artifact(out.path().join("_static/docindex.json")).unwrap();
        let entry = index.index().get("bibtex:sample").unwrap();
        assert_eq!(
            entry.document_type,
            docindexrs_native::DocumentType::BibliographyEntry
        );
        assert_eq!(entry.metadata.identifiers["doi"], "10.1000/example");
        assert_eq!(entry.metadata.relationships["cited_by"], ["index.html"]);
    }

    #[cfg(unix)]
    #[test]
    fn build_finished_converts_indexing_errors_to_extension_errors() {
        let (_src, out, app) = app("html");
        std::os::unix::fs::symlink(
            out.path().join("missing.html"),
            out.path().join("broken.html"),
        )
        .unwrap();

        let error = build_finished(&app).unwrap_err();
        assert!(matches!(error, AppError::Extension(message) if !message.is_empty()));
    }
}
