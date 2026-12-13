use docutilsrs::{html5, parse_rst};

fn render_html(src: &str) -> String {
    let tree = parse_rst(src);
    html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    )
}

fn render_sphinx_html(src: &str) -> String {
    let tree = parse_rst(src);
    html5(
        &tree,
        &docutilsrs::cli::Html5Options {
            sphinx_compat: true,
            ..docutilsrs::cli::Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    )
}

#[test]
fn test_core_directives_parsing() {
    let src = r#"
.. rubric:: Title of Rubric

.. contents:: Table of Contents

.. versionadded:: 1.2
   New feature added.

.. only:: html

   Content for HTML build.

.. todo::

   Fix this issue.

.. glossary::

   Term 1
      Definition 1.

.. list-table::
   * - Cell 1
     - Cell 2

.. csv-table::
   Header 1, Header 2
   Val 1, Val 2
"#;

    let html = render_html(src);

    assert!(html.contains("Title of Rubric"), "rubric check: {html}");
    assert!(
        !html.contains("<nav class=\"contents"),
        "empty contents directive should not emit a topic: {html}"
    );
    assert!(
        html.contains("versionmodified added"),
        "versionadded check: {html}"
    );
    assert!(html.contains("only html"), "only check: {html}");
    assert!(html.contains("todo"), "todo check: {html}");
    assert!(html.contains("glossary"), "glossary check: {html}");
    assert!(html.contains("<table>"), "table check: {html}");
}

#[test]
fn version_removed_directive_aliases_render_removed_content() {
    for directive in ["versionremoved", "version-removed"] {
        let html = render_html(&format!(
            ".. {directive}:: 2.0\n\n   No longer available.\n"
        ));
        assert!(html.contains("versionmodified removed"), "{directive}: {html}");
        assert!(html.contains("No longer available."), "{directive}: {html}");
    }
}

#[test]
fn default_role_directive_handles_unknown_and_empty_names() {
    let output = docutilsrs::pseudo_xml(&parse_rst(
        ".. default-role:: unknown-role\n\n.. default-role::\n",
    ));
    assert!(
        output.contains("Unknown interpreted text role \"unknown-role\"."),
        "{output}"
    );
}

#[test]
fn directive_options_cover_contents_code_and_csv_paths() {
    let src = r#"
.. contents::
   :local:
   :depth: invalid
   :class: custom, fancy

.. contents::

.. code-block:: python
   :caption: Example
   :linenos:
   :emphasize-lines: 1

   x = 1

.. code::

   plain

.. csv-table::
   :header-rows: 1

   Name, Value
   x, 1
"#;

    let tree = parse_rst(src);
    let contents_classes = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::Container { classes } => Some(classes.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        contents_classes,
        vec![
            "contents local custom fancy sphinxdocrs-contents-depth-0 sphinxdocrs-contents-id-contents",
            "contents sphinxdocrs-contents-depth-0 sphinxdocrs-contents-id-contents",
        ]
    );
    let literal_blocks = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::LiteralBlock {
                classes, caption, ..
            } => Some((classes.clone(), caption.clone())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        literal_blocks,
        vec![
            ("code python linenos".into(), Some("Example".into())),
            ("code".into(), None),
        ]
    );

    let html = render_html(src);

    assert!(html.contains("Example"));
    assert!(html.contains("<thead>"));
    assert!(html.contains("Name"));
}

#[test]
fn list_table_widths_use_custom_values_only_when_the_count_matches() {
    let tree = parse_rst(
        ".. list-table::\n   :header-rows: 1\n   :widths: 20 80\n\n   * - Name\n     - Value\n   * - item\n     - 1\n\n.. list-table::\n   :header-rows: invalid\n   :widths: 20 invalid\n\n   * - A\n     - B\n",
    );
    let colwidths = (0..tree.nodes_len())
        .filter_map(|id| match tree.node(id).kind {
            docutilsrs::NodeKind::Colspec { colwidth } => Some(colwidth),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(colwidths, vec![20, 80, 10, 10]);
}

#[test]
fn list_table_handles_empty_and_plain_cell_content() {
    let tree = parse_rst(
        ".. list-table::\n   :widths: 50 50\nOutside paragraph.\n\n.. list-table::\n\n   * plain row\n\n.. list-table::\n\n   * - Link__\n     - .. __: https://example.test/anonymous\n\n.. list-table::\n\n   * .. _named: https://example.test/named\n\n.. list-table::\nUnindented paragraph.\n\n.. list-table::\n   :widths: 50 50",
    );
    let output = docutilsrs::pseudo_xml(&tree);
    assert!(output.contains("plain row"), "{output}");
    assert!(
        output.contains("https://example.test/anonymous"),
        "{output}"
    );
    assert!(output.contains("Outside paragraph."), "{output}");

    for source in [
        ".. list-table::",
        ".. list-table::\nOutside paragraph.\n",
        ".. list-table::\n\n   plain cell\n",
        ".. list-table::\n   :widths: 50 50",
        ".. list-table::\n\n   * .. _named: https://example.test/named",
    ] {
        let tree = parse_rst(source);
        let table_count = (0..tree.nodes_len())
            .filter(|&id| tree.node(id).kind == docutilsrs::NodeKind::Table)
            .count();
        assert_eq!(table_count, 1, "{source}");
    }
}

#[test]
fn image_and_figure_directives_retain_options_and_caption_content() {
    let tree = parse_rst(
        ".. image:: diagram.png\n   :alt: System diagram\n   :width: 320px\n   :height: 200px\n   :align: center\n   :target: https://example.test/diagram\n   :class: border\n\n.. figure:: graph.png\n   :alt: Graph\n   :width: 50%\n   :height: 4cm\n   :align: right\n   :target: #graph\n   :class: diagram\n\n   Graph caption.\n\n   A legend paragraph.\n",
    );
    let images = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::Image {
                uri,
                alt,
                width,
                height,
                classes,
            } => Some((
                uri.clone(),
                alt.clone(),
                width.clone(),
                height.clone(),
                classes.clone(),
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        images,
        vec![
            (
                "diagram.png".into(),
                Some("System diagram".into()),
                Some("320px".into()),
                Some("200px".into()),
                "align-center border".into(),
            ),
            (
                "graph.png".into(),
                Some("Graph".into()),
                Some("50%".into()),
                Some("4cm".into()),
                String::new(),
            ),
        ]
    );

    let figure_classes = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::Figure { classes, .. } => Some(classes.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(figure_classes, vec!["align-right diagram"]);

    let image_targets = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::Reference {
                refuri, classes, ..
            } => Some((refuri.clone(), classes.clone())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        image_targets,
        vec![
            (
                "https://example.test/diagram".into(),
                "reference external image-reference".into(),
            ),
            ("#graph".into(), "reference internal image-reference".into(),),
        ]
    );

    let has_caption =
        (0..tree.nodes_len()).any(|id| tree.node(id).kind == docutilsrs::NodeKind::Caption);
    let has_legend =
        (0..tree.nodes_len()).any(|id| tree.node(id).kind == docutilsrs::NodeKind::Legend);
    assert!(has_caption);
    assert!(has_legend);
}

#[test]
fn image_and_figure_directives_handle_empty_and_dedented_content() {
    let tree = parse_rst(
        ".. image:: bare.png\n\n.. image:: bordered.png\n   :class: frame\nOutside paragraph.\n\n.. figure:: list.png\n\n   * item\n\n.. figure:: empty.png",
    );
    let image_uris = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::Image { uri, .. } => Some(uri.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut sorted_image_uris = image_uris;
    sorted_image_uris.sort();
    assert_eq!(
        sorted_image_uris,
        vec!["bare.png", "bordered.png", "empty.png", "list.png"]
    );
    let figure_count = (0..tree.nodes_len())
        .filter(|&id| matches!(&tree.node(id).kind, docutilsrs::NodeKind::Figure { .. }))
        .count();
    let caption_count = (0..tree.nodes_len())
        .filter(|&id| tree.node(id).kind == docutilsrs::NodeKind::Caption)
        .count();
    assert_eq!(figure_count, 2);
    assert_eq!(caption_count, 0);

    let image_at_eof = parse_rst(".. image:: eof.png");
    assert!((0..image_at_eof.nodes_len()).any(|id| {
        matches!(
            &image_at_eof.node(id).kind,
            docutilsrs::NodeKind::Image { uri, .. } if uri == "eof.png"
        )
    }));

    let image_options_at_eof = parse_rst(".. image:: options.png\n   :alt: ending");
    assert!((0..image_options_at_eof.nodes_len()).any(|id| {
        matches!(
            &image_options_at_eof.node(id).kind,
            docutilsrs::NodeKind::Image {
                alt: Some(alt), ..
            } if alt == "ending"
        )
    }));

    let unindented_figure = parse_rst(".. figure:: no-caption.png\nOutside the figure.\n");
    let figure_count = (0..unindented_figure.nodes_len())
        .filter(|&id| {
            matches!(
                &unindented_figure.node(id).kind,
                docutilsrs::NodeKind::Figure { .. }
            )
        })
        .count();
    assert_eq!(figure_count, 1);

    let dedented_figure =
        parse_rst(".. figure:: no-caption.png\n   :class: frame\nOutside the figure.\n");
    let caption_count = (0..dedented_figure.nodes_len())
        .filter(|&id| dedented_figure.node(id).kind == docutilsrs::NodeKind::Caption)
        .count();
    assert_eq!(caption_count, 0);
}

#[test]
fn epigraph_and_graphviz_directives_parse_argument_options_and_code() {
    let epigraph = parse_rst(
        ".. epigraph:: Quoted text\n   Continuation.\n\n.. epigraph::\n\n   Body text.\n\n.. epigraph::",
    );
    let epigraph_xml = docutilsrs::pseudo_xml(&epigraph);
    assert!(epigraph_xml.contains("Quoted text"));
    assert!(epigraph_xml.contains("Continuation."));
    assert!(epigraph_xml.contains("Body text."));

    let graphviz = docutilsrs::parse_rst_with_security_options(
        ".. graphviz::\n   :alt: Directed graph\n   :align: center\n   :caption: Sample graph\n   :class: diagram, wide\n   :layout: dot\n\n   digraph Example {\n   A -> B\n   }\n",
        "index.rst",
        docutilsrs::parser::TitlePromotion::Preserve,
        true,
        true,
        &docutilsrs::ParserOptions::default(),
    );
    let attributes = (0..graphviz.nodes_len())
        .find_map(|id| match &graphviz.node(id).kind {
            docutilsrs::NodeKind::Extension { class_name, attrs }
                if class_name == "sphinxdocrs.graphviz" =>
            {
                Some(attrs)
            }
            _ => None,
        })
        .expect("graphviz extension node");
    assert_eq!(
        attributes.get("alt"),
        Some(&docutilsrs::NodeAttributeValue::String(
            "Directed graph".into()
        ))
    );
    assert_eq!(
        attributes.get("layout"),
        Some(&docutilsrs::NodeAttributeValue::String("dot".into()))
    );
    assert_eq!(
        attributes.get("classes"),
        Some(&docutilsrs::NodeAttributeValue::List(vec![
            docutilsrs::NodeAttributeValue::String("diagram".into()),
            docutilsrs::NodeAttributeValue::String("wide".into()),
        ]))
    );
}

#[test]
fn inheritance_diagram_parses_all_supported_options() {
    let tree = docutilsrs::parse_rst_with_security_options(
        ".. inheritance-diagram:: Base Child\n   :parts: 2\n   :private-bases:\n   :top-classes: Base, Root\n   :include-subclasses:\n   unknown option\n",
        "index.rst",
        docutilsrs::parser::TitlePromotion::Preserve,
        true,
        true,
        &docutilsrs::ParserOptions::default(),
    );
    let attributes = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::Extension { class_name, attrs }
                if class_name == "sphinxdocrs.inheritance-diagram" =>
            {
                Some(attrs)
            }
            _ => None,
        })
        .expect("inheritance diagram extension node");
    assert_eq!(
        attributes.get("parts"),
        Some(&docutilsrs::NodeAttributeValue::Signed(2))
    );
    assert_eq!(
        attributes.get("private_bases"),
        Some(&docutilsrs::NodeAttributeValue::Bool(true))
    );
    assert_eq!(
        attributes.get("include_subclasses"),
        Some(&docutilsrs::NodeAttributeValue::Bool(true))
    );
}

#[test]
fn csv_table_skips_blank_data_rows_and_object_can_disable_typesetting() {
    let csv = parse_rst(".. csv-table::\n\n   A, B\n\n   C, D\n");
    let csv_xml = docutilsrs::pseudo_xml(&csv);
    assert!(csv_xml.contains("A"), "{csv_xml}");
    assert!(csv_xml.contains("C"), "{csv_xml}");

    let object =
        parse_rst(".. object:: hidden\n   :no-typesetting:\n\n   This object is not typeset.\n");
    let object_xml = docutilsrs::pseudo_xml(&object);
    assert!(
        !object_xml.contains("This object is not typeset."),
        "{object_xml}"
    );
}

#[test]
fn csv_table_without_indented_content_does_not_consume_following_text() {
    let empty = parse_rst(".. csv-table::\n");
    let following = parse_rst(".. csv-table::\nOutside paragraph.\n");

    let table_count = |tree: &docutilsrs::Doctree| {
        (0..tree.nodes_len())
            .filter(|&id| matches!(&tree.node(id).kind, docutilsrs::NodeKind::Table { .. }))
            .count()
    };
    assert_eq!(table_count(&empty), 1);
    assert_eq!(table_count(&following), 1);
    assert!(docutilsrs::pseudo_xml(&following).contains("Outside paragraph."));
}

#[test]
fn empty_glossary_and_only_directives_keep_empty_content() {
    let tree = parse_rst(
        ".. glossary::\n\n.. glossary::\n   Term\n      Definition\n\n.. only:: html\n\n.. program:: python\n\n.. program:: None\n\n.. program::",
    );
    let output = docutilsrs::pseudo_xml(&tree);
    assert!(output.contains("Definition"), "{output}");
    assert!(output.contains("only html"), "{output}");
    assert!(!output.contains("None"), "{output}");
}

#[test]
fn cpp_class_signatures_join_only_indented_continuations() {
    let signatures_for = |source: &str| {
        let tree = parse_rst(source);
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                docutilsrs::NodeKind::ObjectDescription { sig_text, .. } => Some(sig_text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    assert_eq!(
        signatures_for(".. cpp:class:: template<T> \\\n   Widget\n"),
        vec!["cpp:class template<T> Widget".to_string()]
    );

    for source in [
        ".. cpp:class:: Widget \\",
        ".. cpp:class:: Widget \\\nNotIndented\n",
        ".. cpp:class:: Widget \\\n   \n",
    ] {
        assert_eq!(
            signatures_for(source),
            vec!["cpp:class Widget \\".to_string()]
        );
    }
}

#[test]
fn language_specific_object_directives_cover_aliases_and_fallbacks() {
    let source = ".. cpp:alias:: PreviousName\n\n\
.. js:class:: Widget\n\n\
   JavaScript class.\n\n\
.. event:: app-ready\n\n\
   Emitted when ready.\n\n\
.. class:: empty\n\n\
.. class:: wrapper\n\n\
   Wrapped content.\n\n\
.. code::\n\n\
   code\n";
    let tree = parse_rst(source);
    let descriptions = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } => Some((classes.as_str(), ids.as_str(), sig_text.as_str())),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert!(
        descriptions.contains(&("cpp-alias-target", "", "PreviousName")),
        "{descriptions:?}"
    );
    assert!(descriptions.contains(&("js js class", "js-widget", "js:class Widget")));
    assert!(descriptions.contains(&("std event", "event-app-ready", "app-ready")));

    let output = docutilsrs::pseudo_xml(&tree);
    assert!(output.contains("Wrapped content."), "{output}");
    assert!(output.contains("classes=\"code\""), "{output}");
}

#[test]
fn generic_admonition_consumes_class_and_body_options() {
    let tree = parse_rst(
        ".. admonition:: Notice\n\n   :name: notice\n   :class: custom\n   Body text.\n\n.. admonition:: Empty\nAfter empty admonition.\n",
    );
    let admonitions = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::GenericAdmonition { title, classes } => {
                Some((title.clone(), classes.clone(), tree.node(id).children.len()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(
        admonitions,
        vec![
            ("Notice".into(), "custom".into(), 1),
            ("Empty".into(), String::new(), 0),
        ]
    );
    assert!(docutilsrs::pseudo_xml(&tree).contains("After empty admonition."));

    let less_indented_content = parse_rst(
        ".. admonition:: Notice\n\n      :class: custom\n  Sibling paragraph.\n",
    );
    let classes = (0..less_indented_content.nodes_len())
        .filter_map(|id| match &less_indented_content.node(id).kind {
            docutilsrs::NodeKind::GenericAdmonition { classes, .. } => Some(classes.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(classes, vec!["custom"]);
}

#[test]
fn raw_directive_handles_file_url_and_content_conflicts() {
    let tmp = std::env::temp_dir().join(format!("docutilsrs_raw_directive_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("snippet.html"), "<p>from file</p>\n").unwrap();
    std::fs::write(tmp.join("rows.csv"), "name,value\nsample,1\n").unwrap();
    let main_path = tmp.join("main.rst");
    let options = docutilsrs::ParserOptions {
        file_insertion_enabled: true,
        raw_enabled: true,
        source_root: Some(tmp.clone()),
        ..Default::default()
    };
    let parse = |source: &str| {
        docutilsrs::parse_rst_with_security_options(
            source,
            main_path.to_str().unwrap(),
            docutilsrs::TitlePromotion::Preserve,
            true,
            false,
            &options,
        )
    };

    let from_file = docutilsrs::pseudo_xml(&parse(
        ".. raw:: html\n   :encoding: utf-8\n   :class: extra\n   :file: snippet.html\n",
    ));
    assert!(from_file.contains("from file"), "{from_file}");

    let csv_file = docutilsrs::pseudo_xml(&parse(".. csv-table::\n   :file: rows.csv\n"));
    assert!(
        !csv_file.contains("\"csv-table\" directive disabled."),
        "{csv_file}"
    );
    let csv_url = docutilsrs::pseudo_xml(&parse(
        ".. csv-table::\n   :url: https://example.test/rows.csv\n",
    ));
    assert!(
        !csv_url.contains("\"csv-table\" directive disabled."),
        "{csv_url}"
    );

    let raw_disabled_options = docutilsrs::ParserOptions {
        raw_enabled: false,
        file_insertion_enabled: true,
        source_root: Some(tmp.clone()),
        ..Default::default()
    };
    let raw_disabled = docutilsrs::parse_rst_with_security_options(
        ".. raw:: html\n\n   <p>blocked</p>\n",
        main_path.to_str().unwrap(),
        docutilsrs::TitlePromotion::Preserve,
        true,
        false,
        &raw_disabled_options,
    );
    let raw_disabled_xml = docutilsrs::pseudo_xml(&raw_disabled);
    assert!(
        raw_disabled_xml.contains("\"raw\" directive disabled."),
        "{raw_disabled_xml}"
    );

    let insertion_disabled_options = docutilsrs::ParserOptions {
        raw_enabled: true,
        file_insertion_enabled: false,
        source_root: Some(tmp.clone()),
        ..Default::default()
    };
    for source in [
        ".. raw:: html\n   :file: snippet.html\n",
        ".. raw:: html\n   :url: https://example.test/blocked.html\n",
    ] {
        let insertion_disabled = docutilsrs::parse_rst_with_security_options(
            source,
            main_path.to_str().unwrap(),
            docutilsrs::TitlePromotion::Preserve,
            true,
            false,
            &insertion_disabled_options,
        );
        let insertion_disabled_xml = docutilsrs::pseudo_xml(&insertion_disabled);
        assert!(
            insertion_disabled_xml.contains("\"raw\" directive disabled."),
            "{insertion_disabled_xml}"
        );
    }
    let inline_raw = docutilsrs::parse_rst_with_security_options(
        ".. raw:: html\n\n   <p>inline raw remains enabled</p>\n",
        main_path.to_str().unwrap(),
        docutilsrs::TitlePromotion::Preserve,
        true,
        false,
        &insertion_disabled_options,
    );
    let inline_raw_xml = docutilsrs::pseudo_xml(&inline_raw);
    assert!(
        inline_raw_xml.contains("inline raw remains enabled"),
        "{inline_raw_xml}"
    );

    let missing_file = docutilsrs::pseudo_xml(&parse(".. raw:: html\n   :file: missing.html\n"));
    assert!(
        missing_file.contains("Problems with \"raw\" directive path"),
        "{missing_file}"
    );

    let url = docutilsrs::pseudo_xml(&parse(
        ".. raw:: html\n   :url: https://example.test/raw.html\n",
    ));
    assert!(url.contains("URL fetching is not supported"), "{url}");

    let conflict = docutilsrs::pseudo_xml(&parse(
        ".. raw:: html\n   :file: snippet.html\n\n   inline content\n",
    ));
    assert!(
        conflict.contains("may not both specify an external file and have content"),
        "{conflict}"
    );

    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn include_directive_stops_at_the_nesting_limit() {
    let tmp = std::env::temp_dir().join(format!("docutilsrs_include_depth_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let main_path = tmp.join("main.rst");
    for level in 0..18 {
        let content = if level == 17 {
            "Reached end.\n".to_string()
        } else {
            format!(".. include:: level{}.rst\n", level + 1)
        };
        std::fs::write(tmp.join(format!("level{level}.rst")), content).unwrap();
    }
    let options = docutilsrs::ParserOptions {
        file_insertion_enabled: true,
        ..Default::default()
    };
    let tree = docutilsrs::parse_rst_with_security_options(
        ".. include:: level0.rst\n",
        main_path.to_str().unwrap(),
        docutilsrs::TitlePromotion::Preserve,
        true,
        false,
        &options,
    );
    let output = docutilsrs::pseudo_xml(&tree);
    assert!(
        output.contains("include\" depth limit exceeded"),
        "{output}"
    );
    let missing = docutilsrs::parse_rst_with_security_options(
        ".. include:: missing.rst\n",
        main_path.to_str().unwrap(),
        docutilsrs::TitlePromotion::Preserve,
        true,
        false,
        &options,
    );
    let missing_output = docutilsrs::pseudo_xml(&missing);
    assert!(
        missing_output.contains("include: file not found: missing.rst"),
        "{missing_output}"
    );
    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn literalinclude_reads_files_and_reports_missing_sources() {
    let tmp =
        std::env::temp_dir().join(format!("docutilsrs_literalinclude_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("source.rs"), "fn sample() {}\n").unwrap();
    let main_path = tmp.join("main.rst");
    let options = docutilsrs::ParserOptions {
        file_insertion_enabled: true,
        source_root: Some(tmp.clone()),
        ..Default::default()
    };
    let tree = docutilsrs::parse_rst_with_security_options(
        ".. literalinclude:: source.rs\n   :language: rust\n\n.. literalinclude:: source.rs\n\n.. literalinclude:: source.rs\n   :encoding: utf-8\n   not-an-option\n",
        main_path.to_str().unwrap(),
        docutilsrs::TitlePromotion::Preserve,
        true,
        false,
        &options,
    );
    let literal_classes = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            docutilsrs::NodeKind::LiteralBlock { classes, .. } => Some(classes.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(literal_classes, vec!["code rust", "code", "code"]);

    let missing = docutilsrs::parse_rst_with_security_options(
        ".. literalinclude:: missing.rs\n",
        main_path.to_str().unwrap(),
        docutilsrs::TitlePromotion::Preserve,
        true,
        false,
        &options,
    );
    let output = docutilsrs::pseudo_xml(&missing);
    assert!(
        output.contains("literalinclude: file not found: missing.rs"),
        "{output}"
    );

    let options_at_eof = docutilsrs::parse_rst_with_security_options(
        ".. literalinclude:: source.rs\n   :language: rust",
        main_path.to_str().unwrap(),
        docutilsrs::TitlePromotion::Preserve,
        true,
        false,
        &options,
    );
    assert!((0..options_at_eof.nodes_len()).any(|id| {
        matches!(
            &options_at_eof.node(id).kind,
            docutilsrs::NodeKind::LiteralBlock { classes, .. } if classes == "code rust"
        )
    }));

    std::fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn rst_domain_object_options_are_consumed() {
    let src = r#"
.. rst:directive:: foo
   :no-contents-entry:
   :no-index-entry:

   Foo description.

.. rst:role:: sample
   :no-contents-entry:
   :no-index-entry:

   Role description.
"#;

    let tree = parse_rst(src);
    let html = html5(
        &tree,
        &docutilsrs::cli::Html5Options {
            sphinx_compat: true,
            ..docutilsrs::cli::Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains("Foo description."), "{html}");
    assert!(html.contains("Role description."), "{html}");
    assert!(!html.contains("<dt>no-contents-entry</dt>"), "{html}");
    assert!(!html.contains("<dt>no-index-entry</dt>"), "{html}");
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        docutilsrs::NodeKind::ObjectDescription {
            no_contents_entry: true,
            ..
        }
    )));
}

#[test]
fn test_domain_and_extension_directives() {
    let src = r#"
.. py:function:: foo(a, b=1)

   Python function docstring.

.. autoclass:: MyClass

.. graphviz::

   digraph { A -> B; }
"#;

    let html = render_html(src);

    assert!(
        html.contains(
            "<dl class=\"py py function\"><dt class=\"sig sig-object py\" id=\"foo\">foo(a, b=1)"
        ),
        "HTML output: {html}"
    );
    assert!(html.contains("py:autoclass MyClass"), "HTML output: {html}");
    assert!(html.contains("graphviz"), "HTML output: {html}");
}

#[test]
fn test_formatting_and_domain_roles() {
    let src = r#"
Text with :abbr:`LIFO (Last In First Out)`, :sub:`2`, :sup:`10`, :kbd:`Ctrl+C`.
Security references: :cve:`2021-12345`, :cwe:`79`.
Cross references: :ref:`target-label`, :doc:`index`, :py:func:`my_func`.
Code and docutils links: :code-py:`x = 1`, :dudir:`include`.
"#;

    let html = render_html(src);

    assert!(
        html.contains("<abbr title=\"Last In First Out\">LIFO</abbr>"),
        "HTML output: {html}"
    );
    assert!(html.contains("<sub>2</sub>"), "HTML output: {html}");
    assert!(html.contains("<sup>10</sup>"), "HTML output: {html}");
    assert!(
        html.contains("<kbd class=\"kbd\">Ctrl+C</kbd>"),
        "HTML output: {html}"
    );
    assert!(html.contains("CVE-2021-12345"), "HTML output: {html}");
    assert!(html.contains("CWE-79"), "HTML output: {html}");
    assert!(
        html.contains("class=\"xref std std-ref\""),
        "HTML output: {html}"
    );
    assert!(
        html.contains("class=\"xref py py-func\""),
        "HTML output: {html}"
    );
    assert!(
        html.contains("class=\"code python\""),
        "HTML output: {html}"
    );
    assert!(
        html.contains("https://docutils.sourceforge.io/docs/ref/rst/directives.html#include"),
        "HTML output: {html}"
    );
}

#[test]
fn test_inline_literal_ending_with_backtick() {
    let src = "And now, you can write ``:py:func:`io.open``` and ``:ref:`` or ``:doc:``.";
    let html = render_sphinx_html(src);

    assert!(
        html.contains(
            "<code class=\"docutils literal notranslate\"><span class=\"pre\">:py:func:`io.open`</span></code>"
        ),
        "HTML output: {html}"
    );
    assert!(
        html.contains(
            "<code class=\"docutils literal notranslate\"><span class=\"pre\">:ref:</span></code>"
        ),
        "HTML output: {html}"
    );
    assert!(
        html.contains(
            "<code class=\"docutils literal notranslate\"><span class=\"pre\">:doc:</span></code>"
        ),
        "HTML output: {html}"
    );
}
