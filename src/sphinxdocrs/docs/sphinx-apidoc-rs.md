# sphinx-apidoc-rs

## Synopsis

**sphinx-apidoc-rs** [*options*] `-o` &lt;*output_dir*&gt; &lt;*module_path*&gt; [*exclude_pattern* ...]

## Description

{program}`sphinx-apidoc-rs` generates reStructuredText API documentation stub
pages for Python packages, Rust crates (`--source-mode rust`), and Lean 4 /
Lake workspaces (`--source-mode lean`).

Generated `.rst` files can be included directly from {file}`index.rst` or built
by {manpage}`sphinx-build-rs(1)`. See {doc}`cli` for the full CLI index.

## Options

```{program} sphinx-apidoc-rs
```

````{option} -o <dir>, --output-dir <dir>
Directory where generated `.rst` stub files are written.
````

````{option} -q
Suppress informational output.
````

````{option} -d <depth>, --maxdepth <depth>
Maximum table-of-contents depth in generated stub pages.
````

````{option} -f, --force
Overwrite existing generated files.
````

````{option} -l, --follow-links
Follow symbolic links when scanning `<module_path>`.
````

````{option} -n, --dry-run
Preview generated files without writing to disk.
````

````{option} -e, --separate
Put each module or submodule on its own page.
````

````{option} -P, --private
Include private modules and declarations (`_name` / non-`pub`).
````

````{option} --tocfile <name>
Filename stem for the generated modules table-of-contents page.
````

````{option} -T, --no-toc
Do not generate the modules table-of-contents page.
````

````{option} -E, --no-headings
Do not emit top-level module headings.
````

````{option} -M, --module-first
Place module documentation before submodule listings.
````

````{option} --implicit-namespaces
Interpret PEP 420 implicit namespace packages without {file}`__init__.py`.
````

````{option} --automodule-options <opts>
Comma-separated options passed to `.. automodule::` directives.
````

````{option} -s <suffix>, --suffix <suffix>
Output file extension (default `rst`).
````

````{option} --remove-old
Delete previously generated files that are no longer produced.
````

````{option} -F, --full
Generate a complete Sphinx project ({file}`conf.py`, {file}`Makefile`,
{file}`make.bat`) alongside the API stubs.
````

````{option} -a, --append-syspath
Append `<module_path>` to `sys.path` in generated {file}`conf.py` (`--full`).
````

````{option} -H <project>, --doc-project <project>
Project name for `--full` scaffolding.
````

````{option} -A <author>, --doc-author <author>
Author name for `--full` scaffolding.
````

````{option} -V <version>, --doc-version <version>
Project version for `--full` scaffolding.
````

````{option} -R <release>, --doc-release <release>
Project release string for `--full` scaffolding.
````

````{option} --extensions <list>
Extensions enabled in generated {file}`conf.py`.
````

````{option} -t <dir>, --templatedir <dir>
Custom template directory for stub generation.
````

````{option} --source-mode <mode>
Select source language mode: `python` (default), `rust`, or `lean`.

```{versionadded} 0.1.0
```
````

````{option} --source-backend <backend>
Source analysis backend (`auto`, `static`, `lsp`, or `hybrid`).
````

````{option} --conf-file <path>
Read source-docs settings from {file}`conf.py`.
````

````{option} --manifest-path <path>
Explicit {file}`Cargo.toml` path for `--source-mode rust`.
````

````{option} --package <name>
Cargo package name for workspace disambiguation.
````

````{option} --features <list>
Cargo feature flags forwarded during Rust source analysis.
````

````{option} --use-python-impl
Delegate execution to Python `sphinx.ext.apidoc`.
````

## See Also

{manpage}`sphinx-autodoc-rs(1)`, {manpage}`sphinx-autogen-rs(1)`,
{manpage}`sphinx-build-rs(1)`, {doc}`cli`
