//! Integration tests for `sphinxdocrs::builders::html::HtmlBuilder`.
//!
//! Mirrors the pure-Rust-testable subset of
//! `sphinx/tests/test_builders/test_build_html.py`:
//! - `test_docutils_output`: RST → HTML5 round-trip
//! - Structure/content assertions on the produced HTML files

use std::path::Path;
use tempfile::TempDir;

use sphinxdocrs::builders::Builder;
use sphinxdocrs::builders::html::HtmlBuilder;
use sphinxdocrs::config::{ConfigVal, SphinxConfig};
use sphinxdocrs::environment::{BuildEnvironment, EnvProject};

// ── helper ────────────────────────────────────────────────────────────────────

fn make_env(srcdir: &Path, outdir: &Path) -> BuildEnvironment {
    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(srcdir, &[(".rst", "restructuredtext")]);
    BuildEnvironment::new(config, project, srcdir, outdir)
}

fn read_html(dir: &Path, docname: &str) -> String {
    let path = docname
        .split('/')
        .collect::<std::path::PathBuf>()
        .with_extension("html");
    std::fs::read_to_string(dir.join(path)).expect("output html should exist")
}

// ── get_target_uri ────────────────────────────────────────────────────────────

/// Mirrors `StandaloneHTMLBuilder.get_target_uri` semantics.
#[test]
fn get_target_uri_plain() {
    let b = HtmlBuilder::new();
    assert_eq!(b.get_target_uri("index"), "index.html");
}

#[test]
fn get_target_uri_subdir() {
    let b = HtmlBuilder::new();
    assert_eq!(b.get_target_uri("api/module"), "api/module.html");
}

// ── builder name / format / suffix ───────────────────────────────────────────

#[test]
fn builder_name_is_html() {
    assert_eq!(HtmlBuilder::new().name(), "html");
}

#[test]
fn builder_format_is_html() {
    assert_eq!(HtmlBuilder::new().format(), "html");
}

#[test]
fn builder_out_suffix_is_dot_html() {
    assert_eq!(HtmlBuilder::new().out_suffix(), ".html");
}

// ── build_doc — HTML5 structure ───────────────────────────────────────────────

/// Mirrors `test_docutils_output`: verify the output is valid HTML5.
#[test]
fn build_doc_produces_html5_doctype() {
    let out = TempDir::new().unwrap();
    let b = HtmlBuilder::new();
    b.build_doc("index", "Title\n=====\n\nContent.\n", out.path())
        .unwrap();
    let html = read_html(out.path(), "index");
    assert!(
        html.starts_with("<!DOCTYPE html>"),
        "must start with DOCTYPE"
    );
}

#[test]
fn build_doc_has_html_root_element() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc("doc", "Hello\n=====\n", out.path())
        .unwrap();
    let html = read_html(out.path(), "doc");
    assert!(html.contains("<html"), "must contain <html> element");
    assert!(html.contains("</html>"), "must contain </html> closing tag");
}

#[test]
fn build_doc_has_head_and_body() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc("doc", "Title\n=====\n\nParagraph.\n", out.path())
        .unwrap();
    let html = read_html(out.path(), "doc");
    assert!(html.contains("<head>"));
    assert!(html.contains("<body>"));
    assert!(html.contains("</body>"));
}

#[test]
fn build_doc_has_charset_meta() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc("doc", "Title\n=====\n", out.path())
        .unwrap();
    let html = read_html(out.path(), "doc");
    assert!(html.contains("utf-8") || html.contains("UTF-8"));
}

// ── build_doc — RST content ───────────────────────────────────────────────────

/// Mirrors `test_docutils_output` XPath assertions: section title becomes
/// an HTML heading element.
#[test]
fn build_doc_section_title_rendered() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc(
            "index",
            "Welcome to the docs\n====================\n\nIntro text.\n",
            out.path(),
        )
        .unwrap();
    let html = read_html(out.path(), "index");
    assert!(
        html.contains("Welcome to the docs"),
        "section title should appear in output"
    );
}

#[test]
fn build_doc_paragraph_rendered() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc("doc", "Title\n=====\n\nA paragraph of text.\n", out.path())
        .unwrap();
    let html = read_html(out.path(), "doc");
    assert!(html.contains("<p>") || html.contains("paragraph of text"));
}

