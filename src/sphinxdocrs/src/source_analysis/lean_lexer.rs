//! Default-available Lean 4 lexical source analyzer backed by
//! `pygmentsrs::lexers::generated::lean4::Lean4Lexer`.
//!
//! Unlike [`super::lean::ArboriumLeanAnalyzer`] (which requires the optional
//! `lean-source-analysis` / `arborium-lean` feature), this analyzer relies only
//! on `pygmentsrs`'s generated Lean 4 state-machine lexer and is available in
//! default builds. It preserves the same syntax-only boundary: it never infers
//! elaboration, typechecking, or blueprint `leanok`/`uses` semantics.

use std::fs;
use std::path::{Path, PathBuf};

use pygmentsrs::lexer::Lexer;
use pygmentsrs::lexers::generated::lean4::Lean4Lexer;
use pygmentsrs::token::{
    COMMENT, COMMENT_MULTILINE, COMMENT_SINGLE, GENERIC_ERROR, KEYWORD_DECLARATION,
    KEYWORD_NAMESPACE, NAME, OPERATOR, STRING_DOC, STRING_SYMBOL, TokenType, WHITESPACE,
};

use super::{
    AnalysisDiagnostic, AnalysisError, AnalysisSnapshot, DeclarationKind, DiagnosticSeverity,
    SourceAnalysisRequest, SourceAnalyzer, SourceDeclaration, SourceLanguage, SourcePosition,
    SourceSpan, Visibility, collect_source_files, hash_bytes, normalize_text,
};

pub const BACKEND: &str = "pygments-lean4";
pub const BACKEND_VERSION: &str = "2.18";

pub(crate) fn lean_source_declarations(
    path: &Path,
    source: &str,
    include_private: bool,
) -> Vec<SourceDeclaration> {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    analyze_lean_tokens(path, &normalized, None, include_private).0
}

/// Lexical analyzer for Lean 4 source files backed by `pygmentsrs::Lean4Lexer`.
#[derive(Debug, Clone, Default)]
pub struct PygmentsLeanAnalyzer;

impl SourceAnalyzer for PygmentsLeanAnalyzer {
    fn analyze(&self, request: &SourceAnalysisRequest) -> Result<AnalysisSnapshot, AnalysisError> {
        let files = lean_source_files(request)?;
        if files.is_empty() {
            return Err(AnalysisError::BackendUnavailable {
                backend: BACKEND.to_string(),
                message: format!(
                    "no .lean source files found under {}",
                    request.source_root.display()
                ),
            });
        }

        let mut declarations = Vec::new();
        let mut diagnostics = Vec::new();
        let mut hash_input = Vec::new();
        for path in files {
            let bytes = fs::read(&path).map_err(|error| AnalysisError::Io {
                path: path.display().to_string(),
                message: error.to_string(),
            })?;
            hash_input.extend_from_slice(&bytes);
            let source = String::from_utf8_lossy(&bytes)
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            let file_module = module_name(&request.source_root, &path);
            let (mut decls, mut diags) =
                analyze_lean_tokens(&path, &source, file_module.as_deref(), request.include_private);
            declarations.append(&mut decls);
            diagnostics.append(&mut diags);
        }

        let mut snapshot = AnalysisSnapshot::new(
            SourceLanguage::Lean,
            BACKEND,
            BACKEND_VERSION,
            &request.source_root,
            hash_bytes(&hash_input),
            declarations,
            diagnostics,
        );
        snapshot.set_request_identity(request);
        Ok(snapshot)
    }

    fn cache_identity(&self, request: &SourceAnalysisRequest) -> String {
        format!(
            "lean-lexer-v1:{BACKEND_VERSION}:{}:toolchain={}",
            request.cache_identity(),
            super::lean_workspace_config_hash(&request.source_root)
        )
    }
}

