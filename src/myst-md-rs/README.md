# myst-md-rs

Rust port of [MyST-Parser](https://github.com/executablebooks/MyST-Parser),
built on top of [pulldown-cmark](https://github.com/raphlinus/pulldown-cmark).

## Objectives

- Port MyST Markdown to Rust as `myst-md-rs`.
- Reuse `pulldown-cmark` for CommonMark/GFM core; layer MyST extensions on top.
- Provide HTML rendering plus a native doctree bridge to `docutilsrs` /
  `sphinxdocrs`.
- Expose a Python module mirroring the `pygmentsrs` / `docutilsrs` pattern so
  upstream `myst_parser` can dispatch to the Rust path when available.

## Status — Phase 0 + W6 partial

Implemented:

- CommonMark + GFM tables/strikethrough/tasklists/footnotes via `pulldown-cmark`.
- YAML front matter (`---` fences at top of document) extracted into a struct.
- MyST inline roles: `` {role}`content` `` rendered as `<span class="myst-role" data-role="…">…</span>`.
- MyST inline math: `$…$` (single line) rendered as `<span class="math">…</span>`.
- MyST block math: `$$…$$` rendered as `<div class="math">…</div>`.
- Colon fences: `:::name … :::` rewritten to fenced code with info string
  `{name}` and rendered as `<div class="myst-directive" data-name="…">…</div>`.
- Native `parse_to_doctree(source, source_path, options)` lowering for sections,
  inline markup, links, images, lists, tables, definition lists, directives,
  roles, math, simple substitutions, relative includes, eval-rst, source
  metadata, and source-line tracking.
- YAML-backed directive option parsing with quoted/multiline scalars, block
  scalars, comments, and typed option coercion.
- Sphinx integration through `source_suffix = {'.md': 'myst'}` with persisted
  doctree output and native HTML writing.

Pending (later phases): full directive registry/argument validation, field
lists, recursive substitution diagnostics, include options/errors, table
spans, dollarmath label support, reporter warning nodes, full upstream
doctree XML parity, and Python plugin fallback.

## Layout

```
src/myst-md-rs/
├── Cargo.toml
├── pyproject.toml
├── src/
│   ├── lib.rs        # public surface + Python module
│   ├── frontmatter.rs
│   ├── preprocess.rs # colon fence + dollar math → cmark-friendly source
│   ├── render.rs     # event-stream HTML renderer with MyST hooks
│   ├── doctree.rs    # Markdown → docutilsrs doctree bridge
│   └── role.rs       # inline role detection
└── tests/
    └── snapshot.rs
```


### `myst_md_rs` Parser Options

`myst_md_rs` parses MyST Markdown
and supports the same CLI options as the `rst2*-rs` programs. 

`myst_md_rs::DoctreeOptions` exposes the same parser-safety
and include-path options as `docutilsrs::ParserOptions` and converts directly
from `&docutilsrs::ParserOptions`:

````{code-block} rust
let options = myst_md_rs::DoctreeOptions {
    file_insertion_enabled: false,
    raw_enabled: false,
    root_prefix: None,
    source_root: Some("/path/to/project".into()),
    include_outside_srcroot_patterns: vec!["../README.md".into()],
    ..Default::default()
};

// Or inherit the same options from `docutilsrs::ParserOptions`:
let parser_opts = common_options.parser_options();
let myst_opts = myst_md_rs::DoctreeOptions::from(&parser_opts);
````

`file_insertion_enabled` controls MyST `{include}` and delegated RST file
insertion. (default: true)

`raw_enabled` controls raw HTML, MyST `{raw}`, and delegated RST
`.. raw::`. (default: )`true`.

`root_prefix` is prepended when an included
path starts with `/`.

`source_root` is an optional directory that confines MyST
include paths (default `None`),

`include_outside_srcroot_patterns` lists
glob exceptions relative to `source_root`.
For example, set `include_outside_srcroot_patterns = ["../README.md"]` to allow only `./README.md` to be read by when `srcroot = "./docs"`.

For Python and Sphinx callers, `myst_md_rs` also retains upstream `MyST-Parser`
configuration (`MdParserConfig` fields / `myst_*` settings in `conf.py` or
`settings_overrides`, and file-level YAML `myst:` topmatter) via
`DoctreeOptions::apply_python_config_entry` and the `settings_overrides`
argument on `myst_md_rs.render_html`, `myst_md_rs.parse_to_html`,
`myst_md_rs.parse_to_pseudoxml`, and `myst_md_rs.parse_to_xml`.


## Citation

Suggested citation for the original MyST-Parser project:

```bibtex
@software{myst_parser,
  title = {MyST-Parser},
  url = {https://github.com/executablebooks/MyST-Parser},
  note = {Software license: MIT. Reference implementation of MyST Markdown in Python.}
}
```

Suggested citation for myst-md-rs:

```bibtex
@software{myst-md-rs,
  author = {Wes Turner and contributors},
  title = {myst-md-rs: a Rust port of MyST-Parser},
  year = {2026},
  url = {https://github.com/westurner/dsport/tree/main/src/myst-md-rs},
  note = {Software license: MIT.}
}
```

## License

MIT (same as MyST-Parser)

See [LICENSE.pygments](../../LICENSE.MyST-Parser) for details.