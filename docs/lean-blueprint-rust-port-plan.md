# Lean 4 Support, LeanArchitect, and `leanblueprintrs` Implementation Plan

Status: updated 2026-12-09 (Tracks 1–5 implemented and verified)
Scope: End-to-end Lean 4 documentation support in `dsport` — `lean` roles/domains,
Lake-aware `sphinx-apidoc-rs`, LeanArchitect / `doc-gen4` integration and
`leanblueprintrs` reimplementation, and optional Lean 4 source-docs LSP.
Related plans:
- [`sphinxdocrs-port-plan.md`](sphinxdocrs-port-plan.md) (Tier H14 — Rust and Lean domains, autodoc, and apidoc)
- [`source-docs-lsp-integration-plan.md`](source-docs-lsp-integration-plan.md) (Phases 1–5 — source-docs facade, optional LSP, MXC/ai-sandbox)
- [`SOURCE_DOCS_LSP.md`](SOURCE_DOCS_LSP.md) (user configuration reference)

## Current Baseline in `dsport` (2026-12-09)

1. **Lean 4 static analysis, roles, and domains (H14 — implemented with gaps):**
   - `src/sphinxdocrs/src/source_analysis/lean.rs` implements `ArboriumLeanAnalyzer`
     (`arborium-lean` `2.18.2`, behind `--features lean-source-analysis`).
     Current limitations: single-line docstrings only (multi-line `/-- ... -/`
     and `/-! ... -/` not assembled), single-line `@[...]` attribute lookback,
     nested-AST-only `namespace`/`section` tracking (missing flat `namespace ... end`
     sibling commands, `structure` fields, and `inductive` constructors), and
     unfiltered `.lake/` / `lakefile.lean` recursion.
   - `src/sphinxdocrs/src/domains/source_domain.rs` implements `LeanDomain`
     (`.` separator, `lean:namespace` ref-context with `self.`/`super.`, short-name
     ambiguity rejection, search `source_objects`, persistence in `BuildEnvironment`).
     Registered roles: `abbrev`, `axiom`, `class`, `constructor`, `def`, `field`,
     `inductive`, `instance`, `lemma`, `mod`, `notation`, `ns`, `obj`, `opaque`,
     `structure`, `theorem`/`thm`.
   - `src/docutilsrs/src/parser.rs` parses 15 `lean:*` directives (`lean:module`
     through `lean:notation`), but is missing `lean:example` (already emitted by
     `autodoc.rs`), `lean:section`, `lean:macro`, `lean:syntax`, `lean:tactic`,
     `lean:attribute`, and `lean:currentnamespace`.
   - `src/pygmentsrs/src/lexers/generated/lean4.rs` already provides a full
     default-enabled `Lean4Lexer` (auto-generated from upstream
     `pygments.lexers.lean:Lean4Lexer`, registered under `"lean4"` in
     `src/pygmentsrs/src/lexers/registry.rs`, with `"lean"`/`"lean3"` mapped to
     `LeanLexer`). It accurately tokenizes nested `/- ... -/` comments,
     `/-- ... -/` docstrings, `@[...]` attribute blocks, strings, Unicode
     identifiers, `sorry`/`admit`, and Lean 4 keywords (`lemma`, `opaque`,
     `macro`, `macro_rules`, `syntax`, `elab`, `attribute`, `theorem`, `def`,
     `structure`, `inductive`, `class`, `instance`, `abbrev`, `axiom`,
     `notation`, `example`, `namespace`, `section`, `end`, etc.) without
     requiring the optional `lean-source-analysis` (`arborium-lean`) feature.
2. **Lean 4 apidoc (`sphinx-apidoc-rs --source-mode lean` — basic stub only):**
   - `src/sphinxdocrs/src/apidoc/generate.rs` discovers `.lean` files (skipping
     dot-directories such as `.lake`), emits `.. lean:module:: <Mod>` with
     `:source:`, and supports `--source-backend {static,lsp}` (emitting an
     aggregate `lsp-api.rst` in LSP mode).
   - Missing: `lakefile.toml` and `lakefile.lean` parsing (`lean_lib`,
     `defaultTargets`, `srcDir`), excluding `lakefile.lean` as a module, library
     grouping, and automatic `.. lean:module:: :source:` resolution during
     `sphinx-build-rs` document reads.
