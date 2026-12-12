# Sphinx & Docutils 100% Branch Coverage Plan

Target crates: `sphinxdocrs` ([`src/sphinxdocrs/`](../src/sphinxdocrs/)) and `docutilsrs` ([`src/docutilsrs/`](../src/docutilsrs/)), plus their Python interop wrappers ([`src/coverage.md`](../src/coverage.md)).
This plan complements [sphinxdocrs-coverage-console-plan.md](./sphinxdocrs-coverage-console-plan.md) and [sphinxdocrs-port-plan.md](./sphinxdocrs-port-plan.md) using the existing coverage artifacts already present in the repository.

---

## 1. Current Baseline (from Existing Reports)

### `sphinxdocrs` (2026-12-12 all-target `llvm-cov` report)

Source: `target/llvm-cov-target/` profdata summarized in [sphinxdocrs-coverage-console-plan.md](./sphinxdocrs-coverage-console-plan.md).

- **Totals:** **81.02% branches** (`1,957 / 10,312` missed across 67 of 111 files; 33 files at 100.00%, 11 files with 0 branches), **93.91% lines** (`4,347 / 71,359` missed), **91.33% functions** (`543 / 6,260` missed), **93.16% regions** (`8,186 / 119,689` missed).
- **Missed-branch distribution across the 67 incomplete files:**
  - `>= 50` missed (9 files): **1,335** missed (68.2% of gap)
  - `15–49` missed (14 files): **434** missed (22.2%)
  - `5–14` missed (19 files): **144** missed (7.4%)
  - `1–4` missed (25 files): **44** missed (2.2%)
- **Test-internal branch inflation:** ~21% of raw branch-expression misses across instantiations (`1,776 / 8,404`) reside inside `#[cfg(test)]` blocks (for example `environment.rs` has `1,281` raw test-internal misses vs `1,212` production misses, and `source_docs/lsp_backend.rs` has `191` vs `204`), driven by `assert!(matches!(x, Pat if cond))` and short-circuit `&&` assertions that LLVM instruments as branches.

### `docutilsrs` (existing artifacts)

- **Existing `llvm-cov` profdata:** **48.69% branches** (`1,840 / 3,586` missed across 23 library files; only [roles.rs](../src/docutilsrs/src/roles.rs) is at 100.00%, [transforms.rs](../src/docutilsrs/src/transforms.rs) has 0 branches, 21 files have misses). **Scope caveat:** this profdata only captures `docutilsrs` code paths executed transitively by `sphinxdocrs` tests — `docutilsrs`’s own tests ([`src/docutilsrs/tests/`](../src/docutilsrs/tests/)) and 10 binaries ([`src/docutilsrs/src/bin/`](../src/docutilsrs/src/bin/)) did not execute in that run.
- **Historical full-workspace [lcov.info](../reports/2026-07-04T13:41:48+00:00/lcov.info):** **58.35% branches** (`783 / 1,342`), **69.12% lines**, recorded prior to major additions/expansions in `latex_ast.rs`, `signature.rs`, `encoding.rs`, `notebook_parser.rs`, `notebook_writer.rs`, `pdf.rs`, `plugins.rs`, `xml_writer.rs`, and `text_writer.rs`.

### Python wrapper layer ([`src/coverage.md`](../src/coverage.md))

- `docutilsrs/python/*` is at **100% statements** (`docutilsrs_hybrid.py`, `docutilsrs_plugins.py`, `docutilsrs_pygments.py`).
- `sphinxdocrs/python/` has gaps in [bibtex.py](../src/sphinxdocrs/python/sphinxdocrs/bibtex.py) (**83%**, 22 missed statements) and [plugins.py](../src/sphinxdocrs/python/sphinxdocrs/plugins.py) (**73%**, 15 missed statements).
- The `test-python` target in [Makefile](../Makefile) currently collects statement coverage only and should enable `--cov-branch`.

---

## 2. Cross-Cutting Rules & Tooling Hygiene

