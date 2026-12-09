# `leanblueprint-rs` CLI

`leanblueprint-rs` is the native Rust Lean 4 blueprint site builder, validator,
and static preview server in `src/leanblueprintrs`.

```text
leanblueprint-rs <COMMAND>
```

## Subcommands

### `extract`

Run `lake build :blueprintJson` inside a Lake project:

```text
leanblueprint-rs extract [--project <DIR>]
```

### `validate`

Import LeanArchitect `:blueprintJson` files and check for dependency cycles,
dangling `uses`/`proof_uses` targets, empty labels, and `leanok` + `has_sorry`
contradictions:

```text
leanblueprint-rs validate [--json-dir <DIR>]
```

### `web`

Build incremental blueprint HTML, dependency graph HTML (`dep_graph_document.html`),
`lean_decls`, and optional `doc-gen4` API pages:

```text
leanblueprint-rs web [OPTIONS]
```

Options:

- `--json-dir <DIR>` (default `.lake/build/blueprint/module`)
- `--content-tex <FILE>`
- `--docgen-sqlite <FILE>` (requires `doc-gen4-sqlite` default feature)
- `--outdir <DIR>` (default `blueprint/web`)
- `--cache-manifest <FILE>` (default `.lake/build/leanblueprintrs-cache.json`)
- `--force`: bypass incremental blake3 cache

### `checkdecls`

Export `lean_decls` and optionally execute `lake exe checkdecls`:

```text
leanblueprint-rs checkdecls [--json-dir <DIR>] [--out <FILE>] [--run-lake] [--project <DIR>]
```

### `pdf`

Compile `print.tex` to PDF using `latexmk` (default), `ratex`, or `tectonic`:

```text
leanblueprint-rs pdf [--print-tex <FILE>] [--outdir <DIR>] [--pdf-backend <latexmk|ratex|tectonic>]
```

Cargo features for Tectonic support:

- `tectonic_cli`: subprocess `tectonic` invocation without coupling to `src/tectonic`
- `tectonic`: implies `tectonic_cli`

### `all`

Run `validate` + `web` (and optionally `--extract` first):

```text
leanblueprint-rs all [--project <DIR>] [--json-dir <DIR>] [--content-tex <FILE>] [--docgen-sqlite <FILE>] [--outdir <DIR>] [--cache-manifest <FILE>] [--extract]
```

### `serve`

Serve a generated blueprint web directory over HTTP:

```text
leanblueprint-rs serve [--dir <DIR>] [--host <HOST>] [--port <PORT>] [--max-requests <N>]
```
