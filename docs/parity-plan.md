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
The semantic gate still fails: 131 pages have 99.79% visible-text overlap,
99.61% link overlap, and 99.60% heading/anchor overlap. `diffstat` shows
content differences in shared `_modules` pages rather than missing files.

The `LaTeXBuilder.name` autodoc anchor now expands to its fully qualified
Python attribute ID. The latest semantic report no longer lists it as a
missing link or heading anchor. Module section IDs now preserve explicit
labels, honor `:no-index:`, and include nested API sections. JavaScript object
IDs preserve Sphinx's case-sensitive spelling, the viewcode index uses the
resolved theme, local glossary terms resolve to their same-page definitions,
and nested configuration headings are retained. The Python-domain scan also
preserves Sphinx's qualified-class anchor behavior for `:no-index-entry:`
objects.

The Sphinx-compatible parser now represents Graphviz directives and
inheritance diagrams as extension nodes for the builder. Generic Docutils
parsing retains its previous placeholder output for these directives.

The `:command:` role now emits Sphinx-compatible `<strong class="command">`
markup, covered by a focused writer test. The local `contents` directive now
consumes its options and renders nested section links with the requested
depth. RST domain object options are consumed, and toctree expansion now
reuses the theme's richer local-TOC extraction so described objects appear in
nested toctrees.

Nightly branch coverage for the full `sphinxdocrs` library is currently
75.35% (4,436/5,887 branches across all targets); the requested 100% target
is not yet met, with 1,451 uncovered branches. The latest run passed 1,240
library tests.

The C++ domain now registers template parameters against their owning
declaration, allowing concept parameter references such as `:cpp:expr:\`It\``
to resolve to the concept anchor. The parser also avoids interpreting C++
template angle brackets as explicit-title cross-reference syntax. C++
`cpp:alias` directives now expand registered overloads into linked signature
entries, including namespace-qualified overload names; the alias-related
missing links no longer appear in the semantic report. Plain angle-bracket
email addresses now become `mailto:` links, and the HTML builder applies
Sphinx's default email cloaking; the email destination mismatch is also gone.
Separate Python `:type:` and `:rtype:` fields now merge into parameter and
return-type output with Python-domain cross-references, closing the `int`
link gap on the Python-domain page. Python-domain cross-references now also
resolve exact object names independently of role type, matching Sphinx's
non-refspecific behavior without fuzzy cross-type suffix matches.

The `otherdocs-sphinx` recipes now pass `-E` to both builders so they reread
all documents and cannot compare output from stale doctrees.
Intersphinx now resolves project-prefixed standard labels, RST role markup
after a hyphen is parsed, and literal glossary examples no longer register
phantom local terms. Nested directive-option targets are also indexed under
their owning directive, closing the corresponding role-link gaps. Bare
Python `data` directives and continuation aliases now honor the configured
primary domain, including `currentmodule:: None`. Python object descriptions
also emit Sphinx-compatible signature-anchor classes.
Bare HTTP(S)/FTP URLs and escaped angle-bracket named targets now retain their
external destinations. Previous/next theme navigation deduplicates documents
in the same traversal order as Sphinx. The general index now includes
standard-domain command-line options and configuration-value pairs in both
term directions, linked to their registered anchors; generated entries from
Python/C/C++/RST objects remain incomplete. C object-description signatures
now resolve type tokens against local and intersphinx C-domain inventories.
C cross-references can omit anonymous-member scopes, and C
`namespace-push`/`namespace-pop` directives now update scope without appearing
as rendered objects. C `alias` directives now expand registered declarations
into linked signatures, preferring declarations in the current C namespace;
the C-alias link gap is no longer present in the semantic report. All 24
focused C/C++ domain tests pass. C++ signature type references now link
template parameters to their owning concept, and template-introduction
function parameters and partial-specialization parameters link back to their
declarations. All 24 focused C/C++ domain tests pass.

Glossary definitions now have term permalinks, and `:term:` targets collapse
line-wrapped whitespace before resolution. Figure images link to their copied
image resources. Wrapped hyperlink-target URIs are concatenated, and bare URLs
retain balanced parentheses. Intersphinx resolution now honors project names
for document and label references, applies case-insensitive matching to
standard labels, and follows Python object-role types; Python module lookups
stay exact unless explicitly relative. Python attribute string defaults are
no longer parsed as type-alias signatures, avoiding false module links.
Python `:raises:` fields are grouped under a `Raises:` label with exception
cross-references, closing the `ValueError` and `TypeError` link gaps in the
latest semantic report. Intersphinx resolution now maps standard keywords
through label entries and options through `std:cmdoption`, closing the
`type` and `-v` link gaps. Explicit labels immediately preceding overlined
section titles now resolve by their displayed title, closing the autosummary
page's cross-reference to the templating guide.

## Next steps

1. Use the latest semantic diff to fix remaining external/internal link
   mismatches, extra Rust-only anchors, and visible-text gaps in domain/API
   pages.
2. Resolve remaining autodoc/viewcode content differences and address the
   remaining untested branches in `sphinxdocrs`.
3. Rerun all-target branch coverage and add tests until it reaches 100%.
4. Rerun `make otherdocs-sphinx`; keep the semantic thresholds at 100% and
   treat a nonzero parity result as incomplete.

The targeted asset-directory file coverage is complete. Full output parity is
not complete until the remaining semantic differences are resolved.