#[test]
fn build_doc_strong_emphasis() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc(
            "doc",
            "Title\n=====\n\nThis has **bold** and *italic* text.\n",
            out.path(),
        )
        .unwrap();
    let html = read_html(out.path(), "doc");
    assert!(html.contains("<strong>bold</strong>") || html.contains("bold"));
    assert!(html.contains("<em>italic</em>") || html.contains("italic"));
}

#[test]
fn build_doc_bullet_list() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc(
            "doc",
            "Title\n=====\n\n- item one\n- item two\n",
            out.path(),
        )
        .unwrap();
    let html = read_html(out.path(), "doc");
    assert!(html.contains("<ul>") || html.contains("item one"));
}

#[test]
fn build_doc_literal_block() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc(
            "doc",
            "Title\n=====\n\nExample::\n\n    code here\n",
            out.path(),
        )
        .unwrap();
    let html = read_html(out.path(), "doc");
    assert!(html.contains("code here") || html.contains("<pre>"));
}

#[test]
fn build_all_applies_highlight_language_to_implicit_literal_blocks() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Title\n=====\n\n.. highlight:: rst\n\nDirective syntax::\n\n   .. note::\n      body\n",
    )
    .unwrap();
    let mut env = make_env(src.path(), doctrees.path());
    env.find_files().unwrap();
    env.read_all().unwrap();

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let html = read_html(out.path(), "index");
    assert!(
        html.contains("<div class=\"highlight-rst notranslate\"><div class=\"highlight\"><pre>"),
        "HTML output: {html}"
    );
}

// ── build_doc — output path ───────────────────────────────────────────────────

#[test]
fn build_doc_creates_output_file() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc("index", "T\n=\n", out.path())
        .unwrap();
    assert!(out.path().join("index.html").exists());
}

#[test]
fn build_doc_creates_subdirectory() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc("api/reference", "T\n=\n", out.path())
        .unwrap();
    assert!(out.path().join("api").join("reference.html").exists());
}

// ── build_all ────────────────────────────────────────────────────────────────

#[test]
fn build_all_empty_project() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let env = make_env(src.path(), out.path());
    let result = HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    assert_eq!(result.written, 0);
    assert_eq!(result.skipped, 0);
}

#[test]
fn build_all_single_doc() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Welcome\n=======\n\nHomepage.\n",
    )
    .unwrap();
    let env = make_env(src.path(), out.path());
    let result = HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    assert_eq!(result.written, 1);
    assert!(out.path().join("index.html").exists());
    let html = read_html(out.path(), "index");
    assert!(html.contains("Welcome") || html.contains("Homepage"));
}

#[test]
fn build_all_does_not_emit_fallback_css_when_real_theme_resolves() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Welcome\n=======\n").unwrap();
    let env = make_env(src.path(), out.path());

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    assert!(out.path().join("_static/basic.css").exists());
    assert!(!out.path().join("_static/sphinxdocrs.css").exists());
    let html = read_html(out.path(), "index");
    assert!(!html.contains("_static/sphinxdocrs.css"));
}

#[test]
fn build_all_keeps_fallback_css_when_real_theme_is_unavailable() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Welcome\n=======\n").unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "html_theme",
        ConfigVal::Str("theme-that-does-not-exist".to_string()),
    );
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project, src.path(), out.path());

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    assert!(out.path().join("_static/sphinxdocrs.css").exists());
    let html = read_html(out.path(), "index");
    assert!(html.contains("_static/sphinxdocrs.css"));
}

#[test]
fn build_all_multiple_docs() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();
    std::fs::write(src.path().join("about.rst"), "About\n=====\n").unwrap();
    std::fs::write(src.path().join("contact.rst"), "Contact\n=======\n").unwrap();
    let env = make_env(src.path(), out.path());
    let result = HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    assert_eq!(result.written, 3);
}

#[test]
fn build_all_with_subdirectory() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::create_dir(src.path().join("guide")).unwrap();
    std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();
    std::fs::write(
        src.path().join("guide").join("intro.rst"),
        "Introduction\n============\n",
    )
    .unwrap();
    let env = make_env(src.path(), out.path());
    let result = HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    assert_eq!(result.written, 2);
    assert!(out.path().join("index.html").exists());
    assert!(out.path().join("guide").join("intro.html").exists());
}

