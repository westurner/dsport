# Sphinxdocrs CLI Reference

Build HTML or manpages with the `sphinxdocrs` Makefile builder:

```console
make -C src/sphinxdocrs/docs html
make -C src/sphinxdocrs/docs man
```

## Overview

| Command | Purpose |
| --- | --- |
| `sphinx-build-rs` | Build Sphinx projects natively or via `-M` make mode |
| `sphinx-outline-rs` | Dump or diff doctree, autodoc/apidoc, and LSP symbol graphs |
| `sphinxgrep` / `sg` | Search docs via `grep` or `ripgrep` with `conf.py` exclusions |
| `sphinx-quickstart-rs` | Scaffold a new Sphinx project (`conf.py`, `Makefile`, `index`) |
| `sphinx-apidoc-rs` | Generate API stub pages for Python, Rust, or Lean 4 |
| `sphinx-autodoc-rs` | Render Rust or Lean 4 source documentation as RST |
| `sphinx-autogen-rs` | Expand `.. autosummary::` tables into stub `.rst` pages |
| `sphinx-errors-rs` | Import and review Sphinx diagnostics in SQLite |
| `sphinx-source-status` | Inspect source-docs manifest, embedded LSP, and parity reports |

## `sphinx-build-rs`

```text
sphinx-build-rs [OPTIONS] SOURCEDIR OUTPUTDIR [FILENAMES...]
sphinx-build-rs -M TARGET SOURCEDIR OUTPUTDIR [OPTIONS...]
sphinx-build-rs diff [SOURCE_DIR] [OPTIONS]
```

| Option / Subcommand | Description |
| --- | --- |
| `-b, --builder <BUILDER>` | Select builder (`html`, `singlehtml`, `dirhtml`, `text`, `gettext`, `changes`, `latex`, `man`, `texinfo`, `xml`, `pseudoxml`, `json`, `epub`, `linkcheck`) |
| `-M <TARGET>` | Run Sphinx make-mode target (`html`, `latex`, `clean`, `help`, etc.) |
| `-j, --jobs <N\|auto>` | Number of parallel worker threads |
| `-a, --write-all`, `-E, --fresh-env` | Rebuild every document or discard cached environment |
| `-d, --doctree-dir <DIR>`, `-c, --conf-dir <DIR>`, `-C, --isolated` | Override doctrees directory, `conf.py` directory, or disable config |
| `-D <k=v>`, `-A <k=v>`, `-t, --tag <TAG>`, `-n, --nitpicky` | Config/HTML overrides, build tags, and nitpicky warnings |
| `-v`, `-q`, `-Q, --silent`, `-w, --warning-file <FILE>`, `-W`, `-k, --keep-going`, `-T`, `-P`, `--color`, `--no-color` | Verbosity, quiet modes, warning log file, warnings-as-errors, keep-going, tracebacks, pdb, and color output |
| `--stat`, `--diff`, `--diff-output <FILE>` | Capture before/after build diffstat and unified diff (`.sphinxdocrs-last.diff`) |
| `--scan-requirements` | Inspect `conf.py` for required packages and exit |
| `--error-db <SQLITE_FILE>` | Persist diagnostics into SQLite (`sqlite-error-db` feature) |
| `--use-python-impl` | Delegate to Python `sphinx.cmd.build` |
| `diff [SOURCE_DIR]` | Compare sources against `environment.json` (`--count`, `--stat`, `--diff`, `--hashes all\|changed`, `--read-diff`, `--output`) |

## `sphinx-outline-rs`

```text
sphinx-outline-rs [PATH] [OPTIONS]
sphinx-outline-rs diff [PATH] [OPTIONS]
sphinx-outline-rs search <QUERY> [PATH] [OPTIONS]
sphinx-outline-rs {sg|rg|grep|searchindex} [ARGS...]
sphinx-outline-rs docindex [ARGS...]   # requires `--features docindex-search`
```

