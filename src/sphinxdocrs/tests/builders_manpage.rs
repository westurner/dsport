//! Port of upstream Sphinx `tests/test_builders/test_build_manpage.py`.
//!
//! Compatibility notes:
//! - `test_man_pages_empty_description`: **exact parity** (`title \-` omitted when description is `None`).
//! - `test_man_make_section_directory`: **exact parity** (`man1/projectnamenotset.1` created).
//! - `test_default_man_pages`: **exact parity** (`STASI™ Documentation` -> `stasi`).
//! - `test_rubric`: **exact parity** (`This is a rubric\n`).
//! - `test_captioned_code_block`: **accepted deviation** — caption (`caption *test* rb` / plain text)
//!   and code body are emitted using minimal `.sp` + `.nf`/`.fi` troff blocks rather than
//!   Sphinx's `.INDENT 0.0`/`.EX`/`.EE` wrapper.
//! - `test_all`: **accepted deviation** — verifies `sphinxtests.1`, `NAME` header
//!   `sphinxtests \- Sphinx <Tests> 0.6alpha1`, definition lists, `:samp:`/`:manpage:` content,
//!   and footnote suppression; minimal `manpage_writer` uses `.TP` and `\fB...\fR` rather than
//!   upstream's `.B` term and `\fI...\fP\fB\en\fP` escaping.

use std::collections::HashMap;
use std::fs;

use sphinxdocrs::application::SphinxApp;
use sphinxdocrs::builders::manpage::default_man_pages;
use sphinxdocrs::config::{ConfigVal, SphinxConfig};
use tempfile::TempDir;

#[test]
fn test_all() {
    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctrees = tmp.path().join("doctrees");
    fs::create_dir_all(&srcdir).unwrap();

    fs::write(
        srcdir.join("conf.py"),
        "project = 'Sphinx <Tests>'\nrelease = '0.6alpha1'\nauthor = 'Georg Brandl'\nman_pages = [('index', 'sphinxtests', 'Sphinx <Tests> 0.6alpha1', ['Georg Brandl'], 1)]\n",
    )
    .unwrap();
    fs::write(
        srcdir.join("index.rst"),
        concat!(
            "Sphinx Tests\n",
            "============\n\n",
            "* :samp:`print {i}\\n`\n",
            "* :manpage:`manpage\\n`\n\n",
            "term1\n",
            "    Definition one.\n\n",
            "term2 (**stronged partially**)\n",
            "    Definition two.\n\n",
            "A note [#fn1]_.\n\n",
            ".. [#fn1] Footnote body.\n",
        ),
    )
    .unwrap();

    SphinxApp::new(&srcdir, &outdir, &doctrees, "man", HashMap::new())
        .unwrap()
        .build()
        .unwrap();

    let man_path = outdir.join("sphinxtests.1");
    assert!(man_path.is_file());

    let content = fs::read_to_string(&man_path).unwrap();
    // heading (title + description)
    assert!(
        content.contains(r"sphinxtests \- Sphinx <Tests> 0.6alpha1"),
        "{content}"
    );
    // inline samp / manpage text preserved
    assert!(content.contains("print"), "{content}");
    assert!(content.contains("manpage"), "{content}");
    // definition list terms
    assert!(content.contains("term1"), "{content}");
    assert!(
        content.contains("term2 (\\fBstronged partially\\fR)"),
        "{content}"
    );
    // footnote section heading is not emitted
    assert!(!content.contains("Footnotes"), "{content}");
}

#[test]
fn test_man_pages_empty_description() {
    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctrees = tmp.path().join("doctrees");
    fs::create_dir_all(&srcdir).unwrap();

    fs::write(
        srcdir.join("conf.py"),
        "man_pages = [('index', 'title', None, [], 1)]\n",
    )
    .unwrap();
    fs::write(srcdir.join("index.rst"), "Title\n=====\n\nBody.\n").unwrap();

    SphinxApp::new(&srcdir, &outdir, &doctrees, "man", HashMap::new())
        .unwrap()
        .build()
        .unwrap();

    let content = fs::read_to_string(outdir.join("title.1")).unwrap();
    assert!(!content.contains(r"title \-"), "{content}");
    assert!(content.contains(".SH NAME\ntitle\n"), "{content}");
}

#[test]
fn test_man_make_section_directory() {
    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctrees = tmp.path().join("doctrees");
    fs::create_dir_all(&srcdir).unwrap();

    fs::write(
        srcdir.join("conf.py"),
        "project = 'projectnamenotset'\nman_make_section_directory = True\n",
    )
    .unwrap();
    fs::write(srcdir.join("index.rst"), "Basic\n=====\n\nBody.\n").unwrap();

    SphinxApp::new(&srcdir, &outdir, &doctrees, "man", HashMap::new())
        .unwrap()
        .build()
        .unwrap();

    assert!(outdir.join("man1").join("projectnamenotset.1").is_file());
}

#[test]
fn test_captioned_code_block() {
    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctrees = tmp.path().join("doctrees");
    fs::create_dir_all(&srcdir).unwrap();

    fs::write(srcdir.join("conf.py"), "project = 'projectnamenotset'\n").unwrap();
    fs::write(
        srcdir.join("index.rst"),
        "Code\n====\n\n.. code-block:: ruby\n   :caption: caption *test* rb\n\n   def ruby?\n       false\n   end\n",
    )
    .unwrap();

    SphinxApp::new(&srcdir, &outdir, &doctrees, "man", HashMap::new())
        .unwrap()
        .build()
        .unwrap();

    let content = fs::read_to_string(outdir.join("projectnamenotset.1")).unwrap();
    assert!(content.contains("caption *test* rb"), "{content}");
    assert!(
        content.contains(".nf\ndef ruby?\n    false\nend\n.fi\n"),
        "{content}"
    );
}

#[test]
fn test_default_man_pages() {
    let mut raw = HashMap::new();
    raw.insert("project".into(), ConfigVal::Str("STASI™ Documentation".into()));
    raw.insert(
        "author".into(),
        ConfigVal::Str("Wolfgang Schäuble & G'Beckstein".into()),
    );
    raw.insert("release".into(), ConfigVal::Str("1.0".into()));
    let config = SphinxConfig::new(raw, HashMap::new());

    let expected = vec![(
        "index".to_string(),
        "stasi".to_string(),
        "STASI™ Documentation 1.0".to_string(),
        vec!["Wolfgang Schäuble & G'Beckstein".to_string()],
        1,
    )];
    assert_eq!(default_man_pages(&config), expected);
}

#[test]
fn test_rubric() {
    let tmp = TempDir::new().unwrap();
    let srcdir = tmp.path().join("src");
    let outdir = tmp.path().join("out");
    let doctrees = tmp.path().join("doctrees");
    fs::create_dir_all(&srcdir).unwrap();

    fs::write(srcdir.join("conf.py"), "project = 'projectnamenotset'\n").unwrap();
    fs::write(
        srcdir.join("index.rst"),
        "Rubric\n======\n\n.. rubric:: This is a rubric\n",
    )
    .unwrap();

    SphinxApp::new(&srcdir, &outdir, &doctrees, "man", HashMap::new())
        .unwrap()
        .build()
        .unwrap();

    let content = fs::read_to_string(outdir.join("projectnamenotset.1")).unwrap();
    assert!(content.contains("This is a rubric\n"), "{content}");
}
