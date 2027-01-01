//! Rust-side parser tests: shape of the doctree on the phase 1 slice.
//!
//! Byte-for-byte parity against vendored docutils' pseudo-XML writer is
//! asserted from Python in `src/tests/test_parity_pseudoxml.py`, which has
//! the upstream available.

use docutilsrs::{
    NodeKind, TitlePromotion, html5, parse_rst, parse_rst_for_sphinx,
    parse_rst_with_options_and_docutils_links, pseudo_xml,
};

type ExpectedBlockKind = (&'static str, fn(&NodeKind) -> bool);

#[test]
fn python_attribute_id_excludes_type_annotation_and_default() {
    let tree = parse_rst(
        ".. py:class:: sphinx.domains.Domain\n\n   .. py:attribute:: dangling_warnings: ClassVar[dict[str, str]] = {}\n",
    );
    let attribute_id = (0..tree.nodes_len()).find_map(|id| match &tree.node(id).kind {
        NodeKind::ObjectDescription { classes, ids, .. }
            if classes.split_whitespace().any(|class| class == "attribute") =>
        {
            Some(ids.as_str())
        }
        _ => None,
    });

    assert_eq!(attribute_id, Some("dangling_warnings"));
}

#[test]
fn empty_input_yields_only_document() {
    let tree = parse_rst("");
    insta::assert_snapshot!("empty", pseudo_xml(&tree));
}

#[test]
fn single_paragraph() {
    insta::assert_snapshot!("single_paragraph", pseudo_xml(&parse_rst("Hello world.")));
}

#[test]
fn two_paragraphs() {
    insta::assert_snapshot!(
        "two_paragraphs",
        pseudo_xml(&parse_rst("First.\n\nSecond."))
    );
}

#[test]
fn inline_emphasis_strong_literal() {
    let src = "A *star* and **strong** and ``lit``.";
    insta::assert_snapshot!("inline_mix", pseudo_xml(&parse_rst(src)));
}

#[test]
fn inline_markup_does_not_nest() {
    // Per rST: `*italic*` inside `**...**` stays as plain text.
    let src = "**bold and *italic* inside**";
    insta::assert_snapshot!("no_nesting", pseudo_xml(&parse_rst(src)));
}

#[test]
fn substitution_definitions_expand_inline_uses() {
    let tree = parse_rst(".. |sub| replace:: replacement\n\nUse |sub|.");
    let output = pseudo_xml(&tree);
    assert!(output.contains("replacement"), "{output}");
    assert!(!output.contains("|sub|"), "{output}");

    let image = parse_rst(".. |logo| image:: logo.png\n   :alt: Logo\n");
    assert!((0..image.nodes_len()).any(|id| matches!(
        &image.node(id).kind,
        NodeKind::SubstitutionDefinition { .. }
    )));
    assert!((0..image.nodes_len()).any(
        |id| matches!(&image.node(id).kind, NodeKind::Image { uri, .. } if uri == "logo.png")
    ));
}

#[test]
fn malformed_substitution_markers_are_not_references() {
    let tree = parse_rst("Empty || marker and multiline |name\n| marker.");
    let references = (0..tree.nodes_len())
        .filter(|&id| matches!(&tree.node(id).kind, NodeKind::SubstitutionReference { .. }))
        .count();
    assert_eq!(references, 0);
}

#[test]
fn literal_does_not_nest() {
    // The * inside a literal must remain plain text, not become emphasis.
    let src = "``*not emphasis*``";
    insta::assert_snapshot!("literal_no_nest", pseudo_xml(&parse_rst(src)));
}

#[test]
fn bullet_list_hyphen() {
    let src = "- one\n- two\n- three";
    insta::assert_snapshot!("bullet_list_hyphen", pseudo_xml(&parse_rst(src)));
}

#[test]
fn paragraph_surrounding_bullet_list() {
    let src = "Before.\n\n- a\n- b\n\nAfter.";
    insta::assert_snapshot!("around_bullet_list", pseudo_xml(&parse_rst(src)));
}

#[test]
fn escape_blocks_emphasis() {
    let src = "\\*not emphasis* here";
    insta::assert_snapshot!("escape_blocks_emphasis", pseudo_xml(&parse_rst(src)));
}

#[test]
fn escape_whitespace_collapses() {
    // `\ ` is consumed entirely.
    let src = "a \\ b";
    insta::assert_snapshot!("escape_ws_collapses", pseudo_xml(&parse_rst(src)));
}

#[test]
fn multi_line_paragraph() {
    let src = "line one\nline two\nline three";
    insta::assert_snapshot!("multi_line_paragraph", pseudo_xml(&parse_rst(src)));
}

#[test]
fn paragraph_double_colon_extracts_indented_literal_blocks() {
    let examples = [
        (
            "Example::\n\n    code\n\nAfter.",
            vec!["Example:", "After."],
            vec!["code"],
        ),
        ("Example ::\n\n    code", vec!["Example"], vec!["code"]),
        ("::\n\n    code", vec![], vec!["code"]),
        ("Example::\n\nAfter.", vec!["Example:", "After."], vec![]),
        ("Example::", vec!["Example:"], vec![]),
    ];

    for (source, expected_paragraphs, expected_literals) in examples {
        let tree = parse_rst(source);
        let paragraph_count = (0..tree.nodes_len())
            .filter(|&id| matches!(&tree.node(id).kind, NodeKind::Paragraph))
            .count();
        let literal_count = (0..tree.nodes_len())
            .filter(|&id| matches!(&tree.node(id).kind, NodeKind::LiteralBlock { .. }))
            .count();
        let output = pseudo_xml(&tree);
        assert_eq!(paragraph_count, expected_paragraphs.len(), "{output}");
        assert_eq!(literal_count, expected_literals.len(), "{output}");
        for expected in expected_paragraphs.into_iter().chain(expected_literals) {
            assert!(output.contains(expected), "{output}");
        }
    }
}

#[test]
fn indented_block_quote_stops_at_outdent() {
    let tree = parse_rst("    Quoted paragraph.\n\nAfter the quote.\n");
    let block_quotes = (0..tree.nodes_len())
        .filter(|&id| matches!(&tree.node(id).kind, NodeKind::BlockQuote))
        .count();
    let paragraphs = (0..tree.nodes_len())
        .filter(|&id| matches!(&tree.node(id).kind, NodeKind::Paragraph))
        .count();
    assert_eq!(block_quotes, 1);
    assert_eq!(paragraphs, 2);
}

#[test]
fn transitions_separate_adjacent_paragraphs() {
    let tree = parse_rst("Before.\n\n----\n\nAfter.");
    let transitions = (0..tree.nodes_len())
        .filter(|&id| matches!(&tree.node(id).kind, NodeKind::Transition))
        .count();
    assert_eq!(transitions, 1);
}

#[test]
fn pending_classes_merge_into_the_following_classed_block() {
    let section = parse_rst(".. class:: pending\n\nHeading\n=======\n");
    let section_classes = (0..section.nodes_len()).find_map(|id| match &section.node(id).kind {
        NodeKind::Section { classes, .. } => Some(classes.as_str()),
        _ => None,
    });
    assert_eq!(section_classes, Some("pending"));

    let container = parse_rst(
        ".. class:: first\n\n.. cssclass:: second\n\n.. container:: existing\n\n   Body.\n",
    );
    let container_classes =
        (0..container.nodes_len()).find_map(|id| match &container.node(id).kind {
            NodeKind::Container { classes } => Some(classes.as_str()),
            _ => None,
        });
    assert_eq!(container_classes, Some("existing first second"));

    let skipped = parse_rst(
        ".. class:: pending\n\nPlain paragraph.\n\n.. container:: existing\n\n   Body.\n",
    );
    let container_classes = (0..skipped.nodes_len()).find_map(|id| match &skipped.node(id).kind {
        NodeKind::Container { classes } => Some(classes.as_str()),
        _ => None,
    });
    assert_eq!(container_classes, Some("existing"));
}

#[test]
fn paragraphs_stop_before_block_markers_without_blank_lines() {
    let cases: [ExpectedBlockKind; 4] = [
        ("- item", |kind| matches!(kind, NodeKind::BulletList { .. })),
        ("1. item", |kind| {
            matches!(kind, NodeKind::EnumeratedList { .. })
        }),
        (":Name: value", |kind| matches!(kind, NodeKind::FieldList)),
        (".. _target: destination", |kind| {
            matches!(kind, NodeKind::Target { .. })
        }),
    ];

    for (following_block, expected_kind) in cases {
        let source = format!("Introductory paragraph.\n{following_block}");
        let tree = parse_rst(&source);
        assert!((0..tree.nodes_len()).any(|id| matches!(&tree.node(id).kind, NodeKind::Paragraph)));
        assert!((0..tree.nodes_len()).any(|id| expected_kind(&tree.node(id).kind)));
    }
}

#[test]
fn empty_field_names_remain_paragraph_text() {
    let tree = parse_rst(":: value");
    let field_lists = (0..tree.nodes_len())
        .filter(|&id| matches!(&tree.node(id).kind, NodeKind::FieldList))
        .count();
    assert_eq!(field_lists, 0);
    assert!(pseudo_xml(&tree).contains(":: value"));
}

#[test]
fn field_lists_continue_across_blank_lines_and_stop_before_paragraphs() {
    let tree = parse_rst(":First: one\n\n:Second: two\n\nAfter.");
    let fields = (0..tree.nodes_len())
        .filter(|&id| matches!(&tree.node(id).kind, NodeKind::Field))
        .count();
    let output = pseudo_xml(&tree);
    assert_eq!(fields, 2, "{output}");
    assert!(output.contains("After."), "{output}");
}

#[test]
fn bullet_continuation_line() {
    let src = "- one\n  continued\n- two";
    insta::assert_snapshot!("bullet_continuation", pseudo_xml(&parse_rst(src)));
}

#[test]
fn lists_keep_blank_separated_items_and_split_changed_markers() {
    let bullets = parse_rst("- first\n\n- second\n* third");
    let bullet_markers: Vec<_> = (0..bullets.nodes_len())
        .filter_map(|id| match &bullets.node(id).kind {
            NodeKind::BulletList { bullet } => Some(*bullet),
            _ => None,
        })
        .collect();
    assert_eq!(bullet_markers, ['-', '*']);

    let enumerated = parse_rst("1. first\n\n2. second\nA. third");
    let enum_types: Vec<_> = (0..enumerated.nodes_len())
        .filter_map(|id| match &enumerated.node(id).kind {
            NodeKind::EnumeratedList { enumtype, .. } => Some(*enumtype),
            _ => None,
        })
        .collect();
    assert_eq!(enum_types, ["arabic", "upperalpha"]);
}

#[test]
fn reference_resolves_to_target() {
    let src = "See ref_.\n\n.. _ref: http://example.com";
    insta::assert_snapshot!("reference_resolved", pseudo_xml(&parse_rst(src)));
}

#[test]
fn named_internal_target_resolves_to_its_fragment() {
    let source =
        "See `glob-style patterns`_.\n\n.. _glob-style patterns:\n\nThese patterns match paths.";
    let tree = parse_rst(source);
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { name, refuri, .. }
            if name == "glob-style patterns" && refuri == "#glob-style-patterns"
    )));
    assert!(!pseudo_xml(&tree).contains("Unknown target name"));
}

