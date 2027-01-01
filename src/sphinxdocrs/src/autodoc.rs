//! `sphinxdocrs::autodoc` — Rust port of the extraction core of
//! `sphinx.ext.autodoc`, backed by the [`ruff_python_parser`] AST, plus
//! (**H9a**) an optional runtime-import bridge through
//! [`crate::autodoc_runtime`] for when static parsing structurally can't see
//! a member (decorated/dynamically-created members, C-extension modules,
//! an `__all__` computed at import time).
//!
//! Parses a Python source file and produces reStructuredText using the
//! `py` domain directives (`.. py:module::`, `.. py:function::`,
//! `.. py:class::`, `.. py:method::`, `.. py:property::`,
//! `.. py:staticmethod::`, `.. py:classmethod::`, `.. py:exception::`) with
//! the associated docstrings — matching the output shape that
//! `automodule` / `autoclass` / `autofunction` expand to.
//!
//! ## What is ported
//!
//! | upstream symbol | Rust target | notes |
//! |-----------------|-------------|-------|
//! | `ModuleDocumenter` | [`document_module`] | module docstring + members |
//! | `FunctionDocumenter` | [`render_function`] | signature + docstring |
//! | `ClassDocumenter` | [`render_class`] | bases + docstring + methods |
//! | `MethodDocumenter` | [`render_function`] (indented) | methods of a class |
//! | signature formatting | [`format_signature`]/[`format_signature_with_hints`] | args, defaults, `*args`, `**kwargs`, type hints (**H9c**) |
//! | `Documenter.filter_members` | [`select_members`] | `:members:`/`:undoc-members:`/`:private-members:`/`:special-members:`/`:exclude-members:`/`:member-order:` (**H9b**) |
//! | runtime import | [`crate::autodoc_runtime`] | PyO3 + `inspect`, with `ruff_python_ast` fallback (**H9a**) |
//!
//! **Accepted deviations**: the static path does not resolve inherited
//! members from other source files; runtime introspection honors
//! `:inherited-members:`. Overload sets (`@typing.overload`) render only the
//! last definition, matching plain Python's own runtime shadowing rather than
//! upstream's specific multi-signature rendering; `autodoc_typehints =
//! "description"` is treated the same as `"signature"` (inline), not moved
//! into the body.
//!
//! ## Security
//!
//! The static (`ruff_python_ast`-only) path **never imports or executes**
//! the target module — it only parses source text. [`crate::autodoc_runtime`]
//! is the opt-in exception: it imports the target module for real (as
//! upstream `autodoc` always does), so it carries the same code-execution
//! surface as upstream. Callers that want the static-only guarantee should
//! use [`document_module`]/[`document_module_source`]/
//! [`document_module_source_with_options`] directly and never call into
//! [`document_module_auto`]/[`crate::autodoc_runtime`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use ruff_python_ast::{Expr, Parameters, Stmt, StmtClassDef, StmtFunctionDef};
use ruff_python_parser::parse_module;
use ruff_text_size::Ranged;

use crate::source_docs::{
    AnalysisError, DeclarationKind, SourceAnalysisRequest, SourceDeclaration, SourceLanguage,
    SourcePosition, SourceSnapshotProvider, SourceSpan, Visibility,
};

/// Error type for autodoc extraction.
#[derive(Debug)]
pub enum AutodocError {
    /// The source file could not be read.
    Io(std::io::Error),
    /// The Python source failed to parse.
    Parse(String),
}

impl std::fmt::Display for AutodocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AutodocError::Io(e) => write!(f, "I/O error: {e}"),
            AutodocError::Parse(s) => write!(f, "parse error: {s}"),
        }
    }
}

impl std::error::Error for AutodocError {}

impl From<std::io::Error> for AutodocError {
    fn from(e: std::io::Error) -> Self {
        AutodocError::Io(e)
    }
}

// ── H9b: member selection options ───────────────────────────────────────────

/// `autodoc_typehints` handling for a rendered signature (**H9c**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeHints {
    /// Render parameter/return annotations inline in the signature.
    /// Matches upstream's default (`autodoc_typehints = "signature"`) — and,
    /// per the module doc, also stands in for `"description"` (an accepted
    /// deviation: not moved into the body).
    Signature,
    /// Strip all annotations (`autodoc_typehints = "none"`).
    None,
}

/// A Python type name and its byte range within a rendered signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureTypeReference {
    pub start: usize,
    pub end: usize,
    pub target: String,
    pub reftype: String,
}

/// One `:members:`/`:private-members:`/`:special-members:`-style option
/// value: not given at all, given bare (select every matching candidate),
/// or given with an explicit comma-separated name list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberSelector {
    Unset,
    All,
    Named(Vec<String>),
}

/// `:member-order:` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberOrder {
    Alphabetical,
    Bysource,
    Groupwise,
}

/// Parsed `.. automodule::`/`.. autoclass::`/`.. autofunction::` directive
/// options (**H9b**), mirroring `sphinx.ext.autodoc.Documenter.filter_members`'s
/// inputs.
#[derive(Debug, Clone)]
pub struct AutodocOptions {
    pub members: MemberSelector,
    pub undoc_members: bool,
    pub private_members: MemberSelector,
    pub special_members: MemberSelector,
    /// Include members inherited from base classes when runtime introspection
    /// is available.
    pub inherited_members: bool,
    pub exclude_members: HashSet<String>,
    pub member_order: MemberOrder,
    pub typehints: TypeHints,
}

impl Default for AutodocOptions {
    fn default() -> Self {
        AutodocOptions {
            members: MemberSelector::Unset,
            undoc_members: false,
            private_members: MemberSelector::Unset,
            special_members: MemberSelector::Unset,
            inherited_members: false,
            exclude_members: HashSet::new(),
            member_order: MemberOrder::Alphabetical,
            typehints: TypeHints::Signature,
        }
    }
}

impl AutodocOptions {
    /// Options matching this crate's pre-H9b hardcoded behavior: every
    /// public top-level function/class and public method, always including
    /// `__init__`, in source declaration order, regardless of whether a
    /// docstring is present. [`document_module_source`]/[`document_module`]
    /// use this so their output doesn't change for existing callers.
    pub fn legacy_default() -> Self {
        AutodocOptions {
            members: MemberSelector::All,
            undoc_members: true,
            private_members: MemberSelector::Unset,
            special_members: MemberSelector::Named(vec!["__init__".to_string()]),
            inherited_members: false,
            exclude_members: HashSet::new(),
            member_order: MemberOrder::Bysource,
            typehints: TypeHints::Signature,
        }
    }

    /// Parse options from `(name, raw_value)` pairs collected from an
    /// `.. automodule::`/`.. autoclass::`/`.. autofunction::` option block.
    /// A flag-only option (`:members:` with no argument) has an empty
    /// `raw_value`; `:members: a, b` has a comma-separated `raw_value`.
    pub fn from_option_pairs(pairs: &[(String, String)]) -> Self {
        let mut opts = AutodocOptions::default();
        let parse_selector = |value: &str| -> MemberSelector {
            if value.trim().is_empty() {
                MemberSelector::All
            } else {
                MemberSelector::Named(
                    value
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                )
            }
        };
        for (name, value) in pairs {
            match name.as_str() {
                "members" => opts.members = parse_selector(value),
                "undoc-members" => opts.undoc_members = true,
                "private-members" => opts.private_members = parse_selector(value),
                "special-members" => opts.special_members = parse_selector(value),
                "inherited-members" => opts.inherited_members = true,
                "exclude-members" => {
                    opts.exclude_members = value
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                "member-order" => {
                    opts.member_order = match value.trim() {
                        "bysource" => MemberOrder::Bysource,
                        "groupwise" => MemberOrder::Groupwise,
                        _ => MemberOrder::Alphabetical,
                    };
                }
                _ => {}
            }
        }
        opts
    }
}

/// Coarse kind tag used only for `:member-order: groupwise` ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemberKindTag {
    Attribute,
    Property,
    Method,
    Function,
    Class,
    Exception,
    Module,
}

/// One candidate member awaiting `filter_members`-style selection.
#[derive(Debug, Clone)]
pub struct MemberCandidate {
    pub name: String,
    pub has_doc: bool,
    /// Declaration order (or, for the runtime bridge, `inspect.getmembers`
    /// order — already alphabetical there, an accepted **bysource**
    /// deviation for runtime-introspected members, see `crate::autodoc_runtime`).
    pub source_order: usize,
    pub kind: MemberKindTag,
}

fn is_dunder(name: &str) -> bool {
    name.starts_with("__") && name.ends_with("__") && name.len() > 4
}

fn is_private_not_dunder(name: &str) -> bool {
    name.starts_with('_') && !is_dunder(name)
}

/// Apply `:members:`/`:undoc-members:`/`:private-members:`/
/// `:special-members:`/`:exclude-members:`/`:member-order:` filtering,
/// mirroring `sphinx.ext.autodoc.Documenter.filter_members` (**H9b**).
///
/// `module_all`, when `Some`, restricts *and orders* the implicit
/// (bare `:members:`) selection to names present in it — mirrors
/// `automodule`'s `__all__` honoring. Pass `None` for a class's members
/// (`__all__` is module-scoped only).
pub fn select_members(
    candidates: &[MemberCandidate],
    options: &AutodocOptions,
    module_all: Option<&[String]>,
) -> Vec<String> {
    let mut included: Vec<MemberCandidate> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut protected_from_undoc: HashSet<String> = HashSet::new();

    match &options.members {
        MemberSelector::Unset => {}
        MemberSelector::All => {
            if let Some(all_names) = module_all {
                for n in all_names {
                    if let Some(c) = candidates.iter().find(|c| &c.name == n) {
                        if seen.insert(c.name.clone()) {
                            included.push(c.clone());
                        }
                    }
                }
            } else {
                for c in candidates
                    .iter()
                    .filter(|c| !is_dunder(&c.name) && !is_private_not_dunder(&c.name))
                {
                    if seen.insert(c.name.clone()) {
                        included.push(c.clone());
                    }
                }
            }
        }
        MemberSelector::Named(names) => {
            for n in names {
                if let Some(c) = candidates.iter().find(|c| &c.name == n) {
                    if seen.insert(c.name.clone()) {
                        included.push(c.clone());
                    }
                    protected_from_undoc.insert(c.name.clone());
                }
            }
        }
    }

    // `:private-members:` — adds names matching `_foo` (not `__foo__`).
    match &options.private_members {
        MemberSelector::Unset => {}
        MemberSelector::All => {
            for c in candidates.iter().filter(|c| is_private_not_dunder(&c.name)) {
                if seen.insert(c.name.clone()) {
                    included.push(c.clone());
                }
            }
        }
        MemberSelector::Named(names) => {
            for n in names {
                if let Some(c) = candidates.iter().find(|c| &c.name == n) {
                    if seen.insert(c.name.clone()) {
                        included.push(c.clone());
                    }
                    protected_from_undoc.insert(c.name.clone());
                }
            }
        }
    }

    // `:special-members:` — adds dunder names (`__init__`, `__str__`, ...).
    match &options.special_members {
        MemberSelector::Unset => {}
        MemberSelector::All => {
            for c in candidates.iter().filter(|c| is_dunder(&c.name)) {
                if seen.insert(c.name.clone()) {
                    included.push(c.clone());
                }
            }
        }
        MemberSelector::Named(names) => {
            for n in names {
                if let Some(c) = candidates.iter().find(|c| &c.name == n) {
                    if seen.insert(c.name.clone()) {
                        included.push(c.clone());
                    }
                    protected_from_undoc.insert(c.name.clone());
                }
            }
        }
    }

    if !options.undoc_members {
        included.retain(|c| c.has_doc || protected_from_undoc.contains(&c.name));
    }

    included.retain(|c| !options.exclude_members.contains(&c.name));

    match options.member_order {
        MemberOrder::Alphabetical => included.sort_by(|a, b| a.name.cmp(&b.name)),
        MemberOrder::Bysource => included.sort_by_key(|c| c.source_order),
        MemberOrder::Groupwise => {
            included.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)))
        }
    }

    included.into_iter().map(|c| c.name).collect()
}