1. **Eliminate `#[cfg(test)]` branch inflation:** Replace `assert!(matches!(x, Pat if cond))` and compound `assert!(a && b)` inside inline `#[cfg(test)]` modules with explicit `match` blocks or separate `assert!` statements so test-only assertions do not create unreachable `False` branches in `llvm-cov`.
2. **Prune redundant guards vs C5 exceptions:** Remove provably redundant production guards (for example `if let Some(parent) = path.parent()` immediately after `outdir.join(non_empty_filename)`) instead of fabricating impossible OS states. Document genuinely unreachable OOM or platform-exclusive arms (such as `app_facade.rs`’s 1/72 `PyResult` OOM arm) explicitly under C5 policy rather than using directory-level exclusions.
3. **Cover non-default Cargo features:** Default `llvm-cov` skips `csl-citeproc`, `linked-data-oxigraph`, `linked-data-oxirs`, `docindexrs`, `http-reqwest`, `sqlite-error-db`, `tectonic`, `rust-source-analysis`, `lean-source-analysis`, and `test-parity` in [src/sphinxdocrs/Cargo.toml](../src/sphinxdocrs/Cargo.toml) (and `tectonic` / `test-parity` in [src/docutilsrs/Cargo.toml](../src/docutilsrs/Cargo.toml)). Use a multi-feature `llvm-cov --no-clean` pass (with identical `--branch` flags on every invocation) to close feature-gated branches cleanly.
4. **Preserve parallel test isolation:** Keep process-global `PATH` immutable (inject binary paths directly as in [http_client.rs](../src/sphinxdocrs/src/http_client.rs)), guard `std::env` mutations with module mutexes, and guard monkeypatched `importlib.metadata.entry_points` with `entry_points_test_guard()`.
5. **Ratchet branch gates:** Use [rank_llvm_cov.py](../tools/rank_llvm_cov.py) to prioritize by absolute missed-branch count and ratchet `--fail-under-branches` across `85% -> 90% -> 95% -> 98% -> 100%`.

---

## 3. Plan for `sphinxdocrs` (`1,957` Missed Branches -> `0`)

### Phase S1 — Tagged Priority: [epub.rs](../src/sphinxdocrs/src/builders/epub.rs) (`43 / 146` missed, `70.55%`)

Close all remaining missed branches in [epub.rs](../src/sphinxdocrs/src/builders/epub.rs) using deterministic `TempDir` + Python `zipfile` unit tests:

- **`resolve_epub_links` & `epub_target_uri`:** Build documents containing external URLs (`is_url`), `.html#fragment` cross-references, and non-`.html` references.
- **`order_epub_documents`:** Exercise missing `root_doc`, `toctree::resolve` child ordering, and duplicate or unreferenced orphan docnames.
- **`epub_version`, `package_entries`, & `epub_use_index`:** Test `epub_version` as `ConfigVal::Float(3.0)` (`fract() == 0.0`), `"3.1"` (`opf:scheme` branch), and `"3.0"` with `cover_image` (`properties="cover-image"`), plus explicit `epub_use_index = false` and `html_use_index` fallback.
- **`collect_epub_assets` & `stage_epub_files`:** Place nested subdirectories and unsupported-extension files inside `_static` / `_images`, and run `build_all` twice into the same `outdir` to hit the unchanged-`_static/` skip branch (and audit/prune redundant `destination.parent()` guards in `stage_configured_epub_file` and `stage_epub_files`).
- **`epub_css_links`:** Cover `html_css_files` fallback, malformed 2-element lists (non-string filename), `/` root-relative URLs, empty/non-string attribute values, and non-`media` attributes.
- **`safe_epub_path`, `configured_epub_pages`, `configured_epub_cover`, & `render_epub_cover_page`:** Cover absolute/`..` path rejection, `epub_pre_files`/`epub_post_files` (valid and malformed entry shapes), `epub_cover` empty list / wrong arity / `Null` template / non-`image/*` media type, bundled `sphinx/themes/epub` fallback template, template without `{% block content %}`, unterminated `{% block content %}` error, and full-`<html>` cover output.
- **`EpubBuilder::build_all` & `epub_guide_entries`:** Test `env.all_docs.is_empty()` (`discover_docnames_pub`), `epub_writing_mode = "vertical"` (`rtl` / `horizontal` scroll axis) and invalid `epub_writing_mode` errors, `archive(..., None)` vs `Some(stagedir)`, invalid `epub_guide` shapes, and explicit `"cover"` guide suppressing the automatic cover guide.

