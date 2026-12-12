# sphinx-build-rs

## Synopsis

**sphinx-build-rs** [*options*] &lt;*sourcedir*&gt; &lt;*outputdir*&gt; [*filenames* ...]

**sphinx-build-rs** `-M` &lt;*target*&gt; &lt;*sourcedir*&gt; &lt;*outputdir*&gt; [*options* ...]

**sphinx-build-rs** `diff` [*sourcedir*] [*options*]

**sphinx-build-rs** `--list-themes` [*options*]

**sphinx-build-rs** `--list-entry-points`

## Description

{program}`sphinx-build-rs` generates documentation from source files in
`<sourcedir>` and writes output artifacts to `<outputdir>`.

{program}`sphinx-build-rs` reads configuration from {file}`<sourcedir>/conf.py`.
{manpage}`sphinx-quickstart-rs(1)` can scaffold template project files including
{file}`conf.py` and {file}`Makefile`.

{program}`sphinx-build-rs` supports multiple output builders (`html`,
`singlehtml`, `dirhtml`, `text`, `gettext`, `changes`, `latex`, `man`,
`texinfo`, `xml`, `pseudoxml`, `json`, `epub`, and `linkcheck`). Refer to
{doc}`cli` for the complete suite overview.

By default, only outdated documents are rebuilt. Pass explicit filenames or
{option}`-a` to force rebuilding.

## Options

```{program} sphinx-build-rs
```

````{option} -M <buildername>
Select a builder using *make-mode*. Doctrees are stored in
`<outputdir>/doctrees` and builder outputs in `<outputdir>/<builder name>`.
````

````{option} -b <buildername>, --builder <buildername>
Select the output builder (defaults to `html`).
````

````{option} -j <N>, --jobs <N>
Distribute parsing and writing over *N* worker threads, or pass `auto` to
match host CPU count.
````

````{option} -a, --write-all
Always write all output files instead of only outdated documents.
````

````{option} -E, --fresh-env
Discard the cached {file}`environment.json` doctree environment and re-read
every source file.
````

````{option} -t <tag>, --tag <tag>
Define build tag *tag* for `.. only::` conditional directives.
````

````{option} -d <path>, --doctree-dir <path>
Store cached doctrees and {file}`environment.json` in `<path>` instead of
`<outputdir>/.doctrees`.
````

````{option} -c <path>, --conf-dir <path>
Read {file}`conf.py` from `<path>` instead of `<sourcedir>`.
````

````{option} -C, --isolated
Ignore {file}`conf.py` and read settings only from {option}`-D`.
````

````{option} -D <setting=value>, --define <setting=value>
Override a configuration value from {file}`conf.py` (for example
`-D html_theme=alabaster` or `-D nitpicky=1`).
````

````{option} -A <name=value>, --html-define <name=value>
Assign template context variable *name* to *value* for HTML builders.
````

````{option} -n, --nitpicky
Warn on every unresolved cross-reference, honoring {confval}`nitpick_ignore`.
````

````{option} --color
Enable ANSI color output.
````

````{option} -N, --no-color
Disable ANSI color output.
````

````{option} -v, --verbose
Increase diagnostic verbosity (repeatable; implies {option}`-T`).
````

````{option} -q, --quiet
Suppress standard informational output; emit warnings and errors only.
````

````{option} -Q, --silent
Suppress both informational output and warnings; emit errors only.
````

````{option} -w <file>, --warning-file <file>
Write warnings and errors to {file}`<file>` in addition to stderr.
````

````{option} -W, --fail-on-warning
Treat build warnings as fatal errors.
````

````{option} --keep-going
Continue after errors when {option}`-W` is set and exit non-zero at the end.
````

````{option} -T, --show-traceback
Display detailed error context on build failure.
````

````{option} -P, --pdb
Drop into diagnostic debugging hook on unhandled exceptions when bridged to
Python.
````

````{option} --exception-on-warning
Raise immediately on the first warning.
````

````{option} --stat
Print a git-style diffstat of build output changes.

```{versionadded} 0.1.0
```
````

````{option} --diff
Print unified diffs of build output changes and save {file}`.sphinxdocrs-last.diff`.

```{versionadded} 0.1.0
```
````

````{option} --diff-output <file>
Write unified build diffs to {file}`<file>`.

```{versionadded} 0.1.0
```
````

````{option} --scan-requirements
Inspect {file}`conf.py` for extension/package requirements and exit.

```{versionadded} 0.1.0
```
````

````{option} --list-themes
List available HTML themes and exit. An explicit {option}`-c` configuration
directory or {option}`--plugin` can register additional themes; without one,
the current directory's {file}`conf.py` is not executed. Configuration
overrides such as `-D html_theme_path=themes` are honored.
````

````{option} --list-entry-points
List installed entry-point metadata recognized by DocutilsRS and SphinxDocRS:
group, name, target value, and distribution. This inspects metadata only and
does not import or execute the listed entry points.
````

````{option} --plugin <name>
Explicitly load a Python or Rust extension before startup events when using a
native builder. With the Python builder fallback, declare extensions in
{file}`conf.py` instead.
````

````{option} --error-db <sqlite_file>
Persist structured diagnostics into SQLite (requires the `sqlite-error-db`
Cargo feature). See {manpage}`sphinx-errors-rs(1)`.

```{versionadded} 0.1.0
```
````

````{option} --use-python-impl
Delegate execution to Python `sphinx.cmd.build`.
````

```{rubric} Subcommands
```

````{describe} diff [SOURCE_DIR] [OPTIONS]
Compare current source files against {file}`<doctreedir>/environment.json`,
selecting paths via `--source-dir`, `--build-dir` (default `_build`),
`-b`/`--builder`, and `-d`/`--doctree-dir`, and reporting changed file counts
(`--count`), diffstat (`--stat`), unified diffs (`--diff`), content hashes
(`--hashes all|changed`), or stored diffs (`--read-diff`, `--output` /
`--report-output`).
````

```{rubric} Configuration Values
```

````{confval} nitpick_ignore
List of `(type, target)` pairs excluded from {option}`--nitpicky` warnings.
````

````{confval} man_pages
List of `(startdocname, name, description, authors, section)` tuples controlling
{program}`sphinx-build-rs` manual page outputs.
````

````{confval} man_make_section_directory
If true, write manual pages inside `man<section>/` subdirectories.
````

## See Also

{manpage}`sphinx-quickstart-rs(1)`, {manpage}`sphinx-outline-rs(1)`,
{manpage}`sphinxgrep(1)`, {manpage}`sphinx-apidoc-rs(1)`, {doc}`cli`
