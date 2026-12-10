project = 'jinja2rs'
copyright = '2026, DSport contributors'
author = 'DSport contributors'

extensions = []
exclude_patterns = ['_build', 'Thumbs.db', '.DS_Store']
source_suffix = {'.md': 'myst'}
html_theme = 'alabaster'

man_pages = [
    ('cli', 'jinja2rs-cli', 'Jinja2rs CLI reference', [author], 1),
    ('jinja2-rs', 'jinja2-rs', 'Jinja2 template renderer in Rust', [author], 1),
    ('j2substrs', 'j2substrs', 'Jinja2/Ansible/Kubernetes/Compose variable substitution tool', [author], 1),
]
