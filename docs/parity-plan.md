# Sphinx HTML Output Parity Plan

## Goal

Bring the `sphinxdocrs` HTML build closer to upstream Sphinx output parity,
starting with files under `_downloads`, `_static`, `_images`, and `_modules`.

## First-pass progress

- The text diffstat target now writes `otherdocs-sphinx-py-rs-text.diffstat`.
- The Sphinx parity recipe disables WebMCP, uses the configured virtualenv for
  any required pre-clean, and propagates semantic-gate failures to `make`.
- Rust output now copies `:download:` targets into their Sphinx-hashed paths
  and emits the HTML download link attribute.
- Rust output now generates byte-identical OpenSearch XML when configured.
- Image substitution directives and supported-extension wildcard image paths
  are expanded and copied into `_images`.
- Focused Rust tests cover download copying, OpenSearch output, substitution
  images, and wildcard image selection.

## Latest measured residuals

The latest `make otherdocs-sphinx` run rebuilt both trees and confirmed
matching file inventories in `_downloads`, `_static`, `_images`, and `_modules`.
The semantic gate still fails: 131 pages have 99.69% visible-text overlap,
98.77% link overlap, and 98.66% heading/anchor overlap. `diffstat` shows
content differences in shared `_modules` pages rather than missing files.

The Sphinx-compatible parser now represents Graphviz directives and
inheritance diagrams as extension nodes for the builder. Generic Docutils
parsing retains its previous placeholder output for these directives.

The `:command:` role now emits Sphinx-compatible `<strong class="command">`
markup, covered by a focused writer test. The local `contents` directive now
consumes its options and renders nested section links with the requested
depth. RST domain object options are consumed, and toctree expansion now
reuses the theme's richer local-TOC extraction so described objects appear in
nested toctrees.

## Next steps

1. Fix remaining autodoc/viewcode differences, starting with the
   `LaTeXBuilder.name` anchor and content gaps in generated `_modules` pages.
2. Use the latest semantic diff to address the remaining text, link, and
   heading/anchor mismatches across domain and API pages.
3. Rerun focused tests and `make otherdocs-sphinx`; keep the semantic
   thresholds at 100% and treat a nonzero parity result as incomplete.

The targeted asset-directory file coverage is complete. Full output parity is
not complete until the remaining semantic differences are resolved.
