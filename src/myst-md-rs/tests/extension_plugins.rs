use docutilsrs::ParserOptions;
use docutilsrs::doctree::{Doctree, NodeKind};
use docutilsrs::parser::Block;
use myst_md_rs::DoctreeOptions;

fn text(tree: &Doctree) -> String {
    (0..tree.nodes_len())
        .filter_map(|id| match &tree.node(id).kind {
            NodeKind::Text(value) => Some(value.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn registered_native_directive_runs_in_myst_with_parser_safety_options() {
    docutilsrs::plugins::register_native_directive(
        "fixture-myst-extension",
        |arguments, content, options, base_dir, include_depth| {
            assert_eq!(arguments, "argument");
            assert_eq!(content.len(), 1);
            assert_eq!(content[0].trim(), "directive body");
            assert!(!options.file_insertion_enabled);
            assert!(!options.raw_enabled);
            assert_eq!(
                options.source_root.as_deref(),
                Some(std::path::Path::new("/safe"))
            );
            assert_eq!(base_dir, std::path::Path::new("/tmp"));
            assert_eq!(include_depth, 0);
            Some(vec![Block::Paragraph {
                text: "executed custom directive".into(),
                line: 0,
            }])
        },
    );
    let options = DoctreeOptions {
        file_insertion_enabled: false,
        raw_enabled: false,
        source_root: Some("/safe".into()),
        ..DoctreeOptions::default()
    };
    let parsed = myst_md_rs::parse_to_doctree(
        "```{fixture-myst-extension} argument\ndirective body\n```\n",
        "/tmp/page.md",
        &options,
    );
    assert!(
        text(&parsed).contains("executed custom directive"),
        "unexpected lowered text: {:?}; XML: {}",
        text(&parsed),
        docutilsrs::to_xml(&parsed)
    );
    assert!(!text(&parsed).contains("Unknown directive"));
}

#[test]
fn registered_myst_roles_inherit_safety_options_and_cannot_emit_raw_nodes() {
    docutilsrs::plugins::register_native_role(
        "fixture-myst-raw-role",
        |_role, _content, options: &ParserOptions| {
            assert!(!options.raw_enabled);
            Some(NodeKind::Raw {
                format: "html".into(),
            })
        },
    );
    let options = DoctreeOptions {
        raw_enabled: false,
        ..DoctreeOptions::default()
    };
    let parsed = myst_md_rs::parse_to_doctree(
        "{fixture-myst-raw-role}`blocked`\n",
        "/tmp/page.md",
        &options,
    );
    assert!(text(&parsed).contains("raw (and derived) roles disabled"));
    assert!(
        !(0..parsed.nodes_len()).any(|id| matches!(&parsed.node(id).kind, NodeKind::Raw { .. }))
    );
}