### Phase S2 — Top 8 Core Subsystems (`1,229` missed, 62.8% of `sphinxdocrs` gap)

| Order | Module | Missed / Total | Current % | Primary Targets |
| --- | --- | ---: | ---: | --- |
| 1 | [environment.rs](../src/sphinxdocrs/src/environment.rs) | 668 / 2,990 | 77.66% | Clean up `#[cfg(test)]` `matches!` assertions (`move_field_body`, `replace_type_field_body`, `L12980–16733`); test `python_class_context`, `expand_rust_module_directives`, `first_sentence`, `resolve_c_aliases`, Python/C-family docfield transforms, C++ expression/type encoding, `expand_myst_autodoc_directives`, `expand_outline_directives`, and `expand_sphinxgrep_directives` options. |
| 2 | [builders/html.rs](../src/sphinxdocrs/src/builders/html.rs) | 136 / 386 | 64.77% | `attach_viewcode_links`, `render_view_source_page`, `render_viewcode_page` (Python AST + Rust workspace lookup + missing source fallback), `render_inheritance_nodes`, `render_graphviz_nodes` (error/SVG/PNG/alt paths), and real-theme `build_all` fallback for `_modules/index` and `genindex`. |
| 3 | [source_docs/lsp_backend.rs](../src/sphinxdocrs/src/source_docs/lsp_backend.rs) | 111 / 375 | 70.40% | Clean up `#[cfg(test)]` `matches!` helpers (`analyze_file`, `collect_source_files`, `symbol_is_test_function`, `source_paths`); cover `read_frame` (EOF, bad/missing `Content-Length`, oversized frames), `start` failures, hover/definition budget limits, `MAX_SOURCE_DOCUMENT_BYTES`/`MAX_SOURCE_FILES` truncation, `lean_rpc_probe`, and classify `#[cfg(windows)]` arms. |
| 4 | [outline.rs](../src/sphinxdocrs/src/outline.rs) | 104 / 536 | 80.60% | `try_live_lsp_outline`, `build_lsp_outline`, `format_tree` (JSON/Markdown/tree modes, depth/filters), `enrich_from_srcdir`, `build_doctree_node`, `build_doctree_outline`. |
| 5 | [theme_render.rs](../src/sphinxdocrs/src/theme_render.rs) | 71 / 374 | 81.02% | `sections`, `local_toc_for_theme`, `cpp_member_toc_title`, template fallback error paths, plus `#[cfg(test)]` cleanup (`new`, `build_global_context`, `render_page_with_template`). |
| 6 | [apidoc/generate.rs](../src/sphinxdocrs/src/apidoc/generate.rs) | 68 / 246 | 72.36% | `recurse_python_tree`, `visit`, `effective_source_mode`, `parse_lakefile_lean`, `recurse_lean_lake_tree`, `source_files`. |
| 7 | [autodoc.rs](../src/sphinxdocrs/src/autodoc.rs) | 61 / 280 | 78.21% | `document_source`, `select_members` (inherited/private/special/imported), `collect`, `render_class_with_name`, `render_module_from_runtime`, `definition_url`. |
| 8 | [domains/signature.rs](../src/sphinxdocrs/src/domains/signature.rs) | 60 / 364 | 83.52% | `strip_cpp_attributes`, `function_parameter_range`, `configured_c_attribute_end`, `strip_c_attributes_before_name`, `strip_default_value`, `last_top_level_word`. |

### Phase S3 — Mid-Tier Modules (`15–56` missed, `402` missed across 14 files)

