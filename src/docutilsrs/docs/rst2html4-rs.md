# rst2html4-rs

## Synopsis

**rst2html4-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2html4-rs` wraps Python Docutils `docutils.core.rst2html4` to
convert reStructuredText into XHTML 1.0 / HTML4. For native Rust HTML5
rendering, use {manpage}`rst2html5-rs(1)`.

## Options

```{program} rst2html4-rs
```

````{option} --config <file>
Read Docutils settings from {file}`<file>`.
````

### Stylesheet Options

````{option} --stylesheet <paths>
Comma-separated list of CSS stylesheet names or URLs.
````

````{option} --embed-stylesheet
Embed CSS stylesheet contents inline inside the generated XHTML 1.0 / HTML4
output.
````

````{option} --link-stylesheet
Link to external CSS stylesheets instead of embedding them.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2html-rs(1)`, {doc}`cli`
