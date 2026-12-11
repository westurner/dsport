# nbconvertrs Jupytext Port Plan

## Goal

`nbconvertrs` is the Rust implementation of the optional Markdown and notebook
transforms currently invoked by sustainablefactory's `transform-md` workflow.
It is both a standalone Clap CLI and an in-process library that DocIndex can
invoke before indexing. Notebook structures and serialization are provided by
the `runtimed` `nbformat` crate rather than by a second notebook model.

## Current foundation

- Markdown fenced code cells are converted to nbformat v4 code cells.
- `{raw-cell}` and `raw` fences are converted to raw cells.
- Ordinary Markdown becomes Markdown cells.
- `--transform-cell-split m1` splits Markdown at level-one headings.
- `myst`, `md`, and `markdown` output formats render paired Markdown; `ipynb`
  renders a deterministic nbformat JSON document.
- `docindex index`, `index-chats`, and `index-html` can run this transform
  in-process with `--transform-markdown`, avoiding a child process.
- Existing `.ipynb` files are directly ingestible by DocIndex, including
  runtimed's legacy and v3 upgrade paths.

## Jupytext compatibility phases

### Phase 1 (Tier Ka1): paired Markdown and MyST

Port the behaviors needed by the current sustainablefactory corpus:

- Markdown fenced code cells, including language identifiers and MyST
  `{code-cell}` metadata.
- HTML cell markers: `<!-- #region -->`, `<!-- #markdown -->`,
  `<!-- #raw -->`, and matching end markers.
- Raw cells and preservation of cell boundaries.
- Stable generated cell IDs and deterministic JSON serialization.
- Round-trip tests against representative `.md`, `.myst.md`, and `.ipynb`
  fixtures from `src/jupytext/tests`.

### Phase 2 (Tier Ka2): script formats

Add parsers and writers for Jupytext's light and percent formats:

- Python/R/Julia/MATLAB `# %%` cells.
- Light script `# +` and `# -` markers.
- Language-specific comment prefixes and notebook metadata.
- `py`, `R`, `jl`, and `m` format selection in the CLI.

### Phase 3 (Tier Ka3): metadata and outputs

- Preserve notebook-level kernelspec and language metadata.
- Preserve cell tags, names, attachments, execution counts, and outputs.
- Implement Jupytext-compatible `formats`, `text_representation`, and
  `jupytext` metadata where it is present.
- Add fixture parity tests that compare normalized notebook structures rather
  than incidental JSON key order.

### Phase 4 (Tier Ka4): workflow parity

- Port incremental manifest fingerprints and atomic output replacement from
  `tools/workflow_transform.py`.
- Add `--dry-run`, `--out-format`, and transform configuration loading from
  `_toc.yml`.
- Preserve the `transform-md` compatibility binary while documenting
  `nbconvertrs` as the canonical command.
- Add a Python-to-Rust parity matrix for files that remain delegated to the
  upstream Jupytext implementation.


### Phase 5 (Tier Ka5): docutilsrs and sphinxdocrs integration

- `nbconvertrs` is an implementation of `jupytext` and `jupyter nbconvert` built on `runtimed` in Rust.

- Add feature flags to make `nbconvertrs` support in `docutilsrs` and `sphinxdocrs` optional.
- Add support to `docutilsrs` and `sphinxdocrs` for `.ipynb` and all of the formats supported by `nbconvertrs`:
  - Add `conf.py` params and CLI params as necessary to indicate whether to read the Markdown in notebooks as MyST Markdown or plain text (`txt`), finding and reusing the `nbconvertrs` config and CLI params where applicable.
  - Keep `src/nbconvertrs` and `src/sustainablefactory/src/transform_md` aligned (or consolidate the workspace path dependency used by `sphinxdocrs` and `docindexrs`).
- Create `src/docutilsrs/src/notebook_writer.rs`
- Create `src/docutilsrs/src/notebook_parser.rs` from e.g. `parser.rs` and `runtimed` (in path `src/runtimed/`)

#### Safe parser safety options in `nbconvertrs`

