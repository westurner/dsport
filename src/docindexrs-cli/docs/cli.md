# `docindex` CLI

Build HTML or manpages with the `sphinxdocrs` Makefile builder:

```console
make -C src/docindexrs-cli/docs html
make -C src/docindexrs-cli/docs man
```

```{toctree}
:maxdepth: 1

docindex
```

{program}`docindex` ({manpage}`docindex(1)`) indexes documentation trees, chat
logs, Sphinx HTML outputs, and Docling documents, and queries configured
backends (`oxirs`, `meilisearch`/`milli`, `memory`). See {doc}`docindex` for
full per-subcommand and per-option reference.