- **Source-docs, search, & grep (`204` missed):**
  [source_docs/embedded_lsp.rs](../src/sphinxdocrs/src/source_docs/embedded_lsp.rs) (`56/284`),
  [search.rs](../src/sphinxdocrs/src/search.rs) (`43/186`),
  [source_docs.rs](../src/sphinxdocrs/src/source_docs.rs) (`41/213`),
  [grep.rs](../src/sphinxdocrs/src/grep.rs) (`39/333`),
  [bin/sphinx_source_port.rs](../src/sphinxdocrs/src/bin/sphinx_source_port.rs) (`25/52`).
- **Domains, config, builders, & extensions (`241` missed):**
  [domains/scan.rs](../src/sphinxdocrs/src/domains/scan.rs) (`47/344`),
  [domains/cpp_domain.rs](../src/sphinxdocrs/src/domains/cpp_domain.rs) (`47/264`),
  [config.rs](../src/sphinxdocrs/src/config.rs) (`31/238`),
  [builders/latex.rs](../src/sphinxdocrs/src/builders/latex.rs) (`26/74`),
  [builders/json.rs](../src/sphinxdocrs/src/builders/json.rs) (`20/92`),
  [extensions/mod.rs](../src/sphinxdocrs/src/extensions/mod.rs) (`20/42`),
  [theme_static.rs](../src/sphinxdocrs/src/theme_static.rs) (`19/76`),
  [quickstart/generate.rs](../src/sphinxdocrs/src/quickstart/generate.rs) (`17/78`),
  [autodoc_runtime.rs](../src/sphinxdocrs/src/autodoc_runtime.rs) (`16/92`).

### Phase S4 — Tail Closure (`1–14` missed, `188` missed across 44 files) & Python Layer

- **CLI binaries (`49` missed):** [sphinx_build.rs](../src/sphinxdocrs/src/bin/sphinx_build.rs) (`14`), [sphinx_apidoc.rs](../src/sphinxdocrs/src/bin/sphinx_apidoc.rs) (`14`), [sphinx_autodoc.rs](../src/sphinxdocrs/src/bin/sphinx_autodoc.rs) (`7`), [sphinx_outline.rs](../src/sphinxdocrs/src/bin/sphinx_outline.rs) (`6`), [sphinx_errors.rs](../src/sphinxdocrs/src/bin/sphinx_errors.rs) (`5`), [sphinx_quickstart.rs](../src/sphinxdocrs/src/bin/sphinx_quickstart.rs) (`3`), [sphinx_autogen.rs](../src/sphinxdocrs/src/bin/sphinx_autogen.rs) (`1`). Exercise via `run_with_args` and `tests/cli_bins.rs`.
- **Remaining 37 modules (`139` missed):** [application.rs](../src/sphinxdocrs/src/application.rs) (`11`), [locale.rs](../src/sphinxdocrs/src/locale.rs) (`10`), [scan.rs](../src/sphinxdocrs/src/scan.rs) (`10`), [builders/linkcheck.rs](../src/sphinxdocrs/src/builders/linkcheck.rs) (`9`), [domains/python_adapter.rs](../src/sphinxdocrs/src/domains/python_adapter.rs) (`8`), [intersphinx.rs](../src/sphinxdocrs/src/intersphinx.rs) (`7`), [intl.rs](../src/sphinxdocrs/src/intl.rs) (`6`), [builders/manpage.rs](../src/sphinxdocrs/src/builders/manpage.rs) (`6`), [extensions/linked_data.rs](../src/sphinxdocrs/src/extensions/linked_data.rs) (`6`), `source_analysis/*` (`10`), `build/{output_diff,make_mode,logging}.rs` (`12`), `builders/{singlehtml,changes,gettext,text,pseudoxml,xml}.rs` (`15`), `domains/{c_domain,py_sig,py_domain}.rs` (`10`), plus the 1–3 miss files (and document `app_facade.rs`’s 1/72 OOM guard under C5).
- **Python bindings:** Enable `--cov-branch` in `make test-python` and add branch tests for [bibtex.py](../src/sphinxdocrs/python/sphinxdocrs/bibtex.py) and [plugins.py](../src/sphinxdocrs/python/sphinxdocrs/plugins.py).

---

## 4. Plan for `docutilsrs` (`1,840` Transitive Missed Branches -> `100%`)

