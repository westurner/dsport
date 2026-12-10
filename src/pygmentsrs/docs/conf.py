project = 'pygmentsrs'
copyright = '2026, DSport contributors'
author = 'DSport contributors'

extensions = []
exclude_patterns = ['_build', 'Thumbs.db', '.DS_Store']
source_suffix = {'.md': 'myst'}
html_theme = 'alabaster'

man_pages = [
    ('cli', 'pygmentsrs-cli', 'Pygmentsrs CLI reference', [author], 1),
    ('pygmentize-rs', 'pygmentize-rs', 'Rust Pygments CLI frontend', [author], 1),
]