fn lean_source_files(request: &SourceAnalysisRequest) -> Result<Vec<PathBuf>, AnalysisError> {
    let mut files = if !request.selected.is_empty() {
        request.selected.clone()
    } else if request.source_root.is_file() {
        vec![request.source_root.clone()]
    } else {
        let mut files = Vec::new();
        collect_source_files(
            &request.source_root,
            &request.source_root,
            "lean",
            &mut files,
        )
        .map_err(|error| AnalysisError::Io {
            path: request.source_root.display().to_string(),
            message: error.to_string(),
        })?;
        files
    };
    files.retain(|path| path.extension().is_some_and(|ext| ext == "lean"));
    files.sort();
    files.dedup();
    Ok(files)
}

fn module_name(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let mut parts = relative
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .map(str::to_string)
        .collect::<Vec<_>>();
    let last = parts.last_mut()?;
    *last = last.strip_suffix(".lean").unwrap_or(last).to_string();
    Some(parts.join("."))
}

#[derive(Debug, Clone)]
struct SpanToken {
    kind: TokenType,
    text: String,
    start_byte: usize,
    end_byte: usize,
    start_line: usize,
    start_col: usize,
}

#[derive(Debug, Clone)]
struct ScopeEntry {
    name: Option<String>,
    /// Name to match on `end <Name>`, even when `name` is omitted from the
    /// qualified prefix (e.g. `namespace Demo` inside `Demo.lean`).
    end_label: Option<String>,
}

fn tokenize_with_spans(source: &str) -> Vec<SpanToken> {
    let raw = Lean4Lexer.get_tokens(source);
    let mut tokens = Vec::with_capacity(raw.len());
    let mut byte = 0usize;
    let mut line = 1usize;
    let mut col = 0usize;
    for (kind, text) in raw {
        let start_byte = byte;
        let start_line = line;
        let start_col = col;
        for ch in text.chars() {
            if ch == '\n' {
                line += 1;
                col = 0;
            } else {
                col += ch.len_utf8();
            }
        }
        byte += text.len();
        tokens.push(SpanToken {
            kind,
            text,
            start_byte,
            end_byte: byte,
            start_line,
            start_col,
        });
    }
    tokens
}