### Phase D0 — Establish Clean `docutilsrs` All-Target Baseline

Because the existing `llvm-cov` profdata only captured transitive `sphinxdocrs` calls, measure the true `docutilsrs` baseline first (including `--bins`, `--tests`, `notebooks`, and `tectonic_cli`, excluding `extension-module`):

```sh
PYTHONPATH="$PWD/src/docutils" cargo +nightly llvm-cov -p docutilsrs \
  --lib --bins --tests --features notebooks,tectonic_cli \
  --branch --summary-only -- --quiet --test-threads=4 \
  | python3 tools/rank_llvm_cov.py --limit 0
```

### Phase D1 — Parser, Doctree, Encoding, & Signatures (`890` missed in transitive baseline)

Map gaps directly to upstream `src/docutils/docutils/test/`:

1. **[parser.rs](../src/docutilsrs/src/parser.rs) (`747 / 1,868` missed):** `parse_directive` (all directive options, malformed options, admonitions, math, CSV/list tables, include/raw), `parse_blocks_with_opts`, `parse_grid_table`, `parse_def_list`, inline markup edge cases, and `#[cfg(test)]` `emit_block` assertion cleanup.
2. **[signature.rs](../src/docutilsrs/src/signature.rs) (`70 / 150` missed):** `domain_signature_base`, `cpp_type_signature`, `replace_cpp_anonymous_names`, `normalize_c_pointer_attribute_qualifiers`, `matching_signature_delimiter`.
3. **[encoding.rs](../src/docutilsrs/src/encoding.rs) (`41 / 60` missed):** `detect_encoding` and `decode_source` (UTF-8/16/32 BOMs, PEP-263/RST encoding cookies, fallback decoders, error handlers).
4. **[doctree.rs](../src/docutilsrs/src/doctree.rs) (`32 / 44` missed):** `convert` (node serialization/deserialization variants), `next`, `set_source`, `detach`.

### Phase D2 — Writers, Notebooks, Code-Block, & PDF (`595` missed in transitive baseline)

1. **[html5_writer.rs](../src/docutilsrs/src/html5_writer.rs) (`204 / 368` missed):** Exhaustive `NodeKind` coverage in `emit_enter`, `render_contents`, `is_compactable`, `signature_position_after_replacements`, and HTML5 option combinations in [html5_coverage.rs](../src/docutilsrs/tests/html5_coverage.rs).
2. **[latex_ast.rs](../src/docutilsrs/src/latex_ast.rs) (`101 / 214` missed) & [latex_writer.rs](../src/docutilsrs/src/latex_writer.rs) (`31 / 36` missed):** `parse_tex_str_into`, `apply_tex_frontmatter_metadata`, `parse_tex_toctree_env`, `append_item`, `parse_macro_command`, `emit`, `find_footnote_or_citation_body` (via [latex_coverage.rs](../src/docutilsrs/tests/latex_coverage.rs)).
3. **[manpage_writer.rs](../src/docutilsrs/src/manpage_writer.rs) (`69 / 120` missed):** `emit_enter`, `emit_tbl_table`, `render_cell_troff`, `find_first_title` (via [manpage_coverage.rs](../src/docutilsrs/tests/manpage_coverage.rs)).
4. **[xml_writer.rs](../src/docutilsrs/src/xml_writer.rs) (`53 / 70` missed), [writer.rs](../src/docutilsrs/src/writer.rs) (`43 / 60` missed), & [text_writer.rs](../src/docutilsrs/src/text_writer.rs) (`35 / 50` missed):** Exhaustive `NodeKind` rendering in `write_node_enter`, `write_node_once`, and `render_block_recursive` (via [pseudoxml_coverage.rs](../src/docutilsrs/tests/pseudoxml_coverage.rs) and unit option matrices).
5. **[odt_writer.rs](../src/docutilsrs/src/odt_writer.rs) (`28 / 28` missed) & [zip_writer.rs](../src/docutilsrs/src/zip_writer.rs) (`2 / 2` missed):** Expand [odt_coverage.rs](../src/docutilsrs/tests/odt_coverage.rs) across tables, images, footnotes, styles, headers/footers, and ODF config overrides.
6. **[notebook_parser.rs](../src/docutilsrs/src/notebook_parser.rs) (`23 / 28` missed), [notebook_writer.rs](../src/docutilsrs/src/notebook_writer.rs) (`22 / 22` missed), [pdf.rs](../src/docutilsrs/src/pdf.rs) (`10 / 10` missed), & [code_block.rs](../src/docutilsrs/src/code_block.rs) (`9 / 34` missed):** Cover `--features notebooks` roundtrips (MyST markdown, code/raw cells, outputs), `preflight_tex_for_ratex` / `compile_tex_to_pdf_with_runner` with a fake runner, and Pygments bridge/line-length edges.

