//! Syntax-highlight a `code`/`code-block`/`sourcecode` body into the
//! list of `(class, text)` token spans the parser hands to
//! `Block::LiteralBlock`.
//!
//! Strategy (Path A+native hybrid from `docs/handoff/pygments.md`):
//!
//! 1. If `pygmentsrs` has a Rust lexer registered for `lang`, lex
//!    natively (no GIL hop).
//! 2. Otherwise, fall back to `docutils.utils.code_analyzer.Lexer`
//!    via PyO3 — preserves byte-parity for every language docutils
//!    itself can handle.
//! 3. On any failure (no language, `lang == "text"`, pygments
//!    missing, unknown language with `with_pygments=False`), return
//!    `None` so the parser emits the flat `<literal_block>` shape.
//!
//! Token-class normalization uses Pygments' `STANDARD_TYPES` short names
//! (so `Token.Name.Variable` becomes `nv`), matching the classes emitted by
//! the HTML formatter and the bundled Pygments CSS.
//!
//! The very last token value has a single trailing `\n` stripped
//! (pygments appends one; upstream's `merge()` strips it).
//! Adjacent same-type tokens are merged. Both behaviors are inherited
//! when we lex through `code_analyzer`; the native path applies them
//! here.

use pyo3::prelude::*;
use pyo3::types::PyList;

/// A normalized `(class, value)` pair.
/// `class = None` means emit as bare text inside the `<literal_block>`
/// (Token / Token.Text / unstyled — no `<inline>` wrapper).
pub type Span = (Option<String>, String);

/// Try to tokenize `code` as `lang`. Returns `None` when:
/// - `lang` is empty or `"text"` (caller emits flat text);
/// - both pygmentsrs and the Python bridge are unavailable;
/// - the language is not recognized by either backend.
pub fn tokenize(lang: &str, code: &str) -> Option<Vec<Span>> {
    let lang = normalize_language(lang, code);
    if lang.is_empty() || lang == "text" || lang == "none" {
        return None;
    }
    #[cfg(feature = "syntax-highlighting")]
    if let Some(spans) = tokenize_native(&lang, code) {
        return Some(spans);
    }
    tokenize_bridge(&lang, code)
}

fn normalize_language(lang: &str, code: &str) -> String {
    let lang = lang.trim().to_ascii_lowercase();
    match lang.as_str() {
        "py" | "py3" | "python3" | "default" => {
            if code.starts_with(">>>") {
                "pycon".into()
            } else {
                "python".into()
            }
        }
        "pycon3" => "pycon".into(),
        _ => lang,
    }
}

#[cfg(feature = "syntax-highlighting")]
fn tokenize_native(lang: &str, code: &str) -> Option<Vec<Span>> {
    // `Backend::Auto` already does pygmentsrs-native-first then upstream
    // `pygments.lex(...)` via PyO3; the secondary `tokenize_bridge`
    // below is kept as a last-resort path to `docutils.utils.code_analyzer`
    // (which respects user-disabled syntax highlighting).
    let raw = pygmentsrs::lex_with_backend(lang, code, pygmentsrs::Backend::Auto)?;
    Some(normalize_long(raw))
}