#[test]
fn punctuated_phrase_targets_resolve() {
    let source = "See `sphinxdoc/sphinx`_ and `Weblate's documentation`_.\n\n.. _sphinxdoc/sphinx: https://example.test/sphinx\n.. _Weblate's documentation: https://example.test/weblate";
    let tree = parse_rst(source);
    let references: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { name, refuri, .. } => Some((name.clone(), refuri.clone())),
            _ => None,
        })
        .collect();
    assert!(references.contains(&(
        "sphinxdoc/sphinx".to_string(),
        "https://example.test/sphinx".to_string(),
    )));
    assert!(references.contains(&(
        "Weblate's documentation".to_string(),
        "https://example.test/weblate".to_string(),
    )));
    assert!(!pseudo_xml(&tree).contains("Unknown target name"));
}

#[test]
fn escaped_angle_brackets_in_named_targets_preserve_the_external_uri() {
    let tree = parse_rst(
        "See `\\<search\\>`_.\n\n\
         .. _`\\<search\\>`: https://developer.mozilla.org/en-US/docs/Web/HTML/Element/search",
    );
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference { name, refuri, .. }
                if name == "<search>"
                    && refuri == "https://developer.mozilla.org/en-US/docs/Web/HTML/Element/search"
        )),
        "{}",
        pseudo_xml(&tree)
    );
}

#[test]
fn named_target_uri_continuations_join_without_whitespace() {
    let tree = parse_rst(
        "See favicon_.\n\n.. _favicon: https://developer.mozilla.org/en-US/\n    docs/Web/HTML/Attributes/rel#icon",
    );

    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { name, refuri, .. }
            if name == "favicon"
                && refuri == "https://developer.mozilla.org/en-US/docs/Web/HTML/Attributes/rel#icon"
    )), "{}", pseudo_xml(&tree));
}

#[test]
fn nested_field_list_content_parses_at_its_actual_indent() {
    let source = r#".. confval:: html_search_options

   :Japanese:
      ``type`` -- splitter type
         ``JanomeSplitter``:
            `Janome <https://pypi.org/project/Janome/>`_ is required.
"#;
    let tree = parse_rst_for_sphinx(
        source,
        "usage/configuration",
        TitlePromotion::Preserve,
        true,
    );

    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference { refuri, .. }
                if refuri == "https://pypi.org/project/Janome/"
        )),
        "{}",
        pseudo_xml(&tree)
    );
}

#[test]
fn phrase_reference_name_is_normalized_across_source_lines() {
    let tree = parse_rst(
        "`phrase reference\nacross lines`_.\n\n\
         .. _phrase reference across lines: https://example.test/phrase",
    );

    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference { name, refuri, .. }
                if name == "phrase reference across lines"
                    && refuri == "https://example.test/phrase"
        )),
        "{}",
        pseudo_xml(&tree)
    );
}

#[test]
fn line_wrapped_phrase_reference_matches_normalized_target_name() {
    let source =
        "See `AmSMath LaTeX\npackage`_.\n\n.. _AmSMath LaTeX package: https://example.test/amsmath";
    let tree = parse_rst(source);
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference { name, refuri, .. }
                if name == "AmSMath LaTeX package" && refuri == "https://example.test/amsmath"
        )),
        "{}",
        pseudo_xml(&tree)
    );
    assert!(!pseudo_xml(&tree).contains("Unknown target name"));
}

#[test]
fn explicit_title_phrase_references_resolve_indirect_named_targets() {
    let tree = parse_rst(
        "See `info field <info-field-lists_>`__ and `Docutils <docutils-target_>`_.\n\n\
         .. _info-field-lists:\n\n\
         Info field lists\n----------------\n\n\
         .. _docutils-target: https://example.test/docutils",
    );

    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference {
                name,
                refuri,
                anonymous: false,
                ..
            } if name == "info-field-lists" && refuri == "#info-field-lists"
        )),
        "{}",
        pseudo_xml(&tree)
    );
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference {
                name,
                refuri,
                anonymous: false,
                ..
            } if name == "docutils-target" && refuri == "https://example.test/docutils"
        )),
        "{}",
        pseudo_xml(&tree)
    );
}

#[test]
fn list_table_cell_target_resolves_sibling_phrase_reference() {
    let source = ".. list-table::\n\n   * - `sphinxcontrib-websupport`_\n       .. _sphinxcontrib-websupport: https://example.test/websupport\n";
    let tree = parse_rst(source);
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { name, refuri, .. }
            if name == "sphinxcontrib-websupport"
                && refuri == "https://example.test/websupport"
    )));
    assert!(!pseudo_xml(&tree).contains("Unknown target name"));
}

