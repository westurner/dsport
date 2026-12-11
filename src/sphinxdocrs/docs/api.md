# Sphinxdocrs & Cross-Crate Autodoc Reference

This page uses `.. rust:module::` autodoc directives with `sphinx.ext.viewcode`
to document the Rust source modules backing LaTeX, MyST, and RST parsing,
include tracking, and HTML/manpage rendering.

## `docutilsrs::latex_ast`

```{eval-rst}
.. rust:module:: docutilsrs::latex_ast
   :source: ../../docutilsrs/src/latex_ast.rs
```

## `myst_md_rs::doctree`

```{eval-rst}
.. rust:module:: myst_md_rs::doctree
   :source: ../../myst-md-rs/src/doctree.rs
```

## `sphinxdocrs::autodoc`

```{eval-rst}
.. rust:module:: sphinxdocrs::autodoc
   :source: ../src/autodoc.rs
```

## `sphinxdocrs::domains::source_domain`

```{eval-rst}
.. rust:module:: sphinxdocrs::domains::source_domain
   :source: ../src/domains/source_domain.rs
```

## See Also

{doc}`latex`, {doc}`cli`, {manpage}`sphinx-autodoc-rs(1)`
