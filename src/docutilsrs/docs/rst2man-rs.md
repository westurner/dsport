# rst2man-rs

## Synopsis

**rst2man-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2man-rs` converts reStructuredText documents into troff/groff
`man(7)` manual pages using the native Rust `docutilsrs::manpage` writer
(including `tbl` `.TS`/`.TE` table formatting).

When {option}`--py` is passed, execution is delegated to Python Docutils. See
{doc}`cli` for the full `docutilsrs` command suite.

## Options

```{program} rst2man-rs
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

```{rubric} Manpage Writer Options
```

````{option} --macro-references
Render external references using troff `.UR`/`.UE` macros.
````

````{option} --text-references
Render references inline as plain text with `<URI>` suffix.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2latex-rs(1)`,
{manpage}`sphinx-build-rs(1)`, {doc}`cli`
