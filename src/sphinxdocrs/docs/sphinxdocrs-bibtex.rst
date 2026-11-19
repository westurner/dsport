sphinxdocrs::extensions::bibtex BibTeX and CSL citations
==========================================================

``sphinxdocrs`` includes a native BibTeX extension for citation processing and
a co-installable Python Sphinx adapter. The Python module is named
``sphinxdocrs.bibtex`` to avoid a module collision with
``sphinxcontrib-bibtex``.

Enable the extension in ``conf.py`` and list one or more BibTeX files:

.. code-block:: python

   extensions = ["sphinxdocrs::extensions::bibtex"]
   bibtex_bibfiles = ["references.bib"]

For Python Sphinx, use the packaged adapter:

.. code-block:: python

   extensions = ["sphinxdocrs.bibtex"]
   bibtex_bibfiles = ["references.bib"]

Bibliography paths are resolved relative to the documentation source
directory; absolute paths are also accepted. Citation keys must match the IDs
in the configured BibTeX records.

The extension's citation formatting and bibliography exports require building
``sphinxdocrs`` with the ``csl-citeproc`` Cargo feature. For example:

.. code-block:: console

   sphinx-build-rs -b html docs _build/html

   # To (re)compile first:
   cargo run -p sphinxdocrs --features csl-citeproc --bin sphinx-build-rs -- -b html docs _build/html

Configuration
-------------

The Python adapter uses the Rust BibTeX parser and registers the citation roles
and bibliography directives, but currently renders a basic author/year/key
label rather than citeproc CSL output. Python footcite roles are inline
references, not native footnotes. Full Python/native CSL and footnote parity is
still tracked by H15g.

``bibtex_bibfiles``
   A list of BibTeX source paths. The default is an empty list.

``bibtex_csl_style``
   An optional path to a local CSL style XML file, relative to the source
   directory or absolute. When unset or empty, the built-in style is used.

``bibtex_include_uncited``
   If true, include records that are not cited anywhere in the project in
   generated bibliography lists. The default is false. The standalone exports
   described below include every record in the configured BibTeX files.

Citing records
--------------

Use the citation key as the role content. The ``:cite:`` and ``:cite:p:``
roles render parenthetical citations; ``:cite:t:`` renders a textual citation.
Separate multiple keys with commas:

.. code-block:: rst

   See :cite:t:`smith2024` for an overview.

   The result is consistent with earlier work :cite:p:`smith2024,jones2025`.

In the native Rust build, the ``:footcite:``, ``:footcite:p:``, and
``:footcite:t:`` roles create footnote references. Add a
``footbibliography`` directive to render their notes:

.. code-block:: rst

   See :footcite:t:`smith2024` for an overview.

   .. footbibliography::

In the Python adapter, ``footcite`` role names currently render inline
references; native footnote semantics are not implemented on that path yet.

In MyST Markdown, write roles with ``{role}`content`` syntax and directives
as fenced blocks:

.. code-block:: markdown

   See {cite:t}`smith2024` for an overview.

   The result is consistent with earlier work {cite:p}`smith2024,jones2025`.

   See {footcite:t}`smith2024` for an overview.

   ```{footbibliography}
   ```

Bibliography directives
-----------------------

Place ``bibliography`` where the formatted list of cited records should
appear:

.. code-block:: rst

   .. bibliography::

The equivalent MyST directive is:

.. code-block:: markdown

   ```{bibliography}
   ```

The ``bibliography`` directive currently supports the ``:all:`` option to
include uncited records in that bibliography. Other directive options,
including filtering and list selection, are not implemented yet. Bibliography
records are formatted with citeproc and the selected CSL style.

Incremental upserts
-------------------

BibTeX records are keyed by citation key. Each build reloads the configured
bibliography files; a changed file invalidates documents through SphinxDocRS's
environment dependency tracking. DocIndex uses ``bibtex:<key>`` as a stable
record ID, so a changed record replaces the prior record and a removed key is
removed from the next artifact. No persistent RDF store is used for these
records, so named graphs are not required for current upsert behavior. If
provider stores become persistent later, use one named graph per RDF source
and replace that source graph atomically.

Generated exports
-----------------

When the configured bibliography contains records, a successful build writes
two additional files to the output directory:

``bibliography.tex``
   A standalone LaTeX document containing a ``thebibliography`` list formatted
   with citeproc.

``bibliography.jsonld``
   A JSON-LD document with a Schema.org ``@graph`` describing the configured
   BibTeX records. DOI values are emitted as DOI URLs; records without a DOI or
   URL receive a ``urn:bibtex:`` identifier.

The names and output formats are currently fixed. No export files are written
when the configured bibliography is empty.