fn tokenize_bridge(lang: &str, code: &str) -> Option<Vec<Span>> {
    Python::try_attach(|py| -> Option<Vec<Span>> {
        let analyzer = py.import("docutils.utils.code_analyzer").ok()?;
        let with_pygments: bool = analyzer
            .getattr("with_pygments")
            .ok()?
            .extract()
            .unwrap_or(false);
        if !with_pygments {
            return None;
        }
        if lang == "guess" {
            let lexers = py.import("pygments.lexers").ok()?;
            let lexer = lexers.getattr("guess_lexer").ok()?.call1((code,)).ok()?;
            let pygments = py.import("pygments").ok()?;
            let stream = pygments.getattr("lex").ok()?.call1((code, lexer)).ok()?;
            let mut raw = Vec::new();
            for item in stream.try_iter().ok()? {
                let item = item.ok()?;
                let tuple = item.cast::<pyo3::types::PyTuple>().ok()?;
                let token = tuple.get_item(0).ok()?.repr().ok()?.extract().ok()?;
                let value = tuple.get_item(1).ok()?.extract().ok()?;
                raw.push((token, value));
            }
            return Some(normalize_long(raw));
        }
        let lexer_cls = analyzer.getattr("Lexer").ok()?;
        let lexer = lexer_cls.call1((code, lang, "long")).ok()?;
        let iter = lexer.try_iter().ok()?;
        let mut out: Vec<Span> = Vec::new();
        for item in iter {
            let item = item.ok()?;
            let tuple = item.cast::<pyo3::types::PyTuple>().ok()?;
            let classes_obj = tuple.get_item(0).ok()?;
            let value: String = tuple.get_item(1).ok()?.extract().ok()?;
            let classes_list: Vec<String> = classes_obj
                .cast::<PyList>()
                .ok()?
                .extract()
                .unwrap_or_default();
            let class = if classes_list.is_empty() {
                None
            } else {
                Some(classes_list.join(" "))
            };
            out.push((class, value));
        }
        Some(merge_adjacent(out))
    })?
}

/// Normalize pygmentsrs' `(token_repr, value)` stream into Pygments CSS
/// classes, leave line breaks outside token spans, merge adjacent spans,
/// and strip a final `\n`.
fn normalize_long(raw: Vec<(String, String)>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(raw.len());
    for (ttype, value) in raw {
        let class = long_classes(&ttype);
        let mut remaining = value.as_str();
        while let Some(newline) = remaining.find('\n') {
            let (before, after) = remaining.split_at(newline);
            if !before.is_empty() {
                out.push((class.clone(), before.to_string()));
            }
            out.push((None, "\n".to_string()));
            remaining = &after[1..];
        }
        if !remaining.is_empty() {
            out.push((class, remaining.to_string()));
        }
    }
    let merged = merge_adjacent(out);
    strip_trailing_newline(merged)
}

fn long_classes(ttype: &str) -> Option<String> {
    #[cfg(feature = "syntax-highlighting")]
    let short = pygmentsrs::token::short_name_for_dotted(ttype);

    #[cfg(not(feature = "syntax-highlighting"))]
    let short = {
        let parts: Vec<String> = ttype
            .to_ascii_lowercase()
            .split('.')
            .filter(|p| !matches!(*p, "token" | "text" | ""))
            .map(|p| p.to_string())
            .collect();
        parts.join(" ")
    };

    if short.is_empty() { None } else { Some(short) }
}

fn merge_adjacent(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for (class, value) in spans {
        if let Some(last) = out.last_mut()
            && last.0 == class
        {
            last.1.push_str(&value);
            continue;
        }
        out.push((class, value));
    }
    out
}