fn analyze_lean_tokens(
    path: &Path,
    source: &str,
    file_module: Option<&str>,
    include_private: bool,
) -> (Vec<SourceDeclaration>, Vec<AnalysisDiagnostic>) {
    let tokens = tokenize_with_spans(source);
    let mut declarations = Vec::new();
    let mut diagnostics = Vec::new();

    let mut scopes: Vec<ScopeEntry> = Vec::new();
    let min_scope_depth = usize::from(file_module.is_some());
    if let Some(module) = file_module {
        scopes.push(ScopeEntry {
            name: Some(module.to_string()),
            end_label: None,
        });
    }

    let mut pending_doc = String::new();
    let mut pending_attrs: Vec<String> = Vec::new();
    let mut is_private = false;

    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.kind == WHITESPACE
            || tok.kind == COMMENT
            || tok.kind == COMMENT_MULTILINE
            || tok.kind == COMMENT_SINGLE
        {
            i += 1;
            continue;
        }
        if tok.kind == STRING_DOC {
            let mut body = tok.text.clone();
            while i + 1 < tokens.len() && tokens[i + 1].kind == STRING_DOC {
                i += 1;
                body.push_str(&tokens[i].text);
            }
            pending_doc = clean_doc_comment(&body);
            i += 1;
            continue;
        }
        if tok.kind == KEYWORD_DECLARATION {
            let attr_start = tok.start_byte;
            let mut attr_end = tok.end_byte;
            while i + 1 < tokens.len() {
                i += 1;
                attr_end = tokens[i].end_byte;
                if tokens[i].kind == KEYWORD_DECLARATION {
                    break;
                }
            }
            pending_attrs.push(normalize_text(&source[attr_start..attr_end]));
            i += 1;
            continue;
        }
        if tok.kind == GENERIC_ERROR && matches!(tok.text.as_str(), "sorry" | "admit") {
            diagnostics.push(AnalysisDiagnostic {
                severity: DiagnosticSeverity::Info,
                backend: BACKEND.to_string(),
                message: format!("Lean source contains `{}` token", tok.text),
                source: Some(SourceSpan::new(
                    path,
                    SourcePosition {
                        byte: tok.start_byte,
                        line: tok.start_line,
                        column: tok.start_col,
                    },
                    Some(SourcePosition {
                        byte: tok.end_byte,
                        line: tok.start_line,
                        column: tok.start_col + tok.text.len(),
                    }),
                )),
                declaration: None,
            });
            i += 1;
            continue;
        }
        if tok.kind != KEYWORD_NAMESPACE {
            // Reset unconsumed trivia only if we hit a non-modifier top-level token.
            i += 1;
            continue;
        }

        let kw = tok.text.as_str();
        if matches!(
            kw,
            "private" | "protected" | "scoped" | "noncomputable" | "mutual"
        ) {
            if kw == "private" {
                is_private = true;
            }
            i += 1;
            continue;
        }

        if kw == "end" {
            let end_name = next_qualified_name_on_same_line(&tokens, i + 1);
            pop_scope(&mut scopes, end_name.as_deref(), min_scope_depth);
            pending_doc.clear();
            pending_attrs.clear();
            is_private = false;
            i += 1;
            continue;
        }

        if !is_declaration_keyword(kw) {
            pending_doc.clear();
            pending_attrs.clear();
            is_private = false;
            i += 1;
            continue;
        }

        let decl_start_byte = tok.start_byte;
        let decl_start_line = tok.start_line;
        let decl_start_col = tok.start_col;
        let kind = kind_for_keyword(kw);

        let name = if matches!(kw, "namespace" | "section") {
            next_qualified_name_on_same_line(&tokens, i + 1)
        } else {
            next_qualified_name(&tokens, i + 1)
        };

        if kw == "section" && name.is_none() {
            scopes.push(ScopeEntry {
                name: None,
                end_label: None,
            });
            pending_doc.clear();
            pending_attrs.clear();
            is_private = false;
            i += 1;
            continue;
        }

        let resolved_name = name.or_else(|| match kw {
            "example" => Some(format!("example_line_{decl_start_line}")),
            "macro" | "macro_rules" | "syntax" | "elab" | "instance" => {
                Some(format!("{kw}_line_{decl_start_line}"))
            }
            _ => None,
        });

        let Some(local_name) = resolved_name else {
            pending_doc.clear();
            pending_attrs.clear();
            is_private = false;
            i += 1;
            continue;
        };

        let scope_prefix = current_scope_prefix(&scopes);
        let at_file_root_only = scopes.len() == 1 && scopes[0].end_label.is_none();
        let (full_name, pushed_segment) = if kw == "namespace" {
            if let Some(prefix) = scope_prefix.as_deref() {
                if at_file_root_only
                    && (prefix == local_name
                        || prefix.rsplit('.').next() == Some(local_name.as_str()))
                {
                    (prefix.to_string(), None)
                } else if let Some(rest) = local_name.strip_prefix(&format!("{prefix}.")) {
                    (local_name.clone(), Some(rest.to_string()))
                } else {
                    (format!("{prefix}.{local_name}"), Some(local_name.clone()))
                }
            } else {
                (local_name.clone(), Some(local_name.clone()))
            }
        } else if local_name.contains('.') {
            (local_name.clone(), Some(local_name.clone()))
        } else if let Some(prefix) = scope_prefix.as_deref() {
            (format!("{prefix}.{local_name}"), Some(local_name.clone()))
        } else {
            (local_name.clone(), Some(local_name.clone()))
        };

        let hidden = is_private || local_name.starts_with('_');
        let line_end_byte = source[decl_start_byte..]
            .find('\n')
            .map_or(source.len(), |rel| decl_start_byte + rel);
        let header_sig = normalize_text(source.get(decl_start_byte..line_end_byte).unwrap_or(""));
        let doc = pending_doc.clone();

        if include_private || !hidden {
            let mut decl = SourceDeclaration::new(
                SourceLanguage::Lean,
                BACKEND,
                &full_name,
                ".",
                kind,
                Some(header_sig.clone()),
                Some(header_sig),
                doc,
                if hidden {
                    Visibility::Private
                } else {
                    Visibility::Public
                },
                SourceSpan::new(
                    path,
                    SourcePosition {
                        byte: decl_start_byte,
                        line: decl_start_line,
                        column: decl_start_col,
                    },
                    Some(SourcePosition {
                        byte: line_end_byte,
                        line: decl_start_line,
                        column: decl_start_col + (line_end_byte.saturating_sub(decl_start_byte)),
                    }),
                ),
            );
            if !pending_attrs.is_empty() {
                decl.attributes
                    .insert("attributes".to_string(), pending_attrs.join("\n"));
            }
            declarations.push(decl);
        }

        if kw == "namespace" || kw == "section" {
            scopes.push(ScopeEntry {
                name: pushed_segment,
                end_label: Some(local_name),
            });
        }

        pending_doc.clear();
        pending_attrs.clear();
        is_private = false;
        i += 1;
    }

    (declarations, diagnostics)
}