#[test]
fn grid_tables_parse_headers_bodies_and_colspans() {
    let tree = parse_rst(
        "+----------+----------+\n| Header 1 | Header 2 |\n+==========+==========+\n| Body 1   | Body 2   |\n+----------+----------+\n",
    );
    let entry_spans = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Entry {
                morecols, morerows, ..
            } => Some((*morecols, *morerows)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(entry_spans, vec![(0, 0); 4]);
    assert!((0..tree.nodes_len()).any(|id| tree.node(id).kind == NodeKind::Thead));
    assert!((0..tree.nodes_len()).any(|id| tree.node(id).kind == NodeKind::Tbody));
    let output = pseudo_xml(&tree);
    assert!(output.contains("Header 1"), "{output}");
    assert!(output.contains("Body 2"), "{output}");

    let spanning = parse_rst(
        "+----------+----------+\n| Header 1 | Header 2 |\n+==========+==========+\n| Merged across both  |\n+----------+----------+\n",
    );
    let spans = (0..spanning.nodes_len())
        .filter_map(|id| match &spanning.node(id).kind {
            NodeKind::Entry { morecols, .. } => Some(*morecols),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(spans.iter().filter(|&&morecols| morecols == 1).count(), 1);
    assert!(pseudo_xml(&spanning).contains("Merged across both"));

    let unpadded = parse_rst("+---+---+\n|A  |B  |\n+---+---+\n");
    let unpadded_entries = (0..unpadded.nodes_len())
        .filter_map(|id| match &unpadded.node(id).kind {
            NodeKind::Entry { morecols, .. } => Some(*morecols),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(unpadded_entries, vec![0, 0]);

    let blank_cell_lines =
        parse_rst("+----------+\n|          |\n| Text     |\n|          |\n+----------+\n");
    assert!(pseudo_xml(&blank_cell_lines).contains("Text"));

    let rows_without_header = parse_rst("+---+---+\n| A | B |\n+---+---+\n| C | D |\n+---+---+\n");
    assert!(pseudo_xml(&rows_without_header).contains("D"));

    let table_followed_by_blank = parse_rst("+---+\n| A |\n+---+\n\nAfter the table.\n");
    assert!(pseudo_xml(&table_followed_by_blank).contains("After the table."));
}

#[test]
fn grid_and_simple_table_parsers_reject_incomplete_tables() {
    for source in [
        "+---+\n",
        "+---\n| x |\n+---+\n",
        "+---+\n| x |\n+--x\n",
        "+---+\n| x |\n+--x+\n",
        "+---+\n| x |\nnot a grid row\n",
        "|---+\n| x |\n+---+\n",
        "+---+\n| x |\n|---+\n",
        "+x-+\n| x |\n+--+\n",
        "=x==\n",
        "=====  =====\nTable data without a closing separator\n",
    ] {
        let tree = parse_rst(source);
        assert!(
            !(0..tree.nodes_len()).any(|id| tree.node(id).kind == NodeKind::Table),
            "{source}"
        );
    }

    let pipe_left_separator = parse_rst("+---+---+\n| a | b |\n|---+---+\n+---+---+\n");
    let pipe_left_xml = pseudo_xml(&pipe_left_separator);
    assert!(pipe_left_xml.contains("a"), "{pipe_left_xml}");
    assert!(pipe_left_xml.contains("b"), "{pipe_left_xml}");

    let simple =
        parse_rst("=====  =====\nHead   Value\n=====  =====\nItem   A\n       B\n=====  =====\n");
    let entries = (0..simple.nodes_len())
        .filter(|&id| matches!(&simple.node(id).kind, NodeKind::Entry { .. }))
        .count();
    assert_eq!(entries, 6);
    let simple_xml = pseudo_xml(&simple);
    assert!(simple_xml.contains("Head"), "{simple_xml}");
    assert!(simple_xml.contains("Value"), "{simple_xml}");

    let invalid_separator = parse_rst("=====  =====\nHead   Value\n===x  ====\n=====  =====\n");
    assert!(pseudo_xml(&invalid_separator).contains("===x"));

    let no_header = parse_rst("=====  =====\nonly   row\n=====  =====\n");
    let entries = (0..no_header.nodes_len())
        .filter(|&id| matches!(&no_header.node(id).kind, NodeKind::Entry { .. }))
        .count();
    assert_eq!(entries, 2);
}

#[test]
fn definition_lists_support_classifiers_synonyms_and_missing_definitions() {
    let tree = parse_rst(
        "Term : classifier\nAlias\n    First definition.\n\nAnother term\n    Second definition.\n\nUnpaired term",
    );
    let counts = (0..tree.nodes_len()).fold((0, 0, 0, 0), |mut counts, id| {
        match &tree.node(id).kind {
            NodeKind::DefinitionList => counts.0 += 1,
            NodeKind::DefinitionListItem => counts.1 += 1,
            NodeKind::Term => counts.2 += 1,
            NodeKind::Classifier => counts.3 += 1,
            _ => {}
        }
        counts
    });
    assert_eq!(counts, (1, 2, 3, 1));
    let output = pseudo_xml(&tree);
    assert!(output.contains("First definition."), "{output}");
    assert!(output.contains("Second definition."), "{output}");
    assert!(output.contains("Unpaired term"), "{output}");
}

#[test]
fn definition_lists_stop_before_other_block_constructs() {
    let cases: [ExpectedBlockKind; 4] = [
        ("- item", |kind| matches!(kind, NodeKind::BulletList { .. })),
        ("1. item", |kind| {
            matches!(kind, NodeKind::EnumeratedList { .. })
        }),
        (":field: value", |kind| matches!(kind, NodeKind::FieldList)),
        (".. _target: destination", |kind| {
            matches!(kind, NodeKind::Target { .. })
        }),
    ];

    for (following_block, expected_kind) in cases {
        let source = format!("Term\n    Definition.\n\n{following_block}");
        let tree = parse_rst(&source);
        assert!(
            (0..tree.nodes_len()).any(|id| matches!(&tree.node(id).kind, NodeKind::DefinitionList))
        );
        assert!((0..tree.nodes_len()).any(|id| expected_kind(&tree.node(id).kind)));
    }
}

#[test]
fn angle_only_embedded_uri_reference_resolves() {
    let tree = parse_rst("Read `<https://example.test/page>`_.");
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { name, refuri, .. }
            if name == "https://example.test/page" && refuri == name
    )));
    assert!(!pseudo_xml(&tree).contains("Unknown target name"));
}

#[test]
fn angle_bracket_email_addresses_become_mailto_references() {
    let tree = parse_rst("Contact Georg <georg@python.org>.");
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { name, refuri, .. }
            if name == "georg@python.org" && refuri == "mailto:georg@python.org"
    )));
}

#[test]
fn moduleauthor_renders_as_emphasized_metadata_without_an_object_anchor() {
    let tree = parse_rst_for_sphinx(
        ".. moduleauthor:: Georg Brandl\n",
        "index",
        TitlePromotion::Preserve,
        true,
    );
    let html = html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains("<p><em>Module author: Georg Brandl</em></p>"));
    assert!(!html.contains("id=\"georg-brandl\""));
}

#[test]
fn bare_http_urls_become_external_references() {
    let tree = parse_rst(
        "Docs: https://docs.python.org/ and https://example.test/page. \
         <https://manpages.debian.org/man(1)>.\n",
    );
    let uris = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Reference { refuri, .. } if refuri.starts_with("https://") => {
                Some(refuri.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        uris,
        vec![
            "https://docs.python.org/",
            "https://example.test/page",
            "https://manpages.debian.org/man(1)"
        ]
    );
}

#[test]
fn multiline_embedded_uri_reference_resolves() {
    let source =
        "See `reStructuredText User Documentation\n<https://docutils.sourceforge.io/rst.html>`_.";
    let tree = parse_rst(source);
    assert!(
        (0..tree.nodes_len()).any(|id| matches!(
            &tree.node(id).kind,
            NodeKind::Reference { name, refuri, .. }
                if name == "reStructuredText User Documentation"
                    && refuri == "https://docutils.sourceforge.io/rst.html"
        )),
        "{}",
        pseudo_xml(&tree)
    );
}

#[test]
fn implicit_section_reference_resolves_to_section_id() {
    let source = "See Images_.\n\nImages\n------\n\nImage details.";
    let tree = docutilsrs::parse_rst_with_options(source, "refs", TitlePromotion::Preserve);
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Reference { name, refuri, .. }
            if name == "Images" && refuri == "#images"
    )));
}

#[test]
fn c_cpp_unions_and_rst_directive_options_are_known_directives() {
    let source = ".. rst:directive:: .. py:function:: example\n\n   .. rst:directive:option:: no-index\n\n      Suppress indexing.\n\n.. c:union:: CUnion\n\n   C union.\n\n.. cpp:union:: CppUnion\n\n   C++ union.\n";
    let output = pseudo_xml(&parse_rst(source));
    assert!(!output.contains("Unknown directive type"), "{output}");
    assert!(output.contains("rst directive:option"), "{output}");
    assert!(
        output.contains("directive-option-py-function-no-index"),
        "{output}"
    );
}

#[test]
fn cpp_directive_signature_continuations_require_indented_content() {
    let joined = pseudo_xml(&parse_rst(".. cpp:function:: void foo(\\\n   int value)\n"));
    assert!(joined.contains("void foo( int value)"), "{joined}");

    let same_indent = pseudo_xml(&parse_rst(".. cpp:function:: void bar(\\\nnext line\n"));
    assert!(same_indent.contains("next line"), "{same_indent}");

    let blank = pseudo_xml(&parse_rst(".. cpp:function:: void baz(\\\n   \n"));
    assert!(!blank.contains("Unknown directive type"), "{blank}");

    let end_of_input = pseudo_xml(&parse_rst(".. cpp:function:: void qux(\\"));
    assert!(
        !end_of_input.contains("Unknown directive type"),
        "{end_of_input}"
    );
}

