mod common;

use docutilsrs::{cli::Html5Options, html5};

#[test]
fn test_html5_coverage() {
    let rst = common::coverage_rst("html");
    let tree = common::build_coverage_tree(&rst);
    let options = Html5Options::default();
    let common_opts = common::coverage_common_options();
    let html = html5(&tree, &options, &common_opts);
    assert!(!html.is_empty());
}

#[test]
fn image_dimensions_are_preserved_in_html5_output() {
    let tree = docutilsrs::parse_rst(
        ".. image:: diagram.svg\n   :alt: Diagram\n   :width: 320px\n   :height: 180px\n",
    );
    let html = html5(
        &tree,
        &Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(
        html.contains(
            "<img alt=\"Diagram\" src=\"diagram.svg\" style=\"width: 320px; height: 180px;\" />"
        ),
        "{html}"
    );
}

#[test]
fn figure_images_link_to_the_image_resource() {
    let tree =
        docutilsrs::parse_rst(".. figure:: diagram.png\n   :alt: Diagram\n\n   A diagram.\n");
    let html = html5(
        &tree,
        &Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains(
        "<a class=\"reference internal image-reference\" href=\"diagram.png\"><img alt=\"Diagram\" src=\"diagram.png\" />\n</a>"
    ), "{html}");
}

#[test]
fn command_role_uses_sphinx_html_markup() {
    let tree = docutilsrs::parse_rst("Run :command:`sphinx-build`.\n");
    let html = html5(
        &tree,
        &Html5Options {
            sphinx_compat: true,
            ..Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(
        html.contains("<strong class=\"command\">sphinx-build</strong>"),
        "{html}"
    );
}

#[test]
fn local_contents_directive_renders_section_links_and_consumes_options() {
    let source = "Guide\n=====\n\n.. contents:: Section contents\n   :local:\n   :depth: 2\n   :backlinks: none\n\nFirst section\n-------------\n\nNested section\n~~~~~~~~~~~~~~\n\nDeep section\n^^^^^^^^^^^^^\n\nSecond section\n--------------\n";
    let tree = docutilsrs::parse_rst_for_sphinx(
        source,
        "guide",
        docutilsrs::TitlePromotion::Preserve,
        true,
    );
    let html = html5(
        &tree,
        &Html5Options {
            sphinx_compat: true,
            ..Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains("<nav class=\"contents local\""), "{html}");
    let toc = html
        .split("</nav>")
        .next()
        .expect("contents nav should close");
    assert!(toc.contains("Section contents"), "{toc}");
    assert!(toc.contains("href=\"#first-section\""), "{toc}");
    assert!(toc.contains("href=\"#nested-section\""), "{toc}");
    assert!(toc.contains("href=\"#second-section\""), "{toc}");
    assert!(!toc.contains("href=\"#deep-section\""), "{toc}");
    assert!(!html.contains("<dt>depth</dt>"), "{html}");
    assert!(!html.contains("<dt>backlinks</dt>"), "{html}");
}

#[test]
fn html_lists_use_sphinx_block_spacing_by_default() {
    let tree = docutilsrs::parse_rst(
        "Guide\n=====\n\n* first item\n* second item\n\n#. numbered one\n#. numbered two\n",
    );
    let html = html5(
        &tree,
        &Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains(
        "<ul class=\"simple\">\n<li><p>first item</p></li>\n<li><p>second item</p></li>\n</ul>\n"
    ));
    assert!(html.contains(
        "<ol class=\"simple\">\n<li><p>numbered one</p></li>\n<li><p>numbered two</p></li>\n</ol>\n"
    ));
}

#[test]
fn definition_lists_and_code_blocks_use_sphinx_html_spacing() {
    let tree = docutilsrs::parse_rst(
        "Generated exports\n=================\n\n``bibliography.tex``\n   A standalone export.\n\n.. code-block:: python\n\n   value = 1\n",
    );
    let html = html5(
        &tree,
        &Html5Options {
            sphinx_compat: true,
            ..Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains(
        "<dl class=\"simple\">\n<dt><code class=\"docutils literal notranslate\"><span class=\"pre\">bibliography.tex</span></code></dt><dd><p>A standalone export.</p>\n</dd>\n</dl>\n"
    ), "{html}");
    assert!(html.contains(
        "<div class=\"highlight-python notranslate\"><div class=\"highlight\"><pre><span></span><span class=\"n\">value</span> <span class=\"o\">=</span> <span class=\"mi\">1</span>\n</pre></div>\n</div>\n"
    ), "{html}");
}

#[test]
fn rst_code_blocks_preserve_field_markers_as_literal_text() {
    let tree = docutilsrs::parse_rst(
        ".. code-block:: rst\n\n    :param path: A file path\n    :type path: str\n    :returns: The result\n",
    );
    let html = html5(
        &tree,
        &Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains("highlight-rst"), "{html}");
    assert!(html.contains("param path:"), "{html}");
    assert!(html.contains("type path:"), "{html}");
    assert!(html.contains("returns:"), "{html}");
    assert!(!html.contains("<dl class=\"field-list"), "{html}");
}

#[test]
fn object_description_preserves_type_and_default_fields() {
    let tree = docutilsrs::parse_rst(
        ".. confval:: setting\n\n   :type: str\n   :default: example\n\n   Configuration setting.\n",
    );
    let html = html5(
        &tree,
        &Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains("<dl class=\"field-list"), "{html}");
    assert!(html.contains("<dt>type</dt>"), "{html}");
    assert!(html.contains("str"), "{html}");
    assert!(html.contains("<dt>default</dt>"), "{html}");
    assert!(html.contains("example"), "{html}");
}

#[test]
fn object_description_consumes_index_suppression_options() {
    let tree = docutilsrs::parse_rst(
        ".. cpp:type:: Example\n   :no-index-entry:\n   :no-contents-entry:\n\n   An example type.\n",
    );
    let html = html5(
        &tree,
        &Html5Options::default(),
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains("An example type."), "{html}");
    assert!(!html.contains("no-index-entry"), "{html}");
    assert!(!html.contains("no-contents-entry"), "{html}");
}

#[test]
fn inline_literal_at_sign_uses_sphinx_html_escape() {
    let tree = docutilsrs::parse_rst("The ``@graph`` value.\n");
    let html = html5(
        &tree,
        &Html5Options {
            sphinx_compat: true,
            ..Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(html.contains("&#64;graph"), "{html}");
}

#[test]
fn sphinx_html_builder_can_suppress_system_messages() {
    let tree = docutilsrs::parse_rst(".. unknown-directive::\n");
    let html = html5(
        &tree,
        &Html5Options {
            suppress_system_messages: true,
            ..Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    );

    assert!(!html.contains("system-message"), "{html}");
}

#[test]
fn epub_mode_formats_lists_and_code_blocks_with_sphinx_block_spacing() {
    let tree = docutilsrs::parse_rst(
        "Guide\n=====\n\n* first item\n* second item\n\n.. code-block:: python\n\n   value = 1\n",
    );
    let html = html5(
        &tree,
        &Html5Options {
            epub_compat: true,
            ..Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(html.contains("<ul class=\"simple\">\n<li><p>first item</p></li>\n"));
    assert!(html.contains(
        "<div class=\"highlight-python notranslate\"><div class=\"highlight\"><pre><span></span><span class=\"n\">value</span> <span class=\"o\">=</span> <span class=\"mi\">1</span>\n</pre></div>\n</div>\n"
    ));
}

#[test]
fn epub_mode_formats_versionmodified_like_sphinx() {
    let tree = docutilsrs::parse_rst(
        "Reference\n=========\n\n.. versionadded:: 1.0\n\n   A documented feature.\n",
    );
    let html = html5(
        &tree,
        &Html5Options {
            epub_compat: true,
            ..Html5Options::default()
        },
        &docutilsrs::cli::CommonOptions::default(),
    );
    assert!(html.contains(
        "<div class=\"versionadded\">\n<p><span class=\"versionmodified added\">Added in version 1.0: </span>A documented feature.</p>\n</div>"
    ));
    assert!(html.contains("</div>\n"));
}
