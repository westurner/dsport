# sphinx-source-status

## Synopsis

**sphinx-source-status** [*options*]

## Description

{program}`sphinx-source-status` inspects the repository's source-documentation
parity manifest, runs source-docs contract and mapping audits, optionally
launches an embedded stdio LSP server (`--lsp-stdio`), or generates LSP-driven
Python/Rust API and test comparison reports.

See {doc}`cli` for the full CLI index.

## Options

```{program} sphinx-source-status
```

````{option} --manifest <path>
Path to the source-docs port manifest JSON (defaults to
{file}`../../docs/source-docs-port-manifest.json`).
````

````{option} --run-contract-tests
Run built-in source-analysis contract checks.
````

````{option} --run-parity
Run source-docs parity checks against manifest expectations.
````

````{option} --audit-mappings
Audit manifest entries for missing owners, backends, or parity fixtures.
````

````{option} --live
Execute a live LSP check (requires {option}`--live-fake` or
{option}`--live-server`).
````

````{option} --live-language <lang>
Source language for {option}`--live` checks.
````

````{option} --live-server <exe>
Language server executable for {option}`--live` checks (requires
{option}`--trusted-local`, {option}`--live-language`, and {option}`--source`).
````

````{option} --live-arg <arg>
Literal argument token passed to {option}`--live-server` (repeatable).
````

````{option} --source <path>
Source file or directory passed to {option}`--live-server`.
````

````{option} --trusted-local
Explicitly permit running {option}`--live-server` as a trusted local process.
````

````{option} --live-fake
Run the checked-in fake LSP fixture server instead of an external binary.
````

````{option} --lsp-stdio <language>
Run as an embedded stdio LSP server (`python`, `rust`, or `lean`).
````

````{option} --compare-tests
Generate an LSP-driven API and test comparison report between `sphinx` and
`sphinxdocrs`.
````

````{option} --report-out <path>
Write the Markdown comparison report to {file}`<path>`.
````

````{option} --json-out <path>
Write the JSON comparison report to {file}`<path>`.
````

## See Also

{manpage}`sphinx-outline-rs(1)`, {manpage}`sphinx-autodoc-rs(1)`, {doc}`cli`
