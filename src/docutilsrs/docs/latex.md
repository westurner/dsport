# LaTeX Support in Docutilsrs

`docutilsrs` supports LaTeX in three roles:

1. **LaTeX2e writer** ({program}`rst2latex-rs` / `docutilsrs::latex`): converts
   Docutils document trees into LaTeX2e documents.
2. **LaTeX input parser** (`docutilsrs::latex_ast`): parses `.tex` and `.latex`
   sources into a typed AST (`LatexDocumentAst`) and lowers them into a
   `docutilsrs::Doctree` alongside `.rst` and MyST `.md` inputs.
3. **PDF compilation & preflight** (`docutilsrs::pdf`): invokes `latexmk`,
   `ratex`, or `tectonic`, with RaTeX package/macro preflight inspection.

See {manpage}`rst2latex-rs(1)` and {manpage}`rst2xetex-rs(1)` for full CLI
option references.

## Roles and Directives in `docutilsrs` Docs

`src/docutilsrs/docs/latex.md` is authored in **MyST Markdown** (`.md` mapped to
`'myst'` in {file}`conf.py`) and built with {program}`sphinx-build-rs`.

### Roles

MyST inline roles use `` {name}`content` `` or `` {name}`Display Label <target>` ``:

- **Math:** `` {math}`a^2 + b^2 = c^2` `` (or `$...$`) lowers to
  `NodeKind::Math`.
- **CLI & Doc References:** `{program}`, `{option}`, `{manpage}`, `{file}`,
  and `{doc}` (for example `` {doc}`api` `` or `` {manpage}`rst2latex-rs(1)` ``).
- **Rust Autodoc Roles:** `` {rust:struct}`docutilsrs::latex_ast::LatexDocumentAst` ``
  and `` {rust:func}`docutilsrs::latex_ast::parse_tex_to_doctree_with_dependencies` ``
  resolve against the `.. rust:module::` declarations in {doc}`api`
  (with `sphinx.ext.autodoc` and `sphinx.ext.viewcode` enabled in {file}`conf.py`).
- **`view source` Anchors & Line-Sequences:** `` {source}`path#Lstart-Lend` ``
  or `` {source}`Label <path#symbol_anchor>` `` resolves to a line-numbered,
  syntax-highlighted HTML page under `_sources/<path>.html` with `#L{n}`,
  `#L{start}-L{end}`, and symbol anchors.

### Directives

MyST fenced directives use ```` ```{name} argument ```` (or `:::{name}` colon
fences):

- **File Inclusion (`{include}`):** embeds `.tex` or code snippets with
  `:literal:` or `:code: latex` and optional `:start-line:` / `:end-line:` /
  `:start-after:` / `:end-before:` bounds.
- **RST Bridge (`{eval-rst}`):** delegates RST-only directives (for example
  `.. raw:: latex`, `.. math::`, `.. toctree::`, and `.. rust:module::`)
  to `docutilsrs::parse_rst_for_sphinx`.
- **Standalone `docutilsrs` vs. `sphinxdocrs`:** standalone `docutilsrs`
  (`rst2latex-rs`, `rst2html5-rs`) lowers standard Docutils directives and roles
  into `Doctree` nodes, while cross-document roles (`{doc}`, `{rust:*}`,
  `{source}`) and `.. rust:module::` autodoc expansion are resolved by
  `sphinxdocrs`.

## Authoring LaTeX and Math in MyST Markdown

### Inline and Display Math

MyST inline math (`$...$` or `{math}` role) and dollar-delimited display math
(`$$...$$`) lower into `NodeKind::Math` and `NodeKind::MathBlock` nodes, which
`docutilsrs::latex` emits as `$...$` and `equation*` / `align*` LaTeX math
blocks, and `docutilsrs::html5` renders with RaTeX (or configured HTML math):

`````markdown
Euler's identity is $e^{i\pi} + 1 = 0$ (or {math}`a^2 + b^2 = c^2`).

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$
`````

### Highlighted LaTeX Code and Raw LaTeX Blocks

Use standard fenced `latex` / `tex` blocks for highlighted examples, or
`{eval-rst}` with `.. raw:: latex` for passthrough LaTeX emitted only by the
LaTeX writer:

`````markdown
```latex
\section{Orbits}
For $e \in [0, 1)$, the orbit is elliptical.
```

