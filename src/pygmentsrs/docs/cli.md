# `pygmentize-rs` CLI

`pygmentize-rs` is the command-line entry point for `pygmentsrs`.

```text
pygmentize-rs [PYGMENTIZE_ARGS...]
```

`pygmentize-rs` currently forwards all arguments directly to Python Pygments
(`pygments.cmdline.main`). For native Rust lexer and formatter compatibility
notes, see [compat.md](./compat.md).
