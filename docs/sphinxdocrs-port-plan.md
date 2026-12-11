# sphinxdocrs port plan & inventory

Single source of truth for the Sphinx → Rust port (`src/sphinxdocrs`).
This document merges the former `docs/sphinx-port-inventory.md`
(*sphinx port inventory, Phase 4*) and `docs/sphinxdocrs-cli-port-plan.md`
(*sphinxdocrs CLI port & test plan*); both are superseded by this file.

## Last all-target verification (2026-11-14)

The all-target branch-coverage gate used for this snapshot is
`PYTHONPATH="$PWD/src/sphinx:$PWD/src/docutils" cargo +nightly llvm-cov -p sphinxdocrs --lib --bins --tests --branch --summary-only -- --quiet`.
All library tests and every binary/integration test target pass. The measured
result is 78.21% branch coverage (965/4,429 branches missed), 94.10% line
coverage, and 92.05% function coverage. The repository's 100% branch
target remains open; neither coverage exclusions nor semantic parity
thresholds were relaxed.

These figures are the last recorded all-target measurement, not a fresh
2026-12-08 run. The latest reviewed commit, `3c21a9c`, adds Python-domain
autosummary entry resolution in `environment.rs` and a focused regression in
`tests/domains_py.rs`; its recorded focused test is
`cargo test -p sphinxdocrs --test domains_py autosummary_entries_link_registered_python_objects`.
Refresh this section's test and coverage results after the next all-target run.

The highest branch gaps in this 2026-11-14 report are
`environment.rs` (114/820 missed), `source_docs.rs` (72/208), `autodoc.rs` (66/252),
`apidoc/generate.rs` (60/136), `theme_render.rs` (57/282), and
`builders/html.rs` (53/178). `apidoc/templates.rs`, `genindex.rs`, and
`quickstart/templates.rs` now each have 100% branch coverage.

The environment now emits Sphinx-compatible verbose diagnostics for
incremental additions and reread decisions, including missing doctrees and
stale or missing dependencies; consistency warnings retain the `toc` warning
category. Native toctree resolution now prunes repeated-document cycle edges
and emits Sphinx-compatible circular-reference warnings. Multiple-parent
diagnostics report sorted parent names and select the lexicographically
greatest parent for page relation/breadcrumb context.

The H4-H7 implementation rows below reflect the native code, not the original
phase-4 placeholders. The latest recorded focused theme renderer suite passes
40/40, the native builder parity matrix passes, and fresh Alabaster and
Jinja/Pocoo builds match Python viewport metadata. The latest recorded
external-document matrix passes 11 of 15 real-project tree, HTML-content, and
viewport cases; three HTML-content differences and native-only `_modules`
pages remain. These results have not been rerun after the Dec 8 autosummary
change.

### Historical LSP API & test function comparison (2026-10-24)

Running `cargo run -p sphinxdocrs --features rust-source-analysis,lean-source-analysis,lsp-source-analysis --bin sphinx-source-status -- --compare-tests --report-out docs/SPHINX_LSP_API_TEST_COMPARISON.md`
queries both Python (`src/sphinx`) and Rust (`src/sphinxdocrs`) source and test
trees over the LSP `textDocument/documentSymbol` protocol using the embedded
stdio server (`sphinx-source-status --lsp-stdio python|rust`, see
[SPHINX_LSP_API_TEST_COMPARISON.md](SPHINX_LSP_API_TEST_COMPARISON.md) for the
full report):

The counts below are a 2026-10-24 snapshot, not a current completion metric.
Regenerate the comparison before using counts to reprioritize work; in
particular, the Dec 8 autosummary regression is newer than this report.

| tree | files | total symbols | API callables (`fn`/`def`) | API types (`class`/`struct`/`enum`/`trait`) | test functions |
| --- | ---: | ---: | ---: | ---: | ---: |
| `sphinx` API (`src/sphinx/sphinx`) | 245 | 6,893 | 4,890 | 768 | 3 |
| `sphinx` tests (`src/sphinx/tests`) | 143 | 2,138 | 0 | 0 | 1,562 |
| `sphinxdocrs` crate (`src/sphinxdocrs/src`, incl. inline `#[cfg(test)]`) | 104 | 3,680 | 1,554 | 526 | 1,196 |
| `sphinxdocrs` Rust integration tests (`src/sphinxdocrs/tests`) | 48 | 923 | 0 | 0 | 744 |
| `sphinxdocrs` Python bridge tests (`src/tests/test_sphinx*`) | 9 | 91 | 0 | 0 | 83 |
| **`sphinxdocrs` combined** | **161** | **4,694** | **1,554** | **526** | **2,023** |

Across all 23 tracked subsystems, `sphinxdocrs` defines **2,023 test functions**
(1,196 inline `#[cfg(test)]` tests + 744 Rust integration tests + 83 Python
bridge tests) compared to upstream `sphinx`'s **1,562 test functions**, and
exposes **1,554 API callables / 526 API types** vs. upstream's **4,890 callables
/ 768 types** (where the largest intentionally unported Python surfaces are
`c`/`cpp` domains, `pycode`, docutils writer internals handled in `docutilsrs`,
and `keep-python` third-party/optional extensions). This is an Oct 24 snapshot:
C/C++ are now an active native port under H3f, and `pycode` is superseded by
the native autodoc/static-analysis path.

The LSP report is an inventory, not a parity score: symbol kinds and test
function counts do not establish equivalent behavior, and subsystem totals can
include intentionally bridged or **keep-python** surfaces. For each native
port slice, record the in-scope upstream symbols, their upstream behavior
tests, the Rust implementation/tests that cover them, and any explicit
deviation or Python boundary. Select work by combining that map with LLVM's
missed-branch counts; do not use raw API or test-count ratios as a completion
target. The branch-coverage workflow and current ranking are maintained in
[sphinxdocrs-coverage-console-plan.md](sphinxdocrs-coverage-console-plan.md).

#### Port-slice evidence

Each slice should leave a short evidence trail before its §3/§6 status changes:

1. Name the upstream API/behavior and source test, the native scope, and the
  Rust test target. Mark excluded Python-only APIs as a deliberate boundary,
  not as missing native work.
2. Run the narrow Rust test first. For library-owned branches, use a filtered
  LLVM text report with branch annotations, for example:

  ```sh
  PYTHONPATH="$PWD/src/sphinx:$PWD/src/docutils" cargo +nightly llvm-cov \
    -p sphinxdocrs --lib --branch --text --show-missing-lines \
    --output-path /tmp/sphinxdocrs-environment-coverage.txt -- \
    environment::tests --quiet
  ```

  Use `--test <target>` for an integration-owned path; `--lib` does not run
  integration-test binaries. Compare the relevant branch outcomes before and
  after the slice, not just line or function coverage. Every new test must
  assert the observable contract it represents.
3. After a coherent tranche, run the full all-target gate recorded above and
  update the measured totals and missed-branch ranking. Keep the focused
  report with the tranche's evidence when its branch delta is not obvious
  from the aggregate.
4. For every remaining uncovered branch, record whether it is a real test gap,
  platform/FFI-only, or unreachable by design, with a rationale. Do not add
  coverage exclusions or weaken parity thresholds to improve the score.

For example, the environment snapshot-registration slice added a test for the
empty `source_root` rejection. Its focused LLVM report changed that condition
from `True: 0, False: 1` to `True: 1, False: 1`; this is useful branch evidence,
whereas the subsystem's test-function count alone would not reveal the gap.

### Historical local verification (2026-09-19)

The current native library baseline is `cargo test -p sphinxdocrs --lib`:
1025 tests pass. The latest library LLVM measurement reports 76.32% branch
coverage, 88.53% line coverage, and 87.08% function coverage. The latest
all-target LLVM gate reports 77.97% branch coverage, 93.17% line coverage,
and 91.24% function coverage. The focused
H11.2 singlehtml slice now uses Sphinx-compatible `#document-{docname}`
targets in merged-page anchors and WebMCP manifest URLs; the singlehtml
integration and application tests pass. The two utility expectations in
`tests/util_rst_osutil.rs` (`rst_escape_dotted_module` and
`rst_escape_toctree_directive`) now use the native security-hardened
`util_strypes::rst_escape` contract rather than asserting upstream Sphinx's
narrow `sphinx.util.rst.escape` behavior. The native implementation still
escapes all ASCII punctuation, removes control characters, and strips
indentation; that remains an accepted native deviation.

The gated external-document suite now has **15 passing and zero failing** cases:
`cargo test -p sphinxdocrs --features test-build-extdocs --test otherdocs`
passes the full matrix. The H11.2 fixes now cover preserved Sphinx section
doctrees, page-title indexing, header links, inline literals, external-link
classes, empty toctree wrappers, Alabaster metadata, default-plus-theme
viewport metatags, canonical `pageurl` metadata from `html_baseurl`, Pygments
style resolution, explicit-title cross-reference resolution, resolved xref
class names, and block formatting. The formerly failing cases covered three
file-tree snapshots that include
intentional native WebMCP artifacts, plus two Sphinx/Jinja theme-content cases
covering image/reference fidelity, figure captions, legacy block serialization,
and theme-specific assets. No external build failed to produce its expected
HTML entry point.

The latest focused H11.2 cycle adds singlehtml coverage for a titleless root
document: the merged page now uses the intended `Contents` fallback instead of
the synthetic `index` docname. Native HTML5 image serialization also preserves
parsed `width` and `height` attributes. The aggregate LLVM percentages above
remain the last measured values; these focused tests have not been folded into
a new coverage report yet.

### Strict upstream documentation HTML gate (latest run)

The separate `make otherdocs-sphinx-diff` semantic comparison covers the 131
shared pages in `src/sphinx/doc` and retains strict 1.00 minimum overlap for
visible text, link destinations, and heading/anchor IDs. The latest run reports
131 shared pages, 99.86% visible-text overlap, 99.71% link overlap, and 99.60%
heading/anchor overlap. The C and C++ domain pages each score 100.00% in all
three categories; remaining whole-doc gaps are on other pages. Duplicate named
external targets
now consume generated IDs in source order, improving link overlap from 98.25%.
Program-scoped `:option:` references now resolve aliases to their primary,
case-preserving command-option anchors; `#cmdoption-sphinx-apidoc-F` is no
longer a Python-only link destination.
Nested `rst:directive:option` definitions and continuation aliases are now
registered under their directive names; `:rst:dir:` references such as
`doctest:no-trim-doctest-flags` resolve to the matching alias anchor.
Explicit-title phrase references to named targets ending in `_` or `__` now
resolve through local section anchors or external target URIs; both the
`info-field-lists_` and `classarguments_` link gaps are closed.
The generated-title alias on `usage/configuration.html` now matches: both
Python and Rust emit `section#cpp-config` plus `span#id5`, and the mismatch no
longer appears in the anchor-only report. Earlier verified builds advanced
from 99.50% text, 95.73% links, and 93.26% anchors as case-preserving
command-option IDs, cached intersphinx lookup, environment-variable IDs, C/C++
domain resolution, and generated-anchor handling landed. The whole-document
gate remains active, not an accepted deviation; comparator thresholds and
known-page exclusions must not be relaxed.

**C/C++ parity work remains assigned to H3f:** its page-level text/link/anchor
criterion now passes, but the full declaration grammars and upstream test maps
remain incomplete. Keep H11 open until H3f tests and the whole-document strict
comparator pass; do not substitute Python fallback, page exclusions, or lower
overlap thresholds.

For fast iterations, build Rust output under an isolated directory such as
`src/sphinx/doc/_build_rs_probe/html` and invoke `tools/sphinx_html_diff.py`
directly against the existing Python HTML tree. This avoids overwriting the
workspace's tracked/modified `otherdocs-sphinx-py-rs.diff`. Run the Make target
only when a fresh Python/Rust report is intentionally wanted.

#### H11.2e: close the strict semantic documentation gap

Work in this order, using source-page fixtures and semantic DOM/text
comparisons before broad rebuilds:

1. **Domain anchors and links.** Start with `usage/domains/cpp.html` and
  `usage/domains/c.html`. Reconcile Python-only Itanium C++ targets and
  Rust-only shortened declaration IDs for templates, overloads, data, and
  enumerators. The arbitrary and exact C++ overload links in the upstream
  `cpp.rst` fixture now match: bare `C::f` and `C::f()` select the first
  declaration, and complete signatures select the corresponding overload.
  The `:cpp:expr:`/`:cpp:texpr:` roles now preserve text between identifiers
  while linking each resolvable C++ object. Add further C/C++ ID cases only
  when the source-level contract is established by upstream fixtures. The
  `builtins.str` links on `usage/domains/python.html` now resolve from
  canonical type aliases and typed parameter docfields. The `:rfc:` role now
  uses `rfc_base_url` and preserves fragments, closing the RFC 3986 destination
  gap; compare complete URIs for any remaining external-link differences.
2. **Generated and title anchors.** Sphinx-mode footnote definitions now use
  generated `idN` IDs, and the HTML5 writer renders their back-reference links;
  focused tests also preserve plain Docutils `footnote-N` IDs. Repeated named
  external targets now consume IDs in traversal order, so the footnote
  references and definitions on `usage/restructuredtext/directives.html`
  match Python. Reconcile the remaining generated-title alias mismatch on
  `module-latex` generated-title alias. Program-scoped `:option:` references
  now resolve to the primary case-preserving command-option anchor. The
  `usage/configuration.html` section/title alias and `the-sphinxbox-command`
  alias now match Python. Trace each remaining mismatch to its source
  directive/target and preserve aliases where Sphinx emits both a module and
  title anchor. Do not key behavior to page names.
3. **Visible text.** Use the comparator's per-page token counts and aligned
  token spans. The 2026-12-04 report's largest recorded gaps were C++ (2,810
  Python vs. 3,013 Rust tokens), C (1,389 vs. 1,450), and autodoc (6,277 vs.
  6,068); refresh the report before choosing the next page. Classify each
  span as missing, extra, or rendered with a different label; fix the owning
  domain/parser/template behavior and retain a focused
  regression for each contract.
4. **Close the gate.** After each focused slice, run its unit tests, rebuild
  Rust docs in the isolated directory, and rerun the strict comparator. Once
  all three overlaps are 100.00%, run `make otherdocs-sphinx-diff` from a
  clean build, verify all shared source pages and diagnostics, and retain the
  full report as the final evidence. Completion means 100% on all three
  metrics, no missing/extra source pages, and no unresolved parser
  diagnostics; no threshold or exclusion changes are permitted.

**Progress (2026-12-04):** dotted Python module anchors, signature-derived
local TOC labels, standard-option TOC exclusion, Sphinx-ordered anonymous
target IDs, case-preserving command-option/envvar anchors, cached intersphinx
inventories, and structured signature type spans are implemented and covered
by focused tests. Sphinx-mode footnote definitions now receive generated IDs,
and their HTML labels link back to reference IDs; plain Docutils footnote IDs
remain unchanged. Duplicate named external targets now receive Docutils-style
generated IDs in source order. The `usage/restructuredtext/directives.html`
footnote reference and definition IDs match Python. The `:rfc:` role now uses
the configured base URL and preserves section fragments. A fresh whole-tree
diagnostic reports 131 shared pages at 99.66% text, 98.58% links, and 98.57%
anchors; this remains below the strict 100% gate. The section/title alias on
`usage/configuration.html` now matches Python (`section#cpp-config` plus
`span#id5`). Generated section IDs now use parsed inline title text, fixing
the role-derived `the-sphinxbox-command` anchor on `latex.html`. Bare
alternate RST directive signatures such as `automethod` now register as
cross-reference targets. Nested `rst:directive:option` definitions and
continuation aliases now register under their directive names, resolving
`:rst:dir:` references such as `doctest:no-trim-doctest-flags` to their anchors.
Explicit-title indirect phrase references ending in `_` or `__` now follow
named targets to local section anchors or external target URIs, closing the
`info-field-lists_` and `classarguments_` link discrepancies.
C++
arbitrary overload references select the first declaration, while full
function signatures resolve to their matching overload anchors. Both `:cpp:expr:` and
`:cpp:texpr:` now link each resolvable identifier, matching the upstream C++
domain example. Named external hyperlink targets with indented URI
continuations now resolve, restoring the NumPy links on `napoleon.html`.
Quoted forward-reference types in autodoc signatures now resolve through
cached inventories, closing the `builtins.int` gap. Canonical Python type
aliases and typed parameter docfields now resolve `builtins.str` links on
`usage/domains/python.html`. The last recorded gap list included generated
section/object anchors and C/C++ declarations. In particular,
`usage/domains/cpp.html` differed on generic declaration labels and
option-field content. Assign those differences to the native parser slices
in H3f, using upstream C/C++ fixtures and fresh page-level comparator spans
to determine the smallest correct grammar increments.

#### H11.2f: markup and event API page parity (2026-10-21)

The final Rust build is at `src/sphinx/doc/_build_rs/html`; page scores compare
it with `src/sphinx/doc/_build_py/html`. Both requested pages now have exact
semantic parity:

**`extdev/markupapi.html`:** 100.00% visible text, link destinations, and
heading/anchor IDs (1,077 tokens, 104 links, 23 anchors on both sides).
Qualified `Directive` members, the `state_machine` continuation alias,
`SphinxDirective` cross-links, and viewcode source links match Python.

**`extdev/eventapi.html`:** 100.00% visible text, link destinations, and
heading/anchor IDs (912 tokens, 242 links, 8 anchors on both sides).
`EventManager` expansion preserves overloads and documented members; Python
type annotations resolve through local domains and current builtin inventory
paths; `Parameters:`/`Returns:` fields, class-relative method references, and
viewcode links match Python.

Implemented support includes Python-domain docfield grouping, class and
method signature type spans, modern `/builtins/` intersphinx hrefs, Sphinx
`ModuleAnalyzer`-backed `_modules` pages with highlighted source, definition
anchors/backlinks, and the module-code overview page. Nested-page image URIs
now use `relative_uri(get_target_uri(docname), "_images")`; the built
`tutorial/getting-started.html` uses `../_images/lumache-first-light.png`.

Focused verification passed: 64 Docutils parser integration tests, 62
Docutils library tests, 34 autodoc tests, 78 environment tests, 11 Python
domain tests, 38 theme-render tests, and all 34 HTML builder tests. The
standard `make otherdocs-sphinx-rs` build wrote 155 files with three existing
`toc.not_included` warnings. The whole-tree diagnostic now reports 131 shared
pages, no missing/extra pages, and no parser diagnostics; global overlap is
99.52% text, 96.58% links, and 95.17% anchors. The strict global gate remains
open for unrelated C/C++ domain, generated/title anchor, and content gaps; no
thresholds or exclusions were changed.

### Gap Clusters

The requested `rg -i 'partial|deferred|accepted deviation'` search returns
repeated status-table, historical, and rationale references. Treat the
following as the **unique current workstreams**, not as a count of search
matches. Each row names the tests that still need to be ported or extended;
already-landed test coverage is listed as a baseline, not counted as remaining
work.

| workstream | current state | tests to port or extend | plan items |
| --- | --- | --- | --- |
| HTML semantic parity | Active: latest 131-page result is 99.86% visible text, 99.71% links, and 99.60% anchors. C and C++ pages now each score 100% in all three categories; remaining gaps are elsewhere | Comparator-driven regressions from `src/sphinx/doc` pages; C/C++ declarations from `test_domains/test_domain_cpp.py` and `test_domain_c.py`; retain `tests/otherdocs.rs` and the strict `tools/sphinx_html_diff.py` gate | H3f, H11.2 |
| Directive, role, and reference behavior | Partial: typed nodes, structural pending xrefs, in-place resolution, and cached inventory fallback exist; state-machine behavior, role families, and `missing-reference` event parity remain | `test_directive_code.py`, `test_directive_other.py`, `test_directive_productionlist.py`, `test_roles.py`, `test_domains/test_domain_{std,py,c,cpp}.py`, and `test_ext_intersphinx.py`; add native directive and event regressions | H5a-H5c |
| Builders | Texinfo body/menu/xref parity is open; EPUB retains narrowly scoped packaging deviations; platform-help metadata writers are a new native candidate | `test_build_texinfo.py`, still-unsupported `test_build_epub.py` cases, `test_build_changes.py`, and new pinned differential/golden fixtures for QtHelp, Devhelp, HTMLHelp, and Apple Help | H7d, H7f, H11.2 |
| Parallel read/write | Deferred; `-j` remains sequential and no deterministic parallel contract is implemented | `test_build_html.py::test_html_parallel`, `test_application.py::test_add_is_parallel_allowed`, read/write parallel-safety fixtures, plus native `-j 1` versus `-j N` output/warning-order tests | H8d |
| Sphinx highlighting | Partial: lexer breadth is not the blocker; diagnostic and retry behavior is | `test_highlighting.py`, `test_build_html_highlight.py`, and `test_directive_code.py`; add lexer-error logging, relaxed retry, `raiseonerror`, and source-location cases | H10 |
| MyST | H13.1-H13.4 work; fixture-by-fixture warning, include, footnote, and definition-list parity remains open | MyST `test_sphinx_builds.py` include/substitution/footnote cases and `test_fixtures_sphinx.py` directive/role/definition-list cases; include/parser renderer fixture suites | H13.5 |
| Python autosummary | New partial slice: registered-object table links/signatures/summaries have one focused Rust regression; the Oct 24 LSP count predates it | `test_ext_autosummary.py` summary, generated content, imported members, `__all__`, skip-member, and template cases plus `test_ext_autosummary_imports.py`; extend `tests/domains_py.rs`/`tests/autogen.rs` | C4, H3b |
| BibTeX parity | Native features and role registration have advanced, but upstream 2.7.0 differential coverage and H15g.2-H15g.6 remain open | Pin upstream 2.7.0 fixtures for citation processing, bibliography selection, filters, config/IDs, Python adapter, HTML/LaTeX/text, and clean/incremental builds | H15g.2-H15g.6 |
| Versioning and i18n integration | Versioning helpers and locale/catalog utilities exist, but UID transforms are not wired into reads; the application inventory still claims full i18n integration is incomplete | `test_versioning.py` plus BuildEnvironment first-read/reread/persistence cases; `test_intl/test_intl.py`, `test_locale.py`, `test_catalogs.py`, and `test_builders/test_build_gettext.py` through native Sphinx builds | H8e; scope i18n as a named follow-up |
| Theme and extension bridges | Local theme config parsing is separable from installed Python distribution discovery; `PyAppFacade` registration methods remain no-ops | `test_theming/` inheritance/options fixtures; extension setup fixtures in `roots/test-root/conf.py`, `roots/test-ext-math-compat/conf.py`, and `roots/test-add_enumerable_node/`; assert a configured extension's directive/role reaches native parsing and output | H6d, H5a/H5b |

The existing native baseline includes `tests/builders.rs` for HTML artifacts,
`tests/toctree.rs` for depth and multiple parents, `tests/events_app.rs` for
registered asset attributes, and `tests/extension_node.rs` for typed
extension-node attributes. Preserve those focused assertions while adding
the upstream cases above.

### Keep-Python disposition and native candidates (2026-12-08)

| current surface | decision | implementation/test consequence |
| --- | --- | --- |
| Full C/C++ declaration grammars | **Promote to native** under H3f; no keep-Python exemption for native builds | Implement the grammar and domain behavior in Rust, then close C/C++-owned H11 page gaps with the upstream `test_domain_c.py`/`test_domain_cpp.py` map |
| QtHelp, Devhelp, HTMLHelp, Apple Help | **Promote to native** under H7f | Emit portable metadata from native HTML output; do not require platform compiler tools to pass the builder gate |
| `pycode` | **Superseded**, not keep-Python | Map supported behavior to `autodoc.rs`/`ruff_python_ast`; retain upstream `test_pycode` cases as regression evidence, not as a separate port |
| `doctest`, `coverage` | **Keep-Python** | Exact behavior depends on executing real Python doctests or inspecting live Python objects; maintain explicit bridge tests from `test_ext_doctest.py` and `test_ext_coverage.py` |
| Other third-party `ext/*` | **Keep-Python by default, per extension** | Do not port the wildcard wholesale. Promote an individual extension only when its behavior can be represented by native parser/domain/builder APIs and its own upstream fixtures are mapped |
| Local theme metadata parsing | **Promote the local-file portion to native** under H6d; keep Python fallback for installed-distribution discovery | Port local theme config and inheritance fixtures; test the installed-theme discovery path separately |
| Python extension component registration | **Native integration gap, not a keep-Python decision** | `PyAppFacade` currently no-ops `add_directive`, `add_role`, `add_domain`, `add_builder`, `add_node`, and `add_post_transform`; port setup-time registration fixtures before claiming native extension interoperability |

Contents:

