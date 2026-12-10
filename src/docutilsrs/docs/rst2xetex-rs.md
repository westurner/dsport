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

````{option} --documentclass <class>, --documentoptions <opts>
Set the LaTeX `\documentclass` and class options.
````

````{option} --config <file>
Read Docutils settings from {file}`<file>`.
````

## See Also

{manpage}`rst2latex-rs(1)`, {manpage}`docutils-rs(1)`, {doc}`cli`
