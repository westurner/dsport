# rst2html-rs

## Synopsis

**rst2html-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2html-rs` wraps Python Docutils `docutils.core.rst2html` to convert
reStructuredText into HTML4. For native Rust HTML5 rendering without Python,
use {manpage}`rst2html5-rs(1)`.

## Options

```{program} rst2html-rs
```

````{option} --stylesheet <paths>, --embed-stylesheet, --link-stylesheet
Configure HTML4 CSS stylesheets.
````

````{option} --config <file>
Read Docutils settings from {file}`<file>`.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`rst2html4-rs(1)`, {doc}`cli`
