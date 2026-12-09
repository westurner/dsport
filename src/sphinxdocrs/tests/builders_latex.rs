use std::collections::HashMap;
use tempfile::TempDir;

use sphinxdocrs::application::SphinxApp;

fn build_project(configuration: &str) -> (TempDir, TempDir) {
    let root = TempDir::new().unwrap();
    let source = root.path().join("src");
    let output = TempDir::new().unwrap();
    let doctrees = root.path().join("doctrees");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&doctrees).unwrap();
    std::fs::write(source.join("conf.py"), configuration).unwrap();
    std::fs::write(
        source.join("index.rst"),
        "Parity Matrix\n=============\n\nA default LaTeX project.\n",
    )
    .unwrap();

    let mut app =
        SphinxApp::new(&source, output.path(), &doctrees, "latex", HashMap::new()).unwrap();
    app.build().unwrap();
    (root, output)
}

#[test]
fn default_latex_documents_write_sphinx_project_file() {
    let (_root, output) = build_project("project = 'Parity Matrix'\nauthor = 'Parity'\n");

    let latex = std::fs::read_to_string(output.path().join("paritymatrix.tex")).unwrap();
    assert!(latex.starts_with("\\documentclass{sphinxmanual}\n"));
    assert!(latex.contains("\\title{Parity Matrix}"));
    assert!(latex.contains("\\author{Parity}"));
    assert!(latex.contains("A default LaTeX project."));
    assert!(!output.path().join("index.tex").exists());
}

#[test]
fn explicitly_empty_latex_documents_remains_empty() {
    let (_root, output) =
        build_project("project = 'Parity Matrix'\nauthor = 'Parity'\nlatex_documents = []\n");

    assert!(!output.path().join("paritymatrix.tex").exists());
    assert!(!output.path().join("index.tex").exists());
}

#[cfg(feature = "csl-citeproc")]
#[test]
fn bibtex_citations_footcites_and_bibliography_render_in_latex_builder() {
    let root = TempDir::new().unwrap();
    let source = root.path().join("src");
    let output = TempDir::new().unwrap();
    let doctrees = root.path().join("doctrees");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&doctrees).unwrap();

    std::fs::write(
        source.join("refs.bib"),
        r#"
@book{1987:nelson, author={Nelson, Edward}, title={Internal Set Theory & Analysis}, year={1987}}
@book{1843:lovelace, author={Lovelace, Ada}, title={Notes on the Engine}, year={1843}}
@article{uncited, author={Hopper, Grace}, title={Compilers}, year={1952}}
"#,
    )
    .unwrap();
    std::fs::write(
        source.join("author-year.csl"),
        r#"<style version="1.0" class="in-text">
  <info>
    <title>LaTeX BibTeX Test</title>
    <id>https://example.test/styles/latex-bibtex-test</id>
    <link href="https://example.test/styles/latex-bibtex-test" rel="self"/>
    <updated>2024-01-01T00:00:00+00:00</updated>
  </info>
  <citation>
    <layout prefix="(" suffix=")">
      <group delimiter=", ">
        <names variable="author"><name form="short"/></names>
        <date variable="issued"><date-part name="year"/></date>
      </group>
    </layout>
  </citation>
  <bibliography>
    <layout><text variable="title"/></layout>
  </bibliography>
</style>"#,
    )
    .unwrap();
    std::fs::write(
        source.join("conf.py"),
        "project = 'BibLaTeX'\nauthor = 'Tester'\nextensions = ['sphinxdocrs::extensions::bibtex']\nbibtex_bibfiles = ['refs.bib']\nbibtex_csl_style = 'author-year.csl'\n",
    )
    .unwrap();
    std::fs::write(
        source.join("index.rst"),
        "Main\n====\n\n.. toctree::\n\n   chapter\n\nSee :cite:t:`1987:nelson` and :cite:p:`1843:lovelace`.\nSilent ref :cite:empty:`uncited`.\n\n.. bibliography::\n",
    )
    .unwrap();
    std::fs::write(
        source.join("chapter.rst"),
        "Chapter\n=======\n\nFootnote cite :footcite:t:`1987:nelson` and :footcite:p:`1843:lovelace`.\n\n.. footbibliography::\n",
    )
    .unwrap();

    let mut app =
        SphinxApp::new(&source, output.path(), &doctrees, "latex", HashMap::new()).unwrap();
    app.build().unwrap();

    let tex = std::fs::read_to_string(output.path().join("biblatex.tex")).unwrap();
    assert!(tex.contains("See Nelson (1987) and (Lovelace, 1843)."), "tex:\n{tex}");
    assert!(tex.contains("Silent ref ."), "tex:\n{tex}");
    assert!(
        tex.contains(r"\begin{sphinxthebibliography}{3}"),
        "tex:\n{tex}"
    );
    assert!(
        tex.contains(r"\bibitem{1987:nelson} Internal Set Theory \& Analysis"),
        "tex:\n{tex}"
    );
    assert!(
        tex.contains(r"\bibitem{1843:lovelace} Notes on the Engine"),
        "tex:\n{tex}"
    );
    assert!(
        tex.contains(r"\bibitem{uncited} Compilers"),
        "tex:\n{tex}"
    );
    assert!(tex.contains(r"\end{sphinxthebibliography}"), "tex:\n{tex}");
    assert!(
        tex.contains(r"Nelson (1987)\footnote{Internal Set Theory \& Analysis}"),
        "tex:\n{tex}"
    );
    assert!(
        tex.contains(r"\footnote{Notes on the Engine}"),
        "tex:\n{tex}"
    );
    assert!(!tex.contains(r"\footnotemark{}"), "tex:\n{tex}");

    // Standalone exports & Sphinx support files also exist alongside the master .tex.
    assert!(output.path().join("bibliography.tex").is_file());
    assert!(output.path().join("bibliography.jsonld").is_file());
    assert!(output.path().join("sphinxmanual.cls").is_file());
}

