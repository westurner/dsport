# Jinja2rs Command-Line Tools

Build HTML or manpages with the `sphinxdocrs` Makefile builder:

```console
make -C src/jinja2rs/docs html
make -C src/jinja2rs/docs man
```

```{toctree}
:maxdepth: 1

jinja2-rs
j2substrs
```

`jinja2rs` provides two CLI binaries:

- {program}`jinja2-rs` ({manpage}`jinja2-rs(1)`): render a Jinja2 template file
  or `-` (stdin) with `-D key=value` context variables (see {doc}`jinja2-rs`).
- {program}`j2substrs` ({manpage}`j2substrs(1)`): variable substitution and
  template rendering across Jinja2, MiniJinja, Ansible, Kubernetes, and Docker
  Compose inputs (see {doc}`j2substrs`).