1. [Status legend & phases](#1-status-legend--phases)
2. [Porting principles](#2-porting-principles)
3. [Subsystem inventory](#3-subsystem-inventory)
4. [CLI binary status](#4-cli-binary-status)
5. [Crate module map](#5-crate-module-map)
6. [Upstream test triage](#6-upstream-test-triage)
7. [Rust-side test suites](#7-rust-side-test-suites)
8. [Completed milestones](#8-completed-milestones-c--g--p-phases)
9. [**H-phase: plan to close the remaining deferred work**](#9-h-phase--plan-to-close-the-remaining-deferred-work)
10. [**H12: stack-safe docutilsrs renderers**](#h12-stack-safe-docutilsrs-renderers)
11. [**H13: MyST Markdown to doctree and native HTML**](#tier-h13--myst-markdown-to-doctree-and-native-html)
12. [**H14: Rust and Lean domains, autodoc, and apidoc**](#tier-h14--rust-and-lean-domains-autodoc-and-apidoc)
13. [**H15: BibTeX, CSL, linked data, and DocIndex**](#tier-h15--bibtex-csl-linked-data-and-docindex)
14. [**J-phase: source-encoding hardening follow-ups**](#10-j-phase--source-encoding-hardening-follow-ups)

---

## 1. Status legend & phases

**Priority tiers** (assigned when a subsystem is first inventoried):

| tier | meaning |
| --- | --- |
| **P1** | small, pure Python, few deps — port immediately |
| **P2** | port after extension/event scaffolding exists |
| **P3** | depends on builder / environment / domain pipeline |
| **C*n*** | CLI entry-point milestone (`sphinx-quickstart`, `sphinx-build`, …) |
| **G*n*** | subsystem-unblocking milestone (config → env → builders) |
| **H*n*** | remaining-deferred milestone (§9 of this document) |

**Row status**:

| status | meaning |
| --- | --- |
| **done** | full upstream surface ported, parity-tested |
| **mirrored** | ported subset with a parity-checked Rust-side test |
| **partial** | usable subset landed; named gaps remain |
| **stub** | scaffolded without an implementation |
| **deferred** | still pure Python; revisit after its blocker lands |
| **planned** | scoped work not started; linked H-item describes the implementation and gates |
| **keep-python** | intentionally not ported |
| **superseded** | upstream surface is covered by a different native subsystem; no separate module port is planned |

**Per-item tagging**: every ported function is tagged *exact parity*,
*accepted deviation*, or *pending*. Accepted deviations must be recorded
in the notes column of the relevant row.

---

## 2. Porting principles

- **Drop-in CLI contract first.** Argument grammar, exit codes,
  stdout/stderr text, and on-disk artifacts must match upstream
  byte-for-byte where observable. The argparse surface is the spec:
  mirror flag names, defaults, `dest`, and help strings.
- **Three-layer architecture per command**, so logic is unit-testable
  without a process boundary:
  1. **parse layer** — pure `argv: &[String] -> Result<Args, CliError>`;
     no I/O. Mirrors each `get_parser()` / `_parse_*` helper.
  2. **core layer** — pure-ish functions over injected filesystem, clock,
     and terminal traits; returns planned actions or rendered strings.
     Mirrors `generate()`, `ask_user()`, `build_main()` bodies.
  3. **shell layer** — `main()` wiring real stdio, real FS, real exit.
- **Dependency injection at boundaries only** (FS, time, terminal,
  subprocess). Everything else stays concrete — this is what keeps
  `mockall` + `rstest` fixtures cheap.
- **Reuse already-ported subsystems** (`config`, `util_console`,
  `util_matching`, `project`, `errors`, `events`, `extension`, and the
  sister crates `docutilsrs`, `pygmentsrs`, `jinja2rs`). Do not
  re-implement.
- **Templating** uses the vendored `minijinja` / `jinja2rs` crates rather
  than shelling to Python. Upstream template files are vendored as crate
  assets under `src/sphinxdocrs/assets/`.
- **Fallback ladder**: every command keeps a `--use-python-impl` escape
  hatch plus `SPHINXDOCRS_PY_FALLBACK=1`. A command defaults to the
  Python path until its native path passes the parity harness.
- **Test-near development**: port the upstream test → implement → gate on
  `pytest -q` *and* `cargo test` → flip the row status in this file.

### Rust test tooling

| need | tool | notes |
| --- | --- | --- |
| fixtures | `rstest` `#[fixture]` | `#[once]` for session-scoped setup |
| parametrization | `rstest` `#[case]` | one table per pure function |
| trait mocking | `mockall` `#[automock]` | inline `#[cfg(test)]` only — external test crates use the concrete `FixedClock` / `CapturingRunner` / `ScriptedTerminal` helpers instead |
| snapshots | `insta` | rendered strings + generated tree manifests |
| HTTP mock / replay | `wiremock`, `rvcr` | for `assets`, `intersphinx`, `linkcheck` |

---

## 3. Subsystem inventory

| subsystem (sphinx) | sphinxdocrs target | tier | status | notes |
| --- | --- | --- | --- | --- |
| `errors.py` | `errors` | P1 | **done** | exception hierarchy via `pyo3::create_exception!` |
| `events.py` | `events` | P1 | **done** | `EventManager`: connect/disconnect/emit/emit_firstresult, priority sort, `allowed_exceptions`, `pdb` re-raise, `ExtensionError` wrapping. Wired into `SphinxApp` via the native `app_events::AppEventManager` + `app_facade::PyAppFacade` bridge (**H4a/H4c**, done) |
| `project.py` | `project` | P1 | **mirrored** | `path2doc` / `doc2path` / `discover`; `discover()` uses `util_matching` for glob exclusion (`EXCLUDE_PATHS` parity) |
| `addnodes.py` | `addnodes` | P1 | **mirrored** | all 50+ node structs; `toctree` (Translatable), `desc*` family, 9 `desc_sig_*` leaves + `SIG_ELEMENTS`, `pending_xref`(`_condition`), `index`, `only`, `hlist`, `glossary`, `productionlist`, `number_reference`, `download_reference`, `manpage`, … |
| `extension.py` | `extension` | P2 | **mirrored** | `Extension` wrapper + `verify_needs_extensions`. `load_extension` landed on `SphinxApp` (**H4b**, done) |
| `registry.py` | `registry` | P2 | **done** | source-suffix/parser, transforms/post-transforms, CSS/JS/static assets, LaTeX packages, HTML themes, `add_builder`/`add_domain`/`add_translator`/`add_html_math_renderer` (bookkeeping maps for `directives`/`roles`/`object_types`; `translation_handlers`/`enumerable_nodes`, dynamic factories, and `PyAppFacade` registration stubs remain open under H4c/H5a) |
| `versioning.py` | `versioning` | P2 | **partial** | `VERSIONING_RATIO`, `levenshtein_distance`, `get_ratio`, `add_uids`, `merge_doctrees`, `VersionableNode`, and `apply_uid_transform` are unit-tested. **Gap:** not invoked from a read phase; `docutilsrs::doctree::Node` has no `uid`/`VersionableNode` impl. Track integration separately as **H8e**; algorithm tests are not a substitute for BuildEnvironment reread tests |
| `config.py` | `config` | P2 | **mirrored** | `SphinxConfig`, 50+ built-in option registry, `ConfigVal`, `RebuildKind`, `ConfigOpt`, `convert_overrides`, alias sync (`master_doc`↔`root_doc`, `copyright`↔`project_copyright`), typed accessors, `py_read_conf_py` |
| `util/*` | `util_*` | P2 | **mirrored** | `util_matching`, `util_console` (22 ANSI codes), `util_rst` (incl. `default_role`, **H1d**), `util_osutil`, `util_uri`, `util_lines`, `util_docstrings`. **Accepted deviation:** native `rst_escape` is the hardened sanitizer from `util_strypes` (all ASCII punctuation, controls, and indentation), rather than Sphinx's narrower symbol-only escape. |
| `locale.py` | `locale` | P2 | **done** | `PoCatalog` (incl. `#, fuzzy` handling and header capture), `Translator`, `TranslatorRegistry`, `init`, `init_chain`, `init_console`, `get_translation`, `tr`, `tr_console`, `tr!`/`tr_c!`, `admonition_labels`. **Extension:** `CATALOG_LOOKUP_ORDER = ["sphinxdocrs", "sphinx"]` — `tr`/`tr_console` walk the chain, first hit wins |
| `util/i18n.py` | `intl` | P2 | **done** | `CatalogInfo` (incl. `write_mo`), `CatalogRepository`, `docname_to_domain`, `DATE_FORMAT_MAPPINGS`, `split_date_format`, `ustrftime_to_babel`, `babel_format_date`, `format_date`, `encode_mo` / `decode_mo`. **Accepted deviations:** CLDR data limited to `en`/`de`/`ja` (others fall back to `en`, as upstream does for unknown locales); MO output is singular-only with an empty hash table; `.po` files are decoded as UTF-8 |
| `roles.py` | `roles` | P3 | **partial** | pure-algorithm helpers plus structural xref parsing/resolution for supported domains (**H5b/H5c**). `PyAppFacade.add_role` is still a no-op, so Python extensions cannot register roles through `setup(app)`. Remaining role classes and extension registration are mapped under H5 |
| `directives/` | `docutilsrs::plugins` + parser dispatch | P3 | **partial** | native plugin registries and built-in directive handlers exist, but `PyAppFacade.add_directive` is still a no-op. The app-facing Python extension registration path, complete Docutils state-machine semantics, returned-node fidelity, and per-directive parity remain open (**H4c/H5a**) |
| `domains/` | `domains` | P3 | **mirrored** ✅ | `std`/`rst`/`py`/`js` domain data plus Rust/Lean source objects, language-aware xrefs, aliases, ambiguity handling, and search metadata are implemented (**H3**, **H14**). C/C++ have selected native object/alias/xref support; full C/C++ declaration grammars are an active native port under **H3f**, gated by **H11**. Lean remains syntax-level |
| `environment/` | `environment` | P3 | **mirrored** ✅ | `BuildEnvironment`: `find_files` (**H2a**), doctree store and read phase (**H2b/H2c**), incremental reads and persistence (**H8a/H8b**), in-place `PendingXref` resolution and cached intersphinx fallback for supported roles (**H5b/H5c**), domains and consistency checks (**H3/H2f**). **Gaps:** full `missing-reference` event behavior, remaining directive/role coverage, and `numfig`/multi-section numbering (**H5**) |
| `builders/` | `builders` | P3 | **partial** | `Builder` trait plus native HTML-family, text/XML, gettext, changes, EPUB, and Texinfo builders are dispatched by `SphinxApp`. **Gaps:** Texinfo body/menu parity and strict HTML parity (**H7d/H11**); native QtHelp/Devhelp/HTMLHelp/AppleHelp metadata writers are planned (**H7f**). `doctest`/`coverage` remain **keep-python** (**H7e**) because they execute Python tests or introspect live Python objects |
| `application.py` | `application` | P3 | **partial** | `SphinxApp`: path validation, config, registry, env, extension loading, native events, two-phase `read()`/`build()`, incremental rereads and persistence (**H8a/H8b**). **Gaps:** parallel read/write (**H8d**) and full Sphinx i18n lifecycle. The i18n test sources are mapped in Gap Clusters, but its scope and H-item owner still need an explicit decision |
| `theming.py` | `theme`, `theme_static`, `theme_render` | P3 | **mirrored** ✅ | self-contained `sphinxdocrs_basic` theme + real third-party theme inheritance (`alabaster`/`basic`) rendered through `jinja2rs`; full per-page context (**H6**, done). Theme metadata parsing currently uses a PyO3 bootstrap; native parsing of local `theme.conf`/`theme.toml` files is planned under **H6d**, while installed-distribution discovery may retain the Python bridge |
| `search/` | `search` | P3 | **done** | `SearchIndex`, `split_words`, `feed`, `to_json`, Snowball stemming for all 15 `sphinx.search` languages (**H1f**, via `stemmer.rs`). **Accepted deviation:** `rust_stemmers`' Dutch algorithm is the legacy `dutch_porter` Snowball revision, not the one `snowballstemmer.stemmer('dutch')` resolves to — patched via built-in `ParityOverrides` for Sphinx's own Dutch stopword vocabulary; broader vocabularies may need project-supplied overrides. `objects`/`objtypes`/`objnames`/`indexentries` now populated from domain data (**H3d**) — see the accepted deviations noted on that row in §3 |
| `ext/autodoc/` | `autodoc` | P3 | **mirrored** ✅ | Python `document_module`/`document_module_auto`/`render_function`/`render_class` with a PyO3 runtime-import bridge and `ruff_python_parser` static fallback, option handling, type hints, decorators, `__all__`, and `autodoc_mock_imports` (**H9**, done). Source-neutral Rust/Lean autodoc renderers and CLI are implemented under **H14**. **Accepted Python deviations:** `:inherited-members:` parsed but not expanded; overload sets render only the last definition; `autodoc_typehints="description"` treated as `"signature"`. **Accepted source deviations:** Lean syntax-only extraction; mismatched rustdoc JSON schemas fail explicitly |
| `ext/intersphinx/` | `intersphinx` | P3 | **partial** | `fetch_inventories`, `InvCache`, `Inventory` / `InventoryItem` / `InventoryError` (v1 + v2 `loads`, `load_file`), `dumps`, and cached inventory xref fallback for covered roles (**H5c**). **Gap:** complete upstream missing-reference hook, cache, domain, and warning parity; see the H5c test map |
| `highlighting.py` | — | P3 | **partial** | `docutilsrs` code/code-block/sourcecode paths use native `pygmentsrs` with Python fallback; `automodule` output now enters that path; Sphinx aliases (`py`/`py3`/`python3`/`default`/`pycon3`), Python-console detection, and `guess` fallback are covered. Lexer-error logging, relaxed retry, and location-rich diagnostics remain (→ **H10**) |
| `ext/autosummary/` | `autogen` + environment resolution | C4/P3 | **partial** | Native `sphinx-autogen-rs` stub generation is implemented; registered Python-domain autosummary entries now render linked names, signatures, and summaries (**Dec 8**, `environment.rs`, `tests/domains_py.rs`). Broader upstream summary, import, member-selection, and template behavior remains to be mapped and tested |
| `sphinxcontrib.bibtex` (new port) | `extensions::bibtex` + `sphinxdocrs.bibtex` | P3 | **partial** | Native BibTeX parsing, CSL formatting, 29 native cite/footcite roles, local Oxigraph/OxiRS enrichment, standalone exports, and opt-in DocIndex JSON/HDT contribution; packaged Python adapter provides basic parser-backed roles/directives. **Gaps:** shared Python/CSL semantics and remaining upstream role/directive/filter/builder parity (**H15g**) |
| `pycode/` | `autodoc` static analysis | P3 | **superseded** | The separate `sphinx.pycode` module is not a port target; its supported static-Python analysis behavior is supplied by `autodoc.rs`/`ruff_python_ast`. Keep the `test_pycode` cases mapped to the native autodoc contract |
| `ext/*` (other) | per-extension | P3 | **keep-python** | Retain Python fallback for arbitrary third-party extensions, but do not treat this wildcard as a permanent decision for every built-in. Evaluate each built-in extension against the native parser/domain/builder surfaces and record a dedicated port or keep-Python rationale |
| *(new, no upstream analogue)* | `scan` | — | **done** | `scan_requirements`, `collect_packages`, stdlib detection — probes `conf.py` extension imports |
| *(new)* | `assets` | — | **done** | `SriAlgo`, SRI hashing, `fetch_and_cache`, `fetch_with_integrity` |

---

## 4. CLI binary status

| upstream script | Rust binary | upstream module | milestone | status |
| --- | --- | --- | --- | --- |
| `sphinx-quickstart` | `sphinx-quickstart-rs` | `sphinx.cmd.quickstart` | **C1** | **done** — fully native |
| `sphinx-build` | `sphinx-build-rs` | `sphinx.cmd.build` + `sphinx.cmd.make_mode` | **C2** | **partial** — `-M` make-mode native; `-b` native for `NATIVE_BUILDERS` (14 builders incl. `html`, `dirhtml`, `singlehtml`, `text`, `gettext`, `changes`, `epub`, `texinfo`, `xml`, `pseudoxml`, `json`, `latex`, `man`, `linkcheck`); other builders delegate to Python |
| `sphinx-apidoc` | `sphinx-apidoc-rs` | `sphinx.ext.apidoc` | **C3** | **done** — Python module/package/TOC generation + `--full` remain compatible; native Rust/Lean source discovery and generated module directives are implemented under **H14** |
| `sphinx-autogen` | `sphinx-autogen-rs` | `sphinx.ext.autosummary.generate` | **C4** | **done** — RST scan, arg-parse, native stub generation |

Every binary honours `--use-python-impl` and `SPHINXDOCRS_PY_FALLBACK=1`.

```rust
// src/sphinxdocrs/src/application.rs
pub const NATIVE_BUILDERS: &[&str] = &[
    "html", "singlehtml", "dirhtml", "text", "gettext", "changes", "epub",
    "texinfo", "xml", "pseudoxml", "json", "latex", "man", "linkcheck",
];
```

### 4.1 `sphinx-quickstart` (C1) — surface

| upstream symbol | Rust target | notes |
| --- | --- | --- |
| validators (`is_path`, `nonempty`, `choice`, `boolean`, `suffix`, `ok`, `allow_empty`) | `quickstart::validate` | pure `fn(&str) -> Result<_, ValidationError>`; table-tested |
| `do_prompt` / `term_input` | `quickstart` over the `Terminal` trait | readline behaviour is out of scope |
| `ask_user(d)` | `quickstart::generate::ask_user` | imgmath+mathjax conflict rule and existing-`conf.py` / existing-master guards match upstream |
| `QuickstartRenderer` | `quickstart::templates` | `_has_custom_template` + `templatedir` override semantics |
| `generate(d, …)` | `quickstart::generate` | `sep`/`dot` layout, `exclude_patterns`, `copyright`, `now`, `project_underline` (column width), newline modes |
| `valid_dir(d)` | `quickstart::valid_dir` | reserved-name collision check |
| `get_parser()` / `main()` | `quickstart::parser` | flag parity incl. `--ext-*` append_const, `--no-sep`, `--no-makefile` |

Parity-critical details: `project_underline` uses `unicode-width`
(east-Asian width parity with docutils); `copyright` / `now` come from the
injected `Clock` (`FixedClock::snapshot()` for deterministic snapshots);
the `EXTENSIONS` table fixes extension ordering; `Makefile` is written LF
and `make.bat` CRLF; "Creating file %s." / "File %s already exists,
skipping." honour `quiet`; the `| repr` Jinja2 filter is registered
manually because minijinja lacks it.

### 4.2 `sphinx-build` (C2) — surface

| upstream symbol | Rust target | notes |
| --- | --- | --- |
| `get_parser()` | `build::parser` | full flag grammar (builder, jobs, `-a`/`-E`, path opts, `-D`/`-A`/`-t`/`-n`, console/warning opts) |
| `jobs_argument` | `build::args` | `'auto'` → cpu count; positive-int validation + error text |
| `_parse_confdir`, `_parse_doctreedir`, `_validate_filenames`, `_validate_colour_support`, `_parse_confoverrides` | `build::args` | pure; parametrized tests |
| `_parse_logging` | `build::logging` | colour disable via `util_console`; `finish_build` wires `-q`/`-Q`/`-w`/`-W` into both CLI entry points (**H8c**, done) |
| `make_mode.Make` | `build::make_mode` | `build_clean` (security-relevant safety checks — ported faithfully), `build_help`, `run_generic_build`, `BUILDERS` table, target dispatch; subprocesses go through the injected `Runner` |
| `build_main` → `Sphinx(...)` | `application::SphinxApp` + `build::native_runner` | native for `NATIVE_BUILDERS`; `NativeMakeRunner` falls back to Python otherwise |

### 4.3 `sphinx-apidoc` (C3) / `sphinx-autogen` (C4) — surface

| upstream symbol | Rust target | status |
| --- | --- | --- |
| `ApidocOptions` dataclass | `apidoc::settings` | all 20 fields; `effective_automodule_options()` |
| `_generate.py` helpers | `apidoc::generate` | `is_initpy`, `module_join`, `is_excluded`, `is_skipped_package/module`, `walk`, `recurse_tree`, `create_module_file`, `create_package_file`, `create_modules_toc_file`, `remove_old_files` |
| apidoc RST templates | `assets/apidoc/*.jinja` | 3 vendored; `heading(2)` patched to a `heading2` filter |
| `_cli.get_parser()` | `apidoc::parser` | full clap grammar, `--ext-*`, `SPHINX_APIDOC_OPTIONS` |
| `--full` mode | `run_full_quickstart` | wired to `quickstart::generate` |
| `find_autosummary_in_lines` / `_in_files` | `autogen::scan` | regex parser matching upstream |
| autosummary stub templates | `assets/autosummary/*.rst` | `base`, `class`, `module`; `underline` + `_` identity filters |
| `generate_autosummary_docs` (stub writing) | `autogen::generate` | `infer_obj_type` (CamelCase→class, else→module), `StubContext`, `generate_stub(s)`, `--remove-old`. `StubContext::from_entry_runtime`/`generate_stub(s)_runtime` (**H9d**, done) populate real member lists via the `autodoc_runtime` PyO3 bridge when the target is importable, falling back to the empty-list heuristic otherwise; `bin/sphinx_autogen.rs` uses the runtime variant |
| language-neutral source declarations | `source_analysis` (planned) | shared declaration records consumed by domains, autodoc, and apidoc; Python remains the existing adapter, Lean uses Arborium/tree-sitter, and Rust uses the librustdoc/toolchain adapter defined in **H14** |

---

## 5. Crate module map

| crate path | mirrors | notes |
| --- | --- | --- |
| `src/cli/io.rs` | — | `Terminal`, `Fs`, `Clock`, `Runner` traits + `Real*` impls; `FixedClock`, `CapturingRunner`, `ScriptedTerminal` test helpers; `py_fallback_requested`, `run_python_impl` |
| `src/quickstart/{validate,settings,templates,generate,parser}.rs` | `sphinx.cmd.quickstart` | see §4.1 |
| `src/build/{parser,args,logging,make_mode,native_runner}.rs` | `sphinx.cmd.build`, `sphinx.cmd.make_mode` | see §4.2 |
| `src/apidoc/{settings,templates,generate,parser}.rs` | `sphinx.ext.apidoc` | see §4.3 |
| `src/autogen/{scan,templates,parser,generate}.rs` | `sphinx.ext.autosummary.generate` | see §4.3 |
| `src/addnodes.rs` | `sphinx.addnodes` | all node structs; `Translatable`, `NotSmartquotable`, `SIG_ELEMENTS` |
| `src/application.rs` | `sphinx.application.Sphinx` | `SphinxApp`, `AppError`, `NATIVE_BUILDERS`, `is_native_builder`, `SphinxApp::load_extension`/`verify_needs_extensions` (**H4b** — `new` auto-loads `conf.py`'s `extensions` list, consulting the `docutilsrs_plugins` ADR 0005 resolver before falling back to plain Python `setup()`; the resolver module itself isn't part of the installed `docutilsrs` wheel yet, see the `python-source` note below) |
| `src/app_events.rs` | `sphinx.events.EventManager` (native subset) | `AppEventManager`, `EventArg`, `SharedEvents` (`Rc<RefCell<_>>`) \u2014 PyO3-free event bus wired into `SphinxApp`/`BuildEnvironment` (**H4a**) |
| `src/app_facade.rs` | \u2014 (no direct upstream analogue; bridges to `Sphinx`) | `PyAppFacade`, the `app`-shaped object passed to a loaded extension's `setup(app)` (**H4c**) |
| `src/environment.rs` | `sphinx.environment.BuildEnvironment` | central build state (`all_docs`, `dependencies`, `included`, `metadata`, `titles`, toctree/index fields, `std`/`rst`/`py`/`js`/`c`/`cpp`/`rust`/`lean` domains), `find_files`, two-phase `read_docs`/`get_doctree`/`EnvPersisted` persistence, `resolve_xref_nodes`/`resolve_toctree_nodes`/cached intersphinx fallback, and `check_consistency` |
| `src/registry.rs` | `sphinx.registry.SphinxComponentRegistry` | full P2 + P3 registration surface; `RegistryError` |
| `src/config.rs` | `sphinx.config.Config` | `SphinxConfig`, `ConfigVal`, `MathRenderer`, `py_read_conf_py`; `SphinxConfig::needs_extensions()` (**H4b**) parses `conf.py`'s `needs_extensions = {...}` dict |
| `src/versioning.rs` | `sphinx.versioning` | + `apply_uid_transform`, `UID_TRANSFORM_PRIORITY` |
| `src/roles.rs` | `sphinx.roles` | role registries (`register_builtin_roles`), `format_rfc_target`, `parse_emphasized_literal`, `XRefRoleConfig`, `DefaultRoleConfig`; runtime lowering/resolution split across `docutilsrs::parser` and `environment.rs` |
| `src/locale.rs` | `sphinx.locale` | `.po` parser, `TRANSLATORS` registry, `CATALOG_LOOKUP_ORDER` chain, `tr!` / `tr_c!`; `locale/` symlink → `../../sphinx/sphinx/locale` |
| `src/intl.rs` | `sphinx.util.i18n` | catalogs, `write_mo` / MO codec, `docname_to_domain`, strftime→babel mapping, `format_date` |
| `src/util_rst.rs` | `sphinx.util.rst` | `SECTIONING_CHARS`, `WIDECHARS_*`, `escape`, `textwidth`, `heading`, `prepend_prologue`, `append_epilogue` |
| `src/util_osutil.rs` | `sphinx.util.osutil` | `SEP`, `os_path`, `canon_path`, `path_stabilize`, `relative_uri`, `ensuredir`, `make_filename(_from_project)`, `FileAvoidWrite`, `copyfile`, `relpath`, `rmtree` |
| `src/util_uri.rs` | `sphinx.util._uri` | `is_url`, `encode_uri` (percent-encode path, decode-then-reencode query, IDNA netloc) |
| `src/util_lines.rs` | `sphinx.util._lines` | `parse_line_num_spec` with upstream error strings |
| `src/util_docstrings.rs` | `sphinx.util.docstrings` | `prepare_docstring`, `prepare_commentdoc`, `separate_metadata` |
| `src/util_matching.rs` | `sphinx.util.matching` | glob → regex |
| `src/util_console.rs` | `sphinx.util.console` + `sphinx._cli.util.colour` | 22 ANSI codes |
| `src/builders/mod.rs` | `sphinx.builders.Builder` | `Builder` trait (`name`, `format`, `out_suffix`, `get_target_uri`, `build_doc`, `build_all`), `BuildError`, `BuildResult` |
| `src/builders/html.rs` | `sphinx.builders.html` | `HtmlBuilder` |
| `src/builders/json.rs` | `sphinx.builders.html.JSONHTMLBuilder` | `JsonBuilder` → `.fjson` |
| `src/builders/latex.rs` | `sphinx.builders.latex` | `LatexBuilder` |
| `src/builders/manpage.rs` | `sphinx.builders.manpage` | `ManpageBuilder` |
| `src/builders/text.rs` | `sphinx.builders.text.TextBuilder` | `TextBuilder` → `.txt`, over the new `docutilsrs::text` writer (**H7a**) |
| `src/builders/xml.rs` | `sphinx.builders.xml.XMLBuilder` | `XmlBuilder` → `.xml`, over the new `docutilsrs::to_xml` writer (**H7a**) |
| `src/builders/pseudoxml.rs` | `sphinx.builders.xml.PseudoXMLBuilder` | `PseudoxmlBuilder` → `.pseudoxml`, over the pre-existing `docutilsrs::pseudo_xml` writer (**H7a**) |
| `src/builders/dirhtml.rs` | `sphinx.builders.dirhtml.DirectoryHTMLBuilder` | `DirhtmlBuilder`, a thin delegating wrapper over `HtmlBuilder::new_dir_style()` (**H7b**) |
| `src/builders/singlehtml.rs` | `sphinx.builders.singlehtml.SingleFileHTMLBuilder` | `SinglehtmlBuilder`, concatenates every document's fragment into one `index.html` (**H7b**) |
| `src/builders/gettext.rs` | `sphinx.builders.gettext.MessageCatalogBuilder` | `GettextBuilder` → `sphinx.pot`, extracting `Title`/`Subtitle`/`Paragraph` text (**H7c**) |
| `src/builders/changes.rs` | `sphinx.builders.changes.ChangesBuilder` | `ChangesBuilder` → `index.html`, scanning `versionadded`/`versionchanged`/`deprecated` directives (**H7d**, partial — Texinfo output remains partial) |
| `src/builders/linkcheck.rs` | `sphinx.builders.linkcheck` | `LinkcheckBuilder` — `linkcheck_ignore` / `linkcheck_anchors` / `linkcheck_anchors_ignore` / `linkcheck_allowed_redirects` / `linkcheck_timeout` / `linkcheck_retries` / `linkcheck_rate_limit_timeout` config (`LinkcheckConfig`), anchor (`#fragment`) existence checking, redirect classification (`working`/`redirected`/`broken`/`ignored`), HTTP 429 rate-limit backoff honoring `Retry-After`, via the shared `crate::http_client` backend (curl by default, optional in-process `reqwest`) |
| `src/theme.rs` | `sphinx.theming` | `ThemeRenderer` + embedded `sphinxdocrs_basic` theme (`LAYOUT_HTML`, `PAGE_HTML`, `THEME_CSS`) |
| `src/theme_static.rs` | `sphinx.builders.html` asset copy | `copy_theme_assets`, `render_templates` |
| `src/search.rs` | `sphinx.search` | `SearchIndex`, `split_words`, `feed`, `to_json` |
| `src/autodoc.rs` | `sphinx.ext.autodoc` | static extraction over `ruff_python_ast`; `AutodocError` |
| `src/source_analysis.rs`, `src/source_analysis/{rust,lean}.rs` | — (H14) | language-neutral `SourceDeclaration` / `AnalysisSnapshot` model, `RustdocJsonAnalyzer`, and `ArboriumLeanAnalyzer` |
| `src/source_docs.rs`, `src/source_docs/{lsp_backend,embedded_lsp}.rs` | — (H14 / LSP) | `SourceAnalysisSession`, `LspSnapshotProvider`, MXC/ai-sandbox protected LSP providers, embedded Python/Rust `textDocument/documentSymbol` stdio server, and `LspComparisonReport` |
| `src/bin/sphinx_source_port.rs` (`sphinx-source-status`) | — (H14 / LSP) | source-documentation status CLI, `--lsp-stdio <python\|rust\|lean>`, and `--compare-tests` API/test report generator |
| `src/intersphinx.rs` | `sphinx.ext.intersphinx`, `sphinx.util.inventory` | `fetch_inventories`, `InvCache`, `Inventory::loads` / `load_file`, `dumps` |
| `src/extensions/bibtex.rs`, `src/extensions/csl.rs` | `sphinxcontrib.bibtex` | BibLaTeX parser, canonical `ReferenceRecord`, citeproc cluster rendering, native citation roles/directives, JSON-LD/TeX export (**H15b/H15d**) |
| `src/extensions/linked_data.rs` | — (H15c) | Provider/provenance contract, local-file Oxigraph/OxiRS adapters, explicit predicate mapping, missing-field-only enrichment |
| `src/extensions/docindex.rs`, `src/application.rs` | DocIndex extension contribution API | Optional bibliography documents, source-page citation relationships, schema-v2 JSON and Schema.org/PROV-O/CiTO HDT triples (**H15e**) |
| `python/sphinxdocrs/bibtex.py`, `python/sphinxdocrs/plugins.py` | Python Sphinx adapter | Packaged `setup(app)`, parser-backed roles/directives, co-installable module, and `sphinxdocrs.equivalents` discovery (**H15d**, basic Python output only) |
| `src/scan.rs` | — | `scan_requirements`, `collect_packages` |
| `src/assets.rs` | — | SRI hashing + fetch/cache |
| `assets/quickstart/` | `sphinx/templates/quickstart/` | 4 vendored Jinja templates (`include_str!`) |
| `assets/apidoc/` | `sphinx/templates/apidoc/` | 3 vendored Jinja templates |
| `assets/autosummary/` | `sphinx/ext/autosummary/templates/autosummary/` | 3 vendored RST stub templates |

**Known packaging gap (`docutilsrs_plugins`):** the ADR 0005 resolver
module lives at `src/docutilsrs/python/docutilsrs_plugins.py` as a loose
file alongside `docutilsrs_hybrid.py`/`docutilsrs_pygments.py`, but
`docutilsrs`'s `[tool.maturin]` config has no `python-source`, so
`pip install`/`maturin develop` only installs the compiled extension
module — none of the three are importable from a real (non-monorepo)
install. Adding `python-source = "python"` was tried and rejected by
maturin: `maturin develop` fails with *"the python module at
`python/docutilsrs` does not exist"* — maturin's mixed-layout convention
requires `python-source` to contain a package directory named after
`module-name` (i.e. `python/docutilsrs/__init__.py`), not loose top-level
`.py` files. A real fix means restructuring these three modules into a
`docutilsrs` sub-package (e.g. `docutilsrs.plugins`, `docutilsrs.hybrid`,
`docutilsrs.pygments`) and updating every `import docutilsrs_plugins` /
`import docutilsrs_hybrid` call site (~10 files under `src/tests/` and
`src/sphinxdocrs/python/sphinxdocrs_hybrid.py`) — deferred as a separate,
explicitly-scoped task rather than attempted piecemeal here. Until then,
callers (native Rust code and tests alike) must put
`src/docutilsrs/python` on `sys.path` manually before importing these
modules, exactly as `src/tests/test_hybrid.py`'s `HYBRID_DIR` pattern
already does.

### Cargo features

| feature | purpose |
| --- | --- |
| `extension-module` | build as a PyO3 extension module (propagates to `docutilsrs`) |
| `syntax-highlighting` | syntax highlighting via `docutilsrs` (default) |
| `csl-citeproc` | CSL bibliography formatting via the pinned citeproc-rs revision |
| `linked-data-oxigraph` | optional local RDF enrichment via Oxigraph 0.5.13, without RocksDB |
| `linked-data-oxirs` | optional local RDF enrichment via OxiRS 0.4.1 |
| `test-parity` | cross-language parity tests (requires Python + upstream sphinx) |
| `test-parity-jsonbuilder` | full `sphinx-build -b json` parity (memory-intensive) |
| `test-build-extdocs` | build real external documentation trees |

---

## 6. Upstream test triage

Tagged from `src/sphinx/tests/`. The API and test-function counts below are
the historical 2026-10-24 LSP comparison, not live coverage data; regenerate
them with `sphinx-source-status --compare-tests` before using the counts for
prioritization (see [SPHINX_LSP_API_TEST_COMPARISON.md](SPHINX_LSP_API_TEST_COMPARISON.md)).

| test file / group | subsystem | tier | sphinx API (`fn`/`cls`) | sphinxdocrs API (`fn`/`type`) | sphinx test fns | sphinxdocrs test fns | status |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| `test_errors.py` | errors | P1 | 7 / 13 | 40 / 22 | 2 | 14 | **mirrored** — `tests/test_sphinxdocrs_errors.py` + `error_log.rs` inline tests |
| `test_events.py` | events | P1 | 37 / 2 | 19 / 11 | 3 | 26 | **mirrored** — `tests/test_sphinxdocrs_events.py`, `tests/events_app.rs` |
| `test_project.py` | project | P1 | 5 / 1 | 10 / 4 | 7 | 14 | **mirrored** — `tests/test_sphinxdocrs_project{,_discover}.py` + inline tests |
| `test_addnodes.py` | addnodes | P1 | 17 / 51 | 10 / 46 | 1 | 45 | **mirrored** — `tests/addnodes.rs` + inline tests |
| *(no upstream file)*, `test_extensions/` | extension & registry | P2 | 43 / 2 | 97 / 31 | 82 | 141 | **done** — `tests/registry.rs`, `tests/scan_requirements.rs`, `tests/test_sphinxdocrs_extension.py`, `tests/test_sphinxdocrs_hybrid.py`, `app_facade.rs` inline tests |
| `test_config/` | config | P2 | 48 / 4 | 87 / 13 | 53 | 65 | **mirrored** — `tests/config.rs` + `config.rs` inline tests |
| `test_versioning.py` | versioning | P2 | 6 / 1 | 9 / 1 | 10 | 52 | **partial** — algorithms are covered by `tests/versioning.rs`; port an environment-level first-read/reread/persistence fixture for H8e |
| `test_util/` | util | P2 | 502 / 89 | 135 / 23 | 191 | 266 | **mirrored** — `tests/util_rst_osutil.rs`, `tests/util_extra.rs`, `tests/assets.rs`, `tests/test_sphinxdocrs_util_{console,matching}.py` + inline tests |
| `test_intl/` | intl / locale | P3 | 26 / 1 | 57 / 14 | 68 | 83 | **mirrored** — `tests/locale.rs`, `tests/intl.rs` + inline unit tests; Sphinx read/build translation lifecycle and catalog writer parity still need an explicit integration gate |
| `test_quickstart.py` | quickstart | C1 | 20 / 2 | 34 / 14 | 10 | 52 | **mirrored** — `tests/quickstart.rs`, `tests/quickstart_cli.rs` + inline tests |
| `test_extensions/test_ext_apidoc.py` | apidoc | C3 | 24 / 2 | 42 / 14 | 28 | 37 | **mirrored** — `tests/apidoc.rs` + `apidoc/generate.rs` inline tests |
| `test_ext_autosummary/` | autogen + autosummary rendering | C4/P3 | 50 / 10 | 21 / 7 | 30 | 56* | **partial** — native stub generation is covered by `tests/autogen.rs`; entry resolution/rendering has one focused regression in `tests/domains_py.rs::autosummary_entries_link_registered_python_objects`. Port the remaining upstream summary, import, member-selection, and template cases |
| `test_command_line.py`, `test__cli/` | build & cli | C2/P3 | 51 / 2 | 66 / 33 | 12 | 116 | **partial** — `tests/build.rs`, `tests/cli_bins.rs`, `tests/cli_tests/test_sphinx_cli.py`; arg/make-mode native |
| `test_application.py` | application | P3 | 85 / 2 | 17 / 10 | 8 | 44 | **partial** — `tests/application.rs` + `application.rs` inline tests |
| `test_builders/`, `test_writers/` | builders & writers | P3 | 1,323 / 82 | 219 / 67 | 309 | 401 | **partial** — `tests/builders*.rs`, `tests/linkcheck_wiremock.rs`, `tests/myst_bridge.rs`, `tests/otherdocs.rs`, `tests/parity.rs`, `tests/snapshot.rs` + inline builder tests; add `tests/builders_help.rs` for planned H7f metadata writers |
| `test_environment/` | environment & toctree | P3 | 132 / 12 | 113 / 11 | 28 | 198 | **mirrored** ✅ — `tests/environment.rs`, `tests/toctree.rs`, `tests/genindex.rs`, `tests/incremental.rs` + inline tests |
| `test_roles.py`, `test_directives/`, `test_markup/` | roles & directives | P3 | 81 / 44 | 7 / 5 | 98 | 46 | **partial** — `tests/roles.rs` + `roles.rs` inline tests (directive/role parser dispatch also covered in `docutilsrs`) |
| `test_domains/` | domains & source_docs (LSP/H14) | P3 | 1,431 / 255 | 331 / 116 | 209 | 192* | **partial** — `std`/`rst`/`py`/`js` plus structural pending-xref resolution and cached intersphinx cases are covered by native suites; Rust/Lean source docs have H14 fixtures. Extend `tests/domains_c_cpp.rs` with the full C/C++ grammar from `test_domain_c.py` and `test_domain_cpp.py` under H3f, then close their strict H11 page gaps |
| `test_theming/` | theming | P3 | 26 / 3 | 70 / 32 | 16 | 52 | **mirrored** — inline `theme.rs`/`theme_render.rs`/`theme_static.rs` unit tests + `tests/builders.rs` and `tests/otherdocs.rs` |
| `test_search.py` | search & stemming | P3 | 80 / 26 | 43 / 9 | 15 | 33 | **done** — `tests/stemmer_parity.rs` (**H1f**), `tests/search_objects.rs` (**H3d**) + `search.rs`/`stemmer.rs` inline tests |
| `test_ext_autodoc/`, `test_pycode/` | autodoc & pycode | P3 | 420 / 59 | 99 / 37 | 262 | 47 | **partial** — `tests/autodoc_cli.rs` + `autodoc.rs`/`autodoc_runtime.rs` inline tests (**H9**, **H14**); `test_pycode` behavior maps to the native autodoc/static-analysis contract, not a separate keep-Python module |
| `test_ext_intersphinx/`, `test_util_inventory.py` | intersphinx | P3 | 44 / 6 | 18 / 6 | 34 | 35 | **partial** — inventory parsing/cache and selected cached-xref fallback are covered by `tests/intersphinx.rs` and `environment.rs`; port missing-reference event, domain, and cache-warning parity cases |
| `test_highlighting.py`, `test_transforms/`, other `test_ext_*` | highlighting, transforms & other ext | P3 | 364 / 82 | 10 / 0 | 91 | 1 | **partial / keep-python** — highlighting via `docutilsrs`/`pygmentsrs`; other `test_ext_*` run against vendored sphinx |
| `js/` | search JS | — | — | — | — | — | external |

`*` The Rust test-function counts are stale because of changes after the
2026-10-24 report, including the Dec 8 autosummary regression. Recompute the
comparison rather than editing only the affected count.

---

## 7. Rust-side test suites

The test-function counts below are from the historical 2026-10-24 LSP
snapshot; they are not current totals. Regenerate the API/test comparison
before using counts as a progress metric.

| suite | test fns (LSP) | scope |
| --- | ---: | --- |
| lib (inline `#[cfg(test)]`) | 1,189 | 60+ source files carry inline unit tests (validators, arg parsing, generators, builders, registry, versioning, util modules, autodoc, theme_render, environment, source_docs, LSP backend, embedded LSP) |
| `tests/quickstart.rs`, `tests/quickstart_cli.rs` | 35 | validators (`#[case]` tables), parser flags, `valid_dir`, tree-layout snapshots, `conf.py` snapshot, LF/CRLF assertions, scripted-terminal `ask_user`, help-text snapshot |
| `tests/build.rs`, `tests/cli_bins.rs` | 53 | `jobs_argument`, `parse_confdir`, `parse_doctreedir`, `validate_filenames`, `parse_confoverrides`, `parse_color`, `build_clean` safety, `run_generic_build`, dispatch, `BUILDERS` completeness, CLI binary smoke tests, help snapshot |
| `tests/apidoc.rs` | 17 | parser flags, `is_initpy`, `module_join`, `is_excluded`, `recurse_tree` variants, Rust/Lean source entry points, module/TOC/help snapshots |
| `tests/autodoc_cli.rs` | 3 | `sphinx-autodoc-rs` CLI Rust/Lean directive rendering and backend error context |
| `tests/autogen.rs` | 28 | parser flags, `find_autosummary_in_lines` / `_in_files`, `infer_obj_type`, `split_fqn`, `generate_stub(s)`, stub-content snapshots |
| `tests/registry.rs` | 36 | source suffix/parser, transforms, CSS/JS/static, LaTeX packages, HTML themes, builder/domain/translator/math-renderer registration |
| `tests/versioning.rs` | 25 | `levenshtein_distance`, `get_ratio`, `add_uids`, all 7 `merge_doctrees` upstream fixtures |
| `tests/config.rs` | 39 | defaults, raw + CLI overrides, `add`/`set`/`contains`/`iter`/`filter`, alias sync, coercion |
| `tests/addnodes.rs` | 29 | `SIG_ELEMENTS` exact set, `desc_sig_*` classes, `Translatable`, `astext` behaviours |
| `tests/environment.rs`, `tests/incremental.rs` | 76 | construction, `default_settings`, config-status labels, doc-read / title / dependency tracking, incremental rebuild & persistence |
| `tests/domains_std.rs` | 26 | **H3a**/**H5b**/**H5c**: label registration (w/wo attached section), `:ref:` (named + explicit-title + undefined-label warning), `:doc:` (relative/absolute/unknown), glossary `:term:` (case-insensitive + missing-term warning), stale-entry clearing on re-read, virtual `genindex`/`modindex`/`search` label seeding |
| `tests/domains_rst.rs` | 8 | **H3c**: `rst:directive`/`rst:role` object registration and `:rst:dir:`/`:rst:role:` xref resolution across documents, unresolved-target warning |
| `tests/domains_py.rs` | 11 | **H3b**: `py:module`/`function`/`class`/`method` registration with nesting, `:py:func:`/`:py:meth:` xref resolution incl. `~`-shortening, unresolved-target warning, stale-entry clearing on re-read |
| `tests/domains_js.rs` | 8 | **H3e**: `js:module`/`function`/`class`/`method` registration with nesting, `:js:func:` xref resolution, unresolved-target warning |
| `tests/domains_c_cpp.rs` | — | **H3f** selected native C/C++ object/xref cases; extend with upstream declaration grammar, diagnostics, intersphinx, and rendered-signature fixtures |
| `tests/toctree.rs` | 8 | **H5d**: nested toctree resolution via `read_all`, docname-not-in-any-toctree cross-check against `check_consistency`, `:numbered:` chapter-number assignment order |
| `tests/genindex.rs` | 11 | **H5e**: `.. index::`-driven genindex grouping/sorting, `py-modindex` module grouping, stale-entry clearing on re-read |
| `tests/search_objects.rs`, `tests/stemmer_parity.rs` | 12 | **H1f**/**H3d**: Snowball stemmer parity, `domain_objects()` aggregation across domains, `SearchIndex`'s `objects`/`objtypes`/`objnames`/`indexentries` populated end-to-end |
| `tests/builders.rs`, `tests/builders_json.rs`, `tests/builders_source_suffix.rs` | 53 | `Builder` trait contract, `get_target_uri`, `build_doc` HTML5 structure, `build_all` variants, `.fjson` output, multi-suffix discovery |
| `tests/builders_text.rs`, `tests/builders_xml.rs`, `tests/builders_pseudoxml.rs` | 16 | **H7a**: multi-doc/subdirectory `build_all` for each builder, XML well-formedness + entity-escaping, byte-identical parity for `pseudoxml`, `get_target_uri` parity |
| `tests/builders_dirhtml.rs`, `tests/builders_singlehtml.rs` | 11 | **H7b**: `dirhtml` vs. flat `HtmlBuilder` pipeline-reuse comparison, `SphinxApp::build()` dispatch, `singlehtml` multi-document merge |
| `tests/builders_gettext.rs` | 7 | **H7c**: multi-document `.pot` aggregation and compact/non-compact catalog emission, `SphinxApp::build()` dispatch |
| `tests/builders_changes.rs`, `tests/builders_epub.rs`, `tests/builders_texinfo.rs` | 14 | **H7d**: `changes` version-change scanning + frameset report, `epub` OPF/nav/ncx packaging, `texinfo` output and dispatch |
| `tests/linkcheck_wiremock.rs` | 12 | **H1b**: `wiremock`-backed HTTP status, redirect, anchor, rate-limit, and retry checks |
| `tests/myst_bridge.rs` | 9 | **H13**: mixed `.rst`/`.md` discovery, `myst-md-rs` doctree persistence, single-/two-phase HTML parity, and diagnostics |
| `tests/application.rs` | 29 | `NATIVE_BUILDERS`, path validation, constructor fields, `build()` HTML output, config defaults/overrides |
| `tests/events_app.rs` | 13 | **H4**: core event emission order, `source-read`/`doctree-read` pairing, extension auto-loading, ADR-0005 Rust equivalent resolution, `needs_extensions` |
| `tests/roles.rs` | 35 | docrole table completeness, `format_rfc_target`, `parse_emphasized_literal` |
| `tests/locale.rs`, `tests/intl.rs` | 50 | `.po` parsing, translator registry, catalog discovery, `docname_to_domain`, date-format mapping |
| `tests/util_rst_osutil.rs`, `tests/util_extra.rs` | 123 | full `sphinx.util` mirrors |
| `tests/assets.rs` | 17 | SRI hashing + fetch/cache |
| `tests/scan_requirements.rs` | 25 | `conf.py` extension → package scanning |
| `tests/intersphinx.rs` | 13 | **H1a**: `objects.inv` v1/v2 parsing, `$`-anchor expansion, dump→load round trip |
| `tests/snapshot.rs` | 5 | misc rendered-string snapshots |
| `tests/parity.rs` | 5 | cross-language harness, gated by `--features test-parity`; skips gracefully without Python |
| `tests/otherdocs.rs` | 4 | real external doc-tree builds, gated by `--features test-build-extdocs` |
| `src/tests/test_sphinx*.py` | 83 | Python-side PyO3 bridge tests (`errors`, `events`, `extension`, `hybrid`, `project`, `util_console`, `util_matching`, `cli`) |

Snapshot conventions: rendered strings (`conf_py_snapshot`,
`*_help_snapshot`) and generated trees
(`quickstart_tree_snapshot@<case>.snap`, via
`insta::with_settings!({snapshot_suffix => …})`). Tree manifests store
sorted relative paths, not hashes, to avoid template-timestamp churn;
newline correctness is asserted separately at byte level.

Run the parity suite with:

```
cargo test -p sphinxdocrs --features test-parity --test parity
```

---

## 8. Completed milestones (C / G / P phases)

| id | milestone | outcome |
| --- | --- | --- |
| **C1.0–C1.2** | quickstart | `cli::io` traits + vendored templates; validators, `do_prompt`, parser; `generate` / `ask_user` / `valid_dir`; native by default |
| **C2.1–C2.2** | build args + make mode | full parser, `_parse_*`, `jobs_argument`; `build_clean` / `build_help` / `run_generic_build` / `BUILDERS` via the injected `Runner` |
| **C2.3 / C3.3 / C4.3** | parity harness | `tests/parity.rs`; `quickstart_parity_flat` + `apidoc_parity_basic` green vs Python 9.1.0 |
| **C2c** | native `-b` | `SphinxApp` wires config + registry + env + builders; `html`, `latex`, `man`, `linkcheck` native |
| **C3.1–C3.2** | apidoc | settings / templates / generate / parser; `--full` → `quickstart::generate` |
| **C4.1–C4.2** | autogen | scan, templates, parser, native stub generation |
| **G1** | util leaf fns | `copyfile`, `relpath`, `rmtree`, `prepend_prologue`, `append_epilogue` |
| **G2** | addnodes | full Sphinx node set |
| **G3** | full `Config` | promoted from the math-options subset to the full option registry |
| **G4 / G4a / G4b** | env + registry + versioning | `BuildEnvironment` skeleton, P3 registry methods, `apply_uid_transform` |
| **G5** (partial) | roles | pure-algorithm subset |
| **G7 / G8 / G9** | builders + app | html builder, `SphinxApp`, latex + man builders |
| **P2.1–P2.4** | registry, versioning, util | see §5 |

---

## 9. H-phase — plan to close the remaining deferred work

Everything still marked **partial** or **deferred** in §3 and §6 is
sequenced here. Ordering is by *dependency depth*, not by table row.

### 9.1 What actually blocks what

The original structural blocker was that `BuildEnvironment` had no doctree
store and `HtmlBuilder` parsed and wrote each document in one pass. **H2 is
now complete**: the environment has a persisted read phase, cross-document
toctree/domain data, and a write phase that consumes stored doctrees. The
remaining work is therefore no longer blocked on the pipeline itself. It is
clustered around richer directive/node fidelity, HTML-family output parity,
the remaining builders, highlighting, and the MyST fixture matrix. **H1** is
complete; the dependency graph below now describes follow-up relationships,
not unstarted prerequisites.

```mermaid
graph TD
    H1[H1: independent leaves] --> LEAF[six partial rows closed]
    H2[H2: read/write pipeline in env] --> H3[H3: domains]
    H2 --> H4[H4: events + extension loading]
    H2 --> H6[H6: theming + Jinja2]
    H2 --> H8[H8: incremental rebuild]
    H3 --> H5[H5: roles/directives + xref resolution]
    H5 --> H3d[H3d: search objects + indices]
    H5 --> H9[H9: autodoc runtime bridge]
    H6 --> H7[H7: remaining builders/writers]
    H3 --> H10[H10: highlighting via pygmentsrs]
    H7 --> H11[H11: parity matrix over -b]
    H5 --> H11
    H2 --> H13[H13: MyST Markdown -> doctree -> native HTML]
    H5 --> H13
    H11 --> H13
```

### Tier H1 — independent leaves (start immediately, parallelizable)

No new subsystem needed; each item closes a named gap on its own.

| id | task | files | closes | gate |
| --- | --- | --- | --- | --- |
| **H1a** | ✅ Parse `objects.inv` payloads: zlib-inflate the body, decode `name domain:role priority uri dispname` lines, expose an `Inventory` lookup type plus a `dumps` writer. (Cross-ref *resolution* is **H5c**; this landed the data structure + codec only.) | `intersphinx.rs` | `intersphinx` parsing → **mirrored** | `tests/intersphinx.rs`: v1/v2 payloads, malformed-header errors, `$`-anchor expansion, case-only `std:label` ambiguities, dump→load round trip, and a byte-identical parity check against `InventoryFile.loads` |
| **H1b** | ✅ Complete `LinkcheckBuilder`: `linkcheck_ignore` / `linkcheck_anchors` / `linkcheck_allowed_redirects` config, anchor (`#fragment`) checking, redirect classification (`working` / `redirected` / `broken` / `ignored`), rate-limit backoff, `output.json` + `output.txt` emission. Also introduced `crate::http_client`, a shared HTTP backend (curl by default; optional in-process `reqwest` behind the `http-reqwest` Cargo feature, selected at runtime via `SPHINXDOCRS_HTTP_CLIENT=reqwest`) used by both `linkcheck` and `intersphinx` | `builders/linkcheck.rs`, `http_client.rs`, `intersphinx.rs`, `config.rs` | linkcheck → **done** | `tests/linkcheck_wiremock.rs`: `wiremock`-backed case per status class (working/broken/redirected/ignored/anchor-found/anchor-missing/rate-limited), run against both backends |
| **H1c** | ✅ `write_mo` + `encode_mo` / `decode_mo` (GNU MO codec, empty hash table) and `babel_format_date` / `format_date` (CLDR subset over `DATE_FORMAT_MAPPINGS`, `SOURCE_DATE_EPOCH` aware); `tr` / `tr_console` now walk `CATALOG_LOOKUP_ORDER` | `intl.rs`, `locale.rs` | `intl` → **done** | round-trip `.po` → `.mo` → read-back; `today_fmt` cases from `test_util_i18n.py` |
| **H1d** | ✅ `util.rst.default_role` — RAII guard over the docutils role registry exposed by `docutilsrs` (`roles.rs`), wired into the parser's `default-role` directive | `util_rst.rs`, `docutilsrs/roles.rs`, `docutilsrs/parser.rs` | `test_util/` → **done** (last gap closed) | `tests/util_rst_osutil.rs` |
| **H1e** | ✅ Dispatch `JsonBuilder` from `SphinxApp`: `NATIVE_BUILDER_CLASSES` pair table + `build()` match arm | `application.rs` | builders json → **done** | extend `tests/application.rs` + `tests/builders_json.rs`; enable `test-parity-jsonbuilder` in CI |
| **H1f** | ✅ Snowball stemming for all 15 `sphinx.search` languages via the `rust_stemmers` crate behind a `search-stemming` feature (default-on), plus a `ParityOverrides` config mechanism (`search_stemming_overrides`) to pin any word where `rust_stemmers` and `snowballstemmer` diverge | `stemmer.rs`, `search.rs` | removes the search stemming gap | `tests/stemmer_parity.rs` (fixture + `test-parity`-gated live diff vs `snowballstemmer`) |

**Exit:** the `intl`, linkcheck, json and `util_*` rows in §3 flip to
**done**; `intersphinx` parsing becomes testable standalone.

### Tier H2 — read/write pipeline (the unblocking milestone) ✅

| id | task | detail |
| --- | --- | --- |
| **H2a** ✅ | `BuildEnvironment::find_files(config)` | folds `Project::discover` into `BuildEnvironment::find_files`; populates `project.docnames` + `project.docname_to_path`; honours `exclude_patterns` / `include_patterns` (new `SphinxConfig::include_patterns()` accessor, default `["**"]`) plus `PROJECT_EXCLUDE_PATHS` |
| **H2b** ✅ | Doctree store | `BuildEnvironment::parse_doc(docname) -> Doctree` via `docutilsrs::parse_rst_with_source`; `store_doctree` / `get_doctree` / `has_stored_doctree` persist to `doctreedir/<docname>.doctree` using a new `Doctree::to_bytes`/`from_bytes` serde-json codec (`docutilsrs::doctree`) |
| **H2c** ✅ | Read phase | `BuildEnvironment::read_all()`: for every discovered doc — parse, extract + record the promoted title, scan `.. toctree::` / `.. include::` directives and call `note_toctree` / `note_dependency`, `store_doctree`, `record_doc_read`. **Accepted deviation:** toctree/include scanning uses a text-level heuristic (`scan_toctree_entries` / `scan_include_entries`) since `docutilsrs`'s parser has no structural toctree node yet — real AST-based scanning deferred to **H3a** (domains). **Open H8e:** `apply_uid_transform` is not invoked here; `docutilsrs::doctree::Node` has no `uid` field / `VersionableNode` impl |
| **H2d** ✅ | Write phase | `Builder` trait gained `write_doc(docname, doctree, outdir)` (default: not-implemented error); `HtmlBuilder` overrides it via `build_doc_themed_from_tree` and `build_all` now prefers `env.get_and_resolve_doctree(docname)` when available, falling back to parsing from source otherwise (byte-identical output either way, confirmed by `build_all_two_phase_matches_single_phase_output` and `build_all_prefers_stored_doctree_over_reparsing_source`). `SphinxApp::build` is now `&mut self` and calls a new `SphinxApp::read()` (→ `env.find_files()` + `env.read_all()`) at the top |
| **H2e** ✅ | `get_and_resolve_doctree` | currently delegates to `get_doctree`; builders perform supported reference resolution before rendering through H5's `resolve_xref_nodes`. The API does not yet own all post-read transforms. UID versioning remains open under **H8e** |
| **H2f** ✅ | `check_consistency` | returns `"{docname}: document isn't included in any toctree"` for every discovered doc outside `root_doc` and the union of `toctree_includes`, mirroring upstream message text |

**Gate:** ✅ met — `tests/environment.rs` grew a new H2 read-phase test
group (`find_files`, `doc2path`, doctree store round trip,
`get_and_resolve_doctree`, `read_all`, `note_toctree`/dependencies,
`check_consistency`); `tests/builders.rs` gained two-phase parity tests
that run `find_files()` + `read_all()` before `build_all()` and assert
**byte-identical HTML** vs. the legacy single-phase path, plus a test
proving `build_all` renders the stored doctree rather than re-parsing.
The full existing `sphinxdocrs`/`docutilsrs` suites (`cargo test`) and
`cargo clippy --all-targets -- -D warnings` are clean.

**Closes:** the H2 read/store/write pipeline. Domain registration and
supported xref resolution landed later under H3/H5; UID-based doctree
versioning remains open under H8e. **Unblocks:** H3, H4, H6, H7, H8.

### Tier H3 — domains


Port in payoff order. Each domain is a `Domain` impl plus its object
types, directives, roles, and index.

| id | domain | notes |
| --- | --- | --- |
| **H3a** | ✅ `std` | labels/anonlabels (`:ref:`/`:numref:`/`:keyword:`), `:doc:`, `.. program::` / `:option:` (`progoptions`), glossary terms (`:term:`), and generated `genindex`/`py-modindex`/`search` pages (**H5e**/**H6**). **Deferred**: `:token:`/`.. productionlist::` resolution and `numfig`-aware `:numref:` title formatting (→ **H5d**) |
| **H3b** | ✅ `py` | `py:module`/`currentmodule`/`currentclass`/`function`/`class`/`method`/`classmethod`/`staticmethod`/`attribute`/`property`/`data`/`exception` object registration with indentation-tracked module/class nesting; `:py:func:`/`class`/`meth`/`classmethod`/`staticmethod`/`attr`/`data`/`exc`/`mod`/`obj` xref resolution incl. `~`-shortening and a leading-`.` relative-suffix lookup. Signatures are parsed with `ruff_python_parser` (`domains/py_sig.rs`), not hand-rolled paren splitting. Selected canonical type aliases and typed parameter docfields resolve through inventories (**H11.2e**); overload sets in `PyDomain::objects`, broader AST type-hint cross-linking, and multi-module index merge semantics (`modindex_common_prefix`/`merge_domaindata`) remain deferred |
| **H3c** | ✅ `rst` | `rst:directive` / `rst:directive:option` / `rst:role` object descriptions + xref resolution; nested directive-option aliases register under qualified owner names and resolve through `:rst:dir:` |
| **H3d** | ✅ search objects | `BuildEnvironment::domain_objects()` aggregates every domain's `get_objects()`; `search.rs`'s `objects`/`objtypes`/`objnames` now mirror `IndexBuilder.get_objects`'s schema (prefix-grouped `[docindex, typeindex, priority, shortanchor, name]` tuples), and `indexentries` is populated from a new `.. index::` scanner (`domains/scan.rs::scan_index_entries`, `env.indexentries`). **Accepted deviation**: every object is treated as default priority (`0`) since `ObjectEntry` doesn't carry per-object priority, and `objnames`' human-readable type name is just the raw `objtype` string rather than a localized display name |
| **H3e** | ✅ `js` | `js:module`/`function`/`class`/`method`/`attribute`/`data`, reusing the same nesting scanner as `py` but with a manual (non-`ruff`) paren-balance signature splitter (`domains/js_domain.rs`) since JS isn't Python; `:js:func:`/`class`/`meth`/`attr`/`data`/`mod` xref resolution. No `currentclass`-equivalent directive, matching upstream's smaller `js` domain surface. **Deferred**: destructured/default-value parameter rendering beyond raw text passthrough and JSDoc `@param` annotations |
| **H3f** | ⚠ **partial; native port active** | `c_domain.rs`, `cpp_domain.rs`, and environment alias/xref paths cover selected objects and references. The C/C++ reference pages now have 100% visible-text, link, and anchor overlap, but the upstream grammar/test matrices remain incomplete; no Python-domain fallback counts as native H3f completion |
| **H3g** | ✅ (**H14**) `rust` | `RustDomain` implemented in `domains/source_domain.rs` backed by `RustdocJsonAnalyzer` (**H14c/H14f**). **Boundary**: rustdoc JSON must match the pinned `rustdoc-types` schema, and generated `rust:*` entry points are the supported automatic integration path |
| **H3h** | ✅ (**H14**) `lean` | `LeanDomain` implemented in `domains/source_domain.rs` backed by `ArboriumLeanAnalyzer` (**H14d/H14f**). **Boundary**: extraction is syntax-level; elaboration-only semantics and Lake/LeanArchitect/`doc-gen4` follow-ups live in `lean-blueprint-rust-port-plan.md` |

#### H3f native C/C++ domain port

Replace the previous keep-Python decision with a staged native parser and
domain implementation. `c_domain.rs` and `cpp_domain.rs` remain the native
owners; use upstream Sphinx only as the test oracle. Do not satisfy the native
builder gate by silently delegating C/C++ documents to Python or by treating
unknown declarations as successful text scans.

1. **Freeze the contracts and fixture map.** Port grammar and object
   expectations from `src/sphinx/tests/test_domains/test_domain_c.py` and
   `test_domain_cpp.py` into `tests/domains_c_cpp.rs`. Keep AST/signature
   parsing fixtures separate from BuildEnvironment and rendered-output tests.
2. **Finish C declarations.** Cover fundamentals, expressions, types,
   macros, members, functions, nested names, structs/unions/enums,
   anonymous declarations, initializers, attributes, and C-specific roles.
   Preserve canonical names, target IDs, overload/duplicate diagnostics,
   source order, and signature text.
3. **Finish C++ declarations.** Add structured parsing for qualified and
   nested names, type/class/concept/member/function declarations, overloads,
   operators, templates and template arguments, placeholder types,
   requires-clauses, initializers, and attributes. Keep parsing/tokenization
   independent from xref resolution; do not extend the existing line scanner
   to approximate nested C++ grammar.
4. **Wire domain behavior.** Register and clear declarations on reread;
   implement object lookup, ambiguity and duplicate handling, roles and
   cross-references, intersphinx fallback, indexes/search metadata, and
   deterministic HTML/text signature rendering.
5. **Close parity incrementally.** Add feature-gated Python/Rust fixture
   comparisons for doctree/object records and rendered signatures, then
   close the `usage/domains/c.html` and `usage/domains/cpp.html` gaps through
   H11. Do not relax semantic thresholds or page coverage.

**Landed slice (2026-12-08):** shared signature helpers now find balanced
function parameter lists, split nested/template/quoted commas, extract named
indirect declarators, preserve C++ call, conversion, and symbol operator
names through registration/reference matching, and shorten qualified operator
names correctly in alias signatures. The focused regressions are
`c_and_cpp_function_pointer_parameters_register_all_parameter_targets`,
`cpp_call_operator_names_match_upstream_and_resolve_with_either_paren_form`,
`cpp_conversion_and_symbol_operators_register_and_resolve_natively`,
`cpp_literal_and_three_way_operators_keep_canonical_names`,
`cpp_alias_for_qualified_call_operator_uses_local_signature_and_anchor`, and
`cpp_operator_lookup_fixture_matches_upstream_resolution` (ported from the
upstream operator-lookup fixture). The
`c_namespace_lookup_fixture_resolves_local_names` test ports
`test_domain_c_build_ns_lookup`. C++ class-template registration now keeps the
full template name, registers named packs and pointer-to-member template
parameters, handles defaulted parameters and base clauses, and skips
invented names for unnamed packs and unnamed pointer-to-member parameters.
The integration case is `cpp_template_packs_register_only_declared_parameter_names`;
`domains::signature::cpp_template_parameter_names_follow_named_declarators`
ports the upstream `test_domain_cpp_template_parameters_is_pack` declarator
table and verifies which declarations actually have names. Shared helper
unit cases remain in `domains::signature`. These slices do not complete
either declaration grammar.

`cpp_function_templates_register_type_and_template_template_parameters`
covers function-template parameters, including a nested template-template
parameter, in domain registration and xref resolution; continue adding the
upstream template/constraint cases rather than considering template grammar
complete.
`cpp_template_argument_expression_table_matches_upstream` ports the dependent
`typename func<F, B, G != 1>::type` argument from
`breathe-doc/breathe#218` and the `enable_if_not_array_t` alias from
`sphinx-doc/sphinx#3542` in
`test_domain_cpp_ast_template_args`; it checks canonical IDs and resolved
function/type references.

`cpp_requires_clause_functions_register_and_resolve` ports the function
registration and xref portion of `test_domain_cpp_ast_requires_clauses` for
leading/trailing and nested logical clauses, including exact Itanium IDs for
the basic function cases. `cpp_requires_clause_nonfunction_ids_match_upstream`
ports constrained alias, class, union, and member IDs from the same upstream
matrix. `cpp_template_template_parameter_requires_clause_id_matches_upstream`
and `cpp_multiple_constrained_template_heads_keep_canonical_id` cover the
remaining template-template and multi-header cases; together these fixtures
port all cases in `test_domain_cpp_ast_requires_clauses`.
`cpp_template_domain_merge_preserves_parameters_and_resolves_xrefs` ports
filtered C++ domain-data merging from
`test_domain_cpp_normalize_unspecialized_template_args`; it preserves both
specialized and unspecialized nested names and template parameters. The Rust
domain still uses flat maps, so upstream's hierarchical symbol-tree dump is
not represented.

`cpp_member_arrays_and_bit_fields_register_the_declared_names` ports
`test_domain_cpp_ast_member_definitions` cases for const-reference members,
nested template and qualified array types, pointer qualifiers, `extern`,
`thread_local`, `inline`, `constinit`, arrays, and bit-fields. It checks
canonical names/IDs and renders `thread_local extern` in upstream order as
`extern thread_local`.
`cpp_bit_field_widths_with_compact_syntax_register_member_names` and
`extracts_bit_field_names_with_compact_and_initialized_widths` add compact,
braced, and expression-width variants from the same upstream matrix.
`cpp_member_ids_keep_initialized_bit_field_names` and the scoped anchor
assertions verify that those declarations receive canonical v2 IDs; concept
template-introduction detection now validates the prefix and parameter names
so initializer braces do not trigger a fallback ID.
`cpp_member_declarations_with_semicolons_keep_canonical_names` ports the
semicolon pass from `test_domain_cpp_ast_member_definitions`; trailing
terminators are removed before member lookup and canonical ID generation.
`cpp_semicolon_fixture_registers_all_declaration_kinds` ports the upstream
`test_domain_cpp_build_semicolon` fixture across all supported C++ declaration
directives and asserts none produces a diagnostic.

The `cpp_template_parameter_qualification_fixture_keeps_unknown_targets_unresolved`
test ports the known-good versus unknown qualified template-parameter
references from `test_domain_cpp_build_warn_template_param_qualified_name`.
It verifies unresolved targets remain unresolved; matching upstream
nitpicky-warning emission is still owned by the H5 diagnostic work.

The `cpp_function_parentheses_setting_controls_implicit_titles` regression
ports the function and call-operator title behavior from
`test_domain_cpp_build_with_add_function_parentheses_is_True/False` for both
`:cpp:func:` and `:cpp:any:` references, including explicit-title preservation.
The native C++ resolver now applies `add_function_parentheses` when building
implicit function titles and handles the extra call-operator parentheses
without altering a function's canonical target.
`cpp_function_signature_xrefs_keep_return_type_in_visible_title` preserves
the complete target title, including its return type, when a `cpp:func` target
is itself a full signature; it also ports full-signature matching through
`:cpp:any:` while leaving arbitrary `cpp:any` overload lookup unchanged.
`cpp_function_xref_parser_accepts_name_and_return_type_forms` ports the bare,
parenthesized, and return-typed function targets from
`test_domain_cpp_ast_xref_parsing`.
`cpp_xref_consistency_fixture_matches_upstream_role_class_contracts` ports
`test_domain_cpp_build_xref_consistency`, checking resolved `any` and
`cpp:any` code classes, `cpp:expr`/`cpp:texpr` root classes, and shared
reference classes. Resolved XRefRole-style inline wrappers are excluded from
the unresolved-reference test helper.
`cpp_anonymous_member_xrefs_resolve_with_and_without_scope` also checks the
visible title for an internal anonymous union name, displaying
`[anonymous]` rather than the implementation marker.

`cpp_cv_and_ref_qualified_function_ids_match_upstream` ports the v2-ID cases
from `test_domain_cpp_ast_function_definitions` for volatile/const member
functions and lvalue/rvalue ref qualifiers. The ID generator now emits the
canonical `N`, `V`, `K`, `R`, and `O` qualifier sequence, including the nested
name terminator for unqualified member functions.
`cpp_fundamental_parameter_type_ids_match_upstream` ports the distinct v2
encodings for `wchar_t`, `char8_t`, `char16_t`, `char32_t`, and
`std::nullptr_t` from `test_domain_cpp_ast_fundamental_types`.
`cpp_fundamental_type_id_matrix_matches_upstream` ports the full upstream
fundamental-type ID table and all token-order permutations for multi-word
types. It verifies `std::nullptr_t` is encoded as the qualified name
`NSt9nullptr_tE`, not the fundamental-type code `Dn`.
`cpp_type_definition_matrix_matches_upstream` ports the typedef, using-alias,
pointer/reference/array, nested-template, `std::function`, callback-pointer,
visibility, and absolute-scope name cases from
`test_domain_cpp_ast_type_definitions`; leading `::` is stripped before
canonical name encoding.
`cpp_global_scope_nested_names_match_upstream` ports class and function
parameter cases from `test_domain_cpp_ast_nested_name`, including absolute
`::A` and `::A::B` names.
`cpp_class_definition_matrix_registers_canonical_names` ports class access,
`final`, nested-name, and base-specifier declarations from
`test_domain_cpp_ast_class_definitions`, checking each canonical anchor and
the normalized `virtual private` signature.
`cpp_placeholder_type_parameters_match_upstream` ports all five cases from
`test_domain_cpp_ast_placeholder_types`, including constrained `auto`,
`decltype(auto)`, const references, and whitespace normalization.
`cpp_template_array_bound_expressions_match_upstream` ports selected C++ v2
IDs from `test_domain_cpp_ast_expressions` for type spellings, `nullptr` and
boolean values, integer/floating suffixes and separators, character/string and
user-defined literals, postfix/member and unary expressions, `sizeof`/
`noexcept`, casts, new/delete, arithmetic/logical/bitwise/comparison/shift
operators, assignments, comma expressions, folds, and `typeid`, encoded as
array bounds. The native encoder emits exact v2 IDs for primary and suffixed
integer/floating literals, escaped character and string literals, UDLs,
`nullptr`/booleans, names, parentheses, arithmetic and logical/bitwise/
comparison/shift/pointer-to-member operators, prefix unary and postfix
increment/decrement, calls/subscripts/member access, `sizeof`/`alignof`/
`noexcept`, basic C-style and named casts, new/delete with array and
initializer-list forms, `typeid`, assignments, comma expressions, conditional
expressions, and the fixture's pack-expansion call. The upstream AST
stringification/display checks, fold-expression v3/v4 IDs, nested template
expression IDs such as `A<1>::value` remain open.
`cpp_function_parameter_pointer_cv_ids_match_upstream` ports pointer
`const`/`volatile` parameter IDs from the same upstream matrix, including
canonical pointer-level and pointee-level qualifier ordering.
`cpp_type_definition_matrix_matches_upstream` ports
`test_domain_cpp_ast_type_definitions` across qualified typedefs, pointer and
reference declarators, arrays, nested template types, `std::function` aliases,
`using` declarations, callback pointers, and globally qualified names. Leading
`::` is removed before canonical Itanium-name encoding.
`cpp_function_pointer_to_member_parameter_ids_match_upstream` ports data
pointer-to-member parameter IDs with `const`/`volatile` qualifiers and
globally qualified member classes from `test_domain_cpp_ast_function_definitions`.
`cpp_member_function_pointer_parameter_ids_match_upstream` adds named and
unnamed member-function-pointer parameters, including function cv/ref
qualifiers, from that same upstream function-definition matrix.
`cpp_function_type_template_arguments_match_upstream_ids` ports the
`std::shared_ptr<int(double)>` function-type template argument case from the
same matrix.
`cpp_function_pointer_parameter_ids_match_upstream` ports named function
pointers, function declarators, and a pointer-to-function-pointer return
shape, including nested pointer levels, from
`test_domain_cpp_ast_function_definitions`.
`docutilsrs::html5_writer::tests::cpp_object_description_renders_domain_signature_and_references`
and `docutilsrs::text_writer::tests::cpp_object_description_text_uses_visible_signature`
check shared C++ directive-prefix removal in native HTML and text output;
the HTML case also verifies deduplicated domain classes and shifted
signature-reference ranges. `cpp_concept_signature_places_keyword_after_template_parameters`
keeps `concept` after its template parameter list while preserving linked
parameter and concept-name ranges. `cpp_class_template_signature_places_class_after_template_parameters`
keeps `class`/`struct` after a C++ template parameter list.
`c_and_cpp_signature_line_length_wraps_for_text_and_html`,
`cpp_single_line_parameter_option_keeps_overlong_signature_single_line`,
`signature_line_length_uses_domain_override_and_does_not_wrap_at_equality`,
and `cpp_wrapped_signature_keeps_type_reference_ranges` port C/C++ signature
wrapping to text and HTML, including per-domain/global precedence, the
single-line option, and shifted reference ranges.
`cpp_type_alias_signatures_render_typedef_using_and_type_keywords` ports the
`typedef`, `using`, and unspecified `type` titles from the C++ domain examples,
including templated aliases.
`cpp_member_and_function_initializer_table_keeps_names_and_ids` ports
assignment, empty/list/pack braced, and direct-list initialization from
`test_domain_cpp_ast_initializers`. Shared balanced parameter splitting keeps
commas inside braced defaults from becoming separate function parameters.
`cpp_anonymous_union_signature_uses_anonymous_label` keeps the anonymous C++
union's visible `[anonymous]` label while preserving its canonical anchor.
`theme_render::tests::local_toc_qualifies_cpp_members_with_parent_names`
matches the C++ domain TOC's `Iterator::r` label for members nested under
concepts and classes.
`theme_render::tests::local_toc_ignores_cpp_namespace_control_directives`
keeps `cpp:namespace-push` and `cpp:namespace-pop` control directives out of
the local TOC.

The `cpp_unqualified_xrefs_resolve_in_the_active_namespace` regression verifies
that identical short C++ names in separate namespaces resolve relative to the
active namespace instead of binding to the first global short-name alias.
It covers class, `:cpp:func:`, and `:cpp:any:` references.
`cpp_unqualified_member_xrefs_resolve_in_enclosing_class_scope` verifies
relative member lookup through nested class descriptions. Native C++ domain
registration now stores qualified canonical names and leaves short-name
resolution to scoped/unique lookup.

The `c_type_macro_aggregate_and_enumerator_declarations_register` regression
ports C declaration registration for function-pointer typedefs, macros,
structs, unions, enums, and enumerators. C IDs now derive the declared
identifier rather than the leading return type for pointer declarators; this
also covers the upstream `test_domain_c_parse_cfunction`, `test_domain_c_parse_cmember`,
and `test_domain_c_parse_cvar` object-registration contracts.
`c_typedef_pointer_array_and_cv_declarations_keep_declared_names` ports
the complete `test_domain_c_ast_type_definitions` matrix: plain typedefs,
pointer-level `const`/`volatile`/`restrict`, arrays, base-type `const`,
multiword integer types, and the named callback typedef.
`c_fundamental_type_table_registers_declared_typedef_names` ports the complete
`test_domain_c_ast_fundamental_types` spelling set and token-order permutations,
including integer extensions, complex/imaginary and decimal types, and
fixed-point variants; each typedef must retain its declared name and target ID.
`c_macro_definition_table_registers_fixed_and_variadic_names` ports the
fixed-arity, variadic, and GNU trailing-ellipsis macro-name cases from
`test_domain_c_ast_macro_definitions`.
`c_member_definition_table_keeps_declared_identifiers` ports pointer
qualifiers, arrays, pointer-to-array declarators, initializers, storage-class
specifiers, thread-local forms, and bit-fields from
`test_domain_c_ast_member_definitions`.
`c_member_attribute_table_preserves_declared_names` ports representative
bracket, GNU, and user-defined attribute forms from
`test_domain_c_ast_attributes`.
`c_attribute_positions_keep_member_and_function_ids` ports its C attribute
placement cases for pointer declarators, function declaration specifiers,
trailing function attributes, and enumerators; it also checks that GNU
attributes do not confuse function-name or parameter-target registration.
`c_attribute_signature_display_matches_upstream_normalization` ports the
upstream expected display for declaration-specifier GNU attributes, pointer
qualifier attributes, and spaced `[ [ ] ]` from
`test_domain_c_ast_attributes`.
`malformed_c_user_attribute_delimiters_report_diagnostics` ports all six
malformed `paren_attr` delimiters from that fixture and verifies that native
C domain processing warns and declines to register those declarations.
**Implemented first-pass configured C user-attribute parsing (H3f):** native
config registers `c_id_attributes`, `c_paren_attributes`, and
`c_extra_keywords`, with Sphinx-compatible defaults and validation. A
grammar-context parser consumes configured attributes in declaration
specifiers, pointer declarators, function suffixes/parameters, and enumerator
declarations. It keeps configured spellings as identifiers in declarator-name
positions (for example `int id_attr` and `void paren_attr()`), while treating
them as attributes where the C declaration grammar does; it reports an error
if an attribute consumes a pointer declarator and leaves no name. The cleaned
declaration feeds canonical ID and function-parameter extraction; displayed
signatures are left unchanged. `configured_c_user_attributes_preserve_declaration_names`
ports configured identifier and parenthesized attribute forms, including the
name-collision and parameter-target cases.
`malformed_c_user_attribute_delimiters_report_diagnostics` now runs the six
upstream malformed `paren_attr` forms with the option configured and checks
the upstream-style balanced-token diagnostics; invalid declarations are not
registered. `invalid_c_user_attribute_configuration_is_reported` and
`c_extra_keywords_reject_reserved_names_and_allow_overrides` cover config
validation, reserved object and parameter names, and an override that allows
`bool` as an identifier. Name-collision coverage follows upstream parser
contexts: `int id_attr` and `void paren_attr()` remain declarations, while a
configured attribute after `*` is consumed as an attribute and requires a
subsequent declarator name. Remaining parser work includes full C AST/
`DefinitionError` error-context parity, the complete Sphinx C declaration
grammar, and `c_extra_keywords` use in every C type/expression grammar
production.

`cpp_member_and_function_attribute_table_preserves_declared_names_and_ids`
ports bracket, GNU, and user-defined member attributes plus trailing function
and declaration-specifier attributes from `test_domain_cpp_ast_attributes`,
including GNU attributes before the return type; canonical IDs and local
cross-reference resolution are checked.
`cpp_declarator_attribute_positions_keep_member_ids` ports attribute placement
within pointer and reference declarators, checking canonical IDs and local
cross-reference resolution.
`cpp_scope_and_enumerator_attributes_keep_xref_targets` ports attributes on
class/union/enum declarations and enumerators, including an initialized
enumerator; trailing C++ attributes are excluded from registered names and IDs.
`cpp_backslash_character_literal_fixture_registers_without_warning` ports the
positive `test_domain_cpp_build_backslash_ok_true` fixture and verifies that a
backslash character literal retains its variable target without diagnostics.
`cpp_strip_signature_backslash_fixture_reports_fallback_warning` ports
`test_domain_cpp_build_backslash_ok_false`; the native config applies
`strip_signature_backslash` and reports the fallback warning for the resulting
unterminated character literal.
`c_field_role_fixture_preserves_function_parameter_fields` ports the
tab-indented `field-role.rst` fixture from `test_domain_c_build_field_role`;
the docutils parser now expands source tabs to eight-column stops before
indentation-based block parsing.
`cpp_field_role_fixture_preserves_function_exception_fields` ports the
tab-indented `:throws:` fields from `test_domain_cpp_build_field_role`,
checking both fields remain in the doctree and the C++ function stays
cross-referenceable.
`c_function_info_fields_group_parameters_and_return_values` and
`cpp_function_info_fields_group_parameters_exceptions_and_returns` port the
C/C++ `doc_field_types` grouping for parameters, return values, returns, and
C++ throws fields, beyond the directive-field role fixtures.
`theme_render::tests::rst_directive_same_name_signatures_render_without_duplicate_toc_entries`
keeps same-name alternative signatures visible in one RST directive
description; `environment::tests::rst_directive_option_no_value_is_rendered_in_its_signature`
renders no-value option types in the signature. Together they close the C/C++
directive-description text gaps. `c_short_references_skip_anonymous_member_scopes`
also checks that C xref titles display `[anonymous]` rather than the internal
`@data` marker.
`c_semicolon_declaration_table_registers_objects_without_diagnostics` ports
the member/var/function/aggregate/enum/typedef terminator cases from
`test_domain_c_build_semicolon`.
`c_function_pointer_and_nested_return_declarators_keep_function_ids` ports
callback parameters and nested function-pointer return declarators from
`test_domain_c_ast_function_definitions`, preserving the function identifier
instead of punctuation from its declarator.
`c_anonymous_aggregate_signatures_use_anonymous_labels` ports the visible
`[anonymous]` labels from `test_domain_c_ast_anon_definitions` in HTML/text
while checking that the canonical C target IDs remain unchanged.
`c_array_parameter_qualifier_matrix_keeps_function_ids` ports the cv/restrict,
wildcard, and `static` placement cases for C array parameters from that same
upstream function-definition group.
`c_function_initializer_table_preserves_function_and_parameter_names` ports
ordinary and braced default-argument initializers from
`test_domain_c_ast_initializers`, including parameter-target registration.
`c_member_initializer_table_preserves_declared_names` covers the matching C
member-initializer cases from that upstream group: no initializer, assignment,
empty braces, braced values, and a trailing comma.
`c_nested_name_declarations_match_upstream_ids` ports leading-dot and nested
type names from `test_domain_c_ast_nested_name`, stripping the absolute-root
marker before canonical target generation.

The `cpp_enum_class_and_enum_struct_register_scoped_enumerators` regression
ports C++ `enum-class` and `enum-struct` registration, canonical enum object
types, scoped enumerator names, and cross-reference resolution from
`test_domain_cpp_ast_enum_definitions`.

The `c_and_cpp_no_index_entry_declarations_remain_cross_referenceable` test
ports the target-retention half of
`test_domain_c_parse_no_index_entry` and
`test_domain_cpp_parse_no_index_entry`. The current doctree does not yet
model Sphinx's generated empty `addnodes.index` node or verify suppression of
the general-index entry; keep that portion explicitly open rather than
equating xref registration with index parity.

**Duplicate target slice (2026-12-08):** C and C++ domain maps now retain
the first target for duplicate non-overloaded declarations, rather than
silently replacing it with a later document's target. The two-document
regression is `c_and_cpp_duplicate_declarations_keep_the_first_registered_target`.
Duplicate C/C++ diagnostics now include the previous declaration's document
and source line, and `SphinxApp` reports them through its warning stream.
`cpp_mixed_duplicate_declarations_report_upstream_style_warnings` ports the
upstream mixed struct/function/repeated-struct case;
`sphinx_app_reports_duplicate_c_and_cpp_declarations` covers warning
propagation through a build. Overloaded C++ functions with distinct
signatures remain valid and are covered by the multi-declaration fixture.
The persistence schema defaults declaration-origin metadata for existing
environment snapshots; fresh rereads reconstruct exact source origins.

**Verification (2026-12-09):** `cargo test -p sphinxdocrs --lib` passes all
1,256 library tests, and `cargo test -p sphinxdocrs --test domains_c_cpp`
passes all 107 native C/C++ integration tests. A prior full
`cargo test -p sphinxdocrs` run passed 1,255 library tests and all then-current
package targets. `cargo test -p docutilsrs` passes all library and integration
targets, including 70 library tests and 88 parser integration tests.
`theme_render::tests::local_toc_document_title_uses_page_anchor_after_leading_target`
guards the root TOC anchor when a document preamble directive precedes its
title section.
`rustfmt --check` passes for `signature.rs` and `tests/domains_c_cpp.rs`;
`environment.rs`, `html5_writer.rs`, and `text_writer.rs` have unrelated
pre-existing formatting differences outside the changed C/C++ logic.
`cargo fmt --package sphinxdocrs -- --check` and
`cargo fmt --package docutilsrs -- --check` still report unrelated existing
formatting differences elsewhere in both crates; the changed C/C++ and RST
signature hunks are formatted.
Package-wide `cargo clippy --all-targets -- -D warnings` remains blocked by
existing workspace/crate lints; `cargo clippy -p sphinxdocrs --lib --no-deps`
completes with 24 existing warnings; `cargo clippy -p docutilsrs --lib
--no-deps` completes with 8 existing warnings.
The latest `make otherdocs-sphinx-diff` run has 131 shared source pages and
remains below the strict gate: 99.86% visible text, 99.71% link destinations,
and 99.60% heading/anchor overlap. The leading-preamble TOC fix removes the
extra `#the-c-domain` link; C and C++ domain pages now each have 100% visible
text, links, and anchors. The latest rerun no longer emits false
`cpp:expr`/`cpp:texpr`/`cpp:any` target-type warnings. The C++ `Iterator::r`
member label matches, and the spurious `#cpp-overload-example` namespace-control
entry is gone. Native
field grouping, same-name RST directive signatures, no-value option types,
and anonymous C xref titles close the remaining C/C++ page-text gaps. No
whole-page snapshot refresh was used to mask gaps.
The separate feature-gated parity target's latest recorded result is 95/106,
with an unresolved role in `_modules/sphinx/directives.html` and snapshot
assertions still to review. No snapshots were refreshed; H11 and the complete
H3f grammar/parity gate remain open.
`cpp_misuse_of_roles_warns_for_incompatible_target_types` ports
`test_domain_cpp_build_misuse_of_roles` with the upstream
`roles-targets-warn.rst` fixture and its 86-warning role/target matrix.
Warnings are collected after C++ declarations are registered and before xref
resolution; the fixture's default-domain directives and shorthand role lines
are normalized without changing the existing multi-signature path. This
closes that diagnostics case, not the broader H3f grammar or parity gates.
`c_and_cpp_anonymous_scope_signature_references_warn_for_unknown_scopes`
ports the C and C++ `test_domain_*_build_anon_dup_decl` cases, checking their
two expected unresolved anonymous-scope identifier warnings in nitpicky mode.
It exercises diagnostics from both domain inventories in one native build.
The C++ mismatch check is restricted to object roles; `expr`, `texpr`, and
`any` remain exempt, as covered by
`cpp_expression_and_any_roles_do_not_warn_for_member_targets`.
`c_anonymous_aggregate_signatures_use_anonymous_labels` now includes the
nested `@a.A` case from `test_domain_c_ast_anon_definitions`;
`cpp_anonymous_signature_ids_and_display_match_upstream` ports the anonymous
class/union/enum, `@1`, nested `@a::A`, and unnamed function-parameter cases
from `test_domain_cpp_ast_anon_definitions`. C++ signature display replaces
anonymous scope tokens without losing linked signature spans, covered by
`cpp_anonymous_signature_reference_tracks_display_replacement`.
`c_and_cpp_expression_roles_ignore_quoted_identifier_text` ports literal
handling from the C and C++ `test_domain_*_ast_expressions` suites, ensuring
string/character contents, escaped quotes, and literal prefixes are not linked
as identifiers. The
`c_and_cpp_expression_identifier_ranges_skip_quoted_literals` unit test in
`environment.rs` checks the upstream octal, hex, universal-character, and
prefixed character literal shapes directly in both scanners. The native
scanners preserve ASCII quoting through smartquote processing. The C++
expression fixture now exercises the selected ID mappings listed above; it
does not claim full C/C++ expression AST or display parity.
`c_and_cpp_expression_roles_link_identifiers_across_operator_spellings`
ports C and C++ `expr`/`texpr` role resolution across 38 binary, symbolic,
alternative, unary, postfix, cast, call, and member-access forms, and verifies
declared identifiers link in both domains.
`cpp_unicode_character_literal_template_bound_uses_encoded_expression_id`
guards a UTF-8-prefixed universal-character escape through the full C++
declaration-to-ID path. The
`cpp_template_operator_call_expression_id_matches_upstream` regression ports
the upstream `operator()()` v2 ID case through C++ declaration parsing; the
expression-v2 unit table also checks its templated call form and nested
subscript encoding.

**Upstream test map:** for C, port the `test_domain_c_ast_*` groups and
`test_domain_c_build_*`/`test_domain_c_parse_*` cases in
`test_domain_c.py`, including xrefs, intersphinx, duplicate declarations,
roles, and signature line wrapping. For C++, port the corresponding
`test_domain_cpp_ast_*` groups (especially operators, nested names, templates,
template arguments, concepts, and xref parsing), including
`test_domain_cpp_template_parameters_is_pack`; the multi-declaration and
operator-lookup roots; and `test_domain_cpp_parse_mix_decl_duplicate`.
Continue with remaining `test_domain_cpp_build_*` and parse tests,
intersphinx, and overload lookup. Extend `tests/domains_c_cpp.rs` with parser/domain cases
and add a feature-gated C/C++ output-parity target if the current fixture
target cannot express the upstream matrix. The C/C++-owned page-gap criterion
now passes; H3f remains incomplete until both upstream suites' in-scope cases
are mapped to native tests and remaining grammar gaps are closed. The new
parameter regression extends the upstream C
`test_domain_c_build_function_param_target` contract with nested
function-pointer parameters; the call-operator regression extends the upstream
`test_domain_cpp.py` operator and role fixtures. The full
`test_domain_c_ast_expressions` and `test_domain_cpp_ast_expressions` AST/ID
matrices remain outstanding beyond the C++ array-bound v2 ID subset. That
subset now encodes `nullptr`, booleans, decimal integer primaries, simple names,
parentheses, the literal/suffix and UDL matrices, arithmetic and
logical/bitwise/comparison/shift/pointer-to-member operators, prefix/postfix
unary forms, calls/subscripts/member access, allocation/deallocation and
initializer lists, casts, `sizeof`/`alignof`/`noexcept`/`typeid`, assignments,
comma, conditional, and selected pack expressions. Structural AST/display
parity, fold-expression v3/v4 IDs, nested-template-expression IDs,
and the remaining C expression matrix remain open.
The native flat-map equivalent of the merge portion of
`test_domain_cpp_normalize_unspecialized_template_args` is covered; the
upstream hierarchical symbol-tree dump and full environment merge lifecycle
remain pending under H8b. The C/C++ signature line-length tests also remain
partially pending: visible HTML/text wrapping now works from the opaque
`sig_text`, but native `desc_parameterlist.multi_line_parameter_list`
structure and the full upstream wrapping/override matrix are not modeled.

Design note: define
`trait Domain { fn name(); fn resolve_xref(..); fn get_objects(..); fn merge_domaindata(..); }`
in a new `src/domains/mod.rs`, hold instances on `BuildEnvironment`, and
back persistence with the existing `domaindata` map so incremental
rebuild (H8b) needs no second serialization path.

**Landed as:** `src/domains/mod.rs` (the `Domain` trait, `XrefTarget`,
`PendingXref`, `XrefResolution`, `ObjectEntry`, `IndexEntry`/`IndexEntryKind`,
`docname_join`, `normalize_id`, `dangling_warning`), `src/domains/std_domain.rs`
(`StdDomain`), `src/domains/rst_domain.rs` (`RstDomain`),
`src/domains/py_domain.rs` (`PyDomain`) + `src/domains/py_sig.rs`
(`ruff_python_parser`-backed signature parsing, reusing
`crate::autodoc::{format_signature, render_expr}`), `src/domains/js_domain.rs`
(`JsDomain`). `BuildEnvironment` holds all four as concrete
`std_domain`/`rst_domain`/`py_domain`/`js_domain` fields rather than a
`dyn Domain` registry keyed by name (an intentional simplification over
the design note above — still no multi-domain dispatch need with a
fixed, small domain set). `domaindata` (the generic string map) is left
unused by all four domains, which prefer typed storage; it remains
available for domains that want it.

**Accepted deviation:** `docutilsrs`'s parser still has no complete structural
directive registry (`glossary`, `rst:directive`, `py:function`, ...), so much
domain-object data is recovered with a text-level scan of the RST source
(`src/domains/scan.rs`: `scan_labels`, `scan_glossary_terms`,
`scan_rst_domain_objects`, `scan_xref_roles`, `scan_index_entries`, and
the generalized `scan_domain_objects` indentation-nesting scanner shared
by `py`/`js`), mirroring the precedent `environment::scan_toctree_entries`
set for **H2c**. `BuildEnvironment` runs these scanners for every
document during `read_all` (via `note_domain_data`, which also calls
`Domain::clear_doc` first so re-reading a changed document doesn't
accumulate stale entries). The parser now emits structural `PendingXref`
nodes for supported cross-reference roles, and the environment resolves
those nodes in place; do not describe all role handling as text-scan-only.
Remaining structural directive and role semantics are tracked under
**H5a**/**H5b**.

**Gate:** `tests/domains_std.rs`, `tests/domains_rst.rs`,
`tests/domains_py.rs`, `tests/domains_js.rs`, and `tests/search_objects.rs`
— labels w/wo an attached section title, `:ref:` (named +
explicit-title), `:doc:` (relative + absolute + unknown), `:term:`
(case-insensitive + missing), `rst:dir`/`rst:role` xrefs, `py`/`js`
module/class/method nesting + xref resolution (incl. `~`-shortening and
relative-suffix lookup), `domain_objects()`/search-index
objects+objtypes+objnames+indexentries population, virtual-label
seeding, and re-reading a document clearing its stale
labels/terms/objects/index-entries.

### Tier H4 — events + extension loading ✅

| id | task | detail |
| --- | --- | --- |
| **H4a** ✅ | Own an `EventManager` on `SphinxApp` and emit the core events in upstream order | New `app_events::AppEventManager` (pure Rust, `Rc<RefCell<_>>`-shared as `SharedEvents` — not the PyO3-facing `events::EventManager`, which stays Python-callable-only for the hybrid bridge). `SphinxApp::build` emits `config-inited` → `builder-inited`, then `read()` emits `env-get-outdated` → `env-before-read-docs` → (per doc) `source-read`/`doctree-read` via `BuildEnvironment::read_docs` → `env-updated` → `env-check-consistency`, then `build()` emits `build-finished` after the builder runs. **Accepted deviation:** `html-page-context` is emitted per HTML page under **H6c**; `doctree-resolved` still lacks a universal post-read hook. Listener dispatch has no `allowed_exceptions`/`ExtensionError` wrapping. `env-get-outdated` now reports real added/changed/removed sets (**H8a**, fixed in a follow-up session) instead of always-empty lists |
| **H4b** ✅ | `load_extension`: import a Python extension module through PyO3, call `setup(app)`, capture the returned metadata into `Extension`, honour `needs_extensions` | `SphinxApp::new` now auto-loads every entry in `conf.py`'s `extensions = [...]` list (via `SphinxConfig::extensions()`) before emitting `config-inited`/`builder-inited` — mirroring `Sphinx.__init__`'s real timing, so an extension's `setup(app)` can register a `config-inited` listener and see it fire. For each, `SphinxApp::load_extension(name)` first consults the [ADR 0005](adr/0005-plugin-discovery.md) plugin-discovery resolver (`docutilsrs_plugins.discover()`, entry-point group `docutilsrs.equivalents`, keyed by `name`): if a compatible Rust equivalent is registered (`upstream_compatible()` passes), its `factory()` result is called instead — the Python extension module is never imported and its `setup()` never runs. If an equivalent is registered but its version guard rejects it, a warning is pushed to `SphinxApp::warnings` and this falls back to the plain Python path (same fallback, silently, when no equivalent is registered at all or the resolver isn't importable). Either path calls the resolved callable with a fresh `PyAppFacade` and stores the returned metadata as a `Py<Extension>` in `SphinxApp::extensions`; `SphinxApp::extension_sources` records which path was taken (`"rust"`/`"python"`). After all configured extensions load, `SphinxApp::verify_needs_extensions` checks `SphinxConfig::needs_extensions()` (a new `conf.py` `needs_extensions = {...}` parser in `raw_config_from_conf_py`) against the loaded `Extension.version`s via `packaging.version.Version`, pushing a non-fatal warning for a required-but-unloaded extension and returning `AppError::Extension` (mirroring `VersionRequirementError`) for a version mismatch. **Accepted deviation:** dependency-ordered recursive loading (an extension's own `needs_extensions`/nested `setup_extension` calls) is not wired in — callers must list extensions in dependency order in `conf.py`; the Rust equivalent's `factory()` result stands in for the upstream `module` object passed to `Extension(name, module, **kwargs)` since there is no real Python module backing a Rust equivalent; the `docutilsrs_plugins` resolver module still isn't part of the installed `docutilsrs` wheel (see the packaging note in §5) so the Rust-equivalent path only activates when a caller manually puts `src/docutilsrs/python` on `sys.path`, same as the Python-side tests do |
| **H4c** ✅ (facade subset) | Expose an `app`-shaped PyO3 facade for Python extension setup | `app_facade::PyAppFacade` wires event callbacks, `app.config`, `add_config_value`, CSS/JS assets, and `add_html_theme` to native state. **Still no-op:** `add_directive`, `add_role`, `add_domain`, `add_builder`, `add_node`, `add_post_transform`, `add_autodocumenter`, and `require_sphinx`; therefore existing Python extensions calling these methods do not register components in the native build. Native registries exist, but this app-facing bridge remains a concrete gap under H5a/H5b. Reading an unregistered `app.config` name returns `None`; registered CSS/JS files are references only, not copied into `_static/` |

**Gate:** ✅ met — `tests/events_app.rs`: `core_event_emission_order`
asserts the upstream-relative event ordering across a full `build()`;
`source_read_and_doctree_read_fire_per_document` asserts one
`source-read`/`doctree-read` pair per discovered doc;
`load_extension_config_inited_round_trip` declares a trivial extension via
`conf.py`'s `extensions = [...]` and confirms `SphinxApp::new` auto-loads it
and its `config-inited` listener fires during `build()`;
`load_extension_unknown_module_errors` checks the `AppError::Extension`
error path; `load_extension_prefers_rust_equivalent_when_registered`
registers a Rust equivalent via `docutilsrs_plugins.register()` and
confirms `load_extension` calls it instead of ever invoking the real
Python extension's `setup()`; `load_extension_falls_back_when_version_guard_rejects`
registers an equivalent with an unsatisfiable `upstream_requires` and
confirms the fallback to the Python `setup()` plus a recorded warning;
`needs_extensions_warns_when_required_extension_not_loaded` and
`needs_extensions_errors_on_version_mismatch` cover
`SphinxApp::verify_needs_extensions`'s two outcomes;
`load_extension_config_and_assets_round_trip` (follow-up session) covers
the H4c `app.config`/`add_config_value`/`add_css_file`/`add_js_file`
round trip end-to-end — including asserting the registered CSS/JS
filenames actually appear in the rendered `index.html` via the real
`alabaster` theme. `theme_render.rs`'s inline tests
(`build_global_context_includes_extension_registered_assets`,
`build_global_context_dedupes_registered_asset_already_on_disk`) cover
the merge/dedup logic in isolation. Full
`cargo test -p sphinxdocrs` and
`cargo clippy -p sphinxdocrs --all-targets -- -D warnings` are clean.

**Closes:** `events` → **done**, `extension` → **done**, and the
`load_extension` gap in `test_extensions/`.

### Tier H5 — roles, directives, reference resolution

| id | task |
| --- | --- |
| **H5a** | **Partial**: `docutilsrs::plugins` has registry-first dispatch and Python directive conversion paths, but `PyAppFacade.add_directive` remains a no-op, so extension `setup(app)` cannot register them in a Sphinx build. Built-in handlers cover `toctree`, `code-block`, `literalinclude`, `include`, `only`, `seealso`, version-change directives, `index`, `tabularcolumns`, and `highlight`; typed extension attrs use `NodeAttributeValue`, with unsupported Python objects kept as informational `Opaque` values. **Still deferred:** app-facing registration, complete Docutils state-machine semantics, returned-node fidelity, and parity fixtures for remaining Sphinx directives |
| **H5b** | ✅ (partial) `docutilsrs::doctree::NodeKind::PendingXref` and writer serialization exist. The parser emits structural pending-xref nodes for recognized roles, and the environment resolves supported nodes in place before builder output. `PyAppFacade.add_role` remains a no-op, so Python extension role registration is not wired into builds; source-scanned `env.pending_xrefs` remains compatibility metadata. **Still deferred:** complete role-class coverage (`PEP`/`RFC`/`CVE`/`CWE`/`GUILabel`/`MenuSelection`/`EmphasizedLiteral`/`Abbreviation`), custom role registration, some Python/C/C++ roles, and edge-case node semantics. Do not describe the node variant or basic resolution lifecycle as unimplemented |
| **H5c** | ✅ (partial) `env.resolve_references(fromdocname)` retains a resolution-report API, while `resolve_xref_nodes` rewrites supported `PendingXref` nodes in place. Cached intersphinx inventory fallback is implemented and has a focused environment regression. **Still deferred:** complete domain/cache parity and the real `missing-reference` event hook, including callback ordering, replacement-node behavior, and warning semantics |
| **H5d** | ✅ (partial) Toctree resolution: `src/toctree.rs`'s `resolve`/`get_toc_for`/`get_toctree_for`-equivalent `global_toctree_for_doc`/`secnumbers`, built entirely over data H2c already recovers (`env.toctree_includes`, `env.titles`/`env.longtitles`, `env.numbered_toctrees`). Repeated-document cycle edges are pruned with Sphinx-compatible circular-reference warnings; multiple-parent diagnostics sort names and select the lexicographically greatest parent for page relation/breadcrumb context. **Accepted deviation:** `TocEntry` is a plain Rust struct standing in for the `bullet_list`/`compact_paragraph` doctree nodes upstream builds (no such node kind exists here either); `secnumbers` assigns one chapter number per whole document, not per-section — `numfig`/multi-section numbering stays deferred; `:glob:` toctree expansion and `:hidden:`/`:includehidden:` filtering aren't implemented |
| **H5e** | ✅ (partial) Index generation: `src/genindex.rs`'s `build_genindex` (alphabetical buckets from `env.indexentries`, `pair`/`triple` subentry nesting, `see`/`seealso` cross-links) and `build_modindex` (the Python module index, from `env.py_domain.get_objects()`). **Accepted deviation:** anchors are page-level (no in-page id tracking, same as elsewhere in this port); collapsing of near-duplicate keys and `py`/`c`/`cpp`-specific index-entry quirks aren't replicated |

**Gate and upstream test map:** retain `tests/toctree.rs`, `tests/genindex.rs`,
`tests/domains_{std,rst,py,js}.rs`, `tests/intersphinx.rs`, and
`environment.rs` xref regressions. Port focused cases from
`src/sphinx/tests/test_directives/test_directive_code.py` (code-block and
literalinclude options), `test_directive_other.py` (toctree glob and nested
include), `test_directive_productionlist.py`, `test_roles.py`, and
`test_domains/test_domain_{std,py,c,cpp}.py`; use
`test_ext_intersphinx/test_ext_intersphinx.py::test_missing_reference*` for
the missing-reference hook. Add the still-missing native `tests/directives.rs`
group for directive diagnostics and structured output. For H5d, mirror
`test_environment/test_environment_toctree.py`, including glob/hidden
filtering and multi-section `numfig` cases from
`test_builders/test_build_html_numfig.py`.
For app-facing registration, port the extension setup cases in
`src/sphinx/tests/roots/test-root/conf.py`,
`roots/test-ext-math-compat/conf.py`, and
`roots/test-add_enumerable_node/enumerable_node.py` into
`tests/events_app.rs`/`tests/directives.rs`; assert the registered role or
directive reaches native parsing and rendered output rather than merely
avoiding `AttributeError`.

**H5b/H5c landed as:** structural `PendingXref` parsing and in-place
resolution are exercised by `tests/domains_{std,rst,py,js}.rs` and inline
environment tests; cached intersphinx resolution is covered by
`environment.rs::resolve_xref_nodes_uses_cached_intersphinx_objects`.
These tests do not cover the still-stubbed `PyAppFacade.add_role` registration
path; add extension `setup(app)` integration tests before claiming that
Python-defined roles work in native builds.

**Closes:** `roles.py` → **mirrored** for the supported structural-xref
subset; `app.add_role` registration and the remaining role classes listed
under H5b stay deferred. `directives/` remains **partial** pending full state-machine and
fixture parity. `environment/` has in-place resolution for supported roles,
cached intersphinx fallback, and genindex/modindex generation; `numfig`,
multi-section numbering, hidden/glob toctree behavior, and the
missing-reference event hook remain open.

### 9.1a H3/H5 completion history (H3f reopened)

The original six rows (**H3b**, **H3d**, **H3e**, **H3f**, **H5d**,
**H5e**) were completed under the original scope, in the order originally scoped: H3d
(search objects + `.. index::` scan) → H3b (`py` domain) → H5d
(toctree resolution) → H5e (genindex/modindex) → H3e (`js` domain) →
H3f (then a keep-Python decision, superseded by the 2026-12-08 native-port
directive). H3f is therefore active again; see its new native parser plan
above. See §3's H3/H5 tables for the
per-item "Landed as"/"Accepted deviation" notes and §7 for the new test
files (`tests/domains_py.rs`, `tests/domains_js.rs`, `tests/toctree.rs`,
`tests/genindex.rs`, `tests/search_objects.rs`).

The fixed `NodeKind` enum and hardcoded built-in portion of
`docutilsrs::parser::parse_directive` shaped the original sub-plan. The
current code has since added `PendingXref` and `Extension` node support,
typed serializable extension attributes, and registry-first extension points
(`docutilsrs::plugins::{register_native_directive, register_python_directive}`)
for native handlers and replacement-RST Python callables. Text scanning is
still used for some domain data, but the supported xref path is no longer
scan-only. H5a remains partial because full Docutils state-machine semantics
and complete directive behavior need real doctree output and source-located
diagnostics. The `Extension` node already preserves children and typed
attributes; `Opaque` values are informational fallbacks, so test supported
round trips and record unsupported Python objects instead of proposing a
second generic string-only node variant.

**Verification:** `cargo test -p sphinxdocrs` (611 lib + integration
tests, zero failures), `cargo clippy -p sphinxdocrs --all-targets -- -D
warnings` clean, `cargo fmt` applied.

### Tier H6 — theming (rendering complete; H6a bridge, H6d native parser planned)

| id | task | test target |
| --- | --- | --- |
| **H6a** | ⚠️ Theme resolution currently uses an embedded Python bootstrap for config parsing and installed-distribution discovery; retain the bridge as a compatibility fallback | `theme_static.rs` |
| **H6b** | ✅ Ported the `sphinxdocrs_basic` theme (`LAYOUT_HTML`/`PAGE_HTML`/`THEME_CSS` in `theme.rs`) and wired real theme trees (e.g. `alabaster`, which inherits `basic`) through `jinja2rs`/`minijinja` via `theme_render::ThemeRenderer` | `theme.rs`, `theme_render.rs`, vendored `minijinja` fork |
| **H6c** | ✅ Full per-page context in `theme_render.rs`: `pathto`/`hasdoc`/`toctree()` globals (`PathtoGlobal`/`HasdocGlobal`/`ToctreeGlobal`), a per-document `toc` (rooted at the current doc via `toctree::get_toc_for`, distinct from the global `toctree()`), `parents`/`next`/`prev`/`rellinks` (`collect_relations`), `html_context`/`html_theme_options` merging, per-page `html_sidebars` glob resolution (`resolve_sidebars`, exact-beats-wildcard precedence matching `_get_sidebars`), and the `html-page-context` event (H4a) emitted per page via `BuildEnvironment::events_handle` | `theme_render.rs` |
| **H6d** | 🟡 Native local theme metadata parsing: parse `theme.conf`/`theme.toml`, inheritance, `inherit = 'none'`, and `[options]` in Rust; retain the PyO3 fallback only for installed distribution/entry-point discovery until that boundary is separately portable | `theme_static.rs`, `tests/otherdocs.rs` |

**Current bridge boundary:** theme resolution still uses Python under H6a.
H6d moves local file parsing to Rust without claiming that Python package and
entry-point discovery is natively reproduced. Compare both local and
installed-theme paths separately.

**Accepted deviations** (see also `theme_render.rs`'s own module doc and
the `build-environment.md` repo-memory notes for the debugging history):
`toc` is document-granularity, not heading-granularity (H5d has no
in-page section structure yet); `toctree()`'s `:hidden:`/`:includehidden:`
filtering isn't implemented (inherited from H5d). Two originally-planned
`jinja2rs`/`minijinja` engine gaps were found and fixed as part of this
tier rather than deferred: `{% block %}` tags nested inside
`{% macro %}`/`{% call %}` bodies (needed by `basic/layout.html`'s
`relbar()`), and markup-safety propagation through the `+` string
operator (needed by `alabaster`'s `titlesuffix` concatenation) — both
fixed directly in the vendored `minijinja` fork.

**Gate:** no dedicated `tests/theming.rs` file exists — coverage instead
comes from inline `#[cfg(test)]` modules in `theme_render.rs` (33 focused
cases covering
`pathto`/`hasdoc`/`toctree` globals, sidebar glob precedence, local vs.
global `toc`, canonical page URLs, minijinja markup-safety propagation) and `theme_static.rs`
(5 cases: conf parsing, inheritance chains, absent-theme fallback), plus
end-to-end verification building a real `alabaster`-themed tree
(`tests/otherdocs.rs`, gated by `--features test-build-extdocs`) and a
manual scratch-directory build (see repo memory) confirming byte-level
HTML matches expectations for `relbar()`/`titlesuffix`. No dedicated
insta snapshot of a rendered `basic`-theme page exists yet — an
opportunistic follow-up, not a blocker.

**H6d upstream test map:** extend `theme_static.rs`'s existing config,
inheritance-chain, and absent-theme cases with local `theme.conf`/`theme.toml`
fixtures, options merging, `inherit = 'none'`, missing parents, and path
precedence. Differentially compare supported cases with the upstream
`src/sphinx/tests/test_theming/` suite; retain a separate integration case for
installed-distribution discovery so the Python fallback is tested rather than
mistaken for native parsing.

**Closes:** `theming.py` → **mirrored** (with the H6a discovery bridge and
H6d native parser work tracked above); unblocks the html-family builders (H7b).

### Tier H7 — remaining builders and writers

Ordered by dependency on `docutilsrs` writers that already exist.

| id | builders |
| --- | --- |
| **H7a** | ✅ `text`, `xml`, `pseudoxml` — thin `Builder` wrappers (`builders/text.rs`, `builders/xml.rs`, `builders/pseudoxml.rs`) over two new `docutilsrs` writers (`docutilsrs::text`, `docutilsrs::to_xml`) plus the already-existing `docutilsrs::pseudo_xml`. All three are registered in `NATIVE_BUILDER_CLASSES`/`NATIVE_BUILDERS` and dispatched from `SphinxApp::build`. **Accepted deviations:** `docutilsrs::text` has no upstream analogue to mirror exactly (Sphinx's own `sphinx.writers.text.TextWriter` is a from-scratch line-wrapping/table-drawing engine, not a `docutils` writer) — it is a deliberately simplified renderer (no line wrapping, no visual table drawing, non-arabic `EnumeratedList` types still render as arabic digits); `docutilsrs::to_xml`'s pretty-printer always puts an element's open tag, children, and close tag on separate lines (even a childless leaf), rather than upstream's collapsed same-line/self-closing forms — still well-formed XML, verified by a stack-based tag-balance test |
| **H7b** | ✅ `dirhtml` — `DirhtmlBuilder` delegates every `Builder` method to an inner `HtmlBuilder` constructed via `HtmlBuilder::new_dir_style()` (`PathStyle::{Flat,Dir,Single}` drives URI/output behavior); xref and toctree expansion receive the active builder so directory links use the correct targets. ✅ `singlehtml` — `SinglehtmlBuilder` assembles a merged doctree by inlining child nodes at their toctree positions, emits `document-{docname}` targets, and renders once through the real theme with the embedded theme as fallback. HTML-family fixture inventory rows match for html, dirhtml, and singlehtml. **Accepted deviations:** WebMCP artifacts are native-only; wider real-theme content and same-provenance asset parity remain tracked under H11.2 |
| **H7c** | ✅ `gettext` — `GettextBuilder` walks each document's doctree, extracting translatable text from `Title`/`Subtitle`/`Paragraph` nodes (`builders/gettext.rs`), groups occurrences by message text (deduplicated, insertion-ordered per-docname location list), and writes one combined `sphinx.pot` GNU-gettext template. **Accepted deviations:** only `Title`/`Subtitle`/`Paragraph` are extracted (not list items, definition terms, field lists, table cells, or image `alt` text — a real line-number field on `docutilsrs::doctree::Node` would be needed to emit faithful `#: docname:linenum` locations for all of these); location comments omit the line number (`#: docname` only) for the same reason; `gettext_compact`-style per-directory catalog splitting is not honoured (always one combined `.pot`); `gettext_uuid`/`gettext_location`/`gettext_auto_build` config are not read |
| **H7d** | ✅ `epub` and `texinfo` — native project builders are registered and dispatched. EPUB packages generated XHTML, resolved navigation, cover images/pages, configured pre/post pages, CSS links, and referenced images; it uses Python `zipfile` for Sphinx-compatible ZIP ordering, DEFLATE (with stored `mimetype`), timestamps, and file attributes. The parity matrix compares extracted entries and canonicalizes only DOS timestamp fields and the generated OPF modified date; both basic and structured fixtures match. Texinfo selects configured `texinfo_documents` (or Sphinx's default root project target), writes one project `.texi`, and copies the standard `Makefile` support file. **Accepted deviations:** Texinfo's project filename/support-file membership matches the fixture, with `builders/texinfo.rs` at 100% branch coverage, but document body markup, section nodes/menus, full copying metadata, and `.info` generation remain incomplete. `changes` — ✅ `ChangesBuilder` (`builders/changes.rs`) scans every document's RST source for `.. versionadded::`/`.. versionchanged::`/`.. deprecated::` directives (`scan_version_changes`, following the H3a/H3c/H5b text-scan precedent), groups entries by version, and renders one flat `index.html` report, newest version first. **Accepted deviations:** versions sort as plain strings (reverse-lexicographic), not PEP 440/semver-aware; output is a flat per-version `<ul>`, not the module-grouped, cross-linked-to-source-docs report upstream's Jinja2 template renders |
| **H7e** | ❌ `doctest`, `coverage` — **keep-python decision**; they depend on real Python execution/introspection |
| **H7f** | 🟡 `qthelp`, `devhelp`, `htmlhelp`, `applehelp` — **planned native metadata builders** over the existing native HTML output |

The EPUB builder honors `epub_writing_mode`: the horizontal default emits
`page-progression-direction="ltr"`, while vertical mode emits
`page-progression-direction="rtl"`. It also serializes explicit `epub_guide`
triples and configured `epub_contributor` metadata, with XML escaping. The
OPF `unique-identifier` and identifier element use `epub_uid`, while the
identifier text uses the separate `epub_identifier` setting. These outputs
have focused tests. A default `toc` guide entry targets the root document unless
an explicit `toc` item overrides it; automatic cover entries and packaging
additional referenced resources remain unsupported.

EPUB's implicit output basename now follows upstream's `make_filename(project)`
rule (preserving case while stripping spaces and unsafe characters); an
explicit `epub_basename` remains unchanged. A feature-gated Python/Rust
regression confirms both builders produce `ParityMatrix.epub` for the shared
`Parity Matrix` fixture. Other package-tree differences remain in H7d/H11.2.

**H7e keep-Python boundary:** `doctest` executes Python code and must preserve
CPython `doctest` comparison behavior; `coverage` introspects live Python
objects and their runtime metadata. Keep both on the Python execution path
and test the bridge/fallback rather than duplicating Python semantics in
Rust. Port upstream behavior from
`src/sphinx/tests/test_extensions/test_ext_doctest.py` and
`test_ext_coverage.py` only when changing that boundary.

**H7f native candidate:** generate the help-project metadata from the native
HTML builder's page layout, titles, target IDs, links, and asset list. Keep
platform compiler/indexer tools (`qcollectiongenerator`, `hhc.exe`, Apple
Help Indexer) outside the Sphinx build contract; the native builder must emit
the same metadata files, but need not invoke those tools. Implement
deterministic writers for QtHelp `.qhp`/`.qhcp`, Devhelp `.devhelp2`,
HTMLHelp `.hhp`/`.hhc`/`.hhk`, and Apple Help `.plist`, then register each
builder in `NATIVE_BUILDERS` and `SphinxApp::build()` only after its fixture
gate passes.

The vendored `src/sphinx/tests` tree has no corresponding platform-help
builder tests, so H7f must add both format-level fixtures and upstream
differential evidence. Pin the matching upstream builder/plugin releases and
compare parsed XML/plist values and generated file sets for root and nested
documents, escaped titles/IDs, toctree ordering, path separators, links, and
assets. Add `tests/builders_help.rs` for serialization and dispatch; external
platform compiler invocation is optional verification, not a required test.

Each builder added in **H7c**/**H7d**/**H7f** must also be appended to
`NATIVE_BUILDERS` and to the `SphinxApp::build()` dispatch, and gain a
`tests/builders_<name>.rs`.

**H7d upstream test map:** for Texinfo body markup, port the focused
`test_texinfo`, `test_texinfo_rubric`, `test_texinfo_citation`,
`test_texinfo_escape_id`, `test_texinfo_footnote`, `test_texinfo_xrefs`,
`test_texinfo_samp_with_variable`, and `test_copy_images` cases from
`src/sphinx/tests/test_builders/test_build_texinfo.py`. For EPUB, compare
the current package against `test_build_epub.py` cases for nested/escaped
TOCs, cover pages, assets/CSS, download links, duplicate toctree entries,
manifest paths, and spine consistency; only cases exercising still-
unsupported features remain port work. For `changes`, port the non-empty and
empty report behavior from `test_build_changes.py::test_build` and
`test_no_changes`. Keep fixture output and the accepted-deviation record
separate so a refreshed snapshot cannot silently redefine expected behavior.

### Tier H8 — incremental rebuild & logging polish (H8a/H8b/H8c done; H8d/H8e deferred)

| id | task |
| --- | --- |
| **H8a** | ✅ `env.get_outdated(added, changed, removed)`: mtime + dependency-graph comparison against `all_docs`, honouring `config_status` (`CONFIG_CHANGED`) and `-E` / `-a` |
| **H8b** | ✅ Env persistence: serialize `BuildEnvironment` (including `domaindata`) to the `doctreedir`. A versioned serde format instead of Python pickle is an **accepted deviation** |
| **H8c** | ✅ Native status / warning streams: coloured progress via `util_console`, `-q` / `-Q`, `-w warnfile`, `-W` / `--keep-going` semantics, `TeeStripANSI` |
| **H8d** | ❌ Parallel read/write (`-j`) — **deferred**, see below |
| **H8e** | ❌ Doctree versioning integration — **deferred**; UID algorithms are tested but are not wired into first reads or incremental merges |

**H8a landed as:** `BuildEnvironment::get_outdated(config_changed) ->
(added, changed, removed)` (`environment.rs`) — a document with no
`all_docs` entry is `added`; a document whose source file (or any
recorded `dependencies` entry) has a newer mtime than its last-read time
is `changed`, as is any document in `reread_always` or (when
`config_changed` is `true`) *every* previously-read document; a
document with an `all_docs` entry no longer in `found_docs()` is
`removed`. `BuildEnvironment::remove_doc(docname)` purges a removed
document from every map (`all_docs`, `titles`, `toctree_includes`,
`files_to_rebuild`, all four domains via `Domain::clear_doc`, ...) and
deletes its persisted doctree file. `SphinxApp::read` calls
`get_outdated`, purges `removed`, and passes only `added ∪ changed` to
the new `BuildEnvironment::read_docs(docnames, events)` (a
`read_all`/`read_all_with_events` that takes an explicit docname list
instead of always reading every `found_docs()` entry — those two public
methods keep their exact prior behavior, calling `read_docs` with the
full sorted `found_docs()` list, so no existing caller/test needed to
change). `-E`/`--fresh-env` (`SphinxApp::freshenv`, set via
`SphinxApp::set_incremental_options`) skips loading a persisted
environment entirely, so every document comes back `added`. **`-a`
(`SphinxApp::force_all`) is recorded but is a deliberate no-op**: every
native builder in this crate already re-renders every document on every
build (none has an "is this doc's output already up to date" write-skip
to bypass), which is exactly what `-a` asks for — the flag's effect is
already the unconditional default here, so there is nothing additional
to wire.

**H8a accepted deviation:** a single combined `SphinxConfig::stable_hash`
(over every option whose `rebuild` kind isn't `RebuildKind::None`) decides
`config_changed`, rather than upstream's per-value diff distinguishing
`CONFIG_CHANGED` from a builder-specific partial rebuild
(`CONFIG_EXTENSIONS_CHANGED`, `Epub`/`Gettext`/`Html`-only changes) — any
rebuild-relevant value changing forces a full re-read here. Safe (never
under-detects a real change), just coarser than upstream in the rarer
case where only a builder-specific value changed.

**H8b landed as:** `EnvPersisted` (`environment.rs`) — a
`#[derive(Serialize, Deserialize)]` snapshot of everything a later
invocation needs to skip unchanged documents: `all_docs`, `dependencies`,
`included`, `reread_always`, `metadata`, `titles`/`longtitles`,
`toc_num_entries`/`toc_secnumbers`, `toctree_includes`,
`files_to_rebuild`, `glob_toctrees`/`numbered_toctrees`, `domaindata`,
and — unlike the original plan's "extend the existing serde-json
precedent" scope note, which anticipated deferring these — all
**four typed domains** (`std_domain`/`rst_domain`/`py_domain`/`js_domain`)
too, via a new `crate::domains::tuple_key_map` `serde(with = ...)`
helper (`serde_json` can't serialize a `HashMap` with a tuple key
directly; each domain's `objects` map round-trips through
`Vec<((String,String), V)>` instead), plus `Serialize`/`Deserialize` on
`PendingXref`/`IndexEntry`/`IndexEntryKind`. `BuildEnvironment::
to_persisted`/`apply_persisted` convert to/from the live struct;
`save_persisted`/`load_persisted` read/write JSON at
`doctreedir/environment.json` (`BuildEnvironment::persisted_path`),
gated by an `EnvPersisted::version`/`ENV_PERSISTED_VERSION` check so an
old on-disk file from a previous `sphinxdocrs` version is treated as
absent rather than misinterpreted — same versioned-serde-json pattern
`Doctree::to_bytes`/`from_bytes` (**H2b**) already established.
`SphinxApp::read` loads+applies the snapshot (unless `freshenv`) before
computing `get_outdated`, and saves a fresh snapshot at the very end of
every `read()` call.

**H8b accepted deviation:** JSON instead of Python's pickle (matches the
plan's originally-anticipated deviation); `project`/`settings`/`events`
are intentionally excluded (cheaply recomputed each run, or — for
`events` — inherently non-serializable, holding boxed closures).

**H8c landed as:** `build::logging::finish_build(warnings, config,
warningiserror)` — prints each warning to stderr unless
`LoggingConfig::suppress_warnings` (`-Q`), writes an ANSI-stripped copy
(`util_console::strip_escape_sequences`) to `-w FILE` when requested,
and returns the process exit code (`1` when `-W`/`--fail-on-warning` is
set and any warnings were recorded, else `0`). Wired into both CLI entry
points (`bin/sphinx_build.rs`'s direct mode and
`build::native_runner::NativeMakeRunner`'s make-mode dispatch): each now
resolves a `LoggingConfig` via the pre-existing `build::logging::
parse_logging(quiet, really_quiet, warnfile)` and suppresses every
status/error `eprintln!` accordingly, calls
`SphinxApp::set_incremental_options(freshenv, force_all)` before
`build()` (the **H8a** wiring), and calls `finish_build` on
`app.warnings` afterward to decide the exit code.

**H8c accepted deviation:** upstream's bare `-W` (without
`--keep-going`) raises `SphinxWarning` and aborts at the *first*
warning; `-W --keep-going` collects every warning and only fails at the
end. This build pipeline has no abort-on-first-warning hook (warnings
accumulate in `SphinxApp::warnings` as they're discovered, not raised as
exceptions), so both flags behave like upstream's `--keep-going` here —
the build always runs to completion, and the process exits nonzero
afterward if any warnings were recorded. Never silently swallows a
warning-as-error; just doesn't abort as early as bare `-W` would
upstream. `-v`/`--verbose` remains parsed but unwired — there is no
graduated verbosity/debug-trace output to gate yet.

**H8d — deferred (not attempted this session).** Real deterministic
parallel read/write (`-j N`, chunked so warning emission order stays
reproducible across runs) is a substantial, higher-risk undertaking on
its own: `BuildEnvironment`'s read phase mutates shared maps
per-document (`all_docs`, `titles`, all four domains, ...) with no
existing synchronization primitive, and the event bus
(`app_events::AppEventManager`) is deliberately `Rc<RefCell<_>>` (not
`Arc<Mutex<_>>`) specifically because it may wrap non-`Send` Python
callables (see its own doc comment) — parallelizing the read loop would
require either sharding work by docname ranges with per-shard local
state merged afterward (upstream's own approach, `ParallelTasks`/
`make_de_duplicator`) or dropping down to a `Send`-safe event bus
variant for the parallel case specifically. Given the risk of
introducing subtle nondeterminism into a currently fully-deterministic,
670+-test-covered pipeline, this is left as a dedicated follow-up item
rather than attempted alongside H8a–c. `-j` is parsed
(`BuildArgs::jobs`) but not consulted anywhere; every build remains
sequential regardless of its value — matching `-j 1`'s behavior
whatever N is requested.

**H8d upstream test map:** port Sphinx's
`src/sphinx/tests/test_builders/test_build_html.py::test_html_parallel` and
`src/sphinx/tests/test_application.py::test_add_is_parallel_allowed`, plus
the `read_parallel.py`/`read_serial.py` and `write_parallel.py`/
`write_serial.py` extension fixtures. Native tests must compare `-j 1` and
`-j N` output trees, warning order, domain merges, and incremental rebuilds;
do not claim parallel safety based only on equal successful exit codes.

**H8e — doctree versioning integration (deferred).** `versioning.rs` has
algorithm-level coverage, but `apply_uid_transform` is not called by the
environment read path and `docutilsrs::doctree::Node` has no stable UID field.
First settle the serialized UID/schema compatibility contract, then wire first
reads and incremental merges without changing visible output. Port the
upstream cases from `src/sphinx/tests/test_versioning.py` through both
`tests/versioning.rs` and a new environment integration test: first-read UID
assignment, unchanged reread stability, changed/inserted/deleted subtree
merges, persistence round trips, and behavior around the configured
`VERSIONING_RATIO`. Keep this distinct from H8a's outdated-document
selection and H8d's parallel scheduling.

**Gate:** ✅ met for H8a/H8b/H8c — `tests/incremental.rs` (six cases:
unchanged rebuild re-reads nothing, touching one file re-reads only
that file, a newly-added file is read once, a removed file is purged
from `all_docs` and its doctree file deleted, `-E` forces a full
re-read even when unchanged, a `conf.py` change forces a full re-read)
plus inline `#[cfg(test)]` groups in `environment.rs` (`get_outdated`/
`remove_doc`/persistence round-trips, 13 cases) and `build/logging.rs`
(`finish_build`'s suppression/exit-code/warnfile-writing behavior, 4
cases). Verified end-to-end with the real `sphinx-build-rs` binary
(`-q` produces no output at all; `-E` forces a full re-read; `-W -w
FILE` against an orphaned document exits `1` and writes the stripped
warning to the file). Full `cargo test -p sphinxdocrs` (685 tests, zero
failures) and `cargo clippy -p sphinxdocrs --all-targets -- -D
warnings` are clean. No dedicated `tests/build.rs` snapshot-stderr group
was added (deferred — `finish_build`'s inline tests plus the manual
end-to-end verification above cover the same ground more cheaply).

**Closes:** the `env-get-outdated` accepted deviation recorded under
**H4a** (it previously always reported empty added/changed/removed;
now reports the real sets, as three separate `EventArg::StrList`
arguments matching upstream's `emit('env-get-outdated', app, env,
added, changed, removed)` shape).

### Tier H9 — autodoc completeness ✅

| id | task |
| --- | --- |
| **H9a** | ✅ Runtime-import bridge: import the target module through PyO3 and introspect, keeping the `ruff_python_ast` static path as the fallback when import fails |
| **H9b** | ✅ Option handling: `:members:`, `:undoc-members:`, `:private-members:`, `:special-members:`, `:inherited-members:`, `:exclude-members:`, `:member-order:` |
| **H9c** | ✅ Signature fidelity: type hints (`autodoc_typehints` modes), overloads, decorators, properties, `__all__` ordering, `autodoc_mock_imports` |
| **H9d** | ✅ Feed real member lists back into `autogen::generate`, retiring the current empty-member accepted deviation |

**Gate:** mirror the `test_ext_autodoc/` cases that do not require the
full Python extension pipeline.

**H9a landed as:** `src/sphinxdocrs/src/autodoc_runtime.rs` (new file)
— `introspect_module(module_name, mock_imports) -> ModuleIntrospection`
and `introspect_class(module_name, class_name, mock_imports) ->
ClassIntrospection`, both going through `Python::attach` + the stdlib
`inspect` module (`getdoc`, `getmembers`, `ismodule`/`isclass`/
`isfunction`/`isbuiltin`/`isroutine`, `signature`) rather than
hand-rolled reflection. `install_mock_imports` seeds
`sys.modules[name] = unittest.mock.MagicMock()` for each configured
`autodoc_mock_imports` entry and all of its parent packages, matching
upstream's `mock()` context manager behavior for unimportable optional
dependencies. `__all__` is read directly off the imported module object
(`.getattr("__all__").extract::<Vec<String>>()`) when present and used
to filter which members upstream would call "documented by default".
`MemberInfo`/`MemberKind` carry a `str(inspect.signature(obj))` string
per member so the render step never needs to re-derive a signature for
runtime-sourced members.

**H9b/H9c landed as:** a full rewrite of `src/sphinxdocrs/src/autodoc.rs`
(452 → ~1200 lines). `AutodocOptions` (`members`/`undoc_members`/
`private_members`/`special_members`/`inherited_members`/
`exclude_members`/`member_order`/`typehints`) plus
`AutodocOptions::from_option_pairs` parses directive option
name/value pairs the same way `Documenter.options` does (bare flag ⇒
"all", comma list ⇒ explicit names). `select_members` ports
`Documenter.filter_members`'s option-interaction rules faithfully:
explicitly-`Named` members bypass the `undoc_members` filter,
`exclude_members` always wins last, and `member_order` sorts
Alphabetical/`Bysource` (by parse order)/`Groupwise` (by kind, then
name) exactly as upstream's three modes do. Signature fidelity added
`format_signature_with_hints`/`render_param` (inline type hints,
`autodoc_typehints = "signature"` and `"description"` both render
inline — an accepted deviation, see below), extended `render_expr` with
`Expr::Subscript`/`Expr::BinOp`/`Expr::Tuple`/`Expr::List`/
`Expr::UnaryOp` (needed for `Optional[int]`, `int | None`, tuple/list
defaults, `-x` defaults), and `function_kind`/`is_exception_class`
detect `@staticmethod`/`@classmethod`/`@property` decorators and
`Exception`/`*Error` base classes to pick the right `py:` directive
(`staticmethod`/`classmethod`/`property`/`function`/`method`/`class`/
`exception`). Fixed a latent pre-existing bug in `render_expr`'s numeric
literal case in the process: `format!("{:?}", n.value)` on
`ruff_python_ast::Number::Int` produces a Debug string like `"Int(0)"`,
and the old code only stripped the `"Int("` prefix, leaving a stray
trailing `)` in every rendered integer default — invisible before
because the one test that exercised it (`e=5`) used `.contains()`,
which doesn't catch a trailing `)`. Now matches on `Number::Int/Float/
Complex` directly and uses `int::Int`'s real `Display` impl.

**H9d landed as:** `StubContext::from_entry_runtime(entry,
mock_imports)` in `src/sphinxdocrs/src/autogen/generate.rs` — same
shape as `StubContext::from_entry`, but calls
`autodoc_runtime::introspect_module`/`introspect_class` and fills
`functions`/`all_functions`/`classes`/`all_classes`/`exceptions`/
`all_exceptions`/`modules`/`all_modules`/`attributes`/`all_attributes`/
`methods`/`all_methods` from the real introspection result, falling
back to `from_entry`'s all-empty heuristic when the target isn't
importable (never a hard error — matches H9a's own fallback
philosophy). `generate_stub_runtime`/`generate_stubs_runtime` are the
corresponding file-writing entry points (a shared private `write_stub`/
`generate_stubs_impl` helper avoids duplicating the existing
`generate_stub`/`generate_stubs` file-diffing logic); `bin/
sphinx_autogen.rs` now calls `generate_stubs_runtime` instead of
`generate_stubs`, so the CLI's stub files get real member lists in
`.. autosummary::` blocks whenever the target module/class can actually
be imported. `generate_stub`/`generate_stubs` (empty-member heuristic)
are kept as-is for callers that don't want to pay the PyO3 import cost.

**Accepted deviations (documented in `autodoc.rs`'s module doc
comment):**
- `:inherited-members:` is parsed into `AutodocOptions` but not expanded
  into base-class members — the static AST path has no MRO to walk, and
  the runtime path doesn't chase it either.
- Overload sets (`@overload`-decorated function groups) render only the
  last definition, mirroring Python's own runtime name-shadowing
  behavior rather than upstream's multi-signature block rendering.
- `autodoc_typehints = "description"` is treated identically to
  `"signature"` (inline) rather than moved into the body as a separate
  `:type:`/`:rtype:` field list.
- Static-path `__all__` extraction (`extract_module_all`) only handles
  a plain `__all__ = [...]`/`(...)` assignment of string literals — no
  `__all__ += [...]`, conditional branches, or computed lists. The
  runtime path (`ModuleIntrospection.all`) has none of these
  limitations since it reads the real attribute off the imported
  module.
- `is_exception_class` (static path) is a name heuristic (`Exception`/
  `BaseException`/`*Error` in the base-class list) rather than true MRO
  inspection; the runtime path (`introspect_class`) uses real
  `issubclass()` and has no such limitation.

Verification: `cargo test -p sphinxdocrs` (711 lib tests + all
integration-test binaries) and `cargo clippy -p sphinxdocrs
--all-targets -- -D warnings` are both clean.

H9 is complete for the existing Python autodoc contract only. It does not
mean that a Rust or Lean source tree can be passed to `autodoc`; those
language adapters share the H14 declaration model and are gated separately.

### Tier H10 — highlighting

The shared `docutilsrs` parser now dispatches `code`/`code-block`/
`sourcecode` through native `pygmentsrs` first, with the existing Python
bridge as fallback; Sphinx `automodule` expansion feeds generated
docstrings through the same path, and Sphinx `highlight` state supplies the
configured language to unlabeled code blocks. Sphinx-compatible alias
normalization now covers `py`/`py3`/`python3`/`default`, Python console
detection, `pycon3`, and literal `none`/`text` modes; `guess` uses upstream
Pygments when available. A Sphinx-side matrix now exercises representative
Python, JavaScript, Rust, JSON, HTML, CSS, Bash, SQL, YAML, and Markdown
blocks. The current `pygmentsrs` inventory reports 512 native lexers and zero
transpilable lexers remaining, so lexer breadth is no longer the blocker.
**Remaining gate:** match Sphinx's lexer-error logging, relaxed retry,
`raiseonerror`, and location-rich diagnostics beyond docutils' code-block
path and byte-parity-tested highlighted output.

### Remaining H5/H10 completion plan

The shared doctree now has typed extension attributes, structural
`PendingXref` nodes, writer serialization, and in-place resolution for
supported roles. Do not schedule those model changes again. The open work is
the remaining directive state-machine contract, broader role/event parity,
and Sphinx highlighting diagnostics and fixture coverage.

#### Phase 1 — shared directive execution context

Create a Rust-owned `DirectiveContext`/`PythonDirectiveContext` boundary for
the parser invocation. It should carry source path, absolute line number,
block text, content offset, reporter, state, state-machine access, and the
directive's parsed argument/content lines. Replace the current ad-hoc Python
object with a PyO3 facade implementing the small state APIs used by real
docutils directives (`nested_parse`, `inline_text`, `document`, `reporter`,
and state-machine line access). Keep unsupported mutation methods explicit and
fail with a structured system message rather than silently returning `None`.

Move option parsing into a reusable `DirectiveOptions` helper:

1. Parse option fields and body with source line numbers preserved.
2. Apply `option_spec` converters, including flag options and converters that
   raise `ValueError`.
3. Enforce `required_arguments`, `optional_arguments`, `final_argument`, and
   `has_content` before constructing the Python class.
4. Return docutils-compatible system messages for malformed arguments/options.

Gate: directives covering `nested_parse`, a flag option, a typed option, an
invalid option, required/optional arguments, and a no-content violation must
match the upstream doctree or diagnostic output.

#### Phase 2 — typed extension-node model (implemented; edge coverage remains)

`docutilsrs::doctree::NodeAttributeValue` now represents strings, booleans,
signed/unsigned integers, floats, lists, maps, `None`, and informational
`Opaque` fallbacks. Extension nodes preserve class names, child order, and
typed attributes through doctree serialization; writers and the Python
boundary consume the typed model. `tests/extension_node.rs` includes typed
visitor attributes and nested children.

Remaining tests belong to integration coverage, not another model rewrite:
add one Python Directive/role fixture that returns a nested node with typed
attributes, verify the same doctree before/after persistence, and assert that
opaque values are not executed or emitted as arbitrary markup. Keep the
existing string-only cache compatibility and explicit `Opaque` limitations
documented.

#### Phase 3 — structural pending-xref lifecycle (implemented for supported roles)

The parser and writers now support `NodeKind::PendingXref`, and
`BuildEnvironment::resolve_xref_nodes` replaces supported pending nodes in
place before output. Source-scanned `pending_xrefs` remains compatibility
metadata; cached intersphinx fallback is also implemented. Existing
`domains_{std,rst,py,js}.rs` and environment tests cover the supported
resolution paths, including idempotence and cached inventories.

Port the remaining upstream cases for explicit/implicit titles, `~`
shortening, `!` link disabling, unresolved references, domain-specific roles,
and `missing-reference` callbacks. Use
`src/sphinx/tests/test_roles.py`,
`src/sphinx/tests/test_domains/test_domain_{std,py,c,cpp}.py`, and
`src/sphinx/tests/test_ext_intersphinx/test_ext_intersphinx.py` as the source
map. Assert serialized doctree shape and final HTML/XML, not only the
resolution-report list. The event hook and unsupported roles remain open;
do not describe the node model or supported in-place lifecycle as pending.

#### Phase 4 — highlighting parity matrix

Build a fixture-driven matrix from the upstream Sphinx highlighting tests and
the native lexer inventory, rather than only checking that a token class is
present. For each selected language, compare normalized token spans and final
HTML markup between Python Sphinx/docutils and Rust:

- select the top languages by upstream test coverage plus the highest-use
  native lexers, including aliases and `none`/plain-text cases;
- cover explicit `code-block`, unlabeled blocks after `highlight`,
  `sourcecode`, `automodule` docstrings, empty input, trailing newlines,
  unknown languages, and lexer errors;
- map behavior tests to `src/sphinx/tests/test_highlighting.py`,
  `test_builders/test_build_html_highlight.py`, and
  `test_directives/test_directive_code.py`; add focused cases for lexer-error
  logging, relaxed retry, `raiseonerror`, and source-location diagnostics;
- normalize only generator/source-path noise, never token classes or span
  boundaries;
- run the matrix behind `test-parity`, with a fast native smoke subset in the
  default test suite.

Gate: every selected language must either be byte/span identical or have an
explicit compatibility record naming the accepted deviation and fallback
path. Add a CI artifact containing the first differing token/span for failed
cases.

#### Delivery order and risk controls

Land Phase 1's directive-context and option-validation work first. Extend
Phase 2's typed-node and Phase 3's xref tests only for uncovered return paths
or compatibility cases; neither phase requires another `NodeKind` migration.
Land Phase 4's Sphinx-specific highlighting diagnostics and parity matrix
against the existing parser/doctree. Keep the Python fallback available,
use feature-gated parity tests where upstream Sphinx is required, and update
serialization and every writer together if a genuinely new `NodeKind` is
needed.

### Detailed plans for remaining directive and highlighting work

Directive execution and highlighting have different risk profiles and should
stay separately reviewable. The typed node model is already persisted; do not
reopen that migration as part of the highlighting work. Do not use the
highlighting suite to justify lossy node conversion or delay Sphinx-specific
error parity until every lexer reaches native parity.

#### A. Typed extension-node model — implemented; integration edges remain

The current boundary is `NodeKind::Extension` with a deterministic
`BTreeMap<String, NodeAttributeValue>`. The value model covers strings,
booleans, signed/unsigned integers, floats, lists, maps, `None`, and
informational `Opaque` fallbacks. Python node lowering, doctree serialization,
Python exposure, and writer visitor arguments use the typed representation.
`docutilsrs/tests/extension_node.rs` includes nested children and typed
visitor attributes.

Do not repeat the model migration. Port or add only the missing boundary
cases: a Python directive and a role returning nested nodes with typed
attributes; supported-type `PyNode.attributes` round trips; deterministic
doctree persistence; old string-valued cache compatibility; and explicit
checks that `Opaque` values are not executed or emitted as arbitrary markup.
Keep opaque Python objects documented as informational rather than lossless
values. Completion evidence is the focused `docutilsrs` extension-node suite
plus the Sphinx directive/role integration fixture.

#### B. Broader highlighting parity fixtures

**B1. Establish a fixture format independent of rendered HTML.** Add a
feature-gated fixture test module, preferably under
`src/docutilsrs/tests/highlighting_parity.rs` with a shared helper usable by
`sphinxdocrs`. Each case should contain a case id, language and aliases,
source bytes, highlight mode/backend, expected normalized spans, and expected
final literal-block structure.

The canonical comparison object should be the normalized `Span` stream from
`docutilsrs::code_block::tokenize`: `(optional class, exact text bytes)`. A
second assertion should compare the emitted doctree or HTML fragment so span
parity cannot hide a writer or newline regression.

Generate expected data with the exact upstream Python environment used by the
repository, including Pygments and docutils versions. Store JSON fixtures in
`tests/fixtures/highlighting/` with source text encoded losslessly; do not
embed escaped source literals in Rust where trailing newlines become
ambiguous.

**B2. Select the matrix deliberately.** Include Python, JavaScript, Rust,
C/C++, Java, Go, SQL, JSON, YAML, HTML/XML, CSS, Bash, Markdown, RST, and
plain text; at least one alias per selected lexer; one native-only and one
Python-fallback lexer; empty, one-line, multiline, Unicode, and final-newline
sources; `text`, `none`, omitted language with `highlight`, `code-block`, and
`sourcecode` directives; unknown languages, disabled Pygments, missing native
lexers, and malformed source that lexers tokenize with error tokens.

Select the initial 20-30 cases from the native lexer inventory and upstream
Sphinx highlighting tests, then grow the matrix only when a regression or a
newly ported lexer warrants a fixture. Keep aliases as separate cases because
alias resolution is part of the behavior under test.

**B3. Compare both backends and classify deviations.** For each case run:

1. Python Pygments directly, recording token names and values.
2. `pygmentsrs::lex_with_backend(..., Backend::Rust)` when a native lexer is
  registered.
3. `docutilsrs::code_block::tokenize`, exercising native-first dispatch,
  normalization, newline stripping, and fallback behavior.
4. The Rust and Python document paths for final literal-block output.

Normalize only process/version paths and fixture metadata. Do not normalize
token class names, span boundaries, token text, Unicode code points, or
trailing-newline behavior. When native and Python streams differ, record the
case as `native deviation` only if the Python fallback remains available and
the difference is documented with the first differing span.

**B4. Make failures actionable and gate them in stages.** The parity helper
should report case id, backend, first differing span index, expected/actual
class, and a byte-safe representation of expected/actual text. Add a default
fast smoke set for native lexers, a `test-parity` full matrix requiring
upstream Python dependencies, a CI artifact containing normalized
expected/actual streams for failures, and a fixture update command that
refuses to overwrite expected data unless explicitly requested.

The phase is complete when all selected fallback cases are exact, all native
cases are exact or have explicit deviation records, and final `code-block`
and `sourcecode` output agrees for every case. Token-class presence alone is
not a passing criterion.

#### Recommended sequencing

1. Land the typed value enum and recursive conversion tests without changing
  writer output for existing string-only extensions.
2. Migrate serialization and `PyNode.attributes`, then update visitors and
  writers with compatibility tests.
3. Add the highlighting fixture schema and upstream generator using the
  Python fallback as the oracle.
4. Run the matrix against native lexers, fixing normalization and alias
  handling before adding new lexer ports.
5. Promote stable cases into default smoke tests and retain the full matrix
  behind `test-parity`.

The two streams can be developed in parallel after the fixture format is
defined, but their completion gates should remain independent: typed-node
fidelity is a doctree compatibility milestone, while highlighting parity is a
lexer and writer compatibility milestone.

### Tier H11 — parity matrix (harness complete; parity incomplete)

`src/sphinxdocrs/tests/parity.rs` now builds two self-contained fixture
document sets with every builder in `NATIVE_BUILDERS` (24 combinations),
using isolated doctree and output directories for Python Sphinx and
`sphinx-build-rs`. The recursive output trees are normalized for timestamps,
generator metadata, temporary fixture paths, and JSON object ordering, then
compared through one deterministic, content-sensitive snapshot report. Exit
codes remain strict; known native output-shape deviations are recorded as
missing, extra, or changed artifacts rather than being silently discarded.

`make parity` runs the feature-gated parity test, and the dedicated CI
`parity` job installs upstream Sphinx/Pygments and runs the same command.

#### H11 parity-gap remediation plan

The H11 snapshot is a deterministic gap report, not a claim that every
native builder is byte-identical to Python Sphinx. The current report has
four useful categories:

1. `linkcheck` is already exact for both fixtures and should remain the
   control case.
2. Metadata-only differences include timestamps, generator comments,
   temporary source paths, JSON key ordering, and builder cache formats.
3. Artifact-shape differences include `_sources`, theme assets, search and
   index pages, per-document catalogs, and project-level LaTeX/manpage files.
4. Content differences include HTML-family layouts, text heading rules,
   XML/pseudo-XML node metadata, JSON page context, and changes reports.

Do not update the snapshot wholesale to make the test green. First classify
each difference as exact, fixed, or an explicitly recorded accepted
deviation. The target is a small deviation record containing only deliberate
compatibility limits, with unexpected path or content changes failing the
matrix.

##### H11.1 Shared output contract and normalizer

Before changing individual builders, centralize the output contract used by
`tests/parity.rs` and the builder implementations:

- define the expected behavior for `index`, `guide`, `guide/index`, and
  nested document names;
- test `html_copy_source`, `html_use_index`, `html_domain_indices`, and
  `html_extra_path` explicitly in fixture configuration;
- centralize source-copy paths, directory-layout paths, search/index target
  URIs, and generated metadata handling;
- keep JSON canonicalization, timestamp replacement, generator replacement,
  and temporary-root replacement field-aware and limited to known metadata;
- report `accepted_deviation`, `missing_in_rust`, `rust_only`, and `changed`
  separately instead of representing every difference as an opaque digest.

The normalizer must never hide HTML, XML, text, token, or asset differences.
Python pickle versus Rust JSON environment persistence remains an accepted H8b
deviation unless a future decision explicitly requires reproducing pickle.

##### H11.2 HTML, dirhtml, and singlehtml

and structured HTML writer/theme differences. WebMCP script/manifest artifacts
Status: **partial**. HTML/dirhtml/singlehtml path-aware rendering, structured
inventory and search-index fixture parity, same-provenance HTML asset checks,
and the strict native fixture matrix pass. The latest gated external-document
run passes 11 of 15 cases; HTML-content and generated-tree residuals remain.
H11.2 is still open for broader search-index semantic fixtures and structured
HTML writer/theme differences. WebMCP script/manifest artifacts are intentional
native-only additions and remain visible in the parity matrix.

**H11.2a: artifact contract and metadata**

- Implemented the shared `HtmlOutputLayout` contract for builder name,
  physical page path, target URI, `file_suffix`, `link_suffix`, and content-root
  depth. HTML, dirhtml, singlehtml, real-theme rendering, and static-template
  context now consume the same layout values; singlehtml's root/unknown-page
  rules remain builder-specific.
- Match `.buildinfo`'s stable header/comments and normalize only the volatile
  `config:` and `tags:` identity values. Regressions prove other lines remain
  significant.
- Direct layout assertions cover root, nested and `*/index` documents, plus
  `search`, `genindex`, and `py-modindex` in flat and directory layouts.

**H11.2b: theme assets and page serialization**

- The parity snapshot records Python Sphinx CLI/display versions, Alabaster,
  Pygments, and Snowball stemmer versions, the Rust `pygmentsrs` and
  `rust-stemmers` versions, and SHA-256 hashes for Sphinx's copied stemmer JS.
  The shared-provenance HTML-family assets are asserted byte-identical in the
  builder matrix, and a dedicated Alabaster fixture verifies its CSS plus
  Pygments/search assets. Python Snowball and Rust stemmer versions remain
  distinct producers and are recorded rather than normalized.
- `documentation_options.js` receives Sphinx's builder, suffix, source
  availability, and source-link suffix context; focused tests cover the
  html-family suffix contract.
- Decide whether native output uses upstream stemmer/language assets or a
  native implementation. Do not mix the two in one build. The selected policy
  must cover `base-stemmer.js`, `english-stemmer.js`, and `language_data.js`
  together.
- Make Pygments CSS style, selector prefix, and trailing newline explicit.
  Compare generated CSS after style selection so a version mismatch cannot
  masquerade as a renderer defect.
- Real-theme builds remove the embedded-only `sphinxdocrs.css`; the fallback
  theme retains it and has separate coverage.
- Compare normalized DOM structure for `index.html`, `guide.html`,
  `guide/index.html`, and the search page before attempting byte parity. The
  basic dirhtml fixture is clean; remaining basic HTML/singlehtml page diffs
  are WebMCP script injection, while structured fixtures still expose shared
  HTML5 writer/theme differences.
- Synthetic search pages now use the real `search.html` theme template,
  `searchtools.js`, `language_data.js`, `searchindex.js`, `pagename`, builder,
  empty source metadata, no document-only viewport tag, and Sphinx's display
  version. The remaining search-page fixture delta is its WebMCP script.

**H11.2c: inventory semantics**

- Decode both `objects.inv` files in the harness and compare project, version,
  object type, name, priority, URI, and display name as structured rows. The
  basic and structured fixture rows now match for html, dirhtml, and singlehtml.
- The native writer includes standard document and virtual label objects with
  deterministic ordering; singlehtml document rows use `#document-*` targets.
  The `$` anchor abbreviation is limited to URI fragments that directly end in
  the object name, preserving merged-page IDs.

**H11.2d: search-index semantics**

- The parity harness parses `searchindex.js` as `Search.setIndex()` JSON,
  compares semantic values before serialized bytes, and preserves array order.
  Basic and structured fixtures match; the H14-only `sourceobjects` field
  remains available from the general JSON API but is omitted from Sphinx's JS
  payload.
- Continue aligning environment-version keys, document ordering, filenames, title terms,
  body terms, stemming, stopword filtering, `alltitles`, object entries, and
  index entries with Sphinx's `IndexBuilder` inputs.
- Added the feature-gated `search_index_semantics_cover_extended_fixture` with
  repeated body terms, a title-only term, a nested document, a Python function
  object, and a simple `.. index::` entry. It asserts exact shared docname,
  filename, title, titleterm, alltitle, repeated-term, and simple-index-entry
  semantics, plus object presence on both sides.
- Remaining search differences are bounded to known model limits: Python
  indexes words from index-directive source text that the native doctree does
  not retain, and native domain objects keep the H3d default-priority/raw-name
  deviations. Complex index sub-entry details remain under H5e.

**H11.2e: close the external HTML residuals**

Keep the strict fixture matrix and 100% semantic-comparison thresholds intact.
The four previously identified `otherdocs.rs` residuals below were resolved
by their owning output contracts; this does not close the full external
matrix. The latest recorded matrix is 11/15, with remaining HTML-content and
generated-tree differences noted in the verification summary:

1. Resolved: `build_otherdocs_parity::case_2` (`src/sphinx/doc`) reported a
  stale Rust progress snapshot: native viewcode now emits `_modules` pages, but
  the committed Rust tree snapshot predates them. The Python and Rust trees are
  snapshotted separately; only the Rust progress snapshot was refreshed,
  leaving the Python reference unchanged and classifying Python-only artifacts
  separately.
2. Resolved: `build_otherdocs_index_html_content_parity::case_1` (`docs`) differed
  after `normalize_html_for_diff` replaced the numeric Sphinx version but left
  the native `+/commit` suffix (`Sphinx VERSION+/...`). The comparator now
  normalizes the complete display-version token, with final, plain commit, and
  HTML-escaped commit suffix regression cases. Generated footer content stays
  intact; this was a normalizer defect, not a renderer or source-link change.
3. Resolved: `build_otherdocs_index_html_content_parity::case_2`
  (`src/sphinx/doc`) had a Python-only root `Sphinx` item in the `sphinx13`
  local “On this page” TOC, linking to `#` above the root sections. The
  document-title entry is preserved for this theme's local TOC, without
  injecting it into the global pages toctree or adding page-name-specific
  logic.
4. Resolved: `build_otherdocs_index_html_content_parity::case_4`
  (`src/jinja2/docs`) used `sandbox.html#module-jinja2.seccomp`,
  `#module-jinja2.resource_limits`, `#module-jinja2.path_sandbox`, and
  `extensions.html#module-jinja2.ext` in Python, while Rust targeted heading
  slugs. Module/section anchors are now preserved in theme and inline toctree
  entries rather than recomputed from visible heading text.

Focused regressions cover snapshot stability, version normalization, root
sidebar context, and module-anchor preservation. The obsolete root-TOC spacing
normalizer was removed after case 2 passed without it. The full
`test-build-extdocs` suite and strict native fixture matrix are recorded below.
Completion requires all 15
external cases to pass, the Rust tree progress snapshot to match the verified
generated Rust tree without `INSTA_UPDATE` on the second run, the Python
reference snapshot to remain unchanged, and the strict native fixture matrix
to stay green. Keep WebMCP-only artifacts as the existing explicit deviation;
do not add page exclusions or relax comparator thresholds.

Completion gate for H11.2: no unexpected path or missing/extra artifact
entries; structured inventory and search comparisons pass; same-provenance
assets are byte-identical; and remaining HTML differences are either zero or
explicitly documented renderer/theme provenance deviations.

**Progress (partial, verified):**

- Fixed the `LINK_SUFFIX` bug in `theme_render.rs`'s `build_global_context`
  and `theme_static.rs`'s `build_render_context`: both previously derived
  `link_suffix` from a `(builder, file_suffix, link_suffix)` match keyed on
  `PathStyle`, giving dirhtml a distinct (wrong) `link_suffix`. Real
  `DirectoryHTMLBuilder` (`sphinx/builders/dirhtml.py`) never overrides
  `link_suffix` — only `get_target_uri`/`get_output_path` differ; `link_suffix`
  stays equal to `out_suffix` (`.html`) for html, dirhtml, and singlehtml alike
  (`sphinx/builders/html/__init__.py`'s `init_templates`). Verified against a
  real `sphinx-build -b dirhtml` run's `documentation_options.js`.
- Added two regression tests (`build_global_context_link_suffix_is_html_for_dirhtml_too`
  in `theme_render.rs`, `link_suffix_is_html_for_every_html_family_builder` in
  `theme_static.rs`) looping over html/dirhtml/singlehtml and asserting
  `link_suffix == ".html"` for all three.
- Verified via `cargo test -p sphinxdocrs --lib` (733 passed at the time, 0
  failed) and byte-identical `documentation_options.js` output for all three
  html-family builders against real `sphinx-build`, using the exact
  `PARITY_CONF`-equivalent fixture settings.
- Added upstream stemmer provenance and language-data rendering: readable
  stemmers now come from Sphinx's `non-minified-js`, minified stemmer code and
  stopwords are embedded in `language_data.js`, and the basic theme's
  `NoneStyle` is used for `pygments.css`. The fallback `sphinxdocrs.css` is
  removed whenever a real theme is resolved.
- Added direct HTML builder coverage for both sides of that stylesheet
  contract: real-theme pages do not emit or link `sphinxdocrs.css`, while the
  embedded fallback still emits and links it.
- Removed the obsolete `_static/sphinxdocrs.css` exception from the strict
  HTML page-set parity test; unexpected Rust-only pages are now reported.
- Added root-toctree relation repair, viewport `metatags`, deterministic
  theme asset ordering, and JSON-specific `FILE_SUFFIX` handling. The
  `documentation_options.js` context now reports `.fjson` for the JSON
  builder and `.html` for html/dirhtml/singlehtml.
- Added Sphinx-compatible local asset checksum query strings, registered CSS
  and JavaScript attributes, and `async`/`defer` loading-method rendering to
  the real-theme asset tags. `tests/builders.rs` now runs the checksum and
  attribute contracts as regular black-box tests.
- Restored Sphinx's default `metatags` value for every real theme: themes that
  emit their own viewport in the inherited layout receive both upstream tags,
  including the custom `sphinx13` and `jinja` fixtures. Added a focused
  real-theme regression for the duplicate viewport contract.
- Matched Sphinx's preserved top-level-section read mode for RST doctrees,
  section-derived page titles, section header links, comment omission, inline
  literal markup, external reference classes, empty toctree wrappers, and
  line-oriented block formatting. Added focused regressions in the docutils
  HTML writer and external-doc harness.
- Resolved dotted Pygments style declarations such as
  `alabaster.support.Alabaster`, producing byte-identical Alabaster
  `pygments.css` for the current external fixture.
- Matched the upstream HTML5 literal wrapper for resolved RST-domain cross
  references and applied `.. highlight::` state to following implicit literal
  blocks, including the `highlight-rst` wrapper. Focused regressions cover the
  cross-document `:rst:dir:` link and a built RST page; H11.2 remains partial.
- Added Alabaster's page-context version value and normalized only the native
  WebMCP script and `-sphinxdocrs` footer marker in strict HTML content parity.
- Passed the active HTML-family path style into local TOC rendering, preserving
  directory targets for dirhtml pages instead of emitting flat `.html` links;
  `theme_render` now covers this nested navigation contract directly.
- Preserved `html-page-context` listener mutations for the synthetic search page
  before rendering `search.html`, matching the normal page event path and
  covering the behavior with an extension-backed integration test.
- Matched Sphinx's compact, recursively key-sorted `searchindex.js` JSON
  serialization while preserving array order; focused search tests now cover
  nested key ordering and the `Search.setIndex(...)` wrapper. Environment-backed
  indexing now resolves toctree labels and projects version-modified directive
  labels into the searchable terms, matching Sphinx's transformed doctree.
  The fixture parity matrix no longer reports a `searchindex.js` deviation.
- Added page-local `next`/`previous` entries to the real-theme `rellinks`
  context, restoring the basic theme's related-navigation links and access
  keys for ordinary HTML-family pages.
- Matched the basic theme's synthetic search-page sidebar context (`None`),
  preserving its empty sidebar wrapper while keeping search-page navigation
  suppressed. Search pages use Sphinx's display version and omit the extra
  document viewport tag; the remaining fixture search-page difference is the
  native WebMCP script.
- Preserved `refexplicit` while lowering parsed Sphinx cross-reference roles,
  so explicit-title `:ref:` links resolve through anonymous labels as in
  upstream. Resolved references now emit `std std-ref` (and the corresponding
  domain class) while unresolved roles retain the `xref` marker. Added parser
  and environment regressions for both contracts.
- Matched the shared HTML5 writer's transition, epigraph, container, and
  admonition block structure closely enough to advance the focused
  `src/sphinx/doc` content diff. Figure alignment/classes and IDs, image target
  wrappers and `_images` copying, captions, and legacy-theme stylesheet
  checksums now match the focused external case. The remaining first
  differences are legacy block serialization and shared smart-quote/anchor
  behavior.
- Added focused figure metadata and target-wrapper coverage in
  `docutilsrs/tests/user_features.rs`. Native HTML builds now preserve figure
  alignment/classes, deterministic IDs, image targets, captions, dimensions,
  and local image files under `_images/`.
- Wired `html_css_files` through raw `conf.py` loading and the native theme
  context, and copy the bundled `graphviz.css` when `sphinx.ext.graphviz` is
  enabled. Existing local asset checksum rendering now applies to configured,
  theme, and extension stylesheets alike. Focused configuration and figure
  regressions pass; the full 15-test external gate still reports the known
  HTML/tree residuals and no aggregate snapshot was updated.
- Matched Sphinx's full breadcrumb ancestor chain for themed pages, omitting
  only the configured root document and preserving root-to-nearest order;
  nested parent-chain behavior is covered by a focused renderer regression.
- Matched singlehtml's known-document URI contract: merged-page documents now
  target `#document-{docname}`, while unknown additional pages retain their
  standalone `.html` targets; merged fragment IDs and WebMCP manifest URLs now
  use the same `document-` anchor prefix, with focused unit, integration, and
  application coverage exercising the contract.
- Corrected singlehtml's merged-page title selection to distinguish an actual
  document title from the renderer's docname fallback. Real-theme singlehtml
  uses `html_title` even for a titleless root, while the embedded fallback keeps
  its `Contents` fallback.
- Preserved parsed image `width` and `height` attributes in native HTML5
  output, with a focused writer regression covering dimensioned images.
- Corrected themed `toc` semantics to use only the current document's section
  headings, excluding document-level toctree children; singlehtml uses the
  global tree with `toctree-lN` classes, and root document-title entries are
  omitted from real-theme local sidebars while child section links are kept.
- Added structured `objects.inv` comparison in `parity.rs`. Inventory rows
  now include virtual standard labels (`genindex`, `modindex`, `py-modindex`,
  and `search`), standard-document entries, target URIs, priorities, and
  deterministic name/type ordering. Compression-only differences are no
  longer mistaken for row-semantic differences.
- Added environment-backed search-index reuse and case-preserving tokenization
  so native `terms` retain Sphinx's post-stemming fallback behavior. The
  parity matrix no longer reports inventory or searchindex.js differences.
- Removed H14 `sourceobjects` from `SearchIndex::to_js` while retaining it in
  `to_json`, matching Sphinx's `Search.setIndex` schema without breaking the
  native source-index consumer.
- Routed singlehtml through the real resolved theme and assembled a merged
  doctree by inlining child documents at their toctree nodes. The merged body
  now has Sphinx's section nesting, document targets, wrapper, global TOC
  classes, singlehtml title context, and root-page URI. The native WebMCP
  script/manifest remain intentional extra artifacts.
- Passed the active builder into doctree xref/toctree expansion so dirhtml
  links use directory targets. The basic dirhtml parity fixture is now clean;
  structured dirhtml still exposes writer-level markup differences.
- Matched the stable `.buildinfo` comments and narrowed normalization to only
  the `config:` and `tags:` hashes; unrelated buildinfo changes remain visible.
- Preserved Sphinx's safe HTML `accesskey` attributes through a native Jinja
  global that resets per page and emits each key once, matching the upstream
  context helper. The focused renderer regression covers duplicate and empty
  keys. The Jinja2 external fixture no longer reports its `I`/`N` access-key
  mismatch; its remaining differences are image/theme markup and legacy-theme
  block serialization.
- Honored real-theme `toctree()` keyword arguments for `maxdepth`, `collapse`,
  and `titles_only`, preserving directive captions and per-directive depth
  defaults. Global theme entries now include stored document section headings
  when the theme requests them, while page-local TOCs retain Sphinx's root
  document anchor and unclassed section markup. Focused coverage now includes
  bounded depth, collapsed branches, captioned groups, titles-only trees, and
  overline-style preserved document titles. The Sphinx external case no longer
  reports a TOC-tree or root-anchor mismatch; hidden-node provenance remains an
  accepted `includehidden` limitation.
  Also matched the default `html_title` separator when `release` is empty. A
  minimal basic-theme search-page comparison now differs only by the native
  WebMCP script; its footer uses the vendored Sphinx display version.
- Closed the four H11.2e external residuals: refreshed only the native
  `_modules` tree snapshot, normalized escaped Sphinx commit versions, preserved
  the `sphinx13` root local-TOC entry, and kept Jinja module anchors in both
  theme and inline toctrees. The root-TOC whitespace normalizer was removed
  after the Sphinx external case passed without it.
- The final `test-build-extdocs` run reported 16 passed and no failures. Docs
  requiring unavailable optional packages, plus the absent `pygmentsrs/docs`,
  were skipped by their preflight checks. The strict
  `native_builder_fixture_parity_matrix` also passed; broader H11.2 work remains
  partial.
- Fixed Python extension event initialization parity: `config-inited` now
  receives the live config facade, and the app/environment facades expose the
  paths, discovered documents, and `emit_firstresult` surface needed by the
  real Sphinx/Jinja builds. First-result dispatch now returns the earliest
  non-`None` Python listener result in priority order. The focused
  first-result regression and all 9 `events_app` integration tests pass. The
  external-document matrix's current 11/15 status is recorded above.
  Return-value transport from native Rust listeners remains an event-bridge
  deviation.

##### H11.3 Text, XML, and pseudo-XML writers

Use the `docutilsrs` writers behind `builders/text.rs`, `builders/xml.rs`, and
`builders/pseudoxml.rs` as a separate parity slice. The current gaps show:

- different section underline selection and duplicated document titles in
  text output;
- Python source metadata and generated comments in XML output;
- Python `source` root attributes versus Rust `ids`/`names` in pseudo-XML;
- possible differences in prolog, doctype, escaping, and whitespace.

Resolve in this order:

1. Preserve source path, line, rawsource, ids, and names consistently during
  parser/doctree lowering.
2. Make the text writer choose the same section underline width/style as
  Python and emit the document title exactly once.
3. Match XML prolog, generated comment, doctype, root attributes, source
  metadata, and escaping before comparing descendant nodes.
4. Match pseudo-XML root attributes (`source` versus `ids`/`names`) and then
  whitespace/attribute ordering.

Add byte-parity fixtures for headings, nested sections, lists, notes, code
blocks, and source metadata. Keep the existing stack-safety tests unchanged.
Completion requires writer-specific structural assertions plus byte parity for
the fixture cases, not merely a refreshed snapshot.

**Progress (partial, verified):**

- Added `docutilsrs::parse_rst_with_options` (plus a `TitlePromotion` enum),
  used with `TitlePromotion::Preserve` by `builders/text.rs`,
  `builders/xml.rs`, and `builders/pseudoxml.rs` only; `parse_rst_with_source`
  keeps its exact prior name/signature/behavior (`TitlePromotion::Promote`)
  for every other caller. Real Sphinx sets
  `doctitle_xform = False` / `sectsubtitle_xform = False`, so it never
  promotes a lone top-level section into `Document.title` the way plain
  docutils does; the old `parse_rst_with_source` (title promotion on) is
  still used unchanged by `html.rs`/`environment.rs`/`json.rs`, which key off
  the promoted `Document.title` field and would need a title-extraction
  rewrite before they can switch — deferred, not attempted.
- Fixed `text_writer.rs`: removed duplicate document-title rendering, and
  corrected `SECTION_UNDERLINES` to Sphinx's real `text_sectionchars` default
  (`*=-~"+\``, 7 chars, verified against a live `sphinx-build -b text` run)
  instead of docutils' 4-char default.
- Fixed `xml_writer.rs`: emits a generator comment so the parity normalizer's
  `<!-- GENERATED -->` canonicalization applies on both sides.
- Result: `guide.txt`/`reference.txt` are now byte-identical to Python in the
  parity matrix (removed from the deviation list entirely). `index.txt` and
  the `.xml`/`.pseudoxml` outputs still have accepted deviations, but the
  byte-diff offset moved substantially later (title/underline/comment/ids
  sections now match). `TextBuilder::build_all` now renders its stored,
  resolved doctree, and the text writer emits visible `Reference` text in
  block/list position. A feature-gated Python/Rust fixture verifies the
  `.. toctree::` entry renders as `* Guide` on both sides. Remaining text gap:
  paragraph/body formatting in `index.txt`. XML and pseudo-XML `build_all` now
  replace the
  parser's docname source with the real source file path, matching Python's
  root `source="..."` metadata; direct single-document `build_doc` calls retain
  their existing docname-based behavior.
- Verified via `cargo test -p docutilsrs --lib` (51 passed) and
  `cargo test -p sphinxdocrs --lib`/`--test builders`/`--test application`
  (all green), plus a regenerated and determinism-reconfirmed
  `native_builder_fixture_parity_matrix` snapshot.

**Current output-parity gate note (2026-11-14):** the aggregate all-builder
matrix now reaches every builder after its entry-point check was completed for
EPUB (`.epub`) and Texinfo (`.texi`). A focused H11.3 Python/Rust test passes
for the text toctree entry. The aggregate snapshot itself is currently
normalized for variable Sphinx version identifiers and gettext POT copyright,
project-version, and creation-date headers, so those build-environment values
no longer churn its content hashes. The report still preserves actual page,
support-file, and per-document output differences. In particular, the fixture
matrix currently shows Python Texinfo producing `paritymatrix.texi` and a
`Makefile`, while Rust produces `index.texi`/`guide.texi` (and
`reference.texi` for the structured fixture); these are tracked H7d/H11.4
gaps, not normalized away. LaTeX support-file presence/bytes and project output
content also remain open under H11.4.

##### H11.4 Project-oriented LaTeX and man builders

`builders/latex.rs` and `builders/manpage.rs` currently write one output per
RST docname, while upstream uses project-level configuration and output
names.

Implement project configuration parsing first, then output generation.

Verified slice: `latex_documents` and `man_pages` are loaded as structured
configuration values and honored by the native builders. When either option is
absent, the native builder now derives Sphinx's default root project output
(`make_filename_from_project(project).tex` for LaTeX and
`make_filename_from_project(project).1` for man); explicitly configured empty
lists still suppress project output. Configured LaTeX
projects write the selected `.tex` output plus the vendored TeX support assets
and rendered helper files, assemble recursively resolved toctree children in
order, and honor the configured title, author, and document class with one
master metadata block. Configured man projects write only the selected
`name.section` outputs, reject duplicate output names, and write no implicit
per-source pages when `man_pages` is explicitly empty. Project-level defaults
are covered by `tests/builders_latex.rs` and the manpage builder tests. The
fixture matrix now confirms the default `paritymatrix.tex` and
`paritymatrix.1` entry points on both implementations. Full support-file byte
parity, extra per-source output cleanup, and broader upstream fixture coverage
remain pending.

For LaTeX:

- read and honor `latex_documents`;
- generate the configured master file, such as `paritymatrix.tex`;
- generate the expected support files (`.sty`, `.xdy`, `Makefile`,
  `make.bat`, and latexmk configuration) through reusable assets;
- preserve document ordering and master-document includes;
- cover explicit `latex_documents`, multiple documents, custom author/title/
  document-class fields, and the single-master metadata contract;
- compare the master file's document ordering and include graph structurally
  before comparing support-file bytes.

For manpages:

- read and honor `man_pages`;
- generate configured command names and sections, such as
  `paritymatrix.1`;
- stop treating every source document as an independent manpage unless it is
  configured as one;
- add multiple-manpage and default-project fixtures, including duplicate
  section/name validation and configured output paths.

These changes should be implemented behind the existing `Builder` contract,
with project-level output tested through `SphinxApp::build()` rather than only
through direct `build_doc()` calls. Completion requires no Rust-only per-source
LaTeX/man files when project configuration selects a master or command output.

##### H11.5 Gettext and changes builders

Complete the currently documented H7c/H7d deviations in
`builders/gettext.rs` and `builders/changes.rs`.

Verified slice: the native gettext builder now writes compact per-document
catalogs by default, supports an explicit catalog-domain override and
non-compact nested document paths, and extracts list, field, definition, and
image-alt messages. Source comments remain document-only because the doctree
does not yet retain line numbers; UUID/location configuration and the
project-level changes report remain pending.

Verified changes slice: `ChangesBuilder` now emits the upstream-shaped
`index.html` frameset, `changes.html` report, highlighted
`rst/<docname>.html` source pages, and `default.css`/`basic.css` support
files. Multi-document fixtures verify version ordering, source links, and
source-line anchors. Classification into library/C API/other groups remains
deferred because the current text scanner does not retain structured
changeset metadata.

For gettext, separate extraction from catalog serialization:

- emit per-document `.pot` files by default, matching upstream;
- honor `gettext_compact` and related output naming options;
- extract list items, definition lists, fields, table cells, and image alt
  text;
- preserve source locations after doctree nodes carry line information;
- test duplicate messages, per-document locations, source-line stability, and
  compact output. Compare parsed POT messages and references before checking
  formatting.

For changes:

- match the upstream `changes.html` output name and layout;
- group entries by version while preserving document and source metadata;
- match the HTML structure and module/document grouping;
- add multi-document fixtures containing `versionadded`, `versionchanged`,
  and `deprecated` entries;
- remove the current flat `index.html` accepted deviation when parity is
  achieved.

Completion requires the expected per-document `.pot` tree and the expected
`changes.html` plus per-source rendered pages, with no combined `sphinx.pot`
or flat report left over unless explicitly selected by configuration.

##### H11.6 JSON builder compatibility

Stabilize `builders/json.rs` in two steps. First make the native contract
deterministic: canonical JSON field ordering, deterministic `last_updated`,
consistent `sourcename`, and explicit handling of absent search/index fields.
Then expand toward Python `JSONHTMLBuilder` parity:

- match `globalcontext.json` fields and value types;
- populate page parents, previous/next links, and complete page context;
- generate `searchindex.json` and the expected auxiliary JSON pages;
- match title, body, TOC, and target URI semantics for nested documents;
- keep `environment.pickle` as an explicit accepted deviation while Rust
  persists `environment.json` in the doctree directory.

Add JSON-specific structural comparisons that parse both sides rather than
only comparing serialized bytes. The final tree comparison should still
check file presence and exact normalized scalar values. Completion requires
the expected `searchindex.json`, `search.fjson`, `last_build`, and auxiliary
artifact set, or a narrowly documented deviation for each artifact that
cannot be represented by the native environment model.

**Progress (partial, verified):**

- Fixed `sourcename` in `write_page`: now follows the real
  `StandaloneHTMLBuilder.write_doc` formula exactly — `docname +
  source_suffix`, plus `html_sourcelink_suffix` (default `".txt"`) appended
  unless it already equals `source_suffix`, and empty (`""`) when
  `html_copy_source` is `False` — instead of the previous unconditional
  `docname + source_suffix`. `write_page` now takes `&SphinxConfig` (not the
  full `&BuildEnvironment`) so `build_doc`'s standalone single-file API (which
  has no config) can pass `SphinxConfig::new_defaults()` while `build_all`
  threads through the real `env.config`.
- Added `PageContext::page_source_suffix` (the raw suffix, e.g. `".rst"`,
  independent of `sourcename`/`html_copy_source`), matching a field present in
  real Sphinx's `.fjson` output that was previously missing entirely.
- Changed `GlobalContext::last_updated` from `String` (always `current_date_utc()`)
  to `Option<String>`, sourced from `env.config.html_last_updated_fmt()` —
  `None` by default, matching upstream's default of not showing a
  last-updated date. (Matches the same simplified/accepted-deviation handling
  already used by `theme_render.rs`: no actual strftime-style formatting when
  a custom format string is configured.)
- Added `PyCompactFormatter` (a custom `serde_json::ser::Formatter`) and
  switched both `write_globalcontext` and `write_page` from
  `serde_json::to_writer_pretty` to a compact, single-line, Python-`json.dump`-style
  serialization (`", "` between items, `": "` after keys, no indentation) —
  the previous pretty-printed multi-line output never matched Python's byte
  format at all.
- Verified via `cargo test -p sphinxdocrs --lib` (735 passed, single-threaded)
  plus `--test builders_json`/`--test application` (59 passed), and a new
  real-Python parity test `json_parity_sourcename_exact_match` (gated behind
  `test-parity-jsonbuilder`) asserting exact `sourcename` equality against a
  live `sphinx-build -b json` run — passing. Also confirmed by hand against a
  `tmp/`-built fixture with `html_copy_source = False`: both sides emit
  `"sourcename": ""`, `"page_source_suffix": ".rst"`, `"last_updated": null`,
  with identical compact-JSON separator style.
- Added `searchindex.json`, `objects.inv`, `search.fjson`, and `last_build`
  generation to `JsonBuilder`, with a direct artifact test and reuse of the
  environment-backed search index. Page contexts now include viewport
  metadata, sidebars, rellinks, previous/next links, and math flags; global
  context includes upstream version tuples, styles, asset lists, and resolved
  theme options. The established public `GlobalContext.titles` field remains
  serialized for Rust consumers.
- Threaded the resolved theme context through page, search, and global JSON
  artifacts, including theme-declared sidebars, configured `html_context` and
  `html_theme_options`, and `alabaster_version_info` when the active theme
  provides `alabaster_version`. Focused tests now assert page/search sidebar
  agreement and the version metadata shape.
- Added JSON asset staging and builder-aware `documentation_options.js`
  metadata, including `.fjson`/`.html` suffixes and Sphinx-compatible script
  ordering. `environment.pickle` versus `environment.json` remains the
  explicit H8b deviation.
- Remaining H11.6 differences are limited to native HTML fragment/TOC
  rendering, resolved parent chains for nested toctrees, exact theme
  provenance fields for external themes, and search-index serialized
  ordering/term representation; the required JSON artifact set is now
  present and structurally parseable.

The six real external-document failures are represented by focused Rust tests
in `tests/builders.rs`, `tests/toctree.rs`, and `tests/events_app.rs`. The
aggregate `tests/otherdocs.rs` snapshots remain the cross-project regression
report; the focused tests are the implementation gates for individual
contracts. Asset checksum, rendered-attribute, and loading-method checks now
pass as regular black-box tests; they are no longer part of the pending gap
set.

##### H11.7 Delivery order and completion gate

Implement the remediation in this order:

1. Shared output contract, normalizer classification, and direct artifact
   assertions.
2. HTML/dirhtml/singlehtml residual metadata, theme, inventory, and search
  contracts.
3. Text/XML/pseudo-XML metadata and writer parity.
4. LaTeX and manpage project-level output.
5. Gettext and changes output models.
6. JSON page/global context and search artifacts.
7. Re-run the full matrix, delete obsolete accepted-deviation branches, and
   retain only deviations backed by a documented capability boundary.

For every work package:

- add or update a focused direct test before changing the snapshot;
- compare structured data before serialized bytes where a format has a
  parser (HTML DOM, JSON, POT, or inventory);
- update the accepted-deviation classifier only after the implementation and
  focused test pass;
- refresh the matrix once, then rerun it without `INSTA_UPDATE` to prove
  determinism;
- run `make parity`, both strict clippy gates, formatting, and `git diff
  --check` before marking the package complete.

After each slice, run the narrow builder tests and:

```text
cargo test -p sphinxdocrs --features test-parity --test parity native_builder_fixture_parity_matrix
cargo clippy -p sphinxdocrs --all-targets -- -D warnings
cargo test -p docutilsrs --all-targets
```

H11 remediation is complete when `make parity` remains green, the matrix
contains no unexpected differences, every remaining deviation is named by
builder/path with a rationale, and each native builder has at least one
fixture assertion beyond the aggregate snapshot.

### Tier H12 — stack-safe docutilsrs renderers

The parser, Python node lowering, block emission, inline emission, pseudo-XML
writer, text collector, and LaTeX table search now use explicit stacks. The
HTML, XML, manpage, ODT, and text renderers still contain renderer-local
recursive child traversal. H12 removes that remaining call-stack dependency
without changing output order, visitor callback order, or builder contracts.

#### H12.1 — shared enter/exit traversal

Add an internal depth-first traversal primitive near `Doctree`, backed by an
explicit frame containing `NodeId`, depth, and the next child index. It should
emit `Enter` and `Exit` events in document order, preserve arena child order,
and make no recursion assumption. The primitive should remain internal unless
another crate needs the same traversal contract.

The traversal must guarantee:

- `Enter(node)` precedes every descendant;
- `Exit(node)` follows every descendant;
- children are visited in their stored order;
- depth is stable for each event;
- a 10,000-level tree does not overflow the Rust call stack.

#### H12.2 — XML and HTML5 renderers

Start with `xml_writer.rs`, where `Enter` writes an opening tag, `Exit` writes
the matching closing tag, and text/math payloads are handled as leaves. Keep
attribute ordering, escaping, XML prolog, DTD, extension visitors, and
literal-block whitespace unchanged.

Apply the same event model to `html5_writer.rs`:

- opening section/list/table/container elements occur on `Enter`;
- closing elements occur on `Exit`;
- text and leaf nodes emit on `Enter`;
- registered extension `visit` callbacks run on `Enter`;
- registered extension `depart` callbacks run on `Exit`;
- renderer options and generator/date footer behavior remain outside the
  traversal loop.

#### H12.3 — manpage and ODT renderers

Convert `manpage_writer.rs` and `odt_writer.rs` to the same explicit event
loop. Preserve renderer-specific state in the event frame or a renderer
context rather than relying on recursive local scope:

- section depth changes at section enter/exit;
- `.IP`/`.PP`/`.RS`/`.RE` ordering remains unchanged for manpage output;
- ODT content XML remains balanced and valid;
- extension visitors retain enter/depart ordering;
- inline command wrappers close at the matching exit event.

Keep ODT ZIP/package generation separate from content traversal. Compare
extracted content XML and package entries rather than archive metadata when
checking compatibility.

#### H12.4 — text renderer postorder aggregation

Treat `text_writer.rs` separately because it combines child results into
parent block strings rather than streaming open/close markup. Replace
`render_block` recursion with explicit postorder frames containing the node,
depth, next child index, and accumulated child block results.

Preserve section underline selection, list-item aggregation, definition-list
indentation, block quotes, literal-block indentation, blank-line behavior,
and inline text collection. Convert any remaining recursive inline text walk
to the same explicit-stack collector.

#### H12.5 — tests and parity gates

Add shared deep-tree fixtures containing nested inline nodes, sections,
containers, extension nodes, and mixed siblings. Add renderer-specific tests:

- HTML output has balanced tags and retains deepest text;
- XML output parses and has balanced tags;
- manpage output completes and preserves control-command ordering;
- ODT content XML is valid and retains deepest text;
- text output preserves nesting, indentation, and deepest content.

Run existing snapshots and coverage tests unchanged before and after each
renderer migration. Use byte-for-byte comparisons for deterministic text,
HTML, XML, and manpage output. For ODT compare extracted XML and structural
package entries.

Required gates for each slice:

```text
cargo test -p docutilsrs --lib
cargo test -p docutilsrs --test html5_coverage
cargo test -p docutilsrs --test manpage_coverage
cargo test -p docutilsrs --test odt_coverage
cargo test -p docutilsrs --test extension_node
cargo check -p sphinxdocrs
cargo fmt --all -- --check
git diff --check
```

#### H12 delivery order

1. Add the internal enter/exit traversal and deep-tree tests.
2. Migrate XML and retain its existing well-formedness tests as the first
  parity gate.
3. Migrate HTML5, then manpage and ODT.
4. Implement text-renderer postorder aggregation.
5. Run the full docutilsrs and sphinxdocrs suites and record any accepted
  deviations in this section.

Do not replace recursion with a wrapper that calls the recursive renderer
again: the renderer must consume explicit frames so nested depth is held on
the heap. Do not change `NodeKind`, visitor APIs, builder names, or serialized
doctree formats as part of H12.

#### H12 status

H12.1 through H12.5 are complete:

- `doctree.rs` provides the shared `VisitEvent`/`DepthFirst` traversal
  primitive with a stack-safety test at 10,000 levels of nesting.
- `xml_writer.rs` uses `Doctree::depth_first` directly.
- `html5_writer.rs`, `manpage_writer.rs`, and `odt_writer.rs` each use a
  local `Task` enum (`Enter`/`Append`, plus writer-specific variants such as
  manpage's `EnterListItemChild` and ODT's `EnterFlattenParagraph`) driven by
  a `Vec<Task>` LIFO stack, preserving output order, control-command
  ordering, and extension visit/depart ordering exactly.
- `text_writer.rs` uses a depth-threshold fallback for `render_block`
  (explicit postorder stack only past depth 512, since the recursive path is
  otherwise faster for typical documents) and a fully explicit stack for
  `inline_text`. This is an accepted deviation from the pure Enter/Exit model
  used elsewhere, chosen because block aggregation needs child results
  rather than streamed markup.
- Each renderer has a `#[cfg(test)]` deep-tree test (10,000-level nesting)
  confirming no call-stack overflow.
- All required gates pass: `cargo test -p docutilsrs --lib` (38 passed),
  `--test html5_coverage`, `--test manpage_coverage`, `--test odt_coverage`,
  `--test extension_node`, `cargo check -p sphinxdocrs`,
  `cargo test -p sphinxdocrs`, `cargo fmt --all -- --check`, and
  `git diff --check`.

#### H12 pitfall: `return`/`?` inside the driver loop is not the same as recursion

`emit_block` (`parser.rs`) and `python_node_to_block`/`python_node_to_inline`
(`plugins.rs`, the Python node lowering path) were converted to stack-based
traversal in an earlier commit than the renderer migrations above. That
conversion introduced two real bugs, both from the same root cause: code that
relied on early-`return`/`?` to mean "stop processing *this one* recursive
call" silently changed meaning to "abandon every other frame still queued on
the shared stack" once the function stopped recursing.

- `emit_block`'s anonymous `Block::Target` arm called `return;` to skip the
  named-target code below it. Under recursion this only ended that one call;
  under the stack-based rewrite it exited the whole function, discarding
  every other block still on `tasks` — so any sibling content after an
  anonymous target anywhere in a nested block list (list items, block
  quotes, sections, admonitions, ...) was dropped from the doctree. Fixed by
  replacing `return` with `continue`. Regression test:
  `anonymous_target_does_not_drop_trailing_siblings` in
  `src/docutilsrs/tests/parser.rs`.
- `python_node_to_block`/`python_node_to_inline` used `?` to extract a Python
  node's `tagname` (and, for `#text` nodes, `astext()`). Under recursion,
  callers used `filter_map` over children, so one unconvertible node was
  simply dropped from its parent's children. Under the stack-based rewrite,
  `?` aborted the entire conversion (returning `None` for the whole
  subtree) the moment any single descendant lacked a usable `tagname`.
  Fixed by pushing `None` onto the `values` accumulator and continuing
  instead of using `?`, which composes correctly with the existing
  `values.drain(..).flatten()` step in the `Build` task. Regression tests:
  `python_block_conversion_skips_unconvertible_child_instead_of_aborting` and
  `python_inline_conversion_skips_unconvertible_child_instead_of_aborting` in
  `src/docutilsrs/src/plugins.rs`.

When converting a recursive function to an explicit stack, audit every
early-return (`return`, `?`, `break` out of an outer scope) inside the loop
body: anything that isn't a plain `continue` most likely changes semantics
once the call stack becomes a heap-allocated queue instead of independent
function-call frames.

### Tier H13 — MyST Markdown to doctree and native HTML

**Status: in progress.** H13.1 through H13.4 are implemented, with the first
W6 parity slices now covered: the native
MyST parser now produces a `docutilsrs::Doctree`, `BuildEnvironment` selects
it from `{'.md': 'myst'}`, and `tests/myst_bridge.rs` proves mixed discovery,
doctree persistence, unknown-parser errors, and exact single-/two-phase HTML
agreement. H13.5 remains open for the broader upstream fixture and parity
matrix. The bridge deliberately does not use HTML as a substitute for a
doctree.

H13.5 follow-up plan:

* **Implemented slice:** Sphinx passes its source root to the MyST parser;
  include targets are canonicalized, paths outside that root are rejected,
  and missing/recursive targets produce source-located severe messages.
  Missing arguments produce errors; unsupported or malformed options produce
  warnings. `tests/myst_bridge.rs` covers these cases plus literal/code line
  selection and the `mock_include` front-matter behavior. The mixed-source
  build covers a valid include. The `mock_include_errors` unknown-role case is
  covered with the included file path and line preserved; registered extension
  roles do not trigger false unknown-role warnings. The missing-argument case
  now checks the upstream error message, severity, and source line.
* **Implemented option subset:** `literal`, `code`, `start-line`, `end-line`,
  `start-after`, and `end-before` are parsed and lowered. Unknown or invalid
  options produce warnings. The `mock_include.md` Basic Include and ignored
  front-matter, Literal, literal line-range, and code cases now byte-compare
  against upstream pseudo-XML, including source attributes and code whitespace
  spans. The optional per-node source field persists through doctree storage
  and defaults safely when loading older caches. Compare remaining option/error details
  against upstream `mock_include*` fixtures; unimplemented options remain an
  accepted gap until that parity pass.
* **Implemented:** replace the bounded substitution loop with dependency-aware
  expansion, source-located undefined-name warnings, and cycle-path reporting.
  Unit tests cover chains longer than eight definitions, missing names, and
  cycles; the Sphinx read-path test verifies the diagnostic survives doctree
  persistence. Compare exact wording and edge cases against upstream
  `myst-config.txt` and `reporter_warnings.md` fixtures as part of the remaining
  parity matrix.
* **Implemented reporter subset:** malformed YAML, unknown `myst` fields, and
  invalid `title_to_header`/`url_schemes` values produce line-1 warnings that
  survive Sphinx doctree storage. Heading diagnostics also cover a document
  starting below H1 and non-consecutive level increases, including source lines
  through the Sphinx read path. Duplicate reference definitions warn on the
  second definition, while reference-like syntax in fenced code is ignored.
  Unresolved relative link targets produce source-located errors; existing
  local files, fragments, and external schemes are not reported missing.
  Remaining front-matter fields and full reporter warning parity need
  fixture-by-fixture upstream comparison.

#### H13.1 — Define the parser contract

Implemented as the parser-neutral entry point in `myst-md-rs`:

```text
parse_to_doctree(source, source_path, options) -> docutilsrs::Doctree
```

The current contract preserves document source metadata and source lines,
block and inline child
order, heading levels, links/targets, code blocks, images, math, directives,
roles, front matter, and source locations needed by Sphinx warnings. Keep
`render_html`/`parse_to_html` as a standalone renderer API, but the Sphinx
integration must consume the doctree result. Unsupported constructs must be
explicitly represented or reported; they must not silently become an HTML
blob that bypasses transforms, domains, or writers.

#### H13.2 — Lower MyST syntax into `docutilsrs`

The first bridge slice is implemented in dependency order:

1. headings, paragraphs, emphasis/strong/literal, links, images, and code;
2. front matter and source metadata;
3. colon-fence directives and inline roles, including directive option
  lowering for `class`/`classes` and generic admonition titles;
4. math and common MyST extensions;
5. full directive registry validation, remaining include option parity, and
  reporter warning-node parity beyond tested include/substitution/unknown-role/
  unknown-directive errors.
  Table spans are supplied by the opt-in pulldown-cmark extension and must
  remain covered by the native bridge/parity gate.

Use the existing `docutilsrs::NodeKind` model where it is faithful. If the
bridge needs richer attributes or unknown-node preservation, finish the
lossless node-model work described in H5 before adding feature-specific
workarounds. Every slice needs doctree snapshots and a
`Doctree::to_bytes`/`from_bytes` round-trip test.

#### H13.3 — Select the parser from `source_suffix`

The environment read path now uses parser dispatch keyed by the configured
suffix mapping:

* `'.rst': 'restructuredtext'` continues to use `docutilsrs` RST parsing;
* `'.txt': 'restructuredtext'` is supported alongside `.rst` and follows the
  same discovery, persistence, and writer path;
* `'.md': 'myst'` uses `myst-md-rs::parse_to_doctree`;
* `'.md': 'markdown'` is accepted as the upstream parser alias and uses the
  same native MyST bridge;
* string `source_suffix = '.md'` retains Sphinx's default filetype
  `restructuredtext` semantics and therefore does not implicitly select
  MyST;
* unknown parser names produce a clear configuration/build error or follow
  the documented Python fallback policy, rather than silently parsing as
  RST.

Thread the selected parser and actual source suffix through `read_all`,
`read_one`, doctree persistence, `source-read`/`doctree-read`, dependency
scanning, and source-copy metadata. A prior `find_files` call must not be
required for the single-phase builder compatibility path to select the
correct parser.

#### H13.4 — End-to-end native HTML acceptance gate

`sphinxdocrs/tests/myst_bridge.rs` now contains a temporary project with
both `index.rst` and `guide.md` and a `conf.py` mapping `.md` to `myst`.
The test must:

1. run the normal `SphinxApp` read/build lifecycle;
2. assert that `guide.md` was parsed by the MyST bridge, not the RST parser;
3. assert that the persisted doctree contains native nodes for the fixture;
4. assert that the native `HtmlBuilder` renders `guide.html` from that
   doctree, including heading, emphasis, link, and directive output; and
5. compare the single-phase and two-phase outputs to prove the parser choice
   survives doctree persistence.

This is the definition of a complete Sphinx `.md` to doctree HTML build.
The test is not complete if it only checks `myst-md-rs::render_html`, writes
HTML directly from the Markdown parser, or merely checks that `guide.html`
exists.

#### H13.5 — Upstream parity and completion gate

With H13.4 passing, H13.5 remains open for representative upstream MyST fixtures
and systematic warning/include-option parity. The native bridge lowers
directives and generic admonition titles/classes, preserves malformed
admonition diagnostics, and emits source-located warnings for undefined or
cyclic substitutions, missing/escaping/recursive includes, unknown roles in
included files, unknown directives, duplicate references, and unresolved local
links. Invalid directive option values and missing required admonition content
also emit reporter nodes; malformed `html_meta` attribute strings emit
source-located errors. Include literal/code and line-selection options are
implemented.

`tests/doctree_parity.rs` byte-compares selected cases from the upstream Sphinx
syntax fixture, including nested bullet lists. `tests/options.rs` now consumes
upstream `directive_options.md` and verifies
arguments, body text, coerced option pairs, and malformed-option errors through
`parse_directive_text`. The `reporter_warnings.md` eval-rst case now compares
unknown directive/role messages, `ERROR/3` severity, and source lines 10/12
through the Sphinx read path; Docutils emits system messages for unknown RST
directives and roles. The nested note-body unknown-role warning now retains its
line-7 fixture location, while include diagnostics preserve included-file paths.
The header-nested-in-note case verifies no document-level heading warning is
emitted for directive content.
The `{class}` directive's missing-argument case now emits the upstream
`ERROR/3` message at line 2; valid class-directive transformation remains
outside this diagnostic-only slice.
The `{date}` directive's out-of-substitution path emits the exact upstream
invalid-context `ERROR/3`; date expansion within substitution definitions is
not implemented.
Missing Markdown footnote targets now emit source-located
errors for unresolved labels; duplicate and unreferenced definitions emit
source-located warnings. Defined labels and footnote-like text inside code
fences do not produce false diagnostics. The no-definition autonumbered-reference
count error is covered; full numbering, symbol-reference, and footnote-definition
rendering parity remain open. The broader
`mock_include*`, substitution, and reporter fixtures still need a
fixture-by-fixture gate against `parse_directive_text` and the Sphinx read path.
The upstream
`definition_lists.md` fixture remains a known gap: tilde-style definition
markers are not normalized, definitions can acquire nested paragraphs, and the
current doctree model cannot retain the fixture's list/code attributes. Keep
Python-only extension identity cases on the Python bridge, and record every
native-path deviation in `docs/compat.md`.

**H13.5 upstream test map:** port/extend
`src/MyST-Parser/tests/test_sphinx/test_sphinx_builds.py` cases
`test_includes`, `test_substitutions`, `test_substitutions_missing`, and
`test_footnotes`; add `test_fixtures_sphinx.py` coverage for directive
options, Sphinx directives/roles, definition lists, and attributes; and retain
`test_renderers/test_include_directive.py::test_errors` for include failures.
For each fixture, assert parser/doctree output, persisted-doctree behavior,
source path/line and severity for diagnostics, and final native HTML where
applicable. The Rust targets are `tests/myst_bridge.rs`,
`tests/doctree_parity.rs`, and `tests/options.rs`; add focused footnote and
definition-list regressions rather than treating fixture-file existence as
parity evidence.

H13 is complete when:

* `.md` configured as `myst` follows the same read -> persisted doctree ->
  write lifecycle as `.rst`;
* the native HTML builder renders at least one mixed `.rst`/`.md` project;
* single-phase and two-phase outputs agree for the same project;
* representative MyST doctree snapshots and serialization round trips pass;
* unknown parser names fail clearly or use the documented fallback; and
* the focused native gate plus the full `sphinxdocrs` and `myst-md-rs` suites
  pass.

### Tier H14 — Rust and Lean domains, autodoc, and apidoc

H14 adds source-aware documentation for Rust and Lean without regressing the
existing Python implementation. It is intentionally broader than adding two
domain tables: the domain, autodoc, and apidoc surfaces all need the same
qualified declaration model, source locations, documentation text, aliases,
and visibility policy. The implementation therefore has one analysis
boundary and three consumers:

**Implementation status (2026-09-20):** The native source declaration model,
Rustdoc JSON and Arborium analyzers, Rust/Lean domains and xrefs, parser-native
directives, persistence and source-byte invalidation, search metadata,
source-neutral autodoc, standalone autodoc CLI, and source-mode apidoc are
implemented behind the `rust-source-analysis` and `lean-source-analysis`
features. The fixture gate is hermetic: it uses the pinned rustdoc-types
format-61 schema. A locally available nightly rustdoc currently emits format
60, so its live JSON is rejected as an intentional schema mismatch rather
than accepted as parity. Lean extraction is syntax-level and does not provide
elaboration or typeclass information. Automatic analyzer discovery from an
arbitrary document read is still deferred; generated source entry points and
explicit environment analysis requests are the supported integration path.

The H14a-H14h sections below are the implementation contract and historical
design rationale, not a claim that those slices are unstarted. H14a-H14h have
landed; remaining validation is the fixture/parity and compatibility evidence
in H14i-H14j, plus the explicit rustdoc-schema, Lean syntax, and generated-
entry-point boundaries above.

**Lean 4 follow-up roadmap (2026-12-09):** The sequenced execution plan for
closing Lean 4 roles/domains (`lean:example`, `lean:section`, `lean:macro`,
`lean:syntax`, `lean:tactic`, `lean:attribute`, `lean:currentnamespace`,
`:lean:decl:`), `ArboriumLeanAnalyzer` hardening (multi-line `/-- -/` &
`/-! -/` docstrings, multi-line `@[...]` attributes, flat `namespace`/`section`
scoping, `structure` fields, `inductive` constructors, `.lake/`/`lakefile.lean`
exclusions), default-feature `pygmentsrs::lexers::generated::lean4::Lean4Lexer`
integration (lexical declaration fallback & `lean4` highlighting parity),
Lake-aware `sphinx-apidoc-rs` (`lakefile.toml`/`lakefile.lean` library
discovery and `.. lean:module:: :source:` build-time resolution), Lean 4 LSP
readiness (`$/lean/fileProgress`, `lean-toolchain` cache hashing,
`protected-lean-server` CI), and LeanArchitect / `doc-gen4` / `leanblueprintrs`
integration is tracked in
[`lean-blueprint-rust-port-plan.md`](lean-blueprint-rust-port-plan.md) and
[`source-docs-lsp-integration-plan.md`](source-docs-lsp-integration-plan.md).

1. **Domain and xref consumer:** registers declarations in the build
   environment and resolves roles such as `rust:func` or `lean:thm`.
2. **Autodoc consumer:** renders declarations and their documentation into
   parser-native description nodes.
3. **Apidoc consumer:** discovers source modules/packages and emits the RST
   entry points that autodoc consumes.

The current `sphinx-autogen-rs` binary remains the autosummary stub generator;
it is not renamed or overloaded. H14 defines a separate `sphinx-autodoc-rs`
surface as a reusable library API first, with a CLI binary only when the
standalone command contract is frozen. This keeps the already-compatible
Python `autodoc` and `sphinx-autogen-rs` paths intact.

#### H14a -- backend and toolchain validation gate

Do this before adding public domain names or committing to a source schema.
The current repository has no `librustdoc` crates.io package and rustdoc's
compiler library is coupled to a rustc checkout and sysroot. The plan must
not invent a stable Rust API under that name.

| backend | required decision | initial implementation boundary |
| --- | --- | --- |
| Lean | Confirm the pinned Arborium release, `arborium-lean::language()` API, parser API, supported Rust version, native C compiler requirement, and grammar node names used by the fixture corpus | Optional `lean` Cargo feature; `arborium`/`arborium-lean` behind that feature; no Lean parsing on builds that do not enable it |
| Rust | Attempt a small pinned rustdoc driver against the selected rustc/rustdoc source and verify that the compiler-internal `librustdoc` APIs can be built and invoked for a Cargo crate | A versioned `rustdoc` adapter with an explicit toolchain identity; compiler-internal types must not leak into the language-neutral declaration model |
| Rust bootstrap | If the internal driver cannot be distributed or built on the supported toolchains, generate rustdoc JSON with the matching rustdoc executable and decode it with the matching `rustdoc-types` crate | This is a compatibility fallback and acquisition boundary, not a claim that `rustdoc-types` is `librustdoc`; record the selected mode in diagnostics and persisted environment metadata |

The Rust gate is complete only when a fixture crate containing modules,
reexports, traits, impl blocks, associated items, macros, hidden items, and
doc links produces the same declaration set through the chosen adapter on all
supported toolchains. Pin the rustdoc source commit or toolchain channel,
`rustdoc-types` schema version when JSON mode is used, Cargo features, target,
edition, and `RUSTDOCFLAGS`. Reject a mismatched JSON schema or toolchain with
a clear backend-unavailable error; never silently fall back to a lossy text
scan for a build that requested semantic Rust analysis.

For Lean, add a small corpus before implementing the analyzer. It must cover
`namespace`, `section`, `def`, `theorem`, `lemma`, `example`, `inductive`,
`structure`, `class`, `instance`, `abbrev`, `axiom`, `opaque`, `notation`,
commands with attributes, nested namespaces, module doc comments (`/-!`),
declaration doc comments (`/-- ... -/`), and malformed-but-parseable input.
Record Arborium tree node kinds and byte ranges in snapshots so a grammar
upgrade fails as an intentional compatibility change rather than changing
the scanner's behavior unnoticed.

#### H14b -- shared source declaration model

Add a language-neutral `source_analysis` module. The exact Rust type names can
be chosen during implementation, but the serialized contract must contain at
least:

| field | purpose |
| --- | --- |
| `language` and `backend` | distinguish Python, Rust, and Lean plus the analyzer/version that produced the record |
| `qualified_name` | canonical lookup key using the source language's namespace separator |
| `short_name` and `parent` | title shortening, member grouping, and namespace navigation |
| `kind` | function, module, type, trait/class, theorem, field, variant, method, macro, constant, instance, and other source-specific kinds |
| `signature` / `type_text` | stable display text, retained separately from the lookup name |
| `documentation` | normalized doc comment text, preserving source line breaks where the writer needs them |
| `visibility` | public, restricted, private, or source-specific visibility state |
| `source` | normalized path, byte/line/column span, and optional end span |
| `aliases` | reexports, aliases, notation names, and alternate lookup spellings |
| `children` | deterministic child declaration IDs or qualified names |
| `deprecated`, `noindex`, and `attributes` | indexing and rendering policy without reparsing source text |

Use stable IDs for internal graph edges, but expose qualified names as the
public domain keys. A declaration record must not contain `rustc` or
tree-sitter node types. Normalize paths and line endings at the adapter
boundary, sort declarations and aliases deterministically, and keep raw
source slices only when required to reproduce a signature. Store diagnostics
alongside the snapshot with severity, source span, and backend identity.

Define a source analyzer interface equivalent to:

```text
analyze(request: SourceAnalysisRequest) -> Result<AnalysisSnapshot, AnalysisError>
```

The request carries source root, selected package/module, feature and target
configuration, private-item policy, backend policy, and a cancellation or
resource limit. The domain, autodoc, and apidoc layers consume only the
snapshot. Python can be adapted from the current static/runtime paths first;
its existing `MemberInfo` behavior remains the compatibility baseline.

#### H14c -- Rust analyzer and `rust` domain

The primary Rust analyzer is the librustdoc adapter validated in H14a. It
must obtain declarations from rustdoc's resolved item graph, not from a
regular-expression scan of `.rs` files. The adapter owns Cargo metadata,
workspace package selection, feature flags, target, edition, cfg values,
private-item policy, and rustdoc diagnostics. It must preserve rustdoc item
IDs long enough to resolve links and then lower them to H14b records.

Required extraction behavior:

- map crates, modules, functions, structs, enums, enum variants, traits,
  trait items, impl blocks, methods, associated types, associated constants,
  constants, statics, type aliases, macros, union fields, and reexports;
- retain `pub`, `pub(crate)`, restricted, private, `doc(hidden)`, and
  `#[deprecated]` state so `:private-members:` and indexing policy are
  deliberate rather than inferred from spelling;
- resolve `use` reexports and aliases to the canonical item while retaining
  every public spelling as an alias;
- render generic parameters, where clauses, lifetimes, trait bounds,
  `async`, `unsafe`, `extern`, ABI, receiver form, associated-item context,
  and return types from rustdoc data;
- preserve rustdoc intra-doc links as xref candidates, including links whose
  target is an associated item or a reexport; and
- capture source spans and crate/module ownership for diagnostics and future
  source-location roles without making source paths part of the canonical
  xref key.

The first domain directive/role set should be explicit and small enough to
test, then grow with fixtures:

| directive | roles | declaration kinds |
| --- | --- | --- |
| `rust:module` | `rust:mod` | crate and module namespaces |
| `rust:function` | `rust:func` | free functions and unsafe/async variants |
| `rust:struct`, `rust:enum`, `rust:union`, `rust:trait` | `rust:struct`, `rust:enum`, `rust:trait`, `rust:type` | nominal types and traits |
| `rust:impl` | `rust:impl`, `rust:meth` | impl blocks and associated methods/items |
| `rust:method`, `rust:associatedtype`, `rust:associatedconst` | matching short roles | trait and impl members |
| `rust:constant`, `rust:static`, `rust:type`, `rust:macro` | `rust:const`, `rust:static`, `rust:type`, `rust:macro` | value, alias, and macro declarations |
| `rust:variant`, `rust:field` | `rust:variant`, `rust:field` | enum variants and fields |

Use `::` as the canonical Rust namespace separator. Xref lookup must support
absolute paths, current-module relative paths, leading `self::`/`super::`,
short names when unambiguous, `~` display-name shortening, and explicit-title
syntax. Do not apply the existing final-dot search split to Rust names. A
reexport must resolve both its public path and its canonical target, while
ambiguous short names must remain unresolved with a useful warning.

#### H14d -- Lean analyzer and `lean` domain

The Lean analyzer uses Arborium's tree-sitter grammar as the source of syntax
structure. Parse each `.lean` file with byte ranges, walk namespace/module
boundaries, and attach documentation comments to the next declaration using
the grammar span rather than a line-distance heuristic. The analyzer should
retain the original declaration text for signatures while normalizing names
and comments into H14b records.

The initial Lean declaration set is `namespace`, `def`, `theorem`, `lemma`,
`example`, `inductive`, `structure`, `class`, `instance`, `abbrev`, `axiom`,
`opaque`, constructors, fields, and notation declarations. Include namespace
and section context in every qualified name. Treat notation and aliases as
lookup aliases only when the parse and attribute data establish that mapping;
do not guess semantic equivalence from identifier text.

The first Lean domain surface should be:

| directive | roles | declaration kinds |
| --- | --- | --- |
| `lean:module`, `lean:namespace` | `lean:mod`, `lean:ns` | files, imported modules, and namespaces |
| `lean:def`, `lean:theorem`, `lean:lemma` | `lean:def`, `lean:thm`, `lean:lemma` | definitions and propositions |
| `lean:inductive`, `lean:structure`, `lean:class` | matching roles | types, structures, and classes |
| `lean:instance`, `lean:abbrev`, `lean:axiom`, `lean:opaque` | matching roles | instances and declaration forms |
| `lean:constructor`, `lean:field`, `lean:notation` | matching roles | children and notation aliases |

Use `.` as the canonical Lean namespace separator, with explicit support for
the source's namespace qualification rules. Lookup must handle current
namespace context, fully qualified names, notation aliases, and `~`
shortening. The domain must not pretend that a theorem's type is a Rust-like
function signature; retain Lean's binder and proposition text verbatim after
the adapter's newline normalization.

#### H14e -- parser-native directives and rendering boundary (implemented)

The parser-native Rust/Lean source-description path is implemented; generated
`rust:*` and `lean:*` descriptions are represented as structured objects and
rendered through native writers rather than silently becoming plain RST
paragraphs. Preserve this contract in H14i: tests must cover nested
descriptions, explicit titles, content blocks, malformed signatures, unknown
declaration kinds, and source-location diagnostics. When an unsupported kind
is requested, require a diagnostic rather than a success-shaped empty
description.

#### H14f -- environment, xrefs, search, and persistence

Add typed `rust_domain` and `lean_domain` state to `BuildEnvironment`, matching
the existing concrete `std`/`rst`/`py`/`js` fields. During the read phase:

- analyze only source roots requested by the document or apidoc-generated
  entry point, and cache the snapshot by source/config/backend identity;
- clear declarations and aliases for a document before rereading it;
- register objects and index entries through the same aggregation path used
  by existing domains;
- resolve xrefs after all documents are read, with domain-relative context and
  explicit-title/shortening behavior; and
- retain unresolved xrefs and backend diagnostics for the configured warning
  policy rather than turning an analyzer failure into an empty domain.

Include the analyzer backend, toolchain/schema version, Cargo/Lean options,
source hashes, and domain schema version in incremental rebuild inputs. Bump
the environment persistence version when the declaration model changes;
persist typed Rust/Lean domain data or deliberately invalidate it. Never load
an old snapshot as an apparently empty Rust/Lean domain.

Update search name handling so namespace separators are language-aware:
Python keeps dotted splitting, Rust recognizes `::`, and Lean recognizes
namespace dots without treating a type's punctuation as a final-dot-only
hierarchy. Search results should expose canonical names, short names, aliases,
kind labels, documentation text, and source locations consistently. Add
cross-language collision tests; a Rust `Thing` record must not shadow a Lean
`Thing` record merely because their short names match.

#### H14g -- Rust/Lean autodoc and `sphinx-autodoc-rs`

Refactor the rendering portion of `autodoc.rs` around a source-independent
documenter contract. Keep the current Python entry points and option parsing
working, but introduce an adapter that supplies H14b declaration records and
lets a language renderer choose its directive, signature formatter, member
ordering, and documentation body.

The planned API should support the equivalent of:

```text
document_source(request, analyzer, renderer) -> Result<Vec<StructuredDescription>, AutodocError>
```

where `request` includes source kind, root/package/item, members policy,
private/hidden policy, excluded names, ordering, and backend settings. Rust
and Lean renderers must:

- render module and namespace trees deterministically;
- include or omit private/hidden/deprecated declarations according to
  explicit options;
- render declaration signatures without Python-specific `ruff` formatting;
- retain source locations and canonical names for domain registration;
- preserve doc comment paragraphs, code blocks, lists, and cross-reference
  markup through the parser's structured path; and
- report unsupported declaration kinds rather than dropping them silently.

Define the standalone `sphinx-autodoc-rs` CLI only after this library
contract is tested. Its initial modes should be `--source-kind rust` and
`--source-kind lean`, with `auto` determined from a Cargo manifest or `.lean`
input. `--use-python-impl` remains valid for Python and for explicitly
requested unsupported source modes. The CLI must print backend/toolchain
failures with the source path and declaration name that caused them.

Python remains the reference implementation for `document_module` and
`document_module_auto`; do not force Rust/Lean fields into Python's
`AutodocOptions` when a source-neutral request type is cleaner. Preserve
Python's accepted deviations from H9 and add Rust/Lean deviations separately
so parity reports cannot accidentally mix the three languages.

#### H14h -- Rust/Lean apidoc and `sphinx-apidoc-rs`

**Implementation status (2026-10-16):** The native CLI exposes `--source-mode`
(`python`, `rust`, `lean`, `auto`), separate `--source-backend` selection, and
`--conf-file`; Python remains the default path. Static Rust/Lean discovery emits
native module directives, while the opt-in LSP backend writes `lsp-api.rst` and
adds it to the generated TOC using the shared source-doc configuration. A fake
Rust LSP CLI integration test verifies the aggregate page and TOC entry. Broader
Cargo workspace/target parity, Lean project discovery parity, and the full
generated-project option matrix remain part of H14i/H14j.

Extend `ApidocOptions` with a source mode while preserving the current
Python-default constructor and CLI behavior. Keep language discovery separate
from analysis backend selection: `source_mode` chooses the input language, while
`source_backend` chooses `static` or opt-in `lsp` analysis for Rust/Lean. The
mode must distinguish:

- `python`: current package/module discovery and `automodule` templates;
- `rust`: Cargo package/workspace discovery and rustdoc-backed module roots;
- `lean`: Lean file/module discovery and namespace roots; and
- `auto`: select one mode from the input manifest or suffix, failing on
  ambiguous mixed roots unless the caller chooses a mode.

Rust discovery must understand a workspace `Cargo.toml`, package manifests,
`src/lib.rs`, `src/main.rs` where requested, nested `mod.rs` and `foo.rs`
modules, `include!` boundaries only when rustdoc confirms the item graph, and
package features/targets. It must produce stable crate/module names and
delegate declaration membership to the Rust analyzer rather than treating
every `.rs` file as a public module.

Lean discovery must understand a project root containing `lakefile.lean` or a
documented module root, recurse through `.lean` files, map file paths to Lean
module names, and use imports/namespaces from the Arborium snapshot to avoid
inventing package membership. Private helper files can be excluded by the
same explicit policy used by the analyzer.

Add source-specific templates and options:

| source | generated entry point | options |
| --- | --- | --- |
| Rust | `rust:module` plus generated child declarations | package, target, features, cfg, `document-private-items`, member order |
| Lean | `lean:module` / `lean:namespace` plus generated child declarations | module root, imports, private declarations, namespace grouping, member order |
| Python | existing `automodule` output | all current `ApidocOptions`, unchanged defaults and `--full` behavior |

Python apidoc remains on its current path regardless of the Rust/Lean LSP
backend. `--source-backend lsp` is valid only for Rust or Lean and requires
`--conf-file` or a discoverable project `conf.py` for server and MXC policy.
It preserves static module discovery and generated module pages, then adds an
aggregate `lsp-api.rst` page to the generated TOC. Static analysis remains the
default. The apidoc CLI's backend selector is distinct from the broader Sphinx
`source_backend` configuration used by source-doc consumers.

Generated files must be deterministic, preserve `--force`, `--dry-run`,
`--remove-old`, exclusion, suffix, and template-dir semantics, and never
overwrite a Python output tree with Rust or Lean files without an explicit
mode. `--full` retains the current Python quickstart configuration. In Rust and
Lean mode it also emits the native source entry points and source-kind markers;
the native builder registers the source domains by default, so no fictitious
Python extension name is added to `conf.py`. A later run can detect a mode
mismatch before deleting files from those markers.

#### H14i -- tests, parity gates, and accepted deviations

Build tests around fixtures rather than live third-party workspaces. Add:

- unit tests for H14b normalization, qualified-name shortening, aliases,
  visibility, source spans, deterministic ordering, and schema round trips;
- Rust fixture-crate tests for modules, reexports, impls, trait items,
  associated items, macros, hidden/deprecated items, generic signatures, and
  rustdoc links through the selected librustdoc adapter;
- Lean Arborium snapshots for every declaration form in H14a, including
  nested namespaces, comments, notation, malformed input, and byte ranges;
- parser/writer tests for native Rust/Lean description directives and nested
  documentation content;
- environment tests for rereads, persistence invalidation, domain merge,
  ambiguous short names, aliases, unresolved references, and search output;
- autodoc tests comparing generated structured descriptions against the source
  declaration snapshots; and
- apidoc tests for Cargo workspaces, Lean module trees, mixed-root rejection,
  dry-run/removal behavior, templates, and Python backward compatibility.

The focused default gate should run without upstream Sphinx and exercise the
native fixtures. A `test-parity` gate should additionally:

1. compare Rust declaration names/signatures/docs against rustdoc output from
   the pinned toolchain;
2. compare Lean parse/declaration snapshots against the pinned Arborium
   grammar corpus;
3. build the same generated RST through the native parser and the documented
   Python fallback where a Python domain equivalent exists; and
4. compare normalized doctree/object/search output, never only the existence
   of an HTML file.

Expected limitations must be recorded per language. Likely initial accepted
deviations include rustdoc toolchain-version differences, macro-expanded
source locations, Lean elaboration information unavailable from syntax alone,
and unsupported custom attributes. None of these may be represented as
silently missing declarations: emit a diagnostic and identify the affected
item. A backend-unavailable error is preferable to a false-success empty
domain.

#### H14j -- delivery order and completion gate

Land H14 in the following reviewable increments:

1. **H14a/H14b:** backend probes, pinned fixture manifests, declaration
   schema, serialization, diagnostics, and Python adapter smoke tests.
2. **H14c/H14d:** Rust librustdoc and Lean Arborium analyzers with snapshot
   fixtures; no parser or CLI changes until both produce stable snapshots.
3. **H14e/H14f:** parser-native descriptions, domain registration, xrefs,
   search, incremental invalidation, environment persistence, and writers.
4. **H14g:** source-neutral autodoc library plus Rust/Lean renderers and
   focused `sphinx-autodoc-rs` CLI behavior.
5. **H14h:** source-mode apidoc discovery, separate static/LSP analysis choice,
  templates, `--full`, Python backward compatibility, and an LSP apidoc
  generation/build test.
6. **H14i/H14j:** parity fixtures, accepted-deviation records, documentation,
   feature-gated CI, and final full-crate verification.

H14 is complete when a Rust crate and a Lean module tree can each be
discovered by apidoc, rendered by autodoc, registered in their domain,
cross-referenced from another document, searched by canonical and short name,
persisted and incrementally reread, and built through the native parser and
HTML writer without silently dropping declarations. The Python C3/H9 behavior
must remain green throughout.

**Planned commit message:** `PRO: plan Rust and Lean domain, autodoc, and apidoc support`

### 9.5 Remaining work not completed this session

**Status refresh (2026-12-08):**

- **H7d:** EPUB and Texinfo builders are implemented and dispatched. Texinfo
  body/menu/xref parity remains open; EPUB's remaining package features are
  recorded as accepted deviations in H7d. Use the upstream test map in that
  tier rather than the obsolete "writer from scratch" plan below.
- **H7e/H7f:** keep `doctest` and `coverage` on Python for real runtime
  semantics; implement the four help-project metadata writers natively under
  H7f using existing native HTML output.
- **H3f:** the old full C/C++ keep-Python decision is superseded. Complete
  both declaration grammars natively; H11's C/C++ page differences are
  assigned to H3f, not to a Python fallback.
- **H6d:** native parsing of local theme metadata is a planned follow-up;
  Python remains the fallback for installed distribution/entry-point
  discovery.
- **H8:** H8a-H8c are implemented. H8d parallel read/write and H8e doctree
  versioning integration remain deferred; their distinct test gates are in
  the Tier H8 section.
- **H9:** Python autodoc is complete within its documented deviations; Rust
  and Lean source autodoc is tracked separately under H14.
- **H10:** native-first highlighting and lexer breadth are implemented.
  Sphinx lexer-error logging, relaxed retry, `raiseonerror`, and
  location-rich diagnostics remain.
- **H11:** the latest strict documentation comparison remains below threshold
  at 99.86% text, 99.71% links, and 99.60% anchors. C and C++ domain pages
  individually meet all three thresholds; remaining gaps are on other pages.
  The external-document matrix last passed 11 of 15 cases and still needs a
  fresh run. H11 is not complete.
- **H13:** H13.1-H13.4 are implemented; H13.5 fixture and diagnostic parity
  remains open, with upstream test mapping recorded in that tier.
- **H14:** native Rust/Lean source-analysis paths are implemented. Boundaries
  remain: rustdoc JSON must match the pinned `rustdoc-types` schema, Lean
  extraction is syntax-level, and generated source entry points are the
  supported automatic integration path rather than arbitrary document reads.
  The sequenced Lean 4 follow-up roadmap (roles/domains parity, Lake-aware
  apidoc, Lean 4 LSP `$/lean/fileProgress` + live CI, and LeanArchitect /
  `doc-gen4` / `leanblueprintrs`) is tracked in
  [`lean-blueprint-rust-port-plan.md`](lean-blueprint-rust-port-plan.md) and
  [`source-docs-lsp-integration-plan.md`](source-docs-lsp-integration-plan.md).
- **H15:** the extension is a native subset with a packaged Python adapter.
  Pinned upstream 2.7.0 differential coverage and H15g.1-H15g.6 behavior
  mapping remain; optional H15g.7 integrations must not alter citation
  results.

**Remaining module-level `**Deferred**` inventory (audited 2026-12-11):**

- **Registry & extension bridge (`registry.rs`, `app_facade.rs`):**
  `translation_handlers` and `enumerable_nodes` maps; dynamic factory methods
  (`create_source_parser`, `create_builder`, `create_domains`); and wiring
  `PyAppFacade` no-op stubs (`add_directive`, `add_role`, `add_domain`,
  `add_builder`, `add_node`, `add_post_transform`, `add_autodocumenter`).
- **Environment & roles (`environment.rs`, `roles.rs`, `intersphinx.rs`):**
  dynamic `DomainsContainer` for extension-registered domains;
  `missing-reference` / `warn-missing-reference` event callbacks and a universal
  `doctree-resolved` hook; `intersphinx_cache_limit` expiry/refresh and
  `intersphinx_disabled_reftypes` filtering; `GUILabel.run` (`&` accelerator),
  `MenuSelection.run` (`‣`/accelerator), `Manpage.run` (`manpages_url`),
  wiring `parse_emphasized_literal` (`:samp:`/`:file:`) into `<var>` nodes,
  and structural `PendingXref` lowering for `:numref:`/`:keyword:`/`:any:`.
- **Domains (`domains/std_domain.rs`, `domains/py_domain.rs`,
  `domains/js_domain.rs`, `domains/c_domain.rs`, `domains/cpp_domain.rs`):**
  `:token:` / `.. productionlist::` resolution; `numfig`-aware `:numref:`
  title formatting and per-section `toc_secnumbers`; `:glob:` /
  `:includehidden:` toctree filtering (**H5d**); `PyDomain::objects` overload-set
  storage, broader Python AST type-hint cross-linking, and multi-module merge
  semantics (`modindex_common_prefix` / `merge_domaindata`); JS
  destructured/default-value parameter rendering and JSDoc `@param`
  annotations; and remaining C/C++ declaration grammars / AST expression parity
  (**H3f**).
- **Builders & theming (`builders/mod.rs`, `builders/html.rs`,
  `builders/json.rs`):** native help-project metadata builders (`qthelp`,
  `devhelp`, `htmlhelp`, `applehelp` — **H7f**); full Texinfo body/menu/xref
  parity and remaining EPUB/changes parity (**H7d**); remaining HTML
  semantic/theme/search-index parity (**H11.2**); native local theme metadata
  parsing (**H6d**); additional domain indices beyond `genindex`/`py-modindex`;
  `JsonBuilder` consuming resolved `env` doctrees, hierarchical `toc`, `_images`,
  domain/general `.fjson` indices, and `_sources` copy; and **keep-python**
  builders `doctest`/`coverage` (**H7e**).
- **Application, versioning, & i18n (`application.rs`, `versioning.rs`):**
  parallel read/write (`-j`, **H8d**), doctree UID versioning integration
  (`VersionableNode` on `docutilsrs::doctree::Node` + `apply_uid_transform`
  during reads, **H8e**), and document-level Sphinx i18n translation
  transforms.

Suggested order if resuming:

1. **Refresh H11 evidence**, then close the HTML/dirhtml/singlehtml semantic
  gaps without relaxing thresholds.
2. **H3f** native C grammar, then C++ grammar, domain/xref behavior, and
  C/C++-owned whole-doc parity differences.
3. **H7d/H7f** Texinfo body/menu/xref parity, unsupported EPUB cases, and
  native platform-help metadata writers.
4. **H13.5** native Markdown fixture parity and include/substitution
  diagnostics.
5. **H5a-H5c** directive state-machine, app-facing extension registration,
  remaining role, and
  `missing-reference` event behavior; structural pending-xref nodes and
  supported in-place resolution already exist.
6. **H10** Sphinx-specific highlighting behavior and byte/span parity.
7. **H6d** local theme config parsing, retaining the Python distribution
  discovery fallback.
8. **H8e** stable doctree UID/versioning integration, then **H8d** parallel
  read/write only after sequential output, persistence, and event contracts
  remain stable.
9. **H15g.1-H15g.6** pinned citation-role, processing, directive/filter,
  configuration, adapter, and builder parity slices.

Python execution (`doctest`/`coverage`), arbitrary third-party extensions,
and installed-theme distribution discovery remain explicit Python boundaries.
They do not justify keeping C/C++ domains or portable help-project metadata
on the Python implementation.

### 9.2 Current suggested execution order

The order below preserves subsystem dependencies. Within each item, choose the
smallest behavior slice where the LSP inventory identifies an in-scope API or
upstream-test gap and the current LLVM report identifies reachable missed
branches. The subsystem-level comparison is only a locator: for example,
`domains & source_docs` combines several domains, including the active H3f
native C/C++ parser work, so its aggregate callable delta must be split by
native ownership before creating port work.

| step | items | rationale |
| --- | --- | --- |
| 1 | **H11.2** | refresh the stale post-Dec 8 result and finish real-theme HTML/dirhtml/singlehtml semantic parity |
| 2 | **H3f** | implement C and C++ declaration grammars natively and close their strict whole-doc parity gaps |
| 3 | **H7d/H7f** | complete Texinfo and EPUB residuals, then implement the native platform-help metadata writers |
| 4 | **H13.5** | expand MyST fixture parity and include/substitution diagnostics |
| 5 | **H5a–H5c** | complete directive state-machine, app-facing extension registration, remaining role, and `missing-reference` event behavior |
| 6 | **H10** | close Sphinx-specific highlighting behavior and byte/span parity |
| 7 | **H6d** | parse local theme metadata natively while retaining the installed-distribution fallback |
| 8 | **H8e/H8d** | wire UID versioning first, then deterministic parallel read/write after sequential contracts stabilize |
| 9 | **H15g.1–H15g.6** | pin upstream 2.7.0 fixtures and close citation, directive/filter, configuration, adapter, and builder parity |

### 9.3 Definition of done for the H phase

- `NATIVE_BUILDERS` covers every builder in `build::make_mode::BUILDERS`
  that this project intends to own; the rest are explicitly marked
  **keep-python** in §3.
- No row in §3 or §6 is **partial** or **deferred** without either a
  linked H-item or a recorded **keep-python** decision.
- `cargo test -p sphinxdocrs --features test-parity` is green and the H11
  matrix passes for every native builder.
- `sphinx-build-rs` builds this repository's own `docs/` tree natively,
  with output equivalent to Python Sphinx modulo recorded deviations.
- A representative mixed `.rst`/`.md` project completes the native
  `source_suffix` -> parser selection -> doctree persistence -> HTML write
  lifecycle, with the MyST path covered by an end-to-end test.
- Every accepted deviation appears in the §3 notes with a rationale.

### 9.4 Per-item working checklist

For each H-item:

1. Use the LSP comparison to identify the in-scope upstream API/behavior and
  locate its test(s) in `src/sphinx/tests/`; list intentional Python/FFI
  boundaries separately.
2. Inspect the current branch ranking and the focused source report. Select
  reachable branches tied to that behavior; record the baseline branch
  outcomes before editing.
3. Port the behavior test into the crate's Rust test module — or a mirrored
   `tests/test_sphinxdocrs_*.py` when the surface is PyO3-facing.
4. Implement the minimal code to pass, then rerun the same focused test and
  LLVM report. Confirm the intended branch outcome changed and the test
  asserts user-visible behavior rather than merely executing the branch.
5. Add interop checks whenever the Python boundary is touched.
6. Tag each ported function *exact parity* / *accepted deviation* /
   *pending*.
7. Run the relevant tranche gate, flip the affected row(s) in §3 and §6, and
  record the upstream/native test mapping and measured branch delta here.

---

### Tier H15 — BibTeX, CSL, linked data, and DocIndex

H15 adds a Sphinx extension compatible with the `sphinxcontrib.bibtex`
workflow, implemented as a shared Rust bibliography engine with both a native
`sphinxdocrs` adapter and a Python Sphinx adapter. CSL formatting is provided
through [Zotero's citeproc-rs](https://github.com/zotero/citeproc-rs). Optional
linked-data providers use Oxigraph or OxiRS, and an optional DocIndex
integration publishes bibliography records for search and RDF/HDT export.

This is a new extension port, not a general port of Pybtex's formatting/plugin
API. Track unsupported upstream features as explicit scope or deviations.

**Verified status (2026-11-19):** the native extension is registered as
`sphinxdocrs::extensions::bibtex`; CSL formatting is opt-in via
`csl-citeproc`, and citeproc-rs remains pinned to commit
`2ab195a1e6f84f0ff284813ece61dc62096abbfe`. `biblatex` parsing, CSL conversion,
cross-document citation-cluster processing, bibliography/footnote doctree
resolution, `bibtex_include_uncited`, and standalone `bibliography.tex` and
`bibliography.jsonld` exports are implemented. The native parser registers 29
cite/footcite role names, including the plural full-author, label, and
parenthetical variants; `cite:label`/`cite:labelpar` use the citation key
rather than a Pybtex-generated style label (accepted deviation). This remains a
native subset, not full `sphinxcontrib-bibtex` parity.

H15b now retains BibTeX source paths, raw fields, field-level provenance,
normalized author/editor names, and source-qualified duplicate-key errors.
H15c provides optional, pinned Oxigraph 0.5.13 and OxiRS 0.4.1 adapters for
local RDF files, explicit identifier-to-IRI templates, predicate mappings,
provenance-aware missing-field enrichment, and offline-by-default lookup.
H15e provides an opt-in `bibtex_docindex_enabled` contribution hook, a
`BibliographyEntry` document type, DocIndex schema v2 with v1 import support,
and Schema.org/PROV-O/CiTO HDT triples. The workspace MSRV is now Rust 1.87,
matching the existing Hdt dependency and the selected Oxigraph release; the
Oxigraph RocksDB feature remains disabled.

H15d now packages a co-installable Python adapter at `sphinxdocrs.bibtex` and
registers `sphinxcontrib.bibtex` in `sphinxdocrs.equivalents`. Rust extension
loading discovers both SphinxDocRS and Docutils equivalent groups; the native
application also accepts `sphinxcontrib.bibtex` directly. A wheel-build and
isolated `--target` install pass with all three Python adapter tests, including
a real Sphinx HTML build; the existing Python bridge suite passes 111 tests.
The focused H15 Rust extension suite passes 37 tests. The Python adapter
currently provides basic author/year/key labels and bibliography anchors
through the Rust parser; it does not yet share citeproc formatting, footnote
semantics, or native DocIndex enrichment.

The focused H15g.1 role fixture, both provider-contract tests, the
two-backend Sphinx enrichment build, the DocIndex JSON/HDT edge test, and the
DocIndex v1 import test pass. H15 is not complete: there is no packaged Python
upstream 2.7.0 differential matrix, and the remaining H15g.2-H15g.6 citation
processing, directive/filter/configuration, and builder parity work is pending.

**H15a test limitation:** the cloned citeproc-rs lockfile and the main
workspace lockfile now select `tendril 0.4.3`, which removes the packed header
and resolves the Rust 1.96 `E0793` error without a vendored source patch. The
standalone citeproc test target still stops in its pinned `datatest` git
dependency (`TDynBenchFn` is unavailable even under nightly); a direct
standalone `cargo check -p citeproc --lib` also hits two newer
`dangerous_implicit_autorefs` errors in citeproc-io. As a path dependency in
this workspace, citeproc compiles and the SphinxDocRS CSL cluster,
disambiguation, and bibliography integration tests pass. The independent
upstream test subset remains blocked, so H15a is not claimed complete.

Other recent committed changes added `NO_COLOR`/`FORCE_COLOR` handling and
normalized Python-versus-Rust build-stderr assertions in the fixture parity
tests. This strengthens the CLI/logging check but does not close H11's
semantic HTML or generated-artifact content gaps. The new diffstat utility is
diagnostic tooling only; its current report is not a parity pass, and the
workspace has uncommitted generated diffs and Makefile edits that are not
treated as committed verification evidence.

**Completed slice (2026-11-13):** `cite:empty` is registered, its keys take
part in cross-document CSL processing and therefore enter the bibliography
without `bibtex_include_uncited`, and the resolved inline node is empty. A
build without `csl-citeproc` keeps the role invisible but emits a warning that
the key could not be registered. The feature-gated native integration test,
the no-CSL fallback test, and all seven CSL-enabled bibliography tests pass.

**Completed slice (2026-11-13):** citation targets now follow the pinned
upstream grammar for comma-separated keys with optional `{pre-text}` and
`{post-text}`. The CSL resolver forwards that text for regular citations;
footnote citations discard pre/post text, matching their documented boundary.
Malformed separators, empty text, and nested braces are rejected. Table tests,
direct citeproc rendering, the native Sphinx resolution test, all eight CSL
tests, and all seven bibliography integration tests pass.

**Completed slice (2026-11-14):** `cite:ct` and `footcite:ct` are registered
as capitalized textual variants. The resolver applies CSL textual mode, adds
the available year in the same form as `:t`, capitalizes the first Unicode
character of the citation text, and retains it in footnote content. A native
build regression distinguishes lowercase `:t` from capitalized `:ct` for both
regular and footnote citations; the 8 CSL tests and 7 bibliography integration
tests pass.

**Completed slice (2026-11-14):** `cite:alp` is registered as an unbracketed
parenthetical citation. The resolver removes only the outer parentheses
produced by the active CSL style; its native build regression verifies the
visible citation text and bibliography processing.

**Completed slice (2026-11-14):** `cite:year` and `cite:yearpar` now render
year-only citations, unbracketed and parenthesized respectively, using the
BibTeX `year` or `date` field while keeping the key in CSL cluster processing.
The native build fixture verifies both output forms.

**Completed slice (2026-11-14):** `cite:author`, `cite:authorpar`,
`cite:cauthor`, and `cite:cauthorpar` use CSL AuthorOnly mode, omit the year,
and apply parenthetical/capitalization behavior from their role names. A
lowercase-author fixture verifies each output form.

**Completed slice (2026-11-14):** the `bibliography` directive's `:all:`
option includes uncited records in its rendered bibliography, independently
of the `bibtex_include_uncited` project setting. The existing cross-document
build fixture now verifies an otherwise uncited entry is included only by the
directive option. Other bibliography directive options and filtering remain
pending under H15g.3/H15g.4.

**Completed slice:** configured BibTeX files, CSL styles, and linked-data
sources are registered as document dependencies, so edits trigger incremental
rereads. DocIndex contributions upsert by stable `bibtex:<key>` IDs and remove
stale records on rebuild. Named graphs are deferred because provider stores
are transient; if they become persistent, use one graph per source with
atomic replacement. Native builds now support `--stat`, `--diff`, and
`--diff-output=PATH`; `sphinx-build-rs diff [--stat] [PATCH]` displays the
saved or selected patch. The default report is `.sphinxdocrs-last.diff`.
Focused tests cover dependency invalidation, record replacement/removal,
direct and make-mode CLI output, empty diffs, fallback rejection, and missing
patch reporting.

**Next scoped slice:** H15g.2 citation processing: add full-author/editor
fallback and configured reference/tooltip styles, then pin expected HTML,
LaTeX, and text outputs against upstream 2.7.0. H15g.3-H15g.6 remain pending;
the H15g.1 label-key behavior is an explicit accepted deviation until a
compatible bibliography-label style engine is selected.

#### H15 design boundaries

1. **One reference model.** Parse BibTeX and linked-data records into a
   canonical bibliographic record, then map that record to CSL-JSON for
   formatting. Retain the original fields, source location, source IRI, and
   field-level provenance so conversion and enrichment remain diagnosable.
2. **Global citation processing.** Store citation occurrences with key,
   document, source order, role, prefix/suffix, and locator. Process citation
   clusters after documents have been read so citeproc can disambiguate names,
   sort citations, and apply style rules consistently across the project.
3. **Backend-neutral output.** Convert formatted CSL output into Docutils
   doctree nodes, not builder-specific HTML strings. The initial renderer gate
   is HTML plus LaTeX; other builders follow the parity evidence and supported
   node model.
4. **Linked data enriches; it does not own citations.** BibTeX and explicit
   project metadata take precedence. An RDF provider may fill missing fields
   through declared mappings, but it does not change citation keys or silently
   replace supplied values.
5. **DocIndex is an optional output consumer.** Bibliographic resolution and
   CSL formatting must work when DocIndex is disabled or absent. DocIndex must
   not become the source of truth for citation lookup.

#### H15a — dependency, licensing, and package feasibility gate

Before implementing the formatter, run a small spike against the exact
[citeproc-rs repository](https://github.com/zotero/citeproc-rs):

- Pin a commit and verify it builds with the workspace toolchain. The upstream
  repository is archived, and its `citeproc` engine crate is version `0.0.1`
  with workspace-local path dependencies; do not assume the engine is a
  current, independently consumable crates.io dependency. The separately
  published `csl` crate provides CSL parsing/types, not the complete citation
  processor.
- Run a representative CSL test subset covering citation clusters,
  disambiguation, locale fallback, and bibliography rendering. Record upstream
  limitations and establish which CSL/CSL-M features are supported by the
  pinned revision.
- Decide between a pinned Git dependency and a maintained fork. Keep the
  dependency revision reproducible; do not depend on a floating branch.
- Review MPL-2.0 obligations and dependency notices before vendoring or
  redistributing any citeproc-rs code. Prefer a normal dependency to copying
  source.
- Separately select and test a BibTeX parser. It must handle nested braces,
  quoted values, concatenation, `@string`, comments, cross-references, and
  useful source spans; avoid an ad hoc line parser.

**Gate:** a locked build and fixture executable format representative CSL
items, with a recorded dependency decision and supported-feature matrix. If
the archived engine cannot pass this gate, stop before Sphinx integration and
evaluate a maintained fork or another CSL engine.

#### H15b — Rust bibliography and CSL core

Implement a Sphinx-independent Rust core so parser and citation semantics can
be tested without a Sphinx application:

- `BibDatabase` stores normalized keys, entry types, raw fields, parsed names,
  cross-reference relationships, and source diagnostics.
- `ReferenceRecord` is the canonical model shared by BibTeX and linked-data
  adapters. Its CSL-JSON conversion handles standard CSL fields and records
  unknown or lossy fields instead of silently discarding them.
- Citation records include ordered clusters, citation mode, locator and label,
  prefix/suffix, and stable occurrence identifiers for anchors/backlinks.
- CSL style and locale loading is local and deterministic in the first
  release. A configured `bibtex_csl_style` selects CSL processing; without it,
  preserve the documented legacy/default behavior rather than silently
  changing existing projects to a new style.
- BibTeX parse errors, missing keys, unsupported entry types, bad CSL XML, and
  unsupported CSL constructs produce source-aware diagnostics.

Initial behavioral scope: `:cite:` / `:cite:p:` and `:cite:t:` with multiple
keys, standard prefixes/suffixes and locators, one project-wide bibliography,
stable bibliography anchors, and unresolved-key warnings. Add foot citations,
per-document and multiple bibliography behavior, advanced filtering, and the
broader upstream role matrix as separately tested increments.

#### H15c — linked-data providers

Keep RDF storage behind a small `LinkedDataProvider` contract that resolves a
configured key/identifier/IRI to zero or one normalized `ReferenceRecord` and
returns provenance with each field. Define mappings for the supported
vocabularies and identifiers before adding inference or custom query features.

| adapter | intended role | dependency boundary |
| --- | --- | --- |
| Oxigraph | Baseline embedded RDF parser/store and SPARQL provider for local project graphs | Optional `linked-data-oxigraph` feature; choose default features deliberately because the Oxigraph crate defaults to RocksDB |
| OxiRS | Adapter to `oxirs-core` RDF storage/query APIs for projects already using OxiRS | Optional `linked-data-oxirs` feature; normalize results into the extension's own record type rather than exposing OxiRS types in the public extension API |

Add project configuration for local RDF source files, backend selection, and
identifier-to-IRI/predicate mappings. Local files are the initial default.
Remote SPARQL or identifier lookups are opt-in, bounded by timeout/result
limits and endpoint allowlists, and cached with source provenance. A normal
build must not contact the network. Include graph/source hashes and mapping
configuration in environment invalidation.

Keep the two OxiRS-related surfaces distinct: the existing
`docindexrs_native::backends::OxiRsBackend` is a DocIndex named-index adapter,
not the `oxirs-core::RdfStore` linked-data provider. The latter is the relevant
OxiRS surface for RDF lookup. Oxigraph and OxiRS results must pass the same
provider contract tests.

**Gate:** identical RDF fixtures queried through both adapters yield the same
normalized records and provenance for the supported query subset. Tests also
prove offline-by-default behavior, timeout handling, bounded results, and
deterministic merge precedence.

#### H15d — Python and native Sphinx adapters

- ✅ Package a Python extension with `setup(app)`, config values, role/directive
  registration, and a thin binding to the Rust parser. The co-installable
  module is `sphinxdocrs.bibtex`; the native application also accepts the
  upstream key `sphinxcontrib.bibtex`.
- ✅ Register the adapter in `sphinxdocrs.equivalents`, keyed by
  `sphinxcontrib.bibtex`, with the `__upstream_requires__` guard. The Rust
  resolver checks this group after `docutilsrs.equivalents`, and the resolver
  helper is packaged in the wheel.
- ✅ Keep the adapter co-installable rather than shadowing the upstream
  `sphinxcontrib-bibtex` distribution.
- **Accepted Python deviation:** role output currently uses basic author/year/key
  labels, and footcite roles are inline references rather than footnotes; the
  Python path does not yet share citeproc cluster formatting or native DocIndex
  enrichment.
- Implement native parser-time role/directive execution and citation nodes.
  `PyAppFacade.add_directive` and `add_role` are currently no-op stubs, and
  `docutilsrs` structural Directive-class support is incomplete. Therefore
  H15 depends on the relevant H5a/H5b parser/runtime work; registry entries
  alone are not a functional native extension.
- Collect citations and bibliography directives from all read documents,
  resolve them at the post-read boundary, persist normalized records and
  results, and invalidate on BibTeX/RDF/style/locale/mapping changes.
- Implement anchors, backlinks, duplicate-key diagnostics, and unresolved
  citation warnings. Start with `parallel_read_safe=False` and
  `parallel_write_safe=False`; enable either only after shared processor and
  provider state is isolated and tested.

#### H15e — optional DocIndex integration

Keep DocIndex integration disabled by default behind a setting such as
`bibtex_docindex_enabled`. Define a generic DocIndex contribution hook so
extensions can submit structured documents before the DocIndex
`build_finished` export, without making DocIndex parse citations or making the
bibliography extension depend on DocIndex internals.

- Contribute one stable DocIndex record per bibliography entry, keyed by a
  namespaced citation key and carrying formatted title, authors/year, abstract
  or available summary, DOI/IRI URL, and source provenance. Add a dedicated
  bibliography `DocumentType` and structured identifier/relationship fields
  only with an artifact-schema migration plan.
- Extend the RDF/HDT export deliberately. Today `NativeDocIndex::write_hdt`
  emits only document title, content, and type, while JSON is the authoritative
  search artifact. Add explicit bibliography-entry and citation-edge triples
  using agreed standard vocabularies (for example Schema.org/Dublin Core and
  CiTO where semantics fit); retain source-document-to-reference links and
  provenance. Do not imply those relationships exist in current artifacts.
- Preserve import compatibility for existing DocIndex JSON artifacts. If the
  document model or serialized fields change, bump
  `docindexrs_core::ARTIFACT_SCHEMA_VERSION` and test old-version handling.
- Keep output order and IDs deterministic. If the contribution hook is not
  registered or DocIndex is disabled, bibliography builds and rendered output
  must be unchanged.

Relevant existing surfaces are [the native DocIndex API](../src/docindexrs-native/src/lib.rs),
[DocIndex backends](../src/docindexrs-native/src/backends.rs),
[the artifact schema](../src/docindexrs-core/src/lib.rs), and
[the Sphinx DocIndex extension](../src/sphinxdocrs/src/extensions/docindex.rs).

#### H15f — parity, delivery order, and completion gate

Land H15 in these reviewable slices:

1. **H15a:** pinned citeproc-rs build/test and licensing decision; BibTeX
   parser selection; public extension-name/package coexistence decision.
2. **H15b:** parser, canonical record, BibTeX-to-CSL conversion, diagnostics,
   and parser fixtures.
3. **H15c:** citeproc adapter, CSL style/locale loading, citation-cluster
   processing, and CSL regression fixtures.
4. **H15c/H15d:** linked-data provider contract and optional Oxigraph/OxiRS
   adapters; run shared contract tests for both.
5. **H15d:** resolver/package changes, Python setup path, native parser
   execution, doctree nodes, HTML/LaTeX output, persistence, and incremental
   invalidation.
6. **H15e:** opt-in DocIndex contribution, artifact migration/version tests,
   RDF/HDT citation edges, and disabled-path regression tests.
7. **H15f:** feature matrix, documentation, accepted deviations, and release
   packaging checks.

Verification must include Rust core fixtures; a representative citeproc-rs
CSL test subset; Python Sphinx builds with the extension; native
`sphinx-build-rs` builds using the Rust equivalent; HTML and LaTeX citation
link/anchor checks; multi-document and incremental rebuild cases; both RDF
provider contract suites; and DocIndex JSON/HDT schema and relationship tests.
Reuse the strict semantic HTML comparator for text, links, and anchors where
the Python and Rust outputs are intended to match. Do not relax global parity
thresholds for this extension.

H15 is complete when the Python and Rust Sphinx paths produce deterministic
CSL-formatted citations and bibliographies from the same fixtures, linked-data
enrichment is optional and offline by default, DocIndex export is independently
optional and schema-versioned, and every unsupported upstream feature or
citeproc-rs limitation is documented as an explicit deviation.

#### H15g — sphinxcontrib-bibtex 2.7.0 functional-parity work plan

The native adapter registers 29 cite/footcite role names and provides
parser-backed bibliography directives, CSL formatting, and cross-document
resolution. Registration is not proof of output parity: H15g.1 still needs
variant-by-variant grammar and output checks, while citation-cluster
processing, directive options/filters, full Python adapter semantics, and
Python/Rust fixture parity remain open. Use the published
`sphinxcontrib-bibtex` 2.7.0 usage/API as the initial reference surface and
pin the upstream version in parity fixtures so future upstream changes do not
silently redefine this target. Record each feature as **exact parity**,
**accepted deviation**, or **pending**, with a Python/Rust fixture pair and
the relevant output builders.

The work is ordered by the shared data model and parser/runtime dependencies;
do not implement a user-visible option as a parser-only flag if resolution,
rendering, persistence, and invalidation do not honor it end to end.

| slice | behavior to implement and verify | required evidence |
| --- | --- | --- |
| **H15g.1 citation grammar and roles** | 29 role names are registered, but verify each documented alias/mode (`cite`, `cite:p`, `cite:t`, `cite:ps`, `cite:ts`, `cite:ct`, `cite:cts`, `cite:alp`, `cite:alps`); label/year/author variants including plural, parenthetical, and capitalized forms; `cite:empty`; and the corresponding `footcite` variants. Check comma-separated keys, pre/post-text on regular citations, locator labels, whitespace, and escaped-space behavior. Footnote citations retain upstream's no-pre/post-text limitation. | Table-driven parser tests; single- and multi-key output snapshots; malformed/unknown key diagnostics; HTML/LaTeX references and anchors. Pin expected outputs to upstream 2.7.0 and map each registered role to its behavior test. |
| **H15g.2 citation processing** | Process clusters in source order using citeproc, including disambiguation, author/editor fallback, full-author requests, locale/style selection, and stable occurrence identity. Implement `bibtex_reference_style`, `bibtex_foot_reference_style`, tooltip configuration, and tooltip style where the selected engine can express them. Verify repeated citations, citations across documents, no-cite registration, and footnote numbering/order/repeated `footbibliography` behavior. | Focused fixtures against citeproc-rs plus upstream-generated expected HTML/LaTeX/text for the same `.bib`/CSL inputs; deterministic clean and incremental builds. |
| **H15g.3 bibliography selection and placement** | Support zero/one/many bibliography directives; source-relative BibTeX file arguments; manually listed keys; `:all:`, `:cited:`, `:notcited:`, and per-directive style; `:list: paragraph|bullet|enumerated`, `:enumtype:`, and `:start:`; `:keyprefix:` and `:labelprefix:`; and document-local/multi-document citation ownership. `footbibliography` includes only preceding, not-yet-emitted foot citations in that document. Define duplicate local/global citation behavior and diagnostics instead of silently choosing one bibliography. | Directive option validation; matrix tests for two documents, two bib files and multiple bibliography locations; repeated keys and listing precedence; output parity for paragraph/list forms. |
| **H15g.4 filter semantics** | Implement a deliberately bounded, non-evaluating filter parser matching the documented safe subset: boolean `and`/`or`/`not`; equality/order comparisons; case-insensitive regex `%`; strings and set literals/operators; and the documented `type`, `key`, `cited`, `docname`, `docnames`, author/editor and entry-field identifiers. Listed keys remain included regardless of filtering. Return source-located syntax/evaluation diagnostics. Never call Python `eval` or accept arbitrary expression execution. | Parser/evaluator unit tests including malformed and adversarial expressions; differential fixture matrix against upstream 2.7.0; proof that filters cannot execute code. |
| **H15g.5 configuration and references** | Match `bibtex_bibfiles` and `bibtex_encoding` defaults; style and reference-style names; bibliography/footbibliography headers; tooltip switches; cite/footcite/bibliography/footbibliography ID templates and sanitization; and warning categories/suppression. Include relevant configuration and external bibliography/style inputs in environment invalidation. | Configuration default/override tests; stable ID and collision tests; warnings-as-errors and suppression tests; edit-one-input incremental rebuild tests. |
| **H15g.6 extension and builder integration** | Complete the native extension execution path and Python `setup(app)` adapter, with a documented coexistence/extension-name policy and resolver/package discovery. Persist only serializable shared citation state. Render the same semantic citations through HTML, LaTeX, text, and other supported writers; preserve cross-document links, bibliography backrefs, and deterministic anchors. Keep `bibtex_bibfiles` reading offline by default. | Installed-wheel import/setup test; Rust and Python Sphinx fixture builds; strict HTML text/link/anchor comparison; LaTeX and text output checks; parallel/incremental safety tests before advertising either safety flag. |
| **H15g.7 optional project integrations** | After the core parity slices, add linked-data enrichment and DocIndex export as opt-in consumers. Preserve explicit BibTeX/project values over enrichment, attach provenance, and keep both integrations disabled without changing citation results. Version DocIndex schema changes and include bibliography records/citation edges only under the agreed vocabulary and schema migration. | Shared Oxigraph/OxiRS provider contracts; offline/timeout/bounds tests; DocIndex old-schema compatibility and JSON/HDT relationship checks; disabled-path byte/semantic regression. |

**Compatibility boundary:** the target is the documented Sphinx extension
workflow, not a byte-for-byte port of Pybtex's Python formatting/style/plugin
API. User-defined Pybtex formatter, name, sorting, and label plugins, Python
callbacks that mutate arbitrary doctree nodes, and undocumented extension
internals remain out of scope unless a concrete consumer and a compatible
Rust/Python contract are agreed. CSL style support is defined by the pinned
citeproc-rs engine; unsupported CSL/CSL-M behavior must be listed as a
specific deviation, not described as general parity.

**Completion gate:** every row above has a fixture-backed status and no
unresolved **pending** item inside the declared compatibility boundary. The
upstream and native builds use identical source/BibTeX/CSL fixtures; check
HTML text, links, IDs, footnote ordering, and bibliography membership, plus
LaTeX and text output. Run clean and incremental builds, and verify that the
existing sustainablefactory bibliography and its LaTeX/JSON-LD exports still
work. Do not claim full functional parity based only on the current example
roles/directives or on a successful build.

## 10. J-phase — source-encoding hardening follow-ups

Origin: a 2026-08-01 security-analyst review of the `--input-encoding` /
`source_encoding` patch set (`src/docutilsrs/src/encoding.rs`,
`src/sphinxdocrs/src/{environment,search,config}.rs`, the `rst2*` CLI
binaries). That patch's stated goal — strict decoding, never silently
reinterpreting malformed UTF-8 as Latin-1 — was achieved and is covered
by `encoding::tests` (six regressions: UTF-8 BOM, Latin-1, invalid
UTF-8, `windows-1252`, UTF-16 BOM, coding declarations) plus the full
`sphinxdocrs` suite (732 passed). The review found the strictness goal
is undermined one layer down by alias-spelling handling, plus a few
smaller parity/observability gaps. None are structural blockers; all
are independent leaves like Tier H1.

| id | task | files | severity | notes |
| --- | --- | --- | --- | --- |
| **J1** | Normalize encoding labels (strip non-alphanumerics, compare against a canonical alias table) *before* falling through to `encoding_rs::Encoding::for_label`. Today only the literal strings `"latin-1"`/`"iso-8859-1"` get true byte→codepoint Latin-1 decoding; other common aliases for the same encoding — `latin1`, `l1`, `cp819`, `ibm819`, `csisolatin1`, `iso8859-1` (no hyphen after `iso`) — fall through to `encoding_rs`, which per the WHATWG Encoding Standard resolves *all* of those labels to **`windows-1252`**, not real ISO-8859-1. Bytes `0x80–0x9F` therefore decode differently (C1 controls vs. €/curly-quotes/dashes) purely based on which spelling of "Latin-1" was used in `--input-encoding` or a `.. coding:` declaration, with no error. This is the same silent-misinterpretation failure mode the patch set was written to eliminate, just resurfacing via alias spelling. | `src/docutilsrs/src/encoding.rs` | **high** | no regression test yet; add one per alias spelling once fixed |
| **J2** | `SearchIndex::build_and_write` / `build_and_write_with_env` silently `continue` past any document that fails to decode, with no warning logged. Before this patch, a malformed-encoding document was still indexed (garbled, but present); now it is strictly excluded from `searchindex.js` with zero diagnostic, so a doc can silently vanish from site search. Add a build warning (matching the `tracing`/log conventions used elsewhere in the crate) when a document is skipped for a decode error. | `src/sphinxdocrs/src/search.rs` | **medium** | trades "wrong content" for "invisible content" |
| **J3** | Generic `utf-16`/`utf-32` labels (without an explicit `-le`/`-be` suffix) bypass the hardcoded BOM-stripping branches and fall to `encoding_rs::decode_without_bom_handling_and_without_replacement`, which — as the name says — never strips a BOM and always assumes little-endian for bare `"utf-16"`/`"utf-32"` labels. A real BOM in the source is left as a literal U+FEFF in the decoded text, and endianness is silently wrong for `--input-encoding utf-16` against a big-endian file. | `src/docutilsrs/src/encoding.rs` | **medium** | either special-case bare `utf-16`/`utf-32` like the `-le`/`-be` branches do, or reject the bare label and require an explicit endianness |
| **J4** | `rst2*` CLI binaries default to a strict `"utf-8"` decode when `--input-encoding` isn't passed (`bin/rst2html5.rs` and siblings), rather than `decode_source_auto` (BOM + `coding:` sniffing) the way `SphinxConfig::source_encoding()` defaults to `"utf-8-sig"`. A UTF-8-BOM'd standalone `.rst` file keeps a leading U+FEFF in the parsed source instead of having it stripped. Pre-existing gap (old code used `fs::read_to_string` too), but now inconsistent with the auto-detection infra that exists everywhere else. | `src/docutilsrs/src/bin/rst2*.rs` | **low** | align default with `decode_source_auto` or `"utf-8-sig"` |
| **J5** | `detect_encoding`'s `coding:`-declaration scanner splits only on `b'\n'`. Upstream Docutils (`docutils/io.py`, `Input.determine_encoding_from_data`) uses `data.splitlines()[:2]`, whose universal-newline splitting also recognizes bare `\r`. A classic CR-only first line would hide the declaration from the scan. Rare (legacy Mac line endings) but a genuine parity gap against the `coding_slug = re.compile(br'coding[:=]\s*([-\w.]+)')` pattern being ported. | `src/docutilsrs/src/encoding.rs` | **low** | match `[u8]::split` on `\n`/`\r\n`/`\r`, or a small manual line-boundary scan |
| **J6** | No bound on the declaration-scan window: a file whose first "line" has no `\n` at all (e.g. one huge minified/data line) still gets `.to_ascii_lowercase()` over the *entire* buffer just to look for `coding:`, doubling memory for that document. Cap the scan to the first ~1–2 KB. | `src/docutilsrs/src/encoding.rs` | **low** | defensive hardening against pathological inputs, not an exploitable vuln on its own |

**Process note (not a code item):** the commit that introduced this
encoding work also staged an unrelated `.vscode/settings.json` change
(`chat.tools.terminal.autoApprove` for `cargo fmt`/`test`/`check`).
Recommend splitting that into its own commit — auto-approving command
execution shouldn't silently ride along with a decoding-strictness fix.

**Status (2026-08-01):** J1–J6 are implemented and regression-tested.
Latin-1 aliases are canonicalized before codec fallback; bare UTF-16/32
labels use a BOM when present and otherwise retain little-endian behavior;
declaration scanning recognizes LF, CRLF, and CR within a bounded 2 KiB
window. Search-index decode skips now emit `WARNING:` diagnostics, and the
native `rst2*` binaries use automatic BOM/declaration detection unless an
explicit `--input-encoding` is supplied.

**Exit:** J1–J6 fixed and regression-tested; no accepted deviations remain
for this source-encoding hardening phase.