#[test]
fn confval_object_description_uses_standard_anchor_prefix() {
    let tree = parse_rst(
        ".. confval:: project\n\n   Project name.\n\n.. confval:: copyright\n             project_copyright\n   Type: str\n",
    );
    let ids: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription { classes, ids, .. } if classes == "std confval" => {
                Some(ids.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(ids.contains(&"confval-project"));
    assert!(ids.contains(&"confval-copyright"));
    assert!(ids.contains(&"confval-project_copyright"));
}

#[test]
fn malformed_rst_domain_directive_spelling_is_comment_content() {
    let source = ".. rst::directive:option:: module\n\n   :type: text\n";
    let output = pseudo_xml(&parse_rst(source));
    assert!(!output.contains("Unknown directive type"), "{output}");

    let unknown = pseudo_xml(&parse_rst(".. not-a-real-directive:: value\n"));
    assert!(unknown.contains("Unknown directive type"), "{unknown}");
}

#[test]
fn docutils_reference_roles_split_titles_and_respect_link_option() {
    let source = ":dudir:`contents <table-of-contents>` and :duref:`ref <directives>`";
    let linked =
        parse_rst_with_options_and_docutils_links(source, "refs", TitlePromotion::Preserve, true);
    let references: Vec<_> = (0..linked.nodes_len())
        .filter_map(|id| match &linked.node(id).kind {
            NodeKind::Reference {
                name,
                refuri,
                classes,
                ..
            } => Some((name.clone(), refuri.clone(), classes.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        references,
        vec![
            (
                "contents <table-of-contents>".to_string(),
                "https://docutils.sourceforge.io/docs/ref/rst/directives.html#table-of-contents"
                    .to_string(),
                "extlink-dudir reference external".to_string(),
            ),
            (
                "ref <directives>".to_string(),
                "https://docutils.sourceforge.io/docs/ref/rst/restructuredtext.html#directives"
                    .to_string(),
                "extlink-duref reference external".to_string(),
            ),
        ]
    );

    let unlinked =
        parse_rst_with_options_and_docutils_links(source, "refs", TitlePromotion::Preserve, false);
    let unlinked_labels: Vec<_> = (0..unlinked.nodes_len())
        .filter_map(|id| match &unlinked.node(id).kind {
            NodeKind::Reference { name, refuri, .. } => Some((name.clone(), refuri.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        unlinked_labels,
        vec![
            (
                "contents".to_string(),
                "https://docutils.sourceforge.io/docs/ref/rst/directives.html#table-of-contents"
                    .to_string(),
            ),
            (
                "ref".to_string(),
                "https://docutils.sourceforge.io/docs/ref/rst/restructuredtext.html#directives"
                    .to_string(),
            ),
        ]
    );

    let same_title_and_target = parse_rst_with_options_and_docutils_links(
        ":duref:`directives <directives>`",
        "refs",
        TitlePromotion::Preserve,
        true,
    );
    assert!((0..same_title_and_target.nodes_len()).any(|id| matches!(
        &same_title_and_target.node(id).kind,
        NodeKind::Reference { name, .. } if name == "directives <directives>"
    )));
}

#[test]
fn commented_directive_is_not_dispatched() {
    let src = ".. .. admonition:: Hidden\n\n   ..    commented content\n";
    let output = pseudo_xml(&parse_rst(src));

    assert!(
        !output.contains("Unknown directive type"),
        "commented-out directives must not be dispatched:\n{output}"
    );
}

#[test]
fn explicit_sphinx_xref_preserves_explicit_title_state() {
    let tree = parse_rst("See :ref:`A label <target>`.\n");
    let pending = (0..tree.nodes_len()).find_map(|id| match &tree.node(id).kind {
        docutilsrs::NodeKind::PendingXref {
            reftarget,
            refexplicit,
            ..
        } => Some((reftarget.clone(), *refexplicit)),
        _ => None,
    });

    assert_eq!(pending, Some(("target".to_string(), true)));
}

#[test]
fn sphinx_unregistered_cite_role_is_problematic() {
    let tree = parse_rst_for_sphinx(
        "An example :cite:`docutils`.\n",
        "guide",
        TitlePromotion::Preserve,
        false,
    );
    let problematic = (0..tree.nodes_len())
        .find(|&id| matches!(tree.node(id).kind, NodeKind::Problematic { .. }))
        .expect("unregistered :cite: should be marked problematic");
    assert!(matches!(
        &tree.node(problematic).kind,
        NodeKind::Problematic { ids, refid }
            if ids == "id2" && refid == "id1"
    ));
    let text = tree.node(problematic).children[0];
    assert!(matches!(
        &tree.node(text).kind,
        NodeKind::Text(markup) if markup == ":cite:`docutils`"
    ));
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::SystemMessage { ids, backrefs, .. }
            if ids == "id1" && backrefs == "id2"
    )));
}

// ── document title promotion (with leading preamble nodes) ─────────────────

fn document_title(src: &str) -> String {
    use docutilsrs::NodeKind;
    let tree = parse_rst(src);
    match &tree.node(tree.root()).kind {
        NodeKind::Document { title, .. } => title.clone(),
        _ => String::new(),
    }
}

#[test]
fn title_promoted_for_underline_only_section() {
    assert_eq!(
        document_title("Getting started\n===============\n\nBody.\n"),
        "Getting started"
    );
}

#[test]
fn title_promoted_for_overline_and_underline_section() {
    assert_eq!(
        document_title("============\nUsing Sphinx\n============\n\nBody.\n"),
        "Using Sphinx"
    );
}

#[test]
fn title_promoted_past_leading_hyperlink_target() {
    // A common Sphinx convention: a `.. _label:` cross-reference target
    // immediately before the title. Mirrors upstream docutils'
    // `DocTitle` transform, which treats hyperlink targets (and comments,
    // substitution definitions) as invisible "preamble" for title
    // promotion purposes.
    let src = ".. _my-label:\n\nreStructuredText Primer\n=======================\n\nBody.\n";
    assert_eq!(document_title(src), "reStructuredText Primer");
}

#[test]
fn title_promoted_past_leading_comment_and_target() {
    let src = ".. highlight:: rst\n\n.. _rst-primer:\n\n=======================\nreStructuredText Primer\n=======================\n\nBody.\n";
    assert_eq!(document_title(src), "reStructuredText Primer");
}

#[test]
fn title_not_promoted_when_multiple_top_level_sections() {
    // Real docutils only promotes when the (post-preamble) section is the
    // *sole* top-level child; two top-level sections must not promote.
    let src = "One\n===\n\nBody.\n\nTwo\n===\n\nBody.\n";
    assert_eq!(document_title(src), "");
}

#[test]
fn overlined_title_and_underline_only_subsection_share_punctuation_but_differ_in_style() {
    // A very common Sphinx convention: the document title uses an
    // overline+underline `=` adornment, while its immediate child
    // sections use an *underline-only* `=` adornment. Real docutils keys
    // section nesting level on the (character, overline-present) *style*,
    // not the character alone — so these are different levels (title
    // level 0, subsection level 1) even though both use `=`. Getting this
    // wrong flattens every subsection into a document-level sibling of
    // the title, which also breaks title promotion outright (multiple
    // top-level sections).
    let src = "\
=============
Configuration
=============

Intro paragraph.

Builder Options
================

Builder body.

Project Information
====================

Project body.
";
    insta::assert_snapshot!(
        "overlined_title_with_underline_only_subsections",
        pseudo_xml(&parse_rst(src))
    );
    assert_eq!(document_title(src), "Configuration");
}

#[test]
fn enumerated_list_arabic_period() {
    let src = "1. one\n2. two\n3. three";
    insta::assert_snapshot!("enum_arabic_period", pseudo_xml(&parse_rst(src)));
}

#[test]
fn enumerated_list_auto_hash() {
    let src = "#. auto\n#. items";
    insta::assert_snapshot!("enum_auto_hash", pseudo_xml(&parse_rst(src)));
}

#[test]
fn enumerated_list_loweralpha_start() {
    let src = "c. just c";
    insta::assert_snapshot!("enum_loweralpha_start", pseudo_xml(&parse_rst(src)));
}

#[test]
fn enumerated_list_lowerroman_ambiguous() {
    let src = "i. roman\nii. two";
    insta::assert_snapshot!("enum_lowerroman_ambiguous", pseudo_xml(&parse_rst(src)));
}

#[test]
fn rst_directive_bare_name_renders_as_object_description() {
    let src = ".. rst:directive:: toctree\n\n   Insert a toc tree.\n";
    insta::assert_snapshot!("rst_directive_bare_name", pseudo_xml(&parse_rst(src)));
}

#[test]
fn rst_directive_full_signature_renders_dotted_form() {
    let src = ".. rst:directive:: .. attention::\n\n   An attention admonition.\n";
    insta::assert_snapshot!("rst_directive_full_signature", pseudo_xml(&parse_rst(src)));
}

#[test]
fn rst_directive_alternative_signatures_are_not_nested_directives() {
    let tree = parse_rst(
        ".. rst:directive:: .. py:function:: name(parameters)\n                   .. py:function:: name[type parameters](parameters)\n\n   Describes a function.\n",
    );
    let descriptions: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription { classes, ids, .. } => {
                Some((classes.as_str(), ids.as_str()))
            }
            _ => None,
        })
        .collect();

    assert_eq!(descriptions, [("rst directive", "directive-py-function")]);
}

#[test]
fn rst_domain_alternative_signatures_emit_peer_objects() {
    let tree = parse_rst(
        ".. rst:directive:: .. cpp:class:: class specifier\n                   .. cpp:struct:: class specifier\n\n   Describes both.\n\n.. rst:role:: cpp:any\n              cpp:class\n\n.. rst:directive:: autofunction\n                   automethod\n",
    );
    let descriptions: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes == "rst directive" || classes == "rst role" => {
                Some((classes.as_str(), ids.as_str(), sig_text.as_str()))
            }
            _ => None,
        })
        .collect();

    assert_eq!(
        descriptions,
        [
            (
                "rst directive",
                "directive-cpp-class",
                ".. cpp:class:: class specifier"
            ),
            (
                "rst directive",
                "directive-cpp-struct",
                ".. cpp:struct:: class specifier"
            ),
            ("rst role", "role-cpp-any", ":cpp:any:"),
            ("rst role", "role-cpp-class", ":cpp:class:"),
            (
                "rst directive",
                "directive-autofunction",
                ".. autofunction::"
            ),
            ("rst directive", "directive-automethod", ".. automethod::"),
        ]
    );
}

#[test]
fn autodoc_autoattribute_preserves_qualified_anchor() {
    let tree = parse_rst(".. autoattribute:: sphinx.builders.html.StandaloneHTMLBuilder.name\n");
    let object = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes == "autodoc autoattribute" => Some((ids.as_str(), sig_text.as_str())),
            _ => None,
        })
        .expect("autoattribute object description should be present");

    assert_eq!(object.0, "sphinx.builders.html.StandaloneHTMLBuilder.name");
    assert_eq!(object.1, "name");
}

