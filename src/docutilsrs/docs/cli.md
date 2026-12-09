# Docutilsrs CLI Reference

Build these docs with the `sphinxdocrs` Makefile builder:

```console
make -C src/docutilsrs/docs html
```

## Binaries

| Binary | Backend | Purpose |
| --- | --- | --- |
| `rst2html5-rs` | Native Rust (`docutilsrs::html5`) | Render RST to HTML5 |
| `rst2latex-rs` | Native Rust (`docutilsrs::latex`) | Render RST to LaTeX |
| `rst2man-rs` | Native Rust (`docutilsrs::manpage`) | Render RST to man pages |
| `rst2odt-rs` | Native Rust (`docutilsrs::odt`) | Render RST to OpenDocument Text `.odt` |
| `rst2pseudoxml-rs` | Native Rust (`docutilsrs::pseudo_xml`) | Render RST to Docutils pseudo-XML |
| `docutils-rs` | Python fallback (`docutils.__main__`) | Generic Docutils front end |
| `rst2html-rs` | Python fallback (`docutils.core.rst2html`) | HTML4 front end |
| `rst2html4-rs` | Python fallback (`docutils.core.rst2html4`) | HTML4 front end |
| `rst2s5-rs` | Python fallback (`docutils.core.rst2s5`) | S5 slideshow front end |
| `rst2xetex-rs` | Python fallback (`docutils.core.rst2xetex`) | XeTeX front end |

## Usage

```text
<tool> [OPTIONS] [SOURCE] [DESTINATION]
```

| Option | Applies to | Description |
| --- | --- | --- |
| `-v, --verbose`, `-q, --quiet` | Native tools | Control diagnostic verbosity |
| `--py [PYTHON_BIN_PATH]` | Native tools | Delegate execution to Python Docutils |
| `--generate-completion <SHELL>` | Native tools | Emit shell completion script |
| `--input-encoding`, `--output-encoding`, `--halt`, `--report`, `--config`, `--no-doc-title` | Native tools | Standard Docutils common and writer options |
