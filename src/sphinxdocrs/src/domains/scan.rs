//! `sphinxdocrs::domains::scan` — text-level RST scanners feeding the
//! **H3a**/**H3c**/**H5b** domain data and xref recovery.
//!
//! See the accepted-deviation note on `domains` (the module doc comment)
//! for why these operate on raw source text rather than a structural
//! doctree: `docutilsrs`'s parser doesn't yet model Sphinx-specific
//! directives (`glossary`, `rst:directive`, ...) or emit a `pending_xref`
//! node for cross-reference roles. These scanners follow the same
//! indentation-based heuristics as `environment::scan_toctree_entries`.

use super::{IndexEntry, IndexEntryKind, PendingXref};

/// Scan for `.. _label:` explicit hyperlink targets, pairing each with
/// the section title (or definition-list/field-list term) immediately
/// following it, if any.
///
/// Returns `(label_name, Some(sectionname))` when the target sits
/// directly above a section title or a definition/field-list term, else
/// `(label_name, None)`.
///
/// Mirrors the subset of `docutils.transforms.references.PropagateTargets`
/// and `StandardDomain.process_doc` relevant to plain `:ref:` resolution:
/// upstream's fallback chain (section title -> rubric -> enumerable
/// caption -> definition-list/field-list's first term) is followed here
/// for the definition-list-term case specifically, since that's the
/// common non-section-title pattern in this corpus (an explicit target
/// directly above a term like ``` ``'fontpkg'`` ``` introducing its
/// definition). Rubrics, enumerable captions, and field-list terms are
/// accepted deviations, as are
/// multi-target chains such as `` .. _a:\n.. _b:\n\nTitle\n===== `` (only
/// the single target directly preceding a title/term is recognized).
pub fn scan_labels(source: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(".. _") else {
            continue;
        };
        let Some(name) = rest.strip_suffix(':') else {
            continue;
        };
        let name = name
            .strip_prefix('`')
            .and_then(|s| s.strip_suffix('`'))
            .unwrap_or(name);
        if name.is_empty() {
            continue;
        }

        let mut j = i + 1;
        while j < lines.len() && lines[j].trim().is_empty() {
            j += 1;
        }
        let sectionname = if j + 2 < lines.len()
            && let (Some(overline), title, underline) = (
                lines[j].trim().chars().next(),
                lines[j + 1].trim(),
                lines[j + 2].trim(),
            )
            && lines[j + 2].trim().chars().next() == Some(overline)
            && is_section_underline(lines[j].trim(), title)
            && is_section_underline(underline, title)
        {
            Some(lines[j + 1].trim().to_string())
        } else if j < lines.len() && j + 1 < lines.len() {
            let title_line = lines[j].trim();
            let under_line = lines[j + 1].trim();
            if !title_line.is_empty() && is_section_underline(under_line, title_line) {
                Some(title_line.to_string())
            } else {
                None
            }
        } else {
            None
        };
        let sectionname = sectionname.or_else(|| definition_list_term_at(&lines, j));
        out.push((name.to_string(), sectionname));
    }
    out
}

/// `true` if `lines[j]` looks like a definition-list (or field-list)
/// term introducing an indented body immediately below it — the
/// `` term\n   definition `` shape `StandardDomain.process_doc` falls
/// back to (via `definition_list`/`definition_list_item` ->
/// `term`/`field_name`) when a `.. _label:` target isn't attached to a
/// real section title. Returns the term's text with its (docutils
/// inline-markup) surrounding markers stripped, mirroring `clean_astext`
/// on the real `term`/`field_name` node.
fn definition_list_term_at(lines: &[&str], j: usize) -> Option<String> {
    let term_line = lines.get(j)?;
    let term_trimmed = term_line.trim();
    if term_trimmed.is_empty() || term_trimmed.starts_with("..") || term_trimmed.ends_with("::") {
        return None;
    }
    let term_indent = term_line.len() - term_line.trim_start().len();

    let body_line = lines.get(j + 1)?;
    if body_line.trim().is_empty() {
        return None;
    }
    let body_indent = body_line.len() - body_line.trim_start().len();
    if body_indent <= term_indent {
        return None;
    }

    Some(strip_inline_markup(term_trimmed))
}

/// Strips one layer of docutils inline-markup delimiters (`` `` `` / `**`
/// / `*` / `` ` ``, checked longest-first so `` ``x`` `` isn't
/// mis-stripped as `` `x` ``) from `s`, approximating `clean_astext` for
/// the single-inline-node case common in a definition-list term.
/// Multi-node/mixed-markup terms are an accepted deviation — returned
/// as-is.
fn strip_inline_markup(s: &str) -> String {
    for (open, close) in [("``", "``"), ("**", "**"), ("*", "*"), ("`", "`")] {
        if let Some(inner) = s.strip_prefix(open).and_then(|r| r.strip_suffix(close)) {
            if !inner.is_empty() {
                return inner.to_string();
            }
        }
    }
    s.to_string()
}

/// `true` if `under` is a valid docutils section-underline for `title`:
/// a single repeated punctuation character, at least as wide as the title.
fn is_section_underline(under: &str, title: &str) -> bool {
    const SECTION_CHARS: &str = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";
    let Some(c) = under.chars().next() else {
        return false;
    };
    if !SECTION_CHARS.contains(c) {
        return false;
    }
    under.chars().all(|ch| ch == c) && under.chars().count() >= title.chars().count()
}

/// Scan standard-domain configuration value signatures and their aliases.
pub fn scan_confval_names(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut names = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start();
        let Some(argument) = trimmed
            .strip_prefix(".. confval::")
            .or_else(|| strip_myst_directive(trimmed, "confval"))
        else {
            index += 1;
            continue;
        };
        let base_indent = line.len() - trimmed.len();
        let signature_indent = base_indent + ".. confval:: ".len();
        let primary = argument.trim();
        let mut aliases = Vec::new();
        let mut no_index = false;
        index += 1;
        while index < lines.len() {
            let alias_line = lines[index];
            if alias_line.trim().is_empty() {
                break;
            }
            let indent = alias_line.len() - alias_line.trim_start().len();
            if indent < signature_indent {
                let option = alias_line.trim();
                if indent > base_indent && option.starts_with(':') {
                    if matches!(option, ":no-index:" | ":noindex:") {
                        no_index = true;
                    }
                    index += 1;
                    continue;
                }
                break;
            }
            let alias = alias_line.trim();
            if alias.starts_with(':') {
                if matches!(alias, ":no-index:" | ":noindex:") {
                    no_index = true;
                }
                index += 1;
                continue;
            }
            if alias.starts_with("..") {
                break;
            }
            aliases.push(alias.to_string());
            index += 1;
        }
        if !no_index {
            if !primary.is_empty() {
                names.push(primary.to_string());
            }
            names.extend(aliases);
        }
    }
    names
}

/// Scan `.. glossary::` directive bodies, extracting each term line at
/// the block's content-indentation level. Multiple consecutive term
/// lines that share one definition (a comma-free multi-term entry) are
/// each returned individually, matching upstream (every term gets its
/// own `objects`/`terms` entry).
pub fn scan_glossary_terms(source: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        let Some(rest) = trimmed.strip_prefix("..") else {
            i += 1;
            continue;
        };
        let rest = rest.trim_start();
        if !rest.starts_with("glossary::") {
            i += 1;
            continue;
        }
        let base_indent = lines[i].len() - trimmed.len();
        i += 1;
        while i < lines.len() && lines[i].trim().is_empty() {
            i += 1;
        }
        if i >= lines.len() {
            continue;
        }
        let content_indent = lines[i].len() - lines[i].trim_start().len();
        if content_indent <= base_indent {
            continue;
        }
        while i < lines.len() {
            let line = lines[i];
            if line.trim().is_empty() {
                i += 1;
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            if indent < content_indent {
                break;
            }
            if indent == content_indent {
                let body = line.trim();
                if !body.starts_with(':') {
                    terms.push(body.to_string());
                }
            }
            i += 1;
        }
    }
    terms
}

