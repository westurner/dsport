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

### ODT Writer Options

````{option} --add-syntax-highlighting
Apply syntax highlighting inside generated ODT code blocks.
````

````{option} --no-syntax-highlighting
Disable syntax highlighting inside generated ODT code blocks.
````

````{option} --cloak-email-addresses
Obfuscate `mailto:` links in generated ODT documents.
````

````{option} --no-cloak-email-addresses
Keep `mailto:` links unobfuscated in generated ODT documents.
````

````{option} --endnotes-end-doc
Place footnotes as endnotes at the end of the ODT document.
````

````{option} --no-endnotes-end-doc
Keep footnotes on their respective pages instead of converting to endnotes.
````

````{option} --generate-list-toc
Generate a Docutils-style list table of contents.
````

````{option} --generate-oowriter-toc
Generate a native OpenOffice/LibreOffice Writer table of contents.
````

### ODT Link and Section Options

````{option} --create-links
Create clickable ODT hyperlinks for references.
````

````{option} --no-links
Render references as plain text without clickable ODT hyperlinks.
````

````{option} --create-sections
Wrap document sections in ODF `<text:section>` elements.
````

````{option} --no-sections
Emit section headings without `<text:section>` wrappers.
````

### ODT Header, Footer, Stylesheet, and Table Options

````{option} --custom-odt-header <text>
Specify custom text inserted into the ODT page header.
````

````{option} --custom-odt-footer <text>
Specify custom text inserted into the ODT page footer.
````

````{option} --odf-config-file <file>
Read ODF writer configuration settings from {file}`<file>`.
````

````{option} --stylesheet <file>
Path to an ODT styles template file.
````

````{option} --table-border-thickness <pt>
Border width in points applied to generated ODT tables.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2latex-rs(1)`,
{manpage}`rst2pseudoxml-rs(1)`, {doc}`cli`
