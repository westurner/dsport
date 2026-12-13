mod common;

use docutilsrs::{cli::LatexOptions, latex, latex_body};

#[test]
fn test_latex_coverage() {
    let rst = common::coverage_rst("latex");
    let tree = common::build_coverage_tree(&rst);
    let options = LatexOptions::default();
    let common_opts = common::coverage_common_options();
    let res = latex(&tree, &options, &common_opts);
    assert!(!res.is_empty());
}

#[test]
fn test_latex_resolves_footnote_definitions_inline_with_orphan_fallback() {
    use docutilsrs::doctree::{Doctree, NodeKind};

    let options = LatexOptions::default();
    let common_opts = common::coverage_common_options();

    let mut tree = Doctree::new_document("footnotes.rst");
    let para = tree.append(tree.root(), NodeKind::Paragraph);
    tree.append(para, NodeKind::Text("Claim".into()));
    let fn_ref = tree.append(
        para,
        NodeKind::FootnoteReference {
            ids: "fnref1".into(),
            refid: "fn1".into(),
            auto: None,
        },
    );
    tree.append(fn_ref, NodeKind::Text("1".into()));
    tree.append(para, NodeKind::Text(" and orphan".into()));
    tree.append(
        para,
        NodeKind::FootnoteReference {
            ids: "fnref2".into(),
            refid: "missing-fn".into(),
            auto: None,
        },
    );

    let fn_def = tree.append(
        tree.root(),
        NodeKind::Footnote {
            ids: "fn1".into(),
            names: "1".into(),
            backrefs: "fnref1".into(),
            auto: None,
        },
    );
    let label = tree.append(fn_def, NodeKind::Label);
    tree.append(label, NodeKind::Text("1".into()));
    let fn_para = tree.append(fn_def, NodeKind::Paragraph);
    tree.append(fn_para, NodeKind::Text("Ada Lovelace, 1843.".into()));

    let tex = latex(&tree, &options, &common_opts);
    assert!(tex.contains(r"Claim\footnote{Ada Lovelace, 1843.}"));
    assert!(tex.contains(r"orphan\footnotemark{}"));
}

#[test]
fn test_latex_covers_empty_refid_citation_title_and_raw_variants() {
    use docutilsrs::doctree::{Doctree, NodeKind};

    let options = LatexOptions::default();
    let common_opts = common::coverage_common_options();

    let mut tree = Doctree::new_document("extras.rst");
    tree.set_kind(
        tree.root(),
        NodeKind::Document {
            source: "extras.rst".into(),
            ids: String::new(),
            names: String::new(),
            title: "My Title".into(),
        },
    );
    let para = tree.append(tree.root(), NodeKind::Paragraph);
    // Empty refid + empty-body footnote -> \footnotemark{}
    tree.append(
        para,
        NodeKind::FootnoteReference {
            ids: "r0".into(),
            refid: String::new(),
            auto: None,
        },
    );
    tree.append(
        para,
        NodeKind::FootnoteReference {
            ids: "r_empty".into(),
            refid: "fn_empty".into(),
            auto: None,
        },
    );
    tree.append(
        para,
        NodeKind::CitationReference {
            ids: "cr1".into(),
            refid: "cit1".into(),
        },
    );
    let r_nolink = tree.append(
        para,
        NodeKind::Reference {
            name: String::new(),
            refuri: String::new(),
            anonymous: false,
            classes: String::new(),
        },
    );
    tree.append(r_nolink, NodeKind::Text("plain ref".into()));

    let fn_empty = tree.append(
        tree.root(),
        NodeKind::Footnote {
            ids: "fn_empty".into(),
            names: String::new(),
            backrefs: String::new(),
            auto: None,
        },
    );
    tree.append(fn_empty, NodeKind::Label);

    let cit1 = tree.append(
        tree.root(),
        NodeKind::Citation {
            ids: "cit1 extra-id".into(),
            names: "cit1".into(),
            backrefs: String::new(),
        },
    );
    let cp = tree.append(cit1, NodeKind::Paragraph);
    tree.append(cp, NodeKind::Text("Citation body".into()));

    tree.append(
        tree.root(),
        NodeKind::MathBlock {
            latex: "x = 1\n".into(),
        },
    );
    let raw_html = tree.append(
        tree.root(),
        NodeKind::Raw {
            format: "html".into(),
        },
    );
    tree.append(raw_html, NodeKind::Text("<b>ignored</b>".into()));
    tree.append(tree.root(), NodeKind::Table);

    let tex = latex(&tree, &options, &common_opts);
    assert!(tex.contains(r"\title{My Title}"));
    assert!(tex.contains(r"\footnote{Citation body}"));
    assert!(tex.contains(r"\footnotemark{}"));
    assert!(!tex.contains("<b>ignored</b>"));
}

