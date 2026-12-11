# sphinx-quickstart-rs

## Synopsis

**sphinx-quickstart-rs** [*options*] [*project_dir*]

## Description

{program}`sphinx-quickstart-rs` interactively or non-interactively scaffolds a
new Sphinx documentation directory containing {file}`conf.py`, {file}`index.rst`
(or {file}`index.md`), {file}`Makefile`, and {file}`make.bat`.

Use {manpage}`sphinx-build-rs(1)` to compile the resulting project. See
{doc}`cli` for the full CLI index.

## Options

```{program} sphinx-quickstart-rs
```

````{option} -q, --quiet
Skip interactive prompts and generate files from command-line options and
defaults.
````

### Structure Options

````{option} --sep
Separate source (`source/`) and build (`build/`) directories.
````

````{option} --no-sep
Keep source and build directories together in the project root.
````

````{option} --dot <char>
Replacement character for `_` in `_build`, `_static`, and `_templates`
(default `_`).
````

### Project Basic Options

````{option} -p <project>, --project <project>
Set the {confval}`project` name.
````

````{option} -a <author>, --author <author>
Set the {confval}`author` name(s).
````

````{option} -v <version>
Set the {confval}`version` string.
````

````{option} -r <release>, --release <release>
Set the {confval}`release` string.
````

````{option} -l <language>, --language <language>
Set the document {confval}`language` code (e.g. `en`).
````

````{option} --suffix <suffix>
Default source file suffix (default `.rst`).
````

````{option} --master <docname>
Root document name (default `index`).
````

### Extension Options

````{option} --epub
Enable EPUB output targets in the generated {file}`Makefile` and
{file}`make.bat`.
````

````{option} --extensions <list>
Comma-separated list of Sphinx extensions to enable in {file}`conf.py`.
````

### Makefile and Batchfile Options

````{option} --makefile
Generate a {file}`Makefile` in the scaffolded project.
````

````{option} --no-makefile
Do not generate a {file}`Makefile`.
````

````{option} --batchfile
Generate a {file}`make.bat` script in the scaffolded project.
````

````{option} --no-batchfile
Do not generate a {file}`make.bat` script.
````

````{option} --use-python-impl
Delegate execution to Python `sphinx.cmd.quickstart`.
````

```{rubric} Configuration Values
```

````{confval} project
Project title written into {file}`conf.py`.
````

````{confval} author
Author string written into {file}`conf.py`.
````

## See Also

{manpage}`sphinx-build-rs(1)`, {manpage}`sphinx-apidoc-rs(1)`, {doc}`cli`
