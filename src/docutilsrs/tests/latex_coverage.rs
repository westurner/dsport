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
