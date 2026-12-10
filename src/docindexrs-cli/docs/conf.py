project = 'docindexrs-cli'
copyright = '2026, DSport contributors'
author = 'DSport contributors'

extensions = []
exclude_patterns = ['_build', 'Thumbs.db', '.DS_Store']
source_suffix = {'.md': 'myst'}
html_theme = 'alabaster'

man_pages = [
    ('cli', 'docindexrs-cli', 'Docindexrs CLI reference', [author], 1),
    ('docindex', 'docindex', 'Index and search documentation artifacts', [author], 1),
]
