//! Tests for the `:math:` role and `.. math::` directive.
//!
//! Math is rendered through `mathrenderrs`, which defaults to the
//! RaTeX backend and emits inline SVG with a `data-renderer="ratex"`
//! attribute. The pseudo-XML writer round-trips the LaTeX source.

use docutilsrs::{html5, parse_rst, pseudo_xml, NodeKind};

#[test]
fn math_role_pseudoxml() {
    let src = "See :math:`E = mc^2` for details.\n";
    let tree = parse_rst(src);
    let out = pseudo_xml(&tree);
    assert!(out.contains("<math>"), "missing <math>: {out}");
    assert!(out.contains("E = mc^2"), "missing latex: {out}");
}

#[test]
fn math_directive_pseudoxml() {
    let src = ".. math::\n\n   a^2 + b^2 = c^2\n";
    let tree = parse_rst(src);
    let out = pseudo_xml(&tree);
    assert!(out.contains("<math_block"), "missing <math_block>: {out}");
    assert!(out.contains("a^2 + b^2 = c^2"), "missing latex: {out}");
}

#[test]
fn math_directive_combines_arguments_and_indented_body() {
    let args_only = pseudo_xml(&parse_rst(".. math:: x = 1\n"));
    assert!(args_only.contains("x = 1"), "{args_only}");

    let tree = parse_rst(".. math:: x =\n\n   1\n");
    let latex = (0..tree.nodes_len())
        .find_map(|id| match &tree.node(id).kind {
            NodeKind::MathBlock { latex } => Some(latex.as_str()),
            _ => None,
        })
        .expect("math block");
    assert_eq!(latex, "x =\n1");
}

#[test]
fn math_role_html5_uses_ratex_default() {
    let src = ":math:`x^2`\n";
    let tree = parse_rst(src);
    let out = html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        out.contains("data-renderer=\"ratex\""),
        "expected RaTeX default backend in: {out}"
    );
    assert!(out.contains("<svg"), "expected inline SVG in: {out}");
}

#[test]
fn math_directive_html5_uses_ratex_default() {
    let src = ".. math::\n\n   \\int_0^1 x\\,dx\n";
    let tree = parse_rst(src);
    let out = html5(
        &tree,
        &docutilsrs::cli::Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        out.contains("data-renderer=\"ratex\""),
        "expected RaTeX default backend in: {out}"
    );
    assert!(
        out.contains("math-block"),
        "expected block math class in: {out}"
    );
}