#[test]
fn duplicate_section_titles_get_implicit_unique_ids() {
    let tree = docutilsrs::parse_rst_with_options(
        "Release\n=======\n\nBugs fixed\n----------\n\nFirst.\n\nBugs fixed\n----------\n\nSecond.\n",
        "changes",
        TitlePromotion::Preserve,
    );
    let ids: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Section { ids, .. } => Some(ids.as_str()),
            _ => None,
        })
        .collect();

    assert_eq!(ids, ["release", "bugs-fixed", "id1"]);
}

#[test]
fn sphinx_duplicate_section_ids_reserve_anonymous_target_ids() {
    let source = "Release\n=======\n\nBugs fixed\n----------\n\nFirst.\n\n`search results`__.\n\n__ https://example.com/\n\nBugs fixed\n----------\n\nSecond.\n";
    let standalone =
        docutilsrs::parse_rst_with_options(source, "changes", TitlePromotion::Preserve);
    let sphinx =
        docutilsrs::parse_rst_for_sphinx(source, "changes", TitlePromotion::Preserve, true);
    let section_ids = |tree: &docutilsrs::Doctree| {
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Section { ids, .. } => Some(ids.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    assert_eq!(section_ids(&standalone), ["release", "bugs-fixed", "id1"]);
    assert_eq!(section_ids(&sphinx), ["release", "bugs-fixed", "id2"]);
    let anonymous_target_ids = |tree: &docutilsrs::Doctree| {
        (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                NodeKind::Target {
                    ids,
                    anonymous: true,
                    ..
                } => Some(ids.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(anonymous_target_ids(&standalone), ["target-1"]);
    assert_eq!(anonymous_target_ids(&sphinx), ["id1"]);
}

#[test]
fn sphinx_caption_ids_follow_document_order() {
    let source = "\
.. figure:: figure.png

   Figure caption

.. code-block:: text
   :caption: Code caption

   example
";
    let tree = parse_rst_for_sphinx(source, "index", TitlePromotion::Preserve, true);
    let ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Figure { ids, .. } => Some(ids.clone()),
            NodeKind::LiteralBlock { ids: Some(ids), .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(ids, ["id1", "id2"]);
}

#[test]
fn sphinx_duplicate_section_ids_precede_caption_ids() {
    let source = "\
Repeated
========

.. figure:: figure.png

   Figure caption

Repeated
========
";
    let tree = parse_rst_for_sphinx(source, "index", TitlePromotion::Preserve, true);
    let section_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Section { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let figure_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Figure { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(section_ids, ["repeated", "id1"]);
    assert_eq!(figure_ids, ["id2"]);
}

#[test]
fn rst_parser_enforces_file_insertion_raw_and_source_root_options() {
    let tmp = std::env::temp_dir().join(format!("docutilsrs_rst_sec_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let root = tmp.join("docs");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("child.rst"), "Inside child.\n").unwrap();
    std::fs::write(root.join("code.rs"), "fn inside() {}\n").unwrap();
    std::fs::write(tmp.join("secret.txt"), "TOP_SECRET_VALUE\n").unwrap();

    let source = concat!(
        ".. role:: myhtml(raw)\n\n",
        ".. include:: child.rst\n\n",
        ".. literalinclude:: ../secret.txt\n\n",
        ".. raw:: html\n\n   <script>alert(1)</script>\n\n",
        ".. raw:: html\n   :file: ../secret.txt\n\n",
        ".. csv-table::\n   :file: ../secret.txt\n\n",
        "Inline :raw:`<b>x</b>` and :myhtml:`<i>y</i>`.\n",
    );
    let main_path = root.join("main.rst");

    let disabled = docutilsrs::ParserOptions {
        file_insertion_enabled: false,
        raw_enabled: false,
        root_prefix: None,
        source_root: Some(root.clone()),
        ..Default::default()
    };
    let disabled_tree = docutilsrs::parse_rst_with_security_options(
        source,
        main_path.to_str().unwrap(),
        TitlePromotion::Promote,
        true,
        false,
        &disabled,
    );
    let disabled_xml = pseudo_xml(&disabled_tree);
    assert!(!disabled_xml.contains("Inside child."), "{disabled_xml}");
    assert!(!disabled_xml.contains("TOP_SECRET_VALUE"), "{disabled_xml}");
    assert!(!disabled_xml.contains("<raw "), "{disabled_xml}");
    assert!(
        disabled_xml.contains("\"include\" directive disabled."),
        "{disabled_xml}"
    );
    assert!(
        disabled_xml.contains("\"literalinclude\" directive disabled."),
        "{disabled_xml}"
    );
    assert!(
        disabled_xml.contains("\"raw\" directive disabled."),
        "{disabled_xml}"
    );
    assert!(
        disabled_xml.contains("\"csv-table\" directive disabled."),
        "{disabled_xml}"
    );
    assert!(
        disabled_xml.contains("raw (and derived) roles disabled"),
        "{disabled_xml}"
    );

    let confined = docutilsrs::ParserOptions {
        file_insertion_enabled: true,
        raw_enabled: true,
        root_prefix: None,
        source_root: Some(root.clone()),
        ..Default::default()
    };
    let confined_src = ".. include:: child.rst\n\n.. include:: ../secret.txt\n\n.. literalinclude:: ../secret.txt\n\n.. raw:: html\n\n   <p>ok</p>\n";
    let confined_tree = docutilsrs::parse_rst_with_security_options(
        confined_src,
        main_path.to_str().unwrap(),
        TitlePromotion::Promote,
        true,
        false,
        &confined,
    );
    let confined_xml = pseudo_xml(&confined_tree);
    assert!(confined_xml.contains("Inside child."), "{confined_xml}");
    assert!(!confined_xml.contains("TOP_SECRET_VALUE"), "{confined_xml}");
    assert!(
        confined_xml.contains("escapes source root"),
        "{confined_xml}"
    );
    assert!(
        confined_xml.contains("\"include\" directive: path \"../secret.txt\" escapes source root"),
        "{confined_xml}"
    );
    assert!(
        confined_xml.contains("<raw format=\"html\""),
        "{confined_xml}"
    );

    let readme = tmp.join("README.rst");
    std::fs::write(&readme, "Allowed external README.\n").unwrap();
    let allowlisted = docutilsrs::ParserOptions {
        file_insertion_enabled: true,
        raw_enabled: true,
        root_prefix: None,
        source_root: Some(root.clone()),
        include_outside_srcroot_patterns: vec!["../README.*".to_string()],
    };
    let allowlisted_src = ".. include:: ../README.rst\n\n.. literalinclude:: ../secret.txt\n";
    let allowlisted_tree = docutilsrs::parse_rst_with_security_options(
        allowlisted_src,
        main_path.to_str().unwrap(),
        TitlePromotion::Promote,
        true,
        false,
        &allowlisted,
    );
    let allowlisted_xml = pseudo_xml(&allowlisted_tree);
    assert!(
        allowlisted_xml.contains("Allowed external README."),
        "{allowlisted_xml}"
    );
    assert!(
        !allowlisted_xml.contains("TOP_SECRET_VALUE"),
        "{allowlisted_xml}"
    );
    assert!(
        allowlisted_xml.contains("escapes source root"),
        "{allowlisted_xml}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn sphinx_footnote_references_share_generated_ids_with_figures_and_sections() {
    let source = "\
Repeated
========

A citation [ABC]_ and a footnote [#]_.

.. [ABC] Citation text.
.. [#] Footnote text.

.. figure:: figure.png

   Figure caption

Repeated
========
";
    let tree = parse_rst_for_sphinx(source, "index", TitlePromotion::Preserve, true);
    let footnote_reference_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::FootnoteReference { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let citation_reference_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::CitationReference { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let figure_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Figure { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let section_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Section { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(citation_reference_ids, ["id1"]);
    assert_eq!(footnote_reference_ids, ["id2"]);
    assert_eq!(figure_ids, ["id4"]);
    assert_eq!(section_ids, ["repeated", "id3"]);
}

#[test]
fn sphinx_footnote_targets_use_generated_ids_and_backlinks() {
    let source = "A footnote [#]_.\n\n.. [#] Footnote text.\n";
    let tree = parse_rst_for_sphinx(source, "index", TitlePromotion::Preserve, true);
    let (reference_id, target_id) = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::FootnoteReference { ids, refid, .. } => Some((ids.clone(), refid.clone())),
            _ => None,
        })
        .expect("footnote reference should be present");
    let (footnote_id, backrefs) = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::Footnote { ids, backrefs, .. } => Some((ids.clone(), backrefs.clone())),
            _ => None,
        })
        .expect("footnote definition should be present");

    assert_eq!(reference_id, "id1");
    assert_eq!(target_id, "id2");
    assert_eq!(footnote_id, "id2");
    assert_eq!(backrefs, "id1");
    let html = html5(&tree, &Default::default(), &Default::default());
    assert!(html.contains("href=\"#id2\" id=\"id1\" role=\"doc-noteref\""));
    assert!(html.contains("<aside class=\"footnote\" id=\"id2\">"));
    assert!(html.contains("role=\"doc-backlink\" href=\"#id1\">1</a>"));

    let docutils_tree = parse_rst(source);
    let docutils_footnote_id = (0..docutils_tree.nodes_len())
        .find_map(|id| match &docutils_tree.node(id).kind {
            NodeKind::Footnote { ids, .. } => Some(ids.as_str()),
            _ => None,
        })
        .expect("Docutils footnote definition should be present");
    assert_eq!(docutils_footnote_id, "footnote-1");
}

#[test]
fn sphinx_duplicate_external_targets_consume_generated_ids() {
    let source = "\
First [#]_ and second [#]_.

.. _shared: https://example.com/first
.. _shared: https://example.com/second

Third [#]_.

.. [#] First footnote.
.. [#] Second footnote.
.. [#] Third footnote.
";
    let tree = parse_rst_for_sphinx(source, "index", TitlePromotion::Preserve, true);
    let target_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Target { ids, refuri, .. } if !refuri.is_empty() => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let footnote_reference_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::FootnoteReference { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let footnote_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Footnote { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(target_ids, ["shared", "id3"]);
    assert_eq!(footnote_reference_ids, ["id1", "id2", "id4"]);
    assert_eq!(footnote_ids, ["id5", "id6", "id7"]);

    let docutils_tree = parse_rst(
        ".. _shared: https://example.com/first\n\n.. _shared: https://example.com/second\n",
    );
    let docutils_target_ids = (0..docutils_tree.nodes_len())
        .filter_map(|id| match &docutils_tree.node(id).kind {
            NodeKind::Target { ids, refuri, .. } if !refuri.is_empty() => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(docutils_target_ids, ["shared", "id1"]);
}

#[test]
fn sphinx_anonymous_target_figure_and_section_share_generated_ids() {
    let source = "\
Repeated
========

`external link`__.

__ https://example.com/

.. figure:: figure.png

   Figure caption

Repeated
========
";
    let tree = parse_rst_for_sphinx(source, "index", TitlePromotion::Preserve, true);
    let target_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Target {
                ids,
                anonymous: true,
                ..
            } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let figure_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Figure { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let section_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Section { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(target_ids, ["id1"]);
    assert_eq!(figure_ids, ["id3"]);
    assert_eq!(section_ids, ["repeated", "id2"]);
}

#[test]
fn sphinx_named_external_targets_reserve_section_ids() {
    let source = "Reference GitHub_.\n\n.. _GitHub: https://github.com/\n\nGitHub\n======\n";
    let tree =
        docutilsrs::parse_rst_for_sphinx(source, "deploying", TitlePromotion::Preserve, true);
    let section_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Section { ids, .. } => Some(ids.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let target_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Target { ids, refuri, .. } if refuri == "https://github.com/" => {
                Some(ids.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(section_ids, ["id1"]);
    assert_eq!(target_ids, ["github"]);
}

#[test]
fn sphinx_target_matching_section_id_gets_a_distinct_anchor() {
    let tree = docutilsrs::parse_rst_for_sphinx(
        ".. _same-section:\n\nSame section\n------------\n",
        "index",
        TitlePromotion::Preserve,
        true,
    );
    let section_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Section { ids, .. } => Some(ids.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let target_id = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::Target {
                ids,
                anonymous: false,
                ..
            } => Some(ids.as_str()),
            _ => None,
        })
        .expect("local target should be present");

    assert_eq!(section_ids, ["same-section"]);
    assert_eq!(target_id, "id1");
}

#[test]
fn sphinx_duplicate_section_preserves_explicit_label_anchor() {
    let source = "\
Root
====

Options
-------

.. _second-options:

Options
-------

See second-options_ and Options_.
";
    let tree = parse_rst_for_sphinx(source, "index", TitlePromotion::Preserve, true);
    let section_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Section { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let target_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Target { ids, names, .. } if !names.is_empty() => {
                Some((names.clone(), ids.clone()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(section_ids, ["root", "options", "second-options"]);
    assert_eq!(target_ids, [("options".to_string(), "id1".to_string())]);
    assert!((0..tree.nodes_len()).any(|id| matches!(
        &tree.node(id).kind,
        NodeKind::Section { ids, names, .. }
            if ids == "second-options" && names == "second-options"
    )));

    let html = html5(&tree, &Default::default(), &Default::default());
    assert!(html.contains("<section id=\"second-options\">"));
    assert!(html.contains("<span id=\"id1\"></span>"));
    assert!(html.contains("href=\"#second-options\""));
    assert!(html.contains("href=\"#id1\""));
    assert!(!html.contains("<section id=\"id1\">"));
    assert!(!html.contains("<span id=\"second-options\"></span>"));
}

#[test]
fn sphinx_configuration_label_remains_section_anchor() {
    let source = format!(
        "{}\n\nSee cpp-config_.\n",
        include_str!("../../sphinx/doc/usage/configuration.rst")
    );
    let tree = parse_rst_for_sphinx(
        &source,
        "usage/configuration",
        TitlePromotion::Preserve,
        true,
    );
    let sections = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Section { ids, names, .. } => Some((id, ids.clone(), names.clone())),
            _ => None,
        })
        .collect::<Vec<_>>();
    let section = sections
        .iter()
        .find(|(_, ids, _)| ids == "cpp-config")
        .map(|(id, _, _)| *id)
        .unwrap_or_else(|| panic!("C++ configuration section not parsed: {sections:?}"));
    let section_id = match &tree.node(section).kind {
        NodeKind::Section { ids, names, .. } => {
            assert_eq!(names, "cpp-config");
            ids.clone()
        }
        _ => unreachable!(),
    };
    let title_alias = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::Target { ids, names, .. }
                if names.replace("\\ ", " ") == "options for the c++ domain" =>
            {
                Some(ids.clone())
            }
            _ => None,
        })
        .expect("section title should retain its generated alias");

    assert_eq!(section_id, "cpp-config");
    assert!(title_alias.starts_with("id"));

    let html = html5(&tree, &Default::default(), &Default::default());
    assert!(html.contains("<section id=\"cpp-config\">"));
    assert!(html.contains(&format!("<span id=\"{title_alias}\"></span>")));
    assert!(html.contains("href=\"#cpp-config\">cpp-config</a>"));
    assert!(!html.contains("<span id=\"cpp-config\"></span>"));
}

#[test]
fn section_ids_use_visible_inline_title_text() {
    let source = "The :code:`\\\\sphinxbox` command\n~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~\n";
    let tree = parse_rst_for_sphinx(source, "latex", TitlePromotion::Preserve, true);
    let section_id = (0..tree.nodes_len()).find_map(|id| match &tree.node(id).kind {
        NodeKind::Section { ids, .. } => Some(ids.clone()),
        _ => None,
    });

    assert_eq!(
        section_id.as_deref(),
        Some("the-sphinxbox-command"),
        "tree:\n{}",
        pseudo_xml(&tree)
    );
}

#[test]
fn sphinx_module_directive_emits_only_its_module_anchor() {
    let tree =
        parse_rst(".. module:: sphinx.builders\n   :synopsis: Built-in builders\n\nBody text.\n");
    let targets: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Target { ids, .. } => Some(ids.as_str()),
            _ => None,
        })
        .collect();
    let html = html5(&tree, &Default::default(), &Default::default());

    assert!(targets.contains(&"module-sphinx.builders"));
    assert!(html.contains("id=\"module-sphinx.builders\""));
    assert!(!html.contains("synopsis"));
    assert!(!html.contains(">module sphinx.builders</dt>"));
    assert!(html.contains("Body text."));
}

#[test]
fn standard_domain_objects_use_declared_names_for_ids_and_signatures() {
    let tree = parse_rst(".. data:: script_files\n\n.. function:: pathto(document)\n");
    let objects: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes.starts_with("std ") => Some((ids.as_str(), sig_text.as_str())),
            _ => None,
        })
        .collect();

    assert_eq!(
        objects,
        [
            ("script_files", "script_files"),
            ("pathto", "pathto(document)")
        ]
    );
}

#[test]
fn environment_variable_ids_preserve_prefix_case_and_underscores() {
    let tree = parse_rst(".. envvar:: SPHINX_APIDOC_OPTIONS\n");
    let envvar_id = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription { classes, ids, .. } if classes == "std envvar" => {
                Some(ids.as_str())
            }
            _ => None,
        })
        .expect("environment variable object description should be present");

    assert_eq!(envvar_id, "envvar-SPHINX_APIDOC_OPTIONS");
}

#[test]
fn standard_domain_signature_aliases_emit_peer_objects() {
    let tree = parse_rst(".. data:: master_doc\n          root_doc\n\n   The root document.\n");
    let objects: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes == "std data" => Some((ids.as_str(), sig_text.as_str())),
            _ => None,
        })
        .collect();

    assert_eq!(
        objects,
        [("master_doc", "master_doc"), ("root_doc", "root_doc")]
    );
}

#[test]
fn rst_directive_option_keeps_qualified_owner_in_anchor() {
    let tree = parse_rst(
        ".. rst:directive:option:: @py:function@single-line-parameter-list\n\n.. rst:directive:: toctree\n\n   .. rst:directive:option:: @toctree@class: class names\n",
    );
    let objects: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes == "rst directive:option" => Some((ids.as_str(), sig_text.as_str())),
            _ => None,
        })
        .collect();

    assert_eq!(
        objects,
        [
            (
                "directive-option-py-function-single-line-parameter-list",
                ":single-line-parameter-list:"
            ),
            ("directive-option-toctree-class", ":class: class names")
        ]
    );
}

#[test]
fn rst_directive_option_signature_aliases_emit_peer_objects() {
    let tree = parse_rst(
        ".. rst:directive:: doctest\n\n   .. rst:directive:option:: trim-doctest-flags\n                              no-trim-doctest-flags\n\n      Controls flag trimming.\n",
    );
    let objects: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes == "rst directive:option" => Some((ids.as_str(), sig_text.as_str())),
            _ => None,
        })
        .collect();

    assert_eq!(
        objects,
        [
            (
                "directive-option-doctest-trim-doctest-flags",
                ":trim-doctest-flags:"
            ),
            (
                "directive-option-doctest-no-trim-doctest-flags",
                ":no-trim-doctest-flags:"
            )
        ]
    );
}

#[test]
fn python_domain_ids_preserve_object_name_case_and_underscores() {
    let tree = parse_rst(
        ".. py:type:: UInt64\n\n.. py:function:: send_message(sender)\n\n.. py:function:: generic[T](value)\n",
    );
    let ids: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription { classes, ids, .. } if classes.starts_with("py ") => {
                Some(ids.as_str())
            }
            _ => None,
        })
        .collect();

    assert_eq!(ids, ["UInt64", "send_message", "generic"]);
}

#[test]
fn python_domain_signature_text_omits_directive_prefix() {
    let tree = parse_rst(".. py:method:: connect(self, name: str)\n");
    let signature = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } if classes == "py py method" => Some(sig_text.as_str()),
            _ => None,
        })
        .expect("Python method object description should be present");

    assert_eq!(signature, "connect(self, name: str)");
}

#[test]
fn python_domain_continuation_signatures_get_qualified_ids() {
    let tree = parse_rst(
        ".. py:module:: package\n\n.. py:class:: package.Widget\n\n   .. py:attribute:: state\n                      state_machine\n",
    );
    let ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription { classes, ids, .. } if classes == "py py attribute" => {
                Some(ids.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(ids, ["state", "package.Widget.state_machine"]);
}

#[test]
fn glossary_directive_preserves_definition_list_structure() {
    let tree = parse_rst(".. glossary::\n\n   builder\n      A class that builds output.\n");
    let has_definition_list =
        (0..tree.nodes_len()).any(|id| matches!(tree.node(id).kind, NodeKind::DefinitionList));
    let has_term = (0..tree.nodes_len()).any(|id| matches!(tree.node(id).kind, NodeKind::Term));

    assert!(has_definition_list);
    assert!(has_term);
}

#[test]
fn glossary_first_real_entries_parse_as_definitions() {
    let tree = parse_rst(
        ".. glossary::\n\n   builder\n      A class (inheriting from :class:`~sphinx.builders.Builder`) that takes\n      parsed documents and performs an action on them.\n\n      See :doc:`/usage/builders/index` for an overview.\n\n   configuration directory\n      The directory containing :file:`conf.py`.\n",
    );
    let terms = (0..tree.nodes_len())
        .filter(|&id| matches!(tree.node(id).kind, NodeKind::Term))
        .count();

    assert_eq!(terms, 2);
}

#[test]
fn autodoc_autoclass_preserves_qualified_target() {
    let tree = parse_rst(".. autoclass:: sphinx.transforms.post_transforms.SphinxPostTransform\n");
    let object = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes == "autodoc autoclass" => Some((ids.as_str(), sig_text.as_str())),
            _ => None,
        })
        .expect("autoclass object description should be present");

    assert_eq!(
        object,
        (
            "sphinx.transforms.post_transforms.SphinxPostTransform",
            "class sphinx.transforms.post_transforms.SphinxPostTransform"
        )
    );
}

#[test]
fn program_options_use_program_scoped_ids_for_each_alias() {
    let tree = parse_rst(".. program:: sphinx-quickstart\n\n.. option:: -q, --quiet\n");
    let option = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                sig_text,
                ..
            } if classes == "std option" => Some((ids.as_str(), sig_text.as_str())),
            _ => None,
        })
        .expect("command option description should be present");
    let target_ids: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Target { ids, .. } => Some(ids.as_str()),
            _ => None,
        })
        .collect();

    assert_eq!(option, ("cmdoption-sphinx-quickstart-q", "-q, --quiet"));
    assert!(target_ids.contains(&"cmdoption-sphinx-quickstart-quiet"));
    assert!(!pseudo_xml(&tree).contains("std program"));
}

#[test]
fn py_no_index_option_omits_object_anchor_and_option_field() {
    let tree = parse_rst(
        ".. py:class:: EventManager\n\n   .. py:method:: connect(self, name)\n      :no-index:\n",
    );
    let method = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription { classes, ids, .. }
                if classes.split_whitespace().any(|class| class == "py")
                    && classes.contains("method") =>
            {
                Some(ids.as_str())
            }
            _ => None,
        })
        .expect("method object description should be present");

    assert_eq!(method, "");
}

#[test]
fn py_no_index_suppresses_all_signature_alias_anchors_and_contents() {
    let source = r#".. py:function:: compile(source)
                 compile(source, filename)
                 compile(source, filename, symbol)
   :no-index:
"#;
    let tree = parse_rst_for_sphinx(
        source,
        "usage/domains/python",
        TitlePromotion::Preserve,
        true,
    );
    let signatures = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes,
                ids,
                no_contents_entry,
                sig_text,
                ..
            } if classes.split_whitespace().any(|class| class == "py")
                && sig_text.contains("compile") =>
            {
                Some((ids.as_str(), *no_contents_entry))
            }
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(signatures, [("", true), ("", true), ("", true)]);
}

