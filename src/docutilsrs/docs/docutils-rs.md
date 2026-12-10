# docutils-rs

## Synopsis

**docutils-rs** [*options*] [*source* [*destination*]]

## Description

{program}`docutils-rs` provides the generic Docutils front-end CLI (`docutils
__main__`), forwarding standard Docutils reader/parser/writer options
(including `--writer`, `--parser`, `--reader`, `--config`) to Python Docutils.

See {doc}`cli` for the native Rust writers ({manpage}`rst2html5-rs(1)`,
{manpage}`rst2latex-rs(1)`, {manpage}`rst2man-rs(1)`).

## Options

```{program} docutils-rs
```

````{option} --writer <writer>, --reader <reader>, --parser <parser>
Select Docutils reader, parser, and writer modules.
````

````{option} --config <file>
Read Docutils settings from {file}`<file>`.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2html-rs(1)`, {doc}`cli`