fn is_declaration_keyword(kw: &str) -> bool {
    matches!(
        kw,
        "abbrev"
            | "attribute"
            | "axiom"
            | "class"
            | "def"
            | "elab"
            | "example"
            | "inductive"
            | "instance"
            | "lemma"
            | "macro"
            | "macro_rules"
            | "namespace"
            | "notation"
            | "opaque"
            | "section"
            | "structure"
            | "syntax"
            | "theorem"
    )
}

fn kind_for_keyword(kw: &str) -> DeclarationKind {
    match kw {
        "abbrev" => DeclarationKind::Abbrev,
        "attribute" => DeclarationKind::Attribute,
        "axiom" => DeclarationKind::Axiom,
        "class" => DeclarationKind::Class,
        "def" => DeclarationKind::Definition,
        "elab" => DeclarationKind::Tactic,
        "example" => DeclarationKind::Example,
        "inductive" => DeclarationKind::Inductive,
        "instance" => DeclarationKind::Instance,
        "lemma" => DeclarationKind::Lemma,
        "macro" | "macro_rules" => DeclarationKind::Macro,
        "namespace" | "section" => DeclarationKind::Namespace,
        "notation" => DeclarationKind::Notation,
        "opaque" => DeclarationKind::Opaque,
        "structure" => DeclarationKind::Structure,
        "syntax" => DeclarationKind::Syntax,
        "theorem" => DeclarationKind::Theorem,
        other => DeclarationKind::Other(other.to_string()),
    }
}

fn next_qualified_name_on_same_line(tokens: &[SpanToken], mut idx: usize) -> Option<String> {
    let mut parts = Vec::new();
    while idx < tokens.len() {
        let tok = &tokens[idx];
        if tok.kind == WHITESPACE {
            if tok.text.contains('\n') {
                break;
            }
            if !parts.is_empty() {
                break;
            }
            idx += 1;
            continue;
        }
        if tok.kind == NAME || tok.kind == STRING_SYMBOL {
            parts.push(tok.text.trim_matches('`').to_string());
            idx += 1;
            continue;
        }
        if tok.text == "." && !parts.is_empty() {
            idx += 1;
            continue;
        }
        break;
    }
    (!parts.is_empty()).then(|| parts.join("."))
}

fn next_qualified_name(tokens: &[SpanToken], mut idx: usize) -> Option<String> {
    let mut parts = Vec::new();
    while idx < tokens.len() {
        let tok = &tokens[idx];
        if tok.kind == WHITESPACE
            || tok.kind == COMMENT
            || tok.kind == COMMENT_MULTILINE
            || tok.kind == COMMENT_SINGLE
        {
            if !parts.is_empty() {
                break;
            }
            idx += 1;
            continue;
        }
        if tok.kind == OPERATOR && matches!(tok.text.as_str(), ":" | "(" | "{" | "[" | "," | ":=") {
            break;
        }
        if tok.kind == NAME || tok.kind == STRING_SYMBOL {
            parts.push(tok.text.trim_matches('`').to_string());
            idx += 1;
            continue;
        }
        if tok.text == "." && !parts.is_empty() {
            idx += 1;
            continue;
        }
        break;
    }
    (!parts.is_empty()).then(|| parts.join("."))
}

fn current_scope_prefix(scopes: &[ScopeEntry]) -> Option<String> {
    let parts = scopes
        .iter()
        .filter_map(|scope| scope.name.as_deref())
        .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| parts.join("."))
}

