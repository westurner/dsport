# rst2pseudoxml-rs

## Synopsis

**rst2pseudoxml-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2pseudoxml-rs` parses reStructuredText and formats the resulting
Docutils `Doctree` as human-readable pseudo-XML using `docutilsrs::pseudo_xml`.

When {option}`--py` is passed, execution is delegated to Python Docutils. See
{doc}`cli` for the full `docutilsrs` command suite.

## Options

```{program} rst2pseudoxml-rs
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

```{rubric} Pseudo-XML Options
```

````{option} --detailed
Include detailed internal node attributes in pseudo-XML output.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2man-rs(1)`, {doc}`cli`
