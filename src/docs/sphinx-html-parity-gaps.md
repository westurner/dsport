# Sphinx HTML parity: remaining source-page gaps

## Goal and current baseline

Keep the strict all-source-page gate in
[`tests/parity.rs`](../sphinxdocrs/tests/parity.rs): every Python-built HTML page
backed by an RST source must have a Rust counterpart, with 100% overlap for
visible text, links, and heading/anchor IDs, and no unresolved parser
diagnostics. Do not add a page allowlist or lower any threshold.

The latest strict run checked 155 source-backed pages and reported 99.7%
visible-text, 99.1% link, and 99.7% heading/anchor overlap. The remaining
known page gaps below are the per-page overlaps reported during that run.
Regenerate both documentation trees only for the final parity check; its
`#[once]` fixture builds Python and Rust output once per test-binary run.

## Confirmed common mismatch

The existing Python and Rust doc builds show one shared source of visible-text
drift: Python's local TOC uses qualified member labels such as
`Sphinx.setup_extension()` and `WebSupport.build()`, while Rust initially
rendered `setup_extension()` and `build()`. The shared local-TOC path now
preserves the class name for fully qualified sibling method directives; after
that change, `usage/advanced/websupport/index` reaches 100.0% visible-text
overlap. In
[`local_toc_from_doctree`](../sphinxdocrs/src/theme_render.rs), Python members
are qualified only when their immediate parent is a Python class. Autodoc can
emit qualified members as sibling object descriptions, so that parent lookup
returns no class and the existing shortening step drops the owner name. The
current local-TOC unit test covers nested members but not these qualified
sibling members. The strict rerun still reports appapi (93.9%), domainapi
(97.6%), and utils (96.4%); these have additional, distinct signature and
annotated-member gaps described below.

## Gap-to-test plan