#[test]
fn test_latex_covers_sparse_nodes_and_optional_extension_hooks() {
    use std::collections::BTreeMap;

    use docutilsrs::doctree::{Doctree, NodeKind};
    use docutilsrs::plugins::register_node_visitor;
    use pyo3::prelude::*;
    use pyo3::types::PyDict;

    let visit_only_class = "LatexVisitWithoutDepartCoverage";
    Python::attach(|py| {
        let globals = PyDict::new(py);
        let visit = py
            .eval(c"lambda attrs: 'open'", Some(&globals), None)
            .unwrap()
            .unbind();
        register_node_visitor(
            visit_only_class.to_string(),
            "latex".to_string(),
            visit,
            None,
        );
    });

    let mut tree = Doctree::new_document("sparse-nodes.rst");
    let root = tree.root();

    let comment = tree.append(root, NodeKind::Comment);
    tree.append(comment, NodeKind::Text("comment".into()));
    tree.append(comment, NodeKind::Paragraph);

    let entry = tree.append(
        root,
        NodeKind::Entry {
            morecols: 0,
            morerows: 0,
            classes: String::new(),
        },
    );
    tree.append(entry, NodeKind::Text("entry fallback".into()));

    let raw = tree.append(
        root,
        NodeKind::Raw {
            format: "latex".into(),
        },
    );
    tree.append(raw, NodeKind::Text("raw text".into()));
    let raw_paragraph = tree.append(raw, NodeKind::Paragraph);
    tree.append(raw_paragraph, NodeKind::Text("ignored raw child".into()));

    let unknown_extension = tree.append(
        root,
        NodeKind::Extension {
            class_name: "LatexNoVisitorCoverage".into(),
            attrs: BTreeMap::new(),
        },
    );
    tree.append(
        unknown_extension,
        NodeKind::Text("fallback extension".into()),
    );

    let visit_only_extension = tree.append(
        root,
        NodeKind::Extension {
            class_name: visit_only_class.into(),
            attrs: BTreeMap::new(),
        },
    );
    tree.append(
        visit_only_extension,
        NodeKind::Text("visit-only child".into()),
    );

    let body = latex_body(
        &tree,
        &LatexOptions::default(),
        &common::coverage_common_options(),
    );
    assert!(body.contains("% comment"));
    assert!(body.contains("entry fallback"));
    assert!(body.contains("raw text"));
    assert!(!body.contains("ignored raw child"));
    assert!(body.contains("fallback extension"));
    assert!(body.contains("openvisit-only child"));
}

#[test]
fn test_latex_handles_a_non_document_root_without_a_title() {
    use docutilsrs::doctree::{Doctree, NodeKind};

    let mut tree = Doctree::new_document("non-document-root.rst");
    tree.set_kind(tree.root(), NodeKind::Text("not a document".into()));
    let output = latex(
        &tree,
        &LatexOptions::default(),
        &common::coverage_common_options(),
    );
    assert!(output.starts_with("\\documentclass{article}"));
    assert!(!output.contains("\\title{"));
}