#[cfg(feature = "csl-citeproc")]
#[test]
fn bibtex_supports_sphinxcontrib_alias_howto_custom_class_empty_bib_and_direct_builder() {
    use sphinxdocrs::builders::{Builder as _, latex::LatexBuilder};
    use sphinxdocrs::config::SphinxConfig;
    use sphinxdocrs::environment::{BuildEnvironment, EnvProject};

    let root = TempDir::new().unwrap();
    let source = root.path().join("src");
    let output = root.path().join("out");
    let doctrees = root.path().join("doctrees");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&doctrees).unwrap();

    std::fs::write(
        source.join("refs.bib"),
        "@book{alpha, author={Ada Lovelace}, title={Analytical Engine}, year={1843}}\n",
    )
    .unwrap();
    // 1. Upstream `sphinxcontrib.bibtex` alias + howto theme + empty bibliography (no cited refs).
    std::fs::write(
        source.join("conf.py"),
        "project = 'HowtoBib'\nauthor = 'Ada'\nlatex_theme = 'howto'\nextensions = ['sphinxcontrib.bibtex']\nbibtex_bibfiles = ['refs.bib']\n",
    )
    .unwrap();
    std::fs::write(
        source.join("index.rst"),
        "Howto\n=====\n\nNo citations here.\n\n.. bibliography::\n",
    )
    .unwrap();
    let mut app = SphinxApp::new(&source, &output, &doctrees, "latex", HashMap::new()).unwrap();
    app.build().unwrap();
    let howto_tex = std::fs::read_to_string(output.join("howtobib.tex")).unwrap();
    assert!(howto_tex.starts_with("\\documentclass{sphinxhowto}\n"));
    assert!(
        !howto_tex.contains("sphinxthebibliography"),
        "empty bibliography should not emit environment:\n{howto_tex}"
    );

    // 2. Custom `article` class in latex_documents uses `\begin{thebibliography}` and direct
    //    `LatexBuilder::build_all` without prior `env.read_all()` still resolves BibTeX.
    std::fs::write(
        source.join("index.rst"),
        "Article\n=======\n\nCite :cite:p:`alpha`.\n\n.. bibliography::\n",
    )
    .unwrap();
    std::fs::write(
        source.join("conf.py"),
        "project = 'ArtBib'\nauthor = 'Ada'\nextensions = ['sphinxdocrs::extensions::bibtex']\nbibtex_bibfiles = ['refs.bib']\nlatex_documents = [('index', 'artbib.tex', 'ArtBib', 'Ada', 'article')]\n",
    )
    .unwrap();
    let raw = sphinxdocrs::config::raw_config_from_conf_py(&source.join("conf.py")).unwrap();
    let cfg = SphinxConfig::new(raw.clone(), HashMap::new());
    let fresh_dt = root.path().join("fresh_dt");
    let fresh_out = root.path().join("fresh_out");
    let env = BuildEnvironment::new(
        cfg,
        EnvProject::new(&source, &[(".rst", "restructuredtext")]),
        &source,
        &fresh_dt,
    );
    LatexBuilder::new()
        .build_all(&source, &fresh_out, &env)
        .unwrap();
    let art_tex = std::fs::read_to_string(fresh_out.join("artbib.tex")).unwrap();
    assert!(art_tex.starts_with("\\documentclass{article}\n"));
    assert!(art_tex.contains(r"\begin{thebibliography}{1}"));
    assert!(art_tex.contains(r"\bibitem{alpha}"));
    assert!(art_tex.contains("Analytical Engine"));

    // 3. Per-document fallback (non-list `latex_documents` -> configured_documents returns None)
    //    plus malformed entry in `latex_documents` list.
    let mut cfg_non_list = SphinxConfig::new(raw.clone(), HashMap::new());
    cfg_non_list.set("latex_documents", sphinxdocrs::config::ConfigVal::Str("none".into()));
    let per_doc_out = root.path().join("per_doc_out");
    let per_doc_dt = root.path().join("per_doc_dt");
    let env_non_list = BuildEnvironment::new(
        cfg_non_list,
        EnvProject::new(&source, &[(".rst", "restructuredtext")]),
        &source,
        &per_doc_dt,
    );
    LatexBuilder::new()
        .build_all(&source, &per_doc_out, &env_non_list)
        .unwrap();
    assert!(per_doc_out.join("index.tex").is_file());

    let mut cfg_bad_entry = SphinxConfig::new(raw, HashMap::new());
    cfg_bad_entry.set(
        "latex_documents",
        sphinxdocrs::config::ConfigVal::List(vec![sphinxdocrs::config::ConfigVal::Str(
            "bad".into(),
        )]),
    );
    let env_bad = BuildEnvironment::new(
        cfg_bad_entry,
        EnvProject::new(&source, &[(".rst", "restructuredtext")]),
        &source,
        &per_doc_dt,
    );
    LatexBuilder::new()
        .build_all(&source, &root.path().join("bad_entry_out"), &env_bad)
        .unwrap();

    // 4. Plain LaTeX build WITHOUT bibtex extension, with `latex_theme = ''`,
    //    `project = 'Dr. Plain.'` (covers escape_latex_abbreviations '.' branches),
    //    and a missing toctree entry (covers `found.contains` false branch).
    let plain_src = root.path().join("plain_src");
    std::fs::create_dir_all(&plain_src).unwrap();
    std::fs::write(
        plain_src.join("conf.py"),
        "project = 'Dr. Plain.'\nauthor = 'Dr. B.'\nlatex_theme = ''\n",
    )
    .unwrap();
    std::fs::write(
        plain_src.join("index.rst"),
        "Dr. Plain\n=========\n\n.. toctree::\n\n   does_not_exist\n",
    )
    .unwrap();
    let mut plain_app = SphinxApp::new(
        &plain_src,
        root.path().join("plain_out"),
        root.path().join("plain_dt"),
        "latex",
        HashMap::new(),
    )
    .unwrap();
    plain_app.build().unwrap();
    let plain_tex = std::fs::read_to_string(root.path().join("plain_out/drplain.tex")).unwrap();
    assert!(plain_tex.starts_with("\\documentclass{article}\n"));
}

#[cfg(not(feature = "csl-citeproc"))]
#[test]
fn bibtex_latex_build_falls_back_cleanly_without_csl_feature() {
    let root = TempDir::new().unwrap();
    let source = root.path().join("src");
    let output = TempDir::new().unwrap();
    let doctrees = TempDir::new().unwrap();
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&doctrees).unwrap();
    std::fs::write(
        source.join("conf.py"),
        "project = 'BibFallback'\nauthor = 'Tester'\nextensions = ['sphinxdocrs::extensions::bibtex']\n",
    )
    .unwrap();
    std::fs::write(
        source.join("index.rst"),
        "Main\n====\n\nSee :cite:t:`missing2024`.\n\n.. bibliography::\n",
    )
    .unwrap();
    let mut app =
        SphinxApp::new(&source, output.path(), &doctrees, "latex", HashMap::new()).unwrap();
    app.build().unwrap();
    let tex = std::fs::read_to_string(output.path().join("bibfallback.tex")).unwrap();
    assert!(tex.contains("[missing2024]"), "tex:\n{tex}");
}