/// Scan reStructuredText directive, directive-option, and role object
/// descriptions, returning `(objtype, name)` pairs.
///
/// A directive's `name` may be given either bare (`toctree`) or in full
/// `.. name::` syntax (`.. attention::`, used for admonition-style
/// directives in `doc/usage/restructuredtext/directives.rst`); both forms
/// register under the bare name, mirroring
/// `sphinx.domains.rst.parse_directive` and
/// `docutilsrs::parser::parse_domain_object_sig` (the doctree-rendering
/// side, which must extract the same bare name for its `<dt id="...">`
/// anchor to match this registry's anchor).
pub fn scan_rst_domain_objects(source: &str) -> Vec<(String, String)> {
    fn bare_directive_name(sig: &str) -> &str {
        if let Some(rest) = sig.strip_prefix("..") {
            let rest = rest.trim_start();
            if let Some(idx) = rest.find("::") {
                return rest[..idx].trim();
            }
        }
        sig
    }

    fn bare_option_name(sig: &str) -> &str {
        let sig = sig.trim();
        if let Some((name, description)) = sig.split_once(':')
            && description.chars().next().is_some_and(char::is_whitespace)
        {
            return name.trim();
        }
        sig
    }

    let lines: Vec<&str> = source.lines().collect();
    let mut out = Vec::new();
    for (line_idx, line) in lines.iter().enumerate() {
        let line = *line;
        let trimmed = line.trim_start();
        let line_indent = line.len() - trimmed.len();
        let (objtype, name, signature_indent) =
            if let Some(rest) = trimmed.strip_prefix(".. rst:directive::") {
                (
                    "directive",
                    bare_directive_name(rest.trim()),
                    line_indent + ".. rst:directive:: ".len(),
                )
            } else if let Some(rest) = trimmed.strip_prefix(".. rst:role::") {
                (
                    "role",
                    rest.trim(),
                    line_indent + ".. rst:role:: ".len(),
                )
            } else {
                continue;
            };
        if name.is_empty() {
            continue;
        }

        let mut names = vec![name.to_string()];
        out.push((objtype.to_string(), name.to_string()));
        for continuation in lines.iter().skip(line_idx + 1) {
            let continuation = *continuation;
            if continuation.trim().is_empty() {
                continue;
            }
            let indent = continuation.len() - continuation.trim_start().len();
            if indent < signature_indent {
                break;
            }
            let signature = continuation.trim();
            let alias = if objtype == "directive" && signature.starts_with(".. ") {
                bare_directive_name(signature)
            } else if objtype == "directive"
                && !signature.chars().any(char::is_whitespace)
            {
                signature
            } else if objtype == "role" && !signature.chars().any(char::is_whitespace) {
                signature
            } else {
                break;
            };
            if !alias.is_empty() && !names.iter().any(|existing| existing == alias) {
                names.push(alias.to_string());
                out.push((objtype.to_string(), alias.to_string()));
            }
        }
    }

    let mut directive_stack: Vec<(usize, String)> = Vec::new();
    for (line_idx, line) in lines.iter().enumerate() {
        let line = *line;
        if line.trim().is_empty() {
            continue;
        }
        let trimmed = line.trim_start();
        let line_indent = line.len() - trimmed.len();
        while directive_stack
            .last()
            .is_some_and(|(indent, _)| line_indent <= *indent)
        {
            directive_stack.pop();
        }

        if let Some(rest) = trimmed.strip_prefix(".. rst:directive::") {
            let name = bare_directive_name(rest.trim());
            if !name.is_empty() {
                directive_stack.push((line_indent, name.to_string()));
            }
            continue;
        }

        let Some(rest) = trimmed.strip_prefix(".. rst:directive:option::") else {
            continue;
        };
        let signature = rest.trim();
        let name = bare_option_name(signature);
        if name.is_empty() {
            continue;
        }
        let owner = directive_stack.last().map(|(_, name)| name.as_str());
        let qualify =
            |name: &str| owner.map_or_else(|| name.to_string(), |owner| format!("{owner}:{name}"));
        let qualified_name = name
            .strip_prefix('@')
            .and_then(|qualified| {
                qualified
                    .split_once('@')
                    .map(|(owner, option)| format!("{owner}:{option}"))
            })
            .unwrap_or_else(|| qualify(name));
        out.push(("directive:option".to_string(), qualified_name));

        let signature_indent = line_indent + ".. rst:directive:option:: ".len();
        for continuation in lines.iter().skip(line_idx + 1) {
            let continuation = *continuation;
            if continuation.trim().is_empty() {
                continue;
            }
            let indent = continuation.len() - continuation.trim_start().len();
            if indent < signature_indent {
                break;
            }
            let alias = bare_option_name(continuation.trim());
            if !alias.is_empty() && !alias.chars().any(char::is_whitespace) {
                out.push(("directive:option".to_string(), qualify(alias)));
            } else {
                break;
            }
        }
    }
    out
}

/// Scan `.. event:: name (arguments)` definitions from the standard domain.
pub fn scan_event_names(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|line| {
            let rest = line.trim_start().strip_prefix(".. event::")?.trim();
            let name = rest.split('(').next()?.split_whitespace().next()?;
            (!name.is_empty()).then(|| name.to_string())
        })
        .collect()
}

/// Scan standard-domain command options and map each spelling to its
/// primary definition anchor. Each result is `(program, option, anchor)`.
pub fn scan_program_options(source: &str) -> Vec<(Option<String>, String, String)> {
    let mut current_program = None;
    let mut options = Vec::new();

    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some(program) = trimmed
            .strip_prefix(".. program::")
            .or_else(|| strip_myst_directive(trimmed, "program"))
        {
            let clean = program.trim();
            current_program = (!clean.is_empty() && clean != "None").then(|| clean.to_string());
            continue;
        }
        let Some(signature) = trimmed
            .strip_prefix(".. option::")
            .or_else(|| strip_myst_directive(trimmed, "option"))
        else {
            continue;
        };
        let spellings = signature
            .split(',')
            .map(str::trim)
            .filter(|option| !option.is_empty())
            .collect::<Vec<_>>();
        let Some(primary) = spellings.first() else {
            continue;
        };
        let program = current_program
            .as_deref()
            .filter(|program| !program.is_empty());
        let anchor = docutilsrs::command_option_id(program, primary);
        for spelling in spellings {
            let option = spelling
                .split(['=', ' '])
                .next()
                .unwrap_or(spelling)
                .trim();
            if !option.is_empty() {
                options.push((
                    program.map(str::to_string),
                    option.to_string(),
                    anchor.clone(),
                ));
            }
        }
    }
    options
}

fn strip_myst_directive<'a>(trimmed: &'a str, name: &str) -> Option<&'a str> {
    let rest = trimmed.trim_start_matches('`');
    if rest.len() == trimmed.len() {
        return None;
    }
    let after_brace = rest.strip_prefix('{')?;
    let after_name = after_brace.strip_prefix(name)?;
    let arg = after_name.strip_prefix('}')?;
    Some(arg.trim())
}