fn strip_trailing_newline(mut spans: Vec<Span>) -> Vec<Span> {
    if let Some(last) = spans.last_mut() {
        if let Some(stripped) = last.1.strip_suffix('\n') {
            last.1 = stripped.to_string();
        }
        if last.1.is_empty() {
            spans.pop();
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_use_pygments_short_names() {
        assert_eq!(long_classes("Token"), None);
        assert_eq!(long_classes("Token.Text"), None);
        assert_eq!(long_classes("Token.Text.Whitespace"), Some("w".into()));
        assert_eq!(long_classes("Token.Name.Function"), Some("nf".into()));
        assert_eq!(
            long_classes("Token.Literal.Number.Integer"),
            Some("mi".into())
        );
        assert_eq!(long_classes("Token.Name.Variable"), Some("nv".into()));
    }

    #[test]
    fn merge_collapses_adjacent_same_class() {
        let s = vec![
            (Some("a".into()), "x".into()),
            (Some("a".into()), "y".into()),
            (Some("b".into()), "z".into()),
            (None, "1".into()),
            (None, "2".into()),
        ];
        let m = merge_adjacent(s);
        assert_eq!(
            m,
            vec![
                (Some("a".into()), "xy".into()),
                (Some("b".into()), "z".into()),
                (None, "12".into()),
            ]
        );
    }

    #[test]
    fn trailing_newline_stripped_from_last_span() {
        let s = vec![
            (Some("a".into()), "x".into()),
            (Some("b".into()), "y\n".into()),
        ];
        let s = strip_trailing_newline(s);
        assert_eq!(
            s,
            vec![
                (Some("a".into()), "x".into()),
                (Some("b".into()), "y".into()),
            ]
        );
    }

    #[test]
    fn line_breaks_are_not_wrapped_in_token_spans() {
        let spans = normalize_long(vec![
            ("Token.Generic.Output".into(), "output\nnext".into()),
            ("Token.Text.Whitespace".into(), "\n".into()),
            ("Token.Name".into(), "end".into()),
        ]);
        assert_eq!(
            spans,
            vec![
                (Some("go".into()), "output".into()),
                (None, "\n".into()),
                (Some("go".into()), "next".into()),
                (None, "\n".into()),
                (Some("n".into()), "end".into()),
            ]
        );
    }

    #[test]
    fn text_language_passes_through() {
        assert!(tokenize("text", "x = 1").is_none());
        assert!(tokenize("none", "x = 1").is_none());
        assert!(tokenize("", "x = 1").is_none());
        assert!(tokenize("  TEXT  ", "x = 1").is_none());
    }

    #[test]
    fn sphinx_aliases_normalize_before_dispatch() {
        assert_eq!(
            normalize_language("py", "def answer():\n    return 1"),
            "python"
        );
        assert_eq!(
            normalize_language("py3", "def answer():\n    return 1"),
            "python"
        );
        assert_eq!(
            normalize_language("python3", "def answer():\n    return 1"),
            "python"
        );
        assert_eq!(
            normalize_language("default", "def answer():\n    return 1"),
            "python"
        );
        assert_eq!(normalize_language("default", ">>> answer()"), "pycon");
        assert_eq!(normalize_language("pycon3", ">>> answer()"), "pycon");
    }

    #[test]
    fn guess_language_uses_python_lexer_without_losing_source_text() {
        let code = "def answer():\n    return 42";
        let reconstruct = |spans: Vec<Span>| {
            spans
                .iter()
                .map(|(_, value)| value.as_str())
                .collect::<String>()
        };
        let python = Python::attach(|_| tokenize("python", code))
            .expect("Python lexer should tokenize source");
        assert_eq!(reconstruct(python), code);

        let guessed = Python::attach(|_| tokenize("guess", code))
            .expect("Pygments should guess Python source");
        assert_eq!(reconstruct(guessed), code);
    }

    #[test]
    fn bridge_preserves_unstyled_python_whitespace() {
        let spans = Python::attach(|_| tokenize_bridge("python", " # comment\n"))
            .expect("Python bridge should tokenize source");
        assert_eq!(
            spans,
            vec![
                (None, " ".to_string()),
                (Some("comment single".to_string()), "# comment".to_string())
            ]
        );
    }

    #[test]
    fn bridge_respects_disabled_pygments() {
        let spans = Python::attach(|py| {
            let analyzer = py.import("docutils.utils.code_analyzer").unwrap();
            let original = analyzer
                .getattr("with_pygments")
                .unwrap()
                .extract::<bool>()
                .unwrap();
            analyzer.setattr("with_pygments", false).unwrap();
            let spans = tokenize_bridge("python", "print(42)");
            analyzer.setattr("with_pygments", original).unwrap();
            spans
        });
        assert_eq!(spans, None);
    }

    #[test]
    fn trailing_newline_cleanup_handles_empty_spans() {
        let empty: Vec<Span> = std::hint::black_box(Vec::new());
        assert_eq!(strip_trailing_newline(empty), Vec::new());
        assert_eq!(
            strip_trailing_newline(vec![(None, "\n".into())]),
            Vec::new()
        );
    }
}
