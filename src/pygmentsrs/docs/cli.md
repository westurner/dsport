# `pygmentize-rs` CLI Reference

Build these docs with the `sphinxdocrs` Makefile builder:

```console
make -C src/pygmentsrs/docs html
```

## Usage

```text
pygmentize-rs [PYGMENTIZE_ARGS...]
```

`pygmentize-rs` currently delegates command-line arguments directly to Python
Pygments (`pygments.cmdline.main`). See {doc}`compat` for native Rust lexer and
formatter compatibility status.