/// Scan for inline cross-reference roles (`` :ref:`target` ``,
/// `` :doc:`Title <target>` ``, `` :rst:dir:`toctree` ``, ...) that this
/// port knows how to resolve.
///
/// Recognizes the standard `:role:`content`` and domain-prefixed
/// `:domain:role:`content`` forms. Within `content`, the
/// `` Title <target> `` phrase-reference form is split into an explicit
/// title + target; otherwise `content` is the target verbatim.
///
/// **Accepted deviation:** only roles this port resolves are recognized
/// (`ref`, `doc`, `term`, `numref`, `keyword`, `confval`, `option`, `any`; any
/// `rst:*` role; the `py` domain's `func`/`class`/`meth`/`classmethod`/
/// `staticmethod`/`attr`/`data`/`exc`/`mod`/`obj`; the `js` domain's
/// `func`/`class`/`meth`/`attr`/`data`/`mod`; and the currently supported
/// C/C++ object roles); other roles (custom roles, ...) are
/// not yet collected — extend the `KNOWN_*_REFTYPES` lists as more domains
/// land.
pub fn scan_xref_roles(source: &str) -> Vec<PendingXref> {
    const KNOWN_STD_REFTYPES: &[&str] =
        &["ref", "doc", "term", "numref", "keyword", "confval", "option", "any"];
    const KNOWN_PY_REFTYPES: &[&str] = &[
        "func",
        "class",
        "meth",
        "classmethod",
        "staticmethod",
        "attr",
        "data",
        "exc",
        "mod",
        "obj",
    ];
    const KNOWN_JS_REFTYPES: &[&str] = &["func", "class", "meth", "attr", "data", "mod"];
    const KNOWN_C_REFTYPES: &[&str] = &[
        "data",
        "enum",
        "enumerator",
        "expr",
        "func",
        "function",
        "macro",
        "member",
        "struct",
        "texpr",
        "type",
        "union",
        "var",
    ];
    const KNOWN_CPP_REFTYPES: &[&str] = &[
        "any",
        "class",
        "concept",
        "enum",
        "enumerator",
        "expr",
        "func",
        "function",
        "member",
        "struct",
        "templateparam",
        "texpr",
        "type",
        "union",
        "var",
    ];
    const KNOWN_RUST_REFTYPES: &[&str] = &[
        "associatedconst",
        "associatedtype",
        "const",
        "enum",
        "field",
        "func",
        "impl",
        "macro",
        "meth",
        "mod",
        "obj",
        "static",
        "struct",
        "trait",
        "type",
        "union",
        "variant",
    ];
    const KNOWN_LEAN_REFTYPES: &[&str] = &[
        "abbrev",
        "attr",
        "attribute",
        "axiom",
        "class",
        "constructor",
        "decl",
        "def",
        "example",
        "field",
        "inductive",
        "instance",
        "lemma",
        "macro",
        "mod",
        "notation",
        "ns",
        "obj",
        "opaque",
        "section",
        "structure",
        "syntax",
        "tactic",
        "theorem",
        "thm",
    ];
    let mut out = Vec::new();
    let mut current_program = None;
    for (line_idx, line) in source.lines().enumerate() {
        if let Some(program) = line
            .trim_start()
            .strip_prefix(".. program::")
            .map(str::trim)
        {
            current_program = Some(program.to_string());
        }
        let bytes = line.as_bytes();
        let mut cursor = 0usize;
        while cursor < bytes.len() {
            let Some(colon) = line[cursor..].find(':') else {
                break;
            };
            let start = cursor + colon;
            if let Some((role, content, end)) = try_match_role_at(line, start) {
                let (domain, reftype) = match role.split_once(':') {
                    Some((d, r)) => (d.to_ascii_lowercase(), r.to_ascii_lowercase()),
                    None => ("std".to_string(), role.to_ascii_lowercase()),
                };
                let recognized = match domain.as_str() {
                    "std" => KNOWN_STD_REFTYPES.contains(&reftype.as_str()),
                    "rst" => true,
                    "py" => KNOWN_PY_REFTYPES.contains(&reftype.as_str()),
                    "js" => KNOWN_JS_REFTYPES.contains(&reftype.as_str()),
                    "c" => KNOWN_C_REFTYPES.contains(&reftype.as_str()),
                    "cpp" => KNOWN_CPP_REFTYPES.contains(&reftype.as_str()),
                    "rust" => KNOWN_RUST_REFTYPES.contains(&reftype.as_str()),
                    "lean" => KNOWN_LEAN_REFTYPES.contains(&reftype.as_str()),
                    _ => false,
                };
                if recognized {
                    let (raw_target, explicit_title) = split_phrase(&content);
                    // The `~` truncation prefix is generic to every
                    // `XRefRole` upstream (`sphinx.roles.XRefRole.__call__`),
                    // not domain-specific: strip it here so every domain's
                    // `resolve_xref` sees a clean target.
                    let (target, shorten) = match raw_target.strip_prefix('~') {
                        Some(rest) => (rest.to_string(), true),
                        None => (raw_target, false),
                    };
                    let program = (domain == "std" && reftype == "option")
                        .then(|| current_program.clone())
                        .flatten();
                    out.push(PendingXref {
                        domain,
                        reftype,
                        target,
                        program,
                        explicit_title,
                        line: line_idx + 1,
                        shorten,
                    });
                }
                cursor = end;
            } else {
                cursor = start + 1;
            }
        }
    }
    out
}

/// Try to match `` :role:`content` `` starting at byte offset `start`
/// (which must point at the leading `:`). Returns `(role, content, end)`.
/// `role` may be a plain name (`ref`) or a domain-prefixed name
/// (`rst:dir`, one embedded colon).
fn try_match_role_at(line: &str, start: usize) -> Option<(String, String, usize)> {
    use std::sync::OnceLock;

    static ROLE_PREFIX_RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = ROLE_PREFIX_RE.get_or_init(|| {
        regex::Regex::new(r"^:([A-Za-z][A-Za-z0-9_+-]*(?::[A-Za-z][A-Za-z0-9_+-]*)?):`").unwrap()
    });

    let slice = line.get(start..)?;
    let caps = re.captures(slice)?;
    let whole_len = caps.get(0)?.as_str().len();
    let role = caps.get(1)?.as_str().to_string();

    let content_start = start + whole_len;
    let rest = &line[content_start..];
    let end_rel = rest.find('`')?;
    let content = rest[..end_rel].to_string();
    Some((role, content, content_start + end_rel + 1))
}

/// Split `` Title <target> `` into `(target, Some(title))`, or return
/// `(content, None)` verbatim when there's no phrase-reference form.
///
/// `pub(crate)` so [`crate::environment::BuildEnvironment::resolve_xref_nodes`]
/// can reuse the exact same label/target splitting when resolving a role
/// node's raw text content, rather than duplicating the logic.
pub(crate) fn split_phrase(content: &str) -> (String, Option<String>) {
    let trimmed = content.trim();
    if let Some(open) = trimmed.rfind('<') {
        if trimmed.ends_with('>') {
            let title = trimmed[..open].trim();
            let target = &trimmed[open + 1..trimmed.len() - 1];
            if !title.is_empty() {
                return (target.trim().to_string(), Some(title.to_string()));
            }
        }
    }
    (trimmed.to_string(), None)
}

// ── H3d / H5e: `.. index::` entry scanning ──────────────────────────────────

/// Scan `.. index::` directive bodies, splitting each raw entry per
/// `sphinx.util.nodes.process_index_entry`'s type-prefix rules: an
/// untyped entry is comma-separated `single` entries; a typed entry
/// starts with `single:`/`pair:`/`triple:`/`see:`/`seealso:` followed by
/// `;`-separated parts; a leading `!` marks a "main" entry.
///
/// Both the inline argument (`.. index:: foo, bar`) and indented body
/// lines (one raw entry per line) are recognized.
///
/// **Accepted deviation:** entries aren't attached to an in-page anchor
/// (there's no node id to reference), so every entry from a document
/// resolves to that document as a whole — the same page-level
/// granularity as the label/toctree scanners.
pub fn scan_index_entries(source: &str) -> Vec<IndexEntry> {
    let mut out = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        let Some(rest) = trimmed.strip_prefix("..") else {
            i += 1;
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix("index::") else {
            i += 1;
            continue;
        };
        let base_indent = lines[i].len() - trimmed.len();
        let inline_arg = rest.trim();
        let mut raw_entries: Vec<String> = Vec::new();
        if !inline_arg.is_empty() {
            raw_entries.push(inline_arg.to_string());
        }
        i += 1;
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() {
                i += 1;
                continue;
            }
            let indent = l.len() - l.trim_start().len();
            if indent <= base_indent {
                break;
            }
            let body = l.trim();
            if body.starts_with(':') {
                i += 1;
                continue;
            }
            raw_entries.push(body.to_string());
            i += 1;
        }
        for raw in raw_entries {
            out.extend(parse_index_entry(&raw));
        }
    }
    out
}

