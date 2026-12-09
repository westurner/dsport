mod common;

use docutilsrs::{cli::LatexOptions, latex};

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