| Page and reported overlap | Source behavior represented on the page | Relevant upstream tests in `src/sphinx/tests` | Existing Rust coverage and planned implementation |
| --- | --- | --- | --- |
| `extdev/appapi` — 93.5% originally; 93.9% after the local-TOC fix | `Sphinx` application API, `automethod` and `autoattribute` members, `Config`, `TemplateBridge`, and exception documentation. `Sphinx.connect` has many overload declarations; runtime `inspect.signature` exposes only the implementation signature, so Rust currently omits the overload signatures and their event-specific text. Rust also displays module-qualified names in API signatures. | [`test_application.py`](../sphinx/tests/test_application.py), [`test_extension.py`](../sphinx/tests/test_extensions/test_extension.py), [`test_ext_autodoc_signatures.py`](../sphinx/tests/test_ext_autodoc/test_ext_autodoc_signatures.py), and other files in the [`test_ext_autodoc` suite](../sphinx/tests/test_ext_autodoc/). | Existing Rust checks are `autodoc_member_directives_lower_to_python_domain_objects` and `no_index_python_class_members_keep_canonical_anchors` in [`environment.rs`](../sphinxdocrs/src/environment.rs), plus `reading_appapi_preserves_automethod_targets` in [`domains_py.rs`](../sphinxdocrs/tests/domains_py.rs). Preserve the overload declarations from source analysis and normalize Python signature display without changing canonical IDs or type-reference ranges. |
| `extdev/domainapi` — 97.6% | `Domain`, `ObjType`, `Index`, `IndexEntry`, `ObjectDescription` (including selected private members), and `PythonDomain` registries and methods. The remaining visible-text difference is concentrated in typed class attributes: Rust omits `ClassVar[...]` annotations/defaults and some nested callable/type names. | [`test_domain_py.py`](../sphinx/tests/test_domains/test_domain_py.py), [`test_domain_py_canonical.py`](../sphinx/tests/test_domains/test_domain_py_canonical.py), [`test_domain_py_fields.py`](../sphinx/tests/test_domains/test_domain_py_fields.py), [`test_domain_py_pyfunction.py`](../sphinx/tests/test_domains/test_domain_py_pyfunction.py), [`test_domain_py_pyobject.py`](../sphinx/tests/test_domains/test_domain_py_pyobject.py), [`test_ext_autodoc_autoattribute.py`](../sphinx/tests/test_ext_autodoc/test_ext_autodoc_autoattribute.py), [`test_domain_rst.py`](../sphinx/tests/test_domains/test_domain_rst.py), and [`test_domain_std.py`](../sphinx/tests/test_domains/test_domain_std.py). | Rust domain behavior is covered in [`domains_py.rs`](../sphinxdocrs/tests/domains_py.rs), [`py_domain.rs`](../sphinxdocrs/src/domains/py_domain.rs), and the environment's autodoc member tests. Preserve runtime class annotations and attribute values when expanding `:members:`; render them in the Python domain attribute signature without altering IDs. |
| `extdev/utils` — 96.4% | Autodoc output for Sphinx transforms, docutils directive/role base classes, image conversion, `nested_parse_to_nodes`, and `ExtensionMetadata`. Python marks property signatures explicitly and documents `ExtensionMetadata`'s typed fields; Rust currently omits those property markers and field signatures. | [`test_transforms_post_transforms.py`](../sphinx/tests/test_transforms/test_transforms_post_transforms.py), [`test_transforms_post_transforms_images.py`](../sphinx/tests/test_transforms/test_transforms_post_transforms_images.py), [`test_util_docutils_sphinx_directive.py`](../sphinx/tests/test_util/test_util_docutils_sphinx_directive.py), [`test_util_docutils.py`](../sphinx/tests/test_util/test_util_docutils.py), [`test_util_rst.py`](../sphinx/tests/test_util/test_util_rst.py), [`test_util_typing.py`](../sphinx/tests/test_util/test_util_typing.py), and [`test_ext_autodoc_autoclass.py`](../sphinx/tests/test_ext_autodoc/test_ext_autodoc_autoclass.py). | The strict page gate is the current Rust regression test; relevant implementation is split across autodoc runtime introspection and HTML signature rendering. Retain property kind, field annotations/defaults, and field docstrings for class members. |
| `usage/advanced/websupport/index` — 96.3% originally; 100.0% after the local-TOC fix | A prose page using `versionadded`, `note`, an internal `:ref:`, two external named references, and a four-page toctree. The retired WebSupport API itself is not implemented here. | No dedicated WebSupport test file or WebSupport-specific test was found in the vendored Sphinx test tree. Its executable constructs are covered by [`test_build_html_toctree.py`](../sphinx/tests/test_builders/test_build_html_toctree.py), [`test_directive_other.py`](../sphinx/tests/test_directives/test_directive_other.py), [`test_build_html_5_output.py`](../sphinx/tests/test_builders/test_build_html_5_output.py), and [`test_util_uri.py`](../sphinx/tests/test_util/test_util_uri.py). | The all-page parity test now confirms its visible text reaches 100.0%. The fix is the shared Python member-name qualification in [`theme_render.rs`](../sphinxdocrs/src/theme_render.rs); no WebSupport-specific implementation is needed. |

## Implementation and validation order

1. Use the existing Python/Rust page outputs and strict comparator to identify
   the exact differing tokens for each row; do not infer a fix from a page's
   aggregate percentage alone.
2. Address the API-reference pages together where they share an autodoc or
   Python-domain cause. Add regression assertions beside the existing Rust
   tests listed above before changing behavior.
3. Address the WebSupport index only through the shared RST reference, version
   directive, or toctree path identified by its exact diff. Do not implement
   the retired WebSupport API to improve this prose page.
4. Run focused Rust tests for each changed behavior. Finish with one
   `cargo test -p sphinxdocrs --features test-parity --test parity sphinx_docs_supported_html_content_parity -- --nocapture`
   run. This builds each docs tree once through the shared `#[once]` fixture
   and verifies all 155 pages and all three strict overlap measures together.
5. Keep page-level output diagnostics in the test failure; record intentional
   upstream/version deviations explicitly rather than weakening the gate.
