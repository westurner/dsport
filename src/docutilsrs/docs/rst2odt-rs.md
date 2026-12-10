# rst2odt-rs

## Synopsis

**rst2odt-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2odt-rs` converts reStructuredText documents into OpenDocument Text
({file}`.odt`) archives using the native Rust `docutilsrs::odt` writer.

When {option}`--py` is passed, execution is delegated to Python Docutils. See
{doc}`cli` for the full `docutilsrs` command suite.

## Options

```{program} rst2odt-rs
```

````{option} -v, --verbose, -q, --quiet, -V, --version
Control diagnostic verbosity or print version information.
````

````{option} --py [PYTHON_BIN_PATH], --generate-completion <shell>
Delegate execution to Python Docutils or emit shell completions.
````

````{option} --input-encoding <enc>, --output-encoding <enc>, --halt <level>, --report <level>, --strict, --config <file>, --title <text>, --language <lang>
Standard Docutils input/output, validation, and metadata options.
````

```{rubric} ODT Writer Options
```

````{option} --add-syntax-highlighting
Apply syntax highlighting inside generated ODT code blocks.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2latex-rs(1)`,
{manpage}`rst2pseudoxml-rs(1)`, {doc}`cli`