/// Split one raw `.. index::` entry string into its [`IndexEntry`] form(s).
fn parse_index_entry(raw: &str) -> Vec<IndexEntry> {
    let mut entry = raw.trim();
    let main = entry.starts_with('!');
    if main {
        entry = entry[1..].trim_start();
    }

    for (prefix, kind) in [
        ("single:", IndexEntryKind::Single),
        ("pair:", IndexEntryKind::Pair),
        ("triple:", IndexEntryKind::Triple),
        ("seealso:", IndexEntryKind::SeeAlso),
        ("see:", IndexEntryKind::See),
    ] {
        let Some(value) = entry.strip_prefix(prefix) else {
            continue;
        };
        let value = value.trim();
        return match kind {
            IndexEntryKind::Single => {
                let parts: Vec<&str> = value.splitn(2, ';').map(str::trim).collect();
                let mut entries = vec![IndexEntry {
                    kind: IndexEntryKind::Single,
                    text: parts[0].to_string(),
                    see_target: None,
                    main,
                }];
                if let Some(sub) = parts.get(1).filter(|s| !s.is_empty()) {
                    entries.push(IndexEntry {
                        kind: IndexEntryKind::Single,
                        text: format!("{}; {}", parts[0], sub),
                        see_target: None,
                        main,
                    });
                }
                entries
            }
            IndexEntryKind::Pair => {
                let parts: Vec<&str> = value.split(';').map(str::trim).collect();
                if parts.len() >= 2 {
                    vec![IndexEntry {
                        kind: IndexEntryKind::Pair,
                        text: format!("{}; {}", parts[0], parts[1]),
                        see_target: None,
                        main,
                    }]
                } else {
                    Vec::new()
                }
            }
            IndexEntryKind::Triple => {
                let parts: Vec<&str> = value.split(';').map(str::trim).collect();
                if parts.len() >= 3 {
                    vec![IndexEntry {
                        kind: IndexEntryKind::Triple,
                        text: format!("{}; {}; {}", parts[0], parts[1], parts[2]),
                        see_target: None,
                        main,
                    }]
                } else {
                    Vec::new()
                }
            }
            IndexEntryKind::See | IndexEntryKind::SeeAlso => {
                let parts: Vec<&str> = value.splitn(2, ';').map(str::trim).collect();
                if parts.len() == 2 {
                    vec![IndexEntry {
                        kind,
                        text: parts[0].to_string(),
                        see_target: Some(parts[1].to_string()),
                        main: false,
                    }]
                } else {
                    Vec::new()
                }
            }
        };
    }

    // Untyped: comma-separated single entries.
    entry
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| IndexEntry {
            kind: IndexEntryKind::Single,
            text: s.to_string(),
            see_target: None,
            main,
        })
        .collect()
}

// ── H3b / H3e: shared signature-directive scanner ───────────────────────────

/// One directive-derived domain object recovered by [`scan_domain_objects`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedObject {
    /// The directive type (`"function"`, `"class"`, `"method"`, ...).
    pub objtype: String,
    /// Fully-qualified dotted name (module/class context joined with the
    /// directive's own local name).
    pub fullname: String,
    /// Rendered parameter list (empty for signature-less directives like
    /// `attribute`/`data`/`module`).
    pub signature: String,
}

