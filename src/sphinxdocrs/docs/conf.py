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

if str.lower(os.environ.get('SPHINXDOCRS_BIBTEX','')) not in ('0', 'false'):
    extensions = ['sphinxdocrs::extensions::bibtex']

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
    ('cli', 'sphinx-build-rs', 'Sphinx documentation builder', [author], 1),
    ('cli', 'sphinx-outline-rs', 'Sphinx graph outline and index search tool', [author], 1),
    ('cli', 'sphinxgrep', 'Conf-aware Sphinx search runner', [author], 1),
    ('cli', 'sg', 'Short alias for sphinxgrep', [author], '1rs'),
]