```{eval-rst}
.. raw:: latex

   \clearpage
   \appendix
```
`````

### Including `.tex` and Code Files from MyST

Use `{include}` with `:literal:` or `:code: latex` to embed a `.tex` file as a
verbatim or syntax-highlighted block without executing it as Markdown:

`````markdown
```{include} macros/print.tex
:code: latex
:start-line: 1
:end-line: 20
```
`````

## Parsing `.tex` / `.latex` Sources

`docutilsrs::latex_ast` parses standalone `.tex` and `.latex` files into
{rust:struct}`docutilsrs::latex_ast::LatexDocumentAst` and lowers them directly
into `Doctree` via {rust:func}`docutilsrs::latex_ast::parse_tex_file`,
{rust:func}`docutilsrs::latex_ast::parse_tex_str`,
{rust:func}`docutilsrs::latex_ast::parse_tex_to_doctree`, and
{rust:func}`docutilsrs::latex_ast::parse_tex_to_doctree_with_dependencies`
(see {doc}`api` and {source}`src/docutilsrs/src/latex_ast.rs#L234-L275`).

### YAML Frontmatter in `.tex` / `.latex`

`split_tex_frontmatter` extracts optional YAML frontmatter starting on line 1
using either plain `---` ... `---` (`...`) fences or TeX-commented `% ---` ...
`% ---` (`% ...`) fences (where `%` / `% ` is stripped from each line so
standalone TeX compilers still accept the file):

```latex
% ---
% title: An example paper in LaTeX
% author:
%   - Andy
%   - Bob
% date: 2026-12-11
% ---
\chapter{Core Theory}
```

Frontmatter `title`, `author`, and `date` populate `LatexMetadata` unless
overridden by `\title{...}`, `\author{...}`, or `\date{...}` in the document
body.

### LaTeX Sections, Environments, Toctree, and Inputs

Supported constructs include:

- **Document metadata:** `\title{...}`, `\author{...}`, `\date{...}`, YAML
  frontmatter (`---` or `% ---`), and arbitrary custom macros captured in
  `LatexMetadata::commands`.
- **Section hierarchy & labels:** `\chapter`, `\section`, `\subsection`,
  `\subsubsection`, and `\label{...}` attached to sections, environments, or
  inline targets.
- **Toctree environments:** `\begin{toctree}[maxdepth=2, caption=Chapters, hidden]...\end{toctree}`
  (or `:maxdepth:`, `:caption:`, `:hidden:` lines in the body) lowers to
  `NodeKind::Toctree` for Sphinx builders:

```latex
\begin{toctree}[maxdepth=2, caption=Chapters]
intro
Custom Title <chapters/orbits.tex>
\end{toctree}
```

- **Environments:** `\begin{verbatim}` / `\begin{lstlisting}` (lowered to
  `NodeKind::LiteralBlock`) and custom environments such as
  `\begin{definition}[Half-open interval e ∈ [0, 1)]` (with safe bracket
  balancing and `\label{...}` extraction).
- **Recursive inputs & literal listings:** `\input{...}` and `\include{...}`
  (with `.tex` extension fallback and cycle protection;
  {source}`src/docutilsrs/src/latex_ast.rs#L739-L780`), plus
  `\lstinputlisting[...]{...}`, `\VerbatimInput{...}`, and
  `\verbatiminput{...}`
  ({source}`src/docutilsrs/src/latex_ast.rs#L781-L826`), returned as
  {rust:struct}`docutilsrs::latex_ast::TexIncludedFile` and verified by
  {source}`parse_tex_to_doctree_records_input_include_and_literal_listing_dependencies <src/docutilsrs/src/latex_ast.rs#parse_tex_to_doctree_records_input_include_and_literal_listing_dependencies>`.

  These three literal-listing command names come from standard LaTeX packages
  rather than internal `docutilsrs` conventions: `\lstinputlisting` is from
  `listings` (paired with `\begin{lstlisting}`), `\VerbatimInput` is from
  `fancyvrb`, and `\verbatiminput` is from `verbatim` (historically mapped to
  `.. include::` with `:literal:` in upstream Docutils'
  {source}`restwriter.py <src/docutils/sandbox/py-rest-doc/converter/restwriter.py#L649-L667>`,
  while `\input` mapped to `.. include::`). Because `latex_ast` parses valid
  `.tex`/`.latex` files that must remain compilable by TeX engines, it keeps
  the LaTeX command names instead of renaming them to Docutils/Sphinx
  directive names, and lowers them to `NodeKind::LiteralBlock` (equivalent to
  Docutils `.. include:: ... :literal:` or Sphinx `.. literalinclude::`).