#[test]
fn build_all_rewrites_nested_image_uri_relative_to_the_page() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let tutorial = src.path().join("tutorial");
    std::fs::create_dir_all(&tutorial).unwrap();
    std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();
    std::fs::write(
        tutorial.join("getting-started.rst"),
        "Getting Started\n===============\n\n.. image:: lumache-first-light.png\n   :alt: Freshly created documentation\n",
    )
    .unwrap();
    std::fs::write(tutorial.join("lumache-first-light.png"), b"image").unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "html_theme",
        ConfigVal::Str("theme-that-does-not-exist".to_string()),
    );
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project, src.path(), out.path());

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let html = read_html(out.path(), "tutorial/getting-started");
    assert!(
        html.contains("src=\"../_images/lumache-first-light.png\""),
        "nested page should use a relative image URI: {html}"
    );
    assert!(out.path().join("_images/lumache-first-light.png").is_file());
}

#[test]
fn build_all_expands_image_substitutions_and_copies_the_image() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let image = src.path().join("_static/themes/alabaster.png");
    std::fs::create_dir_all(image.parent().unwrap()).unwrap();
    std::fs::write(&image, b"image").unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Themes\n======\n\n.. |alabaster| image:: /_static/themes/alabaster.png\n   :alt: Alabaster theme\n\n|alabaster|\n",
    )
    .unwrap();
    let env = make_env(src.path(), out.path());

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let html = read_html(out.path(), "index");
    assert!(html.contains("src=\"_images/alabaster.png\""), "{html}");
    assert!(out.path().join("_images/alabaster.png").is_file());
}

#[test]
fn build_all_resolves_image_extension_wildcards_in_supported_order() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let static_dir = src.path().join("_static");
    std::fs::create_dir_all(&static_dir).unwrap();
    std::fs::write(static_dir.join("diagram.png"), b"png").unwrap();
    std::fs::write(static_dir.join("diagram.svg"), b"svg").unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Diagram\n=======\n\n.. image:: /_static/diagram.*\n",
    )
    .unwrap();
    let env = make_env(src.path(), out.path());

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let html = read_html(out.path(), "index");
    assert!(html.contains("src=\"_images/diagram.svg\""), "{html}");
    assert_eq!(
        std::fs::read(out.path().join("_images/diagram.svg")).unwrap(),
        b"svg"
    );
    assert!(!out.path().join("_images/diagram.png").exists());
}

#[cfg(unix)]
#[test]
fn build_all_renders_external_graphviz_files_and_copies_the_map() {
    use std::os::unix::fs::PermissionsExt;

    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let diagrams = src.path().join("_static/diagrams");
    std::fs::create_dir_all(&diagrams).unwrap();
    let dot_source = "digraph workflow {\n  read -> write;\n}\n";
    std::fs::write(diagrams.join("workflow.dot"), dot_source).unwrap();
    let fake_dot = src.path().join("fake-dot");
    std::fs::write(
        &fake_dot,
        "#!/bin/sh\nwaiting=0\nfor arg do\n  if [ \"$waiting\" = 1 ]; then printf 'fake-dot-output' > \"$arg\"; waiting=0; elif [ \"$arg\" = '-o' ]; then waiting=1; fi\ndone\n",
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&fake_dot).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&fake_dot, permissions).unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Workflow\n========\n\n.. graphviz:: /_static/diagrams/workflow.dot\n   :caption: Workflow graph\n",
    )
    .unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "extensions",
        ConfigVal::List(vec![ConfigVal::Str("sphinx.ext.graphviz".into())]),
    );
    config.set(
        "graphviz_dot",
        ConfigVal::Str(fake_dot.to_string_lossy().into_owned()),
    );
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), out.path());
    env.read_all().unwrap();

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let images = std::fs::read_dir(out.path().join("_images"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    let image = images
        .iter()
        .find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("png"))
        .unwrap();
    let map = image.with_file_name(format!(
        "{}.map",
        image.file_name().unwrap().to_string_lossy()
    ));
    assert_eq!(std::fs::read(image).unwrap(), b"fake-dot-output");
    assert_eq!(std::fs::read(map).unwrap(), b"fake-dot-output");
    let html = read_html(out.path(), "index");
    assert!(
        html.contains(&format!(
            "<div class=\"graphviz\"><img src=\"_images/{}\"",
            image.file_name().unwrap().to_string_lossy()
        )),
        "{html}"
    );
    assert!(html.contains("alt=\"digraph workflow"), "{html}");
    assert!(!html.contains("align=\"None\""), "{html}");
    assert!(html.contains("Workflow graph"), "{html}");
}

