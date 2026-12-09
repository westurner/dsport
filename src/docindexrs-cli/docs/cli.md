# `docindex` CLI

`docindex` (`docindexrs-cli`) indexes documentation trees, chat logs, Sphinx
HTML outputs, and Docling documents, and queries configured backends (`oxirs`,
`meilisearch`/`milli`, `memory`).

```text
docindex [GLOBAL_OPTIONS] <COMMAND>
```

Global options:

- `--backend <NAMES>` (comma-separated, default `oxirs`)
- `--host <HOST>` (default `127.0.0.1`), `--port <PORT>` (default `7700`), `--api-key <KEY>`
- `--oxirs-storage-path <DIR>`

Subcommands:

- `index <DIRECTORY> -o <OUTPUT> [--transform-markdown] [--transform-cell-split <POLICY>]`
- `index-chats --source <DIR> [--index <NAME>] [-o <OUTPUT>] [--batch-size <N>]`
- `index-html --source <DIR> [--index <NAME>] [-o <OUTPUT>] [--headings 1-3] [--exclude <GLOB>]`
- `index-html-legacy --source <DIR> [--index <NAME>] [-o <OUTPUT>]`
- `search <ARTIFACT> <QUERY>` / `search <QUERY>` (`--artifact`, `-l/--limit`, `--offset`, `--index`, `--format`, `--document-type`)
- `status`, `list-indices`, `clear-index`, `delete-index`
- `update-synonyms`, `show-synonyms`, `suggest-synonyms`, `export-synonyms`
- `generate-glossary`, `export-hdt <ARTIFACT> <OUTPUT>`, `index-docling` (`--index-docling --source <PATH>`)
