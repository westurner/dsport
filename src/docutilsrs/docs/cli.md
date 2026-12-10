# Docutilsrs CLI Reference

Build HTML or manpages with the `sphinxdocrs` Makefile builder:

```console
make -C src/docutilsrs/docs html
make -C src/docutilsrs/docs man
```

```{toctree}
:maxdepth: 1

rst2html5-rs
rst2latex-rs
rst2man-rs
rst2odt-rs
rst2pseudoxml-rs
docutils-rs
rst2html-rs
rst2html4-rs
rst2s5-rs
rst2xetex-rs
```

## Binaries

| Binary | Backend | Manpage | Purpose |
| --- | --- | --- | --- |
| {program}`rst2html5-rs` | Native Rust (`docutilsrs::html5`) | {manpage}`rst2html5-rs(1)` | Render RST to HTML5 |
| {program}`rst2latex-rs` | Native Rust (`docutilsrs::latex`) | {manpage}`rst2latex-rs(1)` | Render RST to LaTeX |
| {program}`rst2man-rs` | Native Rust (`docutilsrs::manpage`) | {manpage}`rst2man-rs(1)` | Render RST to man pages |
| {program}`rst2odt-rs` | Native Rust (`docutilsrs::odt`) | {manpage}`rst2odt-rs(1)` | Render RST to OpenDocument Text {file}`.odt` |
| {program}`rst2pseudoxml-rs` | Native Rust (`docutilsrs::pseudo_xml`) | {manpage}`rst2pseudoxml-rs(1)` | Render RST to Docutils pseudo-XML |
| {program}`docutils-rs` | Python fallback (`docutils.__main__`) | {manpage}`docutils-rs(1)` | Generic Docutils front end |
| {program}`rst2html-rs` | Python fallback (`docutils.core.rst2html`) | {manpage}`rst2html-rs(1)` | HTML4 front end |
| {program}`rst2html4-rs` | Python fallback (`docutils.core.rst2html4`) | {manpage}`rst2html4-rs(1)` | HTML4 front end |
| {program}`rst2s5-rs` | Python fallback (`docutils.core.rst2s5`) | {manpage}`rst2s5-rs(1)` | S5 slideshow front end |
| {program}`rst2xetex-rs` | Python fallback (`docutils.core.rst2xetex`) | {manpage}`rst2xetex-rs(1)` | XeTeX front end |

See each per-program manual page above for complete `{program}` / `{option}`
documentation.

