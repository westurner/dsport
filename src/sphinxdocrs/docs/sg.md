# sg

## Synopsis

**sg** `grep` [*options*] [`--`] [*tool_args* ...]

**sg** `ripgrep` | `rg` [*options*] [`--`] [*tool_args* ...]

**sg** `searchindex` [*options*] &lt;*query* ...&gt;

**sg** `docindex` [*options*] &lt;*query* ...&gt;

## Description

{program}`sg` is the short command-line alias for {manpage}`sphinxgrep(1)`. It
forwards all subcommands, {file}`conf.py` exclusion rules, OS sandbox controls,
searchtools index queries, feature-gated `docindexrs` queries, and `--save`
directive generation to {program}`sphinxgrep`.

This manual page is installed in section `1rs` so it never collides with the
system `sg(1)` group-execution utility.

## Options

```{program} sg
```

````{option} -c <path>, --conf <path>
Select Sphinx {file}`conf.py`. See {manpage}`sphinxgrep(1)` for all options.
````

````{option} --sandbox <mode>, --no-sandbox
Control default subprocess sandboxing (`auto`, `mxc`, `ai-sandbox`, `off`).
````

````{option} --search-index, --index <path>
Query {file}`searchindex.js` or {file}`searchindex.json` if present.
````

````{option} --docindex, --docindex-path <path>
Query {file}`_static/docindex.json` when compiled with `docindex-search`.
````

````{option} --save <rst_file>
Emit a `.. sphinxgrep::` directive block with grid table preview rows.
````

## See Also

{manpage}`sphinxgrep(1)`, {manpage}`sphinx-outline-rs(1)`, {doc}`cli`
