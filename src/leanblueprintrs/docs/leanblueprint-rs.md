# leanblueprint-rs

## Synopsis

**leanblueprint-rs** &lt;*command*&gt; [*options*]

## Description

{program}`leanblueprint-rs` builds, validates, and serves Lean 4 / LeanArchitect
mathematical blueprints in Rust. It extracts `:blueprintJson` artifacts via
{file}`lake`, validates dependency graphs for cycles and `leanok`/`sorry`
inconsistencies, renders incremental web pages, and compiles printable PDF
editions.

See {doc}`cli` for feature flags and workspace integration.

## Subcommands & Options

```{program} leanblueprint-rs
```

````{describe} extract [--project <dir>]
Run `lake build :blueprintJson` in a Lake workspace (defaults to `.`).
````

````{describe} validate [--json-dir <dir>]
Validate LeanArchitect `:blueprintJson` files in
{file}`.lake/build/blueprint/module` for dependency cycles, dangling links,
empty labels, and `leanok` + `has_sorry` contradictions.
````

````{describe} web [OPTIONS]
Build incremental blueprint HTML, {file}`dep_graph_document.html`,
{file}`lean_decls`, and optional `doc-gen4` SQLite API pages.
````

````{describe} checkdecls [OPTIONS]
Export {file}`lean_decls` and optionally execute `lake exe checkdecls`.
````

````{describe} pdf [OPTIONS]
Compile {file}`blueprint/src/print.tex` to PDF via `latexmk`, `ratex`,
`tectonic`, or `tectonic-cli`.
````

````{describe} all [OPTIONS]
Run `validate` and `web` (plus `extract` when {option}`--extract` is set).
````

````{describe} serve [OPTIONS]
Serve a generated blueprint directory over HTTP.
````

```{rubric} Options
```

````{option} --project <dir>
Lake project root directory (`extract`, `checkdecls`, `all`; default `.`).
````

````{option} --json-dir <dir>
Directory containing LeanArchitect `:blueprintJson` files (default
{file}`.lake/build/blueprint/module`).
````

````{option} --content-tex <file>
Optional blueprint LaTeX source file (`web`, `all`).
````

````{option} --docgen-sqlite <file>
Optional `doc-gen4` SQLite database ingested when `doc-gen4-sqlite` is enabled.
````

````{option} --outdir <dir>
Output directory (default {file}`blueprint/web` or {file}`blueprint/print`).
````

````{option} --cache-manifest <file>
Incremental cache manifest path (default
{file}`.lake/build/leanblueprintrs-cache.json`).
````

````{option} --force
Force rebuilding all pages regardless of cache freshness (`web`).
````

````{option} --extract
Run `extract` before `validate` and `web` (`all`).
````

### Declaration Check Options

````{option} --out <file>
Output file path for exported {file}`lean_decls` (`checkdecls`).
````

````{option} --run-lake
Invoke `lake exe checkdecls` after exporting {file}`lean_decls` (`checkdecls`).
````

### PDF Build Options

````{option} --print-tex <file>
Input blueprint LaTeX path for `pdf` (default {file}`blueprint/src/print.tex`).
````

````{option} --pdf-backend <backend>
PDF compilation backend for `pdf`: `latexmk` (default), `ratex`, `tectonic`, or
`tectonic-cli`.
````

### HTTP Server Options

````{option} --dir <dir>
Directory served over HTTP by `serve` (default {file}`blueprint/web`).
````

````{option} --host <addr>
Bind address for the `serve` HTTP listener (default `127.0.0.1`).
````

````{option} --port <port>
TCP port for the `serve` HTTP listener (default `8000`).
````

````{option} --max-requests <n>
Optional bounded request count before `serve` exits.
````

## See Also

{manpage}`sphinx-build-rs(1)`, {doc}`cli`
