mod common;

use docutilsrs::{Doctree, NodeKind, pseudo_xml, text, to_xml};

#[test]
fn test_pseudoxml_coverage() {
    let rst = common::coverage_rst("html");
    let tree = common::build_coverage_tree(&rst);
    let out = pseudo_xml(&tree);
    assert!(!out.is_empty());
}

#[test]
fn text_and_xml_writers_render_the_coverage_fixture() {
    let rst = common::coverage_rst("html");
    let tree = common::build_coverage_tree(&rst);
    let plain_text = text(&tree);
    let xml = to_xml(&tree);
    assert!(plain_text.contains("Title"));
    assert!(xml.starts_with("<?xml"));
}

#[test]
fn text_and_xml_writers_cover_special_and_deep_nodes() {
    use pyo3::prelude::*;
    use pyo3::types::PyDict;

    let (visit, depart, visit_only, invalid_visit, depart_only) = Python::attach(|py| {
        let globals = PyDict::new(py);
        (
            py.eval(c"lambda attrs: 'OPEN'", Some(&globals), None)
                .unwrap()
                .unbind(),
            py.eval(c"lambda attrs: 'CLOSE'", Some(&globals), None)
                .unwrap()
                .unbind(),
            py.eval(c"lambda attrs: 'OPEN_ONLY'", Some(&globals), None)
                .unwrap()
                .unbind(),
            py.eval(c"lambda attrs: 42", Some(&globals), None)
                .unwrap()
                .unbind(),
            py.eval(c"lambda attrs: 'DEPART_ONLY'", Some(&globals), None)
                .unwrap()
                .unbind(),
        )
    });
    docutilsrs::plugins::register_node_visitor(
        "TextWriterVisitDepart".into(),
        "text".into(),
        visit,
        Some(depart),
    );
    docutilsrs::plugins::register_node_visitor(
        "TextWriterVisitOnly".into(),
        "text".into(),
        visit_only,
        None,
    );
    docutilsrs::plugins::register_node_visitor(
        "TextWriterDepartOnly".into(),
        "text".into(),
        invalid_visit,
        Some(depart_only),
    );

    let mut tree = Doctree::new_document("writers.rst");
    let root = tree.root();
    tree.set_kind(
        root,
        NodeKind::Document {
            source: "writers.rst".into(),
            ids: "writers".into(),
            names: "writers".into(),
            title: "Writer coverage".into(),
        },
    );

    let inline_nodes = tree.append(root, NodeKind::Paragraph);
    let abbreviation = tree.append(
        inline_nodes,
        NodeKind::Abbreviation {
            explanation: "expanded form".into(),
        },
    );
    tree.append(abbreviation, NodeKind::Text("abbr".into()));
    tree.append(
        inline_nodes,
        NodeKind::Abbreviation {
            explanation: String::new(),
        },
    );
    let inline = tree.append(
        inline_nodes,
        NodeKind::Inline {
            classes: String::new(),
        },
    );
    tree.append(inline, NodeKind::Text("plain inline".into()));
    let keyboard = tree.append(inline_nodes, NodeKind::Keyboard);
    tree.append(keyboard, NodeKind::Text("Ctrl+C".into()));
    let subscript = tree.append(inline_nodes, NodeKind::Subscript);
    tree.append(subscript, NodeKind::Text("2".into()));
    let superscript = tree.append(inline_nodes, NodeKind::Superscript);
    tree.append(superscript, NodeKind::Text("2".into()));

    tree.append(root, NodeKind::Comment);
    let docinfo = tree.append(root, NodeKind::Docinfo);
    let date = tree.append(
        docinfo,
        NodeKind::Bibliographic {
            tag: "date",
        },
    );
    tree.append(date, NodeKind::Text("today".into()));
    let rubric = tree.append(root, NodeKind::Rubric);
    tree.append(rubric, NodeKind::Text("Related topics".into()));
    let subtitle = tree.append(
        root,
        NodeKind::Subtitle {
            ids: "subtitle".into(),
            names: String::new(),
        },
    );
    tree.append(subtitle, NodeKind::Text("A subtitle".into()));
    tree.append(
        root,
        NodeKind::SubstitutionReference {
            refname: "replacement".into(),
        },
    );
    tree.append(
        root,
        NodeKind::PendingXref {
            reftype: "class".into(),
            reftarget: "Example".into(),
            refdoc: "index".into(),
            refdomain: "py".into(),
            refprogram: None,
            refexplicit: false,
            warn_missing: true,
        },
    );
    let version = tree.append(
        root,
        NodeKind::VersionModified {
            kind: "added",
            version: "1.0".into(),
        },
    );
    tree.append(version, NodeKind::Text("New feature".into()));

    let bibliography = tree.append(
        root,
        NodeKind::Bibliographic {
            tag: "author",
        },
    );
    tree.append(bibliography, NodeKind::Text("Example Author".into()));

    let quote = tree.append(root, NodeKind::BlockQuote);
    let attribution = tree.append(quote, NodeKind::Attribution);
    tree.append(attribution, NodeKind::Text("Quoted by".into()));

    let blank_quote = tree.append(root, NodeKind::BlockQuote);
    let blank_paragraph = tree.append(blank_quote, NodeKind::Paragraph);
    tree.append(
        blank_paragraph,
        NodeKind::Text("before blank line\n\nafter blank line".into()),
    );

    let epigraph = tree.append(
        root,
        NodeKind::Epigraph {
            classes: String::new(),
        },
    );
    let epigraph_attribution = tree.append(epigraph, NodeKind::Attribution);
    tree.append(epigraph_attribution, NodeKind::Text("Epigraph author".into()));
    let epigraph_body = tree.append(epigraph, NodeKind::Paragraph);
    tree.append(epigraph_body, NodeKind::Text("Epigraph body".into()));

    let admonition = tree.append(
        root,
        NodeKind::GenericAdmonition {
            title: "Custom warning".into(),
            classes: String::new(),
        },
    );
    let warning_body = tree.append(admonition, NodeKind::Paragraph);
    tree.append(warning_body, NodeKind::Text("Warning body".into()));

    let paragraph = tree.append(root, NodeKind::Paragraph);
    tree.append(
        paragraph,
        NodeKind::Math {
            latex: "x + y".into(),
        },
    );

    let extension = tree.append(
        root,
        NodeKind::Extension {
            class_name: "UnregisteredTextWriterExtension".into(),
            attrs: std::collections::BTreeMap::new(),
        },
    );
    let extension_body = tree.append(extension, NodeKind::Paragraph);
    tree.append(extension_body, NodeKind::Text("extension child".into()));

    let visit_depart_extension = tree.append(
        root,
        NodeKind::Extension {
            class_name: "TextWriterVisitDepart".into(),
            attrs: std::collections::BTreeMap::new(),
        },
    );
    let plugin_body = tree.append(visit_depart_extension, NodeKind::Paragraph);
    tree.append(plugin_body, NodeKind::Text("plugin child".into()));
    tree.append(
        root,
        NodeKind::Extension {
            class_name: "TextWriterVisitOnly".into(),
            attrs: std::collections::BTreeMap::new(),
        },
    );
    tree.append(
        root,
        NodeKind::Extension {
            class_name: "TextWriterDepartOnly".into(),
            attrs: std::collections::BTreeMap::new(),
        },
    );

    let citation = tree.append(
        root,
        NodeKind::Citation {
            ids: "citation".into(),
            names: "CIT".into(),
            backrefs: String::new(),
        },
    );
    tree.append(citation, NodeKind::Label);
    let citation_body = tree.append(citation, NodeKind::Paragraph);
    tree.append(citation_body, NodeKind::Text("Citation body".into()));
    tree.append(
        root,
        NodeKind::Citation {
            ids: "empty-citation".into(),
            names: "EMPTY".into(),
            backrefs: String::new(),
        },
    );

    let footnote = tree.append(
        root,
        NodeKind::Footnote {
            ids: "footnote".into(),
            names: String::new(),
            backrefs: String::new(),
            auto: None,
        },
    );
    tree.append(footnote, NodeKind::Label);
    let footnote_body = tree.append(footnote, NodeKind::Paragraph);
    tree.append(footnote_body, NodeKind::Text("Footnote body".into()));
    tree.append(
        root,
        NodeKind::Footnote {
            ids: "empty-footnote".into(),
            names: "1".into(),
            backrefs: String::new(),
            auto: None,
        },
    );
    tree.append(
        root,
        NodeKind::Footnote {
            ids: "symbol-footnote".into(),
            names: "*".into(),
            backrefs: "symbol-reference".into(),
            auto: Some("*"),
        },
    );
    tree.append(
        root,
        NodeKind::FootnoteReference {
            ids: "symbol-reference".into(),
            refid: "symbol-footnote".into(),
            auto: Some("*"),
        },
    );

    let field = tree.append(root, NodeKind::Field);
    let field_name = tree.append(field, NodeKind::FieldName);
    tree.append(field_name, NodeKind::Text("multiline".into()));
    let field_body = tree.append(field, NodeKind::FieldBody);
    let field_paragraph = tree.append(field_body, NodeKind::Paragraph);
    tree.append(
        field_paragraph,
        NodeKind::Text("first field line\nsecond field line".into()),
    );
    tree.append(root, NodeKind::Field);

    let multiline_list = tree.append(root, NodeKind::BulletList { bullet: '-' });
    let list_item = tree.append(multiline_list, NodeKind::ListItem);
    let list_paragraph = tree.append(list_item, NodeKind::Paragraph);
    tree.append(
        list_paragraph,
        NodeKind::Text("first list line\n\nsecond list line".into()),
    );
    tree.append(
        root,
        NodeKind::EnumeratedList {
            enumtype: "arabic",
            prefix: "(".into(),
            suffix: ")".into(),
            start: Some(3),
        },
    );

    tree.append(
        root,
        NodeKind::ObjectDescription {
            classes: "python function".into(),
            ids: "example".into(),
            sig_text: "example()".into(),
            signature_references: Vec::new(),
            no_contents_entry: false,
            source_link: None,
        },
    );
    tree.append(
        root,
        NodeKind::ObjectDescription {
            classes: "cpp function".into(),
            ids: "cpp-example".into(),
            sig_text: "cpp:function void f()".into(),
            signature_references: Vec::new(),
            no_contents_entry: false,
            source_link: None,
        },
    );
    tree.append(
        root,
        NodeKind::ObjectDescription {
            classes: String::new(),
            ids: String::new(),
            sig_text: "unanchored".into(),
            signature_references: Vec::new(),
            no_contents_entry: false,
            source_link: None,
        },
    );
    tree.append(
        root,
        NodeKind::Section {
            ids: "empty-title".into(),
            names: String::new(),
            classes: String::new(),
        },
    );
    tree.append(
        root,
        NodeKind::Reference {
            name: "Standalone reference".into(),
            refuri: "https://example.test".into(),
            anonymous: false,
            classes: String::new(),
        },
    );
    tree.append(
        root,
        NodeKind::Reference {
            name: String::new(),
            refuri: "https://example.test/anonymous".into(),
            anonymous: true,
            classes: "reference".into(),
        },
    );
    tree.append(
        root,
        NodeKind::Section {
            ids: String::new(),
            names: String::new(),
            classes: "highlight".into(),
        },
    );
    tree.append(
        root,
        NodeKind::Entry {
            morecols: 0,
            morerows: 1,
            classes: "text-center".into(),
        },
    );
    tree.append(
        root,
        NodeKind::Target {
            ids: "anonymous-target".into(),
            names: String::new(),
            refuri: String::new(),
            anonymous: true,
        },
    );
    tree.append(root, NodeKind::Text(String::new()));
    tree.append(
        root,
        NodeKind::EnumeratedList {
            enumtype: "loweralpha",
            prefix: String::new(),
            suffix: ".".into(),
            start: None,
        },
    );
    tree.append(
        root,
        NodeKind::LiteralBlock {
            ids: None,
            classes: String::new(),
            caption: None,
            source: Some("example.rst".into()),
        },
    );
    let trailing_newline = tree.append(root, NodeKind::Paragraph);
    tree.append(
        trailing_newline,
        NodeKind::Text("This block ends in a newline\n".into()),
    );

    tree.append(
        root,
        NodeKind::Toctree {
            caption: None,
            maxdepth: -1,
            hidden: false,
            entries: Vec::new(),
        },
    );

    let mut deep_parent = root;
    for _ in 0..512 {
        deep_parent = tree.append(
            deep_parent,
            NodeKind::Container {
                classes: String::new(),
            },
        );
    }
    tree.append(
        deep_parent,
        NodeKind::SystemMessage {
            level: 2,
            ty: "WARNING",
            ids: String::new(),
            backrefs: String::new(),
            line: None,
        },
    );
    tree.append(
        deep_parent,
        NodeKind::SystemMessage {
            level: 2,
            ty: "WARNING",
            ids: "warning".into(),
            backrefs: "warning-reference".into(),
            line: Some(12),
        },
    );
    tree.append(
        deep_parent,
        NodeKind::MathBlock {
            latex: "a = b".into(),
        },
    );
    tree.append(deep_parent, NodeKind::Transition);

    let plain_text = text(&tree);
    let xml = to_xml(&tree);
    assert!(plain_text.contains(":author: Example Author"));
    assert!(plain_text.contains("-- Quoted by"));
    assert!(plain_text.contains("Custom warning:"));
    assert!(plain_text.contains("Warning body"));
    assert!(plain_text.contains(":math:`x + y`"));
    assert!(plain_text.contains("a = b"));
    assert!(plain_text.contains(&"-".repeat(20)));
    assert!(plain_text.contains("extension child"));
    assert!(plain_text.contains("OPENplugin childCLOSE"));
    assert!(plain_text.contains("OPEN_ONLY"));
    assert!(plain_text.contains("DEPART_ONLY"));
    assert!(plain_text.contains("-- Epigraph author"));
    assert!(plain_text.contains("Standalone reference"));
    assert!(plain_text.contains("void f()"));
    assert!(!plain_text.contains("cpp:function"));
    assert!(xml.contains("<abbreviation"));
    assert!(xml.contains("<keyboard>"));
    assert!(xml.contains("<pending_xref"));
    assert!(xml.contains("<versionmodified"));
    assert!(xml.contains("<toctree>"));
    assert!(xml.contains("<inline>"));
    assert!(xml.contains("start=\"3\""));
    assert!(xml.contains("backrefs=\"symbol-reference\""));
    assert!(xml.contains("source=\"example.rst\""));
    assert!(xml.contains("morerows=\"1\""));
    assert!(xml.contains("title=\"Writer coverage\""));
}
