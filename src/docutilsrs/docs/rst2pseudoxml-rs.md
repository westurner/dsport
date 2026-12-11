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

```{include} rst-parser-options.md
```

### Diagnostic and Version Options

````{option} -v, --verbose
Emit verbose diagnostic output.
````

````{option} -q, --quiet
Suppress diagnostic warnings and informational messages.
````

````{option} -V, --version
Print version information and exit.
````

### Execution and Completion Options

````{option} --py [PYTHON_BIN_PATH]
Delegate execution to Python Docutils using an optional Python executable.
````

````{option} --generate-completion <shell>
Print a shell completion script (`bash`, `zsh`, `fish`, `powershell`, or
`elvish`).
````

### Encoding, Diagnostics, and Metadata Options

````{option} --input-encoding <enc>
Override the character encoding used to decode input sources.
````

````{option} --output-encoding <enc>
Override the character encoding used to write output files.
````

````{option} --halt <level>
Abort processing when a system message reaches `<level>`.
````

````{option} --report <level>
Report system messages at or above `<level>`.
````

````{option} --strict
Halt on any system message and exit non-zero on warnings or errors.
````

````{option} --config <file>
Read Docutils configuration settings from {file}`<file>`.
````

````{option} --title <text>
Override the document title metadata.
````

````{option} --language <lang>
Set the document language code (for example `en` or `de`).
````

### Pseudo-XML Options

````{option} --detailed
Include detailed internal node attributes in pseudo-XML output.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2man-rs(1)`, {doc}`cli`
