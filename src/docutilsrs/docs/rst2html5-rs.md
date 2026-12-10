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

```{rubric} Common Options
```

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

````{option} --input-encoding <enc>, --output-encoding <enc>, --error-encoding <enc>
Override input, output, and diagnostic stream encodings.
````

````{option} --halt <level>, --report <level>, --exit-status <level>, --strict
Configure diagnostic thresholds and non-zero exit behavior.
````

````{option} --config <file>
Read Docutils configuration settings from {file}`<file>`.
````

````{option} --title <text>, --language <lang>, --smart-quotes <mode>, --syntax-highlight <mode>
Override document title, language, smart-quotes, and code-block highlighting.
````

````{option} --no-doc-title, --no-doc-info, --no-raw, --no-file-insertion, --strip-comments, --tab-width <n>
Toggle structural transforms, raw directives, file inclusion, comments, and
tab expansion width.
````

```{rubric} HTML5 Writer Options
```

````{option} --attribution <format>
Format attribution on block quotes (`dash`, `parentheses`, `parens`, `none`).
````

````{option} --cloak-email-addresses
Obfuscate `mailto:` links in rendered HTML.
````

````{option} --compact-lists, --no-compact-lists
Remove or keep `<p>` margins inside simple list items.
````

````{option} --compact-field-lists, --no-compact-field-lists
Compact single-paragraph field list bodies.
````

````{option} --embed-stylesheet, --link-stylesheet
Embed CSS stylesheets inline or link to external stylesheets.
````

````{option} --stylesheet <paths>, --stylesheet-dirs <dirs>, --stylesheet-path <paths>
Configure CSS stylesheet names and search directories.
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

````{option} --section-self-link, --no-section-self-link
Add or suppress permalink anchors on section headings.
````

````{option} --table-style <classes>, --template <file>, --xml-declaration, --no-xml-declaration
Customize table CSS classes, output template {file}`<file>`, and XML prologue.
````

## See Also

{manpage}`rst2latex-rs(1)`, {manpage}`rst2man-rs(1)`,
{manpage}`rst2odt-rs(1)`, {manpage}`rst2pseudoxml-rs(1)`, {doc}`cli`
