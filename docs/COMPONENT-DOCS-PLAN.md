# DSport component documentation plan

This plan tracks documentation for the Rust components under `src/`. The
upstream projects provide the content structure; the new pages should explain
the Rust implementations, supported workflows, and compatibility status
without implying parity that has not been verified.

## Documentation principles

- Write new component documentation in MyST Markdown.
- Use the upstream documentation hierarchy as an information-architecture
  guide, not as a mandate to copy every upstream page.
- Prioritize accurate, useful guidance for implemented Rust behavior; label
  partial, bridged, and planned behavior explicitly.
- Keep examples runnable and validate them with the relevant Rust CLI or test
  command.
- Add page links to each component's toctree as pages are created.

## Sphinxdocrs

**Source structure:** [Sphinx documentation index](sphinx/doc/index.rst) and
[glossary](sphinx/doc/glossary.rst).

**Current entry point:** [Sphinxdocrs docs index](sphinxdocrs/docs/index.md).
The existing package overview and bibliography pages remain in place. The
configuration now maps `.md` to MyST and `.rst` to reStructuredText.

Planned sections, following the upstream index:

1. **Get started:** installation, `sphinx-quickstart-rs`, first build, and a
   short project tutorial.
2. **User guide:** configuration, source formats, builders, markup,
   cross-references, extensions, development workflows, and LaTeX output.
3. **Community guide:** support, contribution and release process, FAQ, and
   project authorship.
4. **Reference guide:** CLI tools, configuration, extensions, reStructuredText,
   glossary, changes, and examples.

Create these as focused pages and sub-indexes, then link them from the
MyST landing page. Use upstream Sphinx material for terminology and scope;
document Rust-specific behavior and gaps in each topic.

## Docutilsrs

**Source structure:** [Docutils documentation overview](docutils/docutils/docs/index.rst),
with source material in `docutils/docutils/docs/{user,ref,api,howto,eps,dev,peps}`.

**Current entry point:** [Docutilsrs docs index](docutilsrs/docs/index.md),
bootstrapped with `sphinx-quickstart-rs`. The project configuration maps `.md`
to MyST.

Planned sections, following the upstream overview:

1. **Project fundamentals:** component overview, installation and usage,
   licensing, issue reporting, and releases.
2. **Introductory and tutorial material:** front-end tools, configuration,
   writers, editor support, and reStructuredText primers and examples.
3. **Reference material:** document tree, reStructuredText syntax, directives,
   roles, mathematics, and stable formats.
4. **API reference:** publisher/library entry points, runtime settings,
   transforms, and Python interoperability.
5. **How-to guides:** CLI development, writers and stylesheets,
   internationalization, directives, roles, and secure usage.
6. **Enhancement proposals:** design and compatibility proposals with their
   implementation status.
7. **Development notes and plans:** architecture, testing, policies,
   contribution, release, and porting notes.

Add pages by audience and subsystem, retaining useful source groupings while
removing obsolete Python-only instructions or clearly identifying them as
upstream references. Cover the Rust doctree and parser before writer-specific
details.

## Pygmentsrs

**Current source overview:** [Pygmentsrs README](pygmentsrs/README.md), with
additional compatibility and port-inventory documents in the component.

Plan a MyST documentation tree covering:

1. **Get started:** install, feature flags, native Rust quick start, and
   `pygmentize-rs`.
2. **User guide:** lexer and formatter selection, output options, and
   integrations with Docutilsrs and Sphinxdocrs.
3. **Reference:** lexer and formatter registries, Python bridge behavior,
   feature-gated rendering, and compatibility details.
4. **Contributing:** lexer generation, native lexer criteria, parity tests,
   and how to add or update formatter support.

Keep the existing detailed lexer/formatter inventories and compatibility
decisions authoritative; link them from the new docs rather than duplicating
large generated tables.

## Implementation order and validation

1. **Done — landing pages:** add MyST entry points for Sphinxdocrs and
   Docutilsrs, configure their source suffixes, and record this cross-component
   plan.
2. **Next — Sphinxdocrs guides:** add getting-started material, then user and
   community guides, followed by the reference pages and glossary.
3. **Then — Docutilsrs guides:** document the parser and doctree first, then
   CLI/writers, APIs, how-tos, and development material.
4. **Then — Pygmentsrs guides:** add the usage and integration guide, followed
   by registry/reference and contribution guidance.
5. **Ongoing — parity and maintenance:** label each page as verified, partial,
   or planned where applicable; update examples and compatibility notes when
   the Rust implementation changes.

For the Sphinxdocrs and Docutilsrs landing pages, run their native HTML
builders from the respective `docs/` directories. For future behavior claims,
run the component's focused tests and parity tests where available. Pygmentsrs
examples should be checked against its Rust tests and documented feature
configuration.
