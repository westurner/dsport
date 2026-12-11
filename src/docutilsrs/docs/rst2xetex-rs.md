# rst2xetex-rs

## Synopsis

**rst2xetex-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2xetex-rs` wraps Python Docutils `docutils.core.rst2xetex` to
generate XeTeX/LuaTeX-compatible LaTeX sources. For native Rust LaTeX2e
output, use {manpage}`rst2latex-rs(1)`.

## Options

```{program} rst2xetex-rs
```

````{option} --config <file>
Read Docutils settings from {file}`<file>`.
````

### Document Class Options

````{option} --documentclass <class>
Set the LaTeX `\documentclass` (for example `article` or `book`).
````

````{option} --documentoptions <opts>
Specify comma-separated options passed to `\documentclass`.
````

## See Also

{manpage}`rst2latex-rs(1)`, {manpage}`docutils-rs(1)`, {doc}`cli`