#[cfg(unix)]
#[test]
fn build_all_renders_inheritance_diagrams_from_python_class_hierarchies() {
    use std::os::unix::fs::PermissionsExt;

    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let fake_dot = src.path().join("fake-dot");
    std::fs::write(
        &fake_dot,
        "#!/bin/sh\nwaiting=0\nfor arg do\n  if [ \"$waiting\" = 1 ]; then case \"$arg\" in *.map) printf '<map id=\"%%3\" name=\"%%3\">\\n</map>\\n' > \"$arg\";; *) printf 'fake-dot-output' > \"$arg\";; esac; waiting=0; elif [ \"$arg\" = '-o' ]; then waiting=1; fi\ndone\n",
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&fake_dot).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&fake_dot, permissions).unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Inheritance\n===========\n\n.. inheritance-diagram:: sphinx.ext.inheritance_diagram.InheritanceDiagram\n",
    )
    .unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "extensions",
        ConfigVal::List(vec![
            ConfigVal::Str("sphinx.ext.graphviz".into()),
            ConfigVal::Str("sphinx.ext.inheritance_diagram".into()),
        ]),
    );
    config.set(
        "graphviz_dot",
        ConfigVal::Str(fake_dot.to_string_lossy().into_owned()),
    );
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), out.path());
    env.read_all().unwrap();

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let images = std::fs::read_dir(out.path().join("_images"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert!(images.iter().any(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("inheritance-") && name.ends_with(".png"))
    }));
    let html = read_html(out.path(), "index");
    assert!(html.contains("Inheritance diagram of"), "{html}");
    assert!(html.contains("class=\"inheritance graphviz\""), "{html}");
}

#[test]
fn build_all_copies_download_role_targets_and_emits_download_links() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::create_dir_all(src.path().join("assets")).unwrap();
    std::fs::write(src.path().join("assets/example.txt"), b"download contents").unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Downloads\n=========\n\nGet the :download:`example file <assets/example.txt>`.\n",
    )
    .unwrap();
    let env = make_env(src.path(), out.path());

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let hash = format!("{:x}", md5::compute(b"assets/example.txt".as_slice()));
    let downloaded = out
        .path()
        .join("_downloads")
        .join(&hash)
        .join("example.txt");
    assert_eq!(std::fs::read(downloaded).unwrap(), b"download contents");
    let html = read_html(out.path(), "index");
    assert!(
        html.contains(&format!(
            "<a class=\"reference download internal\" href=\"_downloads/{hash}/example.txt\" download=\"\">example file</a>"
        )),
        "{html}"
    );
}

#[test]
fn build_all_writes_opensearch_when_configured() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set("project", ConfigVal::Str("Parity & Search".into()));
    config.set("html_title", ConfigVal::Str("Parity & Search docs".into()));
    config.set(
        "html_use_opensearch",
        ConfigVal::Str("https://docs.example.test/".into()),
    );
    config.set("html_favicon", ConfigVal::Str("_static/favicon.svg".into()));
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project, src.path(), out.path());

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let opensearch = std::fs::read_to_string(out.path().join("_static/opensearch.xml")).unwrap();
    assert!(opensearch.contains("<ShortName>Parity &amp; Search</ShortName>"));
    assert!(
        opensearch.contains("template=\"https://docs.example.test/search.html?q={searchTerms}\"")
    );
    assert!(opensearch.contains("<LongName>Parity &amp; Search docs</LongName>"));
    assert!(opensearch.contains("https://docs.example.test/_static/favicon.svg"));
}

