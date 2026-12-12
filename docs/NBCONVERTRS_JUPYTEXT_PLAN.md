# nbconvertrs Jupytext Port Plan

## Goal

`nbconvertrs` is the Rust implementation of the optional Markdown and notebook
transforms currently invoked by sustainablefactory's `transform-md` workflow.
It is both a standalone Clap CLI and an in-process library that DocIndex can
invoke before indexing. Notebook structures and serialization are provided by
the `runtimed` `nbformat` crate rather than by a second notebook model.

## Current foundation

- Markdown fenced code cells are converted to nbformat v4 code cells.
- `{raw-cell}` and `raw` fences are converted to raw cells.
- Ordinary Markdown becomes Markdown cells.
- `--transform-cell-split m1` splits Markdown at level-one headings.
- `myst`, `md`, and `markdown` output formats render paired Markdown; `ipynb`
  renders a deterministic nbformat JSON document.
- `docindex index`, `index-chats`, and `index-html` can run this transform
  in-process with `--transform-markdown`, avoiding a child process.
- Existing `.ipynb` files are directly ingestible by DocIndex, including
  runtimed's legacy and v3 upgrade paths.

## Implementation status

Phase 5 implementation checkpoint (commit `89cce20`): native and Python parser
registries and dispatch; fail-closed, request-scoped Python entry-point loading; Python facade
registration for directives, roles, domains, source suffixes, source parsers,
and standard object types; dynamic-domain xref/search dispatch and passive
JSON persistence; metadata-only theme discovery and `--list-themes`;
metadata-only `--list-entry-points`; MyST fallback to registered plugins; and
plugin parser-safety forwarding/filtering are implemented. Review follow-ups
ensure native parser raw nodes obey `raw_enabled`, Python Sphinx `Domain`
subclasses receive `env.domaindata`, domain xrefs use the Sphinx resolver
signature, explicit CLI plugins load before startup events, and `--plugin` is
rejected clearly when using Python fallback. Focused tests cover these paths.

The 100% full-crate branch-coverage requirement remains unmet: the measured
`docutilsrs` branch coverage was 27.62%; the latest Sphinx all-target run
passed with bounded parallelism at 81.02% branch coverage (1,957/10,312
branches missed, with 33 modules at 100% branch coverage). The Sphinx 100%
target and full-crate requirement remain open. `cargo fmt --all -- --check`
also reports pre-existing formatting differences outside this change; the new
discovery module passes a targeted rustfmt check. Treat Phase 5 as still in
progress until the coverage requirement is addressed.

Phase 6 implementation checkpoint: `src/nbconvertrs` is the canonical package
path and the older `src/sustainablefactory/src/transform_md` copy is untouched.
The shared parser-safety policy now covers raw filtering, MIME/resource
extraction, strict resource names, workflow path confinement, and safe atomic
writes. `docutilsrs` has feature-gated native notebook parsing and writing;
A reverse optional dependency from `nbconvertrs` to `docutilsrs` is not viable:
Cargo rejects it as a package cycle, so shared options are mapped at the
`docutilsrs` integration boundary.
`sphinxdocrs` has an optional, default-enabled `nbconvertrs` core extension,
configured source-suffix dispatch, MyST/plain-text modes, and config/CLI
overrides. Phase 6 package tests, targeted Sphinx tests, and no-default-feature
checks pass; the full Sphinx suite was not run. Nightly
`cargo llvm-cov --branch -p nbconvertrs --all-targets` reports 53.36% total
branch coverage (87.09% for `nbconvertrs/src/lib.rs`); the compatibility
binary's duplicate source is not exercised. The original 100% full-crate
branch-coverage requirement remains unmet; 100% must not be reported as
achieved. Phase 6 is committed as `4b7f295` (canonical crate) and `4786389`
(workspace integration).

## Jupytext compatibility phases

### Phase 1 (Tier Ka1): paired Markdown and MyST

Port the behaviors needed by the current sustainablefactory corpus:

- Markdown fenced code cells, including language identifiers and MyST
  `{code-cell}` metadata.
- HTML cell markers: `<!-- #region -->`, `<!-- #markdown -->`,
  `<!-- #raw -->`, and matching end markers.
- Raw cells and preservation of cell boundaries.
- Stable generated cell IDs and deterministic JSON serialization.
- Round-trip tests against representative `.md`, `.myst.md`, and `.ipynb`
  fixtures from `src/jupytext/tests`.

### Phase 2 (Tier Ka2): script formats

Add parsers and writers for Jupytext's light and percent formats:

- Python/R/Julia/MATLAB `# %%` cells.
- Light script `# +` and `# -` markers.
- Language-specific comment prefixes and notebook metadata.
- `py`, `R`, `jl`, and `m` format selection in the CLI.

### Phase 3 (Tier Ka3): metadata and outputs

- Preserve notebook-level kernelspec and language metadata.
- Preserve cell tags, names, attachments, execution counts, and outputs.
- Implement Jupytext-compatible `formats`, `text_representation`, and
  `jupytext` metadata where it is present.
- Add fixture parity tests that compare normalized notebook structures rather
  than incidental JSON key order.

### Phase 4 (Tier Ka4): workflow parity

- Port incremental manifest fingerprints and atomic output replacement from
  `tools/workflow_transform.py`.
- Add `--dry-run`, `--out-format`, and transform configuration loading from
  `_toc.yml`.
- Preserve the `transform-md` compatibility binary while documenting
  `nbconvertrs` as the canonical command.
- Add a Python-to-Rust parity matrix for files that remain delegated to the
  upstream Jupytext implementation.


### Phase 5 (Tier Ka5 — execute first): Discoverable Rust & Python extensions and pluggable parsers

Execute this phase **before** Phase 6 so that `nbconvertrs` can be wired in as
a core extension using the pluggable parser infrastructure rather than adding
more hardcoded format branches to `docutilsrs` or `sphinxdocrs`.

Phase 5 makes non-core extensions installable via `pip` (Python packages /
PyO3 wheels) or `cargo` (Rust crates) discoverable and executable in
`docutilsrs` and `sphinxdocrs` for **roles**, **directives**, **domains**,
**themes**, and **parsers**.

#### 5.0 Architectural rationale: keeping optional parsers out of core `docutilsrs`

Keep heavy or format-specific parsers (`nbconvertrs`, a future `typst` parser,
domain-specific formats) outside `docutilsrs`'s mandatory core dependency set
(gated behind Cargo features, traits, or external extension packages):

1. **Compile time and binary footprint**: core `docutilsrs` only needs rST and
   TeX dependencies; pulling `nbformat`, `serde_json` arbitrary-precision schemas,
   or a `typst` compiler into every downstream build slows incremental builds
   and bloats default wheels.