/// Extract a module's `__all__` list, when it's a plain assignment to a
/// list/tuple of string literals (the overwhelming common case). Anything
/// more dynamic (computed at import time) is out of reach for the static
/// path — see [`crate::autodoc_runtime`] for a path that can see it.
fn extract_module_all(suite: &[Stmt]) -> Option<Vec<String>> {
    for stmt in suite {
        if let Stmt::Assign(assign) = stmt {
            if assign.targets.len() == 1 {
                if let Expr::Name(n) = &assign.targets[0] {
                    if n.id.as_str() == "__all__" {
                        return extract_string_list(&assign.value);
                    }
                }
            }
        }
    }
    None
}

fn extract_string_list(expr: &Expr) -> Option<Vec<String>> {
    let elts: &[Expr] = match expr {
        Expr::List(l) => &l.elts,
        Expr::Tuple(t) => &t.elts,
        _ => return None,
    };
    let mut out = Vec::with_capacity(elts.len());
    for e in elts {
        if let Expr::StringLiteral(s) = e {
            out.push(s.value.to_str().to_string());
        } else {
            return None;
        }
    }
    Some(out)
}

/// Extract the leading docstring from a statement body, if present.
///
/// Mirrors CPython's rule: a docstring is a bare string-literal expression
/// statement that is the *first* statement in a module/class/function body.
fn extract_docstring(body: &[Stmt]) -> Option<String> {
    let first = body.first()?;
    let Stmt::Expr(expr_stmt) = first else {
        return None;
    };
    let lit = expr_stmt.value.as_string_literal_expr()?;
    Some(dedent_docstring(lit.value.to_str()))
}

