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

    // ObjectDescription (.TP + \fBsig\fR), VersionModified, and myst-role inline formatting.
    let mut obj_tree = Doctree::new_document("cli.md");
    let obj = obj_tree.append(
        obj_tree.root(),
        NodeKind::ObjectDescription {
            classes: "std std-option".into(),
            ids: "cmdoption-tool-f".into(),
            sig_text: "-f <file>".into(),
            signature_references: Vec::new(),
            source_link: None,
            no_contents_entry: false,
        },
    );
    let op = obj_tree.append(obj, NodeKind::Paragraph);
    let prog = obj_tree.append(
        op,
        NodeKind::Inline {
            classes: "myst-role program".into(),
        },
    );
    obj_tree.append(prog, NodeKind::Text("tool".into()));
    obj_tree.append(op, NodeKind::Text(" reads ".into()));
    let file_role = obj_tree.append(
        op,
        NodeKind::Inline {
            classes: "myst-role file".into(),
        },
    );
    obj_tree.append(file_role, NodeKind::Text("conf.py".into()));
    let va = obj_tree.append(
        obj,
        NodeKind::VersionModified {
            kind: "added",
            version: "0.1.0".into(),
        },
    );
    let vp = obj_tree.append(va, NodeKind::Paragraph);
    obj_tree.append(vp, NodeKind::Text("Initial release.".into()));
    let vp2 = obj_tree.append(obj, NodeKind::Paragraph);
    obj_tree.append(vp2, NodeKind::Text("Second paragraph.".into()));

    let obj_empty_va = obj_tree.append(
        obj_tree.root(),
        NodeKind::ObjectDescription {
            classes: "std std-option".into(),
            ids: "cmdoption-tool-sandbox".into(),
            sig_text: "--sandbox <mode>".into(),
            signature_references: Vec::new(),
            source_link: None,
            no_contents_entry: false,
        },
    );
    let p_sb = obj_tree.append(obj_empty_va, NodeKind::Paragraph);
    obj_tree.append(p_sb, NodeKind::Text("Control sandboxing.".into()));
    obj_tree.append(
        obj_empty_va,
        NodeKind::VersionModified {
            kind: "added",
            version: "0.1.0".into(),
        },
    );

    let obj_man = manpage(&obj_tree, &ManOptions::default(), &common::coverage_common_options());
    assert!(obj_man.contains(".TP\n\\fB\\-f <file>\\fR\n\\fBtool\\fR reads \\fIconf.py\\fR\n"), "{obj_man}");
    assert!(
        obj_man.contains(".sp\n\\fIAdded in version 0.1.0:\\fR Initial release.\n"),
        "{obj_man}"
    );
    assert!(obj_man.contains(".sp\nSecond paragraph.\n"), "{obj_man}");
    assert!(
        obj_man.contains(".TP\n\\fB\\-\\-sandbox <mode>\\fR\nControl sandboxing.\n.sp\n\\fIAdded in version 0.1.0.\\fR\n"),
        "{obj_man}"
    );
    assert!(!obj_man.contains("\n.PP\n"), "{obj_man}");
}
