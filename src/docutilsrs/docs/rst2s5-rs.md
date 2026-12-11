# rst2s5-rs

## Synopsis

**rst2s5-rs** [*options*] [*source* [*destination*]]

## Description

{program}`rst2s5-rs` wraps Python Docutils `docutils.core.rst2s5` to generate
S5 HTML slide presentations from reStructuredText.

## Options

```{program} rst2s5-rs
```

### Theme Options

````{option} --theme <name>
Select a built-in S5 presentation theme by name.
````

````{option} --theme-url <url>
Use an external S5 theme directory at `<url>`.
````

### Navigation Control Options

````{option} --current-slide
Display the current slide indicator in the S5 navigation bar.
````

````{option} --hidden-controls
Auto-hide S5 slide navigation controls until hovered.
````

````{option} --visible-controls
Keep S5 slide navigation controls permanently visible.
````

## See Also

{manpage}`rst2html5-rs(1)`, {manpage}`docutils-rs(1)`, {doc}`cli`
