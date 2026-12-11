# leanblueprintrs

Incremental Rust [LeanArchitect](https://github.com/hanwenzhu/LeanArchitect)
`:blueprintJson` importer, dependency-graph validator, `doc-gen4` SQLite API
renderer, and [leanblueprint](https://github.com/PatrickMassot/leanblueprint)-compatible
web/PDF site builder.

## Features

- **LeanArchitect `:blueprintJson` ingestion & validation** (`schema`):
  Imports single-node, array, `nodes`-list, and `nodes`-map JSON files into a
  versioned snapshot (`BLUEPRINT_SCHEMA_VERSION = 1`), checking for dependency
  cycles, self-dependencies, missing dependencies, empty labels, duplicate
  labels, and `leanok` + `has_sorry` contradictions.
- **Blueprint status state machine & dependency graph** (`status`):
  Computes `stated`, `can_state`, `can_prove`, `proved`, `fully_proved`,
  `mathlibok`, and `notready` states and border/fill colors matching
  `leanblueprint`, and renders `dep_graph_document.html` (inline SVG +
  accessible list) and `lean_decls`.
- **`content.tex` AST parser** (`tex_ast`):
  Extends `docutilsrs::LatexDocumentAst` to parse `\title`, `\home`, `\github`,
  `\dochome`, `\graphcolor`, `\inputleanmodule`, `\inputleannode`, and `\input`
  without `plasTeX` tokenization hazards.
- **Content-addressed incremental caching** (`cache`):
  Uses BLAKE3 digests (`.lake/build/leanblueprintrs-cache.json`) to rebuild
  only changed blueprint modules and `doc-gen4` SQLite modules.
- **Incremental `doc-gen4` SQLite API rendering** (`docgen`, default feature
  `doc-gen4-sqlite`):
  Reads `doc-gen4` `modules` and `declarations`/`name_info` tables via
  `rusqlite` and resolves declaration links across local pages and hosted docs
  (`Mathlib`, `Physlib`, `Init`, `Std`, `Lake`, `Lean`).
- **Multi-backend PDF compilation & preflight** (`cli`):
  Compiles `blueprint/src/print.tex` via `latexmk` (default), `ratex` (with
  `RaTeX` preflight checks), or `tectonic` (`tectonic` / `tectonic_cli`
  features).
- **Static HTTP server** (`cli::serve_directory`):
  Serves the generated `blueprint/web` directory locally over HTTP.
- **Python / Sphinx integration** (`python_ext` via `extension-module`):
  Exposes `sphinxcontrib_lean_blueprint_rs.build_blueprint(...)` via PyO3 and
  integrates with `sphinxdocrs::extensions::lean_blueprint`.

## Cargo Features

| Feature | Default | Effect |
| --- | --- | --- |
| `doc-gen4-sqlite` | Yes | Enable `rusqlite` ingestion of `doc-gen4` SQLite databases |
| `extension-module` | No | Build the PyO3 Python extension module (`sphinxcontrib_lean_blueprint_rs`) |
| `tectonic_cli` | Yes | Enable subprocess `tectonic` PDF compilation without coupling to `src/tectonic` |
| `tectonic` | No | Enable Tectonic PDF backend support (implies `tectonic_cli`) |

## Building & Testing

```console
cargo build -p leanblueprintrs
cargo test -p leanblueprintrs
```

Build the Sphinx documentation and manpages:

```console
make -C src/leanblueprintrs/docs html
make -C src/leanblueprintrs/docs man
```

## CLI (`leanblueprint-rs`)

### `leanblueprint-rs --help`

```text
Lean 4 blueprint builder in Rust

Usage: leanblueprint-rs <COMMAND>

Commands:
  extract     Run `lake build :blueprintJson` in a Lake workspace
  validate    Validate LeanArchitect `:blueprintJson` files for cycles and missing dependencies
  web         Build incremental blueprint HTML, dependency graph, and optional doc-gen4 API pages
  checkdecls  Export `lean_decls` and optionally invoke `lake exe checkdecls`
  pdf         Build PDF via `latexmk` (TeX Live default), `ratex`, or `tectonic`
  all         Run validate + web (and optional extract)
  serve       Serve a generated blueprint web directory over HTTP
  help        Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### Subcommand `--help`

#### `leanblueprint-rs extract --help`

```text
Run `lake build :blueprintJson` in a Lake workspace

Usage: leanblueprint-rs extract [OPTIONS]

Options:
      --project <PROJECT>  [default: .]
  -h, --help               Print help
```

#### `leanblueprint-rs validate --help`

```text
Validate LeanArchitect `:blueprintJson` files for cycles and missing dependencies

Usage: leanblueprint-rs validate [OPTIONS]

Options:
      --json-dir <JSON_DIR>  [default: .lake/build/blueprint/module]
  -h, --help                 Print help
```

#### `leanblueprint-rs web --help`

```text
Build incremental blueprint HTML, dependency graph, and optional doc-gen4 API pages

Usage: leanblueprint-rs web [OPTIONS]

Options:
      --json-dir <JSON_DIR>              [default: .lake/build/blueprint/module]
      --content-tex <CONTENT_TEX>        
      --docgen-sqlite <DOCGEN_SQLITE>    
      --outdir <OUTDIR>                  [default: blueprint/web]
      --cache-manifest <CACHE_MANIFEST>  [default: .lake/build/leanblueprintrs-cache.json]
      --force                            
  -h, --help                             Print help
```

#### `leanblueprint-rs checkdecls --help`

```text
Export `lean_decls` and optionally invoke `lake exe checkdecls`

Usage: leanblueprint-rs checkdecls [OPTIONS]

Options:
      --json-dir <JSON_DIR>  [default: .lake/build/blueprint/module]
      --out <OUT>            [default: lean_decls]
      --run-lake             
      --project <PROJECT>    [default: .]
  -h, --help                 Print help
```

#### `leanblueprint-rs pdf --help`

```text
Build PDF via `latexmk` (TeX Live default), `ratex`, or `tectonic`

Usage: leanblueprint-rs pdf [OPTIONS]

Options:
      --print-tex <PRINT_TEX>      [default: blueprint/src/print.tex]
      --outdir <OUTDIR>            [default: blueprint/print]
      --pdf-backend <PDF_BACKEND>  [default: latexmk] [possible values: latexmk, ratex, tectonic]
  -h, --help                       Print help
```

#### `leanblueprint-rs all --help`

```text
Run validate + web (and optional extract)

Usage: leanblueprint-rs all [OPTIONS]

Options:
      --project <PROJECT>                [default: .]
      --json-dir <JSON_DIR>              [default: .lake/build/blueprint/module]
      --content-tex <CONTENT_TEX>        
      --docgen-sqlite <DOCGEN_SQLITE>    
      --outdir <OUTDIR>                  [default: blueprint/web]
      --cache-manifest <CACHE_MANIFEST>  [default: .lake/build/leanblueprintrs-cache.json]
      --extract                          
  -h, --help                             Print help
```

#### `leanblueprint-rs serve --help`

```text
Serve a generated blueprint web directory over HTTP

Usage: leanblueprint-rs serve [OPTIONS]

Options:
      --dir <DIR>                    [default: blueprint/web]
      --host <HOST>                  [default: 127.0.0.1]
      --port <PORT>                  [default: 8000]
      --max-requests <MAX_REQUESTS>  Optional bounded request count (useful for automated tests)
  -h, --help                         Print help
```

## Citations

- `leanblueprintrs`: Wes Turner and contributors, *leanblueprintrs: Rust
  implementation of Lean blueprint tooling* (2026),
  [source](https://github.com/westurner/dsport/tree/main/src/leanblueprintrs).
  Cite as `\cite{leanblueprintrs}`.
- `leanblueprint`: Patrick Massot and contributors, *leanblueprint: A Lean
  mathematical blueprint website and PDF builder*,
  [source](https://github.com/PatrickMassot/leanblueprint). Cite as
  `\cite{leanblueprint}`.
- `leanarchitect`: Hanwen Zhu and contributors, *LeanArchitect: Lean blueprint
  JSON generator*, [source](https://github.com/hanwenzhu/LeanArchitect). Cite
  as `\cite{leanarchitect}`.

BibTeX entries are in [`citations.bib`](citations.bib).


## License

`leanblueprintrs` is licensed under `BSD-2-Clause` (see workspace `Cargo.toml`).
