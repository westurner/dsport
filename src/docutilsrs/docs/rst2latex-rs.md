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

```{rubric} Common Options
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

```{rubric} LaTeX Writer Options
```

````{option} --documentclass <class>, --documentoptions <opts>
Set the LaTeX `\documentclass` (e.g. `article`, `book`) and class options.
````

````{option} --latex-preamble <code_or_file>, --template <file>
Inject custom preamble LaTeX or override the output template {file}`<file>`.
````

````{option} --docutils-footnotes, --latex-footnotes, --footnote-references <format>
Choose between Docutils-style or native LaTeX `\footnote` / `\footnotemark`
rendering.
````

````{option} --use-bibtex <style>, --use-latex-citations, --figure-citations
Configure BibTeX bibliography generation and citation formatting.
````

````{option} --use-latex-docinfo, --use-latex-toc, --use-latex-abstract, --use-part-section
Use native LaTeX title/author/abstract/TOC/part macros instead of Docutils
blocks.
````

````{option} --font-encoding <enc>, --hyperlink-color <color>, --hyperref-options <opts>
Configure `fontenc` and `hyperref` package behavior.
````

````{option} --literal-block-env <env>, --table-style <style>
Override the LaTeX environment for literal blocks and table styling.
````

````{option} --compound-enumerators, --no-compound-enumerators, --section-prefix-for-enumerators, --no-section-prefix-for-enumerators, --section-enumerator-separator <sep>
Control nested enumerated list numbering prefixes.
````

````{option} --stylesheet <paths>, --stylesheet-dirs <dirs>, --stylesheet-path <paths>, --embed-stylesheet, --link-stylesheet
Include or reference `.sty` stylesheet files.
````

````{option} --reference-label <cmd>, --topic-abstract, --legacy-class-functions, --new-class-functions, --legacy-column-widths, --new-column-widths
Fine-tune cross-reference labels, topic abstracts, and column width macros.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2man-rs(1)`,
{manpage}`rst2xetex-rs(1)`, {doc}`cli`