fn pop_scope(scopes: &mut Vec<ScopeEntry>, target: Option<&str>, min_depth: usize) {
    if let Some(target) = target
        && let Some(pos) = scopes.iter().rposition(|scope| {
            scope.end_label.as_deref() == Some(target) || scope.name.as_deref() == Some(target)
        })
        && pos >= min_depth
    {
        scopes.truncate(pos);
        return;
    }
    if scopes.len() > min_depth {
        scopes.pop();
    }
}

fn clean_doc_comment(raw: &str) -> String {
    let stripped = raw
        .trim()
        .strip_prefix("/--")
        .unwrap_or(raw)
        .strip_suffix("-/")
        .unwrap_or(raw);
    let trimmed = stripped.trim_matches(|c| c == '\n' || c == '\r');
    let lines = trimmed.lines().collect::<Vec<_>>();
    let min_indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let dedented = lines
        .into_iter()
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else {
                line.get(min_indent..).unwrap_or(line).trim_end().to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    normalize_text(&dedented)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_analysis::normalize_path;
    use std::collections::BTreeSet;
    use tempfile::tempdir;

    #[test]
    fn pygments_lean4_analyzer_extracts_declarations_docs_attrs_and_sorry_hints() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("Demo.lean");
        fs::write(
            &file,
            r#"namespace Demo

/--
  Multi-line docstring for theorem.
-/
@[simp]
@[blueprint (title := "Main [0, 1)")]
theorem main_thm : True := by sorry

/-- Line doc -/
private lemma hidden_lemma : True := trivial

section
def in_anon_section : Nat := 1
end

syntax "my_stx" : term
macro "my_mac" : term => `(1)
elab "my_elab" : term => do pure (Lean.mkNatLit 0)
attribute [simp] in_anon_section

end Demo
"#,
        )
        .unwrap();

        let request = SourceAnalysisRequest::new(dir.path());
        let snapshot = PygmentsLeanAnalyzer.analyze(&request).unwrap();
        assert_eq!(snapshot.source_root, normalize_path(dir.path()));
        let names = snapshot
            .declarations
            .iter()
            .map(|decl| decl.qualified_name.as_str())
            .collect::<BTreeSet<_>>();
        assert!(names.contains("Demo.main_thm"));
        assert!(names.contains("Demo.in_anon_section"));
        assert!(!names.contains("Demo.hidden_lemma"));
        assert!(
            snapshot
                .declarations
                .iter()
                .any(|decl| decl.kind == DeclarationKind::Macro)
        );
        let thm = snapshot
            .declarations
            .iter()
            .find(|decl| decl.qualified_name == "Demo.main_thm")
            .unwrap();
        assert_eq!(thm.documentation, "Multi-line docstring for theorem.");
        let attrs = thm.attributes.get("attributes").unwrap();
        assert!(attrs.contains("@[simp]"));
        assert!(attrs.contains("Main [0, 1)"));
        assert!(
            snapshot
                .diagnostics
                .iter()
                .any(|d| d.message.contains("sorry"))
        );

        let mut priv_req = request.clone();
        priv_req.include_private = true;
        let priv_snap = PygmentsLeanAnalyzer.analyze(&priv_req).unwrap();
        let lem = priv_snap
            .declarations
            .iter()
            .find(|decl| decl.qualified_name == "Demo.hidden_lemma")
            .unwrap();
        assert_eq!(lem.kind, DeclarationKind::Lemma);
        assert_eq!(lem.visibility, Visibility::Private);
        assert_eq!(lem.documentation, "Line doc");
    }

    #[test]
    fn pygments_lean4_analyzer_matches_h14_fixture_core_declarations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/lean");
        let request = SourceAnalysisRequest::new(&root);
        let snapshot = crate::source_analysis::provider_contract::assert_provider_contract(
            &PygmentsLeanAnalyzer,
            &request,
        );
        let names = snapshot
            .declarations
            .iter()
            .map(|decl| decl.qualified_name.as_str())
            .collect::<BTreeSet<_>>();
        for expected in [
            "Demo",
            "Demo.Arithmetic",
            "Demo.Arithmetic.add",
            "Demo.Arithmetic.add_zero",
            "Demo.Arithmetic.add_comm",
            "Demo.Arithmetic.Color",
            "Demo.Arithmetic.Point",
            "Demo.Arithmetic.SemigroupLike",
            "Demo.Arithmetic.Count",
            "Demo.Arithmetic.admitted",
            "Demo.Arithmetic.hiddenProof",
            "Malformed.Broken",
            "Malformed.Broken.incomplete",
            "Malformed.Broken.StillVisible",
        ] {
            assert!(
                names.contains(expected),
                "missing {expected} in {names:?}"
            );
        }
        assert!(PygmentsLeanAnalyzer.cache_identity(&request).starts_with("lean-lexer-v1:"));
    }

    #[test]
    fn pygments_lean4_analyzer_excludes_dot_lake_and_handles_missing_files() {
        let dir = tempdir().unwrap();
        let empty = PygmentsLeanAnalyzer.analyze(&SourceAnalysisRequest::new(dir.path()));
        assert!(matches!(empty, Err(AnalysisError::BackendUnavailable { .. })));

        fs::create_dir_all(dir.path().join(".lake/pkg")).unwrap();
        fs::write(dir.path().join(".lake/pkg/Hidden.lean"), "def nope := 1\n").unwrap();
        fs::write(dir.path().join("lakefile.lean"), "package demo\n").unwrap();
        fs::write(
            dir.path().join("Sub.lean"),
            "namespace Sub.Inner\naxiom ax : Prop\nend Sub.Inner\ndef top_after := 1\n",
        )
        .unwrap();
        let snapshot = PygmentsLeanAnalyzer
            .analyze(&SourceAnalysisRequest::new(dir.path()))
            .unwrap();
        let names = snapshot
            .declarations
            .iter()
            .map(|decl| decl.qualified_name.as_str())
            .collect::<BTreeSet<_>>();
        assert!(names.contains("Sub.Inner.ax"));
        assert!(names.contains("Sub.top_after"));
        assert!(!names.iter().any(|n| n.contains("nope")));

        // Nested attribute blocks, blank-line-separated comments, and multi-line docstrings.
        let single_file = dir.path().join("Edge.lean");
        fs::write(
            &single_file,
            "/-- Multi-line doc\n\n  Indented line -/\nnamespace Edge\nsection NamedSec\n@[simp [foo]]\ndef fn1 := 1\nend\nend Edge\n",
        )
        .unwrap();
        let single_snap = PygmentsLeanAnalyzer
            .analyze(&SourceAnalysisRequest::new(&single_file))
            .unwrap();
        assert!(single_snap.declarations.iter().any(|d| d.qualified_name == "Edge.NamedSec.fn1"));
        assert_eq!(
            kind_for_keyword("other_kw"),
            DeclarationKind::Other("other_kw".into())
        );

        // Additional branches: non-declaration keywords clearing pending docs,
        // `end` without target, `macro` unnamed, `abbrev`/`class`/`inductive`/`structure`/`notation`/`opaque`.
        let all_kw = dir.path().join("AllKw.lean");
        fs::write(
            &all_kw,
            "/-- ignored doc -/\nopen Nat\n-- normal comment\n/-- valid doc -/\nnamespace Outer\nsection Inner\nend\nabbrev A := Nat\nend Outer\n",
        )
        .unwrap();
        let snap_all = PygmentsLeanAnalyzer
            .analyze(&SourceAnalysisRequest::new(&all_kw))
            .unwrap();
        assert!(snap_all.declarations.iter().any(|d| d.qualified_name == "Outer.A"));
        assert_eq!(kind_for_keyword("attribute"), DeclarationKind::Attribute);
        assert_eq!(kind_for_keyword("syntax"), DeclarationKind::Syntax);
        assert_eq!(kind_for_keyword("elab"), DeclarationKind::Tactic);

        // Additional branch coverage for PygmentsLeanAnalyzer:
        // - selected non-existent file (IO error)
        // - `///` doc comments (both kept and cleared by blank lines)
        // - `/- block comment -/`, `protected`, `noncomputable`
        // - `namespace Sub` re-opening current segment, `namespace Outer.Inner` stripping prefix,
        //   and `namespace Sibling` nested under prefix
        // - nameless `example`, `instance`, `macro`, `syntax`, `elab`, `section` newline, `def` with
        //   quoted name / inline comment / operator break / EOF
        let missing = dir.path().join("Missing.lean");
        let mut missing_req = SourceAnalysisRequest::new(dir.path());
        missing_req.selected = vec![missing, dir.path().join("ignore.txt")];
        assert!(matches!(
            PygmentsLeanAnalyzer.analyze(&missing_req),
            Err(AnalysisError::Io { .. })
        ));

        let extra = dir.path().join("ExtraBranches.lean");
        fs::write(
            &extra,
            concat!(
                "/- regular block comment -/\n",
                "-- regular line comment\n",
                "/-- -/\n",
                "/-- kept doc -/\n",
                "protected noncomputable def `quoted_fn` /- comment -/ : Nat := 1\n",
                "namespace Extra -- trailing comment\n",
                "namespace Extra.Deep\n",
                "namespace Sibling\n",
                "def inside : Nat := 2\n",
                "def Dotted.Name : Nat := 3\n",
                "end Sibling\n",
                "end Deep\n",
                "end Extra\n",
                "end MissingScope\n",
                "end\n",
                "namespace .\n",
                "section\n",
                "example : True := trivial\n",
                "instance : Inhabited Nat := ⟨0⟩\n",
                "macro \"m_unnamed\" : term => `(1)\n",
                "syntax \"s_unnamed\" : term\n",
                "elab \"e_unnamed\" : term => do pure (Lean.mkNatLit 0)\n",
                "def (x : Nat) := x\n",
                "def .dotStart := 1\n",
                "def /- c -/ comment_before_name -- c2\n",
                "  : Nat := 4\n",
                "def spaced_name extra := 5\n",
                "namespace NsA NsB\n",
                "namespace NsC +\n",
                "end\n",
                "@[unterminated_attr\n",
                "/--",
            ),
        )
        .unwrap();
        let extra_snap = PygmentsLeanAnalyzer
            .analyze(&SourceAnalysisRequest::new(&extra))
            .unwrap();
        let extra_names = extra_snap
            .declarations
            .iter()
            .map(|d| d.qualified_name.as_str())
            .collect::<BTreeSet<_>>();
        assert!(extra_names.contains("quoted_fn"));
        assert!(extra_names.contains("Dotted.Name"));
        assert!(extra_names.contains("comment_before_name"));
        assert!(extra_names.contains("Extra.Deep.Sibling.inside"));

        // `namespace Sub` inside `Dir/Sub.lean` re-opens the file module without duplicating `.Sub`,
        // `end Dir.SubMod` cannot pop the root module scope, and `namespace` at EOF is ignored.
        let sub_dir = dir.path().join("Dir");
        fs::create_dir_all(&sub_dir).unwrap();
        let sub_file = sub_dir.join("SubMod.lean");
        fs::write(
            &sub_file,
            "namespace SubMod\ndef insideMod := 1\nend Dir.SubMod\nend SubMod\nnamespace",
        )
        .unwrap();
        let mut dir_req = SourceAnalysisRequest::new(dir.path());
        dir_req.selected = vec![sub_file];
        let dir_snap = PygmentsLeanAnalyzer.analyze(&dir_req).unwrap();
        assert!(
            dir_snap
                .declarations
                .iter()
                .any(|d| d.qualified_name == "Dir.SubMod.insideMod")
        );
        assert_eq!(clean_doc_comment("plain doc"), "plain doc");
        assert!(
            extra_snap
                .declarations
                .iter()
                .any(|d| d.qualified_name == "quoted_fn" && d.documentation == "kept doc")
        );
        assert!(
            extra_snap
                .declarations
                .iter()
                .any(|d| d.qualified_name.starts_with("example_line_"))
        );
        assert!(
            extra_snap
                .declarations
                .iter()
                .any(|d| d.qualified_name.starts_with("instance_line_"))
        );
    }
}
