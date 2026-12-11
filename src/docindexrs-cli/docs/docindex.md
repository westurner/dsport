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
Comma-separated backend names (`oxirs`, `meilisearch` / `milli`, `memory`;
default `oxirs`).
````

````{option} --oxirs-storage-path <dir>
Storage directory for the `oxirs` backend.
````

### Backend Connection Options

````{option} --host <host>
Backend hostname or IP address (default `127.0.0.1`).
````

````{option} --port <port>
Backend port number (default `7700`).
````

````{option} --api-key <key>
Optional API key for authenticated backend connections.
````

### Docling Ingestion Options

````{option} --index-docling
Enable top-level Docling JSON ingestion mode.
````

````{option} --source <path>
Input Docling JSON file or directory (used with {option}`--index-docling`).
````

````{option} --toc <file>
Optional {file}`_toc.yml` file used to select and annotate Docling documents.
````

````{option} --index <name>
Target index name for Docling ingestion (default `all`).
````

````{option} --output <path>
Output artifact path when writing Docling ingestion results to disk.
````

````{option} --batch-size <n>
Number of records indexed per batch (default `1000`).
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

### Markdown Transformation Options

````{option} --transform-markdown
Transform Markdown/chat sources via `nbconvertrs` before indexing.
````

````{option} --transform-cell-split <policy>
Cell-splitting policy passed to `nbconvertrs` during Markdown transformation.
````

### HTML Extraction Options

````{option} --headings <range>
Heading level extraction range for `index-html` (default `1-3`).
````

````{option} --exclude <glob>
Exclude files matching `<glob>` during `index-html` (repeatable).
````

### Search Options

````{option} -l <n>, --limit <n>
Maximum number of search results to return (default `20`).
````

````{option} --offset <n>
Number of leading search results to skip for pagination (default `0`).
````

````{option} --format <fmt>
Output format for `search` results (default `json`).
````

````{option} --document-type <type>
Filter `search` results to a specific document type.
````

````{option} --artifact <path>
Explicit path to a built DocIndex artifact file for `search`.
````

### Index Management, Synonym, and Glossary Options

````{option} --confirm
Confirm destructive `clear-index` or `delete-index` operations.
````

````{option} --file <path>
Input synonym YAML file for `update-synonyms`.
````

````{option} --indices <names>
Target index list for `update-synonyms` (default `all`).
````

````{option} --filter <substr>
Filter displayed synonym entries in `show-synonyms`.
````

````{option} --min-count <n>
Minimum occurrence count for acronym candidates in `suggest-synonyms`
(default `2`).
````

````{option} --mode <mode>
Synonym export merge mode for `export-synonyms` (default `merge`).
````

````{option} --label <id>
MyST target label emitted by `generate-glossary` (default `glossary`).
````

````{option} --title <text>
Page heading emitted by `generate-glossary` (default `Glossary`).
````

````{option} --force
Overwrite existing output files in `generate-glossary`.
````

## See Also

{manpage}`rdfhdt(1)`, {manpage}`nbconvertrs(1)`, {manpage}`sphinxgrep(1)`, {doc}`cli`
