# jinja2-rs

## Synopsis

**jinja2-rs** &lt;*template_file*|`-`&gt; [`-D` *key=value* ...]

## Description

{program}`jinja2-rs` renders a Jinja2 template from {file}`<template_file>` or
stdin (`-`) using the native Rust `jinja2rs` engine.

See {manpage}`j2substrs(1)` for Ansible, Kubernetes, and Docker Compose variable
substitution workflows, and {doc}`cli` for the package overview.

## Options

```{program} jinja2-rs
```

````{option} -D <key=value>
Bind template context variable *key* to string *value* (repeatable).
````

## See Also

{manpage}`j2substrs(1)`, {doc}`cli`
