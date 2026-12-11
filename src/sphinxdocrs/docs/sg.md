# sg

{program}`sg` is the short command-line alias for {manpage}`sphinxgrep(1)`. It
forwards all subcommands, {file}`conf.py` exclusion rules, OS sandbox controls,
searchtools index queries, feature-gated `docindexrs` queries, and `--save`
directive generation to {program}`sphinxgrep`.

This manual page is installed in section `7` (`sg(7)`) so it never collides with
the `shadow-utils` `sg(1)` group-execution utility.

```{include} sphinxgrep.md
:start-after: # sphinxgrep
```