/// Normalise a docstring the way Sphinx does: strip a uniform leading indent
/// from every line after the first, and trim surrounding blank lines.
///
/// This is a faithful (if compact) port of `inspect.cleandoc` semantics.
fn dedent_docstring(raw: &str) -> String {
    let lines: Vec<&str> = raw.lines().collect();
    if lines.is_empty() {
        return String::new();
    }
    // Determine the minimum indentation of lines 2..N (ignoring blank lines).
    let mut min_indent: Option<usize> = None;
    for line in lines.iter().skip(1) {
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        min_indent = Some(match min_indent {
            Some(m) => m.min(indent),
            None => indent,
        });
    }
    let indent = min_indent.unwrap_or(0);

    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    // First line: strip leading whitespace only.
    out.push(lines[0].trim_start().to_owned());
    for line in lines.iter().skip(1) {
        if line.len() >= indent {
            out.push(line[indent..].trim_end().to_owned());
        } else {
            out.push(line.trim_end().to_owned());
        }
    }
    // Trim leading/trailing blank lines.
    while out.first().is_some_and(|l| l.is_empty()) {
        out.remove(0);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// Render a single expression back to a compact Python-ish source snippet,
/// used for default values and base-class names.  Only the common cases are
/// handled; anything else falls back to `...`.
///
/// `pub(crate)` so `domains::py_sig` can reuse it for base-class rendering
/// when scanning `.. py:class::`/`.. py:exception::` signatures (**H3b**).
pub(crate) fn render_expr(expr: &Expr) -> String {
    match expr {
        Expr::Name(n) => n.id.to_string(),
        Expr::NumberLiteral(n) => match &n.value {
            ruff_python_ast::Number::Int(i) => i.to_string(),
            ruff_python_ast::Number::Float(f) => f.to_string(),
            ruff_python_ast::Number::Complex { real, imag } => format!("({real}+{imag}j)"),
        },
        Expr::StringLiteral(s) => {
            // Render with single quotes to match common Python source style
            // (and Sphinx's signature formatting), escaping embedded quotes.
            let v = s.value.to_str();
            if v.contains('\'') && !v.contains('"') {
                format!("\"{v}\"")
            } else {
                format!("'{}'", v.replace('\'', "\\'"))
            }
        }
        Expr::BooleanLiteral(b) => if b.value { "True" } else { "False" }.to_string(),
        Expr::NoneLiteral(_) => "None".to_string(),
        Expr::Attribute(a) => format!("{}.{}", render_expr(&a.value), a.attr),
        // Type-hint shapes (**H9c**): `Optional[int]`, `List[str]`, `int | None`.
        Expr::Subscript(s) => {
            let slice = match s.slice.as_ref() {
                Expr::Tuple(tuple) => tuple
                    .elts
                    .iter()
                    .map(render_expr)
                    .collect::<Vec<_>>()
                    .join(", "),
                slice => render_expr(slice),
            };
            format!("{}[{slice}]", render_expr(&s.value))
        }
        Expr::BinOp(b) => format!(
            "{} {} {}",
            render_expr(&b.left),
            b.op.as_str(),
            render_expr(&b.right)
        ),
        Expr::Tuple(t) => format!(
            "({})",
            t.elts
                .iter()
                .map(render_expr)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::List(l) => format!(
            "[{}]",
            l.elts
                .iter()
                .map(render_expr)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::UnaryOp(u) => {
            if matches!(u.op, ruff_python_ast::UnaryOp::Not) {
                format!("not {}", render_expr(&u.operand))
            } else {
                format!("{}{}", u.op.as_str(), render_expr(&u.operand))
            }
        }
        _ => "...".to_string(),
    }
}

/// Format a function's parameter list into a Sphinx signature string,
/// e.g. `a, b=1, *args, key=None, **kwargs`. Never renders type annotations
/// (equivalent to [`format_signature_with_hints`] with [`TypeHints::None`]).
pub fn format_signature(params: &Parameters) -> String {
    format_signature_with_hints(params, TypeHints::None)
}

/// Format a function's parameter list, optionally including type-hint
/// annotations (**H9c**, `autodoc_typehints`), e.g.
/// `a: int, b: str = 'x', *args: int, **kwargs: Any`.
pub fn format_signature_with_hints(params: &Parameters, typehints: TypeHints) -> String {
    let mut parts: Vec<String> = Vec::new();

    // Positional-only parameters, followed by a `/` marker when present.
    for p in &params.posonlyargs {
        parts.push(render_param(
            &p.parameter.name,
            p.parameter.annotation.as_deref(),
            p.default.as_deref(),
            typehints,
        ));
    }
    if !params.posonlyargs.is_empty() {
        parts.push("/".to_string());
    }

    // Regular positional-or-keyword parameters.
    for p in &params.args {
        parts.push(render_param(
            &p.parameter.name,
            p.parameter.annotation.as_deref(),
            p.default.as_deref(),
            typehints,
        ));
    }

    // *args (or a bare `*` when there are kw-only args but no vararg).
    if let Some(vararg) = &params.vararg {
        let ann = match typehints {
            TypeHints::Signature => vararg.annotation.as_deref(),
            TypeHints::None => Option::None,
        };
        match ann {
            Some(a) => parts.push(format!(
                "*{}: {}",
                vararg.name.as_str(),
                render_annotation(a)
            )),
            Option::None => parts.push(format!("*{}", vararg.name.as_str())),
        }
    } else if !params.kwonlyargs.is_empty() {
        parts.push("*".to_string());
    }

    // Keyword-only parameters.
    for p in &params.kwonlyargs {
        parts.push(render_param(
            &p.parameter.name,
            p.parameter.annotation.as_deref(),
            p.default.as_deref(),
            typehints,
        ));
    }

    // **kwargs.
    if let Some(kwarg) = &params.kwarg {
        let ann = match typehints {
            TypeHints::Signature => kwarg.annotation.as_deref(),
            TypeHints::None => Option::None,
        };
        match ann {
            Some(a) => parts.push(format!(
                "**{}: {}",
                kwarg.name.as_str(),
                render_annotation(a)
            )),
            Option::None => parts.push(format!("**{}", kwarg.name.as_str())),
        }
    }

    parts.join(", ")
}

/// Render `-> ReturnType` for a rendered signature, or `""` when there is no
/// return annotation or `typehints` strips them.
fn render_return_suffix(returns: Option<&Expr>, typehints: TypeHints) -> String {
    match (typehints, returns) {
        (TypeHints::Signature, Some(ret)) => format!(" -> {}", render_annotation(ret)),
        _ => String::new(),
    }
}

fn render_annotation(annotation: &Expr) -> String {
    let Expr::StringLiteral(literal) = annotation else {
        return render_expr(annotation);
    };
    let source = literal.value.to_str();
    let wrapped = format!("def __annotation(value: {source}): pass");
    let Ok(parsed) = parse_module(&wrapped) else {
        return render_expr(annotation);
    };
    let Some(Stmt::FunctionDef(function)) = parsed.suite().first() else {
        return render_expr(annotation);
    };
    let Some(parsed_annotation) = function
        .parameters
        .args
        .first()
        .and_then(|parameter| parameter.parameter.annotation.as_deref())
    else {
        return render_expr(annotation);
    };
    render_expr(parsed_annotation)
}

/// Find type names in a rendered Python signature using Ruff's AST ranges.
/// String constants inside generics such as `Literal['event']` are not links.
pub fn signature_type_references(signature: &str) -> Vec<SignatureTypeReference> {
    fn collect(
        expression: &Expr,
        source: &str,
        range_base: usize,
        source_base: usize,
        allow_forward_ref: bool,
        references: &mut Vec<SignatureTypeReference>,
    ) {
        let range = expression.range();
        let start = range
            .start()
            .to_usize()
            .saturating_sub(range_base)
            .saturating_add(source_base);
        let end = range
            .end()
            .to_usize()
            .saturating_sub(range_base)
            .saturating_add(source_base);
        match expression {
            Expr::Name(name) => references.push(SignatureTypeReference {
                start,
                end,
                target: name.id.to_string(),
                reftype: "class".to_string(),
            }),
            Expr::NoneLiteral(_) => references.push(SignatureTypeReference {
                start,
                end,
                target: "None".to_string(),
                reftype: "data".to_string(),
            }),
            Expr::Attribute(_) => references.push(SignatureTypeReference {
                start,
                end,
                target: render_expr(expression),
                reftype: "class".to_string(),
            }),
            Expr::StringLiteral(literal) if allow_forward_ref => {
                let value = literal.value.to_str().to_string();
                let Some(literal_source) = source.get(start..end) else {
                    return;
                };
                let Some(value_offset) = literal_source.find(value.as_str()) else {
                    return;
                };
                let annotation_prefix = "def __annotation(value: ";
                let wrapped = format!("{annotation_prefix}{value}): pass");
                let Ok(parsed) = parse_module(&wrapped) else {
                    return;
                };
                let Some(Stmt::FunctionDef(function)) = parsed.suite().first() else {
                    return;
                };
                let Some(annotation) = function.parameters.args[0].parameter.annotation() else {
                    return;
                };
                collect(
                    annotation,
                    source,
                    annotation_prefix.len(),
                    start + value_offset,
                    true,
                    references,
                );
            }
            Expr::StringLiteral(_) => {}
            Expr::Subscript(subscript) => {
                collect(
                    &subscript.value,
                    source,
                    range_base,
                    source_base,
                    allow_forward_ref,
                    references,
                );
                let is_literal =
                    render_expr(&subscript.value).rsplit('.').next() == Some("Literal");
                collect(
                    &subscript.slice,
                    source,
                    range_base,
                    source_base,
                    allow_forward_ref && !is_literal,
                    references,
                );
            }
            Expr::Tuple(tuple) => {
                for element in &tuple.elts {
                    collect(
                        element,
                        source,
                        range_base,
                        source_base,
                        allow_forward_ref,
                        references,
                    );
                }
            }
            Expr::List(list) => {
                for element in &list.elts {
                    collect(
                        element,
                        source,
                        range_base,
                        source_base,
                        allow_forward_ref,
                        references,
                    );
                }
            }
            Expr::BinOp(binary) => {
                collect(
                    &binary.left,
                    source,
                    range_base,
                    source_base,
                    allow_forward_ref,
                    references,
                );
                collect(
                    &binary.right,
                    source,
                    range_base,
                    source_base,
                    allow_forward_ref,
                    references,
                );
            }
            Expr::UnaryOp(unary) => collect(
                &unary.operand,
                source,
                range_base,
                source_base,
                allow_forward_ref,
                references,
            ),
            _ => {}
        }
    }

    if signature.contains('\n') {
        let mut references = Vec::new();
        let mut offset = 0;
        for line in signature.split('\n') {
            references.extend(
                signature_type_references(line)
                    .into_iter()
                    .map(|mut reference| {
                        reference.start += offset;
                        reference.end += offset;
                        reference
                    }),
            );
            offset += line.len() + 1;
        }
        return references;
    }

    if !signature.contains('(')
        && let Some((attribute_name, annotation_and_default)) = signature.split_once(':')
        && !attribute_name.trim().is_empty()
        && !annotation_and_default.trim().is_empty()
    {
        let prefix = "def _sphinx_attribute(value: ";
        let wrapped = format!("{prefix}{annotation_and_default}): pass");
        let Ok(parsed) = parse_module(&wrapped) else {
            return Vec::new();
        };
        let Some(Stmt::FunctionDef(function)) = parsed.suite().first() else {
            return Vec::new();
        };
        let Some(annotation) = function.parameters.args[0].parameter.annotation() else {
            return Vec::new();
        };
        let mut references = Vec::new();
        collect(
            annotation,
            signature,
            prefix.len(),
            attribute_name.len() + 1,
            true,
            &mut references,
        );
        return references;
    }

    if !signature.contains('(')
        && let Some((alias_name, canonical_type)) = signature.split_once(" = ")
        && !alias_name.trim().is_empty()
        && !canonical_type.trim().is_empty()
    {
        let prefix = "def _sphinx_type_alias(value: ";
        let wrapped = format!("{prefix}{canonical_type}): pass");
        let Ok(parsed) = parse_module(&wrapped) else {
            return Vec::new();
        };
        let Some(Stmt::FunctionDef(function)) = parsed.suite().first() else {
            return Vec::new();
        };
        let Some(annotation) = function.parameters.args[0].parameter.annotation() else {
            return Vec::new();
        };
        let mut references = Vec::new();
        collect(
            annotation,
            signature,
            prefix.len(),
            alias_name.len() + 3,
            true,
            &mut references,
        );
        return references;
    }

    let (signature, signature_offset) =
        if let Some(class_signature) = signature.strip_prefix("class ") {
            let Some(open_paren) = class_signature.find('(') else {
                return Vec::new();
            };
            (&class_signature[open_paren..], "class ".len() + open_paren)
        } else {
            let Some(open_paren) = signature.find('(') else {
                return Vec::new();
            };
            (&signature[open_paren..], open_paren)
        };
    let prefix = "def _sphinx_signature";
    let wrapped = format!("{prefix}{signature}: pass");
    let Ok(parsed) = parse_module(&wrapped) else {
        return Vec::new();
    };
    let Some(Stmt::FunctionDef(function)) = parsed.suite().first() else {
        return Vec::new();
    };
    let mut references = Vec::new();
    let mut add_parameter = |parameter: &ruff_python_ast::Parameter| {
        if let Some(annotation) = parameter.annotation() {
            collect(
                annotation,
                signature,
                prefix.len(),
                0,
                true,
                &mut references,
            );
        }
    };
    for parameter in function
        .parameters
        .posonlyargs
        .iter()
        .chain(&function.parameters.args)
        .chain(&function.parameters.kwonlyargs)
    {
        add_parameter(&parameter.parameter);
    }
    if let Some(vararg) = &function.parameters.vararg {
        if let Some(annotation) = vararg.annotation.as_deref() {
            collect(
                annotation,
                signature,
                prefix.len(),
                0,
                true,
                &mut references,
            );
        }
    }
    if let Some(kwarg) = &function.parameters.kwarg {
        if let Some(annotation) = kwarg.annotation.as_deref() {
            collect(
                annotation,
                signature,
                prefix.len(),
                0,
                true,
                &mut references,
            );
        }
    }
    if let Some(returns) = &function.returns {
        collect(returns, signature, prefix.len(), 0, true, &mut references);
    }
    for reference in &mut references {
        reference.start += signature_offset;
        reference.end += signature_offset;
    }
    references.sort_by_key(|reference| reference.start);
    references
}

/// Render a single parameter with an optional annotation and default.
fn render_param(
    name: &ruff_python_ast::Identifier,
    annotation: Option<&Expr>,
    default: Option<&Expr>,
    typehints: TypeHints,
) -> String {
    let annotation = match typehints {
        TypeHints::Signature => annotation,
        TypeHints::None => Option::None,
    };
    let mut s = name.as_str().to_string();
    if let Some(a) = annotation {
        s.push_str(": ");
        s.push_str(&render_annotation(a));
    }
    if let Some(d) = default {
        if annotation.is_some() {
            s.push_str(" = ");
        } else {
            s.push('=');
        }
        s.push_str(&render_expr(d));
    }
    s
}

/// Indent every non-empty line of `text` by `spaces` spaces.
fn indent(text: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    text.lines()
        .map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("{pad}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Coarse callable kind (**H9c** decorator awareness), determining which
/// `py` domain directive a class member renders as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionKind {
    /// Module-level function → `.. py:function::`.
    Function,
    /// Plain instance method → `.. py:method::`.
    Method,
    /// `@staticmethod` → `.. py:staticmethod::`.
    StaticMethod,
    /// `@classmethod` → `.. py:classmethod::`.
    ClassMethod,
    /// `@property` → `.. py:property::` (no signature/parens rendered).
    Property,
}

impl FunctionKind {
    fn directive(self) -> &'static str {
        match self {
            FunctionKind::Function => "function",
            FunctionKind::Method => "method",
            FunctionKind::StaticMethod => "staticmethod",
            FunctionKind::ClassMethod => "classmethod",
            FunctionKind::Property => "property",
        }
    }
}

/// Render a single decorator expression back to its (dotted) name, e.g.
/// `@property` → `"property"`, `@app.route(...)` → `"route"`.
fn decorator_name(expr: &Expr) -> String {
    match expr {
        Expr::Name(n) => n.id.to_string(),
        Expr::Attribute(a) => a.attr.to_string(),
        Expr::Call(c) => decorator_name(&c.func),
        _ => String::new(),
    }
}

/// Classify a class method by its decorators (**H9c**). Defaults to
/// [`FunctionKind::Method`] when no recognized decorator is present.
fn function_kind(func: &StmtFunctionDef) -> FunctionKind {
    for dec in &func.decorator_list {
        match decorator_name(&dec.expression).as_str() {
            "staticmethod" => return FunctionKind::StaticMethod,
            "classmethod" => return FunctionKind::ClassMethod,
            "property" => return FunctionKind::Property,
            _ => {}
        }
    }
    FunctionKind::Method
}

fn is_overload(func: &StmtFunctionDef) -> bool {
    func.decorator_list.iter().any(|decorator| {
        decorator_name(&decorator.expression)
            .rsplit('.')
            .next()
            .is_some_and(|name| name == "overload")
    })
}

/// Whether a class's bases look like an exception type, by name (`Error`/
/// `Exception` suffix, or exactly `BaseException`/`Exception`) — a static
/// heuristic; the runtime bridge (`crate::autodoc_runtime`) instead checks
/// `issubclass(cls, BaseException)` directly.
fn is_exception_class(class: &StmtClassDef) -> bool {
    class.arguments.as_ref().is_some_and(|args| {
        args.args.iter().any(|base| {
            let name = render_expr(base);
            let last = name.rsplit('.').next().unwrap_or(&name);
            last == "Exception" || last == "BaseException" || last.ends_with("Error")
        })
    })
}

/// Render a function/method as a `.. py:function::`/`.. py:method::`/
/// `.. py:staticmethod::`/`.. py:classmethod::`/`.. py:property::` block.
///
/// `base_indent` shifts the whole block (methods are nested under their
/// class). [`FunctionKind::Property`] omits the signature entirely, matching
/// `.. py:property:: name` (no parens).
pub fn render_function(
    func: &StmtFunctionDef,
    kind: FunctionKind,
    base_indent: usize,
    typehints: TypeHints,
) -> String {
    render_function_with_receiver(func, kind, base_indent, typehints, false)
}

fn render_function_with_receiver(
    func: &StmtFunctionDef,
    kind: FunctionKind,
    base_indent: usize,
    typehints: TypeHints,
    omit_receiver: bool,
) -> String {
    let directive = kind.directive();
    let mut out = String::new();
    if kind == FunctionKind::Property {
        out.push_str(&format!(".. py:{directive}:: {}\n", func.name.as_str()));
    } else {
        let sig = format_signature_with_hints(&func.parameters, typehints);
        let sig =
            if omit_receiver && matches!(kind, FunctionKind::Method | FunctionKind::ClassMethod) {
                let receiverless = strip_method_receiver(&format!("({sig})"));
                receiverless
                    .strip_prefix('(')
                    .and_then(|signature| signature.strip_suffix(')'))
                    .unwrap_or(&receiverless)
                    .to_string()
            } else {
                sig
            };
        let ret = render_return_suffix(func.returns.as_deref(), typehints);
        out.push_str(&format!(
            ".. py:{directive}:: {}({sig}){ret}\n",
            func.name.as_str()
        ));
    }
    if let Some(doc) = extract_docstring(&func.body) {
        out.push('\n');
        // Docstring body is indented 3 spaces under the directive.
        out.push_str(&indent(&doc, 3));
        out.push('\n');
    }
    if base_indent > 0 {
        indent(&out, base_indent)
    } else {
        out
    }
}

/// Render a class as a `.. py:class::`/`.. py:exception::` block including
/// its (filtered — **H9b**) methods.
pub fn render_class(class: &StmtClassDef, options: &AutodocOptions) -> String {
    render_class_with_name(class, class.name.as_str(), options, false, false)
}

fn render_class_with_name(
    class: &StmtClassDef,
    qualified_name: &str,
    options: &AutodocOptions,
    omit_receiver: bool,
    include_init_signature: bool,
) -> String {
    let mut out = String::new();

    // Base classes, if any, rendered into the class signature.
    let bases = class
        .arguments
        .as_ref()
        .map(|args| {
            args.args
                .iter()
                .map(render_expr)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    let directive = if is_exception_class(class) {
        "exception"
    } else {
        "class"
    };

    let init_signature = include_init_signature
        .then(|| {
            class
                .body
                .iter()
                .rev()
                .find_map(|statement| match statement {
                    Stmt::FunctionDef(function) if function.name.as_str() == "__init__" => {
                        let signature =
                            format_signature_with_hints(&function.parameters, options.typehints);
                        Some(strip_method_receiver(&format!("({signature})")))
                    }
                    _ => None,
                })
        })
        .flatten()
        .unwrap_or_default();
    let signature = if !bases.is_empty() {
        format!("({bases})")
    } else {
        init_signature
    };
    if signature.is_empty() {
        out.push_str(&format!(".. py:{directive}:: {qualified_name}\n"));
    } else {
        out.push_str(&format!(
            ".. py:{directive}:: {qualified_name}{signature}\n"
        ));
    }

    if let Some(doc) = extract_docstring(&class.body) {
        out.push('\n');
        out.push_str(&indent(&doc, 3));
        out.push('\n');
    }

    let mut candidates: Vec<MemberCandidate> = Vec::new();
    let mut by_name: HashMap<&str, &StmtFunctionDef> = HashMap::new();
    let mut overloads_by_name: HashMap<&str, Vec<&StmtFunctionDef>> = HashMap::new();
    for (idx, stmt) in class.body.iter().enumerate() {
        if let Stmt::FunctionDef(method) = stmt {
            if is_overload(method) {
                overloads_by_name
                    .entry(method.name.as_str())
                    .or_default()
                    .push(method);
            }
            let kind = match function_kind(method) {
                FunctionKind::Property => MemberKindTag::Property,
                _ => MemberKindTag::Method,
            };
            let candidate = MemberCandidate {
                name: method.name.to_string(),
                has_doc: extract_docstring(&method.body).is_some(),
                source_order: idx,
                kind,
            };
            if let Some(previous) = candidates
                .iter_mut()
                .find(|candidate| candidate.name == method.name.as_str())
            {
                *previous = candidate;
            } else {
                candidates.push(candidate);
            }
            by_name.insert(method.name.as_str(), method);
        }
    }

    for name in select_members(&candidates, options, None) {
        if let Some(method) = by_name.get(name.as_str()) {
            if let Some(overloads) = overloads_by_name.get(name.as_str()) {
                for (index, overload) in overloads.iter().enumerate() {
                    out.push('\n');
                    let mut rendered =
                        render_function(overload, function_kind(overload), 3, options.typehints);
                    if omit_receiver {
                        rendered = render_function_with_receiver(
                            overload,
                            function_kind(overload),
                            3,
                            options.typehints,
                            true,
                        );
                    }
                    if index + 1 == overloads.len()
                        && let Some(doc) = extract_docstring(&method.body)
                    {
                        rendered.push('\n');
                        rendered.push_str(&indent(&doc, 6));
                        rendered.push('\n');
                    }
                    if index == 0 {
                        out.push_str(&rendered);
                    } else {
                        out.push_str(&render_unindexed_overload(&rendered));
                    }
                }
            } else {
                out.push('\n');
                // Methods are nested 3 spaces under the class directive.
                out.push_str(&render_function_with_receiver(
                    method,
                    function_kind(method),
                    3,
                    options.typehints,
                    omit_receiver,
                ));
            }
        }
    }

    out
}

/// Parse `source` (whole module) and render RST documentation for it, using
/// [`AutodocOptions::legacy_default`] — i.e. this crate's original,
/// pre-H9b hardcoded selection (public top-level functions/classes,
/// public methods, always including `__init__`).
///
/// `module_name` becomes the `.. py:module::` target.
pub fn document_module_source(module_name: &str, source: &str) -> Result<String, AutodocError> {
    document_module_source_with_options(module_name, source, &AutodocOptions::legacy_default())
}

/// Parse `source` (whole module) and render RST documentation for it,
/// applying [`AutodocOptions`] filtering/ordering (**H9b**) and, when the
/// module defines `__all__`, restricting/ordering the implicit member set
/// to it (**H9c**).
pub fn document_module_source_with_options(
    module_name: &str,
    source: &str,
    options: &AutodocOptions,
) -> Result<String, AutodocError> {
    let parsed = parse_module(source).map_err(|e| AutodocError::Parse(e.to_string()))?;
    let suite = parsed.suite();
    let module_all = extract_module_all(suite);

    let mut candidates: Vec<MemberCandidate> = Vec::new();
    enum TopLevel<'a> {
        Function(&'a StmtFunctionDef),
        Class(&'a StmtClassDef),
    }
    let mut by_name: HashMap<&str, TopLevel<'_>> = HashMap::new();
    for (idx, stmt) in suite.iter().enumerate() {
        match stmt {
            Stmt::FunctionDef(func) => {
                candidates.push(MemberCandidate {
                    name: func.name.to_string(),
                    has_doc: extract_docstring(&func.body).is_some(),
                    source_order: idx,
                    kind: MemberKindTag::Function,
                });
                by_name.insert(func.name.as_str(), TopLevel::Function(func));
            }
            Stmt::ClassDef(class) => {
                candidates.push(MemberCandidate {
                    name: class.name.to_string(),
                    has_doc: extract_docstring(&class.body).is_some(),
                    source_order: idx,
                    kind: if is_exception_class(class) {
                        MemberKindTag::Exception
                    } else {
                        MemberKindTag::Class
                    },
                });
                by_name.insert(class.name.as_str(), TopLevel::Class(class));
            }
            _ => {}
        }
    }

    let mut out = String::new();
    out.push_str(&format!(".. py:module:: {module_name}\n"));

    // Module docstring.
    if let Some(doc) = extract_docstring(suite) {
        out.push('\n');
        out.push_str(&doc);
        out.push('\n');
    }

    let selected = select_members(&candidates, options, module_all.as_deref());
    for name in &selected {
        match by_name.get(name.as_str()) {
            Some(TopLevel::Function(func)) => {
                out.push('\n');
                out.push_str(&render_function(
                    func,
                    FunctionKind::Function,
                    0,
                    options.typehints,
                ));
            }
            Some(TopLevel::Class(class)) => {
                out.push('\n');
                out.push_str(&render_class(class, options));
            }
            None => {}
        }
    }

    Ok(out)
}

/// Read a Python file from disk and render its RST documentation using the
/// static path only. The module name is derived from the file stem.
pub fn document_module(path: &Path) -> Result<String, AutodocError> {
    let source = std::fs::read_to_string(path)?;
    let module_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("module")
        .to_owned();
    document_module_source(&module_name, &source)
}

/// Read a Python file from disk and render its RST documentation with
/// explicit options, using the static path only.
pub fn document_module_with_options(
    path: &Path,
    options: &AutodocOptions,
) -> Result<String, AutodocError> {
    let source = std::fs::read_to_string(path)?;
    let module_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("module")
        .to_owned();
    document_module_source_with_options(&module_name, &source, options)
}

/// **H9a/H9d**: try the runtime-import bridge first (real member lists,
/// runtime-accurate signatures/`__all__`), falling back to the static
/// `ruff_python_ast` path (`document_module_with_options`) when the module
/// can't be imported even with `mock_imports` (`autodoc_mock_imports`)
/// applied — e.g. a genuinely missing dependency, or a C-extension quirk
/// PyO3 itself can't bridge.
///
/// `path` is only used by the static fallback (to locate/parse the source);
/// the runtime path resolves `module_name` purely through Python's own
/// import machinery.
pub fn document_module_auto(
    path: &Path,
    module_name: &str,
    options: &AutodocOptions,
    mock_imports: &[String],
) -> Result<String, AutodocError> {
    match crate::autodoc_runtime::introspect_module(module_name, mock_imports) {
        Ok(modinfo) => Ok(render_module_from_runtime(&modinfo, options, mock_imports)),
        Err(_) => document_module_with_options(path, options),
    }
}

fn has_no_index_option(rst: &str) -> bool {
    let mut directive_indent = None;
    for line in rst.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.is_empty() {
            directive_indent = None;
        } else if trimmed.starts_with(".. ") {
            directive_indent = Some(indent);
        } else if trimmed == ":no-index:"
            && directive_indent.is_some_and(|directive_indent| indent > directive_indent)
        {
            return true;
        } else if !trimmed.starts_with(':') {
            directive_indent = None;
        }
    }
    false
}

/// Render a documented class with runtime introspection when available and a
/// static source fallback when imports or introspection fail.
pub fn document_class_auto(
    path: &Path,
    module_name: &str,
    class_name: &str,
    qualified_name: &str,
    options: &AutodocOptions,
    mock_imports: &[String],
) -> Result<String, AutodocError> {
    let source = std::fs::read_to_string(path)?;
    let static_rendered =
        document_class_source_with_options(class_name, qualified_name, &source, options);
    if let Ok(rendered) = &static_rendered
        && has_no_index_option(rendered)
    {
        return Ok(rendered.clone());
    }

    if let Ok(classinfo) =
        crate::autodoc_runtime::introspect_class(module_name, class_name, mock_imports)
    {
        return Ok(render_class_from_runtime(
            &classinfo,
            qualified_name,
            options,
        ));
    }

    static_rendered
}

/// Render one callable with runtime introspection when available, falling
/// back to the static source parser for modules that cannot be imported.
pub fn document_function_auto(
    path: &Path,
    module_name: &str,
    function_name: &str,
    qualified_name: &str,
    mock_imports: &[String],
) -> Result<String, AutodocError> {
    let source = std::fs::read_to_string(path)?;
    let static_rendered = document_function_source(function_name, qualified_name, &source);
    if let Ok(rendered) = &static_rendered {
        return Ok(rendered.clone());
    }

    if let Ok(function) =
        crate::autodoc_runtime::introspect_function(module_name, function_name, mock_imports)
    {
        let mut rendered = format!(
            ".. py:function:: {qualified_name}{}\n",
            function.signature.as_deref().unwrap_or("()")
        );
        if let Some(docstring) = function.docstring {
            rendered.push('\n');
            rendered.push_str(&indent(&docstring, 3));
            rendered.push('\n');
        }
        return Ok(rendered);
    }

    static_rendered
}

/// Render one top-level class from Python source without importing the module.
pub fn document_class_source_with_options(
    class_name: &str,
    qualified_name: &str,
    source: &str,
    options: &AutodocOptions,
) -> Result<String, AutodocError> {
    let parsed = parse_module(source).map_err(|error| AutodocError::Parse(error.to_string()))?;
    let class = parsed.suite().iter().find_map(|statement| match statement {
        Stmt::ClassDef(class) if class.name.as_str() == class_name => Some(class),
        _ => None,
    });
    let Some(class) = class else {
        return Err(AutodocError::Parse(format!(
            "class {class_name:?} was not found in the module source"
        )));
    };
    Ok(render_class_with_name(
        class,
        qualified_name,
        options,
        true,
        true,
    ))
}

/// Render one top-level function from Python source without importing it.
pub fn document_function_source(
    function_name: &str,
    qualified_name: &str,
    source: &str,
) -> Result<String, AutodocError> {
    let parsed = parse_module(source).map_err(|error| AutodocError::Parse(error.to_string()))?;
    let function = parsed.suite().iter().find_map(|statement| match statement {
        Stmt::FunctionDef(function) if function.name.as_str() == function_name => Some(function),
        _ => None,
    });
    let Some(function) = function else {
        return Err(AutodocError::Parse(format!(
            "function {function_name:?} was not found in the module source"
        )));
    };
    let rendered = render_function(function, FunctionKind::Function, 0, TypeHints::Signature);
    let local_prefix = format!(".. py:function:: {}", function.name.as_str());
    let qualified_prefix = format!(".. py:function:: {qualified_name}");
    Ok(rendered.replacen(&local_prefix, &qualified_prefix, 1))
}

/// Source-neutral request for Rust/Lean autodoc generation.
#[derive(Debug, Clone)]
pub struct SourceAutodocRequest {
    pub language: SourceLanguage,
    pub analysis: SourceAnalysisRequest,
    pub include_private: bool,
    pub include_deprecated: bool,
    pub include_hidden: bool,
}

impl SourceAutodocRequest {
    pub fn new(source_root: impl Into<PathBuf>, language: SourceLanguage) -> Self {
        let mut analysis = SourceAnalysisRequest::new(source_root);
        analysis.include_private = false;
        Self {
            language,
            analysis,
            include_private: false,
            include_deprecated: true,
            include_hidden: false,
        }
    }
}

/// One parser-native source description produced by the shared autodoc API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredDescription {
    pub language: SourceLanguage,
    pub directive: String,
    pub kind: DeclarationKind,
    pub name: String,
    pub signature: Option<String>,
    pub documentation: String,
    pub source: SourceSpan,
    pub definition: Option<SourceSpan>,
    pub children: Vec<String>,
}

/// Language-specific policy for source declaration directives and signatures.
pub trait SourceAutodocRenderer {
    fn language(&self) -> SourceLanguage;
    fn directive_for(&self, kind: &DeclarationKind) -> Option<&'static str>;
    fn signature_for(&self, declaration: &SourceDeclaration) -> Option<String>;
}

fn definition_span_from_attributes(attributes: &BTreeMap<String, String>) -> Option<SourceSpan> {
    let path = attributes.get("lsp:definition_path")?;
    let line = attributes
        .get("lsp:definition_start_line")?
        .parse::<usize>()
        .ok()?;
    let column = attributes
        .get("lsp:definition_start_column")?
        .parse::<usize>()
        .ok()?;
    (line > 0).then(|| {
        SourceSpan::new(
            path,
            SourcePosition {
                byte: 0,
                line,
                column,
            },
            None,
        )
    })
}

/// Rust renderer for the source-neutral autodoc contract.
#[derive(Debug, Clone, Copy, Default)]
pub struct RustSourceRenderer;

impl SourceAutodocRenderer for RustSourceRenderer {
    fn language(&self) -> SourceLanguage {
        SourceLanguage::Rust
    }

    fn directive_for(&self, kind: &DeclarationKind) -> Option<&'static str> {
        Some(match kind {
            DeclarationKind::AssociatedConstant => "rust:associatedconst",
            DeclarationKind::AssociatedType => "rust:associatedtype",
            DeclarationKind::Constant => "rust:constant",
            DeclarationKind::Enum => "rust:enum",
            DeclarationKind::Field => "rust:field",
            DeclarationKind::Function => "rust:function",
            DeclarationKind::Impl => "rust:impl",
            DeclarationKind::Macro => "rust:macro",
            DeclarationKind::Method => "rust:method",
            DeclarationKind::Module => "rust:module",
            DeclarationKind::Static => "rust:static",
            DeclarationKind::Struct => "rust:struct",
            DeclarationKind::Trait => "rust:trait",
            DeclarationKind::TypeAlias => "rust:type",
            DeclarationKind::Union => "rust:union",
            DeclarationKind::Variant => "rust:variant",
            _ => return None,
        })
    }

    fn signature_for(&self, declaration: &SourceDeclaration) -> Option<String> {
        declaration
            .signature
            .as_ref()
            .map(|signature| format!("{} {signature}", declaration.qualified_name))
    }
}

/// Lean renderer for the source-neutral autodoc contract.
#[derive(Debug, Clone, Copy, Default)]
pub struct LeanSourceRenderer;

impl SourceAutodocRenderer for LeanSourceRenderer {
    fn language(&self) -> SourceLanguage {
        SourceLanguage::Lean
    }

    fn directive_for(&self, kind: &DeclarationKind) -> Option<&'static str> {
        Some(match kind {
            DeclarationKind::Abbrev => "lean:abbrev",
            DeclarationKind::Attribute => "lean:attribute",
            DeclarationKind::Axiom => "lean:axiom",
            DeclarationKind::Class => "lean:class",
            DeclarationKind::Definition => "lean:def",
            DeclarationKind::Example => "lean:example",
            DeclarationKind::Field => "lean:field",
            DeclarationKind::Inductive => "lean:inductive",
            DeclarationKind::Instance => "lean:instance",
            DeclarationKind::Lemma => "lean:lemma",
            DeclarationKind::Macro => "lean:macro",
            DeclarationKind::Module => "lean:module",
            DeclarationKind::Namespace => "lean:namespace",
            DeclarationKind::Notation => "lean:notation",
            DeclarationKind::Opaque => "lean:opaque",
            DeclarationKind::Structure => "lean:structure",
            DeclarationKind::Syntax => "lean:syntax",
            DeclarationKind::Tactic => "lean:tactic",
            DeclarationKind::Theorem => "lean:theorem",
            DeclarationKind::Variant => "lean:constructor",
            _ => return None,
        })
    }

    fn signature_for(&self, declaration: &SourceDeclaration) -> Option<String> {
        declaration
            .signature
            .clone()
            .or_else(|| Some(declaration.qualified_name.clone()))
    }
}

/// Render a source snapshot into structured descriptions without exposing
/// rustdoc or Arborium types to downstream consumers.
pub fn document_source<A: SourceSnapshotProvider + ?Sized, R: SourceAutodocRenderer>(
    request: &SourceAutodocRequest,
    analyzer: &A,
    renderer: &R,
) -> Result<Vec<StructuredDescription>, AnalysisError> {
    let snapshot = analyzer.analyze(&request.analysis)?;
    if request.language != renderer.language() || snapshot.language != renderer.language() {
        return Err(AnalysisError::InvalidRequest(format!(
            "source renderer is for {}, but analyzer produced {}",
            renderer.language(),
            snapshot.language
        )));
    }
    let include_private = request.include_private || request.analysis.include_private;
    let mut declarations = snapshot
        .declarations
        .into_iter()
        .filter(|declaration| {
            (include_private || !matches!(declaration.visibility, Visibility::Private))
                && (request.include_deprecated || !declaration.deprecated)
                && (request.include_hidden || !declaration.noindex)
                && renderer.directive_for(&declaration.kind).is_some()
        })
        .collect::<Vec<_>>();
    declarations.sort_by(|left, right| {
        left.qualified_name
            .cmp(&right.qualified_name)
            .then(left.kind.cmp(&right.kind))
    });
    Ok(declarations
        .into_iter()
        .filter_map(|declaration| {
            let directive = renderer.directive_for(&declaration.kind)?.to_string();
            let signature = renderer.signature_for(&declaration);
            let definition = definition_span_from_attributes(&declaration.attributes);
            Some(StructuredDescription {
                language: declaration.language,
                directive,
                kind: declaration.kind,
                name: declaration.qualified_name,
                signature,
                documentation: declaration.documentation,
                source: declaration.source,
                definition,
                children: declaration.children,
            })
        })
        .collect())
}

/// Render structured source descriptions through the parser's native domain
/// directive path. Unsupported declarations have already been filtered by
/// `document_source`, never silently emitted as plain paragraphs.
pub fn render_source_rst(descriptions: &[StructuredDescription]) -> String {
    render_source_rst_with_definition_url_template(descriptions, None)
}

/// Render optional project-mapped links for normalized definition locations.
/// Templates support `{path}`, `{line}`, and `{column}` and are opt-in so
/// default output never invents source links.
pub fn render_source_rst_with_definition_url_template(
    descriptions: &[StructuredDescription],
    url_template: Option<&str>,
) -> String {
    let mut output = String::new();
    for description in descriptions {
        if let (Some(template), Some(definition)) = (url_template, &description.definition) {
            if let Some(url) = definition_url(template, definition) {
                output.push_str(&format!(
                    "Source: `{}:{} <{}>`_\n\n",
                    encode_source_path(&definition.path),
                    definition.start.line,
                    url
                ));
            }
        }
        let signature = description
            .signature
            .as_deref()
            .unwrap_or(&description.name);
        let argument = if description.language == SourceLanguage::Lean {
            description.name.as_str()
        } else {
            signature.trim()
        };
        output.push_str(&format!(".. {}:: {argument}\n", description.directive));
        if description.language == SourceLanguage::Lean && signature.trim() != description.name {
            output.push('\n');
            for line in signature.lines() {
                output.push_str("   ");
                output.push_str(line);
                output.push('\n');
            }
        }
        if !description.documentation.is_empty() {
            output.push('\n');
            for line in description.documentation.lines() {
                output.push_str("   ");
                output.push_str(line);
                output.push('\n');
            }
        }
        output.push('\n');
    }
    output
}

fn definition_url(template: &str, definition: &SourceSpan) -> Option<String> {
    if !template.contains("{path}") {
        return None;
    }
    let url = template
        .replace("{path}", &encode_source_path(&definition.path))
        .replace("{line}", &definition.start.line.to_string())
        .replace("{column}", &definition.start.column.to_string());
    let has_disallowed_scheme = url.split_once(':').is_some_and(|(scheme, _)| {
        let is_scheme = scheme
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
            && scheme.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
            });
        is_scheme && !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
    });
    if has_disallowed_scheme
        || url
            .chars()
            .any(|character| character.is_whitespace() || matches!(character, '<' | '>' | '`'))
    {
        return None;
    }
    Some(url)
}

fn encode_source_path(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn member_kind_tag(kind: crate::autodoc_runtime::MemberKind) -> MemberKindTag {
    use crate::autodoc_runtime::MemberKind as K;
    match kind {
        K::Attribute => MemberKindTag::Attribute,
        K::Class => MemberKindTag::Class,
        K::Exception => MemberKindTag::Exception,
        K::Function => MemberKindTag::Function,
        K::Method => MemberKindTag::Method,
        K::Module => MemberKindTag::Module,
        K::Property => MemberKindTag::Property,
    }
}

fn render_class_from_runtime(
    classinfo: &crate::autodoc_runtime::ClassIntrospection,
    qualified_name: &str,
    options: &AutodocOptions,
) -> String {
    use crate::autodoc_runtime::MemberKind;

    let mut out = format!(
        ".. py:class:: {qualified_name}{}\n",
        classinfo.signature.as_deref().unwrap_or("")
    );
    if let Some(doc) = &classinfo.docstring {
        out.push('\n');
        out.push_str(&indent(doc, 3));
        out.push('\n');
    }

    let candidates = classinfo
        .members
        .iter()
        .enumerate()
        .filter(|(_, member)| options.inherited_members || !member.inherited)
        .map(|(source_order, member)| MemberCandidate {
            name: member.name.clone(),
            has_doc: member.docstring.is_some(),
            source_order,
            kind: member_kind_tag(member.kind),
        })
        .collect::<Vec<_>>();
    for name in select_members(&candidates, options, None) {
        let Some(member) = classinfo.members.iter().find(|member| {
            member.name == name && (options.inherited_members || !member.inherited)
        }) else {
            continue;
        };
        let directive = match member.kind {
            MemberKind::Property => "property",
            MemberKind::Attribute => "attribute",
            _ => "method",
        };
        let signature = if let Some(overload) = member.overloads.first() {
            strip_method_receiver(overload)
        } else {
            let signature = member.signature.as_deref().unwrap_or("");
            if matches!(member.kind, MemberKind::Method | MemberKind::Function) {
                strip_method_receiver(signature)
            } else {
                signature.to_string()
            }
        };
        out.push('\n');
        out.push_str(&indent(
            &format!(".. py:{directive}:: {}{signature}\n", member.name),
            3,
        ));
        for overload in member.overloads.iter().skip(1) {
            let overload = strip_method_receiver(overload);
            out.push_str(&format!(
                "{}{}{}\n",
                " ".repeat(18),
                member.name,
                overload
            ));
        }
        if let Some(doc) = &member.docstring {
            out.push('\n');
            out.push_str(&indent(&indent(doc, 3), 3));
            out.push('\n');
        }
    }

    out
}

pub fn strip_method_receiver(signature: &str) -> String {
    let Some(open_paren) = signature.find('(') else {
        return signature.to_string();
    };
    let prefix = &signature[..open_paren];
    let inner = &signature[open_paren + 1..];
    let Some((receiver, rest)) = inner.split_once(',') else {
        let Some((parameters, suffix)) = inner.split_once(')') else {
            return signature.to_string();
        };
        let receiver = parameters.split(':').next().unwrap_or(parameters).trim();
        return if matches!(receiver, "self" | "cls") {
            format!("{prefix}(){suffix}")
        } else {
            signature.to_string()
        };
    };
    let receiver = receiver.split(':').next().unwrap_or(receiver).trim();
    if matches!(receiver, "self" | "cls") {
        format!("{prefix}({}", rest.trim_start())
    } else {
        signature.to_string()
    }
}

fn render_unindexed_overload(rendered: &str) -> String {
    let Some(signature_end) = rendered.find('\n') else {
        return format!("{rendered}\n      :no-index:\n");
    };
    let mut output = String::with_capacity(rendered.len() + 18);
    output.push_str(&rendered[..=signature_end]);
    output.push_str("      :no-index:\n");
    output.push_str(&rendered[signature_end + 1..]);
    output
}

/// Render RST from a runtime [`crate::autodoc_runtime::ModuleIntrospection`],
/// applying the same [`AutodocOptions`] filtering as the static path.
/// `str(inspect.signature(obj))` already includes the surrounding parens
/// and any `-> ReturnType` suffix, so it's embedded directly after the name.
fn render_module_from_runtime(
    modinfo: &crate::autodoc_runtime::ModuleIntrospection,
    options: &AutodocOptions,
    mock_imports: &[String],
) -> String {
    use crate::autodoc_runtime::MemberKind;

    let mut out = String::new();
    out.push_str(&format!(".. py:module:: {}\n", modinfo.name));
    if let Some(doc) = &modinfo.docstring {
        out.push('\n');
        out.push_str(doc);
        out.push('\n');
    }

    let candidates: Vec<MemberCandidate> = modinfo
        .members
        .iter()
        .enumerate()
        .map(|(idx, m)| MemberCandidate {
            name: m.name.clone(),
            has_doc: m.docstring.is_some(),
            source_order: idx,
            kind: member_kind_tag(m.kind),
        })
        .collect();
    let selected = select_members(&candidates, options, modinfo.all.as_deref());

    for name in &selected {
        let Some(member) = modinfo.members.iter().find(|m| &m.name == name) else {
            continue;
        };
        match member.kind {
            MemberKind::Function => {
                out.push('\n');
                out.push_str(&format!(
                    ".. py:function:: {}{}\n",
                    member.name,
                    member.signature.as_deref().unwrap_or("()")
                ));
                if let Some(doc) = &member.docstring {
                    out.push('\n');
                    out.push_str(&indent(doc, 3));
                    out.push('\n');
                }
            }
            MemberKind::Class | MemberKind::Exception => {
                let directive = if member.kind == MemberKind::Exception {
                    "exception"
                } else {
                    "class"
                };
                out.push('\n');
                out.push_str(&format!(".. py:{directive}:: {}\n", member.name));
                if let Some(doc) = &member.docstring {
                    out.push('\n');
                    out.push_str(&indent(doc, 3));
                    out.push('\n');
                }
                if let Ok(classinfo) = crate::autodoc_runtime::introspect_class(
                    &modinfo.name,
                    &member.name,
                    mock_imports,
                ) {
                    let method_candidates: Vec<MemberCandidate> = classinfo
                        .members
                        .iter()
                        .enumerate()
                        .map(|(idx, m)| MemberCandidate {
                            name: m.name.clone(),
                            has_doc: m.docstring.is_some(),
                            source_order: idx,
                            kind: member_kind_tag(m.kind),
                        })
                        .collect();
                    for method_name in select_members(&method_candidates, options, None) {
                        let Some(m) = classinfo.members.iter().find(|x| x.name == method_name)
                        else {
                            continue;
                        };
                        let directive = match m.kind {
                            crate::autodoc_runtime::MemberKind::Property => "property",
                            _ => "method",
                        };
                        out.push('\n');
                        out.push_str(&indent(
                            &format!(
                                ".. py:{directive}:: {}{}\n",
                                m.name,
                                m.signature.as_deref().unwrap_or("")
                            ),
                            3,
                        ));
                        if let Some(doc) = &m.docstring {
                            out.push('\n');
                            out.push_str(&indent(doc, 6));
                            out.push('\n');
                        }
                    }
                }
            }
            _ => {}
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FixtureAnalyzer;

    impl SourceSnapshotProvider for FixtureAnalyzer {
        fn analyze(
            &self,
            _request: &SourceAnalysisRequest,
        ) -> Result<crate::source_analysis::AnalysisSnapshot, AnalysisError> {
            let source = SourceSpan::new(
                "src/lib.rs",
                crate::source_analysis::SourcePosition {
                    byte: 0,
                    line: 1,
                    column: 0,
                },
                None,
            );
            let mut public = SourceDeclaration::new(
                SourceLanguage::Rust,
                "fixture",
                "crate::answer",
                "::",
                DeclarationKind::Function,
                Some("fn() -> i32".to_owned()),
                None,
                "Returns the answer.",
                Visibility::Public,
                source.clone(),
            );
            public.add_alias("crate::meaning");
            let private = SourceDeclaration::new(
                SourceLanguage::Rust,
                "fixture",
                "crate::internal",
                "::",
                DeclarationKind::Struct,
                None,
                None,
                "Internal implementation.",
                Visibility::Private,
                source.clone(),
            );
            let mut deprecated = SourceDeclaration::new(
                SourceLanguage::Rust,
                "fixture",
                "crate::old_answer",
                "::",
                DeclarationKind::Function,
                Some("fn()".to_owned()),
                None,
                "Deprecated answer.",
                Visibility::Public,
                source.clone(),
            );
            deprecated.deprecated = true;
            let mut hidden = SourceDeclaration::new(
                SourceLanguage::Rust,
                "fixture",
                "crate::hidden",
                "::",
                DeclarationKind::Function,
                Some("fn()".to_owned()),
                None,
                "Hidden answer.",
                Visibility::Public,
                source,
            );
            hidden.noindex = true;
            Ok(crate::source_analysis::AnalysisSnapshot::new(
                SourceLanguage::Rust,
                "fixture",
                "1",
                "/tmp/src",
                "hash",
                vec![private, hidden, deprecated, public],
                Vec::new(),
            ))
        }
    }

    #[test]
    fn module_docstring_is_rendered() {
        let src = "\"\"\"Top-level module docs.\"\"\"\n\ndef noop():\n    pass\n";
        let rst = document_module_source("mymod", src).unwrap();
        assert!(rst.contains(".. py:module:: mymod"));
        assert!(rst.contains("Top-level module docs."));
    }

    #[test]
    fn source_autodoc_filters_and_renders_structured_declarations() {
        let mut request = SourceAutodocRequest::new("/tmp/src", SourceLanguage::Rust);
        request.include_deprecated = false;
        let descriptions =
            document_source(&request, &FixtureAnalyzer, &RustSourceRenderer).unwrap();
        assert_eq!(descriptions.len(), 1);
        assert_eq!(descriptions[0].name, "crate::answer");
        assert_eq!(descriptions[0].directive, "rust:function");
        let rst = render_source_rst(&descriptions);
        assert!(rst.contains(".. rust:function:: crate::answer fn() -> i32"));
        assert!(rst.contains("   Returns the answer."));
        assert!(!rst.contains("internal"));
        assert!(!rst.contains("old_answer"));
        assert!(!rst.contains("hidden"));
    }

    #[test]
    fn definition_links_require_mapping_and_encode_source_path() {
        let descriptions = [StructuredDescription {
            language: SourceLanguage::Rust,
            directive: "rust:function".into(),
            kind: DeclarationKind::Function,
            name: "crate::answer".into(),
            signature: Some("fn()".into()),
            documentation: String::new(),
            source: SourceSpan::new(
                "src/api.rs",
                SourcePosition {
                    byte: 0,
                    line: 1,
                    column: 0,
                },
                None,
            ),
            definition: Some(SourceSpan::new(
                "src/api file.rs",
                SourcePosition {
                    byte: 0,
                    line: 7,
                    column: 2,
                },
                None,
            )),
            children: Vec::new(),
        }];

        assert!(!render_source_rst(&descriptions).contains("Source:"));
        let linked = render_source_rst_with_definition_url_template(
            &descriptions,
            Some("https://example.test/blob/main/{path}#L{line}-C{column}"),
        );
        assert!(linked.contains(
            "Source: `src/api%20file.rs:7 <https://example.test/blob/main/src/api%20file.rs#L7-C2>`_"
        ));
        assert!(
            !render_source_rst_with_definition_url_template(
                &descriptions,
                Some("file:///workspace/{path}")
            )
            .contains("Source:")
        );
        assert!(
            !render_source_rst_with_definition_url_template(
                &descriptions,
                Some("javascript:alert(1)/{path}")
            )
            .contains("Source:")
        );
    }

    #[test]
    fn function_signature_and_docstring() {
        let src = "\
def greet(name, greeting='hello', *args, loud=False, **kwargs):
    \"\"\"Greet someone.\"\"\"
    return None
";
        let rst = document_module_source("m", src).unwrap();
        assert!(
            rst.contains(
                ".. py:function:: greet(name, greeting='hello', *args, loud=False, **kwargs)"
            ),
            "got:\n{rst}"
        );
        assert!(rst.contains("Greet someone."));
    }

    #[test]
    fn class_with_methods_and_bases() {
        let src = "\
class Widget(Base):
    \"\"\"A widget.\"\"\"

    def __init__(self, size):
        \"\"\"Make a widget.\"\"\"
        self.size = size

    def area(self):
        \"\"\"Return area.\"\"\"
        return self.size ** 2

    def _private(self):
        pass
";
        let rst = document_module_source("m", src).unwrap();
        assert!(rst.contains(".. py:class:: Widget(Base)"), "got:\n{rst}");
        assert!(rst.contains("A widget."));
        assert!(rst.contains(".. py:method:: __init__(self, size)"));
        assert!(rst.contains(".. py:method:: area(self)"));
        // Private method must be skipped.
        assert!(!rst.contains("_private"), "private method leaked:\n{rst}");
    }

    #[test]
    fn class_overloads_render_unindexed_signatures_before_implementation() {
        let source = "\
from typing import overload

class EventManager:
    @overload
    def connect(self, name: str) -> int: ...

    @overload
    def connect(self, name: str, callback) -> int: ...

    def connect(self, name, callback=None):
        \"\"\"Register a custom Sphinx event.\"\"\"
        return 1
";
        let rendered = document_class_source_with_options(
            "EventManager",
            "sphinx.events.EventManager",
            source,
            &AutodocOptions {
                members: MemberSelector::All,
                ..AutodocOptions::default()
            },
        )
        .unwrap();
        assert!(!rendered.contains("callback=None"));
    }

    #[test]
    fn document_class_auto_keeps_static_overloads_when_runtime_import_fails() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("events.py");
        let source = "\
from typing import overload

class EventManager:
    @overload
    def connect(self, name: str) -> int: ...

    @overload
    def connect(self, name: str, callback) -> int: ...

    def connect(self, name, callback=None):
        \"\"\"Register a Sphinx event.\"\"\"
        return 1
";
        std::fs::write(&path, source).unwrap();
        let rendered = document_class_auto(
            &path,
            "missing_events_module_for_autodoc_test",
            "EventManager",
            "sphinx.events.EventManager",
            &AutodocOptions {
                members: MemberSelector::All,
                ..AutodocOptions::default()
            },
            &[],
        )
        .unwrap();

        assert_eq!(rendered.matches(".. py:method:: connect(").count(), 2);
        assert_eq!(rendered.matches(":no-index:").count(), 1);
        assert!(rendered.contains("Register a Sphinx event."));
    }

    #[test]
    fn document_class_auto_filters_inherited_members_unless_requested() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stdlib-fallback.py");
        std::fs::write(&path, "").unwrap();
        let options = AutodocOptions {
            members: MemberSelector::All,
            ..AutodocOptions::default()
        };
        let rendered = document_class_auto(
            &path,
            "collections",
            "Counter",
            "collections.Counter",
            &options,
            &[],
        )
        .unwrap();
        assert!(rendered.contains(".. py:method:: most_common("), "{rendered}");
        assert!(!rendered.contains(".. py:method:: items("), "{rendered}");

        let inherited = document_class_auto(
            &path,
            "collections",
            "Counter",
            "collections.Counter",
            &AutodocOptions {
                inherited_members: true,
                ..options
            },
            &[],
        )
        .unwrap();
        assert!(inherited.contains(".. py:method:: items("), "{inherited}");
    }

    #[test]
    fn document_class_auto_ignores_builtin_value_type_docstrings() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../sphinx/sphinx/domains/_index.py");
        let rendered = document_class_auto(
            &path,
            "sphinx.domains._index",
            "Index",
            "sphinx.domains.Index",
            &AutodocOptions {
                members: MemberSelector::All,
                ..AutodocOptions::default()
            },
            &[],
        )
        .unwrap();

        assert!(
            !rendered.contains(".. py:attribute:: shortname"),
            "{rendered}"
        );
    }

    #[test]
    fn document_class_auto_uses_source_comments_for_attribute_docs() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../sphinx/sphinx/util/docutils.py");
        let rendered = document_class_auto(
            &path,
            "sphinx.util.docutils",
            "SphinxRole",
            "sphinx.util.docutils.SphinxRole",
            &AutodocOptions {
                members: MemberSelector::All,
                ..AutodocOptions::default()
            },
            &[],
        )
        .unwrap();

        assert!(rendered.contains(".. py:attribute:: content"), "{rendered}");
        assert!(
            rendered.contains("directive content for customisation"),
            "{rendered}"
        );
    }

    #[test]
    fn private_toplevel_names_skipped() {
        let src = "\
def _hidden():
    pass

def visible():
    pass

class _Secret:
    pass

class Public:
    pass
";
        let rst = document_module_source("m", src).unwrap();
        assert!(rst.contains(".. py:function:: visible()"));
        assert!(rst.contains(".. py:class:: Public"));
        assert!(!rst.contains("_hidden"));
        assert!(!rst.contains("_Secret"));
    }

    #[test]
    fn dedent_docstring_multiline() {
        let raw = "First line.\n\n    Indented body.\n    More body.\n    ";
        let out = dedent_docstring(raw);
        assert!(out.starts_with("First line."));
        assert!(out.contains("Indented body."));
        // The common indent must be stripped.
        assert!(!out.contains("    Indented"));
    }

    #[test]
    fn positional_only_and_keyword_only() {
        let src = "\
def f(a, b, /, c, *, d, e=5):
    pass
";
        let rst = document_module_source("m", src).unwrap();
        assert!(
            rst.contains(".. py:function:: f(a, b, /, c, *, d, e=5)"),
            "got:\n{rst}"
        );
    }

    #[test]
    fn parse_error_is_reported() {
        let src = "def broken(:\n";
        let err = document_module_source("m", src).unwrap_err();
        assert!(matches!(err, AutodocError::Parse(_)));
    }

    #[test]
    fn no_module_docstring_still_lists_members() {
        let src = "def a():\n    pass\n";
        let rst = document_module_source("m", src).unwrap();
        assert!(rst.contains(".. py:module:: m"));
        assert!(rst.contains(".. py:function:: a()"));
    }

    // ── H9c: type hints ──────────────────────────────────────────────────

    #[test]
    fn type_hints_rendered_by_default() {
        let src = "\
def add(a: int, b: int = 0) -> int:
    \"\"\"Add.\"\"\"
    return a + b
";
        let rst = document_module_source("m", src).unwrap();
        assert!(
            rst.contains(".. py:function:: add(a: int, b: int = 0) -> int"),
            "got:\n{rst}"
        );
    }

    #[test]
    fn type_hints_stripped_when_none_mode() {
        let src = "\
def add(a: int, b: int = 0) -> int:
    pass
";
        let mut opts = AutodocOptions::legacy_default();
        opts.typehints = TypeHints::None;
        let rst = document_module_source_with_options("m", src, &opts).unwrap();
        assert!(rst.contains(".. py:function:: add(a, b=0)"), "got:\n{rst}");
        assert!(!rst.contains("int"), "got:\n{rst}");
    }

    #[test]
    fn subscript_type_hint_renders() {
        let src = "\
from typing import Optional
def f(x: Optional[int]) -> None:
    pass
";
        let rst = document_module_source("m", src).unwrap();
        assert!(
            rst.contains(".. py:function:: f(x: Optional[int]) -> None"),
            "got:\n{rst}"
        );
    }

    #[test]
    fn pep604_union_type_hint_renders() {
        let src = "def f(x: int | None):\n    pass\n";
        let rst = document_module_source("m", src).unwrap();
        assert!(
            rst.contains(".. py:function:: f(x: int | None)"),
            "got:\n{rst}"
        );
    }

    // ── H9c: decorators ──────────────────────────────────────────────────

    #[test]
    fn property_renders_without_signature() {
        let src = "\
class C:
    @property
    def value(self):
        \"\"\"The value.\"\"\"
        return 1
";
        let rst = document_module_source("m", src).unwrap();
        assert!(rst.contains(".. py:property:: value\n"), "got:\n{rst}");
        assert!(!rst.contains("value(self)"), "got:\n{rst}");
    }

    #[test]
    fn staticmethod_and_classmethod_render_distinct_directives() {
        let src = "\
class C:
    @staticmethod
    def make():
        pass

    @classmethod
    def from_thing(cls):
        pass
";
        let rst = document_module_source("m", src).unwrap();
        assert!(rst.contains(".. py:staticmethod:: make()"), "got:\n{rst}");
        assert!(
            rst.contains(".. py:classmethod:: from_thing(cls)"),
            "got:\n{rst}"
        );
    }

    #[test]
    fn exception_subclass_renders_as_exception_directive() {
        let src = "\
class MyError(Exception):
    \"\"\"Custom error.\"\"\"
    pass
";
        let rst = document_module_source("m", src).unwrap();
        assert!(
            rst.contains(".. py:exception:: MyError(Exception)"),
            "got:\n{rst}"
        );
    }

    // ── H9b: member selection options ────────────────────────────────────

    #[test]
    fn no_members_option_shows_only_docstring() {
        let src = "\"\"\"Doc.\"\"\"\n\ndef a():\n    pass\n";
        let opts = AutodocOptions::default(); // members: Unset
        let rst = document_module_source_with_options("m", src, &opts).unwrap();
        assert!(rst.contains(".. py:module:: m"));
        assert!(!rst.contains("py:function"), "got:\n{rst}");
    }

    #[test]
    fn undoc_members_false_hides_undocumented() {
        let src = "\
def documented():
    \"\"\"Has docs.\"\"\"
    pass

def undocumented():
    pass
";
        let opts = AutodocOptions {
            members: MemberSelector::All,
            undoc_members: false,
            ..Default::default()
        };
        let rst = document_module_source_with_options("m", src, &opts).unwrap();
        assert!(rst.contains("py:function:: documented"), "got:\n{rst}");
        assert!(!rst.contains("undocumented"), "got:\n{rst}");
    }

    #[test]
    fn explicit_members_list_bypasses_undoc_filter() {
        let src = "\
def a():
    pass

def b():
    pass
";
        let opts = AutodocOptions {
            members: MemberSelector::Named(vec!["a".to_string()]),
            undoc_members: false,
            ..Default::default()
        };
        let rst = document_module_source_with_options("m", src, &opts).unwrap();
        assert!(rst.contains("py:function:: a()"), "got:\n{rst}");
        assert!(!rst.contains("py:function:: b()"), "got:\n{rst}");
    }

    #[test]
    fn private_members_option_includes_underscored_names() {
        let src = "\
class C:
    def pub(self):
        \"\"\"Doc.\"\"\"
        pass

    def _priv(self):
        \"\"\"Doc.\"\"\"
        pass
";
        let mut opts = AutodocOptions::legacy_default();
        opts.private_members = MemberSelector::All;
        let rst = document_module_source_with_options("m", src, &opts).unwrap();
        assert!(rst.contains("py:method:: pub(self)"), "got:\n{rst}");
        assert!(rst.contains("py:method:: _priv(self)"), "got:\n{rst}");
    }

    #[test]
    fn exclude_members_always_wins() {
        let src = "\
def a():
    \"\"\"Doc.\"\"\"
    pass

def b():
    \"\"\"Doc.\"\"\"
    pass
";
        let mut opts = AutodocOptions::legacy_default();
        opts.exclude_members.insert("b".to_string());
        let rst = document_module_source_with_options("m", src, &opts).unwrap();
        assert!(rst.contains("py:function:: a()"), "got:\n{rst}");
        assert!(!rst.contains("py:function:: b()"), "got:\n{rst}");
    }

    #[test]
    fn member_order_alphabetical() {
        let src = "\
def zeta():
    \"\"\"Doc.\"\"\"
    pass

def alpha():
    \"\"\"Doc.\"\"\"
    pass
";
        let mut opts = AutodocOptions::legacy_default();
        opts.member_order = MemberOrder::Alphabetical;
        let rst = document_module_source_with_options("m", src, &opts).unwrap();
        let alpha_pos = rst.find("py:function:: alpha").unwrap();
        let zeta_pos = rst.find("py:function:: zeta").unwrap();
        assert!(alpha_pos < zeta_pos, "got:\n{rst}");
    }

    #[test]
    fn module_all_restricts_bare_members() {
        let src = "\
__all__ = ['keep']

def keep():
    pass

def drop():
    pass
";
        let opts = AutodocOptions {
            members: MemberSelector::All,
            undoc_members: true,
            ..Default::default()
        };
        let rst = document_module_source_with_options("m", src, &opts).unwrap();
        assert!(rst.contains("py:function:: keep()"), "got:\n{rst}");
        assert!(!rst.contains("py:function:: drop()"), "got:\n{rst}");
    }

    // ── select_members unit tests ────────────────────────────────────────

    #[test]
    fn select_members_groupwise_orders_by_kind_then_name() {
        let candidates = vec![
            MemberCandidate {
                name: "b_method".to_string(),
                has_doc: true,
                source_order: 0,
                kind: MemberKindTag::Method,
            },
            MemberCandidate {
                name: "a_attr".to_string(),
                has_doc: true,
                source_order: 1,
                kind: MemberKindTag::Attribute,
            },
            MemberCandidate {
                name: "a_method".to_string(),
                has_doc: true,
                source_order: 2,
                kind: MemberKindTag::Method,
            },
        ];
        let opts = AutodocOptions {
            members: MemberSelector::All,
            member_order: MemberOrder::Groupwise,
            ..Default::default()
        };
        let selected = select_members(&candidates, &opts, None);
        assert_eq!(selected, vec!["a_attr", "a_method", "b_method"]);
    }

    #[test]
    fn option_pairs_and_selection_matrix_cover_all_selector_modes() {
        let opts = AutodocOptions::from_option_pairs(&[
            ("members".into(), "".into()),
            ("private-members".into(), "_hidden".into()),
            ("special-members".into(), "".into()),
            ("inherited-members".into(), "".into()),
            ("exclude-members".into(), "drop, ,ignored".into()),
            ("member-order".into(), "bysource".into()),
            ("unknown-option".into(), "ignored".into()),
        ]);
        assert_eq!(opts.members, MemberSelector::All);
        assert_eq!(
            opts.private_members,
            MemberSelector::Named(vec!["_hidden".into()])
        );
        assert_eq!(opts.special_members, MemberSelector::All);
        assert!(opts.inherited_members);
        assert!(opts.exclude_members.contains("drop"));
        assert!(!opts.exclude_members.contains(""));
        assert_eq!(opts.member_order, MemberOrder::Bysource);

        let candidates = vec![
            MemberCandidate {
                name: "public".into(),
                has_doc: true,
                source_order: 2,
                kind: MemberKindTag::Function,
            },
            MemberCandidate {
                name: "_hidden".into(),
                has_doc: true,
                source_order: 0,
                kind: MemberKindTag::Attribute,
            },
            MemberCandidate {
                name: "__dunder__".into(),
                has_doc: true,
                source_order: 1,
                kind: MemberKindTag::Method,
            },
            MemberCandidate {
                name: "undoc".into(),
                has_doc: false,
                source_order: 3,
                kind: MemberKindTag::Class,
            },
            MemberCandidate {
                name: "drop".into(),
                has_doc: true,
                source_order: 4,
                kind: MemberKindTag::Function,
            },
        ];
        let selected = select_members(&candidates, &opts, None);
        assert_eq!(selected, vec!["_hidden", "__dunder__", "public"]);

        let mut named = AutodocOptions {
            members: MemberSelector::Named(vec!["undoc".into(), "public".into()]),
            ..Default::default()
        };
        named.exclude_members.insert("public".into());
        assert_eq!(select_members(&candidates, &named, None), vec!["undoc"]);

        let all = AutodocOptions {
            members: MemberSelector::All,
            undoc_members: true,
            ..Default::default()
        };
        assert_eq!(
            select_members(&candidates, &all, Some(&["public".into(), "undoc".into()])),
            vec!["public", "undoc"]
        );
    }

    #[test]
    fn signature_rendering_covers_complex_defaults_annotations_and_markers() {
        let source = r#"
def f(a: int = -1, /, b: str = "x", *args: list[int], flag: bool = True, **kwargs: dict[str, int]) -> tuple[int, str]:
    """Function docs."""
    pass
"#;
        let rst =
            document_module_source_with_options("m", source, &AutodocOptions::legacy_default())
                .unwrap();
        assert!(rst.contains("py:function:: f(a: int = -1, /, b: str = 'x', *args: list[int], flag: bool = True, **kwargs: dict[str, int]) -> tuple[int, str]"), "{rst}");
        assert!(rst.contains("Function docs."), "{rst}");

        let mut none = AutodocOptions::legacy_default();
        none.typehints = TypeHints::None;
        let stripped = document_module_source_with_options("m", source, &none).unwrap();
        assert!(
            stripped.contains("py:function:: f(a=-1, /, b='x', *args, flag=True, **kwargs)"),
            "{stripped}"
        );
        assert!(!stripped.contains("-> tuple"));
    }

    #[test]
    fn strip_method_receiver_preserves_return_annotation_for_self_only_methods() {
        assert_eq!(strip_method_receiver("(self) -> None"), "() -> None");
        assert_eq!(strip_method_receiver("(cls: type) -> int"), "() -> int");
        assert_eq!(
            strip_method_receiver("get_objects(self) -> None"),
            "get_objects() -> None"
        );
        assert_eq!(
            strip_method_receiver("Widget.close(self, target: str)"),
            "Widget.close(target: str)"
        );
    }

    #[test]
    fn class_method_tuple_defaults_keep_the_signature_closing_paren() {
        let source = "class EventManager:\n    def emit(self, name: str, *args: Any, allowed_exceptions: tuple[type[Exception], ...] = ()) -> list[Any]:\n        pass\n";
        let rendered = document_class_source_with_options(
            "EventManager",
            "sphinx.events.EventManager",
            source,
            &AutodocOptions {
                members: MemberSelector::All,
                undoc_members: true,
                ..AutodocOptions::default()
            },
        )
        .unwrap();

        assert!(
            rendered.contains("emit(name: str, *args: Any, allowed_exceptions: tuple[type[Exception], ...] = ()) -> list[Any]"),
            "got:\n{rendered}"
        );
    }

    #[test]
    fn quoted_forward_annotations_render_as_type_expressions() {
        let source = "\
def callback(name: 'str', count: 'int') -> 'None':
    \"\"\"Process a callback.\"\"\"
    pass
";
        let rendered = document_module_source_with_options(
            "events",
            source,
            &AutodocOptions {
                members: MemberSelector::All,
                undoc_members: true,
                ..AutodocOptions::default()
            },
        )
        .unwrap();
        assert!(
            rendered.contains("callback(name: str, count: int) -> None"),
            "got:\n{rendered}"
        );
    }

    #[test]
    fn signature_type_references_find_nested_type_names_only() {
        let signature = "connect(name: Literal['config-inited'], callback: Callable[[Sphinx, str], None], priority: int) -> None";
        let references = signature_type_references(signature);
        let names = references
            .iter()
            .map(|reference| &signature[reference.start..reference.end])
            .collect::<Vec<_>>();

        assert_eq!(
            names,
            [
                "Literal", "Callable", "Sphinx", "str", "None", "int", "None"
            ]
        );

        let qualified_signature = "sphinx.locale.init(locale_dirs: Iterable[str | os.PathLike[str] | None], language: str | None) -> tuple[NullTranslations, bool]";
        let references = signature_type_references(qualified_signature);
        let names = references
            .iter()
            .map(|reference| &qualified_signature[reference.start..reference.end])
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "Iterable",
                "str",
                "os.PathLike",
                "str",
                "None",
                "str",
                "None",
                "tuple",
                "NullTranslations",
                "bool",
            ]
        );

        let class_signature = "class EventManager(app: Sphinx)";
        let references = signature_type_references(class_signature);
        assert_eq!(references.len(), 1);
        let reference = &references[0];
        assert_eq!(&class_signature[reference.start..reference.end], "Sphinx");

        let signature = "emit(name: str, *args: Any, allowed_exceptions: tuple[type[Exception], ...] = ()) -> list[Any]";
        let references = signature_type_references(signature);
        let names = references
            .iter()
            .map(|reference| &signature[reference.start..reference.end])
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            ["str", "Any", "tuple", "type", "Exception", "list", "Any"]
        );
    }

    #[test]
    fn signature_type_references_scan_each_overload_line() {
        let signature = concat!(
            "Sphinx.connect(event: Literal['config-inited'], callback: Callable[[Sphinx, Config], None], priority: int = 500) -> int\n",
            "Sphinx.connect(event: Literal['builder-inited'], callback: Callable[[Sphinx], None], priority: int = 500) -> int",
        );
        let references = signature_type_references(signature);
        let names = references
            .iter()
            .map(|reference| &signature[reference.start..reference.end])
            .collect::<Vec<_>>();

        assert!(names.contains(&"Literal"), "{names:?}");
        assert!(names.contains(&"Config"), "{names:?}");
        assert!(names.contains(&"int"), "{names:?}");
        assert_eq!(names.iter().filter(|name| **name == "Literal").count(), 2);
    }

    #[test]
    fn signature_type_references_find_names_in_forward_annotations() {
        let signature = "cut_lines(pre: 'int', what: 'Sequence[str] | None' = None, literal: Literal['event'] = 'event')";
        let references = signature_type_references(signature);
        let names = references
            .iter()
            .map(|reference| &signature[reference.start..reference.end])
            .collect::<Vec<_>>();

        assert_eq!(names, ["int", "Sequence", "str", "None", "Literal"]);
    }

    #[test]
    fn signature_type_references_find_type_alias_canonical_types() {
        let signature = "StrPattern = str | re.Pattern[str]";
        let references = signature_type_references(signature);
        let names = references
            .iter()
            .map(|reference| &signature[reference.start..reference.end])
            .collect::<Vec<_>>();

        assert_eq!(names, ["str", "re.Pattern", "str"]);
    }

    // ── H9a static-path fallback (runtime unavailable) ───────────────────

    #[test]
    fn document_module_auto_falls_back_to_static_for_unimportable_module() {
        let tmpdir = tempfile::tempdir().unwrap();
        let path = tmpdir.path().join("totally_unimportable_mod_xyz.py");
        std::fs::write(&path, "def a():\n    \"\"\"Doc.\"\"\"\n    pass\n").unwrap();
        let rst = document_module_auto(
            &path,
            "totally_unimportable_mod_xyz_does_not_exist",
            &AutodocOptions::legacy_default(),
            &[],
        )
        .unwrap();
        assert!(rst.contains("py:function:: a()"), "got:\n{rst}");
    }

    #[test]
    fn document_module_auto_uses_runtime_when_importable() {
        // `json` is always importable in the embedded interpreter; the
        // runtime path should be used (real member list, not the static
        // fallback file which we deliberately make wrong/empty).
        let tmpdir = tempfile::tempdir().unwrap();
        let path = tmpdir.path().join("json.py");
        std::fs::write(&path, "# not the real json module\n").unwrap();
        let opts = AutodocOptions {
            members: MemberSelector::All,
            undoc_members: true,
            ..Default::default()
        };
        let rst = document_module_auto(&path, "json", &opts, &[]).unwrap();
        assert!(rst.contains("py:function:: dumps"), "got:\n{rst}");
    }

    #[test]
    fn autodoc_covers_empty_docstrings_quotes_varargs_source_filters_and_links() {
        assert_eq!(dedent_docstring(""), "");
        assert_eq!(dedent_docstring("\n\nhello\n"), "hello");

        let single_quote_src = "def fn(x: \"a'b\" = \"a'b\"):\n    pass\n\nclass CustomError(Exception):\n    pass\n";
        let rst = document_module_source_with_options(
            "m",
            single_quote_src,
            &AutodocOptions {
                members: MemberSelector::All,
                undoc_members: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rst.contains("py:function:: fn("), "{rst}");
        assert!(rst.contains("py:exception:: CustomError"), "{rst}");

        let varargs_sig = "fn(*args: CustomArg, **kwargs: CustomKw) -> CustomError";
        let refs = signature_type_references(varargs_sig);
        let names: Vec<_> = refs.iter().map(|r| &varargs_sig[r.start..r.end]).collect();
        assert!(names.contains(&"CustomArg"));
        assert!(names.contains(&"CustomKw"));
        assert!(names.contains(&"CustomError"));

        // Blank alias/target type-alias strings return no references.
        assert!(signature_type_references(" = int").is_empty());
        assert!(signature_type_references("MyInt =   ").is_empty());

        // definition_url rejects missing `{path}`, non-http schemes, and unsafe chars.
        let span = crate::source_docs::SourceSpan::new(
            "src/lib.rs",
            crate::source_docs::SourcePosition {
                byte: 0,
                line: 1,
                column: 0,
            },
            None,
        );
        assert!(definition_url("https://example.test/no_placeholder", &span).is_none());
        assert!(definition_url("ftp://example.test/{path}#L{line}", &span).is_none());
        assert!(definition_url("https://example.test/{path} <bad>", &span).is_none());

        // document_source language mismatch error.
        let req = SourceAutodocRequest::new("/tmp", crate::source_docs::SourceLanguage::Lean);
        struct DummyRustProvider;
        impl crate::source_docs::SourceSnapshotProvider for DummyRustProvider {
            fn analyze(
                &self,
                _r: &crate::source_docs::SourceAnalysisRequest,
            ) -> Result<crate::source_docs::AnalysisSnapshot, crate::source_docs::AnalysisError>
            {
                Ok(crate::source_docs::AnalysisSnapshot::new(
                    crate::source_docs::SourceLanguage::Rust,
                    "rust",
                    "1.0",
                    "/tmp",
                    "h",
                    vec![],
                    vec![],
                ))
            }
            fn backend_kind(&self) -> crate::source_docs::SourceBackendKind {
                crate::source_docs::SourceBackendKind::Static
            }
        }
        assert!(document_source(&req, &DummyRustProvider, &RustSourceRenderer).is_err());
    }
}
