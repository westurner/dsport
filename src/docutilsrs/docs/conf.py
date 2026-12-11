# Configuration file for the Sphinx documentation builder.
#
# For the full list of built-in configuration values, see the documentation:
# https://www.sphinx-doc.org/en/master/usage/configuration.html

# -- Project information -----------------------------------------------------
# https://www.sphinx-doc.org/en/master/usage/configuration.html#project-information

project = 'Docutilsrs'
copyright = '2026, DSport contributors'
author = 'DSport contributors'

version = '0.1.0'
release = '0.1.0'

# -- General configuration ---------------------------------------------------
# https://www.sphinx-doc.org/en/master/usage/configuration.html#general-configuration

extensions = ['sphinx.ext.autodoc', 'sphinx.ext.viewcode']

templates_path = ['_templates']
exclude_patterns = ['_build', 'Thumbs.db', '.DS_Store']

source_suffix = {
    '.md': 'myst',
}


# -- Options for HTML output -------------------------------------------------
# https://www.sphinx-doc.org/en/master/usage/configuration.html#options-for-html-output

html_theme = 'alabaster'
html_static_path = ['_static']

man_pages = [
    ('cli', 'docutilsrs-cli', 'Docutilsrs command-line tools', [author], 1),
    ('docutils-rs', 'docutils-rs', 'Generic Docutils CLI frontend', [author], 1),
    ('rst2html-rs', 'rst2html-rs', 'Convert reStructuredText to HTML4', [author], 1),
    ('rst2html4-rs', 'rst2html4-rs', 'Convert reStructuredText to XHTML/HTML4', [author], 1),
    ('rst2html5-rs', 'rst2html5-rs', 'Convert reStructuredText to HTML5', [author], 1),
    ('rst2latex-rs', 'rst2latex-rs', 'Convert reStructuredText to LaTeX', [author], 1),
    ('rst2man-rs', 'rst2man-rs', 'Convert reStructuredText to man pages', [author], 1),
    ('rst2odt-rs', 'rst2odt-rs', 'Convert reStructuredText to OpenDocument Text', [author], 1),
    ('rst2pseudoxml-rs', 'rst2pseudoxml-rs', 'Convert reStructuredText to pseudo-XML', [author], 1),
    ('rst2s5-rs', 'rst2s5-rs', 'Convert reStructuredText to S5 slides', [author], 1),
    ('rst2xetex-rs', 'rst2xetex-rs', 'Convert reStructuredText to XeTeX', [author], 1),
]

