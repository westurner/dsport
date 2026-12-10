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

````{option} --stylesheet <paths>, --embed-stylesheet, --link-stylesheet
Configure HTML4 CSS stylesheets.
````

````{option} --config <file>
Read Docutils settings from {file}`<file>`.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2html-rs(1)`, {doc}`cli`