2. **Acyclic workspace graph**: `myst-md-rs` depends on `docutilsrs`. Externalizing
   other parsers behind traits or optional features avoids dependency cycles.
3. **Uniform security boundary**: every optional/external parser receives
   `docutilsrs::ParserOptions` (`file_insertion_enabled`, `raw_enabled`,
   `root_prefix`, `source_root`, `include_outside_srcroot_patterns`), keeping
   sandboxing policy centralized in core while isolating format-specific attack
   surfaces.
4. **Independent distribution**: third-party parsers (`typst`, `nbconvertrs`,
   etc.) can ship independently via `pip` entry points or `cargo` crates
   without modifying `docutilsrs` core.

#### 5.1 Discovery mechanisms (Rust/`cargo` + Python/`pip`)

Build on ADR 0005 (`docs/adr/0005-plugin-discovery.md`),
`src/sphinxdocrs/python/sphinxdocrs/plugins.py`, and
`src/sphinxdocrs/src/application.rs` (`resolve_rust_equivalent`):

- **`pip`-installable Python and PyO3 (`maturin`) extensions**:
  - Continue using PEP 621 `[project.entry-points]`:
    - `docutilsrs.equivalents` / `sphinxdocrs.equivalents` (ADR 0005 Rust overrides)
    - `sphinx.html_themes` (already queried in `src/sphinxdocrs/src/theme_static.rs:76`)
    - Entry-point groups `docutilsrs.parsers`, `sphinxdocrs.domains`,
      `sphinxdocrs.directives`, and `sphinxdocrs.roles` for discoverable
      extensions (in addition to explicit `conf.py` `extensions = [...]` loaded
      by `SphinxApp::load_extension` in `src/sphinxdocrs/src/application.rs:450`).
  - **Fail-closed discovery security invariant (no implicit code execution)**:
    - Do **not** blindly call `entry.load()` on every installed package in
      `site-packages` on every run; importing arbitrary entry points turns
      parsing an untrusted document into ambient code execution.
    - `docutilsrs.equivalents` / `sphinxdocrs.equivalents` may only resolve
      extension names already requested in `conf.py` `extensions`.
    - `docutilsrs.parsers`, `sphinxdocrs.domains`, `sphinxdocrs.directives`, and
      `sphinxdocrs.roles` must require explicit opt-in (`conf.py` `extensions`,
      CLI `--plugin <name>`, or explicit library registration) before invoking
      `entry.load()`.
    - `--list-themes` must inspect distribution metadata (`ep.name`, `ep.value`,
      package files for `theme.conf`/`theme.toml`) without calling `ep.load()`
      on unrequested theme modules.
  - A Rust extension packaged as a PyO3 wheel via `maturin` uses the same
    `importlib.metadata.entry_points()` path with no fragile unstable Rust ABI.
- **`cargo`-installable / compile-time Rust extensions**:
  - Define lightweight registration traits in `docutilsrs` (`NativeSourceParser`)
    and `sphinxdocrs` (`NativeExtensionPlugin`) plus explicit registration
    APIs (`docutilsrs::plugins::register_native_parser`,
    `SphinxApp::register_native_extension`) so Rust crates linked via Cargo
    dependencies or optional features plug into the same runtime registries as
    built-in extensions (`src/sphinxdocrs/src/extensions/mod.rs`).

#### 5.2 Roles and directives (`PyAppFacade` + `docutilsrs::plugins` + `myst-md-rs`)

Current gap: `PyAppFacade::add_directive` (`src/sphinxdocrs/src/app_facade.rs:640`)
and `PyAppFacade::add_role` (`src/sphinxdocrs/src/app_facade.rs:649`) are no-op
stubs, while `docutilsrs::plugins` (`src/docutilsrs/src/plugins.rs:564-605`)
already implements `register_native_directive`, `register_python_directive`,
`register_native_role`, and `register_python_role`.

1. **Directives**:
   - Wire `PyAppFacade::add_directive(name, directive_obj)`:
     - Extract class name and call `self.registry.borrow_mut().add_directive(name, class_name)`
       (matching `src/sphinxdocrs/src/registry.rs:475`).
     - Register `directive_obj` into `docutilsrs::plugins::register_python_directive`.
   - **Close existing plugin sandbox bypasses in `src/docutilsrs/src/plugins.rs`
     and `src/docutilsrs/src/parser.rs`**:
     - `src/docutilsrs/src/parser.rs:2332-2342` currently calls
       `invoke_native_directive` and `invoke_python_directive` without passing
       `opts.security` (`&ParserOptions`), `opts.base_dir`, or `opts.include_depth`,
       and `parse_plugin_rst` (`src/docutilsrs/src/plugins.rs:196`) calls
       `parse_plugin_blocks` -> `parse_blocks(lines, 0, 0)` (which resets
       `ParserOptions::default()` and `include_depth = 0`). Update
       `invoke_native_directive`, `invoke_python_directive`, and `parse_plugin_rst`
       to thread `&ParserOptions`, `base_dir`, and `include_depth + 1` (enforcing
       the `>= 16` recursion cap).
     - `DocutilsRsStateMachine.nested_parse` (`src/docutilsrs/src/plugins.rs:226-237`)
       currently builds `docutils.parsers.rst.Parser` with `get_default_settings(Parser)`
       (`file_insertion_enabled=True, raw_enabled=True`). Populate
       `settings.file_insertion_enabled`, `settings.raw_enabled`, and
       `settings.root_prefix` from `&ParserOptions` — and **fail closed**: if
       `options.source_root.is_some()`, force Python `settings.file_insertion_enabled = False`
       unless Python file reads pass through a Rust `check_include_source_root`
       callback (upstream Python `docutils` does not enforce `source_root` or
       `include_outside_srcroot_patterns`).
     - Post-filter returned blocks/nodes (`Block::Raw`, `NodeKind::Raw`) in
       `invoke_native_directive` and `invoke_python_directive` /
       `python_node_to_block` when `!options.raw_enabled` (emit a level-2
       warning/SystemMessage instead), and prevent plugins from overriding
       security checks on `include`, `literalinclude`, `raw`, or `csv-table`
       without enforcing `ParserOptions`.
   - In `myst-md-rs` (`src/myst-md-rs/src/directives.rs`), fall back to
     `docutilsrs::plugins::invoke_native_directive` / `invoke_python_directive`
     when a `{directive}` name is not built-in and is registered in
     `docutilsrs::plugins`, forwarding `DoctreeOptions::parser_options()`.