- **Standalone custom commands & inline roles in `.tex` prose:**
  - Standalone macro lines (`\cmd{arg}`) are recorded in
    `LatexMetadata::commands` as `(name, args)` (and `\label{id}` emits
    `NodeKind::Target`), so domain-specific directives can inspect them from the
    AST.
  - Inline commands inside LaTeX prose (`Prose`) are currently preserved as
    plain paragraph text rather than parsed into Sphinx `PendingXref` / `Inline`
    role nodes — use MyST `.md` (`{doc}`, `{ref}`, `{rust:func}`, `{source}`) or
    RST `.rst` (`:doc:`, `:ref:`, `:rust:func:`, `:source:`) when you need
    cross-document role resolution, and use `\label{...}` + `\begin{toctree}`
    inside `.tex` files for section targets and navigation.

Example `.tex` input (`main.tex`):

```latex
% ---
% title: Signals Blueprint
% author: DSport Contributors
% ---
\chapter{Core Theory}
\label{chap:core}

\input{chapters/orbits}
\lstinputlisting[language=Rust]{examples/orbit.rs}
```

## Generating LaTeX2e Output

Run {program}`rst2latex-rs` from the command line or call
`docutilsrs::latex` / `docutilsrs::latex_body` from Rust:

```console
rst2latex-rs --documentclass book --latex-footnotes --use-latex-toc guide.rst guide.tex
```

```rust
use docutilsrs::{cli::{CommonOptions, LatexOptions}, latex, parse_tex_to_doctree};

let source = "\\title{Notes}\n\\section{Intro}\nHello $x^2$.\n";
let tree = parse_tex_to_doctree(source, "notes.tex");
let tex = latex(&tree, &LatexOptions::default(), &CommonOptions::default());
```

Key {program}`rst2latex-rs` option groups documented in
{manpage}`rst2latex-rs(1)` include:

- {option}`--documentclass <class>` and {option}`--documentoptions <opts>`
- {option}`--latex-preamble <code_or_file>` and {option}`--template <file>`
- {option}`--docutils-footnotes`, {option}`--latex-footnotes`, and
  {option}`--footnote-references <format>`
- {option}`--use-bibtex <style>`, {option}`--use-latex-citations`, and
  {option}`--figure-citations`
- {option}`--use-latex-docinfo`, {option}`--use-latex-toc`,
  {option}`--use-latex-abstract`, and {option}`--use-part-section`
- {option}`--stylesheet <paths>`, {option}`--embed-stylesheet`, and
  {option}`--link-stylesheet`

## PDF Backends and RaTeX Preflight

`docutilsrs::pdf` provides `PdfBackend` (`latexmk`, `ratex`, and `tectonic`)
and `preflight_tex_for_ratex(tex_path)`, which inspects `.tex` entrypoints for
`unicode-math`, `expl3`, `mathtools`, `hyperref`, `geometry`, local
`\input{...}` / `macros/` dependencies, and `\write18` shell-escape calls
before running `ratex`.

## Include-Type Directives Reference

