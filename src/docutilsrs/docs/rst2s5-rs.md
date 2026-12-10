# rst2s5-rs

## Synopsis

**rst2s5-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2s5-rs` wraps Python Docutils `docutils.core.rst2s5` to generate
S5 HTML slide presentations from reStructuredText.

## Options

```{program} rst2s5-rs
```

````{option} --theme <name>, --theme-url <url>
Select an S5 presentation theme or external theme URL.
````

````{option} --current-slide, --hidden-controls, --visible-controls
Configure S5 slide navigation controls.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`docutils-rs(1)`, {doc}`cli`
