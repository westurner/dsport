//! Focused ports of selected cases in
//! `docutils/test/test_writers/test_html5_polyglot.py`.

use docutilsrs::{
    cli::{CommonOptions, Html5Options},
    html5, parse_rst,
};
use rstest::rstest;

#[rstest]
#[case::paragraph("Simple String\n", "<p>Simple String</p>\n")]
#[case::emphasis(
    "Simple String with *markup*\n",
    "<p>Simple String with <em>markup</em></p>\n"
)]
#[case::inline_literal(
    "Simple String with an even simpler ``inline literal``\n",
    "<p>Simple String with an even simpler <span class=\"docutils literal\">inline literal</span></p>\n"
)]
#[case::anonymous_reference(
    "A simple `anonymous reference`__\n\n__ http://www.test.com/test_url\n",
    "<p>A simple <a class=\"reference external\" href=\"http://www.test.com/test_url\">anonymous reference</a></p>\n"
)]
#[case::paragraphs(
    "One paragraph.\n\nTwo paragraphs.\n",
    "<p>One paragraph.</p>\n<p>Two paragraphs.</p>\n"
)]
#[case::named_reference(
    "A simple `named reference`_ with stuff in between the\nreference and the target.\n\n.. _`named reference`: http://www.test.com/test_url\n",
    "<p>A simple <a class=\"reference external\" href=\"http://www.test.com/test_url\">named reference</a> with stuff in between the\nreference and the target.</p>\n"
)]
#[case::named_reference_multiline_target(
    "A simple `named reference`_.\n\n.. _`named reference`:\n   https://www.test.com/test_url\n",
    "<p>A simple <a class=\"reference external\" href=\"https://www.test.com/test_url\">named reference</a>.</p>\n"
)]
#[case::citation(
    ".. [CIT2022] A citation.\n",
    "<div role=\"list\" class=\"citation-list\">\n<div class=\"citation\" id=\"cit2022\" role=\"doc-biblioentry\">\n<span class=\"label\"><span class=\"fn-bracket\">[</span>CIT2022<span class=\"fn-bracket\">]</span></span>\n<p>A citation.</p>\n</div>\n</div>\n"
)]
#[case::adjacent_citations(
    ".. [first] First citation.\n.. [second] Second citation.\n",
    "<div role=\"list\" class=\"citation-list\">\n<div class=\"citation\" id=\"first\" role=\"doc-biblioentry\">\n<span class=\"label\"><span class=\"fn-bracket\">[</span>first<span class=\"fn-bracket\">]</span></span>\n<p>First citation.</p>\n</div>\n<div class=\"citation\" id=\"second\" role=\"doc-biblioentry\">\n<span class=\"label\"><span class=\"fn-bracket\">[</span>second<span class=\"fn-bracket\">]</span></span>\n<p>Second citation.</p>\n</div>\n</div>\n"
)]
#[case::list_from_no_title_promotion_group(
    "* bullet\n* list\n",
    "<ul class=\"simple\">\n<li><p>bullet</p></li>\n<li><p>list</p></li>\n</ul>\n"
)]
fn standard_html5_writer_output(#[case] source: &str, #[case] expected: &str) {
    let tree = parse_rst(source);
    let actual = html5(
        &tree,
        &Html5Options {
            docutils_compat: true,
            ..Html5Options::default()
        },
        &CommonOptions::default(),
    );

    assert_eq!(actual, expected);
}
