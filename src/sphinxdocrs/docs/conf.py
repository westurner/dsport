# Configuration file for the Sphinx documentation builder.
#
# For the full list of built-in configuration values, see the documentation:
# https://www.sphinx-doc.org/en/master/usage/configuration.html
import os

# -- Project information -----------------------------------------------------
# https://www.sphinx-doc.org/en/master/usage/configuration.html#project-information

project = 'Sphinxdocrs'
copyright = '2026, Wes Turner'
author = 'Wes Turner'

version = '0.1.0'
release = '0.1.0'

# -- General configuration ---------------------------------------------------
# https://www.sphinx-doc.org/en/master/usage/configuration.html#general-configuration

extensions = ['sphinx.ext.autodoc', 'sphinx.ext.viewcode']
if str.lower(os.environ.get('SPHINXDOCRS_BIBTEX','')) not in ('0', 'false'):
    extensions.append('sphinxdocrs::extensions::bibtex')

source_suffix = {
    '.rst': 'restructuredtext',
    '.md': 'myst',
}

bibtex_bibfiles = ['references.bib']

templates_path = ['_templates']
exclude_patterns = ['_build', 'lsp-rust-report', 'Thumbs.db', '.DS_Store']



# -- Options for HTML output -------------------------------------------------
# https://www.sphinx-doc.org/en/master/usage/configuration.html#options-for-html-output

html_theme = 'alabaster'
html_static_path = ['_static']

man_pages = [
    ('cli', 'sphinxdocrs-cli', 'Sphinxdocrs command-line tools', [author], 1),
    ('sphinx-build-rs', 'sphinx-build-rs', 'Sphinx documentation builder', [author], 1),
    ('sphinx-outline-rs', 'sphinx-outline-rs', 'Sphinx graph outline and index search tool', [author], 1),
    ('sphinxgrep', 'sphinxgrep', 'Conf-aware Sphinx search runner', [author], 1),
    ('sg', 'sg', 'Short alias for sphinxgrep', [author], 7),
    ('sphinx-quickstart-rs', 'sphinx-quickstart-rs', 'Sphinx project quickstart scaffolder', [author], 1),
    ('sphinx-apidoc-rs', 'sphinx-apidoc-rs', 'Sphinx API stub generator', [author], 1),
    ('sphinx-autodoc-rs', 'sphinx-autodoc-rs', 'Rust and Lean 4 source autodoc renderer', [author], 1),
    ('sphinx-autogen-rs', 'sphinx-autogen-rs', 'Sphinx autosummary stub generator', [author], 1),
    ('sphinx-errors-rs', 'sphinx-errors-rs', 'Sphinx SQLite diagnostics reviewer', [author], 1),
    ('sphinx-source-status', 'sphinx-source-status', 'Source-documentation parity and LSP tool', [author], 1),
]


