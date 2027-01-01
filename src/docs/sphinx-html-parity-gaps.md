# Sphinx HTML parity: remaining source-page gaps

## Goal and current baseline

Keep the strict all-source-page gate in
[`tests/parity.rs`](../sphinxdocrs/tests/parity.rs): every Python-built HTML page
backed by an RST source must have a Rust counterpart, with 100% overlap for
visible text, links, and heading/anchor IDs, and no unresolved parser
diagnostics. Require at least 100 pages and check every source-backed page.
Do not add a page allowlist or lower any threshold.

The final strict run checked 155 source-backed pages and reported 99.9%
visible-text, 99.8% link, and 99.8% heading/anchor overlap. It still fails:
36 pages remain below 100% visible-text overlap. This plan tracks the four
requested known-gap pages; the strict gate also exposes unrelated page gaps.
The parity fixture builds Python and Rust output once per test-binary run.

## Confirmed common mismatch

The existing Python and Rust doc builds show one shared source of visible-text
drift: Python's local TOC uses qualified member labels such as
`Sphinx.setup_extension()` and `WebSupport.build()`, while Rust initially
rendered only the member names. The shared local-TOC path now preserves class
names for qualified sibling directives, with focused tests for nested and
sibling members. `usage/advanced/websupport/index` now matches all visible
text, links, and anchors.

## Implementation progress

- Fixed local-TOC labels for qualified Python members and attributes. Focused
  local-TOC tests pass, and the next strict all-page run no longer listed the
  WebSupport index among its visible-text gaps.
- Preserved runtime `@overload` signatures, rendered Sphinx-compatible
  Python signature names and property markers, and retained runtime class
  annotations/defaults for class members (including `TypedDict` fields).
- Expanded module-level `autodata` values, annotations, and source comments;
  preserved exception-member context and corrected class return annotations.
- Resolved generic Python signature objects through `py:obj`, shortened
  Sphinx `~qualified.Type` labels without losing their link targets, and hid
  implicit `self`/`cls` in nested method signatures.
- Corrected type-annotated Python member IDs and stopped viewcode from adding
  source links to properties and attributes.
- The final strict run confirms 155 pages are checked with the original 100%
  thresholds; the gate remains red because other pages still contain gaps.

Final target-page measurements:

| Page | Visible text | Links | Heading/anchors |
| --- | ---: | ---: | ---: |
| `extdev/appapi` | 99.77% | 99.27% | 100.00% |
| `extdev/domainapi` | 99.98% | 100.00% | 100.00% |
| `extdev/utils` | 99.90% | 100.00% | 100.00% |
| `usage/advanced/websupport/index` | 100.00% | 100.00% | 100.00% |

## Gap-to-test plan

