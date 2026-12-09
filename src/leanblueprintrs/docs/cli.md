# `leanblueprint-rs` CLI Reference

Build these docs with the `sphinxdocrs` Makefile builder:

```console
make -C src/leanblueprintrs/docs html
```

## Usage

```text
leanblueprint-rs <COMMAND>
```

## Subcommands

| Subcommand | Default Inputs / Outputs | Description |
| --- | --- | --- |
| `extract` | `--project .` | Run `lake build :blueprintJson` in a Lake workspace |
| `validate` | `--json-dir .lake/build/blueprint/module` | Validate LeanArchitect `:blueprintJson` nodes for cycles, dangling dependencies, empty labels, and `leanok` + `has_sorry` contradictions |
| `web` | `--outdir blueprint/web`, `--cache-manifest .lake/build/leanblueprintrs-cache.json` | Build incremental blueprint HTML, `dep_graph_document.html`, `lean_decls`, and optional `doc-gen4` SQLite API pages |
| `checkdecls` | `--out lean_decls`, `--project .` | Export `lean_decls` and optionally execute `lake exe checkdecls` (`--run-lake`) |
| `pdf` | `--print-tex blueprint/src/print.tex`, `--outdir blueprint/print` | Compile `print.tex` to PDF via `latexmk`, `ratex`, or `tectonic` (`--pdf-backend`) |
| `all` | `--project .`, `--outdir blueprint/web` | Run `validate` + `web` (plus `extract` when `--extract` is passed) |
| `serve` | `--dir blueprint/web`, `--host 127.0.0.1`, `--port 8000` | Serve a generated blueprint directory over HTTP (`--max-requests <N>` optional) |

## Feature Flags

| Feature | Effect |
| --- | --- |
| `doc-gen4-sqlite` (default) | Enable SQLite ingestion for `doc-gen4` API pages |
| `tectonic_cli` | Enable subprocess `tectonic` invocation without coupling to `src/tectonic` |
| `tectonic` | Alias implying `tectonic_cli` |
