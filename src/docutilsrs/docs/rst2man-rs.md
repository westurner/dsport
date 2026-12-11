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

### Manpage Writer Options

````{option} --macro-references
Render external references using troff `.UR`/`.UE` macros.
````

````{option} --text-references
Render references inline as plain text with `<URI>` suffix.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2latex-rs(1)`,
{manpage}`sphinx-build-rs(1)`, {doc}`cli`