### Phase D3 — CLI, Inclusion Security, PyO3/Plugins, & 10 Binaries (`320` missed + `src/bin/*.rs`)

1. **[cli.rs](../src/docutilsrs/src/cli.rs) (`70 / 104` missed):** `glob_match_segment_chars`, `glob_match_segments`, `check_include_source_root` (path traversal & symlink escapes), `file_insertion_is_enabled`.
2. **[plugins.rs](../src/docutilsrs/src/plugins.rs) (`177 / 228` missed), [python.rs](../src/docutilsrs/src/python.rs) (`65 / 76` missed), & [lib.rs](../src/docutilsrs/src/lib.rs) (`8 / 8` missed):** `invoke_python_directive`, `apply_transforms`, `python_attribute_value`, `register_native_parser`, `python_node_to_block`, `Document::findall`/`traverse` predicates (`class_or_predicate_matches`, `condition_matches`), and PyO3 entry points (`py_parse_to_odt`, `py_parse_to_manpage`).
3. **All 10 CLI binaries in [`src/docutilsrs/src/bin/`](../src/docutilsrs/src/bin/):** `docutils.rs`, `rst2html.rs`, `rst2html4.rs`, `rst2html5.rs`, `rst2latex.rs`, `rst2man.rs`, `rst2odt.rs`, `rst2pseudoxml.rs`, `rst2s5.rs`, and `rst2xetex.rs` (5 of 10 had 0% coverage in historical `lcov.info`). Add CLI execution, option, and I/O error tests in [cli_parity.rs](../src/docutilsrs/tests/cli_parity.rs) or binary unit tests.

---

## 5. Execution Sequence & Authoritative Verification Gates

1. **Phase D0 + test-inflation cleanup:** Establish the true `docutilsrs` all-target baseline and eliminate `#[cfg(test)]` `matches!`/`&&` branch inflation across `environment.rs`, `lsp_backend.rs`, `theme_render.rs`, and `parser.rs`.
2. **Phase S1 ([epub.rs](../src/sphinxdocrs/src/builders/epub.rs)):** Close all 43 missed branches to reach 100.00%.
3. **High-ROI core tranches (S2 + D1):** Close `sphinxdocrs`’s top 8 core subsystems alongside `docutilsrs`’s parser, signature, encoding, and doctree modules.
4. **Mid-tier & writers (S3 + D2):** Close `sphinxdocrs` mid-tier modules and `docutilsrs` writers/notebooks/PDF.
5. **Tails, binaries, feature matrix, & Python layer (S4 + D3):** Close remaining 1–14 miss files, all CLI binaries, optional Cargo features, and Python `--cov-branch` gaps; document irreducible C5 exceptions; and ratchet `--fail-under-branches` to `100`:

```sh
# Authoritative sphinxdocrs gate
PYTHONPATH="$PWD/src/sphinx:$PWD/src/docutils" cargo +nightly llvm-cov \
  -p sphinxdocrs --lib --bins --tests --branch --summary-only -- --quiet --test-threads=4

# Authoritative docutilsrs gate
PYTHONPATH="$PWD/src/docutils" cargo +nightly llvm-cov \
  -p docutilsrs --lib --bins --tests --features notebooks,tectonic_cli \
  --branch --summary-only -- --quiet --test-threads=4
```
