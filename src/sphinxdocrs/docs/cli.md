# Sphinxdocrs Command-Line Tools

`sphinxdocrs` provides native Rust CLI entry points alongside optional Python
Sphinx fallbacks.

## `sphinx-build-rs`

Build Sphinx documentation projects natively in Rust (with Python fallback for
non-native builders or `--use-python-impl`).

```text
sphinx-build-rs [OPTIONS] SOURCEDIR OUTPUTDIR [FILENAMES...]
sphinx-build-rs -M TARGET SOURCEDIR OUTPUTDIR [OPTIONS...]
sphinx-build-rs diff [SOURCE_DIR] [OPTIONS]
```

Key options:

- `-b, --builder <BUILDER>`: builder name (`html`, `singlehtml`, `dirhtml`,
  `text`, `gettext`, `changes`, `latex`, `man`, `texinfo`, `xml`, `pseudoxml`,
  `json`, `epub`, `linkcheck`, etc.)
- `-j, --jobs <N|auto>`: worker count
- `-a, --write-all` / `-E, --fresh-env`: rebuild all files or discard cached environment
- `-d, --doctree-dir <DIR>`, `-c, --conf-dir <DIR>`, `-C, --isolated`
- `-D <setting=value>`, `-A <name=value>`, `-t, --tag <TAG>`, `-n, --nitpicky`
- `-v`, `-q`, `-Q, --silent`, `-w, --warning-file <FILE>`, `-W, --fail-on-warning`
- `--stat`, `--diff`, `--diff-output <FILE>`: capture before/after output diffs
  and write `.sphinxdocrs-last.diff`
- `--scan-requirements`: inspect `conf.py` for required packages and exit
- `--error-db <SQLITE_FILE>`: record build diagnostics (requires `sqlite-error-db` feature)
- `--use-python-impl`: delegate to Python `sphinx.cmd.build`

`diff` subcommand options:

- `--source-dir <PATH>`, `--build-dir <PATH>` (default `_build`), `-b <BUILDER>`, `-d <DOCTREE_DIR>`
- `--count`: print outdated source count
- `--stat`: print Git-style `diffstat`
- `--diff` / `--unified-diff`: print unified diffs against saved `_sources` copies
- `--hashes all|changed`: print SHA-256 digests
- `--read-diff <PATCH>`: inspect a saved `.diff` patch file
- `--output <FILE>`: write report to disk while printing to stdout

## `sphinx-outline-rs`

Dump graph outlines for Sphinx doctree filenames, autodoc/apidoc source
hierarchies, and LSP `DocumentSymbol` trees, diff against prior builds, or
pass through to `sphinxgrep`.

```text
sphinx-outline-rs [PATH] [OPTIONS]
sphinx-outline-rs diff [PATH] [OPTIONS]
sphinx-outline-rs {sg|rg|grep} [PASSTHROUGH_ARGS...]
```

Key options:

- `--kind <all|doctrees|autodoc|apidoc|lsp>` (default `all`)
- `-f, --format <tree|grep|rg|json|yaml|yml|markdown|rst>` (default `tree`;
  auto-inferred from `--output` extension when omitted)
- `--srcdir <DIR>`, `--doctreedir <DIR>`, `--source-root <DIR>`
- `--language <auto|python|rust|lean>`
- `--max-depth <N>`, `--filter <SUBSTR>`, `--include-hidden`, `--include-private`
- `-o, --output <PATH>`, `-q, --quiet`
- `--diff`, `--stat`: compare the current outline against `<doctreedir>/.sphinxdocrs-outline.json`
  (when saved via `--save-baseline` or `--baseline`) or reconstructed from
  `<doctreedir>/environment.json`
- `--baseline <PATH>`, `--save-baseline`
- `--lsp-server <BIN>`, `--lsp-arg <ARG>`, `--lsp-sandbox <off|trusted-local|protected-lsp>`,
  `--lsp-timeout <MS>`, `--lsp-read-only-root <PATH>`, `--lsp-sandbox-env <K=V>`

Sphinx directives: `.. outline::`, `.. sphinx-outline::`, and `.. graph-outline::`
with `:kind:`, `:format:`, `:source:`, `:doctrees:`, `:language:`, `:depth:`,
`:filter:`, `:include-hidden:`, `:include-private:`, and `:output:`.

## `sphinxgrep` and `sg`

Search Sphinx documentation with `conf.py` exclusions (`exclude_patterns`,
`html_static_path`), passing arguments through to `grep` or `ripgrep` (`rg`).
Errors if the underlying search tool is not installed.

```text
sphinxgrep {grep|ripgrep|rg} [OPTIONS] [--] [TOOL_ARGS...]
sg {grep|ripgrep|rg} [OPTIONS] [--] [TOOL_ARGS...]
```

Key options:

- `-c, --conf <PATH>`: path to `conf.py` (auto-detected if omitted)
- `--srcdir <DIR>`: Sphinx documentation source root
- `--include-static` / `--exclude-static` (default: exclude `_static` and `html_static_path`)
- `--include-build` / `--exclude-build` (default: exclude `_build`)
- `--include-drafts` / `--exclude-drafts` (default: exclude `drafts`/`_drafts`,
  overriding `conf.py` `exclude_patterns` when `--include-drafts` is set)
- `--save <RST_FILE>`, `--overwrite`, `--header-rows <N>`: save a `.. sphinxgrep::`
  directive with an RST grid table header, `N` preview rows, and a `...`
  continuation row replaced during Sphinx builds

Sphinx directives: `.. sphinxgrep:: <pattern>` and `.. sg:: <pattern>` with
`:tool:`, `:format: table|text` (or `:table:`), `:conf:`, `:path:`,
`:include-static:`, `:include-build:`, `:include-drafts:`, `:args:`, and `:limit:`.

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