3. **Source-docs LSP (`sphinxdocrs::source_docs` — Phases 1–4 implemented, Lean live CI pending):**
   - Phases 1–4 of [`source-docs-lsp-integration-plan.md`](source-docs-lsp-integration-plan.md)
     are **implemented** (not merely proposed): `source_docs` facade,
     `SourceAnalysisSession`, synchronous JSON-RPC `LspSnapshotProvider`
     (mapping `SourceLanguage::Lean` to `languageId: "lean4"`), `mxc` and
     `ai-sandbox` protected providers behind `source-sandbox`, fake-server tests,
     and `SPHINXDOCRS_LEAN_LSP_COMMAND` live-test harness.
   - Missing for Lean 4: `$/lean/fileProgress` elaboration-readiness handling,
     `lean-toolchain` / `lake-manifest.json` cache-identity hashing, static/hybrid
     parity tests for Lean consumers, and a `protected-lean-server` CI job in
     `.github/workflows/source-lsp-live.yml` (analogous to `protected-rust-analyzer`).
4. **Vendored `leanblueprint` (`src/leanblueprint/`) and `RaTeX` (`src/RaTeX/`):**
   - `src/leanblueprint/` contains upstream Python `leanblueprint` (~560 LOC in
     `leanblueprint/client.py` for CLI `new`, `pdf`, `web`, `checkdecls`, `all`,
     `serve` + `LakefileLean`/`LakefileToml` parsing; ~310 LOC in
     `leanblueprint/Packages/blueprint.py` for the `plasTeX` plugin, status
     state machine, colors/legend, and `lean_decls` export).
   - `src/RaTeX/` is `erweixin/RaTeX` (a math renderer), distinct from the full
     TeX engine `leoliu0/ratex` referenced for optional future PDF replacement.

## Should `leanblueprint` Be Reimplemented as `leanblueprintrs`?

**Decision: Yes — reimplement the build/graph/HTML core and non-interactive CLI
as a focused Rust workspace crate (`src/leanblueprintrs`), while keeping
`leanblueprint new` (interactive project scaffolding) and PDF TeX compilation
out of the critical path.**

