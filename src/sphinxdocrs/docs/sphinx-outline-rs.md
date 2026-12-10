# sphinx-outline-rs

## Synopsis

**sphinx-outline-rs** [*options*] [*path*]

**sphinx-outline-rs** `diff` [*path*] [*options*]

**sphinx-outline-rs** `search` &lt;*query*&gt; [*path*] [*options*]

**sphinx-outline-rs** `searchindex` | `sg` | `rg` | `grep` | `docindex` [*args* ...]

## Description

{program}`sphinx-outline-rs` extracts and formats structural graph outlines of
Sphinx doctree filenames (from {file}`environment.json` or {file}`*.doctree`),
autodoc/apidoc source hierarchies (Python, Rust, and Lean 4), and LSP
`textDocument/documentSymbol` trees.

It also diffs outlines since the last build, searches built Sphinx searchtools
indexes ({file}`searchindex.js` / {file}`searchindex.json`) and optional
{file}`_static/docindex.json` artifacts, and forwards `sg`, `rg`, `grep`,
`searchindex`, and `docindex` subcommands to {manpage}`sphinxgrep(1)`.

See {doc}`cli` for the full CLI index.

## Options

```{program} sphinx-outline-rs
```

````{option} --kind <kind>
Select which outline graph(s) to emit: `all`, `doctrees`, `autodoc` (alias
`apidoc`), or `lsp`. Defaults to `all`.
````

````{option} -f <fmt>, --format <fmt>
Output format: `tree`, `grep` (`rg`), `json`, `yaml` (`yml`), `markdown`, or
`rst`. Inferred from {option}`--output` extension when omitted.
````

````{option} --srcdir <dir>
Override the Sphinx source directory containing {file}`conf.py`.
````

````{option} --doctreedir <dir>
Override the doctrees directory containing {file}`environment.json` and
{file}`*.doctree`.
````

````{option} --source-root <dir>
Override the source root used for autodoc/apidoc and LSP symbol extraction.
````

````{option} --language <lang>
Restrict source discovery to `auto`, `python`, `rust`, or `lean`.
````

````{option} --max-depth <n>
Maximum tree traversal depth (`0` emits root nodes only).
````

````{option} --filter <substr>
Case-insensitive substring filter over docnames, file paths, kinds, or symbols.
````

````{option} --include-hidden
Include `:hidden:` toctree entries in doctree outlines.
````

````{option} --include-private
Include private declarations and modules in autodoc/LSP outlines.
````

````{option} -o <path>, --output <path>
Write the rendered outline or search report to disk at {file}`<path>`.
````

````{option} -q, --quiet
Suppress stdout when {option}`--output` is provided.
````

````{option} --diff
Compare the current outline against the last build baseline.
````

````{option} --stat
Include a diffstat summary alongside {option}`--diff` or `diff`.
````

````{option} --baseline <path>
Explicit outline JSON baseline file (defaults to
{file}`<doctreedir>/.sphinxdocrs-outline.json` or
{file}`<doctreedir>/environment.json`).
````

````{option} --save-baseline
Persist the current JSON outline to the baseline path for future diffs.
````

````{option} --search <query>
Search the Sphinx searchtools index ({file}`searchindex.js` or
{file}`searchindex.json`) if present.
````

````{option} --index <path>
Explicit path to {file}`searchindex.js` or {file}`searchindex.json`.
````

````{option} --search-language <lang>
Stemmer language for searchtools queries (defaults to {confval}`language` or
`"en"`).
````

````{option} --limit <n>
Maximum hits returned by {option}`--search` or `search`.
````

````{option} --docindex
Also query a built DocIndex artifact ({file}`_static/docindex.json`) when
compiled with the `docindex-search` feature.

```{versionadded} 0.1.0
```
````

````{option} --docindex-path <path>
Explicit path to {file}`docindex.json` (implies {option}`--docindex`).
````

````{option} --docindex-type <type>
Filter DocIndex hits by document type (`sphinx_html`, `bibliography_entry`, etc.).
````

````{option} --lsp-server <exe>
Launch an external language server executable for live LSP symbol trees.
````

````{option} --lsp-arg <arg>
Pass a literal argument token to {option}`--lsp-server` (repeatable).
````

````{option} --lsp-sandbox <mode>
Sandbox mode for {option}`--lsp-server`: `protected-lsp` (default when the
`source-sandbox` feature is enabled on Linux/macOS), `trusted-local`, or `off`.

```{versionchanged} 0.1.0
Enabled `protected-lsp` by default when `sandbox` / `source-sandbox` is active.
```
````

````{option} --no-sandbox
Disable sandboxing for {option}`--lsp-server`.
````

````{option} --lsp-sandbox-engine <engine>
Select sandbox engine for `protected-lsp`: `mxc` (default) or `ai-sandbox`.
````

````{option} --lsp-sandbox-containment <backend>
Select containment backend for `protected-lsp`: `process` (default),
`bubblewrap`, or `seatbelt`.
````

````{option} --lsp-timeout <ms>
Timeout in milliseconds for {option}`--lsp-server` requests (default `30000`).
````

````{option} --lsp-read-only-root <path>
Grant an additional read-only root inside the LSP sandbox (repeatable).
````

````{option} --lsp-sandbox-env <KEY=VALUE>
Allowlist an environment variable for `protected-lsp` (repeatable).
````

```{rubric} Subcommands
```

````{describe} diff [PATH] [OPTIONS]
Shorthand for `--diff` comparing the current workspace outline against the
last build.
````

````{describe} search <QUERY> [PATH] [OPTIONS]
Search {file}`searchindex.js` / {file}`searchindex.json` (and optional
{file}`docindex.json`) using {option}`--format` output styling.
````

````{describe} sg, rg, grep, searchindex, docindex
Forward arguments directly to {manpage}`sphinxgrep(1)`.
````

```{rubric} Configuration Values
```

````{confval} source_lsp_servers
Mapping from source language to language server command argv in {file}`conf.py`.
````

````{confval} source_lsp_sandbox
Default sandbox policy (`off`, `trusted-local`, `protected-lsp`) in
{file}`conf.py`.
````

## See Also

{manpage}`sphinxgrep(1)`, {manpage}`sg(1rs)`, {manpage}`sphinx-build-rs(1)`, {doc}`cli`
