project = 'jinja2rs'
copyright = '2026, DSport contributors'
author = 'DSport contributors'

extensions = []
exclude_patterns = ['_build', 'Thumbs.db', '.DS_Store']
source_suffix = {'.md': 'myst'}
html_theme = 'alabaster'

man_pages = [
    ('cli', 'jinja2-rs', 'Jinja2 template renderer in Rust', [author], 1),
    ('cli', 'j2substrs', 'Jinja2/Ansible/Kubernetes/Compose variable substitution tool', [author], 1),
]