#[test]
fn command_option_ids_preserve_short_option_case_and_aliases() {
    let tree = parse_rst(
        ".. program:: sphinx-apidoc\n\n.. option:: -T, --no-toc\n\n.. option:: -t, --templatedir=TEMPLATEDIR\n",
    );
    let option_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription { classes, ids, .. } if classes == "std option" => {
                Some(ids.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let alias_ids = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Target { ids, .. } => Some(ids.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert!(option_ids.contains(&"cmdoption-sphinx-apidoc-T"));
    assert!(option_ids.contains(&"cmdoption-sphinx-apidoc-t"));
    assert!(alias_ids.contains(&"cmdoption-sphinx-apidoc-no-toc"));
    assert!(alias_ids.contains(&"cmdoption-sphinx-apidoc-templatedir"));
}

#[test]
fn cpp_template_angles_are_not_parsed_as_explicit_xref_titles() {
    docutilsrs::roles::register_canonical_role("cpp:class");
    let tree = parse_rst_for_sphinx(
        "See :cpp:class:`template\\<> Outer\\<int>`.\n",
        "index",
        TitlePromotion::Preserve,
        true,
    );
    let xref = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::PendingXref {
                refdomain,
                reftype,
                reftarget,
                ..
            } if refdomain == "cpp" && reftype == "class" => Some(reftarget.as_str()),
            _ => None,
        })
        .expect("C++ class role should produce a pending cross-reference");

    assert_eq!(xref, "template<> Outer<int>");
}

#[test]
fn option_cross_references_keep_the_active_program() {
    let tree = parse_rst(".. program:: sphinx-apidoc\n\nSee :option:`--full`.\n");
    let program = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::PendingXref {
                reftype,
                refprogram,
                ..
            } if reftype == "option" => refprogram.as_deref(),
            _ => None,
        })
        .expect("option cross-reference should retain its program context");

    assert_eq!(program, "sphinx-apidoc");
}

