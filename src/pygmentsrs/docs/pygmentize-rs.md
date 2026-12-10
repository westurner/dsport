# pygmentize-rs

## Synopsis

**pygmentize-rs** [*pygmentize_args* ...]

## Description

{program}`pygmentize-rs` provides the CLI syntax-highlighting frontend for
`pygmentsrs`. It currently delegates command-line invocations to Python
Pygments (`pygments.cmdline.main`).

See {doc}`compat` for native Rust lexer and formatter parity, and {doc}`cli`
for the CLI overview.

## Options

```{program} pygmentize-rs
```

````{option} -l <lexer>
Select the input lexer explicitly instead of guessing from filename.
````

````{option} -f <formatter>
Select the output formatter (e.g. `html`, `latex`, `terminal`).
````

````{option} -O <options>
Pass comma-separated formatter or lexer options.
````

````{option} -o <outfile>
Write output to {file}`<outfile>` instead of stdout.
````

## See Also

{manpage}`sphinx-build-rs(1)`, {doc}`compat`, {doc}`cli`
