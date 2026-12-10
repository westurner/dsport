# docindex

## Synopsis

**docindex** [*global_options*] &lt;*command*&gt;

## Description

{program}`docindex` (`docindexrs-cli`) indexes documentation trees, chat logs,
Sphinx HTML builds, and Docling JSON documents into portable JSON/RDF-HDT
artifacts or configured backends (`oxirs`, `meilisearch`, `memory`).

See {manpage}`sphinxgrep(1)` and {manpage}`sphinx-outline-rs(1)` for
feature-gated Sphinx integration, and {doc}`cli` for the CLI overview.

## Global Options

```{program} docindex
```

````{option} --backend <names>
Comma-separated backend names (default `oxirs`).
````

````{option} --host <host>, --port <port>, --api-key <key>
Backend host (`127.0.0.1`), port (`7700`), and optional API key.
````

````{option} --oxirs-storage-path <dir>
Storage directory for the `oxirs` backend.
````

````{option} --index-docling, --source <path>, --toc <file>, --index <name>, --output <path>, --batch-size <n>
Top-level Docling ingestion options (`--index-docling` mode).
````

```{rubric} Subcommands
```

````{describe} index <directory> -o <output>
Index HTML, Markdown, or chat files beneath `<directory>` into `<output>`.
````

````{describe} index-chats, index-html, index-html-legacy
Index chat logs or Sphinx HTML outputs into a configured backend or artifact.
````

````{describe} search [artifact] <query>
Search a built artifact or live backend index (`--artifact`, `-l/--limit`,
`--offset`, `--index`, `--format`, `--document-type`).
````

````{describe} status, list-indices, clear-index, delete-index
Inspect backend health and manage index lifecycles (`--confirm` required for
destructive operations).
````

````{describe} update-synonyms, show-synonyms, suggest-synonyms, export-synonyms
Manage synonym dictionaries on indexes.
````

````{describe} generate-glossary, export-hdt, index-docling
Generate a MyST glossary page, export an RDF-HDT file, or ingest Docling JSON.
````

```{rubric} Command Options
```

````{option} --transform-markdown, --transform-cell-split <policy>
Transform Markdown/chat sources via `nbconvertrs` before indexing.
````

````{option} --headings <range>, --exclude <glob>
Heading extraction range (default `1-3`) and exclusion globs (`index-html`).
````

````{option} -l <n>, --limit <n>, --offset <n>, --format <fmt>, --document-type <type>, --artifact <path>
Pagination, output format, and document-type filtering (`search`).
````

## See Also

{manpage}`rdfhdt(1)`, {manpage}`nbconvertrs(1)`, {manpage}`sphinxgrep(1)`, {doc}`cli`
