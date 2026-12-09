# Docutilsrs CLI Reference

Build HTML or manpages with the `sphinxdocrs` Makefile builder:

```console
make -C src/docutilsrs/docs html
make -C src/docutilsrs/docs man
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
| `-v, --verbose`, `-q, --quiet`, `-V` | Native tools | Control diagnostic verbosity and print version |
| `--py [PYTHON_BIN_PATH]` | Native tools | Delegate execution to Python Docutils |
| `--generate-completion <SHELL>` | Native tools | Emit shell completion script |
| `--input-encoding`, `--output-encoding`, `--error-encoding`, `--halt`, `--report`, `--exit-status`, `--strict`, `--config`, `--output`, `--output-path`, `--title`, `--language`, `--smart-quotes`, `--syntax-highlight`, `--no-doc-title`, `--no-doc-info`, `--no-raw`, `--no-file-insertion`, `--strip-comments`, `--tab-width` | Common (`rst2*-rs`) | Standard Docutils parser, validation, and output options |
| `--attribution`, `--cloak-email-addresses`, `--compact-lists` / `--no-compact-lists`, `--compact-field-lists` / `--no-compact-field-lists`, `--embed-stylesheet`, `--link-stylesheet`, `--footnote-references`, `--image-loading`, `--initial-header-level`, `--math-output`, `--section-self-link` / `--no-section-self-link`, `--stylesheet`, `--stylesheet-dirs`, `--stylesheet-path`, `--table-style`, `--template`, `--xml-declaration` / `--no-xml-declaration` | `rst2html5-rs` | HTML5 writer options |
| `--documentclass`, `--documentoptions`, `--docutils-footnotes`, `--latex-footnotes`, `--latex-preamble`, `--use-bibtex`, `--use-latex-citations`, `--use-latex-docinfo`, `--use-latex-toc`, `--use-latex-abstract`, `--use-part-section`, `--font-encoding`, `--hyperlink-color`, `--hyperref-options`, `--literal-block-env`, `--compound-enumerators` / `--no-compound-enumerators`, `--stylesheet`, `--stylesheet-path`, `--template` | `rst2latex-rs` | LaTeX writer options |
| `--macro-references`, `--text-references` | `rst2man-rs` | Man-page reference rendering options |
| `--detailed` | `rst2pseudoxml-rs` | Emit detailed attribute trees in pseudo-XML |
| `--add-syntax-highlighting` | `rst2odt-rs` | Enable syntax highlighting in ODT output |
