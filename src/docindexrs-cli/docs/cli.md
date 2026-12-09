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
- Top-level Docling mode: `--index-docling --source <PATH> [--toc <PATH>] [--index <NAME>] [--output <PATH>] [--batch-size <N>]`

Subcommands:

- `index <DIRECTORY> -o <OUTPUT> [--transform-markdown] [--transform-cell-split <POLICY>]`
- `index-chats --source <DIR> [--index <NAME>] [-o <OUTPUT>] [--batch-size <N>] [--transform-markdown] [--transform-cell-split <POLICY>]`
- `index-html --source <DIR> [--index <NAME>] [-o <OUTPUT>] [--headings 1-3] [--exclude <GLOB>] [--transform-markdown] [--transform-cell-split <POLICY>]`
- `index-html-legacy --source <DIR> [--index <NAME>] [-o <OUTPUT>] [--transform-markdown] [--transform-cell-split <POLICY>]`
- `search <ARTIFACT> <QUERY>` / `search <QUERY>` (`--artifact <PATH>`, `-l/--limit <N>`, `--offset <N>`, `--index <NAME>`, `--format <json|text>`, `--document-type <TYPE>`)
- `status`, `list-indices`, `clear-index [--index <NAME>] [--confirm]`, `delete-index [--index <NAME>] [--confirm]`
- `update-synonyms --file <PATH> [--indices <NAMES>]`, `show-synonyms [--index <NAME>] [--filter <PATTERN>]`, `suggest-synonyms --source <PATH> [--min-count <N>]`, `export-synonyms --source <PATH> --output <PATH> [--mode <merge|replace>]`
- `generate-glossary --source <PATH> --output <PATH> [--label <LABEL>] [--title <TITLE>] [--force]`, `export-hdt <ARTIFACT> <OUTPUT>`, `index-docling --source <PATH> [--toc <PATH>] [--index <NAME>] [--output <PATH>] [--batch-size <N>]`