#[test]
fn rst_role_renders_as_object_description() {
    let src = ".. rst:role:: ref\n\n   Cross-reference an arbitrary location.\n";
    insta::assert_snapshot!("rst_role", pseudo_xml(&parse_rst(src)));
}

#[test]
fn rust_and_lean_source_directives_preserve_kind_signature_and_nested_content() {
    use docutilsrs::NodeKind;

    let src = "\
.. rust:function:: crate::api::answer() -> i32

   Returns the answer.

.. lean:theorem:: Demo.answer

   The theorem documentation.
";
    let tree = parse_rst(src);
    let descriptions: Vec<_> = (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::ObjectDescription {
                classes, sig_text, ..
            } => Some((id, classes.clone(), sig_text.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(descriptions.len(), 2);
    assert!(descriptions[0].1.contains("rust"));
    assert!(descriptions[0].1.contains("function"));
    assert_eq!(
        descriptions[0].2,
        "rust:function crate::api::answer() -> i32"
    );
    assert!(descriptions[1].1.contains("lean"));
    assert!(descriptions[1].1.contains("theorem"));
    assert_eq!(descriptions[1].2, "lean:theorem Demo.answer");
    assert!((0..tree.nodes_len()).any(|id| {
        matches!(
            &tree.node(id).kind,
            NodeKind::Paragraph if tree.node(id).parent.is_some_and(|parent| parent == descriptions[0].0)
        )
    }));
}

#[test]
fn vendored_sphinx_glossary_keeps_term_nodes() {
    let source = include_str!("../../sphinx/doc/glossary.rst");
    let tree = docutilsrs::parse_rst_with_options(source, "glossary", TitlePromotion::Preserve);
    let terms = (0..tree.nodes_len())
        .filter(|&id| matches!(tree.node(id).kind, NodeKind::Term))
        .count();

    assert!(terms >= 14, "expected all glossary terms, got {terms}");
}

#[test]
fn rust_and_lean_source_directives_render_as_html_definitions() {
    let source = ".. rust:function:: crate::api::answer<T>\n\n   Returns the answer.\n\n.. lean:theorem:: Demo.answer\n\n   The theorem documentation.\n";
    let html = html5(
        &parse_rst(source),
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        html.contains(r#"<dl class="rust rust function">"#),
        "got:\n{html}"
    );
    assert!(
        html.contains(r#"id="rust-function-crate-api-answer-t""#),
        "got:\n{html}"
    );
    assert!(html.contains("Returns the answer."), "got:\n{html}");
    assert!(
        html.contains(r#"<dl class="lean lean theorem">"#),
        "got:\n{html}"
    );
    assert!(html.contains("The theorem documentation."), "got:\n{html}");
}

#[test]
fn lean4_extended_directives_and_highlighting_render_cleanly() {
    let source = "\
.. lean:currentnamespace:: Demo

.. lean:section:: Arithmetic

   Section body.

.. lean:def:: Demo.add (x : Nat) : Nat

   Adds one.

.. lean:example:: Demo.ex1

   Example body.

.. lean:macro:: Demo.myMacro

   Macro body.

.. lean:syntax:: Demo.mySyntax

   Syntax body.

.. lean:tactic:: Demo.myTactic

   Tactic body.

.. lean:attribute:: Demo.myAttr

   Attribute body.

.. code-block:: lean4

   theorem t : True := by sorry
";
    let opts = docutilsrs::cli::Html5Options {
        highlight_object_signatures: true,
        ..Default::default()
    };
    let html = html5(
        &parse_rst(source),
        &opts,
        &docutilsrs::cli::CommonOptions::default(),
    );
    for expected in [
        r#"id="lean-demo-add""#,
        r#"id="lean-demo-ex1""#,
        r#"id="lean-demo-mymacro""#,
        r#"id="lean-demo-mysyntax""#,
        r#"id="lean-demo-mytactic""#,
        r#"id="lean-demo-myattr""#,
        r#"id="lean-arithmetic""#,
        r#"highlight-lean4"#,
        "sorry",
    ] {
        assert!(html.contains(expected), "missing {expected} in:\n{html}");
    }
    assert!(!html.contains("currentnamespace"));
}

#[test]
fn rst_directive_html5_renders_dl_dt_dd_with_anchor() {
    let src = ".. rst:directive:: toctree\n\n   Insert a toc tree.\n";
    let html = html5(
        &parse_rst(src),
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        html.contains(r#"<dl class="rst directive">"#),
        "got:\n{html}"
    );
    assert!(
        html.contains(r##"<dt id="directive-toctree">.. toctree::<a class="headerlink""##),
        "got:\n{html}"
    );
    assert!(html.contains(r##"href="#directive-toctree" title="Link to this definition">¶</a>"##));
    assert!(html.contains("<dd>"), "got:\n{html}");
    assert!(html.contains("Insert a toc tree."), "got:\n{html}");
}

#[test]
fn domain_prefixed_role_renders_as_inline_with_full_role_name() {
    // `:rst:dir:`toctree`` must be recognized as a single role named
    // `rst:dir`, not fail to parse or truncate at the first colon.
    let src = "See :rst:dir:`toctree` for details.";
    let html = html5(
        &parse_rst(src),
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        html.contains(r#"<span class="xref rst rst-dir">toctree</span>"#),
        "expected full rst:dir role classes in output, got:\n{html}"
    );
    assert!(
        !html.contains(":rst:dir:`toctree`"),
        "role was left unparsed, got:\n{html}"
    );
}

#[test]
fn plain_role_without_domain_prefix_still_works() {
    let src = ":emphasis:`text`";
    insta::assert_snapshot!("plain_role_no_domain", pseudo_xml(&parse_rst(src)));
}

#[test]
fn anonymous_target_does_not_drop_trailing_siblings() {
    // Regression test: `emit_block`'s stack-based rewrite (see H12 in
    // docs/sphinxdocrs-port-plan.md) used `return` inside the anonymous
    // `Block::Target` arm to mean "skip the named-target code below and
    // move on to the next queued block" -- which was correct when
    // `emit_block` recursed per-block, but became "abandon every other
    // block still queued on the shared stack" once the function switched
    // to an explicit `Vec` stack. Any block that followed an anonymous
    // target anywhere in a nested block list (list items, block quotes,
    // sections, admonitions, ...) was silently dropped from the doctree.
    let src = "* Intro.\n\n  __ http://example.com/\n\n  After the anonymous target.\n";
    let xml = pseudo_xml(&parse_rst(src));
    assert!(xml.contains("Intro"), "got:\n{xml}");
    assert!(
        xml.contains("After the anonymous target"),
        "sibling block after an anonymous target was dropped:\n{xml}"
    );
}

#[test]
fn anonymous_target_joins_immediate_indented_uri_continuation() {
    let src = "See `Guide`__.\n\n__ https://example.org/docs/\n   guide.html#section\n\n.. versionadded:: 1.0\n";
    let html = html5(
        &parse_rst(src),
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        html.contains(r#"href="https://example.org/docs/guide.html#section""#),
        "expected joined anonymous URI continuation in:\n{html}"
    );
}

#[test]
fn code_block_consumes_emphasize_lines_without_leaking_into_body() {
    let src = ".. code-block:: python\n   :caption: conf.py\n   :emphasize-lines: 2\n   :lineno-start: 10\n\n   x = 1\n   y = 2\n";
    let html = html5(
        &parse_rst(src),
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(html.contains("conf.py"), "{html}");
    assert!(!html.contains("emphasize-lines"), "{html}");
    assert!(!html.contains("lineno-start"), "{html}");
    assert!(html.contains(">x<") && html.contains(">1<"), "{html}");
}

#[test]
fn describe_and_rst_no_index_suppress_ids_and_no_typesetting_emits_target_only() {
    let src = "\
.. describe:: PAPER

   Paper size variable.

.. rst:directive:: toctree
   :no-index:

   .. rst:directive:option:: caption: title
      :no-index:

.. py:decorator:: removename
   :no-contents-entry:
   :no-index-entry:
   :no-typesetting:
";
    let html = html5(
        &parse_rst_for_sphinx(src, "doc", TitlePromotion::Preserve, true),
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        html.contains("<dl class=\"describe\"><dt>PAPER</dt>"),
        "{html}"
    );
    assert!(!html.contains("id=\"paper\""), "{html}");
    assert!(!html.contains("id=\"directive-toctree\""), "{html}");
    assert!(
        !html.contains("id=\"directive-option-toctree-caption\""),
        "{html}"
    );
    assert!(html.contains(r#"<span id="removename"></span>"#), "{html}");
    assert!(!html.contains(r#"<dt id="removename""#), "{html}");
}

#[test]
fn comment_consumes_less_indented_continuation_lines_and_rst_option_merges_same_name_aliases() {
    let src = "\
.. NOTE: Multi-indent comment.
         Second line.

   * `CoffeeScript <https://example.org/coffee>`__

.. rst:directive:: toctree

   .. rst:directive:option:: numbered
                              numbered: depth

      Number sections.
";
    let html = html5(
        &parse_rst_for_sphinx(src, "doc", TitlePromotion::Preserve, true),
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(!html.contains("CoffeeScript"), "{html}");
    assert!(
        !html.contains("https://example.org/coffee"),
        "commented link leaked into HTML:\n{html}"
    );
    assert_eq!(
        html.matches(r#"id="directive-option-toctree-numbered""#)
            .count(),
        1,
        "expected a single numbered option id in:\n{html}"
    );
    assert!(html.contains(":numbered: depth"), "{html}");
}