| Format | Directive / Command | Equivalent / Lowering | Usage Example |
| --- | --- | --- | --- |
| LaTeX (`.tex`, `.latex`) | `\input{path}`, `\include{path}` | Recursive TeX parse (`.tex` fallback); equivalent to `.. include::` | `\input{chapters/orbits}` |
| LaTeX (`.tex`, `.latex`) | `\lstinputlisting[opts]{path}`, `\VerbatimInput[opts]{path}`, `\verbatiminput{path}` | `NodeKind::LiteralBlock` (`verbatim`); equivalent to `.. include:: :literal:` / `.. literalinclude::` | `\lstinputlisting[language=Rust]{examples/orbit.rs}` |
| LaTeX (`.tex`, `.latex`) | `\inputleanmodule{Mod}`, `\inputleannode{label}` | Lean blueprint module/node lookup (`leanblueprintrs::tex_ast`) | `\inputleanmodule{Signals.Orbit}` |
| RST (`.rst`) | `.. include:: path` | Parsed RST block inclusion (`parse_blocks` / `sphinxdocrs` pre-expansion) | `.. include:: shared/intro.rst` |
| RST (`.rst`) | `.. literalinclude:: path` | `NodeKind::LiteralBlock` / `.. code-block::` (`:language:`, `:lines:`, `:pyobject:`, `:caption:`, `:linenos:`) | `.. literalinclude:: src/lib.rs` (with `:language: rust`) |
| RST (`.rst`) | `.. raw:: <fmt> :file:` / `:url:` and `.. csv-table:: :file:` / `:url:` | Upstream Docutils file/URL insertion (inline-only in `docutilsrs` today) | `.. raw:: html` (inline block in `docutilsrs`) |
| MyST (`.md`) | ```` ```{include} path ```` | Recursive MyST parse, or `NodeKind::LiteralBlock` with `:literal:` / `:code:` | ```` ```{include} macros/print.tex ```` with `:code: latex` |

## File-Inclusion Escaping, Security Risks, and Features

| Format & Directive | Escaping / Parsing When Including | Path Confinement & Controls | Security Risks & Notes |
| --- | --- | --- | --- |
| MyST `{include}` (default) | **Parsed as MyST** (`parse_to_doctree_inner`); nested `{include}` / `{eval-rst}` / `.. raw::` execute; writer escapes prose | Canonicalized and confined to `source_root` (`starts_with`) + cycle stack ({source}`resolve_include_path <src/myst-md-rs/src/doctree.rs#resolve_include_path>`) | Untrusted `.md` can inject `.. raw:: html` / `.. raw:: latex` via `{eval-rst}`; path traversal & escaping symlinks are blocked |
| MyST `{include}` (`:literal:` / `:code:`) | **Not parsed** (`NodeKind::LiteralBlock`); HTML writer escapes `<>&"`; supports `:start-line:`, `:end-line:`, `:start-after:`, `:end-before:` | Confined to `source_root` + cycle stack ({source}`handle_include <src/myst-md-rs/src/doctree.rs#handle_include>`) | `latex_writer` emits `\begin{verbatim}...\end{verbatim}` without escaping an embedded `\end{verbatim}` line; `manpage_writer` emits `.nf`...`.fi` without escaping leading `.`/`\` roff lines |
| RST `.. include::` | **Parsed as RST** ({source}`parser.rs <src/docutilsrs/src/parser.rs#L3507-L3544>`; pre-expanded in `sphinxdocrs` with depth limit 16) | Enforces `--no-file-insertion` / `ParserOptions::file_insertion_enabled`, `--root-prefix`, and optional `ParserOptions::source_root` | Without `source_root`, `../` or absolute paths can read outside project root; untrusted RST can inject `.. raw::` when `raw_enabled` is true |
| RST `.. literalinclude::` | **Not parsed as RST** (`NodeKind::LiteralBlock` / `.. code-block::`); HTML writer escapes `<>&"` | Enforces `--no-file-insertion` / `ParserOptions::file_insertion_enabled`, `--root-prefix`, and optional `ParserOptions::source_root` ({source}`parser.rs <src/docutilsrs/src/parser.rs#L3545-L3602>`) | Without `source_root`, relative/absolute paths are allowed; same `latex_writer` `\end{verbatim}` and `manpage_writer` `.nf`/`.fi` breakout caveats |
| LaTeX `\input` / `\include` | **Parsed as LaTeX AST** (`parse_tex_file_into`, cycle-guarded `visited` set); prose becomes escaped `NodeKind::Text` | Enforces `ParserOptions::file_insertion_enabled` (`--no-file-insertion`), `root_prefix`, and optional `source_root` ({source}`latex_ast.rs <src/docutilsrs/src/latex_ast.rs#L739-L780>`) | `docutilsrs` never executes TeX `\write18`, **but** external TeX engines (`latexmk`, `tectonic`, `ratex`) expand macros and `\write18` (`preflight_tex_for_ratex` warns on `\write18`) |
| LaTeX `\lstinputlisting`, `\VerbatimInput`, `\verbatiminput` | **Not parsed as LaTeX** (`NodeKind::LiteralBlock` / `verbatim`); HTML writer escapes `<>&"` | Enforces `ParserOptions::file_insertion_enabled` (`--no-file-insertion`), `root_prefix`, and optional `source_root` ({source}`latex_ast.rs <src/docutilsrs/src/latex_ast.rs#L781-L826>`) | Without `source_root`, relative `../` or absolute paths are not blocked; `latex_writer` `\end{verbatim}` and `manpage_writer` `.nf`/`.fi` breakout caveats apply |
| RST `.. raw::` (directive & `:raw:` role) | **Unescaped passthrough** (`NodeKind::Raw`) for matching output format (`html`, `latex`, `manpage`/`troff`) | Enforces `--no-raw` / `ParserOptions::raw_enabled` on `.. raw::` and `:raw:` (plus `--no-file-insertion` on `:file:` / `:url:` and `.. csv-table:: :file:`) | Direct XSS / LaTeX / roff injection by design when enabled on untrusted documents |