2. **Roles**:
   - Wire `PyAppFacade::add_role(name, role_fn)` and add `add_generic_role(name, nodeclass)`
     on `PyAppFacade`:
     - Record in `self.registry.borrow_mut().add_role(name, class_name)`.
     - Register `role_fn` into `docutilsrs::plugins::register_python_role`.
   - Ensure `BuildEnvironment::parse_source_with_dependencies` (`src/sphinxdocrs/src/environment.rs:1102`)
     and `myst-md-rs` role lowering consult `docutilsrs::plugins::invoke_native_role` /
     `invoke_python_role` for extension-registered roles.

#### 5.3 Dynamic `DomainsContainer` for extension domains

Reference `**Deferred**` markers:
- `src/sphinxdocrs/src/environment.rs:42` (`dynamic DomainsContainer for extension-registered domains`)
- `src/sphinxdocrs/src/domains/mod.rs:32` (`PyAppFacade.add_domain`)
- `src/sphinxdocrs/src/registry.rs:21` (`PyAppFacade` domain stub)

Current state: `BuildEnvironment` (`src/sphinxdocrs/src/environment.rs:414-430`)
holds 8 fixed domain fields (`std_domain`, `rst_domain`, `py_domain`,
`js_domain`, `c_domain`, `cpp_domain`, `rust_domain`, `lean_domain`),
`Domain` (`src/sphinxdocrs/src/domains/mod.rs:248`) is not used for `dyn`
dispatch, and `resolve_xref_nodes_with_builder` (`src/sphinxdocrs/src/environment.rs:4944`)
only resolves hardcoded domain/reftype pairs.

Implementation steps:
1. **Object-safe `DynamicDomain` trait** in `src/sphinxdocrs/src/domains/mod.rs`:
   - Methods: `name(&self) -> &str`, `directive_names(&self) -> Vec<String>`,
     `role_names(&self) -> Vec<String>`, `resolve_xref(&self, env: &BuildEnvironment, fromdocname: &str, reftype: &str, target: &str) -> Option<XrefTarget>`,
     `get_objects(&self) -> Vec<ObjectEntry>`, `clear_doc(&mut self, docname: &str)`,
     `snapshot_json(&self) -> serde_json::Value`,
     `restore_json(&mut self, data: &serde_json::Value)`.
2. **`DomainsContainer` on `BuildEnvironment`** (`src/sphinxdocrs/src/environment.rs`):
   - Keep the 8 fast typed fields for built-in domains, and add
     `pub custom_domains: HashMap<String, Box<dyn DynamicDomain>>` alongside
     `custom_domain_data: BTreeMap<String, serde_json::Value>` in `PersistedEnv`
     so `environment.json` round-trips cleanly.
   - **Deserialization safety**: treat `custom_domain_data` in
     `environment.json` as passive JSON data only; never dynamically import or
     instantiate Python domain classes based solely on keys inside a cached
     `environment.json` (only domains loaded by active `conf.py` `extensions`
     may hydrate from `custom_domain_data`).
3. **`PythonDomainAdapter`** (new helper in `src/sphinxdocrs/src/domains/` or
   `src/sphinxdocrs/src/app_facade.rs`):
   - Wraps a Python `sphinx.domains.Domain` class/instance passed to
     `PyAppFacade::add_domain(domain_cls)`:
     - Reads `domain_cls.name`, `domain_cls.directives`, `domain_cls.roles`,
       and registers `<domain>:<dir>` / `<domain>:<role>` into
       `SphinxComponentRegistry` and `docutilsrs::plugins`.
     - Delegates `resolve_xref` and `get_objects` to the Python domain instance
       via `Python::try_attach`.
4. **Wire `PyAppFacade::add_domain` and `add_object_type`**
   (`src/sphinxdocrs/src/app_facade.rs:658`, `src/sphinxdocrs/src/registry.rs:508`):
   - Replace the no-op `add_domain` stub so it records in `self.registry` and
     registers a `PythonDomainAdapter` into `BuildEnvironment::custom_domains`.
   - Implement `PyAppFacade::add_object_type(directivename, rolename, ...)` to
     register into `registry.object_types` and `StdDomain::note_object`.
5. **Dispatch in `resolve_xref_nodes_with_builder` and `search.rs`**:
   - In `src/sphinxdocrs/src/environment.rs:4944`, when a `PendingXref` /
     `NodeKind::PendingXref` has a domain name not handled by the 8 built-in
     fields, look up `self.custom_domains.get(&domain)` and invoke `resolve_xref`.
   - Include `custom_domains` objects in `src/sphinxdocrs/src/search.rs`
     object indexing.

#### 5.4 Themes discovery and `--list-themes` CLI option

Current state:
- `SphinxComponentRegistry::html_themes` (`src/sphinxdocrs/src/registry.rs:133, 422-442`)
  and `SphinxConfig::registered_themes()` (`src/sphinxdocrs/src/config.rs:913`)
  already pass `app.add_html_theme` themes.
- `src/sphinxdocrs/src/theme_static.rs:58-87` (`RESOLVE_PY`) already resolves
  themes from: (1) `registered_themes`, (2) `html_theme_path`, (3) Sphinx
  built-in `themes/`, and (4) `importlib.metadata.entry_points(group="sphinx.html_themes")`.
- `sphinx-build-rs` has no `--list-themes` CLI option yet.

Implementation steps:
1. Add `pub struct ThemeInfo { pub name: String, pub source: String, pub path: Option<PathBuf> }`
   and `pub fn list_available_themes(config: Option<&SphinxConfig>, registered: &[(String, PathBuf)], confdir: Option<&Path>) -> Vec<ThemeInfo>`
   in `src/sphinxdocrs/src/theme_static.rs`:
   - Include the native embedded theme (`sphinxdocrs_basic` from `src/sphinxdocrs/src/theme.rs`).
   - Include `registered` themes (`app.add_html_theme`).
   - Scan `html_theme_path` directories for subdirectories containing
     `theme.conf` or `theme.toml` (confining resolved paths within each
     configured `html_theme_path` root and rejecting symlink escapes outside
     `confdir` when `source_root` policy applies).
   - When Python is available, scan Sphinx's built-in `themes/` directory and
     discover `importlib.metadata.entry_points(group="sphinx.html_themes")`
     via distribution metadata (`ep.name` + distribution files/paths) **without**
     calling `ep.load()` on unrequested packages; fail soft (return native/local
     themes only) if Python or `sphinx` is absent.
2. Add `--list-themes` (`ArgAction::SetTrue`) to `build_parser()` in
   `src/sphinxdocrs/src/build/parser.rs` and `list_themes: bool` to `BuildArgs`
   in `src/sphinxdocrs/src/build/args.rs`:
   - Make `sourcedir` and `outputdir` `required_unless_present("list_themes")`
     in `build_parser()` so `sphinx-build-rs --list-themes` works standalone
     without positional directories (and **must not** execute `./conf.py` from
     CWD unless `-c <confdir>` or `sourcedir` is explicitly supplied).
