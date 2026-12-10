# sphinx-autogen-rs

## Synopsis

**sphinx-autogen-rs** [*options*] &lt;*source_file* ...&gt;

## Description

{program}`sphinx-autogen-rs` scans reStructuredText files for
`.. autosummary::` directives and generates stub `.rst` pages for listed
Python/domain objects.

See {manpage}`sphinx-apidoc-rs(1)` and {doc}`cli` for related API tools.

## Options

```{program} sphinx-autogen-rs
```

````{option} -o <dir>, --output-dir <dir>
Directory where generated stub files are written.
````

````{option} -s <suffix>, --suffix <suffix>
File suffix for generated stub files (default `rst`).
````

````{option} -t <dir>, --templates <dir>
Directory containing custom Jinja2 autosummary templates.
````

````{option} -i, --imported-members
Document members imported into modules alongside locally defined objects.
````

````{option} -a, --respect-module-all
Only include members listed in `__all__` when `__all__` is defined.
````

````{option} --remove-old
Remove previously generated stub files no longer referenced by any
`.. autosummary::` directive.
````

````{option} --use-python-impl
Delegate execution to Python `sphinx.ext.autosummary.generate`.
````

## See Also

{manpage}`sphinx-apidoc-rs(1)`, {manpage}`sphinx-build-rs(1)`, {doc}`cli`
