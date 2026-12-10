# Sphinxdocrs CLI Reference

Build HTML or manpages with the `sphinxdocrs` Makefile builder:

```console
make -C src/sphinxdocrs/docs html
make -C src/sphinxdocrs/docs man
```

```{toctree}
:maxdepth: 1

sphinx-build-rs
sphinx-outline-rs
sphinxgrep
sg
sphinx-quickstart-rs
sphinx-apidoc-rs
sphinx-autodoc-rs
sphinx-autogen-rs
sphinx-errors-rs
sphinx-source-status
```

## Overview

| Command | Manpage | Purpose |
| --- | --- | --- |
| {program}`sphinx-build-rs` | {manpage}`sphinx-build-rs(1)` | Build Sphinx projects natively or via `-M` make mode |
| {program}`sphinx-outline-rs` | {manpage}`sphinx-outline-rs(1)` | Dump or diff doctree, autodoc/apidoc, and LSP symbol graphs |
| {program}`sphinxgrep` / {program}`sg` | {manpage}`sphinxgrep(1)`, {manpage}`sg(1rs)` | Search docs via `grep`, `ripgrep`, `searchindex`, or `docindex` with {file}`conf.py` exclusions and OS sandboxing |
| {program}`sphinx-quickstart-rs` | {manpage}`sphinx-quickstart-rs(1)` | Scaffold a new Sphinx project ({file}`conf.py`, {file}`Makefile`, {file}`index.rst`) |
| {program}`sphinx-apidoc-rs` | {manpage}`sphinx-apidoc-rs(1)` | Generate API stub pages for Python, Rust, or Lean 4 |
| {program}`sphinx-autodoc-rs` | {manpage}`sphinx-autodoc-rs(1)` | Render Rust or Lean 4 source documentation as RST |
| {program}`sphinx-autogen-rs` | {manpage}`sphinx-autogen-rs(1)` | Expand `.. autosummary::` tables into stub `.rst` pages |
| {program}`sphinx-errors-rs` | {manpage}`sphinx-errors-rs(1)` | Import and review Sphinx diagnostics in SQLite |
| {program}`sphinx-source-status` | {manpage}`sphinx-source-status(1)` | Inspect source-docs manifest, embedded LSP, and parity reports |

See each per-program manual page above for full {option}`--help`-aligned option
documentation (`.. program::` / `.. option::` / `.. confval::`).