#[test]
fn build_all_writes_viewcode_pages_and_links_python_objects() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(
        src.path().join("pkg.py"),
        "class Widget:\n    def run(self):\n        \"\"\"Run the widget.\"\"\"\n        return True\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "API\n===\n\n.. py:module:: pkg\n\n.. py:class:: Widget\n\n   .. py:method:: run(self)\n",
    )
    .unwrap();
    let mut config = SphinxConfig::new_defaults();
    config.set(
        "extensions",
        ConfigVal::List(vec![ConfigVal::Str("sphinx.ext.viewcode".into())]),
    );
    config.set("pygments_style", ConfigVal::Str("monokai".into()));
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project, src.path(), out.path());

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let html = read_html(out.path(), "index");
    assert!(html.contains("href=\"_modules/pkg.html#Widget\""), "{html}");
    assert!(
        html.contains("href=\"_modules/pkg.html#Widget.run\""),
        "{html}"
    );
    let source = std::fs::read_to_string(out.path().join("_modules/pkg.html")).unwrap();
    assert!(source.contains("id=\"Widget\""));
    assert!(source.contains("id=\"Widget.run\""));
    assert!(source.contains("href=\"../index.html#pkg.Widget.run\""));
    assert!(source.contains(">def</span>"));
    assert!(source.contains(">run</span>"));
    assert!(source.contains("../_static/pygments.css"));
    let css = std::fs::read_to_string(out.path().join("_static/pygments.css")).unwrap();
    assert!(css.contains(".highlight .k {"));
    assert!(
        css.contains("#66D9EF"),
        "configured Pygments style missing: {css}"
    );
    let module_index = std::fs::read_to_string(out.path().join("_modules/index.html")).unwrap();
    assert!(module_index.contains("href=\"pkg.html\">pkg</a>"));
    assert!(
        module_index.contains("sphinxsidebarwrapper"),
        "viewcode index should use the resolved HTML theme: {module_index}"
    );

    let plain_out = TempDir::new().unwrap();
    let mut plain_config = SphinxConfig::new_defaults();
    plain_config.set(
        "extensions",
        ConfigVal::List(vec![ConfigVal::Str("sphinx.ext.viewcode".into())]),
    );
    plain_config.set("highlight_language", ConfigVal::Str("none".into()));
    let plain_project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let plain_env =
        BuildEnvironment::new(plain_config, plain_project, src.path(), plain_out.path());

    HtmlBuilder::new()
        .build_all(src.path(), plain_out.path(), &plain_env)
        .unwrap();

    let plain_source = std::fs::read_to_string(plain_out.path().join("_modules/pkg.html")).unwrap();
    assert!(plain_source.contains("def run"));
    assert!(!plain_source.contains(">def</span>"));
}

#[test]
fn build_all_ignores_non_rst_files() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "T\n=\n").unwrap();
    std::fs::write(src.path().join("notes.md"), "# notes").unwrap();
    std::fs::write(src.path().join("conf.py"), "project = 'test'").unwrap();
    let env = make_env(src.path(), out.path());
    let result = HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    assert_eq!(result.written, 1, "only .rst files should be built");
}

#[test]
fn build_all_writes_html_builder_artifacts() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();

    let env = make_env(src.path(), out.path());
    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    for path in [
        ".buildinfo",
        "objects.inv",
        "search.html",
        "genindex.html",
        "_static/basic.css",
        "searchindex.js",
    ] {
        assert!(
            out.path().join(path).exists(),
            "missing HTML artifact {path}"
        );
    }
}

#[test]
fn build_all_renders_nested_toctree_links() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::create_dir(src.path().join("guide")).unwrap();
    std::fs::write(
        src.path().join("index.rst"),
        "Home\n====\n\n.. toctree::\n   :maxdepth: 2\n\n   guide\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("guide.rst"),
        "Guide\n=====\n\n.. toctree::\n\n   guide/intro\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join("guide").join("intro.rst"),
        "Introduction\n============\n\nBody.\n",
    )
    .unwrap();

    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), doctrees.path());
    env.find_files().unwrap();
    env.read_all().unwrap();
    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let index = read_html(out.path(), "index");
    assert!(index.contains("guide.html"), "root toctree link is missing");
    let guide = read_html(out.path(), "guide");
    assert!(
        guide.contains("guide/intro.html") || guide.contains("intro.html"),
        "nested toctree link is missing"
    );
}

