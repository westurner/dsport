# Sphinxdocrs

Sphinxdocrs is the Rust implementation of the Sphinx documentation toolchain
in this workspace. These docs describe the Rust component, its current
capabilities, and how its behavior relates to upstream Sphinx. They will grow
alongside the port; a listed topic is not a claim of complete feature parity.

## Get started

This section follows the structure of the upstream Sphinx
[getting-started guide](https://www.sphinx-doc.org/en/master/). Planned topics:

- Installing and building Sphinxdocrs from this workspace.
- Creating and building a documentation project with `sphinx-quickstart-rs`
  and `sphinx-build-rs`.
- A tutorial covering source files, navigation, extensions, and output.

## User guide

The user guide will explain the supported build workflow and configuration,
including:

- Project configuration, source formats, and MyST Markdown.
- Builders, domains, roles, directives, references, and extensions.
- Development workflows and LaTeX output.

## Community guide

This section will cover how to report issues, contribute changes, and
understand compatibility differences from upstream Sphinx. It will include
contribution guidance, support resources, frequently asked questions, and
release information as those materials are established.

## Reference guide

The reference will document command-line tools, configuration values,
extensions, markup, glossary terms, examples, and changes. Reference pages
will distinguish implemented behavior from planned or Python-bridged behavior.

## Package references

The existing package overview, bibliography extension notes, and bibliography
remain available here:

```{eval-rst}
.. toctree::
   :maxdepth: 2
   :caption: Package documentation

   cli
   latex
   api
   libraries
   sphinxdocrs-bibtex
   bibliography
```

See the component documentation roadmap in `src/COMPONENT-DOCS-PLAN.md` for the
planned page structure and order of work.
