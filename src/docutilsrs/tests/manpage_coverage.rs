mod common;

use docutilsrs::{cli::ManOptions, manpage};

#[test]
fn test_manpage_coverage() {
    let rst = common::coverage_rst("manpage");
    let tree = common::build_coverage_tree(&rst);
    let options = ManOptions::default();
    let common_opts = common::coverage_common_options();
    let res = manpage(&tree, &options, &common_opts);
    assert!(!res.is_empty());
}

#[test]
fn test_manpage_renders_tbl_tables_with_preprocessor_header_and_custom_th() {
    use docutilsrs::doctree::{Doctree, NodeKind};

    let mut tree = Doctree::new_document("cli.md");
    let sec = tree.append(
        tree.root(),
        NodeKind::Section {
            ids: "cli".into(),
            names: "cli".into(),
            classes: String::new(),
        },
    );
    let title = tree.append(sec, NodeKind::Title);
    tree.append(title, NodeKind::Text("Docutilsrs CLI Reference".into()));

    let table = tree.append(sec, NodeKind::Table);
    let tgroup = tree.append(table, NodeKind::Tgroup { cols: 3 });
    for _ in 0..3 {
        tree.append(tgroup, NodeKind::Colspec { colwidth: 0 });
    }
    let thead = tree.append(tgroup, NodeKind::Thead);
    let hrow = tree.append(thead, NodeKind::Row);
    for h in ["Option", "Applies to", "Description"] {
        let e = tree.append(
            hrow,
            NodeKind::Entry {
                morecols: 0,
                morerows: 0,
                classes: String::new(),
            },
        );
        let p = tree.append(e, NodeKind::Paragraph);
        tree.append(p, NodeKind::Text(h.into()));
    }
    let tbody = tree.append(tgroup, NodeKind::Tbody);
    let r1 = tree.append(tbody, NodeKind::Row);
    for (i, c) in [
        "--attribution, --cloak-email-addresses, --compact-lists",
        "rst2html5-rs",
        ".odt extension handling",
    ]
    .into_iter()
    .enumerate()
    {
        let e = tree.append(
            r1,
            NodeKind::Entry {
                morecols: 0,
                morerows: 0,
                classes: String::new(),
            },
        );
        let p = tree.append(e, NodeKind::Paragraph);
        if i == 0 {
            let lit = tree.append(p, NodeKind::Literal);
            tree.append(lit, NodeKind::Text(c.into()));
        } else {
            tree.append(p, NodeKind::Text(c.into()));
        }
    }
    // Empty table should not emit malformed .TS/.TE.
    let empty_table = tree.append(sec, NodeKind::Table);
    tree.append(empty_table, NodeKind::Tgroup { cols: 1 });

    let options = ManOptions {
        title: Some("docutilsrs-cli".into()),
        section: Some("1rs".into()),
        ..Default::default()
    };
    let rendered = manpage(&tree, &options, &common::coverage_common_options());
    assert!(rendered.starts_with("'\\\" t\n.TH DOCUTILSRS-CLI 1rs\n"), "{rendered}");
    assert!(rendered.contains("\n.TS\nbox;\n"));
    assert!(rendered.contains("lx|l|lx.\n"));
    assert!(rendered.contains("T{\n.na\n\\fBOption\\fR\nT}"));
    assert!(rendered.contains("\n=\n"));
    assert!(rendered.contains("T{\n.na\n\\&.odt extension handling\nT}"));
    assert!(rendered.contains("\n.TE\n"));
    assert!(!rendered.contains("\\fC"));

    // Highlighted / nested Inline children inside LiteralBlock preserve code text.
    let mut lit_tree = Doctree::new_document("code.rst");
    let block = lit_tree.append(
        lit_tree.root(),
        NodeKind::LiteralBlock {
            ids: None,
            classes: "code ruby".into(),
            caption: Some("ruby sample".into()),
            source: None,
        },
    );
    let span = lit_tree.append(
        block,
        NodeKind::Inline {
            classes: "k".into(),
        },
    );
    lit_tree.append(span, NodeKind::Text("def ruby?".into()));
    let lit_man = manpage(&lit_tree, &ManOptions::default(), &common::coverage_common_options());
    assert!(lit_man.contains(".sp\nruby sample\n.nf\ndef ruby?\n.fi\n"), "{lit_man}");
}