| Page and reported overlap | Source behavior represented on the page | Relevant upstream tests in `src/sphinx/tests` | Existing Rust coverage and planned implementation |
| --- | --- | --- | --- |
| `extdev/appapi` — 93.5% originally; 99.77% in the final run | `Sphinx` application API, `automethod` and `autoattribute` members, `Config`, `TemplateBridge`, module-level `version_info`, and exception documentation. Runtime overload signatures, module-level annotated data, exception members, and class signature display are implemented. Small text and prose-link differences remain. | [`test_application.py`](../sphinx/tests/test_application.py), [`test_extension.py`](../sphinx/tests/test_extensions/test_extension.py), [`test_ext_autodoc_signatures.py`](../sphinx/tests/test_ext_autodoc/test_ext_autodoc_signatures.py), and other files in the [`test_ext_autodoc` suite](../sphinx/tests/test_ext_autodoc/). | Rust checks include `autodoc_member_directives_lower_to_python_domain_objects`, `no_index_python_class_members_keep_canonical_anchors`, and `expand_autodata_qualifies_targets_from_currentmodule` in [`environment.rs`](../sphinxdocrs/src/environment.rs), plus `reading_appapi_preserves_automethod_targets` in [`domains_py.rs`](../sphinxdocrs/tests/domains_py.rs). Remaining work is to resolve appapi prose links and text differences without changing canonical IDs or thresholds. |
| `extdev/domainapi` — 97.6% originally; 99.98% in the final run | `Domain`, `ObjType`, `Index`, `IndexEntry`, `ObjectDescription` (including selected private members), and `PythonDomain` registries and methods. Runtime class annotations/defaults and nested signature type links now match; the remaining visible-text gap includes an abstract-method marker. | [`test_domain_py.py`](../sphinx/tests/test_domains/test_domain_py.py), [`test_domain_py_canonical.py`](../sphinx/tests/test_domains/test_domain_py_canonical.py), [`test_domain_py_fields.py`](../sphinx/tests/test_domains/test_domain_py_fields.py), [`test_domain_py_pyfunction.py`](../sphinx/tests/test_domains/test_domain_py_pyfunction.py), [`test_domain_py_pyobject.py`](../sphinx/tests/test_domains/test_domain_py_pyobject.py), [`test_ext_autodoc_autoattribute.py`](../sphinx/tests/test_ext_autodoc/test_ext_autodoc_autoattribute.py), [`test_domain_rst.py`](../sphinx/tests/test_domains/test_domain_rst.py), and [`test_domain_std.py`](../sphinx/tests/test_domains/test_domain_std.py). | Rust domain behavior is covered in [`domains_py.rs`](../sphinxdocrs/tests/domains_py.rs), [`py_domain.rs`](../sphinxdocrs/src/domains/py_domain.rs), and the environment's autodoc member tests. Typed fields, unannotated defaults, constructor return annotations, and type links are implemented; the strict all-page run remains the regression gate. |
| `extdev/utils` — 96.4% originally; 99.90% in the final run | Autodoc output for Sphinx transforms, docutils directive/role base classes, image conversion, `nested_parse_to_nodes`, and `ExtensionMetadata`. Property kinds, field annotations, and unannotated defaults are now rendered; a small text difference remains. | [`test_transforms_post_transforms.py`](../sphinx/tests/test_transforms/test_transforms_post_transforms.py), [`test_transforms_post_transforms_images.py`](../sphinx/tests/test_transforms/test_transforms_post_transforms_images.py), [`test_util_docutils_sphinx_directive.py`](../sphinx/tests/test_util/test_util_docutils_sphinx_directive.py), [`test_util_docutils.py`](../sphinx/tests/test_util/test_util_docutils.py), [`test_util_rst.py`](../sphinx/tests/test_util/test_util_rst.py), [`test_util_typing.py`](../sphinx/tests/test_util/test_util_typing.py), and [`test_ext_autodoc_autoclass.py`](../sphinx/tests/test_ext_autodoc/test_ext_autodoc_autoclass.py). | Relevant implementation is split across autodoc runtime introspection and HTML signature rendering. Focused autodoc and writer tests pass; the strict page gate remains red on a small visible-text difference. |
| `usage/advanced/websupport/index` — 96.3% originally; 100.0% after the local-TOC fix | A prose page using `versionadded`, `note`, an internal `:ref:`, two external named references, and a four-page toctree. The retired WebSupport API itself is not implemented here. | No dedicated WebSupport test file or WebSupport-specific test was found in the vendored Sphinx test tree. Its executable constructs are covered by [`test_build_html_toctree.py`](../sphinx/tests/test_builders/test_build_html_toctree.py), [`test_directive_other.py`](../sphinx/tests/test_directives/test_directive_other.py), [`test_build_html_5_output.py`](../sphinx/tests/test_builders/test_build_html_5_output.py), and [`test_util_uri.py`](../sphinx/tests/test_util/test_util_uri.py). | The final all-page parity run confirms 100.0% text, link, and anchor overlap. The fix is shared Python member-name qualification in [`theme_render.rs`](../sphinxdocrs/src/theme_render.rs); no WebSupport-specific implementation is needed. |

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