3. Handle `parsed.list_themes` in `src/sphinxdocrs/src/bin/sphinx_build.rs`
   (alongside `--scan-requirements`): print discovered themes (name + source),
   one per line, and exit `0`.

#### 5.5 Pluggable parser infrastructure (`docutilsrs` + `sphinxdocrs`, e.g. `nbconvertrs`, future `typst`)

Current state: `SphinxComponentRegistry::add_source_parser`
(`src/sphinxdocrs/src/registry.rs:248`) stores `(filetype -> class_name)` only;
`BuildEnvironment::parse_source_with_dependencies`
(`src/sphinxdocrs/src/environment.rs:1145`) only switches on hardcoded
`"rst"`, `"myst"`, `"tex"`, and `.ipynb`; and `docutilsrs` has a closed
`DocumentFormat` enum (`Rst`, `Tex`) in `src/docutilsrs/src/lib.rs:58`.

Implementation steps:
1. **Native parser trait & registry in `src/docutilsrs/src/plugins.rs`**:
   - Define:
     - `pub struct ParsedSource { pub tree: Doctree, pub included_files: Vec<PathBuf> }`
     - `pub trait NativeSourceParser: Send + Sync`:
       - `fn name(&self) -> &str`
       - `fn supported_filetypes(&self) -> &[&str]`
       - `fn suffixes(&self) -> &[&str]`
       - `fn parse(&self, source: &str, source_path: &str, options: &crate::ParserOptions) -> Result<ParsedSource, String>`
   - Add `register_native_parser`, `has_native_parser(filetype)`,
     `invoke_native_parser(filetype, source, source_path, options)`, and
     `discover_parser_for_suffix(suffix)` in `src/docutilsrs/src/plugins.rs`.
   - Wire `docutilsrs::parse_document_with_options` (`src/docutilsrs/src/lib.rs:82`)
     and `DocumentFormat::Custom(String)` (plus `DocumentFormat::from_path`
     fallback to `plugins::discover_parser_for_suffix`) so registered native
     parsers execute through the same `ParserOptions` contract without modifying
     `docutilsrs` core.
2. **Core extension & Python parser bridge in `src/sphinxdocrs/`**:
   - Add a `SphinxSourceParser` / extension parser hook on `BuildEnvironment`
     (or `SphinxComponentRegistry`) so core extensions such as `nbconvertrs`
     (Phase 6) can register a parser that has access to `SphinxConfig` (for
     settings such as `nb_markdown_format`, `myst_*`, `sphinx_compat`) as well
     as `ParserOptions`.
   - Implement `PyAppFacade::add_source_suffix(suffix, filetype, override_=false)`
     and `PyAppFacade::add_source_parser(parser_cls, override_=false)` in
     `src/sphinxdocrs/src/app_facade.rs` calling
     `self.registry.borrow_mut().add_source_suffix` / `add_source_parser`,
     storing the Python parser class in a `PyParserRegistry`, and syncing
     `registry.source_suffix` into `BuildEnvironment::config` before
     `find_files()`.
   - Update `BuildEnvironment::parse_source_with_dependencies`
     (`src/sphinxdocrs/src/environment.rs:1096`) dispatch order:
     1. Built-in core parsers (`"rst"`, `"myst"`, `"tex"`).
     2. Registered Sphinx extension / `docutilsrs::plugins::invoke_native_parser`
        Rust parsers (where core extensions like `nbconvertrs` and future Cargo
        crates like `typst` plug in).
     3. Registered Python `PyParserRegistry` / explicitly opted-in
        `docutilsrs.parsers` entry-point parsers (instantiating the Python parser,
        running `parse(source, document)` with `ParserOptions` mapped to
        `document.settings`, forcing Python `file_insertion_enabled = False`
        when `source_root.is_some()` unless Python file reads pass through a
        Rust `check_include_source_root` hook, lowering the returned `docutils`
        document tree via `docutilsrs::plugins::python_node_to_block`, and
        stripping/rejecting `nodes.raw` when `!raw_enabled`).
3. **Future `typst` parser packaging**:
   - Once `NativeSourceParser` + `docutilsrs.parsers` entry-point dispatch
     exists, a future `typst` parser (`typst-docutils-rs` or Python
     `sphinxcontrib-typst`) plugs in cleanly via `pip` or `cargo` without
     modifying `environment.rs` or `docutilsrs` core.

#### 5.6 Phase 5 verification commands

```bash
cargo test -p docutilsrs --test directive_registry --test extension_node
cargo test -p sphinxdocrs --test registry --test events_app --test roles --test cli_bins
cargo run -p sphinxdocrs --bin sphinx-build-rs -- --list-themes
```
Add targeted tests for:
- `PyAppFacade::add_directive` / `add_role` executing inside RST and MyST builds.
- `PyAppFacade::add_domain` resolving a custom `<domain>:<role>` xref and
  round-tripping `custom_domain_data` through `environment.json`.
- `sphinx-build-rs --list-themes` listing `sphinxdocrs_basic`, `html_theme_path`
  themes, `add_html_theme` themes, and mocked/installed `sphinx.html_themes`
  entry points.
- `add_source_suffix` + `add_source_parser` parsing a custom extension (both a
  native `NativeSourceParser` fixture and a Python `Parser` fixture) while
  enforcing `--no-raw` / `--no-file-insertion`.


### Phase 6 (Tier Ka6 — execute second): `nbconvertrs` core extension with pluggable parser

`nbconvertrs` is an implementation of `jupytext` and `jupyter nbconvert` built on
`runtimed`'s `nbformat` crate (`src/runtimed/crates/nbformat`). Building on the
Phase 5 extension and pluggable-parser infrastructure, Phase 6 implements
`nbconvertrs` support in `docutilsrs` and `sphinxdocrs` as a **core extension**
with a **pluggable parser**, keeping `nbconvertrs` optional via feature flags and
removing hardcoded `.ipynb` branching from `BuildEnvironment`.

Execute Phase 6 in the following sequential steps so each step compiles and
passes its targeted tests before moving to the next.

#### 6.0 Crate path consolidation (`nbconvertrs`)

Currently `Cargo.toml`, `src/sphinxdocrs/Cargo.toml`, `src/docindexrs-native/Cargo.toml`,
and `src/docindexrs-cli/Cargo.toml` depend on `nbconvertrs` at
`src/sustainablefactory/src/transform_md`, while `src/nbconvertrs/` is an
identical untracked copy.

