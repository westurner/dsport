//! `sphinxdocrs::builders::text` — Rust port of
//! `sphinx.builders.text.TextBuilder`.
//!
//! Thin wrapper over `docutilsrs::text` (see that module's own doc comment
//! for the accepted simplifications: no line wrapping, no real table
//! drawing). One `<docname>.txt` file is written per document.
//!
//! ## What is ported
//!
//! | upstream symbol | Rust target | notes |
//! | --- | --- | --- |
//! | `TextBuilder.name` | `"text"` | constant |
//! | `TextBuilder.format` | `"text"` | constant |
//! | `TextBuilder.out_suffix` | `".txt"` | constant |
//! | `TextBuilder.get_target_uri` | [`TextBuilder::get_target_uri`] | returns `""` (matches upstream: text output has no meaningful cross-doc URIs) |
//! | `TextBuilder.write_doc` | [`TextBuilder::build_doc`] | parse → `docutilsrs::text` → write `<docname>.txt` |

use std::path::{Path, PathBuf};

use docutilsrs::{TitlePromotion, parse_rst_with_options, text};

use super::{BuildError, BuildResult, Builder};
use crate::environment::BuildEnvironment;

/// Plain-text builder.
#[derive(Debug, Default)]
pub struct TextBuilder;

impl TextBuilder {
    pub fn new() -> Self {
        Self
    }

    fn write_tree(
        docname: &str,
        tree: &docutilsrs::Doctree,
        outdir: &Path,
    ) -> Result<(), BuildError> {
        let output = text(tree);
        let rel: PathBuf = docname.split('/').collect::<PathBuf>();
        let out_path = outdir.join(rel).with_extension("txt");
        std::fs::create_dir_all(out_path.parent().expect("output path has a parent"))?;
        std::fs::write(&out_path, output.as_bytes())?;
        Ok(())
    }
}

impl Builder for TextBuilder {
    fn name(&self) -> &str {
        "text"
    }
    fn format(&self) -> &str {
        "text"
    }
    fn out_suffix(&self) -> &str {
        ".txt"
    }

    /// Mirrors `TextBuilder.get_target_uri`, which always returns `""`.
    fn get_target_uri(&self, _docname: &str) -> String {
        String::new()
    }

    fn build_doc(&self, docname: &str, source: &str, outdir: &Path) -> Result<(), BuildError> {
        let tree = parse_rst_with_options(source, docname, TitlePromotion::Preserve);
        Self::write_tree(docname, &tree, outdir)
    }

    fn build_all(
        &self,
        srcdir: &Path,
        outdir: &Path,
        env: &BuildEnvironment,
    ) -> Result<BuildResult, BuildError> {
        let mut result = BuildResult::default();
        let docnames: Vec<String> = if !env.all_docs.is_empty() {
            env.all_docs.keys().cloned().collect()
        } else {
            super::html::discover_docnames_pub(srcdir, &env.config)
        };
        std::fs::create_dir_all(outdir)?;
        for docname in &docnames {
            if env.has_stored_doctree(docname) {
                let mut tree = env.get_and_resolve_doctree(docname)?;
                env.resolve_toctree_nodes(&mut tree, docname);
                Self::write_tree(docname, &tree, outdir)?;
            } else {
                let src_path =
                    super::html::src_path_for_docname_with_suffixes(srcdir, docname, &env.config)?;
                let source =
                    crate::environment::read_source_file(&src_path, &env.config.source_encoding())
                        .map_err(|e| {
                            BuildError::Other(format!("failed to read {}: {e}", src_path.display()))
                        })?;
                self.build_doc(docname, &source, outdir)?;
            }
            result.written += 1;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn name_format_and_suffix() {
        let b = TextBuilder::new();
        assert_eq!(b.name(), "text");
        assert_eq!(b.format(), "text");
        assert_eq!(b.out_suffix(), ".txt");
    }

    #[test]
    fn get_target_uri_is_always_empty() {
        let b = TextBuilder::new();
        assert_eq!(b.get_target_uri("index"), "");
        assert_eq!(b.get_target_uri("guide/intro"), "");
    }

    #[test]
    fn build_doc_writes_txt_file_with_expected_content() {
        let tmp = TempDir::new().unwrap();
        TextBuilder::new()
            .build_doc("index", "Title\n=====\n\nHello *world*.\n", tmp.path())
            .unwrap();
        let out = std::fs::read_to_string(tmp.path().join("index.txt")).unwrap();
        // Real Sphinx never promotes a document's title (`doctitle_xform =
        // False`), so the lone top-level heading stays a real depth-0
        // section and uses the first `text_sectionchars` entry ('*').
        assert!(out.starts_with("Title\n*****\n"));
        assert!(out.contains("Hello *world*."));
    }

    #[test]
    fn build_doc_creates_nested_directories() {
        let tmp = TempDir::new().unwrap();
        TextBuilder::new()
            .build_doc("guide/intro", "Intro\n=====\n\nBody.\n", tmp.path())
            .unwrap();
        assert!(tmp.path().join("guide/intro.txt").exists());
    }

    #[test]
    fn build_all_discovers_and_writes_every_doc() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("index.rst"), "Index\n=====\n\nA.\n").unwrap();
        std::fs::write(tmp.path().join("other.rst"), "Other\n=====\n\nB.\n").unwrap();
        let outdir = tmp.path().join("_out");
        let config = crate::config::SphinxConfig::new_defaults();
        let project =
            crate::environment::EnvProject::new(tmp.path(), &[(".rst", "restructuredtext")]);
        let env = crate::environment::BuildEnvironment::new(config, project, tmp.path(), &outdir);
        let result = TextBuilder::new()
            .build_all(tmp.path(), &outdir, &env)
            .unwrap();
        assert_eq!(result.written, 2);
        assert!(outdir.join("index.txt").exists());
        assert!(outdir.join("other.txt").exists());
    }

    #[test]
    fn build_all_uses_explicit_docnames_and_reports_missing_sources() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("index.rst"), "Index\n=====\n").unwrap();
        let outdir = tmp.path().join("_out");
        let config = crate::config::SphinxConfig::new_defaults();
        let project =
            crate::environment::EnvProject::new(tmp.path(), &[(".rst", "restructuredtext")]);
        let mut env =
            crate::environment::BuildEnvironment::new(config, project, tmp.path(), &outdir);
        env.all_docs.insert("index".into(), 1);
        assert_eq!(
            TextBuilder::new()
                .build_all(tmp.path(), &outdir, &env)
                .unwrap()
                .written,
            1
        );
        env.all_docs.insert("missing".into(), 1);
        assert!(
            TextBuilder::new()
                .build_all(tmp.path(), &outdir, &env)
                .is_err()
        );
        std::fs::write(tmp.path().join("bad.rst"), [0xff]).unwrap();
        env.all_docs.clear();
        env.all_docs.insert("bad".into(), 1);
        assert!(
            TextBuilder::new()
                .build_all(tmp.path(), &outdir, &env)
                .is_err()
        );

        env.all_docs.clear();
        let tree = docutilsrs::parse_rst("Stored\n======\n\nBody.\n");
        env.store_doctree("stored", &tree).unwrap();
        env.all_docs.insert("stored".into(), 1);
        assert_eq!(
            TextBuilder::new()
                .build_all(tmp.path(), &outdir, &env)
                .unwrap()
                .written,
            1
        );
        assert!(outdir.join("stored.txt").exists());
    }
}
