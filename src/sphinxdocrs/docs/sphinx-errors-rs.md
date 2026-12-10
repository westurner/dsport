# sphinx-errors-rs

## Synopsis

**sphinx-errors-rs** [*options*] [*source*]

## Description

{program}`sphinx-errors-rs` imports Sphinx build diagnostic logs (text or JSON)
into a SQLite database and provides non-interactive or interactive querying and
filtering over recorded errors and warnings.

Pairs with {manpage}`sphinx-build-rs(1)` {option}`--error-db`. See {doc}`cli`
for the full CLI index.

## Options

```{program} sphinx-errors-rs
```

````{option} -i, --interactive
Start an interactive query prompt over the diagnostics database.
````

````{option} --format <fmt>
Input log format: `auto` (default), `text`, `json`, or `sqlite`.
````

````{option} -d <path>, --db <path>
Path to the SQLite error database file.
````

````{option} --build-id <id>
Restrict queries to a specific recorded build ID.
````

````{option} --all
Query across all recorded builds instead of only the latest build.
````

````{option} --command <cmd>
Filter diagnostics by build command label (default `sphinx-build`).
````

## See Also

{manpage}`sphinx-build-rs(1)`, {doc}`cli`