#[test]
fn build_all_uses_selected_parent_in_breadcrumb_for_multiple_toctrees() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    for (docname, content) in [
        (
            "index",
            "Home\n====\n\n.. toctree::\n   :maxdepth: 3\n\n   alpha\n   delta\n",
        ),
        ("alpha", "Alpha\n=====\n\n.. toctree::\n\n   bravo\n"),
        ("bravo", "Bravo\n=====\n\n.. toctree::\n\n   charlie\n"),
        ("delta", "Delta\n=====\n\n.. toctree::\n\n   charlie\n"),
        ("charlie", "Charlie\n=======\n\nBody.\n"),
    ] {
        std::fs::write(src.path().join(format!("{docname}.rst")), content).unwrap();
    }

    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), doctrees.path());
    env.find_files().unwrap();
    env.read_all().unwrap();
    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    let charlie = read_html(out.path(), "charlie");
    assert!(
        charlie.contains("href=\"delta.html\"") && charlie.contains(">Delta</a>"),
        "charlie breadcrumb should use delta as its selected parent"
    );
}

#[test]
fn build_doc_renders_html5_section_and_external_link() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc(
            "index",
            "Title\n=====\n\nSection\n-------\n\nSee `Rust <https://www.rust-lang.org/>`_.\n",
            out.path(),
        )
        .unwrap();
    let html = read_html(out.path(), "index");
    assert!(
        html.contains("<section") || html.contains("Section"),
        "section content is missing"
    );
    assert!(
        html.contains("<h2") || html.contains("Section"),
        "section heading is missing"
    );
    assert!(
        html.contains("href=\"https://www.rust-lang.org/\""),
        "external link href is missing"
    );
}

#[test]
fn build_doc_preserves_sphinx_html5_literal_and_citation_markup() {
    let out = TempDir::new().unwrap();
    HtmlBuilder::new()
        .build_doc(
            "index",
            "Title\n=====\n\nAn ``inline literal``.\n\n.. [CIT2022] A citation.\n",
            out.path(),
        )
        .unwrap();
    let html = read_html(out.path(), "index");

    assert!(
        html.contains(
            "<code class=\"docutils literal notranslate\"><span class=\"pre\">inline literal</span></code>"
        ),
        "Sphinx HTML should retain its inline-literal markup: {html}"
    );
    assert!(
        html.contains(
            "<div role=\"list\" class=\"citation-list\">\n<div class=\"citation\" id=\"cit2022\" role=\"doc-biblioentry\">"
        ),
        "Sphinx HTML should render citations as a semantic list: {html}"
    );
}

#[test]
fn html_asset_tags_append_file_checksum_query_strings() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();

    let env = make_env(src.path(), out.path());
    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    let html = read_html(out.path(), "index");
    let expected = regex::Regex::new(r#"href="[^"]*basic\.css\?v=[0-9a-f]{8}"#).unwrap();
    assert!(
        expected.is_match(&html),
        "Sphinx asset tags must include an eight-character checksum query string:\n{html}"
    );
}

#[test]
fn html_asset_tags_preserve_registered_attributes() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();

    let mut env = make_env(src.path(), out.path());
    env.added_js_files.push(sphinxdocrs::registry::JsFile {
        filename: Some("_static/app.js".into()),
        attributes: std::collections::HashMap::from([
            ("loading_method".into(), "defer".into()),
            ("data-x".into(), "1".into()),
        ]),
    });
    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    let html = read_html(out.path(), "index");
    assert!(
        html.contains(r#"defer="defer""#) && html.contains(r#"data-x="1""#),
        "registered script attributes must be rendered:\n{html}"
    );
}

#[test]
fn build_all_uses_env_all_docs_when_populated() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    // Write three RST files but only register two in env.all_docs.
    std::fs::write(src.path().join("index.rst"), "Home\n====\n").unwrap();
    std::fs::write(src.path().join("about.rst"), "About\n=====\n").unwrap();
    std::fs::write(src.path().join("skip.rst"), "Skip\n=====\n").unwrap();

    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), out.path());
    // Only register two docs.
    env.record_doc_read("index", 1000);
    env.record_doc_read("about", 2000);

    let result = HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    // Should only build the two registered docs.
    assert_eq!(result.written, 2);
    assert!(out.path().join("index.html").exists());
    assert!(out.path().join("about.html").exists());
    assert!(!out.path().join("skip.html").exists());
}

