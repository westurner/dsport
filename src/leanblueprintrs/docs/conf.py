project = 'leanblueprintrs'
copyright = '2026, DSport contributors'
author = 'DSport contributors'

extensions = []
exclude_patterns = ['_build', 'Thumbs.db', '.DS_Store']
source_suffix = {'.md': 'myst'}
html_theme = 'alabaster'

man_pages = [
    ('cli', 'leanblueprintrs-cli', 'Leanblueprint-rs CLI reference', [author], 1),
    ('leanblueprint-rs', 'leanblueprint-rs', 'Lean 4 blueprint builder in Rust', [author], 1),
]
