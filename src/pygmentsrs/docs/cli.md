# `pygmentize-rs` CLI Reference

Build HTML or manpages with the `sphinxdocrs` Makefile builder:

```console
make -C src/pygmentsrs/docs html
make -C src/pygmentsrs/docs man
```

```{toctree}
:maxdepth: 1

pygmentize-rs
```

## Overview

{program}`pygmentize-rs` ({manpage}`pygmentize-rs(1)`) currently delegates
command-line arguments directly to Python Pygments (`pygments.cmdline.main`).
See {doc}`pygmentize-rs` for CLI options and {doc}`compat` for native Rust
lexer and formatter compatibility status.