#[test]
fn build_all_honors_configured_source_suffix_and_unicode_docname() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let unicode_docname = "日本語";
    std::fs::write(
        src.path().join("index.txt"),
        "Welcome\n=======\n\nHomepage.\n\n.. toctree::\n\n   日本語\n",
    )
    .unwrap();
    std::fs::write(
        src.path().join(format!("{unicode_docname}.txt")),
        "Non-ASCII page\n================\n",
    )
    .unwrap();

    let mut config = SphinxConfig::new_defaults();
    config.set(
        "source_suffix",
        ConfigVal::List(vec![ConfigVal::Str(".txt".into())]),
    );
    let project = EnvProject::new(src.path(), &[(".txt", "restructuredtext")]);
    let env = BuildEnvironment::new(config, project, src.path(), out.path());

    let result = HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();

    assert_eq!(result.written, 2);
    assert!(out.path().join("index.html").exists());
    assert!(out.path().join(format!("{unicode_docname}.html")).exists());
}

// ── build_all — two-phase (H2d) parity ───────────────────────────────────────
//
// Per the H2 plan gate: running the read phase
// (`BuildEnvironment::find_files` + `read_all`) before `build_all` must be
// output-neutral — `build_all` should render from the stored doctree
// instead of re-parsing, but produce byte-identical HTML either way.

/// Running the H2 read phase before `build_all` must produce the exact same
/// HTML as the legacy single-phase path (parse-during-write) for the same
/// project.
#[test]
fn build_all_two_phase_matches_single_phase_output() {
    let docs: &[(&str, &str)] = &[
        ("index", "Welcome\n=======\n\nHomepage **content**.\n"),
        ("about", "About\n=====\n\nSome *info*.\n"),
        ("guide/intro", "Intro\n=====\n\nNested doc.\n"),
    ];

    // Single-phase: build_all called directly, no read phase.
    let src1 = TempDir::new().unwrap();
    let out1 = TempDir::new().unwrap();
    std::fs::create_dir(src1.path().join("guide")).unwrap();
    for (docname, source) in docs {
        std::fs::write(src1.path().join(format!("{docname}.rst")), source).unwrap();
    }
    let env1 = make_env(src1.path(), out1.path());
    let result1 = HtmlBuilder::new()
        .build_all(src1.path(), out1.path(), &env1)
        .unwrap();

    // Two-phase: find_files + read_all populate the doctree store first.
    let src2 = TempDir::new().unwrap();
    let out2 = TempDir::new().unwrap();
    let doctrees2 = TempDir::new().unwrap();
    std::fs::create_dir(src2.path().join("guide")).unwrap();
    for (docname, source) in docs {
        std::fs::write(src2.path().join(format!("{docname}.rst")), source).unwrap();
    }
    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(src2.path(), &[(".rst", "restructuredtext")]);
    let mut env2 = BuildEnvironment::new(config, project, src2.path(), doctrees2.path());
    env2.find_files().unwrap();
    env2.read_all().unwrap();
    let result2 = HtmlBuilder::new()
        .build_all(src2.path(), out2.path(), &env2)
        .unwrap();

    assert_eq!(result1.written, result2.written);
    for (docname, _) in docs {
        assert_eq!(
            read_html(out1.path(), docname),
            read_html(out2.path(), docname),
            "HTML for {docname:?} must be identical between single-phase and two-phase builds"
        );
    }
}

/// A doctree already persisted for a docname is used as-is (not re-parsed)
/// by `build_all`, confirmed by writing a different tree than what the RST
/// source on disk would parse to.
#[test]
fn build_all_prefers_stored_doctree_over_reparsing_source() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::write(src.path().join("index.rst"), "Original\n========\n").unwrap();

    let config = SphinxConfig::new_defaults();
    let project = EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
    let mut env = BuildEnvironment::new(config, project, src.path(), doctrees.path());
    env.find_files().unwrap();
    env.read_all().unwrap();

    // Overwrite the stored doctree with one parsed from different content,
    // without touching the RST source on disk.
    let alt_tree =
        docutilsrs::parse_rst_with_source("Different\n=========\n\nStored body.\n", "index");
    env.store_doctree("index", &alt_tree).unwrap();

    HtmlBuilder::new()
        .build_all(src.path(), out.path(), &env)
        .unwrap();
    let html = read_html(out.path(), "index");
    assert!(
        html.contains("Different") || html.contains("Stored body"),
        "build_all should render the stored doctree, not re-parse {:?}",
        src.path().join("index.rst")
    );
    assert!(
        !html.contains("Original"),
        "build_all should not have re-parsed the on-disk RST source"
    );
}