- Keep `src/sustainablefactory/src/transform_md` and `src/nbconvertrs`
  synchronized after every edit, **or** consolidate onto one canonical path
  (update `[workspace].members` in `Cargo.toml` plus the path dependencies in
  `src/sphinxdocrs/Cargo.toml`, `src/docindexrs-native/Cargo.toml`, and
  `src/docindexrs-cli/Cargo.toml`). Do not allow edits to drift between the
  two directories.

#### 6.1 Safe parser safety options in `nbconvertrs`

Implement the full set of common options documented in
`src/docutilsrs/docs/rst-parser-options.md` in `nbconvertrs` (matching
`docutilsrs::ParserOptions` in `src/docutilsrs/src/cli.rs` and
`myst_md_rs::DoctreeOptions` in `src/myst-md-rs/src/doctree.rs`), across the
library API, CLI (`nbconvertrs` and `transform-md`), workflow manifest/`_toc.yml`
loaders, and the `nbconvertrs` extension/pluggable parser:

1. **Shared option model (`ParserSafetyOptions` / `TransformOptions` / `ExportOptions`)**
   in `src/sustainablefactory/src/transform_md/src/lib.rs` (and `Cargo.toml`):
   - Define `#[derive(Debug, Clone, PartialEq, Eq)] pub struct ParserSafetyOptions`
     with `Default` matching `docutilsrs::ParserOptions`:
     - `pub file_insertion_enabled: bool` (default: `true`)
     - `pub raw_enabled: bool` (default: `true`)
     - `pub root_prefix: Option<PathBuf>` (default: `None`)
     - `pub source_root: Option<PathBuf>` (default: `None`)
     - `pub include_outside_srcroot_patterns: Vec<String>` (default: empty)
   - Embed `pub safety: ParserSafetyOptions` in `TransformOptions` (which
     currently only has `cell_split`; implement `Default`).
   - Embed `pub safety: ParserSafetyOptions` in `ExportOptions` (remove `Copy`
     from `ExportOptions`, keep `Clone`, and update callers if needed).
   - Add an optional `docutils` feature in `nbconvertrs`'s `Cargo.toml`
     (`docutils = ["dep:docutilsrs"]`, off by default so standalone `nbconvertrs`
     and `docindexrs` stay lightweight and avoid circular dependencies with
     `docutilsrs`'s `notebooks` feature) gating:
     - `From<&docutilsrs::ParserOptions> for ParserSafetyOptions`
     - `From<docutilsrs::ParserOptions> for ParserSafetyOptions`
     - `TransformOptions::with_parser_options(&docutilsrs::ParserOptions)`
     - `ExportOptions::with_parser_options(&docutilsrs::ParserOptions)`
   - Update existing struct literal constructions of `TransformOptions { cell_split: ... }`
     to include `..TransformOptions::default()` in:
     - `src/sustainablefactory/src/transform_md/src/main.rs`
     - `src/sustainablefactory/src/transform_md/src/lib.rs`
     - `src/docindexrs-cli/src/main.rs` (lines ~367, ~387, ~423)

2. **Per-option enforcement & hardening semantics** in
   `src/sustainablefactory/src/transform_md/src/lib.rs`:
   - `raw_enabled` (`--raw-enabled` / `--no-raw`):
     - Add `script_to_notebook_with_options` (taking `&TransformOptions`) so
       script `[raw]` cells cannot bypass `--no-raw` (`script_to_notebook`
       delegates with `TransformOptions::default()`).
     - Gate parsing of raw cells (`{raw-cell}`, `raw` fences, `<!-- #raw -->`
       regions, script `[raw]` cells) in `markdown_to_notebook`,
       `script_to_notebook_with_options`, and `source_to_notebook`: when
       `raw_enabled == false`, reject or strip raw cells per explicit policy and
       document it in `nbconvertrs.md` and tests.
     - Gate exporting raw cells (`Cell::Raw`) and raw active MIME payloads
       (`text/html`, `application/javascript`, `text/javascript`, and
       `image/svg+xml` which can carry `<script>`/`onload` handlers unless
       sanitized) in `extract_resources` and `BasicExporter::export`, plus
       `notebook_to_rst`, `notebook_to_asciidoc`, `notebook_to_markdown`, and
       `notebook_to_html` (never emitting unescaped HTML/script or `.. raw::`
       payloads when `raw_enabled == false`).
     - **Prevent directive/fence breakout injection**: sanitize `language` /
       fence-info strings in `notebook_to_markdown`, `notebook_to_rst`,
       `notebook_to_asciidoc`, and `notebook_to_html` (reject or strip `\r`,
       `\n`, backticks, and directive/comment delimiters so untrusted
       `cell.metadata["language"]` such as `"python\n\n.. raw:: html"` cannot
       break out of a code cell into raw/include directives). Likewise sanitize
       `-->` in `html_region_start` comments and `---` lines in YAML front
       matter so untrusted notebook/cell metadata cannot break out into MyST
       directives.
   - `file_insertion_enabled` (`--file-insertion-enabled` / `--no-file-insertion`):
     - Disables external file reading/inclusion during conversion, export, and
       workflow runs (external attachment/asset loading, `file://` URIs, custom
       template loading from disk, include/transclusion directives, and
       external workflow source/output path resolution). Remote `http(s)://`
       fetches remain disabled (`nbconvertrs` performs no network I/O).
     - Add `source_to_notebook_with_options` / `export_notebook_with_options` /
       `transform_file_with_options` helpers so callers pass `ParserSafetyOptions`
       uniformly.
   - `root_prefix` (`--root-prefix <dir>`):
     - Prepend `root_prefix` when an included or referenced asset path starts
       with `/`, mirroring `docutilsrs::ParserOptions::root_prefix` and
       `myst_md_rs::DoctreeOptions::root_prefix`.
   - `source_root` (`--source-root <dir>`) and
     `include_outside_srcroot_patterns` (`--include-outside-srcroot-patterns <glob>`):
     - Confine filesystem reads and referenced relative paths (external
       attachments/resources, `--indir` inputs, `--sync` pairs, `_toc.yml`
       `manifest`/`source` paths, and manifest `record.source`/`record.outputs`
       paths) inside `source_root` when `Some(dir)` is set, permitting explicit
       glob exceptions relative to `source_root` (or absolute) such as
       `../README.md`.
     - **Always confine manifest and workflow paths**: even when `--source-root`
       is omitted on the CLI, `transform_manifest_with_options` and
       `load_workflow_config` must confine `record.source` to
       `manifest.source_root`, `record.outputs` to `manifest.output_dir`, and
       `_toc.yml` `manifest` paths to the config directory using
       `check_include_source_root` (rejecting absolute paths and `..` escapes
       unless explicitly allowlisted via `include_outside_srcroot_patterns`).
     - **Harden temp files and attachment names**:
       - Replace `safe_resource_path`'s silent `..` flattening (`lib.rs:1633`)
         with strict validation that rejects `..`, absolute roots/prefixes,
         backslashes, and NUL bytes with `TransformError::Configuration`.
       - Replace predictable `.{name}.tmp-{pid}` in `atomic_write`
         (`lib.rs:1899`) and `unique_temp_dir` (`lib.rs:2081`) with
         `tempfile::NamedTempFile::new_in(parent)` and
         `tempfile::Builder::new().tempdir_in(root)` (`O_EXCL` + CSPRNG) to
         prevent symlink/TOCTOU clobber races under concurrent or shared runs.
       - Replace `.unwrap()` / `.expect()` in `notebook_to_markdown`
         (`serde_yaml::to_string`) and `extract_resources` (`serde_json::to_value`)
         with fallible `TransformError` propagation so malformed inputs cannot
         panic (DoS).
     - Port and harden `glob_match` and `check_include_source_root` from
       `src/docutilsrs/src/cli.rs` (also fixing `src/docutilsrs/src/cli.rs:206`):
       - Reject NUL bytes and control characters in paths.
       - Segment-by-segment glob matching where `*`, `**`, `?`, and `[...]`
         never match `..` (so `../**/*.md` cannot climb to `../../`).
       - Canonicalize `source_root` and existing target paths before prefix or
         glob checks so symlinks inside `source_root` pointing outside cannot
         bypass `include_outside_srcroot_patterns`.
       - **Ancestor canonicalization for non-existent paths**: when
         `target_path` does not exist yet, canonicalize the deepest existing
         ancestor directory and re-append the remaining normalized components
         rather than relying only on `lexical_normalize(target_path)` (which
         misses a symlinked parent directory inside `source_root` pointing
         outside, such as `source_root/sub -> /etc`).

3. **CLI and documentation parity**:
   - Add the `rst-parser-options.md` flags to `Args` in
     `src/sustainablefactory/src/transform_md/src/main.rs` (shared with
     `src/transform_md.rs`):
     - `--no-file-insertion` and `--file-insertion-enabled` (`--no-file-insertion`
       takes precedence, matching `docutilsrs::cli::CommonOptions::file_insertion_is_enabled`)
     - `--no-raw` and `--raw-enabled` (`--no-raw` takes precedence, matching
       `docutilsrs::cli::CommonOptions::raw_is_enabled`)
     - `--root-prefix <DIR>`
     - `--source-root <DIR>`
     - `--include-outside-srcroot-patterns <GLOB>` (repeatable and
       comma-delimited via `clap::ArgAction::Append` and `value_delimiter = ','`)
   - Update `src/sustainablefactory/src/transform_md/docs/nbconvertrs.md` (and
     `src/nbconvertrs/docs/nbconvertrs.md`) to document these shared parser
     safety options matching `src/docutilsrs/docs/rst-parser-options.md`.

#### 6.2 Optional `nbconvertrs` feature flags in `docutilsrs` and `sphinxdocrs`

- **`src/docutilsrs/Cargo.toml`**:
  - Add optional dependencies:
    - `nbconvertrs = { path = "../sustainablefactory/src/transform_md", optional = true }`
    - `nbformat = { workspace = true, optional = true }`
  - Add Cargo feature `notebooks = ["dep:nbconvertrs", "dep:nbformat"]` (keep
    `--no-default-features` compiling cleanly by gating `notebook_parser` /
    `notebook_writer` with `#[cfg(feature = "notebooks")]`).
  - **Dependency-direction rule**: `src/myst-md-rs/Cargo.toml` already depends
    on `docutilsrs`. Therefore `docutilsrs` **must not** depend on `myst-md-rs`.
- **`src/sphinxdocrs/Cargo.toml`**:
  - Change `nbconvertrs` and `nbformat` from mandatory dependencies to
    `optional = true`.
  - Add feature `notebooks = ["dep:nbconvertrs", "dep:nbformat", "docutilsrs/notebooks"]`
    and include `"notebooks"` in `default = [...]`.
  - Gate `src/sphinxdocrs/src/extensions/nbconvertrs.rs` (and any notebook
    helper hooks) with `#[cfg(feature = "notebooks")]`.

#### 6.3 Pluggable `NotebookSourceParser` and `notebook_writer.rs` in `docutilsrs`

Create the two new modules in `src/docutilsrs/src/` behind
`#[cfg(feature = "notebooks")]` and export them from `src/docutilsrs/src/lib.rs`:

1. **`src/docutilsrs/src/notebook_parser.rs`** (modeled on `latex_ast.rs` and `parser.rs`):
   - Define:
     - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)] pub enum NotebookMarkdownMode { #[default] Myst, Text }`
     - `#[derive(Debug, Clone, Default)] pub struct NotebookParseOptions { pub markdown_mode: NotebookMarkdownMode, pub input_format: Option<String>, pub parser_options: crate::ParserOptions }`
     - `pub fn parse_notebook_to_doctree(source: &str, source_path: &str) -> Result<Doctree, String>`
     - `pub fn parse_notebook_to_doctree_with_options(source: &str, source_path: &str, options: &NotebookParseOptions) -> Result<Doctree, String>`
     - `pub struct NotebookSourceParser` implementing Phase 5's
       `crate::plugins::NativeSourceParser` trait:
       - `name()`: `"nbconvertrs"`
       - `supported_filetypes()`: `&["notebook", "nbconvertrs", "ipynb", "py:percent", "py:light", "r:percent", "r:light", "jl:percent", "jl:light", "m:percent", "m:light"]`
       - `suffixes()`: `&[".ipynb"]` (plus script suffixes when explicitly mapped)
       - `parse(source, source_path, options)` calls `parse_notebook_to_doctree_with_options`
         forwarding `options: &ParserOptions`.
     - `pub fn register_notebook_parser()` calling
       `crate::plugins::register_native_parser(Box::new(NotebookSourceParser::default()))`
       (idempotent via `OnceLock`).
   - Implementation rules inside `parse_notebook_to_doctree_with_options`:
     - Determine input format from `options.input_format` or
       `nbconvertrs::detect_input_format(Path::new(source_path), source)`.
     - Parse `.ipynb` (via `nbconvertrs::source_to_notebook_with_options(..., "ipynb", ...)`
       so `nbformat` Legacy/V3/V4NonConformant upgrades apply) or any
       input-capable `nbconvertrs` format (`myst`, `py:percent`, `py:light`,
       `r:percent`, `jl:percent`, `m:percent`, `qmd`, `pandoc`, etc.) into
       `nbformat::v4::Notebook`, passing `ParserSafetyOptions` derived from
       `options.parser_options`.
     - Lower each `nbformat::v4::Cell` into the `Doctree` arena:
       - `Cell::Code`: emit `NodeKind::LiteralBlock { classes: format!("code {lang}"), ... }`
         (passing tokens through `crate::code_block` / `pygmentsrs` when
         `syntax-highlighting` is enabled).
       - `Cell::Raw`: if `!options.parser_options.raw_enabled`, omit or emit a
         level-2 `NodeKind::SystemMessage` (`"raw content is disabled"`);
         otherwise emit `NodeKind::Raw { format: ..., text: ... }`.
       - `Cell::Markdown`:
         - When `markdown_mode == NotebookMarkdownMode::Text`: emit plain
           `NodeKind::Paragraph` / `NodeKind::Text` blocks split on blank lines
           (no MyST/directive/HTML parsing).
         - When `markdown_mode == NotebookMarkdownMode::Myst`: lower basic
           headings/paragraphs/fences natively in `docutilsrs` (keeping
           `docutilsrs` free of a `myst-md-rs` dependency); `sphinxdocrs`'s
           core extension (6.4) handles full `myst-md-rs` lowering when
           `nb_markdown_format == "myst"`.
   - Through Phase 5's `NativeSourceParser` dispatch in
     `docutilsrs::parse_document_with_options` (and `DocumentFormat::from_path`
     consulting `plugins::discover_parser_for_suffix` once `register_notebook_parser()`
     is called), `docutilsrs` gains `.ipynb`/notebook support without hardcoding
     a `Notebook` variant into core `DocumentFormat`.

2. **`src/docutilsrs/src/notebook_writer.rs`**:
   - Export `pub fn notebook(tree: &Doctree) -> Result<String, String>` (JSON
     `.ipynb`) and `pub fn notebook_with_format(tree: &Doctree, format: &str) -> Result<String, String>`
     (delegating serialization to `nbconvertrs::notebook_to_json` or
     `nbconvertrs::export_notebook`).
   - Walk `tree` and map `Doctree` nodes to `nbformat::v4::Cell` values:
     - `Section` / `Title` -> Markdown heading (`#` * depth) cell.
     - `LiteralBlock` with `code` class -> `Cell::Code` with language metadata.
     - `Raw` -> `Cell::Raw`.
     - `Paragraph`, `BulletList`, `EnumeratedList`, `BlockQuote`, `Admonition`,
       and other text-bearing blocks -> `Cell::Markdown`.
   - Optionally add `src/docutilsrs/src/bin/rst2ipynb.rs` (`[[bin]]` gated by
     `required-features = ["notebooks"]`) mirroring `src/docutilsrs/src/bin/rst2html5.rs`
     (calling `register_notebook_parser()` at startup).

#### 6.4 `nbconvertrs` as a core `sphinxdocrs` extension (`src/sphinxdocrs/src/extensions/nbconvertrs.rs`, `conf.py`, CLI)

1. **`conf.py` options in `src/sphinxdocrs/src/config.rs`**:
   - Register in `SphinxConfig::register_builtin_options()` (or via the core
     extension defaults):
     - `nb_markdown_format`: `ConfigVal::Str("myst".into())` (`RebuildKind::Env`) —
       `"myst"` (parse notebook Markdown cells as MyST Markdown via `myst-md-rs`)
       or `"txt"` / `"text"` (parse notebook Markdown cells as plain text via
       `docutilsrs::notebook_parser` with `NotebookMarkdownMode::Text`).
     - `nb_input_format`: `ConfigVal::Str(String::new())` (`RebuildKind::Env`) —
       optional `nbconvertrs` input format override (e.g. `"py:percent"`),
       empty string means auto-detect via `nbconvertrs::detect_input_format`.
     - `nb_cell_split`: `ConfigVal::Str(String::new())` (`RebuildKind::Env`) —
       forwarded to `nbconvertrs::TransformOptions::cell_split` (e.g. `"m1"`).
   - Add typed getters on `SphinxConfig`: `nb_markdown_format(&self) -> String`,
     `nb_input_format(&self) -> Option<String>`, `nb_cell_split(&self) -> Option<String>`.

2. **CLI parameters in `src/sphinxdocrs/src/build/parser.rs`, `args.rs`, and `bin/sphinx_build.rs`**:
   - Add `--nb-markdown-format <myst|txt>` and `--nb-cell-split <POLICY>`
     (reusing `nbconvertrs`'s `--transform-cell-split` semantics) to
     `build_parser()` in `src/sphinxdocrs/src/build/parser.rs`, `BuildArgs` in
     `src/sphinxdocrs/src/build/args.rs`, and inject them into `confoverrides`
     alongside `-D` overrides in `src/sphinxdocrs/src/bin/sphinx_build.rs`
     (so `-D nb_markdown_format=txt` and `--nb-markdown-format txt` behave
     identically).

3. **Core extension `src/sphinxdocrs/src/extensions/nbconvertrs.rs`** (gated by
   `#[cfg(feature = "notebooks")]` and wired into `src/sphinxdocrs/src/extensions/mod.rs`
   alongside `bibtex`, `docindex`, `lean_blueprint`, and `webmcp`):
   - Define `pub const METADATA: BuiltinMetadata` (`name: "sphinxdocrs::extensions::nbconvertrs"`,
     aliases `"sphinxdocrs.extensions.nbconvertrs"` and `"nbconvertrs"`,
     toggleable via `SPHINXDOCRS_NBCONVERTRS` just like `SPHINXDOCRS_BIBTEX`).
   - In `pub fn setup(app: &mut SphinxApp) -> Result<(), AppError>`:
     - Call `docutilsrs::notebook_parser::register_notebook_parser()`.
     - Register `"notebook"`, `"nbconvertrs"`, and supported `nbconvertrs`
       format names (`"py:percent"`, `"py:light"`, `"r:percent"`, `"jl:percent"`,
       `"m:percent"`, etc.) in `app.registry.add_source_parser(...)` and add
       default `".ipynb" -> "notebook"` in `app.registry.add_source_suffix(..., false)`
       (without overriding explicit `conf.py` `source_suffix` mappings).
     - Register the pluggable Sphinx notebook parser handler (Phase 5.5) into
       `BuildEnvironment` / `SphinxComponentRegistry`:
       - Build `nbconvertrs::ParserSafetyOptions` and `TransformOptions` /
         `ExportOptions` from `SphinxConfig` (`file_insertion_enabled()`,
         `raw_enabled()`, `root_prefix()`, `source_root` = `if sphinx_compat { None } else { Some(srcdir.clone()) }`,
         `include_outside_srcroot_patterns()`, `nb_cell_split()`). Note:
         `sphinx_compat = true` (or `SPHINXDOCRS_COMPAT=1`) relaxes `source_root`
         confinement to match upstream Sphinx/MyST-Parser; untrusted builds must
         keep the default `sphinx_compat = false`.
       - Convert source to `nbformat::v4::Notebook` using `nbconvertrs::source_to_notebook_with_options`
         (detecting format from `nb_input_format`, `parser_name`, or `nbconvertrs::detect_input_format`).
       - Branch on `config.nb_markdown_format().as_str()`:
         - `"myst"` (default): export to MyST Markdown via
           `nbconvertrs::export_notebook_with_options(&notebook, "myst", export_options)`
           (with sanitized code-fence `language` and metadata comments) and
           parse with `myst_md_rs::parse_to_doctree_with_registered_roles_and_dependencies`
           using `myst_doctree_options(&myst_parser_options)` — ensuring
           `raw_enabled`, `file_insertion_enabled`, `root_prefix`,
           `source_root`, and `include_outside_srcroot_patterns` also flow into
           nested `{eval-rst}` blocks (returning both `tree` and `included_files`).
         - `"txt"` | `"text"`: invoke `docutilsrs::plugins::invoke_native_parser`
           (`NotebookSourceParser` with `NotebookMarkdownMode::Text` and
           `myst_parser_options`, guaranteeing zero directive, role, or raw-HTML
           interpretation in Markdown cells).
         - Anything else: return `Err(BuildError::Other(format!("unknown nb_markdown_format {other:?}; expected 'myst' or 'txt'")))`.
   - In `SphinxApp::new` (`src/sphinxdocrs/src/application.rs:395`, right alongside
     `webmcp`), load `"sphinxdocrs::extensions::nbconvertrs"` by default when
     `cfg!(feature = "notebooks")` and `nbconvertrs_enabled()` are true (and
     also resolve it via `extensions::metadata` / `extensions::setup` when
     listed in `conf.py` `extensions`).
   - Remove the hardcoded `if path.extension() == "ipynb"` branch in
     `BuildEnvironment::parse_source_with_dependencies`
     (`src/sphinxdocrs/src/environment.rs:1129-1143`) so `.ipynb` and all
     `nbconvertrs` formats flow exclusively through Phase 5's pluggable parser
     dispatch! When `notebooks` is disabled at compile time (or disabled via
     `SPHINXDOCRS_NBCONVERTRS=0`), `.ipynb` cleanly falls through as an
     unregistered/unknown parser error (or delegates to a `pip`-installed
     Python parser if one is registered via `add_source_parser`).
   - Update `register_yaml_notebooks` (`src/sphinxdocrs/src/environment.rs:943`)
     so `_toc.yml` entries using `.ipynb` or configured `nbconvertrs` suffixes
     canonicalize `self.srcdir` on both sides before `strip_prefix` and enforce
     `check_include_source_root` when `source_root` confinement is active.

#### 6.5 Phase 6 verification commands

```bash
cargo check -p docutilsrs --no-default-features
cargo check -p sphinxdocrs --no-default-features
cargo test -p nbconvertrs
cargo test -p docutilsrs --features notebooks
cargo test -p sphinxdocrs --features notebooks --test environment --test builders_source_suffix --test config
cargo test -p docindexrs-native
cargo test -p docindexrs-cli
```


## API shape

The library should remain independent of filesystem indexing details:

```text
markdown_to_notebook(source, options) -> nbformat::v4::Notebook
notebook_to_markdown(notebook) -> String
notebook_to_json(notebook) -> String
export_notebook_with_options(notebook, format, export_options) -> ExportResult
transform_file(source, output_base, formats, options) -> outputs
ParserSafetyOptions { file_insertion_enabled, raw_enabled, root_prefix, source_root, include_outside_srcroot_patterns }
```

DocIndex owns file discovery and document creation. It passes in-memory source
text to `nbconvertrs`, then indexes the transformed representation as
`DocumentType::SphinxNb`. This keeps the CLI and library paths behaviorally
aligned and makes tests independent of an installed Python environment.

## Test gates

1. Unit tests for each marker and format parser.
2. Round-trip tests for Markdown -> notebook -> Markdown.
3. JSON compatibility tests using runtimed nbformat fixtures.
4. Native DocIndex tests proving no subprocess is started.
5. CLI subprocess tests for single-file, directory, and incremental workflows.
6. Corpus smoke tests over `src/sustainablefactory/data` with bounded output.
7. Differential tests against Python Jupytext for supported fixtures before
   expanding the supported format matrix.
8. Parser safety & security-regression tests covering `--no-raw` /
   `--raw-enabled`, `--no-file-insertion` / `--file-insertion-enabled`,
   `--root-prefix`, `--source-root`, and `--include-outside-srcroot-patterns`
   (including `..` traversal rejection, symlink canonicalization checks for
   both existing targets and non-existent targets under symlinked parent
   directories, comma-delimited and repeatable CLI flags, `script_to_notebook_with_options`
   `--no-raw` enforcement, `language`/comment-metadata breakout sanitization,
   attachment `..` rejection, manifest/workflow path confinement, `NamedTempFile`
   atomic writes, and `sphinxdocrs` `.ipynb` -> `myst-md-rs` / `{eval-rst}` /
   `docutilsrs` option forwarding).
9. Extension discovery and pluggable-parser tests (Phase 5) covering
   `PyAppFacade` `add_directive` / `add_role` / `add_domain` /
   `add_source_parser` / `add_source_suffix`, `nested_parse` and
   `parse_plugin_rst` inheriting `ParserOptions` (and failing closed for Python
   `file_insertion_enabled` when `source_root` is set), no implicit
   `entry.load()` on unrequested packages, `DomainsContainer` passive JSON
   persistence across `environment.json`, `sphinx-build-rs --list-themes` (not
   importing unrequested themes or CWD `conf.py`), and `NativeSourceParser` /
   Python `Parser` dispatch under `ParserOptions`.
10. `docutilsrs` and `sphinxdocrs` `nbconvertrs` core-extension tests (Phase 6)
    covering `--no-default-features` compilation, `--features notebooks`,
    `NotebookSourceParser` / `notebook_writer.rs` round-trips,
    `sphinxdocrs::extensions::nbconvertrs` dispatch without hardcoded `.ipynb`
    branches in `BuildEnvironment`, and `nb_markdown_format` (`myst` vs `txt`)
    via `conf.py` and CLI flags.

## Non-goals

- Executing notebooks or kernels.
- Replacing runtimed's notebook protocol or execution clients.
- Claiming complete Jupytext parity before the format matrix and fixture tests
  are implemented.