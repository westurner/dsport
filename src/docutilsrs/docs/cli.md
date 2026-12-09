# Docutilsrs Command-Line Tools

`docutilsrs` builds standalone Docutils-compatible command-line tools for
converting reStructuredText documents.

## Native Rust Front Ends

Each native tool accepts a standalone reStructuredText source file and writes
output to a destination path or stdout:

- `rst2html5-rs`: convert RST to HTML5 (`docutilsrs::html5`)
- `rst2latex-rs`: convert RST to LaTeX (`docutilsrs::latex`)
- `rst2man-rs`: convert RST to troff/groff man pages (`docutilsrs::manpage`)
- `rst2odt-rs`: convert RST to OpenDocument Text `.odt` (`docutilsrs::odt`)
- `rst2pseudoxml-rs`: convert RST to Docutils pseudo-XML (`docutilsrs::pseudo_xml`)

Common invocation:

```text
<tool> [OPTIONS] [SOURCE] [DESTINATION]
```

Key options across native front ends:

- `-v, --verbose` / `-q, --quiet`
- `--py [PYTHON_BIN_PATH]`: delegate to Python Docutils instead of the Rust API
- `--generate-completion <SHELL>`: emit shell completions
- Standard Docutils common and writer-specific flags (`--output-encoding`,
  `--input-encoding`, `--halt`, `--report`, `--config`, `--no-doc-title`, etc.)

## Python-Bridged Front Ends

The following binaries currently forward arguments directly to Python
`docutils`:

- `docutils-rs` (`python -m docutils.__main__`)
- `rst2html-rs` (`docutils.core.rst2html`)
- `rst2html4-rs` (`docutils.core.rst2html4`)
- `rst2s5-rs` (`docutils.core.rst2s5`)
- `rst2xetex-rs` (`docutils.core.rst2xetex`)
