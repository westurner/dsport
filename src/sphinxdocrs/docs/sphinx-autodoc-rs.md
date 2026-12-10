# sphinx-autodoc-rs

## Synopsis

**sphinx-autodoc-rs** [*options*] &lt;*source_root*&gt;

## Description

{program}`sphinx-autodoc-rs` inspects a Rust crate (from source or `rustdoc`
JSON) or Lean 4 / Lake project and renders Sphinx source-domain reStructuredText
directly to stdout or {file}`<output>`.

See {manpage}`sphinx-apidoc-rs(1)` for multi-file stub generation and
{doc}`cli` for the full CLI index.

## Options

```{program} sphinx-autodoc-rs
```

````{option} --source-kind <kind>
Source language selector: `auto` (default), `lean`, or `rust`.
````

````{option} --rustdoc-json <path>
Read declarations from a pre-generated `rustdoc` JSON file instead of parsing
source directly.
````

````{option} --include-private
Include private items in rendered RST output.
````

````{option} --include-hidden
Include hidden or internal declarations.
````

````{option} --exclude-deprecated
Omit items marked deprecated.
````

````{option} -o <path>, --output <path>
Write rendered RST to {file}`<path>` instead of stdout.
````

````{option} --source-backend <backend>
Analysis backend: `static` (default), `auto`, `lsp`, or `hybrid`.
````

````{option} --source-lsp-server <exe>
External language server executable for `lsp` or `hybrid` modes.
````

````{option} --source-lsp-arg <arg>
Literal argument token passed to {option}`--source-lsp-server` (repeatable).
````

````{option} --source-lsp-timeout <ms>
LSP request timeout in milliseconds (default `30000`).
````

````{option} --source-lsp-no-fallback
Fail instead of falling back to static analysis when the LSP server fails.
````

````{option} --source-lsp-sandbox <mode>
LSP sandbox mode: `off` (default), `trusted-local`, or `protected-lsp`.
````

````{option} --source-lsp-read-only-root <path>
Additional read-only root granted to `protected-lsp` (repeatable).
````

````{option} --source-lsp-sandbox-env <KEY=VALUE>
Environment variable allowlisted for `protected-lsp` (repeatable).
````

## See Also

{manpage}`sphinx-apidoc-rs(1)`, {manpage}`sphinx-outline-rs(1)`,
{manpage}`sphinx-source-status(1)`, {doc}`cli`
