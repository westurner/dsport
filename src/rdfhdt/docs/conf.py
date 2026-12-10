project = 'rdfhdt'
copyright = '2026, DSport contributors'
author = 'DSport contributors'

extensions = []
exclude_patterns = ['_build', 'Thumbs.db', '.DS_Store']
source_suffix = {'.md': 'myst'}
html_theme = 'alabaster'

man_pages = [
    ('cli', 'rdfhdt-cli', 'RDFHDT CLI reference', [author], 1),
    ('rdfhdt', 'rdfhdt', 'Convert RDF formats and compressed HDT/HDTQ artifacts', [author], 1),
]
