# Docutilsrs

Docutilsrs is the Rust port of Docutils in this workspace. Its documentation
will describe the Rust parser, document tree, writers, command-line tools, and
Python interoperability. The upstream Docutils documentation is the source for
the content organization; port-specific behavior and parity status will be
documented separately rather than assumed.

The upstream overview groups its material by audience and purpose. This
documentation will follow the same structure:

## Project fundamentals

Project overview, installation and usage, licensing, issue reporting, and
release information for users and contributors.

## Introductory and tutorial material

Guides for people using Docutils and reStructuredText, including front-end
tools, configuration, writers, editor support, and introductory syntax
material.

## Reference material

The document tree, reStructuredText syntax and semantics, directives, roles,
mathematics, and other stable interfaces.

## API reference

Library entry points, runtime settings, transforms, and the Rust/Python
interoperability surface.

## How-to guides

Task-oriented instructions for command-line tools, writers, internationalized
content, directives, roles, stylesheets, and secure use.

## Enhancement proposals

Design proposals and compatibility policies relevant to the Rust port, with
their status clearly marked.

## Development notes and plans

Architecture, testing, contribution policies, release procedures, and the
porting roadmap.

```{eval-rst}
.. toctree::
   :maxdepth: 2
   :caption: Package documentation

   cli
   latex
   api
```

For the detailed source-to-page mapping and implementation sequence, see
`src/COMPONENT-DOCS-PLAN.md`. The upstream structure is in
`src/docutils/docutils/docs/index.rst`.

