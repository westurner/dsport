# `leanblueprint-rs` CLI Reference

Build HTML or manpages with the `sphinxdocrs` Makefile builder:

```console
make -C src/leanblueprintrs/docs html
make -C src/leanblueprintrs/docs man
```

```{toctree}
:maxdepth: 1

leanblueprint-rs
```

## Overview

{program}`leanblueprint-rs` ({manpage}`leanblueprint-rs(1)`) builds,
validates, and serves Lean 4 / LeanArchitect blueprints. See
{doc}`leanblueprint-rs` for per-subcommand and per-option reference.

## Feature Flags

| Feature | Effect |
| --- | --- |
| `doc-gen4-sqlite` (default) | Enable SQLite ingestion for `doc-gen4` API pages |
| `tectonic_cli` | Enable subprocess `tectonic` invocation without coupling to `src/tectonic` |
| `tectonic` | Alias implying `tectonic_cli` |