/// Generic indentation-nested `.. {domain}:{type}:: args` scanner shared
/// by the `py` (**H3b**) and `js` (**H3e**) domains, generalizing the
/// per-domain nesting/context tracking (`PyObject.before_content` /
/// `after_content`'s module/class stack upstream) so neither domain has
/// to reimplement it.
///
/// - `module_types` set the ambient module context (`env.ref_context`
///   upstream); only the literal `"module"` type additionally registers
///   an object (`"currentmodule"` is context-only).
/// - `class_context_types` (`"currentclass"`) push a class-name context
///   without registering an object.
/// - `container_object_types` (`"class"`, `"exception"`) register an
///   object *and* open a nested naming scope for deeper-indented
///   children, mirroring a class body's methods.
/// - every other name in `recognized_types` is a plain object type
///   (`"function"`, `"attribute"`, ...): registered, no nested scope.
///
/// `signature_of(objtype, args)` parses one directive's argument line
/// into `(local_name, rendered_signature)` — the `py` domain hands it a
/// `ruff_python_parser`-backed implementation ([`super::py_domain::py_signature_of`]);
/// `js` a manual paren-matching one ([`super::js_domain::js_signature_of`]).
#[allow(clippy::too_many_arguments)]
pub fn scan_domain_objects(
    source: &str,
    domain: &str,
    module_types: &[&str],
    class_context_types: &[&str],
    container_object_types: &[&str],
    plain_object_types: &[&str],
    signature_of: impl Fn(&str, &str) -> (String, String),
) -> Vec<ScannedObject> {
    let mut out = Vec::new();
    let mut current_module: Option<String> = None;
    let mut class_stack: Vec<(usize, String)> = Vec::new();
    let directive_prefix = format!("{domain}:");
    let lines = source.lines().collect::<Vec<_>>();
    let mut literal_block_indent = None;

    for (line_index, line) in lines.iter().enumerate() {
        let line = *line;
        let trimmed = line.trim_start();
        let own_indent = line.len() - trimmed.len();
        if let Some(base_indent) = literal_block_indent {
            if trimmed.is_empty() || own_indent > base_indent {
                continue;
            }
            literal_block_indent = None;
        }
        if [
            ".. code-block::",
            ".. code::",
            ".. sourcecode::",
            ".. parsed-literal::",
            ".. literalinclude::",
            ".. raw::",
            ".. doctest::",
            ".. testcode::",
            ".. testoutput::",
            ".. graphviz::",
            ".. inheritance-diagram::",
            ".. math::",
        ]
        .iter()
        .any(|directive| trimmed.starts_with(directive))
            || (!trimmed.starts_with("..") && trimmed.ends_with("::"))
        {
            literal_block_indent = Some(own_indent);
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("..") else {
            continue;
        };
        let rest = rest.trim_start();
        let rest = if let Some(rest) = rest.strip_prefix(directive_prefix.as_str()) {
            rest
        } else if domain == "py"
            && rest
                .split_once("::")
                .is_some_and(|(ty, _)| module_types.contains(&ty.trim()))
        {
            rest
        } else {
            continue;
        };
        let Some((ty, args)) = rest.split_once("::") else {
            continue;
        };
        let ty = ty.trim();
        let args = args.trim();

        let recognized = module_types.contains(&ty)
            || class_context_types.contains(&ty)
            || container_object_types.contains(&ty)
            || plain_object_types.contains(&ty);
        if !recognized {
            continue;
        }

        let has_no_index = lines
            .iter()
            .skip(line_index + 1)
            .take_while(|following| {
                let following = following.trim();
                following.is_empty() || following.starts_with(':')
            })
            .any(|following| matches!(following.trim(), ":no-index:" | ":noindex:"));
        let has_no_index_entry = lines
            .iter()
            .skip(line_index + 1)
            .take_while(|following| {
                let following = following.trim();
                following.is_empty() || following.starts_with(':')
            })
            .any(|following| {
                matches!(following.trim(), ":no-index-entry:" | ":no-contents-entry:")
            });

        // Dedent: drop any class scope whose directive sat at an indent
        // ≥ this line's, since we've moved past its indented body.
        while class_stack
            .last()
            .is_some_and(|(indent, _)| *indent >= own_indent)
        {
            class_stack.pop();
        }

        if module_types.contains(&ty) {
            if ty == "currentmodule" && args == "None" {
                current_module = None;
                class_stack.clear();
            } else if !args.is_empty() {
                current_module = Some(args.to_string());
                if ty == "module" && !has_no_index {
                    out.push(ScannedObject {
                        objtype: "module".to_string(),
                        fullname: args.to_string(),
                        signature: String::new(),
                    });
                }
            }
            continue;
        }

        if class_context_types.contains(&ty) {
            if !args.is_empty() {
                class_stack.push((own_indent, args.to_string()));
            }
            continue;
        }

        if has_no_index {
            if container_object_types.contains(&ty) {
                let (local_name, _) = signature_of(ty, args);
                if !local_name.is_empty() {
                    class_stack.push((own_indent, local_name));
                }
            }
            continue;
        }

        let (local_name, signature) = signature_of(ty, args);
        if local_name.is_empty() {
            continue;
        }

        let mut parts: Vec<String> = Vec::new();
        if let Some(m) = &current_module {
            parts.push(m.clone());
        }
        for (_, cname) in &class_stack {
            parts.push(cname.clone());
        }
        parts.push(local_name.clone());
        let mut fullname = parts.join(".");
        if domain == "py" && !has_no_index_entry {
            if let Some(module) = &current_module {
                let duplicate_prefix = format!("{module}.{module}.");
                if let Some(suffix) = fullname.strip_prefix(&duplicate_prefix) {
                    fullname = format!("{module}.{suffix}");
                }
            }
        }

        out.push(ScannedObject {
            objtype: ty.to_string(),
            fullname: fullname.clone(),
            signature,
        });

        if domain == "py" {
            let signature_indent = own_indent + domain.len() + ty.len() + 7;
            for continuation in lines.iter().skip(line_index + 1) {
                let continuation = *continuation;
                if continuation.trim().is_empty() {
                    break;
                }
                let indent = continuation.len() - continuation.trim_start().len();
                if indent < signature_indent {
                    break;
                }
                let alias = continuation.trim();
                if alias.starts_with(':') {
                    break;
                }
                let (alias_name, alias_signature) = signature_of(ty, alias);
                if alias_name.is_empty() {
                    break;
                }
                let mut alias_parts = Vec::new();
                if let Some(module) = &current_module {
                    alias_parts.push(module.clone());
                }
                for (_, class_name) in &class_stack {
                    alias_parts.push(class_name.clone());
                }
                alias_parts.push(alias_name);
                let mut alias_fullname = alias_parts.join(".");
                if !has_no_index_entry
                    && let Some(module) = &current_module
                {
                    let duplicate_prefix = format!("{module}.{module}.");
                    if let Some(suffix) = alias_fullname.strip_prefix(&duplicate_prefix) {
                        alias_fullname = format!("{module}.{suffix}");
                    }
                }
                out.push(ScannedObject {
                    objtype: ty.to_string(),
                    fullname: alias_fullname,
                    signature: alias_signature,
                });
            }
        }

        if container_object_types.contains(&ty) {
            class_stack.push((own_indent, local_name));
        }
    }
    out
}

/// Scan explicit `.. lean:*::` directives from reStructuredText source into
/// normalized `SourceDeclaration` records so hand-authored Lean docs register
/// in `LeanDomain` alongside analyzer-generated snapshots.
pub fn scan_lean_domain_declarations(
    docname: &str,
    source: &str,
) -> (Vec<crate::source_docs::SourceDeclaration>, Option<String>) {
    use crate::source_docs::{
        DeclarationKind, SourceDeclaration, SourceLanguage, SourcePosition, SourceSpan, Visibility,
    };

    let mut declarations = Vec::new();
    let mut current_namespace: Option<String> = None;
    let lines = source.lines().collect::<Vec<_>>();
    let mut literal_block_indent = None;

    for (line_idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let own_indent = line.len() - trimmed.len();
        if let Some(base_indent) = literal_block_indent {
            if trimmed.is_empty() || own_indent > base_indent {
                continue;
            }
            literal_block_indent = None;
        }
        if [
            ".. code-block::",
            ".. code::",
            ".. sourcecode::",
            ".. parsed-literal::",
            ".. literalinclude::",
            ".. raw::",
            ".. math::",
        ]
        .iter()
        .any(|directive| trimmed.starts_with(directive))
            || (!trimmed.starts_with("..") && trimmed.ends_with("::"))
        {
            literal_block_indent = Some(own_indent);
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("..") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix("lean:") else {
            continue;
        };
        let Some((ty, args)) = rest.split_once("::") else {
            continue;
        };
        let ty = ty.trim();
        let args = args.trim();
        if ty == "currentnamespace" {
            current_namespace =
                (!args.is_empty() && args != "None").then(|| args.to_string());
            continue;
        }
        let kind = match ty {
            "abbrev" => DeclarationKind::Abbrev,
            "attribute" => DeclarationKind::Attribute,
            "axiom" => DeclarationKind::Axiom,
            "class" => DeclarationKind::Class,
            "constructor" => DeclarationKind::Variant,
            "def" => DeclarationKind::Definition,
            "example" => DeclarationKind::Example,
            "field" => DeclarationKind::Field,
            "inductive" => DeclarationKind::Inductive,
            "instance" => DeclarationKind::Instance,
            "lemma" => DeclarationKind::Lemma,
            "macro" => DeclarationKind::Macro,
            "module" => DeclarationKind::Module,
            "namespace" | "section" => DeclarationKind::Namespace,
            "notation" => DeclarationKind::Notation,
            "opaque" => DeclarationKind::Opaque,
            "structure" => DeclarationKind::Structure,
            "syntax" => DeclarationKind::Syntax,
            "tactic" => DeclarationKind::Tactic,
            "theorem" => DeclarationKind::Theorem,
            _ => continue,
        };

        let mut noindex = false;
        for following in lines.iter().skip(line_idx + 1) {
            let f = following.trim();
            if f.is_empty() {
                continue;
            }
            if !f.starts_with(':') {
                break;
            }
            if matches!(f, ":noindex:" | ":no-index:") {
                noindex = true;
            }
        }

        let name = args
            .split(['(', '[', '{', '=', ':'])
            .next()
            .map(str::trim)
            .unwrap_or(args);
        if name.is_empty() {
            continue;
        }
        let qualified_name = if let Some(ns) = &current_namespace
            && !name.contains('.')
            && !matches!(kind, DeclarationKind::Module | DeclarationKind::Namespace)
        {
            format!("{ns}.{name}")
        } else {
            name.to_string()
        };
        let mut decl = SourceDeclaration::new(
            SourceLanguage::Lean,
            "rst-directive",
            &qualified_name,
            ".",
            kind,
            Some(format!("lean:{ty} {args}")),
            None,
            "",
            Visibility::Public,
            SourceSpan::new(
                docname,
                SourcePosition {
                    byte: 0,
                    line: line_idx + 1,
                    column: own_indent,
                },
                None,
            ),
        );
        decl.noindex = noindex;
        declarations.push(decl);
    }

    (declarations, current_namespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_labels_with_section() {
        let src = ".. _my-label:\n\nMy Section\n===========\n\nBody text.\n";
        let labels = scan_labels(src);
        assert_eq!(
            labels,
            vec![("my-label".to_string(), Some("My Section".to_string()))]
        );
    }

    #[test]
    fn scan_labels_with_overlined_section() {
        let src = ".. _my-label:\n\n===========\nMy Section\n===========\n\nBody text.\n";
        assert_eq!(
            scan_labels(src),
            vec![("my-label".to_string(), Some("My Section".to_string()))]
        );
    }

    #[test]
    fn scan_labels_backtick_name() {
        let src = ".. _`a label with spaces`:\n\nText.\n";
        let labels = scan_labels(src);
        assert_eq!(labels, vec![("a label with spaces".to_string(), None)]);
    }

    #[test]
    fn scan_labels_without_section() {
        let src = ".. _standalone:\n\nJust a paragraph, not a heading.\n";
        let labels = scan_labels(src);
        assert_eq!(labels, vec![("standalone".to_string(), None)]);
    }

    #[test]
    fn scan_labels_definition_list_term_strips_literal_markup() {
        // Mirrors `doc/latex.rst`'s `.. _fontpkg:` / `.. _fvset:` shape:
        // a target directly above a definition-list term (no section
        // title), whose definition body is indented beneath it.
        let src = ".. _fontpkg:\n\n``'fontpkg'``\n   Font package inclusion.\n";
        let labels = scan_labels(src);
        assert_eq!(
            labels,
            vec![("fontpkg".to_string(), Some("'fontpkg'".to_string()))]
        );
    }

    #[test]
    fn scan_labels_plain_paragraph_is_not_mistaken_for_a_term() {
        // A wrapped paragraph continuing at the *same* indentation must
        // not be mistaken for a definition-list term (which requires the
        // following line to be indented *deeper*, not equal).
        let src = ".. _standalone:\n\nJust a paragraph,\nnot a heading.\n";
        let labels = scan_labels(src);
        assert_eq!(labels, vec![("standalone".to_string(), None)]);
    }

    #[test]
    fn strip_inline_markup_unwraps_double_backticks() {
        assert_eq!(strip_inline_markup("``'fontpkg'``"), "'fontpkg'");
        assert_eq!(strip_inline_markup("plain text"), "plain text");
        assert_eq!(strip_inline_markup("**bold**"), "bold");
    }

    #[test]
    fn scan_glossary_terms_basic() {
        let src = "\
.. glossary::

   term one
   term two
      Shared definition.

   another term
      Its own definition.
";
        let terms = scan_glossary_terms(src);
        assert_eq!(
            terms,
            vec![
                "term one".to_string(),
                "term two".to_string(),
                "another term".to_string()
            ]
        );
    }

    #[test]
    fn scan_glossary_skips_option_lines() {
        let src = "\
.. glossary::
   :sorted:

   widget
      A thing.
";
        let terms = scan_glossary_terms(src);
        assert_eq!(terms, vec!["widget".to_string()]);
    }

    #[test]
    fn scan_confval_signatures_and_aliases() {
        let src =
            ".. confval:: master_doc\n             root_doc\n   :type: str\n\n   Description.\n";
        assert_eq!(
            scan_confval_names(src),
            vec!["master_doc".to_string(), "root_doc".to_string()]
        );
    }

    #[test]
    fn scan_confval_skips_no_index_definitions() {
        let src = ".. confval:: suppress_warnings\n   :no-index:\n   :type: Sequence[str]\n\n.. confval:: public_value\n              public_alias\n   :type: str\n";

        assert_eq!(
            scan_confval_names(src),
            vec!["public_value".to_string(), "public_alias".to_string()]
        );
    }

    #[test]
    fn scan_program_options_maps_aliases_to_primary_anchor() {
        let src = "\
.. program:: sphinx-apidoc

.. option:: -F, --full
.. option:: -t, --templatedir=TEMPLATEDIR
";

        assert_eq!(
            scan_program_options(src),
            vec![
                (
                    Some("sphinx-apidoc".to_string()),
                    "-F".to_string(),
                    "cmdoption-sphinx-apidoc-F".to_string()
                ),
                (
                    Some("sphinx-apidoc".to_string()),
                    "--full".to_string(),
                    "cmdoption-sphinx-apidoc-F".to_string()
                ),
                (
                    Some("sphinx-apidoc".to_string()),
                    "-t".to_string(),
                    "cmdoption-sphinx-apidoc-t".to_string()
                ),
                (
                    Some("sphinx-apidoc".to_string()),
                    "--templatedir".to_string(),
                    "cmdoption-sphinx-apidoc-t".to_string()
                ),
            ]
        );
    }

    #[test]
    fn scan_rst_domain_objects_basic() {
        let src = ".. rst:directive:: toctree\n\n   Body.\n\n.. rst:role:: ref\n\n   Body.\n";
        let objs = scan_rst_domain_objects(src);
        assert_eq!(
            objs,
            vec![
                ("directive".to_string(), "toctree".to_string()),
                ("role".to_string(), "ref".to_string())
            ]
        );
    }

    #[test]
    fn scan_rst_domain_object_alternative_signatures() {
        let src = ".. rst:directive:: .. cpp:class:: class specifier\n                   .. cpp:struct:: class specifier\n\n   Body.\n\n.. rst:role:: cpp:any\n              cpp:class\n\n.. rst:directive:: autofunction\n                   automethod\n";
        assert_eq!(
            scan_rst_domain_objects(src),
            vec![
                ("directive".to_string(), "cpp:class".to_string()),
                ("directive".to_string(), "cpp:struct".to_string()),
                ("role".to_string(), "cpp:any".to_string()),
                ("role".to_string(), "cpp:class".to_string()),
                ("directive".to_string(), "autofunction".to_string()),
                ("directive".to_string(), "automethod".to_string()),
            ]
        );
    }

    #[test]
    fn scan_event_names_extracts_names_from_signatures() {
        let src = ".. event:: env-purge-doc (app, env, docname)\n\n.. event:: build-finished (app, exception)\n";

        assert_eq!(
            scan_event_names(src),
            vec!["env-purge-doc", "build-finished"]
        );
    }

    #[test]
    fn scan_xref_roles_plain_target() {
        let src = "See :ref:`my-label` for details.\n";
        let xrefs = scan_xref_roles(src);
        assert_eq!(xrefs.len(), 1);
        assert_eq!(xrefs[0].domain, "std");
        assert_eq!(xrefs[0].reftype, "ref");
        assert_eq!(xrefs[0].target, "my-label");
        assert_eq!(xrefs[0].explicit_title, None);
    }

    #[test]
    fn scan_xref_roles_confval_target() {
        let xrefs = scan_xref_roles("See :confval:`maximum_signature_line_length`.\n");

        assert_eq!(xrefs.len(), 1);
        assert_eq!(xrefs[0].domain, "std");
        assert_eq!(xrefs[0].reftype, "confval");
        assert_eq!(xrefs[0].target, "maximum_signature_line_length");
    }

    #[test]
    fn scan_xref_roles_captures_program_for_option_role() {
        let src = ".. program:: sphinx-apidoc\n\nSee :option:`--full`.\n";
        let xrefs = scan_xref_roles(src);

        assert_eq!(xrefs.len(), 1);
        assert_eq!(xrefs[0].reftype, "option");
        assert_eq!(xrefs[0].target, "--full");
        assert_eq!(xrefs[0].program.as_deref(), Some("sphinx-apidoc"));
    }

    #[test]
    fn scan_xref_roles_phrase_form() {
        let src = "See :doc:`the setup guide <guide/setup>` first.\n";
        let xrefs = scan_xref_roles(src);
        assert_eq!(xrefs.len(), 1);
        assert_eq!(xrefs[0].reftype, "doc");
        assert_eq!(xrefs[0].target, "guide/setup");
        assert_eq!(xrefs[0].explicit_title.as_deref(), Some("the setup guide"));
    }

    #[test]
    fn scan_xref_roles_domain_prefixed() {
        let src = "Use :rst:dir:`toctree` to build a tree.\n";
        let xrefs = scan_xref_roles(src);
        assert_eq!(xrefs.len(), 1);
        assert_eq!(xrefs[0].domain, "rst");
        assert_eq!(xrefs[0].reftype, "dir");
        assert_eq!(xrefs[0].target, "toctree");
    }

    #[test]
    fn scan_xref_roles_c_and_cpp_domains() {
        let src = "See :any:`object`, :c:func:`c_function`, :cpp:any:`CppType`, and :cpp:templateParam:`T`.\n";
        let xrefs = scan_xref_roles(src);

        assert_eq!(xrefs.len(), 4);
        assert_eq!(
            xrefs
                .iter()
                .map(|xref| (xref.domain.as_str(), xref.reftype.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("std", "any"),
                ("c", "func"),
                ("cpp", "any"),
                ("cpp", "templateparam"),
            ]
        );
    }

    #[test]
    fn scan_xref_roles_ignores_unknown_roles() {
        let src = "This is :emphasis:`not a xref` and :customrole:`also skipped`.\n";
        assert!(scan_xref_roles(src).is_empty());
    }

    #[test]
    fn scan_xref_roles_multiple_on_one_line() {
        let src = "See :ref:`a` and :term:`b` together.\n";
        let xrefs = scan_xref_roles(src);
        assert_eq!(xrefs.len(), 2);
        assert_eq!(xrefs[0].target, "a");
        assert_eq!(xrefs[1].target, "b");
    }

    #[test]
    fn scan_xref_roles_py_domain_recognized() {
        let src = "See :py:func:`pkg.mod.func` for details.\n";
        let xrefs = scan_xref_roles(src);
        assert_eq!(xrefs.len(), 1);
        assert_eq!(xrefs[0].domain, "py");
        assert_eq!(xrefs[0].reftype, "func");
        assert_eq!(xrefs[0].target, "pkg.mod.func");
        assert!(!xrefs[0].shorten);
    }

    #[test]
    fn scan_xref_roles_tilde_shortens() {
        let src = "See :py:meth:`~pkg.mod.Class.method` for details.\n";
        let xrefs = scan_xref_roles(src);
        assert_eq!(xrefs.len(), 1);
        assert_eq!(xrefs[0].target, "pkg.mod.Class.method");
        assert!(xrefs[0].shorten);
    }

    #[test]
    fn scan_index_entries_untyped_comma_separated() {
        let src = ".. index:: foo, bar\n";
        let entries = scan_index_entries(src);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "foo");
        assert_eq!(entries[1].text, "bar");
        assert!(matches!(entries[0].kind, IndexEntryKind::Single));
    }

    #[test]
    fn scan_index_entries_single_with_sub() {
        let src = ".. index:: single: foo; bar\n";
        let entries = scan_index_entries(src);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "foo");
        assert_eq!(entries[1].text, "foo; bar");
    }

    #[test]
    fn scan_index_entries_pair_and_triple() {
        let src = ".. index::\n   pair: foo; bar\n   triple: a; b; c\n";
        let entries = scan_index_entries(src);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "foo; bar");
        assert!(matches!(entries[0].kind, IndexEntryKind::Pair));
        assert_eq!(entries[1].text, "a; b; c");
        assert!(matches!(entries[1].kind, IndexEntryKind::Triple));
    }

    #[test]
    fn scan_index_entries_see_and_seealso() {
        let src = ".. index::\n   see: widget; gadget\n   seealso: gizmo; gadget\n";
        let entries = scan_index_entries(src);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].text, "widget");
        assert_eq!(entries[0].see_target.as_deref(), Some("gadget"));
        assert!(matches!(entries[0].kind, IndexEntryKind::See));
        assert!(matches!(entries[1].kind, IndexEntryKind::SeeAlso));
    }

    #[test]
    fn scan_index_entries_main_prefix() {
        let src = ".. index:: ! important\n";
        let entries = scan_index_entries(src);
        assert_eq!(entries.len(), 1);
        assert!(entries[0].main);
        assert_eq!(entries[0].text, "important");
    }

    #[test]
    fn scan_domain_objects_module_and_function() {
        use super::super::py_domain::py_signature_of;

        let src = "\
.. py:module:: pkg.mod\n\n.. py:function:: greet(name, loud=False)\n\n   Docs.\n";
        let objs = scan_domain_objects(
            src,
            "py",
            &["module", "currentmodule"],
            &["currentclass"],
            &["class", "exception"],
            &[
                "function",
                "method",
                "classmethod",
                "staticmethod",
                "attribute",
                "data",
            ],
            py_signature_of,
        );
        assert_eq!(objs.len(), 2);
        assert_eq!(objs[0].objtype, "module");
        assert_eq!(objs[0].fullname, "pkg.mod");
        assert_eq!(objs[1].objtype, "function");
        assert_eq!(objs[1].fullname, "pkg.mod.greet");
        assert_eq!(objs[1].signature, "name, loud=False");
    }

    #[test]
    fn scan_domain_objects_ignores_directives_inside_literal_blocks() {
        use super::super::py_domain::py_signature_of;

        let src = "\
.. py:module:: package.real

Example::

   .. py:module:: package.fake
   .. py:function:: fake()

.. code-block:: rst

   .. py:module:: package.another_fake
   .. py:function:: another_fake()

.. py:function:: real()
";
        let objects = scan_domain_objects(
            src,
            "py",
            &["module", "currentmodule"],
            &["currentclass"],
            &["class", "exception"],
            &[
                "function",
                "method",
                "classmethod",
                "staticmethod",
                "attribute",
                "data",
            ],
            py_signature_of,
        );

        assert!(objects.iter().any(|object| object.fullname == "package.real"));
        assert!(objects
            .iter()
            .any(|object| object.fullname == "package.real.real"));
        assert!(!objects
            .iter()
            .any(|object| object.fullname.contains("fake")));
    }

    #[test]
    fn scan_domain_objects_nested_class_method() {
        use super::super::py_domain::py_signature_of;

        let src = "\
.. py:module:: pkg\n\n.. py:class:: Widget\n\n   .. py:method:: render(self)\n\n      Docs.\n\n.. py:function:: top_level()\n";
        let objs = scan_domain_objects(
            src,
            "py",
            &["module", "currentmodule"],
            &["currentclass"],
            &["class", "exception"],
            &[
                "function",
                "method",
                "classmethod",
                "staticmethod",
                "attribute",
                "data",
            ],
            py_signature_of,
        );
        assert_eq!(objs.len(), 4);
        assert_eq!(objs[0].fullname, "pkg");
        assert_eq!(objs[1].fullname, "pkg.Widget");
        assert_eq!(objs[2].fullname, "pkg.Widget.render");
        // Dedenting back to top level after the class body drops the
        // class prefix for the next sibling.
        assert_eq!(objs[3].fullname, "pkg.top_level");
    }

    #[test]
    fn scan_domain_objects_skips_python_no_index_overloads() {
        use super::super::py_domain::py_signature_of;

        let src = ".. py:module:: sphinx.events\n\n.. py:class:: EventManager\n\n   .. py:method:: connect(self, name: str)\n      :no-index:\n\n   .. py:method:: connect(self, name: str, callback)\n";
        let objects = scan_domain_objects(
            src,
            "py",
            &["module", "currentmodule"],
            &["currentclass"],
            &["class", "exception"],
            &[
                "function",
                "method",
                "classmethod",
                "staticmethod",
                "attribute",
                "data",
            ],
            py_signature_of,
        );

        assert_eq!(
            objects
                .iter()
                .filter(|object| object.fullname == "sphinx.events.EventManager.connect")
                .count(),
            1
        );
    }

    #[test]
    fn scan_domain_objects_keeps_no_index_class_context_for_members() {
        use super::super::py_domain::py_signature_of;

        let src = "\
.. py:module:: pkg

.. py:class:: Widget
   :no-index:

   .. py:method:: run()
";
        let objects = scan_domain_objects(
            src,
            "py",
            &["module", "currentmodule"],
            &["currentclass"],
            &["class", "exception"],
            &[
                "function",
                "method",
                "classmethod",
                "staticmethod",
                "attribute",
                "data",
            ],
            py_signature_of,
        );

        assert!(
            !objects
                .iter()
                .any(|object| object.objtype == "class" && object.fullname == "pkg.Widget")
        );
        assert!(
            objects
                .iter()
                .any(|object| object.objtype == "method" && object.fullname == "pkg.Widget.run"),
            "{objects:?}"
        );
    }

    #[test]
    fn scan_domain_objects_does_not_duplicate_qualified_class_module() {
        use super::super::py_domain::py_signature_of;

        let src = ".. py:module:: sphinx.events\n\n.. py:class:: sphinx.events.EventManager\n\n   .. py:method:: add(self, name)\n";
        let objects = scan_domain_objects(
            src,
            "py",
            &["module", "currentmodule"],
            &["currentclass"],
            &["class", "exception"],
            &[
                "function",
                "method",
                "classmethod",
                "staticmethod",
                "attribute",
                "data",
            ],
            py_signature_of,
        );

        assert_eq!(objects[1].fullname, "sphinx.events.EventManager");
        assert_eq!(objects[2].fullname, "sphinx.events.EventManager.add");
    }

    #[test]
    fn scan_domain_objects_preserves_qualified_no_index_entry_class() {
        use super::super::py_domain::py_signature_of;

        let src = "\
.. py:module:: sphinx.ext.inheritance_diagram

.. py:class:: sphinx.ext.inheritance_diagram.InheritanceDiagram
   :no-contents-entry:
   :no-index-entry:
";
        let objects = scan_domain_objects(
            src,
            "py",
            &["module", "currentmodule"],
            &["currentclass"],
            &["class", "exception"],
            &[
                "function",
                "method",
                "classmethod",
                "staticmethod",
                "attribute",
                "data",
            ],
            py_signature_of,
        );
        assert_eq!(
            objects
                .iter()
                .find(|object| object.objtype == "class")
                .map(|object| object.fullname.as_str()),
            Some(
                "sphinx.ext.inheritance_diagram.sphinx.ext.inheritance_diagram.InheritanceDiagram"
            )
        );
    }

    #[test]
    fn scanners_ignore_malformed_and_empty_forms() {
        let labels = scan_labels(
            ".. _:\n.. _missing-colon\n.. _valid:\n\nTitle\n--\n.. _term:\n\nterm\n   definition\n",
        );
        assert!(labels.iter().any(|(name, _)| name == "valid"));
        assert!(labels.iter().any(|(name, _)| name == "term"));

        assert!(scan_glossary_terms(".. glossary::\nnot indented\n").is_empty());
        assert!(scan_rst_domain_objects(".. rst:directive::\n.. rst:role::\n").is_empty());
        assert_eq!(split_phrase("<target>"), ("<target>".to_string(), None));

        let xrefs = scan_xref_roles(
            "bad :ref:`unterminated\n:unknown:role:`skip`\n:rst:dir:`ok`\n:js:func:`f()`\n",
        );
        assert_eq!(xrefs.len(), 2);
        assert_eq!(xrefs[0].domain, "rst");
        assert_eq!(xrefs[1].domain, "js");

        let invalid_index = scan_index_entries(
            ".. index::\n   pair: only-one\n   triple: a; b\n   see: only-one\n",
        );
        assert!(invalid_index.is_empty());

        let objects = scan_domain_objects(
            ".. py:currentmodule::\n.. py:currentclass::\n.. py:unknown:: no\n.. py:function::\n.. py:function:: top()\n",
            "py",
            &["module", "currentmodule"],
            &["currentclass"],
            &["class"],
            &["function"],
            |_, args| (args.to_string(), format!("sig:{args}")),
        );
        assert_eq!(objects.len(), 1);
        assert_eq!(objects[0].fullname, "top()");
    }

    #[test]
    fn scan_xref_roles_and_lean_directives_cover_all_lean4_forms() {
        let src = "\
.. lean:currentnamespace:: Demo

.. code-block:: lean4

   .. lean:def:: ignoredInCode

.. lean:section:: Arithmetic
.. lean:def:: add (x y : Nat) : Nat
.. lean:theorem:: add_zero : add x 0 = x
.. lean:lemma:: add_comm : add x y = add y x
.. lean:example:: ex1
.. lean:inductive:: Color
.. lean:constructor:: Color.red
.. lean:structure:: Point
.. lean:field:: Point.x
.. lean:class:: Semigroup
.. lean:instance:: instSemigroup
.. lean:abbrev:: Count
.. lean:axiom:: ax
.. lean:opaque:: opq
.. lean:notation:: myNot
.. lean:macro:: myMac
.. lean:syntax:: myStx
.. lean:tactic:: myTac
.. lean:attribute:: myAttr
.. lean:def:: hiddenDecl
   :no-index:

.. lean:module:: Demo.Core
.. lean:namespace:: Extra
.. lean:unknown:: skipped
.. lean:no_colons
.. py:function:: ignoredPy()
.. lean:def::
.. lean:def:: explicitNoIndex

   :noindex:
.. lean:currentnamespace:: None
.. lean:def:: topLevelDecl

See :lean:thm:`Demo.add_zero`, :lean:decl:`Demo.Point`, :lean:tactic:`Demo.myTac`, :rust:func:`crate::f`.
";
        let (decls, ns) = scan_lean_domain_declarations("api", src);
        assert_eq!(ns, None);
        assert!(decls.iter().any(|d| d.qualified_name == "Demo.Core" && d.kind == crate::source_docs::DeclarationKind::Module));
        assert!(decls.iter().any(|d| d.qualified_name == "Extra" && d.kind == crate::source_docs::DeclarationKind::Namespace));
        assert!(decls.iter().any(|d| d.qualified_name == "Demo.explicitNoIndex" && d.noindex));
        assert!(decls.iter().any(|d| d.qualified_name == "topLevelDecl" && d.kind == crate::source_docs::DeclarationKind::Definition));
        assert!(decls.iter().any(|d| d.qualified_name == "Demo.add" && d.kind == crate::source_docs::DeclarationKind::Definition));
        assert!(decls.iter().any(|d| d.qualified_name == "Demo.myTac" && d.kind == crate::source_docs::DeclarationKind::Tactic));
        assert!(decls.iter().any(|d| d.qualified_name == "Demo.myStx" && d.kind == crate::source_docs::DeclarationKind::Syntax));
        assert!(decls.iter().any(|d| d.qualified_name == "Demo.myAttr" && d.kind == crate::source_docs::DeclarationKind::Attribute));
        assert!(decls.iter().any(|d| d.qualified_name == "Demo.hiddenDecl" && d.noindex));
        assert!(!decls.iter().any(|d| d.qualified_name.contains("ignoredInCode")));
        assert!(!decls.iter().any(|d| d.qualified_name == "skipped"));

        let xrefs = scan_xref_roles(src);
        assert_eq!(xrefs.len(), 4);
        assert_eq!(xrefs[0].domain, "lean");
        assert_eq!(xrefs[0].reftype, "thm");
        assert_eq!(xrefs[1].reftype, "decl");
        assert_eq!(xrefs[2].reftype, "tactic");
        assert_eq!(xrefs[3].domain, "rust");
    }

    #[test]
    fn scanners_cover_overline_sections_glossary_options_and_rst_aliases() {
        let overline = ".. _over:\n\n   \n=====\nTitle\n=====\n\n.. _bad_glos:\n\n.. note::\n";
        let labels = scan_labels(overline);
        assert!(labels.iter().any(|(n, _)| n == "over"));

        let glossary = ".. glossary::\n\n   .. skipped::\n   empty_def\n\n   valid_term\n      Definition.\n";
        let terms = scan_glossary_terms(glossary);
        assert!(terms.iter().any(|t| t == "valid_term"));

        let rst_objs = scan_rst_domain_objects(
            ".. rst:directive:: mydir\n   :noindex:\n\n.. rst:directive:: bad_dir\n   :alias: :colon\n\n.. rst:directive:: .. not_directive\n",
        );
        assert!(rst_objs.iter().any(|(_, n)| n == "mydir"));

        let opts = scan_program_options(".. program:: None\n\n.. option:: \n.. option:: --flag\n");
        assert!(opts.iter().any(|(p, o, _)| p.is_none() && o == "--flag"));

        let confvals = scan_confval_names(".. confval::\n\n.. confval:: ok\n");
        assert_eq!(confvals, vec!["ok"]);
    }
}