| Option / Subcommand | Description |
| --- | --- |
| `--kind <all\|doctrees\|autodoc\|apidoc\|lsp>` | Select outline graph(s) to emit (default `all`) |
| `-f, --format <tree\|grep\|rg\|json\|yaml\|yml\|markdown\|rst>` | Output format (inferred from `-o` extension if omitted) |
| `--srcdir <DIR>`, `--doctreedir <DIR>`, `--source-root <DIR>` | Override documentation, doctree, or source roots |
| `--language <auto\|python\|rust\|lean>` | Restrict source language discovery |
| `--max-depth <N>`, `--filter <SUBSTR>` | Depth limit and case-insensitive substring filter |
| `--include-hidden`, `--include-private` | Include `:hidden:` toctrees and private symbols |
| `-o, --output <PATH>`, `-q, --quiet` | Write report to disk and optionally suppress stdout |
| `--diff`, `--stat`, `--baseline <PATH>`, `--save-baseline` | Diff current outline against `.sphinxdocrs-outline.json` or `<doctreedir>/environment.json` |
| `search <QUERY>` / `--search <QUERY>` | Search Sphinx `searchindex.js`/`searchindex.json` if present (supports `--index`, `--search-language`, `--limit`) |
| `--docindex`, `--docindex-path <PATH>`, `--docindex-type <TYPE>` | Also search `_static/docindex.json` via `docindexrs` (feature-gated behind `docindex-search` / `docindexrs`) |
| `--lsp-server`, `--lsp-arg`, `--lsp-sandbox`, `--no-sandbox`, `--lsp-sandbox-engine`, `--lsp-sandbox-containment`, `--lsp-timeout`, `--lsp-read-only-root`, `--lsp-sandbox-env` | Query a live external LSP server for `textDocument/documentSymbol` trees (defaults to `protected-lsp` via MXC when the default `sandbox` feature is enabled) |
| `sg`, `rg`, `grep`, `searchindex`, `docindex` | Pass arguments directly to `sphinxgrep` (`docindex` requires `docindex-search`) |

Sphinx directives: `.. outline::`, `.. sphinx-outline::`, and `.. graph-outline::`
with `:kind:`, `:format:`, `:source:`, `:doctrees:`, `:language:`, `:depth:`,
`:filter:`, `:include-hidden:`, `:include-private:`, and `:output:`.

## `sphinxgrep` and `sg`

```text
sphinxgrep {grep|ripgrep|rg} [OPTIONS] [--] [TOOL_ARGS...]
sphinxgrep searchindex [OPTIONS] <QUERY...>
sphinxgrep docindex [OPTIONS] <QUERY...>   # requires `--features docindex-search`
sg {grep|ripgrep|rg|searchindex|docindex} [OPTIONS] [--] [TOOL_ARGS...]
```

| Option | Default | Description |
| --- | --- | --- |
| `-c, --conf <PATH>` | auto-detect | Path to Sphinx `conf.py` (reads `exclude_patterns`, `html_static_path`, `html_downloads_path` / `downloads_path` / `download_dir`, `language`, `docindex_artifact_path`) |
| `--srcdir <DIR>`, `--doctreedir <DIR>` | `.` / `conf.py` dir | Sphinx documentation source and doctree roots |
| `--sandbox <auto\|mxc\|ai-sandbox\|off>`, `--no-sandbox` | `auto` (on) | Run `grep`/`rg` inside an isolated sandbox (network denied, read-only paths, allowlisted env; disable with `--no-sandbox`, `SPHINXDOCRS_SANDBOXING=off`, or `--no-default-features`) |
| `--sandbox-containment <process\|bubblewrap\|seatbelt>`, `--sandbox-read-only-root <PATH>`, `--sandbox-env <KEY=VALUE>`, `--sandbox-timeout <MS>` | `process` / `30000` | Configure sandbox containment, extra read-only paths, allowlisted environment entries, and timeout |
| `--search-index`, `--index <PATH>`, `--language <LANG>`, `--limit <N>` | off / auto-detect | Search `searchindex.js` / `searchindex.json` if present (or via `searchindex` subcommand) |
| `--docindex`, `--docindex-path <PATH>`, `--docindex-type <TYPE>` | off / auto-detect | Search `_static/docindex.json` via `docindexrs` (requires `--features docindex-search` / `docindexrs`) |
| `--json` | off | Emit JSON matches on `searchindex` / `docindex` subcommands |
| `--include-static` / `--exclude-static` | exclude | Control `_static` and `html_static_path` inclusion |
| `--include-build` / `--exclude-build` | exclude | Control `_build` inclusion |
| `--include-drafts` / `--exclude-drafts` | exclude | Control `drafts`/`_drafts` inclusion (overrides `conf.py` drafts exclusions) |
| `--include-downloads` / `--exclude-downloads` | exclude | Control `_downloads` and `conf.py` downloads path inclusion |
| `--save <RST_FILE>`, `--overwrite`, `--header-rows <N>` | off / `1` | Write a `.. sphinxgrep::` directive with an RST grid table header, `N` rows, and a `...` continuation row |

