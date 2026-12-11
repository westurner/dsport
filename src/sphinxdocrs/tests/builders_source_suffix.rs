//! Regression coverage for the source discovery exercised by Sphinx's
//! `test_build_all.py` fixture: configured suffixes and non-ASCII docnames.

use std::collections::HashMap;
use std::path::PathBuf;

use tempfile::TempDir;

use sphinxdocrs::builders::Builder;
use sphinxdocrs::builders::html::HtmlBuilder;
use sphinxdocrs::builders::pseudoxml::PseudoxmlBuilder;
use sphinxdocrs::builders::text::TextBuilder;
use sphinxdocrs::builders::xml::XmlBuilder;
use sphinxdocrs::config::{ConfigVal, SphinxConfig};
use sphinxdocrs::environment::{BuildEnvironment, EnvProject};

struct FixtureNativeParser;

impl docutilsrs::plugins::NativeSourceParser for FixtureNativeParser {
    fn name(&self) -> &str {
        "sphinxdocrs-test-native-parser"
    }

    fn supported_filetypes(&self) -> &[&str] {
        &["fixture-native"]
    }

    fn suffixes(&self) -> &[&str] {
        &[".fixture-native"]
    }

    fn parse(
        &self,
        source: &str,
        source_path: &str,
        options: &docutilsrs::ParserOptions,
    ) -> Result<docutilsrs::plugins::ParsedSource, String> {
        let mut tree = docutilsrs::Doctree::new_document(source_path);
        let document = tree.root();
        let paragraph = tree.append(document, docutilsrs::NodeKind::Paragraph);
        tree.append(paragraph, docutilsrs::NodeKind::Text(source.to_owned()));
        tree.append(
            paragraph,
            docutilsrs::NodeKind::Text(format!(" raw={}", options.raw_enabled)),
        );
        Ok(docutilsrs::plugins::ParsedSource {
            tree,
            included_files: vec![PathBuf::from("included.md")],
        })
    }
}

#[test]
fn build_all_honors_configured_suffix_for_all_simple_builders() {
    let src = TempDir::new().unwrap();
    let unicode_docname = "日本語";
    std::fs::write(
        src.path().join("index.txt"),
        "Welcome\n=======\n\nHomepage.\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join(format!("{unicode_docname}.txt")),
        "Non-ASCII page\n================\n",
    )
    .unwrap();

    let builders: [(&dyn Builder, &str); 4] = [
        (&HtmlBuilder::new(), ".html"),
        (&TextBuilder::new(), ".txt"),
        (&XmlBuilder::new(), ".xml"),
        (&PseudoxmlBuilder::new(), ".pseudoxml"),
    ];

    for (builder, output_suffix) in builders {
        let out = TempDir::new().unwrap();
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::List(vec![
                ConfigVal::Str(".rst".into()),
                ConfigVal::Str(".txt".into()),
            ]),
        );
        let project = EnvProject::new(src.path(), &[(".txt", "restructuredtext")]);
        let env = BuildEnvironment::new(config, project, src.path(), out.path());

        let result = builder
            .build_all(src.path(), out.path(), &env)
            .unwrap_or_else(|error| panic!("{} build failed: {error}", builder.name()));

        assert_eq!(
            result.written,
            2,
            "{} should build both documents",
            builder.name()
        );
        assert!(
            out.path().join(format!("index{output_suffix}")).exists(),
            "{} index output is missing",
            builder.name()
        );
        assert!(
            out.path()
                .join(format!("{unicode_docname}{output_suffix}"))
                .exists(),
            "{} Unicode output is missing",
            builder.name()
        );
    }
}

#[test]
fn sphinx_dispatches_configured_suffixes_to_registered_native_parsers() {
    docutilsrs::plugins::register_native_parser(Box::new(FixtureNativeParser)).unwrap();
    let src = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    let config = SphinxConfig::new(
        HashMap::from([
            (
                "source_suffix".into(),
                ConfigVal::Map(vec![(
                    ".fixture-native".into(),
                    ConfigVal::Str("fixture-native".into()),
                )]),
            ),
            ("raw_enabled".into(), ConfigVal::Bool(false)),
        ]),
        HashMap::new(),
    );
    let project = EnvProject::new(src.path(), &[(".fixture-native", "fixture-native")]);
    let env = BuildEnvironment::new(config, project, src.path(), doctrees.path());

    let tree = env.parse_source("page", "parsed by extension").unwrap();
    let text = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(text, "parsed by extension raw=false");
}