Implement the full set of common options documented in
`src/docutilsrs/docs/rst-parser-options.md` in `nbconvertrs` (matching
`docutilsrs::ParserOptions` and `myst_md_rs::DoctreeOptions`), across the
library API, CLI (`nbconvertrs` and `transform-md`), workflow manifest/`_toc.yml`
loaders, and `sphinxdocrs` integration:

1. **Shared option model (`ParserSafetyOptions` / `TransformOptions` / `ExportOptions`)**:
   - Define `ParserSafetyOptions` (embedded in or dereferenced by `TransformOptions` and `ExportOptions`, with `Default` matching `docutilsrs::ParserOptions`):
     - `file_insertion_enabled: bool` (default: `true`)
     - `raw_enabled: bool` (default: `true`)
     - `root_prefix: Option<PathBuf>` (default: `None`)
     - `source_root: Option<PathBuf>` (default: `None`)
     - `include_outside_srcroot_patterns: Vec<String>` (default: empty)
   - Provide `with_parser_options` / `parser_options` and `From<&docutilsrs::ParserOptions>` / `From<docutilsrs::ParserOptions>` conversions (gated behind an optional `docutils` feature flag so standalone `nbconvertrs` and `docindexrs` builds remain lightweight).
   - Keep `TransformOptions::default()` ergonomic for existing callers such as `docindexrs-native` and `docindexrs-cli`.

2. **Per-option enforcement semantics**:
   - `raw_enabled` (`--raw-enabled` / `--no-raw`):
     - Controls parsing and exporting raw cells (`Cell::Raw`, `{raw-cell}`, `raw` fences, `<!-- #raw -->` regions, script `[raw]` cells), raw HTML/script MIME payloads (`text/html`, `application/javascript`, `text/javascript` in `extract_resources` and HTML/rich exporters), and verbatim raw pass-through in `notebook_to_rst`, `notebook_to_asciidoc`, `notebook_to_markdown`, and `notebook_to_html`.
     - When `raw_enabled == false`, omit or reject raw cells/blocks and raw HTML/JS MIME bundles (returning `TransformError::Configuration` or emitting structured diagnostics per policy) so notebooks cannot inject `.. raw::` directives or unescaped HTML/script payloads into downstream `docutilsrs`, `myst-md-rs`, or `sphinxdocrs` outputs.
   - `file_insertion_enabled` (`--file-insertion-enabled` / `--no-file-insertion`):
     - Disables external file reading/inclusion during conversion, export, and workflow runs (such as external attachment/asset loading, custom template loading from disk, include/transclusion directives, and external workflow source/output path resolution).
     - When `sphinxdocrs` or `docutilsrs` converts `.ipynb` via `nbconvertrs` into MyST/RST (`src/sphinxdocrs/src/environment.rs`), forward `file_insertion_enabled` along with the other safety options into `myst_md_rs::DoctreeOptions` / `docutilsrs::ParserOptions` so notebook cells cannot bypass downstream include restrictions.
   - `root_prefix` (`--root-prefix <dir>`):
     - Optional prefix prepended when an included or referenced asset path starts with `/`, mirroring `docutilsrs::ParserOptions::root_prefix` and `myst_md_rs::DoctreeOptions::root_prefix`.
   - `source_root` (`--source-root <dir>`) and `include_outside_srcroot_patterns` (`--include-outside-srcroot-patterns <glob>`):
     - Confine filesystem reads and referenced relative paths (external attachments/resources, include paths, template paths, `--indir` inputs, `--sync` pairs, `_toc.yml` `manifest` / `source` paths, and manifest `record.source` / `record.outputs` paths) inside `source_root` when `Some(dir)` is set, while permitting explicit glob exceptions relative to `source_root` (or absolute) such as `../README.md`.
     - Share or match `docutilsrs::check_include_source_root` and `docutilsrs::glob_match` security invariants:
       - Segment-by-segment glob matching where `*`, `**`, `?`, and `[...]` never match `..` (so `../**/*.md` cannot climb to `../../`).
       - Canonicalize `source_root` and existing target paths before prefix or glob checks so symlinks inside `source_root` pointing outside cannot bypass `include_outside_srcroot_patterns`.
       - Lexically normalize `.`/`..` for non-existent target paths before matching.

