# rst2latex-rs

## Synopsis

**rst2latex-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2latex-rs` converts reStructuredText documents into LaTeX2e
using the native Rust `docutilsrs::latex` writer.

When {option}`--py` is passed, execution is delegated to Python Docutils. See
{doc}`cli` for the full `docutilsrs` command suite.

## Options

```{program} rst2latex-rs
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

### Document Class Options

````{option} --documentclass <class>
Set the LaTeX `\documentclass` (for example `article` or `book`).
````

````{option} --documentoptions <opts>
Specify comma-separated options passed to `\documentclass`.
````

### Preamble and Template Options

````{option} --latex-preamble <code_or_file>
Inject custom LaTeX preamble code or read preamble commands from a file.
````

````{option} --template <file>
Override the LaTeX output template {file}`<file>`.
````

### Footnote Options

````{option} --docutils-footnotes
Render footnotes using Docutils-style `\DUfootnotetext` macros.
````

````{option} --latex-footnotes
Render footnotes using native LaTeX `\footnote` / `\footnotemark` macros.
````

````{option} --footnote-references <format>
Format footnote reference markers (`brackets` or `superscript`).
````

### Bibliography and Citation Options

````{option} --use-bibtex <style>
Generate BibTeX citations and bibliography using `<style>`.
````

````{option} --use-latex-citations
Render citations with native LaTeX `\cite` commands.
````

````{option} --figure-citations
Format citations inside floating figure captions cleanly.
````

### Structural Macro Options

````{option} --use-latex-docinfo
Emit native LaTeX `\author`, `\date`, and `\title` macros for docinfo.
````

````{option} --use-docutils-docinfo
Render docinfo using Docutils field-list formatting instead of LaTeX macros.
````

````{option} --use-latex-toc
Generate the table of contents with `\tableofcontents`.
````

````{option} --use-docutils-toc
Generate the table of contents with Docutils list macros instead of
`\tableofcontents`.
````

````{option} --use-latex-abstract
Format the document abstract using the LaTeX `abstract` environment.
````

````{option} --use-part-section
Promote top-level sections to `\part` in multi-part documents.
````

### Font and Hyperref Options

````{option} --font-encoding <enc>
Configure `fontenc` package encoding (for example `T1`).
````

````{option} --hyperlink-color <color>
Set the hyperlink color passed to `hyperref`.
````

````{option} --hyperref-options <opts>
Specify extra comma-separated options passed to `\usepackage{hyperref}`.
````

### Block, Figure, and Table Styling Options

````{option} --attribution <format>
Format attribution on block quotes (`dash`, `parentheses`, `parens`, or `none`).
````

````{option} --graphicx-option <opt>
Driver option passed to `\usepackage{graphicx}` (for example `pdftex` or
`auto`).
````

````{option} --literal-block-env <env>
Override the LaTeX environment used for literal blocks.
````

````{option} --table-style <style>
Configure LaTeX table formatting style (`standard`, `booktabs`, `borderless`,
or `colwidths-auto`).
````

### Enumerator Prefix Options

````{option} --compound-enumerators
Include parent list prefixes in nested enumerated list labels.
````

````{option} --no-compound-enumerators
Omit parent list prefixes from nested enumerated list labels.
````

````{option} --section-prefix-for-enumerators
Prefix enumerated list labels with the enclosing section number.
````

````{option} --no-section-prefix-for-enumerators
Omit enclosing section numbers from enumerated list labels.
````

````{option} --section-enumerator-separator <sep>
Separator string placed between section numbers and enumerator labels.
````

### Stylesheet Options

````{option} --stylesheet <paths>
Comma-separated list of `.sty` stylesheet names or paths.
````

````{option} --stylesheet-dirs <dirs>
Comma-separated directories searched for local `.sty` files.
````

````{option} --stylesheet-path <paths>
Comma-separated stylesheet paths resolved via stylesheet directories.
````

````{option} --embed-stylesheet
Embed stylesheet contents inline inside the LaTeX preamble.
````

````{option} --link-stylesheet
Reference external `.sty` stylesheets via `\usepackage` or `\input`.
````

### Macro and Compatibility Options

````{option} --reference-label <cmd>
Override the LaTeX cross-reference label command (for example `ref*`).
````

````{option} --topic-abstract
Format a `.. topic:: Abstract` block as the document abstract.
````

````{option} --legacy-class-functions
Use legacy Docutils LaTeX class-handling macros.
````

````{option} --new-class-functions
Use modern `\DUrole` class-handling macros.
````

````{option} --legacy-column-widths
Use legacy Docutils table column-width calculation macros.
````

````{option} --new-column-widths
Use modern proportional table column-width macros.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2man-rs(1)`,
{manpage}`rst2xetex-rs(1)`, {doc}`cli`
