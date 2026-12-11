# sphinxgrep

## Synopsis

**sphinxgrep** `grep` [*options*] [`--`] [*tool_args* ...]

**sphinxgrep** `ripgrep` | `rg` [*options*] [`--`] [*tool_args* ...]

**sphinxgrep** `searchindex` [*options*] &lt;*query* ...&gt;

**sphinxgrep** `docindex` [*options*] &lt;*query* ...&gt;

## Description

{program}`sphinxgrep` (and its short alias {manpage}`sg(7)`) wraps system
`grep` and `ripgrep` (`rg`) with exclusions loaded from {file}`conf.py`,
executes them inside an optional OS sandbox (enabled by default), queries
built Sphinx searchtools indexes ({file}`searchindex.js` /
{file}`searchindex.json`), and optionally queries DocIndex artifacts
({file}`_static/docindex.json`).

It can also save a live `.. sphinxgrep::` directive block pre-populated with a
grid table header, preview rows, and a `...` continuation row that expands
during {manpage}`sphinx-build-rs(1)` builds.

See {doc}`cli` for the full CLI index.

## Options

```{program} sphinxgrep
```

````{option} -c <path>, --conf <path>
Path to Sphinx {file}`conf.py` (or directory containing it). Reads
{confval}`exclude_patterns`, {confval}`html_static_path`,
{confval}`html_downloads_path`, {confval}`language`, and
{confval}`docindex_artifact_path`.
````

````{option} --srcdir <dir>
Override the Sphinx documentation source root.
````

````{option} --doctreedir <dir>
Doctrees directory used to auto-discover {file}`searchindex.js` and
{file}`_static/docindex.json`.
````

````{option} --sandbox <mode>
Control subprocess sandboxing for `grep` and `rg`: `auto` (default, uses MXC
when the `grep-sandbox` feature is enabled on Linux/macOS and
`SPHINXDOCRS_SANDBOXING` is not `off`), `mxc`, `ai-sandbox` (alias
`ai_sandbox`), or `off`. Setting `SPHINXDOCRS_SANDBOXING=off` disables
sandboxing globally.

```{versionadded} 0.1.0
```
````

````{option} --no-sandbox
Disable sandboxing and run `grep` or `rg` directly.
````

````{option} --sandbox-containment <backend>
Containment backend when sandboxed: `process` (default), `bubblewrap`, or
`seatbelt`.
````

````{option} --sandbox-timeout <ms>
Timeout in milliseconds for sandboxed execution (default `30000`).
````

````{option} --sandbox-read-only-root <path>
Grant an additional read-only root inside the sandbox (repeatable).
````

````{option} --sandbox-env <KEY=VALUE>
Allowlist an environment variable into the sandbox (repeatable).
````

````{option} --search-index
Also search the built Sphinx searchtools index ({file}`searchindex.js` or
{file}`searchindex.json`) if present.
````

````{option} --index <path>
Explicit path to {file}`searchindex.js` or {file}`searchindex.json` (implies
{option}`--search-index` on `grep`/`ripgrep`; also accepts a build directory on
`searchindex` and aliases {option}`--docindex-path` on `docindex`).
````

````{option} --language <lang>
Stemmer language for searchindex queries (defaults to {confval}`language` or
`"en"`).
````

````{option} --limit <n>
Maximum hits returned by index queries (default `20` on `docindex`).
````

````{option} --docindex
Also search {file}`_static/docindex.json` via `docindexrs` (requires the
`docindex-search` feature).
````

````{option} --docindex-path <path>
Explicit path to {file}`docindex.json` (implies {option}`--docindex`; alias
`--index` on the `docindex` subcommand).
````

````{option} --docindex-type <type>
Filter DocIndex hits by document type (`sphinx_html`, `bibliography_entry`, etc.;
alias `--type` on the `docindex` subcommand).
````

````{option} --json
Emit structured JSON matches on `searchindex` and `docindex` subcommands.
````

### Directory Filtering Options

````{option} --include-static
Include {file}`_static` and {confval}`html_static_path` directories
(excluded by default).
````

````{option} --exclude-static
Exclude {file}`_static` and {confval}`html_static_path` directories.
````

````{option} --include-build
Include {file}`_build` output directories (excluded by default).
````

````{option} --exclude-build
Exclude {file}`_build` output directories.
````

````{option} --include-drafts
Include {file}`drafts` and {file}`_drafts` directories, overriding `conf.py`
draft exclusions.
````

````{option} --exclude-drafts
Exclude {file}`drafts` and {file}`_drafts` directories (default).
````

````{option} --include-downloads
Include {file}`_downloads` and {confval}`html_downloads_path` directories
(excluded by default).
````

````{option} --exclude-downloads
Exclude {file}`_downloads` and {confval}`html_downloads_path` directories.
````

````{option} --save <rst_file>
Append a `.. sphinxgrep::` directive with an RST grid table header,
{option}`--header-rows` preview rows, and a `...` continuation row to
{file}`<rst_file>`.
````

````{option} --overwrite
Overwrite the {option}`--save` file instead of appending.
````

````{option} --header-rows <n>
Number of preview rows written before the `...` continuation row when
{option}`--save` is given (default `1`).
````

```{rubric} Subcommands
```

````{describe} grep [OPTIONS] [--] [TOOL_ARGS...]
Invoke system `grep` with Sphinx exclusion flags and optional sandbox/index
integration.
````

````{describe} ripgrep, rg [OPTIONS] [--] [TOOL_ARGS...]
Invoke `rg` with Sphinx exclusion globs and optional sandbox/index integration.
````

````{describe} searchindex, searchtools, index [OPTIONS] <QUERY...>
Query built {file}`searchindex.js` or {file}`searchindex.json` files directly.
````

````{describe} docindex, docindexrs [OPTIONS] <QUERY...>
Query {file}`_static/docindex.json` via `docindexrs` (requires `--features
docindex-search`).
````

```{rubric} Configuration Values
```

````{confval} exclude_patterns
Glob patterns in {file}`conf.py` translated into `grep` / `rg` exclusions.
````

````{confval} html_static_path
Static asset directories excluded by default unless {option}`--include-static`
is set.
````

````{confval} html_downloads_path
Download directories excluded by default unless {option}`--include-downloads`
is set.
````

````{confval} docindex_artifact_path
Relative path to the DocIndex JSON artifact (defaults to
{file}`_static/docindex.json`).
````

## See Also

{manpage}`sg(7)`, {manpage}`sphinx-outline-rs(1)`, {manpage}`sphinx-build-rs(1)`, {doc}`cli`