3. **CLI and documentation parity**:
   - Add the `rst-parser-options.md` flags to `Args` in `src/nbconvertrs/src/main.rs` (shared with `transform-md`):
     - `--no-file-insertion` and `--file-insertion-enabled` (`--no-file-insertion` takes precedence, matching `docutilsrs::cli::CommonOptions::file_insertion_is_enabled`)
     - `--no-raw` and `--raw-enabled` (`--no-raw` takes precedence, matching `docutilsrs::cli::CommonOptions::raw_is_enabled`)
     - `--root-prefix <DIR>`
     - `--source-root <DIR>`
     - `--include-outside-srcroot-patterns <GLOB>` (repeatable and comma-delimited via `clap::ArgAction::Append` + `value_delimiter = ','`)
   - Update `src/nbconvertrs/docs/nbconvertrs.md` to document/include the shared parser safety options from `rst-parser-options.md`.

4. **`sphinxdocrs` `.ipynb` wiring**:
   - Update `BuildEnvironment::parse_source_with_dependencies` (`src/sphinxdocrs/src/environment.rs`) so `.ipynb` conversion passes `TransformOptions` / `ExportOptions` built from `SphinxConfig` (`file_insertion_enabled`, `raw_enabled`, `root_prefix`, `source_root` respecting `sphinx_compat`, `include_outside_srcroot_patterns`) instead of calling `notebook_to_markdown(&notebook)` with no safety options.


### Phase 6 (Tier Ka6) 
- develop this phase 6 plan further
- add support to docutilsrs and sphinxdocrs for non-core extensions which can be installed for example with pip or cargo.

- add support for rust and/or python extensions providing these to be discoverable and used if installed:
  - roles
  - directives
  - domains
  - themes (for a `--list-themes` cli option)

  - parsers
    - maybe `typst` in the future
    - maybe best for `nbconvertrs` to be an external extension?
    - why do we want to keep parsers out of core docutils?

  
we've been gating things behind feature flags, but extensions providing domains is on the roadmap:
- find the file about this from: `rg '**Deferred**' ./src -g '*.rs'`


## API shape

The library should remain independent of filesystem indexing details:

```text
markdown_to_notebook(source, options) -> nbformat::v4::Notebook
notebook_to_markdown(notebook) -> String
notebook_to_json(notebook) -> String
export_notebook_with_options(notebook, format, export_options) -> ExportResult
transform_file(source, output_base, formats, options) -> outputs
ParserSafetyOptions { file_insertion_enabled, raw_enabled, root_prefix, source_root, include_outside_srcroot_patterns }
```

DocIndex owns file discovery and document creation. It passes in-memory source
text to `nbconvertrs`, then indexes the transformed representation as
`DocumentType::SphinxNb`. This keeps the CLI and library paths behaviorally
aligned and makes tests independent of an installed Python environment.

## Test gates

1. Unit tests for each marker and format parser.
2. Round-trip tests for Markdown -> notebook -> Markdown.
3. JSON compatibility tests using runtimed nbformat fixtures.
4. Native DocIndex tests proving no subprocess is started.
5. CLI subprocess tests for single-file, directory, and incremental workflows.
6. Corpus smoke tests over `src/sustainablefactory/data` with bounded output.
7. Differential tests against Python Jupytext for supported fixtures before
   expanding the supported format matrix.
8. Parser safety tests covering `--no-raw` / `--raw-enabled`,
   `--no-file-insertion` / `--file-insertion-enabled`, `--root-prefix`,
   `--source-root`, and `--include-outside-srcroot-patterns` (including `..`
   traversal rejection, symlink canonicalization checks, comma-delimited and
   repeatable CLI flags, and `sphinxdocrs` `.ipynb` -> `myst-md-rs` /
   `docutilsrs` option forwarding).

## Non-goals

- Executing notebooks or kernels.
- Replacing runtimed's notebook protocol or execution clients.
- Claiming complete Jupytext parity before the format matrix and fixture tests
  are implemented.