| Aspect | Keep Python `leanblueprint` | Reimplement as `leanblueprintrs` | Verdict |
| --- | --- | --- | --- |
| **Web / Dependency Graph rendering** | Requires `plasTeX` + `plastexdepgraph` + Graphviz; fragile TeX catcode parsing (`[0, 1)`, `%`, `&`, `$`), `web.paux` cache-busting, non-incremental full rebuilds | Consumes LeanArchitect `:blueprintJson` + `content.tex` section AST directly in Rust; eliminates `plasTeX` and `web.paux`; content-addressed per-module/node incremental builds | **Reimplement (high advantage)** |
| **Status state machine & `checkdecls`** | ~120 LOC in `Packages/blueprint.py` computing `can_state`, `can_prove`, `proved`, `fully_proved`, `mathlibok`, colors, and `lean_decls` | Pure Rust graph engine shared between `leanblueprint-rs` CLI, native `sphinxdocrs` extension, and PyO3 `sphinxcontrib_lean_blueprint_rs` | **Reimplement (small, high reuse)** |
| **Sphinx / `LeanDomain` / `doc-gen4` integration** | Separate static HTML iframe/copy; no native `std:label` or `lean:*` cross-references | Registers `thm:*`/`def:*`/`lem:*` in `std:label` and links `leandecls` directly to `LeanDomain` and `doc-gen4` SQLite URLs | **Reimplement (necessary for tight Sphinx integration)** |
| **PDF generation (`pdf`)** | Delegates to `latexmk` / TeX Live | Keep delegating to `latexmk` / TeX Live by default; gate optional `leoliu0/ratex` backend behind a decoupled compatibility spike | **Delegate (don't block on TeX engine port)** |
| **Interactive project init (`new`)** | Interactive `rich_click` + Jinja2 template prompts | Defer; keep Python fallback until a non-interactive `leanblueprint-rs init` contract is needed | **Defer (low leverage)** |

## Motivating Evidence: `plasTeX` / `doc-gen4` Bottlenecks (from `Signals` Investigation, 2026-11-11)

Field experience running LeanArchitect (`:blueprint` and `:blueprintJson`, 35
modules, 1,540 formal nodes) with `doc-gen4` and `plasTeX` exposed the exact
failure modes that `leanblueprintrs` eliminates by design:

### 1. Why `plasTeX` Repeatedly Printed `[ sect0002.html ]` and `WARNING: Using default renderer for active::&`

With `split-level = 0` in `src/signals/blueprint/src/plastex.cfg`, the single
`\chapter{Signals Lean library}` in `src/signals/blueprint/src/content.tex`
should emit only `index.html`, `sect0001.html` (containing Sections `1.1`–`1.9`
and all 1,540 formal nodes), and `dep_graph_document.html`.

Investigation revealed four TeX tokenization hazards in the raw
`@[blueprint (title := "...")]` and `(statement := /-- ... -/)` strings emitted
by LeanArchitect into `.lake/build/blueprint/module/**/*.artifacts/*.tex`:

1. **Unbalanced square brackets inside `\begin{definition}[title]`** (specifically
   half-open intervals such as `e ∈ [0, 1)` in `def:signals-ddf-planetary-orbit`):
   `plasTeX`'s `TeXFragment.readArgument` balances `[` and `]` tokens even inside
   `{...}` groups. Because `[0, 1)` has an opening `[` and a closing `)`, the
   bracket depth counter incremented from `1` to `2` at `[0, 1)` and only
   decremented back to `1` at the end of `\begin{definition}[...]`. As a result,
   `plasTeX` consumed the closing `]` as part of the title and swallowed ~2,000
   lines of subsequent `\section` and theorem nodes inside
   `<span class="definition_thmtitle">` until encountering another `]`.
2. **Unescaped `%` signs in titles and statements** (e.g., `50%`, `98%`,
   `37.5%`): treated by LaTeX/plasTeX as comment characters (`catcode 14`),
   commenting out the closing `]` on line 1 of `.artifacts/*.tex`.
3. **Unescaped `&` outside matrix environments** (e.g., `Al/Si & Al/GaN` in
   titles or prose): parsed as TeX alignment tab tokens (`active::&`,
   `catcode 4`), triggering `WARNING: Using default renderer for active::&`,
   corrupting the DOM section stack, and causing `plasTeX` to spawn a phantom
   empty `sect0002.html` page (`[ sect0002.html ] [ sect0002.html ] ...`).
4. **Unescaped currency `$` in titles** (e.g., `$876k/yr`): opened an unclosed
   math environment inside the optional `[title]` argument.

**Fix Implemented (`src/signals/build_api_docs.py:sanitize_blueprint_tex`)**:
Added an idempotent pre-plasTeX sanitizer (`python3 build_api_docs.py --sanitize-blueprint-tex`)
that rewrites generated `.artifacts/*.tex` files in place:
- Escapes unescaped `%` $\to$ `\%`,
- Escapes unescaped `&` $\to$ `\&` outside `\begin{*matrix}...\end{*matrix}`,
- Escapes unescaped currency `$` before digits (`\$(?=\d)`) when line 1 has an
  odd number of `$` delimiters, and
- Replaces nested `[` and `]` inside line-1 `\begin{...}[title]` arguments with
  `$\lbrack$` and `$\rbrack$`.

With this sanitizer, `sect0002.html` and `WARNING: Using default renderer for active::&`
are completely eliminated, and `sect0001.html` renders all 9 sections (`1.1`–`1.9`)
and 1,540 theorem/definition/lemma nodes cleanly.

### 2. Why `signals-api` and `blueprint` Rebuilt Every Time (and How Incremental Caching Works)

Four separate issues caused every `make docs` or `make -C src/signals blueprint`
run to rebuild from scratch:

1. **Self-Invalidating `web.paux` Hash in `src/signals/Makefile`**:
   The `blueprint` target previously computed `current` via
   `find blueprint/src .lake/build/blueprint -type f` *before* running `plastex`,
   which included `blueprint/src/web.paux` (2.5 MB). Because `plastex` overwrites
   `blueprint/src/web.paux` during rendering, saving the pre-`plastex` hash into
   `.lake/build/blueprint-web.sha256` guaranteed that the next run hashed the
   post-`plastex` `web.paux` and always saw a mismatch. Excluding `! -name '*.paux'`
   restores deterministic cache hits.
2. **Missing Input Stamps on `lean-api` and `:blueprint`**:
   `lean-api` previously had no input stamp and unconditionally invoked
   `lake build Signals @doc-gen4/coreDocs signalsApiDocs` and `build_api_docs.py`,
   while `blueprint` unconditionally ran `lake build :blueprint`. We added
   `.lake/build/lean-api-inputs.sha256` and `.lake/build/blueprint-lean-inputs.sha256`
   in `src/signals/Makefile`, plus `.lake/build/sphinx-blueprint-inputs.sha256`
   in `docs/conf.py`.
3. **Unconditional SQLite Database Deletion in `build_api_docs.py`**:
   `build_api_docs.py` previously unlinked `.lake/build/api-docs-signals.db` and
   deleted `.lake/build/doc/` on every invocation. Inspection of `doc-gen4`
   (`DocGen4/DB.lean:updateModuleDb` and `DocGen4/DB/Schema.lean`) confirmed that
   `doc-gen4` natively supports **incremental per-module SQLite updates**:
   `updateModuleDb` runs `DELETE FROM modules WHERE name = ?`, and all 18 child
   tables declare `FOREIGN KEY (module_name) REFERENCES modules(name) ON DELETE CASCADE`.
   We updated `build_api_docs.py` to persist per-module `(source_sha256, olean_stat)`
   hashes in `.lake/build/api-docs-cache.json`:
   - **0 modules changed**: `build_api_docs.py` exits in `< 0.02s`.
   - **$k < N$ modules changed** (e.g., editing `Signals/DFT.lean` alone):
     `build_api_docs.py` retains `api-docs-signals.db` and passes **only the $k$
     changed modules** to `signalsApiDocs`, updating their rows in place before
     running `doc-gen4 fromDb` and rewriting only modified HTML files.
   - **Global config/schema change or `SIGNALS_API_FORCE_REBUILD=1`**: performs
     a clean full rebuild.
4. **Excessive Terminal Output During Agent Builds**:
   `lake build :blueprint` emits >25 KB of `( /workspaces/.../.artifacts/...tex )..`
   progress lines, and `plastex` emits per-file token streams. Redirecting these
   to log files (dumping `tail -n 60` only on non-zero exit) reduces normal
   terminal output to 3–5 summary lines.

## Design Boundaries

- **Elaborated Lean environment is authoritative for blueprint semantics.**
  Do not infer `leanok`, `sorry` status, `uses`, or `proofUses` from Arborium
  syntax. LeanArchitect's `:blueprintJson` Lake export remains authoritative
  unless a Lean-specific RPC is implemented and field-for-field parity-tested.
- **Keep blueprint records separate from generic `SourceDeclaration`.**
  `SourceDeclaration` (`src/sphinxdocrs/src/source_analysis.rs`) owns names,
  signatures, documentation, visibility, and source spans. Blueprint readiness,
  proof/dependency edges, and status colors belong in a separate versioned
  `BlueprintSnapshot` linked to declarations by canonical Lean name.
- **Static analysis remains the deterministic default.**
  Default `sphinx-build-rs` and `sphinx-apidoc-rs` builds must never spawn a
  Lean language server or require `elan`/Lake. LSP (`lsp`/`hybrid` modes) and
  LeanArchitect/`doc-gen4` artifact ingestion are explicit opt-ins.
- **Reuse existing `sphinxdocrs` and `pygmentsrs` infrastructure.**
  Reuse `LeanDomain`, `SourceAnalysisSession`, `LspSnapshotProvider`, MXC/ai-sandbox
  protected process execution, `pygmentsrs::lexers::generated::lean4::Lean4Lexer`
  (keeping `lean4.rs` untouched as generated code), `rusqlite` (already an
  optional dependency in `src/sphinxdocrs/Cargo.toml`), and `BuildEnvironment`
  persistence rather than creating parallel domain tables, hand-written
  duplicate lexers, or a second LSP client.

## Efficient Critical-Path Execution Order

To avoid rework and keep every increment independently testable without
requiring a full Mathlib checkout in unit tests, execute in five ordered tracks:

```text
Track 1: Lean 4 Static Foundation, Roles/Domains, & Lake-Aware Apidoc  [no Lean binary needed]
   │
   ├──► Track 2: Lean 4 Source-Docs LSP Hardening & Live CI            [builds on Track 1 hybrid base]
   │
   └──► Track 3: LeanArchitect (:blueprintJson) + doc-gen4 + leanblueprintrs Core
           │
           ▼
        Track 4: Sphinx Integration (native + PyO3) & leanblueprint-rs CLI
           │
           ▼
        Track 5: Optional Follow-ons (Ratex PDF spike, Lean RPC probe, Python cutover)
```

Tracks 2 and 3 can proceed in parallel once Track 1 stabilizes `LeanDomain`,
canonical Lean declaration IDs, and Lake project discovery.

### Track 1: Lean 4 Roles/Domains, Static Analyzer, and Lake-Aware Apidoc

**Goal:** Make static Lean 4 documentation production-ready with zero external
toolchain requirements.

1. **Harden `ArboriumLeanAnalyzer` and add default-feature `Lean4Lexer` static coverage (`src/sphinxdocrs/src/source_analysis/lean.rs` + `pygmentsrs::Lean4Lexer`):**
   - Assemble multi-line `/-- ... -/` declaration docstrings and `/-! ... -/`
     module docstrings (not just single-line comments).
   - Collect stacked and multi-line `@[...]` attributes (including `@[blueprint ...]`)
     into `SourceDeclaration::attributes` as raw syntax metadata (never as
     elaborated proof status).
   - Track flat Lean 4 `namespace Foo ... end Foo` and `section ... end` sibling
     commands, plus `structure` fields and `inductive` constructors.
   - Exclude `.lake/`, hidden directories, and root `lakefile.lean` during
     default recursive discovery.
   - Leverage `src/pygmentsrs/src/lexers/generated/lean4.rs` (`Lean4Lexer`):
     1. Provide a default-feature (`syntax-highlighting`) Lean 4 lexical analyzer
        (`PygmentsLeanAnalyzer`) so `sphinxdocrs` can extract declarations
        (including `lemma`, `opaque`, `syntax`, `macro`, `elab`, `attribute`)
        even when optional `lean-source-analysis` (`arborium-lean`) is disabled,
        and supplement Arborium AST gaps where `arborium-lean` falls back to
        `ERROR` nodes.
     2. Verify `.. code-block:: lean4` / `.. highlight:: lean4` and Lean
        signature highlighting through `pygmentsrs` (`"lean4"` vs `"lean"`/`"lean3"`
        upstream Pygments alias parity) in `docutilsrs` and `sphinxdocrs`.
2. **Close `LeanDomain` and `docutilsrs` directive/role parity:**
   - Add missing directives to `src/docutilsrs/src/parser.rs`: `lean:example`,
     `lean:section`, `lean:macro`, `lean:syntax`, `lean:tactic`, `lean:attribute`,
     and `lean:currentnamespace` (push/pop `lean:namespace` ref-context).
   - Add corresponding roles and aliases in `src/sphinxdocrs/src/domains/source_domain.rs`
     (`:lean:example:`, `:lean:macro:`, `:lean:syntax:`, `:lean:tactic:`,
     `:lean:attr:`, `:lean:decl:` alias for blueprint/doc-gen4 cross-links).
   - Wire `.. lean:module:: <Mod>` with `:source:` to resolve and register
     declarations during `sphinx-build-rs` document reads (closing the H14
     deferred gap where only standalone `sphinx-autodoc-rs` expanded them).
   - Add end-to-end RST + MyST fixture tests verifying `.. lean:*::` rendering,
     `:lean:*:` xref resolution, short-name disambiguation, search indexing, and
     incremental `BuildEnvironment` invalidation.
3. **Lake-aware `sphinx-apidoc-rs --source-mode lean` (`src/sphinxdocrs/src/apidoc/generate.rs`):**
   - Parse `lakefile.toml` (via `toml`) and `lakefile.lean` (lightweight parser
     matching `src/leanblueprint/leanblueprint/client.py`) to discover
     `lean_lib`, `defaultTargets`, `srcDir`, and `roots` — mirroring `rust_root`
     for `Cargo.toml`.
   - Exclude `lakefile.lean` from emitted modules; group generated `.rst` pages
     by Lake library with `defaultTargets` ordered first.
   - Support `--separate`, clean TOC generation, and optional `doc-gen4` SQLite
     enrichment when a database path is configured.
4. **Acceptance:** A multi-library Lake fixture (`lakefile.toml` + `lakefile.lean`
   variants, nested namespaces, multi-line docstrings, structures/inductives,
   theorems, `@[blueprint]` attributes) is discovered by `sphinx-apidoc-rs`,
   built by `sphinx-build-rs`, cross-referenced via `:lean:*:` roles, and
   searched cleanly without `elan` or `lake` installed.

### Track 2: Lean 4 Source-Docs LSP Hardening and Live CI

**Goal:** Bring Lean 4 LSP support to the same verified level as Rust
(`rust-analyzer`) in [`source-docs-lsp-integration-plan.md`](source-docs-lsp-integration-plan.md).

1. **Lean 4 elaboration readiness (`$/lean/fileProgress`):**
   - In `src/sphinxdocrs/src/source_docs/lsp_backend.rs`, handle Lean 4's
     `$/lean/fileProgress` server notifications so `textDocument/documentSymbol`
     and `textDocument/hover` wait (within the configured per-request timeout)
     for elaboration to finish rather than racing an empty symbol table.
   - Add fake-server tests covering `$/lean/fileProgress` progression, timeout
     on stalled elaboration, nested Lean `documentSymbol` hierarchies, hover
     type signatures, and diagnostic normalization.
2. **Cache identity and hybrid merge parity:**
   - Include `lean-toolchain` and `lake-manifest.json` content hashes in Lean
     `SourceAnalysisSession` cache identity alongside grammar version and LSP
     `serverInfo`/capabilities.
   - Add static-vs-hybrid parity tests across `LeanDomain`, `autodoc`, `apidoc`,
     `BuildEnvironment` persistence, and `search` (verifying LSP enriches
     signatures/types/spans without overwriting static IDs or policy fields,
     and reports conflicts explicitly).
3. **Protected live CI for Lean 4:**
   - Add an opt-in `protected-lean-server` job to
     `.github/workflows/source-lsp-live.yml` using `elan` + a tiny pinned Lean 4
     fixture (no Mathlib dependency) running `SPHINXDOCRS_LEAN_LSP_COMMAND`
     under MXC no-proc Bubblewrap with read-only `ELAN_HOME` and workspace mounts.
4. **Acceptance:** Fake-server Lean LSP tests pass in default CI;
   `protected-lean-server` passes in `source-lsp-live.yml`; static builds
   remain 100% process-free.

### Track 3: LeanArchitect `:blueprintJson`, `doc-gen4` SQLite, and `leanblueprintrs` Core

**Goal:** Eliminate `plasTeX` and `web.paux` by building a clean, incremental
Rust blueprint and API engine.

1. **Pin baseline fixtures:**
   - Capture a small, self-contained fixture corpus containing:
     - LeanArchitect `:blueprintJson` (`.lake/build/blueprint/module/**/*.json`)
       covering custom labels, multiple `leandecls` per node, `uses`, `proofUses`,
       `leanok`, `notready`, `mathlibok`, `discussion`, `sorry`, and TeX hazards
       (`[0, 1)`, `%`, `&`, `$`),
     - a matching `content.tex` with chapters/sections and `\inputleanmodule{...}`,
     - a small `doc-gen4` SQLite database (`modules` + declarations tables).
2. **Create `src/leanblueprintrs` workspace crate:**
   - **Versioned `BlueprintSnapshot` schema** (`schema_version`, toolchain/backend
     metadata, nodes, edges, readiness status, diagnostics) kept distinct from
     `SourceDeclaration` and linked by canonical Lean declaration name.
   - **LeanArchitect JSON importer & validator:** strict deserialization, cycle
     and dangling-reference diagnostics, unsupported-schema-version errors.
   - **Status & dependency-graph engine:** exact parity with
     `src/leanblueprint/leanblueprint/Packages/blueprint.py` (`can_state`,
     `can_prove`, `proved`, `fully_proved`, `mathlibok`, border/fill color
     rules, legend entries, and `lean_decls` export for `checkdecls`).
   - **`content.tex` section AST parser:** parse `\chapter`/`\section`/`\subsection`,
     prose, `\inputleanmodule{...}`, and blueprint metadata commands (`\home`,
     `\github`, `\dochome`, `\graphcolor`) directly without `plasTeX`.
   - **Incremental `doc-gen4` SQLite reader** (feature-gated behind `rusqlite`):
     read module/declaration rows and render HTML with streaming `HOSTED_DOCS`
     (`Mathlib`, `Physlib`, `Init`, `Std`, `Lake`, `Lean`) and source-link
     rewriting in a single pass.
   - **Content-addressed incremental cache:** keyed by SHA-256 of each module's
     `:blueprintJson`, `.olean` stat/hash, `content.tex` chunk, and SQLite row
     digest so single-module edits rebuild only dirty sections and graph
     components.
3. **Acceptance:** `leanblueprintrs` round-trips the fixture corpus
   deterministically, reproduces the exact `leanblueprint` node statuses and
   graph edges, handles `[0, 1)`/`%`/`&`/`$` without phantom section splits,
   and achieves sub-100 ms incremental no-op/single-module rebuilds on fixtures.

### Track 4: Sphinx Integration (`sphinxdocrs` + PyO3) and `leanblueprint-rs` CLI

**Goal:** Expose `leanblueprintrs` both inside Sphinx builds and as a
standalone CLI.

1. **Dual-mode Sphinx extension:**
   - *Native `sphinxdocrs` extension* (`src/sphinxdocrs/src/extensions/lean_blueprint.rs`):
     consumes `leanblueprintrs::BlueprintSnapshot` (and optional `doc-gen4`
     SQLite), registers blueprint labels (`thm:*`, `def:*`, `lem:*`) in
     `std:label`, links `leandecls` to `LeanDomain` anchors or configured
     `project_dochome` URLs, and renders both an interactive SVG/Canvas
     dependency graph and an accessible textual dependency list.
   - *Drop-in PyO3 Python Sphinx extension* (`sphinxcontrib_lean_blueprint_rs`):
     exposes the same Rust renderer to Python Sphinx projects so existing MyST/Sphinx
     docs can cross-reference blueprint nodes via `{ref}` / `:lean:decl:` without
     switching their entire Sphinx build overnight.
2. **`leanblueprint-rs` CLI (`src/leanblueprintrs/src/bin/leanblueprint_rs.rs`):**
   - Subcommands: `extract` (invokes `lake build :blueprintJson`), `validate`,
     `web` (runs the Rust blueprint HTML/graph renderer), `checkdecls` (emits
     `lean_decls` and runs `lake exe checkdecls`), `pdf` (delegates to
     `latexmk` / TeX Live by default), `all`, and `serve`.
   - Keep `leanblueprint new` on Python until a non-interactive init contract
     is explicitly requested.
3. **Acceptance:** A single command builds validated JSON, Sphinx-integrated
   blueprint pages, interactive dependency graph, and `lean_decls`; MyST/RST
   documents resolve `{ref}` and `:lean:*:` links to blueprint theorems and
   declarations.

### Track 5: Optional Follow-Ons (Decoupled from Critical Path)

Execute only after Tracks 1–4 are verified and green:

1. **Optional `leoliu0/ratex` & `src/tectonic` PDF backends (`--pdf-backend latexmk|ratex|tectonic`):**
   - `leanblueprint-rs pdf` delegates to `latexmk` by default, supports
     `--pdf-backend ratex` (with `preflight_print_tex_for_ratex` checking
     `unicode-math`, `expl3`, `mathtools`, `hyperref`, `geometry`, local
     macros, and rejecting `\write18`), and      supports `--pdf-backend tectonic` behind the `tectonic_cli` Cargo feature
     (subprocess-only `tectonic -X compile` with zero coupling to `src/tectonic`)
     or `tectonic` (which implies `tectonic_cli` and adds `src/tectonic/Cargo.toml`
     fallback).
   - **Why `docutilsrs` keeps its native `.tex` parser rather than Tectonic's XeTeX parser:**
     `src/tectonic` parses TeX via C/C++ Web2C XeTeX (`tectonic_engine_xetex`),
     requiring C/C++ system libraries (`freetype2`, `harfbuzz`, `graphite2`,
     `icu`, `fontconfig`) and TeX Live bundles, and emitting typeset XDV/SPX
     rather than a source-level LaTeX AST. `docutilsrs::latex_ast` stays pure
     Rust, bundle-free, and immune to TeX catcode hazards (`[0, 1)`, `%`, `&`, `$`).
2. **Optional Lean RPC semantic probe (`$/lean/rpc/*`):**
   - Probe whether the pinned Lean server exposes a stable RPC for declaration
     constants, `sorry` detection, and proof dependencies.
   - Gate any replacement of `:blueprintJson` fields behind field-for-field
     differential tests against `lake build :blueprintJson`.
3. **Parity CI and Python `leanblueprint` deprecation:**
   - Run differential fixture checks comparing `leanblueprintrs` vs Python
     `leanblueprint` outputs (labels, statuses, edges, `lean_decls`, links).
   - Keep Python `leanblueprint` available as an opt-in fallback for at least
     one release cycle after cutover.

## Immediate Next Steps

1. **Start Track 1:** Upgrade `ArboriumLeanAnalyzer` (multi-line docstrings,
   attributes, `namespace`/`section` scopes, fields/constructors, `.lake/`
   exclusion) and close `docutilsrs` + `LeanDomain` directive/role gaps with
   unit and integration fixtures.
2. **Finish Track 1 apidoc:** Add `lakefile.toml`/`lakefile.lean` discovery to
   `sphinx-apidoc-rs --source-mode lean` and wire `.. lean:module:: :source:`
   into `sphinx-build-rs`.
3. **Start Track 2 & Track 3 in parallel:**
   - Track 2: Add `$/lean/fileProgress` handling, `lean-toolchain` cache hashing,
     and the `protected-lean-server` CI job.
   - Track 3: Capture a minimal `:blueprintJson` + `content.tex` + `doc-gen4`
     SQLite fixture and scaffold `src/leanblueprintrs` with the schema, status
     engine, and validator.