### Trusted vs. Untrusted Input

Like upstream Python Docutils (see
{source}`security.rst <src/docutils/docutils/docs/howto/security.rst>`),
`docutilsrs` and `myst-md-rs` do not sandbox file inclusion directives.

Consider a Trusted / Untrusted input approach to mitigating risk
of file inclusion and escaping vulnerabilities:

- **Trusted input** (author-controlled repositories and local builds):
  - All file-inclusion directives (`.. include::`, `.. literalinclude::`, MyST
    `{include}`, LaTeX `\input`/`\include`/`\lstinputlisting`/`\VerbatimInput`/
    `\verbatiminput`), `.. raw::` passthrough blocks, and PDF builds (`latexmk`,
    `tectonic`, `ratex`) can be used normally.
  - Even for trusted content, watch writer escaping boundaries: included files
    containing a literal `\end{verbatim}` line break out of
    `\begin{verbatim}` in `latex_writer`, and included lines starting with `.`
    or `\` inside `.nf`...`.fi` are not troff-escaped in `manpage_writer`.
- **Untrusted input** (user-submitted `.rst`, `.md`, or `.tex`/`.latex`, or
  multi-tenant / web publishing):
  - **Arbitrary file read:** While MyST `{include}` confines paths to
    `source_root`, native RST `.. include::`, RST `.. literalinclude::`, and
    LaTeX `\input` / `\include` / `\lstinputlisting` / `\VerbatimInput` /
    `\verbatiminput` currently read paths without `source_root` confinement.
  - **Raw HTML / LaTeX / roff injection:** `.. raw:: html`, `.. raw:: latex`,
    and `.. raw:: manpage` pass through `NodeKind::Raw` unescaped, and parsed
    includes (`.. include::`, MyST `{include}` without `:literal:`/`:code:`)
    can pull in `.. raw::` directives from included files.
  - **External TeX / Python execution:** `docutilsrs::latex_ast` only parses
    syntax and never executes `\write18` or TeX macros, **but** invoking
    `latexmk`, `tectonic`, or `ratex` on untrusted `.tex` runs TeX macro
    expansion.
    - `preflight_tex_for_ratex` inspects and warns on `\write18`
  - **CPU / memory exhaustion & programmatic insertion:** Enforce OS/process
    CPU, memory, and filesystem limits on builds of untrusted inputs, and use
    strict text-escaping helpers (`sphinxdocrs::util_rst::escape`,
    `sphinxdocrs::util_md::escape`, `sphinxdocrs::util_strypes`) before
    interpolating untrusted strings into RST or Markdown.

### Disabling Include and Raw Support

How you disable file inclusion and `.. raw::` depends on which front end or
library path you invoke:

1. **Upstream Python Docutils & Python-fallback CLIs (`docutils-rs`, `rst2html-rs`, `rst2html4-rs`, `rst2s5-rs`, `rst2xetex-rs`):**
   - Pass CLI flags to disable both file inclusion (`.. include::`,
     `.. raw:: :file:`/`:url:`, `.. csv-table:: :file:`/`:url:`) and `.. raw::`:

     ```console
     docutils-rs --no-file-insertion --no-raw untrusted.rst out.html
     ```

   - Or lock down a `docutils.conf` file (`/etc/docutils.conf`,
     `./docutils.conf`, `~/.docutils`, or `$DOCUTILSCONFIG`) — making sure
     untrusted users cannot place a local `docutils.conf` that overrides it:

     ```ini
     [general]
     file-insertion-enabled: off
     raw-enabled: no
     ```

   - Or pass explicit `settings_overrides` (with `_disable_config: True` so
     config files cannot re-enable them) when calling Python `docutils.core`:

     ```python
     import docutils.core

     defaults = {
         "file_insertion_enabled": False,
         "raw_enabled": False,
         "_disable_config": True,
     }
     html = docutils.core.publish_string(
         source, writer_name="html5", settings_overrides=defaults
     )
     ```

2. **Native Rust `docutilsrs` (`rst2html5-rs`, `rst2latex-rs`, `rst2man-rs`, `rst2odt-rs`, `rst2pseudoxml-rs`, and `docutilsrs::latex_ast`):**
   - **CLI flags:** All five native Rust front ends accept
     `--no-file-insertion` / `--file-insertion-enabled`, `--no-raw` /
     `--raw-enabled`, and `--root-prefix` (resolved via
     `CommonOptions::parser_options()` in
     {source}`cli.rs <src/docutilsrs/src/cli.rs#L24>`) and pass them to
     `parse_document_with_options`.
   - **Rust API:** Pass explicit {rust:struct}`docutilsrs::cli::ParserOptions`
     to `parse_document_with_options`, `parse_rst_with_security_options`,
     `parse_rst_for_sphinx_with_options`, `parse_tex_file_with_options`, or
     `parse_tex_to_doctree_with_options`:

     ```rust
     use docutilsrs::{DocumentFormat, ParserOptions, parse_document_with_options};

     let opts = ParserOptions {
         file_insertion_enabled: false,
         raw_enabled: false,
         root_prefix: None,
         source_root: Some(safe_dir),
     };
     let tree = parse_document_with_options(source, "input.rst", DocumentFormat::Rst, &opts);
     ```

   - Disabled directives emit Docutils `WARNING` `SystemMessage` nodes
     (`"include" directive disabled.`, `"literalinclude" directive disabled.`,
     `"raw" directive disabled.`, `"csv-table" directive disabled.`,
     `\input file insertion disabled.`, etc.), and disabled `:raw:` / derived
     roles emit `NodeKind::Problematic` + `raw (and derived) roles disabled`.
   - Note that `docutils.conf` auto-discovery is Python-only today; when using
     native Rust binaries on untrusted input, pass `--no-file-insertion --no-raw`
     explicitly and run inside an OS sandbox.
3. **Rust `myst-md-rs` (`DoctreeOptions`):**
   - Set `DoctreeOptions { file_insertion_enabled: false, raw_enabled: false, source_root: Some(empty_dir), .. }`
     ({source}`DoctreeOptions <src/myst-md-rs/src/doctree.rs#L22>`) to disable
     MyST `{include}`, raw HTML passthrough (`<script>` / inline HTML),
     `{raw}` directives/roles, and delegated `{eval-rst}` file-insertion /
     `.. raw::` directives.
   - Even when `file_insertion_enabled` is `true`, `myst-md-rs` confines
     `{include}` via `canonicalize()` + `starts_with(source_root)`
     ({source}`resolve_include_path <src/myst-md-rs/src/doctree.rs#resolve_include_path>`).

## See Also

{doc}`api`, {manpage}`rst2latex-rs(1)`, {manpage}`rst2xetex-rs(1)`, {doc}`cli`
