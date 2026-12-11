# rst2html5-rs

## Synopsis

**rst2html5-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2html5-rs` converts reStructuredText documents into HTML5 using
the native Rust `docutilsrs::html5` writer.

When {option}`--py` is passed, execution is delegated to Python Docutils. See
{doc}`cli` for the full `docutilsrs` command suite.

## Options

```{program} rst2html5-rs
```

```{include} rst-parser-options.md
```

### Diagnostic and Execution Options

````{option} -v, --verbose
Emit verbose diagnostic output.
````

````{option} -q, --quiet
Suppress diagnostic warnings and informational messages.
````

````{option} -V, --version
Print version information and exit.
````

````{option} --py [PYTHON_BIN_PATH]
Delegate execution to Python Docutils using an optional Python executable.
````

````{option} --generate-completion <shell>
Print shell completion script (`bash`, `zsh`, `fish`, `powershell`, `elvish`).
````

````{option} --config <file>
Read Docutils configuration settings from {file}`<file>`.
````

### Encoding Options

````{option} --input-encoding <enc>
Override the character encoding used to decode input sources.
````

````{option} --output-encoding <enc>
Override the character encoding used to write output files.
````

````{option} --error-encoding <enc>
Override the character encoding used for diagnostic error streams.
````

### Error and Diagnostic Thresholds

````{option} --halt <level>
Abort processing when a system message reaches `<level>`.
````

````{option} --report <level>
Report system messages at or above `<level>`.
````

````{option} --exit-status <level>
Exit with a non-zero status code when diagnostics reach `<level>`.
````

````{option} --strict
Halt on any system message and exit non-zero on warnings or errors.
````

### Document Metadata and Formatting Options

````{option} --title <text>
Override the document title metadata.
````

````{option} --language <lang>
Set the document language code (for example `en` or `de`).
````

````{option} --smart-quotes <mode>
Configure typographic quote conversion (`yes`, `no`, or `alt`).
````

````{option} --syntax-highlight <mode>
Select code-block syntax highlighting mode (`long`, `short`, or `none`).
````

### Parser and Transform Controls

````{option} --no-doc-title
Disable promoting a lone top-level section title to the document title.
````

````{option} --no-doc-info
Disable transforming a leading field list into bibliographic docinfo.
````

````{option} --no-raw
Disable `.. raw::` directives and raw roles.
````

````{option} --no-file-insertion
Disable file inclusion in `.. include::` and `.. raw::` directives.
````

````{option} --strip-comments
Remove reStructuredText comments from the doctree.
````

````{option} --tab-width <n>
Set the number of spaces per tab for literal and source expansion.
````

### HTML5 Writer Options

````{option} --attribution <format>
Format attribution on block quotes (`dash`, `parentheses`, `parens`, `none`).
````

````{option} --cloak-email-addresses
Obfuscate `mailto:` links in rendered HTML.
````

````{option} --footnote-references <format>
Render footnote references as `brackets` or `superscript`.
````

````{option} --image-loading <mode>
Specify image loading hint (`embed`, `link`, `lazy`).
````

````{option} --initial-header-level <n>
Heading level (`1`–`6`) assigned to top-level section titles.
````

````{option} --math-output <format>
Math rendering method (`HTML`, `MathML`, `MathJax`, `LaTeX`).
````

### List Formatting Options

````{option} --compact-lists
Remove `<p>` margins inside simple bullet and enumerated list items.
````

````{option} --no-compact-lists
Keep `<p>` margins inside simple list items.
````

````{option} --compact-field-lists
Compact single-paragraph field list bodies.
````

````{option} --no-compact-field-lists
Preserve paragraph tags inside field list bodies.
````

### Stylesheet Options

````{option} --embed-stylesheet
Embed CSS stylesheets inline inside the generated HTML5 document.
````

````{option} --link-stylesheet
Link to external CSS stylesheets instead of embedding them.
````

````{option} --stylesheet <paths>
Comma-separated list of CSS stylesheet URLs or filenames.
````

````{option} --stylesheet-dirs <dirs>
Comma-separated directories searched for local stylesheets.
````

````{option} --stylesheet-path <paths>
Comma-separated local stylesheet file paths resolved via stylesheet directories.
````

### Section Link Options

````{option} --section-self-link
Add permalink anchors on section headings.
````

````{option} --no-section-self-link
Suppress permalink anchors on section headings.
````

### Output Layout and XML Options

````{option} --table-style <classes>
Specify space- or comma-separated CSS classes added to `<table>` elements.
````

````{option} --template <file>
Override the HTML5 output template {file}`<file>`.
````

````{option} --xml-declaration
Emit an XML declaration prologue at the start of XHTML/HTML5 output.
````

````{option} --no-xml-declaration
Omit the XML declaration prologue from HTML5 output.
````

## See Also

{manpage}`rst2latex-rs(1)`, {manpage}`rst2man-rs(1)`,
{manpage}`rst2odt-rs(1)`, {manpage}`rst2pseudoxml-rs(1)`, {doc}`cli`