Sphinx directives: `.. sphinxgrep:: <pattern>` and `.. sg:: <pattern>` with
`:tool:` (`grep`, `ripgrep`, `searchindex`, or feature-gated `docindex`),
`:format: table|text` (or `:table:`), `:conf:`, `:path:`, `:search-index:`,
`:index:`, `:doctrees:`, `:language:`, `:docindex:`, `:docindex-path:`,
`:docindex-type:`, `:sandbox:`, `:no-sandbox:`, `:include-static:`,
`:include-build:`, `:include-drafts:`, `:include-downloads:`, `:args:`, and
`:limit:`.

## `sphinx-quickstart-rs`

Initialize a new Sphinx documentation directory (`conf.py`, `index.rst`/`index.md`,
`Makefile`, `make.bat`), mirroring `sphinx-quickstart`.

```text
sphinx-quickstart-rs [OPTIONS] [PROJECT_DIR]
```

Options: `-q, --quiet`, `--sep` / `--no-sep`, `--dot <CHAR>`, `-p, --project`,
`-a, --author`, `-v <VERSION>`, `-r, --release`, `-l, --language`, `--suffix`,
`--master`, `--epub`, `--makefile` / `--no-makefile`, `--batchfile` / `--no-batchfile`,
`--extensions`, `--use-python-impl`.

## `sphinx-apidoc-rs`

Generate API `.rst` stubs for Python packages, Rust crates (`--source-mode rust`),
or Lean 4 / Lake projects (`--source-mode lean`).

```text
sphinx-apidoc-rs [OPTIONS] -o DEST_DIR MODULE_PATH [EXCLUDE_PATTERN...]
```

Key options: `-o, --output-dir`, `-q`, `-d, --maxdepth`, `-f, --force`,
`-l, --follow-links`, `-n, --dry-run`, `-e, --separate`, `-P, --private`,
`--tocfile`, `-T, --no-toc`, `-E, --no-headings`, `-M, --module-first`,
`--implicit-namespaces`, `--automodule-options`, `-s, --suffix`, `--remove-old`,
`--source-mode`, `--source-backend`, `--conf-file`, `--use-python-impl`.

## `sphinx-autodoc-rs`

Render Rust (`rustdoc` JSON or source) or Lean 4 source documentation directly as RST.

```text
sphinx-autodoc-rs [OPTIONS] SOURCE_ROOT
```

Key options: `--source-kind <auto|lean|rust>`, `--rustdoc-json <PATH>`,
`--include-private`, `--include-hidden`, `--exclude-deprecated`, `-o, --output <PATH>`,
`--source-backend <auto|static|lsp|hybrid>`, `--source-lsp-server`, `--source-lsp-arg`,
`--source-lsp-timeout`, `--source-lsp-no-fallback`, `--source-lsp-sandbox`,
`--source-lsp-read-only-root`, `--source-lsp-sandbox-env`.

## `sphinx-autogen-rs`

Expand `.. autosummary::` tables in RST sources into stub pages (`-o, --output-dir`,
`-s, --suffix`, `-t, --templates`, `-i, --imported-members`, `-a, --respect-module-all`,
`--remove-old`, `--use-python-impl`).

## `sphinx-errors-rs`

Import Sphinx text/JSON build logs into SQLite and review diagnostics interactively.

```text
sphinx-errors-rs [OPTIONS] [SOURCE]
```

Options: `-i, --interactive`, `--format <auto|text|json|sqlite>`, `-d, --db <PATH>`,
`--build-id <ID>`, `--all`, `--command <CMD>`.

## `sphinx-source-status`

Inspect source-documentation parity manifests, run contract/mapping checks,
launch an embedded stdio LSP server (`--lsp-stdio <python|rust|lean>`), or
generate API/test comparison reports (`--compare-tests`, `--report-out`, `--json-out`).

Key options: `--manifest <PATH>`, `--run-contract-tests`, `--run-parity`,
`--audit-mappings`, `--live`, `--live-language <LANG>`, `--live-server <EXE>`,
`--live-arg <ARG>`, `--source <PATH>`, `--trusted-local`, `--live-fake`,
`--lsp-stdio <python|rust|lean>`, `--compare-tests`, `--report-out <PATH>`,
`--json-out <PATH>`.
