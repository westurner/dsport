use clap::Args;
use std::path::{Path, PathBuf};

/// Parser-time security and path-resolution options shared by `docutilsrs`
/// native parsers (`.rst` and `.tex`/`.latex`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParserOptions {
    /// Enable file-insertion directives (`.. include::`, `.. literalinclude::`,
    /// `.. raw:: :file:`, `.. csv-table:: :file:`, LaTeX `\input`, `\include`,
    /// `\lstinputlisting`, `\VerbatimInput`, `\verbatiminput`).
    pub file_insertion_enabled: bool,
    /// Enable `.. raw::` directives and `:raw:` (or derived) roles.
    pub raw_enabled: bool,
    /// Optional prefix prepended when an included path starts with `/`.
    pub root_prefix: Option<PathBuf>,
    /// Optional root directory that file inclusions must remain within.
    pub source_root: Option<PathBuf>,
    /// Glob patterns (relative to `source_root`, or absolute) permitting
    /// specific files outside `source_root` such as `../README.md`.
    pub include_outside_srcroot_patterns: Vec<String>,
}

impl Default for ParserOptions {
    fn default() -> Self {
        Self {
            file_insertion_enabled: true,
            raw_enabled: true,
            root_prefix: None,
            source_root: None,
            include_outside_srcroot_patterns: Vec::new(),
        }
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut norm = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !norm.pop() {
                    norm.push(comp);
                }
            }
            other => norm.push(other),
        }
    }
    norm
}

fn path_to_posix(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn relative_posix_path(base: &Path, target: &Path) -> Option<String> {
    let base_comps: Vec<_> = base.components().collect();
    let target_comps: Vec<_> = target.components().collect();
    if base_comps.first() != target_comps.first()
        && matches!(
            (base_comps.first(), target_comps.first()),
            (
                Some(std::path::Component::RootDir | std::path::Component::Prefix(_)),
                _
            ) | (
                _,
                Some(std::path::Component::RootDir | std::path::Component::Prefix(_))
            )
        )
    {
        return None;
    }
    let common = base_comps
        .iter()
        .zip(target_comps.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts: Vec<String> = Vec::new();
    for comp in &base_comps[common..] {
        if matches!(comp, std::path::Component::Normal(_)) {
            parts.push("..".to_string());
        }
    }
    for comp in &target_comps[common..] {
        match comp {
            std::path::Component::Normal(seg) => parts.push(seg.to_string_lossy().into_owned()),
            std::path::Component::ParentDir => parts.push("..".to_string()),
            _ => {}
        }
    }
    Some(parts.join("/"))
}

/// Match a shell/Sphinx-style glob pattern (`*`, `**`, `**/`, `?`, `[!...]`)
/// against a POSIX-normalized path string.
///
/// Wildcard segments (`*`, `**`, `?`, `[...]`) never match `".."` so patterns
/// like `"../**/*.md"` cannot traverse further upward than explicitly stated.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pat_norm = pattern.replace('\\', "/");
    let txt_norm = text.replace('\\', "/");
    if pat_norm.starts_with('/') != txt_norm.starts_with('/') {
        return false;
    }
    let pat_segs: Vec<&str> = pat_norm
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    let txt_segs: Vec<&str> = txt_norm
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    glob_match_segments(&pat_segs, &txt_segs)
}

fn glob_match_segments(pat: &[&str], txt: &[&str]) -> bool {
    if pat.is_empty() {
        return txt.is_empty();
    }
    if pat[0] == "**" {
        if glob_match_segments(&pat[1..], txt) {
            return true;
        }
        return !txt.is_empty() && txt[0] != ".." && glob_match_segments(pat, &txt[1..]);
    }
    if txt.is_empty() {
        return false;
    }
    if pat[0] == ".." {
        return txt[0] == ".." && glob_match_segments(&pat[1..], &txt[1..]);
    }
    if txt[0] == ".." {
        return false;
    }
    let p_chars: Vec<char> = pat[0].chars().collect();
    let t_chars: Vec<char> = txt[0].chars().collect();
    glob_match_segment_chars(&p_chars, &t_chars) && glob_match_segments(&pat[1..], &txt[1..])
}

fn glob_match_segment_chars(pat: &[char], txt: &[char]) -> bool {
    if pat.is_empty() {
        return txt.is_empty();
    }
    match pat[0] {
        '*' => {
            if glob_match_segment_chars(&pat[1..], txt) {
                return true;
            }
            !txt.is_empty() && glob_match_segment_chars(pat, &txt[1..])
        }
        '?' => !txt.is_empty() && glob_match_segment_chars(&pat[1..], &txt[1..]),
        '[' => {
            if txt.is_empty() {
                return false;
            }
            let mut j = 1;
            let negate = j < pat.len() && (pat[j] == '!' || pat[j] == '^');
            if negate {
                j += 1;
            }
            if j < pat.len() && pat[j] == ']' {
                j += 1;
            }
            while j < pat.len() && pat[j] != ']' {
                j += 1;
            }
            if j >= pat.len() {
                return txt[0] == '[' && glob_match_segment_chars(&pat[1..], &txt[1..]);
            }
            let class_start = if negate { 2 } else { 1 };
            let class = &pat[class_start..j];
            let ch = txt[0];
            let mut matched = false;
            let mut k = 0;
            while k < class.len() {
                if k + 2 < class.len() && class[k + 1] == '-' {
                    if ch >= class[k] && ch <= class[k + 2] {
                        matched = true;
                    }
                    k += 3;
                } else {
                    if ch == class[k] {
                        matched = true;
                    }
                    k += 1;
                }
            }
            let ok = if negate { !matched } else { matched };
            ok && glob_match_segment_chars(&pat[j + 1..], &txt[1..])
        }
        c => !txt.is_empty() && txt[0] == c && glob_match_segment_chars(&pat[1..], &txt[1..]),
    }
}

/// Check that `target_path` stays within `source_root`, or matches one of
/// `allow_patterns` (glob patterns relative to `source_root`, or absolute).
/// Symlinks are canonicalized before matching so a symlink inside `source_root`
/// cannot bypass the allowlist.
pub fn check_include_source_root(
    target_path: &Path,
    source_root: &Path,
    allow_patterns: &[String],
) -> Result<(), String> {
    let canon_root = source_root
        .canonicalize()
        .unwrap_or_else(|_| lexical_normalize(source_root));
    let check_path = if target_path.exists() {
        target_path
            .canonicalize()
            .unwrap_or_else(|_| lexical_normalize(target_path))
    } else {
        lexical_normalize(target_path)
    };
    if check_path.starts_with(&canon_root) {
        return Ok(());
    }
    if !allow_patterns.is_empty() {
        let abs_posix = path_to_posix(&check_path);
        let rel_posix = relative_posix_path(&canon_root, &check_path);
        for raw_pat in allow_patterns {
            let trimmed = raw_pat.trim();
            if trimmed.is_empty() {
                continue;
            }
            let normalized_pat = trimmed.replace('\\', "/");
            if Path::new(trimmed).is_absolute() {
                if glob_match(&normalized_pat, &abs_posix) {
                    return Ok(());
                }
            } else if let Some(rel) = &rel_posix {
                let pat = normalized_pat.trim_start_matches("./");
                if glob_match(pat, rel) {
                    return Ok(());
                }
            }
        }
    }
    Err(format!(
        "path {:?} escapes source root {}",
        target_path.display(),
        source_root.display()
    ))
}

fn parse_cli_bool(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "" | "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[derive(Args, Debug, Clone, Default)]
pub struct CommonOptions {
    #[arg(long = "character-level-inline-markup", num_args = 0..=1)]
    pub character_level_inline_markup: Option<String>,

    #[arg(long = "config", num_args = 0..=1)]
    pub config: Option<String>,

    #[arg(long = "date", num_args = 0..=1)]
    pub date: Option<String>,

    #[arg(long = "debug", num_args = 0..=1)]
    pub debug: Option<String>,

    #[arg(long = "error-encoding", num_args = 0..=1)]
    pub error_encoding: Option<String>,

    #[arg(long = "exit-status", num_args = 0..=1)]
    pub exit_status: Option<String>,

    #[arg(long = "file-insertion-enabled", num_args = 0, default_missing_value = "true")]
    pub file_insertion_enabled: Option<String>,

    #[arg(long = "footnote-backlinks", num_args = 0..=1)]
    pub footnote_backlinks: Option<String>,

    #[arg(long = "generator", num_args = 0..=1)]
    pub generator: Option<String>,

    #[arg(long = "halt", num_args = 0..=1)]
    pub halt: Option<String>,

    #[arg(
        long = "include-outside-srcroot-patterns",
        value_name = "GLOB",
        action = clap::ArgAction::Append,
        value_delimiter = ','
    )]
    pub include_outside_srcroot_patterns: Vec<String>,

    #[arg(long = "input-encoding", num_args = 0..=1)]
    pub input_encoding: Option<String>,

    #[arg(long = "language", num_args = 0..=1)]
    pub language: Option<String>,

    #[arg(long = "leave-comments", num_args = 0..=1)]
    pub leave_comments: Option<String>,

    #[arg(long = "leave-footnote-reference-space", num_args = 0..=1)]
    pub leave_footnote_reference_space: Option<String>,

    #[arg(long = "legacy-ids", num_args = 0..=1)]
    pub legacy_ids: Option<String>,

    #[arg(long = "line-length-limit", num_args = 0..=1)]
    pub line_length_limit: Option<String>,

    #[arg(long = "matching-ids", num_args = 0..=1)]
    pub matching_ids: Option<String>,

    #[arg(long = "no-datestamp", num_args = 0..=1)]
    pub no_datestamp: Option<String>,

    #[arg(long = "no-debug", num_args = 0..=1)]
    pub no_debug: Option<String>,

    #[arg(long = "no-doc-info", num_args = 0..=1)]
    pub no_doc_info: Option<String>,

    #[arg(long = "no-doc-title", num_args = 0..=1)]
    pub no_doc_title: Option<String>,

    #[arg(long = "no-file-insertion", num_args = 0, default_missing_value = "true")]
    pub no_file_insertion: Option<String>,

    #[arg(long = "no-footnote-backlinks", num_args = 0..=1)]
    pub no_footnote_backlinks: Option<String>,

    #[arg(long = "no-generator", num_args = 0..=1)]
    pub no_generator: Option<String>,

    #[arg(long = "no-raw", num_args = 0, default_missing_value = "true")]
    pub no_raw: Option<String>,

    #[arg(long = "no-section-numbering", num_args = 0..=1)]
    pub no_section_numbering: Option<String>,

    #[arg(long = "no-section-subtitles", num_args = 0..=1)]
    pub no_section_subtitles: Option<String>,

    #[arg(long = "no-source-link", num_args = 0..=1)]
    pub no_source_link: Option<String>,

    #[arg(long = "no-toc-backlinks", num_args = 0..=1)]
    pub no_toc_backlinks: Option<String>,

    #[arg(long = "no-traceback", num_args = 0..=1)]
    pub no_traceback: Option<String>,

    #[arg(long = "no-validation", num_args = 0..=1)]
    pub no_validation: Option<String>,

    #[arg(long = "output", num_args = 0..=1)]
    pub output: Option<String>,

    #[arg(long = "output-encoding", num_args = 0..=1)]
    pub output_encoding: Option<String>,

    #[arg(long = "output-path", num_args = 0..=1)]
    pub output_path: Option<String>,

    #[arg(long = "pep-base-url", num_args = 0..=1)]
    pub pep_base_url: Option<String>,

    #[arg(long = "pep-file-url-template", num_args = 0..=1)]
    pub pep_file_url_template: Option<String>,

    #[arg(long = "pep-references", num_args = 0..=1)]
    pub pep_references: Option<String>,

    #[arg(long = "raw-enabled", num_args = 0, default_missing_value = "true")]
    pub raw_enabled: Option<String>,

    #[arg(long = "record-dependencies", num_args = 0..=1)]
    pub record_dependencies: Option<String>,

    #[arg(long = "report", num_args = 0..=1)]
    pub report: Option<String>,

    #[arg(long = "rfc-base-url", num_args = 0..=1)]
    pub rfc_base_url: Option<String>,

    #[arg(long = "rfc-references", num_args = 0..=1)]
    pub rfc_references: Option<String>,

    #[arg(long = "root-prefix", num_args = 0..=1)]
    pub root_prefix: Option<String>,

    #[arg(long = "section-numbering", num_args = 0..=1)]
    pub section_numbering: Option<String>,

    #[arg(long = "section-subtitles", num_args = 0..=1)]
    pub section_subtitles: Option<String>,

    #[arg(long = "smart-quotes", num_args = 0..=1)]
    pub smart_quotes: Option<String>,

    #[arg(long = "smartquotes-locales", num_args = 0..=1)]
    pub smartquotes_locales: Option<String>,

    #[arg(long = "source-link", num_args = 0..=1)]
    pub source_link: Option<String>,

    #[arg(long = "source-root", value_name = "DIR", num_args = 0..=1)]
    pub source_root: Option<String>,

    #[arg(long = "source-url", num_args = 0..=1)]
    pub source_url: Option<String>,

    #[arg(long = "strict", num_args = 0..=1)]
    pub strict: Option<String>,

    #[arg(long = "strip-class", num_args = 0..=1)]
    pub strip_class: Option<String>,

    #[arg(long = "strip-comments", num_args = 0..=1)]
    pub strip_comments: Option<String>,

    #[arg(long = "strip-elements-with-class", num_args = 0..=1)]
    pub strip_elements_with_class: Option<String>,

    #[arg(long = "syntax-highlight", num_args = 0..=1)]
    pub syntax_highlight: Option<String>,

    #[arg(long = "tab-width", num_args = 0..=1)]
    pub tab_width: Option<String>,

    #[arg(long = "time", num_args = 0..=1)]
    pub time: Option<String>,

    #[arg(long = "title", num_args = 0..=1)]
    pub title: Option<String>,

    #[arg(long = "toc-entry-backlinks", num_args = 0..=1)]
    pub toc_entry_backlinks: Option<String>,

    #[arg(long = "toc-top-backlinks", num_args = 0..=1)]
    pub toc_top_backlinks: Option<String>,

    #[arg(long = "traceback", num_args = 0..=1)]
    pub traceback: Option<String>,

    #[arg(long = "trim-footnote-reference-space", num_args = 0..=1)]
    pub trim_footnote_reference_space: Option<String>,

    #[arg(long = "validate", num_args = 0..=1)]
    pub validate: Option<String>,

    #[arg(long = "version", num_args = 0..=1)]
    pub version: Option<String>,

    #[arg(long = "warnings", num_args = 0..=1)]
    pub warnings: Option<String>,

    #[arg(long = "word-level-inline-markup", num_args = 0..=1)]
    pub word_level_inline_markup: Option<String>,

    #[arg(short = 'V', num_args = 0..=1)]
    pub version_flag: Option<String>,

    #[arg(short = 'd', num_args = 0..=1)]
    pub d: Option<String>,

    #[arg(short = 'e', num_args = 0..=1)]
    pub e: Option<String>,

    #[arg(short = 'g', num_args = 0..=1)]
    pub g: Option<String>,

    #[arg(short = 'l', num_args = 0..=1)]
    pub l: Option<String>,

    #[arg(short = 'r', num_args = 0..=1)]
    pub r: Option<String>,

    #[arg(short = 's', num_args = 0..=1)]
    pub s: Option<String>,

    #[arg(short = 't', num_args = 0..=1)]
    pub t: Option<String>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct LatexOptions {
    #[arg(long = "attribution", num_args = 0..=1)]
    pub attribution: Option<String>,

    #[arg(long = "compound-enumerators", num_args = 0..=1)]
    pub compound_enumerators: Option<String>,

    #[arg(long = "documentclass", num_args = 0..=1)]
    pub documentclass: Option<String>,

    #[arg(long = "documentoptions", num_args = 0..=1)]
    pub documentoptions: Option<String>,

    #[arg(long = "docutils-footnotes", num_args = 0..=1)]
    pub docutils_footnotes: Option<String>,

    #[arg(long = "embed-stylesheet", num_args = 0..=1)]
    pub embed_stylesheet: Option<String>,

    #[arg(long = "figure-citations", num_args = 0..=1)]
    pub figure_citations: Option<String>,

    #[arg(long = "font-encoding", num_args = 0..=1)]
    pub font_encoding: Option<String>,

    #[arg(long = "footnote-references", num_args = 0..=1)]
    pub footnote_references: Option<String>,

    #[arg(long = "graphicx-option", num_args = 0..=1)]
    pub graphicx_option: Option<String>,

    #[arg(long = "hyperlink-color", num_args = 0..=1)]
    pub hyperlink_color: Option<String>,

    #[arg(long = "hyperref-options", num_args = 0..=1)]
    pub hyperref_options: Option<String>,

    #[arg(long = "latex-footnotes", num_args = 0..=1)]
    pub latex_footnotes: Option<String>,

    #[arg(long = "latex-preamble", num_args = 0..=1)]
    pub latex_preamble: Option<String>,

    #[arg(long = "legacy-class-functions", num_args = 0..=1)]
    pub legacy_class_functions: Option<String>,

    #[arg(long = "legacy-column-widths", num_args = 0..=1)]
    pub legacy_column_widths: Option<String>,

    #[arg(long = "link-stylesheet", num_args = 0..=1)]
    pub link_stylesheet: Option<String>,

    #[arg(long = "literal-block-env", num_args = 0..=1)]
    pub literal_block_env: Option<String>,

    #[arg(long = "new-class-functions", num_args = 0..=1)]
    pub new_class_functions: Option<String>,

    #[arg(long = "new-column-widths", num_args = 0..=1)]
    pub new_column_widths: Option<String>,

    #[arg(long = "no-compound-enumerators", num_args = 0..=1)]
    pub no_compound_enumerators: Option<String>,

    #[arg(long = "no-section-prefix-for-enumerators", num_args = 0..=1)]
    pub no_section_prefix_for_enumerators: Option<String>,

    #[arg(long = "reference-label", num_args = 0..=1)]
    pub reference_label: Option<String>,

    #[arg(long = "section-enumerator-separator", num_args = 0..=1)]
    pub section_enumerator_separator: Option<String>,

    #[arg(long = "section-prefix-for-enumerators", num_args = 0..=1)]
    pub section_prefix_for_enumerators: Option<String>,

    #[arg(long = "stylesheet", num_args = 0..=1)]
    pub stylesheet: Option<String>,

    #[arg(long = "stylesheet-dirs", num_args = 0..=1)]
    pub stylesheet_dirs: Option<String>,

    #[arg(long = "stylesheet-path", num_args = 0..=1)]
    pub stylesheet_path: Option<String>,

    #[arg(long = "table-style", num_args = 0..=1)]
    pub table_style: Option<String>,

    #[arg(long = "template", num_args = 0..=1)]
    pub template: Option<String>,

    #[arg(long = "topic-abstract", num_args = 0..=1)]
    pub topic_abstract: Option<String>,

    #[arg(long = "use-bibtex", num_args = 0..=1)]
    pub use_bibtex: Option<String>,

    #[arg(long = "use-docutils-docinfo", num_args = 0..=1)]
    pub use_docutils_docinfo: Option<String>,

    #[arg(long = "use-docutils-toc", num_args = 0..=1)]
    pub use_docutils_toc: Option<String>,

    #[arg(long = "use-latex-abstract", num_args = 0..=1)]
    pub use_latex_abstract: Option<String>,

    #[arg(long = "use-latex-citations", num_args = 0..=1)]
    pub use_latex_citations: Option<String>,

    #[arg(long = "use-latex-docinfo", num_args = 0..=1)]
    pub use_latex_docinfo: Option<String>,

    #[arg(long = "use-latex-toc", num_args = 0..=1)]
    pub use_latex_toc: Option<String>,

    #[arg(long = "use-part-section", num_args = 0..=1)]
    pub use_part_section: Option<String>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct ManOptions {
    #[arg(long = "macro-references", num_args = 0..=1)]
    pub macro_references: Option<String>,

    #[arg(long = "text-references", num_args = 0..=1)]
    pub text_references: Option<String>,

    /// Optional command/page name used in `.TH <TITLE> <SECTION>`.
    #[arg(skip)]
    pub title: Option<String>,

    /// Optional section string used in `.TH <TITLE> <SECTION>` (defaults to `"1"`).
    #[arg(skip)]
    pub section: Option<String>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct Html5Options {
    /// Render upstream Docutils-specific HTML5 markup.
    #[arg(skip)]
    pub docutils_compat: bool,

    /// Use Sphinx-specific HTML5 markup for inline literals and links.
    #[arg(skip)]
    pub sphinx_compat: bool,

    #[arg(skip)]
    pub add_external_link_class: bool,

    #[arg(skip)]
    pub epub_compat: bool,

    #[arg(skip)]
    pub highlight_object_signatures: bool,

    #[arg(skip)]
    pub suppress_system_messages: bool,

    #[arg(long = "attribution", num_args = 0..=1)]
    pub attribution: Option<String>,

    #[arg(long = "cloak-email-addresses", num_args = 0..=1)]
    pub cloak_email_addresses: Option<String>,

    #[arg(long = "compact-field-lists", num_args = 0..=1)]
    pub compact_field_lists: Option<String>,

    #[arg(long = "compact-lists", num_args = 0..=1)]
    pub compact_lists: Option<String>,

    #[arg(long = "embed-stylesheet", num_args = 0..=1)]
    pub embed_stylesheet: Option<String>,

    #[arg(long = "footnote-references", num_args = 0..=1)]
    pub footnote_references: Option<String>,

    #[arg(long = "image-loading", num_args = 0..=1)]
    pub image_loading: Option<String>,

    #[arg(long = "initial-header-level", num_args = 0..=1)]
    pub initial_header_level: Option<String>,

    #[arg(long = "link-stylesheet", num_args = 0..=1)]
    pub link_stylesheet: Option<String>,

    #[arg(long = "math-output", num_args = 0..=1)]
    pub math_output: Option<String>,

    #[arg(long = "no-compact-field-lists", num_args = 0..=1)]
    pub no_compact_field_lists: Option<String>,

    #[arg(long = "no-compact-lists", num_args = 0..=1)]
    pub no_compact_lists: Option<String>,

    #[arg(long = "no-section-self-link", num_args = 0..=1)]
    pub no_section_self_link: Option<String>,

    #[arg(long = "no-xml-declaration", num_args = 0..=1)]
    pub no_xml_declaration: Option<String>,

    #[arg(long = "section-self-link", num_args = 0..=1)]
    pub section_self_link: Option<String>,

    #[arg(long = "stylesheet", num_args = 0..=1)]
    pub stylesheet: Option<String>,

    #[arg(long = "stylesheet-dirs", num_args = 0..=1)]
    pub stylesheet_dirs: Option<String>,

    #[arg(long = "stylesheet-path", num_args = 0..=1)]
    pub stylesheet_path: Option<String>,

    #[arg(long = "table-style", num_args = 0..=1)]
    pub table_style: Option<String>,

    #[arg(long = "template", num_args = 0..=1)]
    pub template: Option<String>,

    #[arg(long = "xml-declaration", num_args = 0..=1)]
    pub xml_declaration: Option<String>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct PseudoXmlOptions {
    #[arg(long = "detailed", num_args = 0..=1)]
    pub detailed: Option<String>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct OdtOptions {
    #[arg(long = "add-syntax-highlighting", num_args = 0..=1)]
    pub add_syntax_highlighting: Option<String>,

    #[arg(long = "cloak-email-addresses", num_args = 0..=1)]
    pub cloak_email_addresses: Option<String>,

    #[arg(long = "create-links", num_args = 0..=1)]
    pub create_links: Option<String>,

    #[arg(long = "create-sections", num_args = 0..=1)]
    pub create_sections: Option<String>,

    #[arg(long = "custom-odt-footer", num_args = 0..=1)]
    pub custom_odt_footer: Option<String>,

    #[arg(long = "custom-odt-header", num_args = 0..=1)]
    pub custom_odt_header: Option<String>,

    #[arg(long = "endnotes-end-doc", num_args = 0..=1)]
    pub endnotes_end_doc: Option<String>,

    #[arg(long = "generate-list-toc", num_args = 0..=1)]
    pub generate_list_toc: Option<String>,

    #[arg(long = "generate-oowriter-toc", num_args = 0..=1)]
    pub generate_oowriter_toc: Option<String>,

    #[arg(long = "no-cloak-email-addresses", num_args = 0..=1)]
    pub no_cloak_email_addresses: Option<String>,

    #[arg(long = "no-endnotes-end-doc", num_args = 0..=1)]
    pub no_endnotes_end_doc: Option<String>,

    #[arg(long = "no-links", num_args = 0..=1)]
    pub no_links: Option<String>,

    #[arg(long = "no-sections", num_args = 0..=1)]
    pub no_sections: Option<String>,

    #[arg(long = "no-syntax-highlighting", num_args = 0..=1)]
    pub no_syntax_highlighting: Option<String>,

    #[arg(long = "odf-config-file", num_args = 0..=1)]
    pub odf_config_file: Option<String>,

    #[arg(long = "stylesheet", num_args = 0..=1)]
    pub stylesheet: Option<String>,

    #[arg(long = "table-border-thickness", num_args = 0..=1)]
    pub table_border_thickness: Option<String>,
}

impl CommonOptions {
    /// Resolve whether file insertion is enabled from `--no-file-insertion`
    /// and `--file-insertion-enabled` (defaults to `true`).
    pub fn file_insertion_is_enabled(&self) -> bool {
        if self
            .no_file_insertion
            .as_deref()
            .and_then(parse_cli_bool)
            == Some(true)
        {
            return false;
        }
        if let Some(enabled) = self
            .file_insertion_enabled
            .as_deref()
            .and_then(parse_cli_bool)
        {
            return enabled;
        }
        true
    }

    /// Resolve whether `.. raw::` directives and `:raw:` roles are enabled
    /// from `--no-raw` and `--raw-enabled` (defaults to `true`).
    pub fn raw_is_enabled(&self) -> bool {
        if self.no_raw.as_deref().and_then(parse_cli_bool) == Some(true) {
            return false;
        }
        if let Some(enabled) = self.raw_enabled.as_deref().and_then(parse_cli_bool) {
            return enabled;
        }
        true
    }

    /// Convert [`CommonOptions`] into [`ParserOptions`].
    pub fn parser_options(&self) -> ParserOptions {
        ParserOptions {
            file_insertion_enabled: self.file_insertion_is_enabled(),
            raw_enabled: self.raw_is_enabled(),
            root_prefix: self
                .root_prefix
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            source_root: self
                .source_root
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            include_outside_srcroot_patterns: self
                .include_outside_srcroot_patterns
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_options_resolve_file_insertion_and_raw_flags() {
        let mut opts = CommonOptions::default();
        assert!(opts.file_insertion_is_enabled());
        assert!(opts.raw_is_enabled());

        opts.file_insertion_enabled = Some("off".into());
        opts.raw_enabled = Some("false".into());
        assert!(!opts.file_insertion_is_enabled());
        assert!(!opts.raw_is_enabled());

        let no_flags = CommonOptions {
            no_file_insertion: Some(String::new()),
            no_raw: Some("1".into()),
            root_prefix: Some("/sandbox".into()),
            source_root: Some("/sandbox/docs".into()),
            include_outside_srcroot_patterns: vec![" ../README.md ".into(), "".into()],
            ..CommonOptions::default()
        };
        let parsed = no_flags.parser_options();
        assert!(!parsed.file_insertion_enabled);
        assert!(!parsed.raw_enabled);
        assert_eq!(parsed.root_prefix, Some(PathBuf::from("/sandbox")));
        assert_eq!(parsed.source_root, Some(PathBuf::from("/sandbox/docs")));
        assert_eq!(
            parsed.include_outside_srcroot_patterns,
            vec!["../README.md".to_string()]
        );

        let invalid_flags = CommonOptions {
            file_insertion_enabled: Some("unknown".into()),
            raw_enabled: Some("unknown".into()),
            ..CommonOptions::default()
        };
        assert!(invalid_flags.file_insertion_is_enabled());
        assert!(invalid_flags.raw_is_enabled());

        use clap::Parser as _;
        #[derive(clap::Parser)]
        struct TestCli {
            #[command(flatten)]
            common: CommonOptions,
        }
        let cli = TestCli::try_parse_from([
            "rst2html5-rs",
            "--source-root",
            "/proj/docs",
            "--include-outside-srcroot-patterns",
            "../README.md,../*.rst",
            "--include-outside-srcroot-patterns",
            "../CHANGELOG.md",
        ])
        .unwrap();
        let cli_parsed = cli.common.parser_options();
        assert_eq!(cli_parsed.source_root, Some(PathBuf::from("/proj/docs")));
        assert_eq!(
            cli_parsed.include_outside_srcroot_patterns,
            vec!["../README.md", "../*.rst", "../CHANGELOG.md"]
        );
    }

    #[test]
    fn glob_match_covers_wildcards_double_star_question_and_char_classes() {
        assert!(glob_match("../README.md", "../README.md"));
        assert!(!glob_match("../README.md", "../OTHER.md"));
        assert!(!glob_match("../README.md", "../../README.md"));
        assert!(glob_match("../*.md", "../README.md"));
        assert!(!glob_match("../*.md", "../sub/README.md"));
        assert!(glob_match("../**/*.md", "../README.md"));
        assert!(glob_match("../**/*.md", "../a/b/guide.md"));
        assert!(!glob_match("../**/*.md", "../../README.md"));
        assert!(!glob_match("**/README.md", "../README.md"));
        assert!(glob_match("../**/README.md", "../README.md"));
        assert!(glob_match("**/README.md", "README.md"));
        assert!(glob_match("../**", "../a/b.txt"));
        assert!(!glob_match("../README.md", "README.md"));
        assert!(!glob_match("**/file", ""));
        assert!(!glob_match("/abs/path", "abs/path"));
        assert!(!glob_match("../README.md", "../"));
        assert!(glob_match("../doc?.md", "../doc1.md"));
        assert!(!glob_match("../doc?.md", "../doc/.md"));
        assert!(glob_match("../doc[1-3].md", "../doc2.md"));
        assert!(!glob_match("../doc[1-3].md", "../doc9.md"));
        assert!(glob_match("../doc[!0-9].md", "../doca.md"));
        assert!(!glob_match("../doc[!0-9].md", "../doc5.md"));
        assert!(!glob_match("../doc[!a].md", "../doc/"));
        assert!(glob_match("../[]a].md", "../].md"));
        assert!(glob_match("[", "["));
        assert!(!glob_match("[", "x"));
        assert!(glob_match("[abc]", "b"));
        assert!(!glob_match("[c-e]", "a"));
        assert!(glob_match("../unterminated[a.md", "../unterminated[a.md"));
    }

    #[test]
    fn relative_path_helpers_handle_leading_parents_and_root_mismatches() {
        assert_eq!(
            lexical_normalize(Path::new("../outside.md")),
            PathBuf::from("../outside.md")
        );
        assert_eq!(
            relative_posix_path(Path::new("/docs"), Path::new("../README.md")),
            None
        );
        assert_eq!(
            relative_posix_path(Path::new("../docs"), Path::new("../../README.md")),
            Some("../../README.md".into())
        );

        let id = std::process::id();
        let missing_root =
            PathBuf::from(format!("../docutilsrs_missing_root_{id}/docs"));
        let missing_child = missing_root.join("child.rst");
        assert!(check_include_source_root(&missing_child, &missing_root, &[]).is_ok());

        let absolute_root = std::env::temp_dir().join(format!("docutilsrs_missing_cli_root_{id}"));
        let relative_target = PathBuf::from(format!(
            "../docutilsrs_missing_cli_target_{id}.rst"
        ));
        let patterns = vec!["../*.rst".to_string()];
        assert!(
            check_include_source_root(&relative_target, &absolute_root, &patterns).is_err()
        );
    }

    #[test]
    fn check_include_source_root_handles_inside_allow_globs_missing_and_symlinks() {
        let tmp = std::env::temp_dir().join(format!("docutilsrs_allow_glob_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = tmp.join("docs");
        let sub = root.join("sub");
        let outside = tmp.join("outside");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let inside_file = sub.join("page.md");
        let readme = tmp.join("README.md");
        let secret = outside.join("secret.md");
        std::fs::write(&inside_file, "inside").unwrap();
        std::fs::write(&readme, "readme").unwrap();
        std::fs::write(&secret, "secret").unwrap();

        // Inside source_root is always allowed without patterns.
        assert!(check_include_source_root(&inside_file, &root, &[]).is_ok());

        // Outside source_root is rejected without matching patterns (and empty patterns are ignored).
        assert!(check_include_source_root(&readme, &root, &["".into(), "  ".into()]).is_err());

        // Relative glob allowlist permits ../README.md while still rejecting ../outside/secret.md.
        let patterns = vec!["./../README.md".to_string()];
        assert!(check_include_source_root(&readme, &root, &patterns).is_ok());
        assert!(check_include_source_root(&secret, &root, &patterns).is_err());

        // Non-existent path outside source_root uses lexical normalization.
        let missing_allowed = root.join("../CHANGELOG.md");
        assert!(
            check_include_source_root(&missing_allowed, &root, &["../*.md".to_string()]).is_ok()
        );
        assert!(
            check_include_source_root(&root.join("../../etc/passwd"), &root, &["../*.md".into()])
                .is_err()
        );

        // Absolute glob pattern matches canonical absolute path.
        let abs_pat = format!("{}/README.md", tmp.canonicalize().unwrap().display());
        assert!(check_include_source_root(&readme, &root, &[abs_pat]).is_ok());
        let abs_miss = format!("{}/missing.md", tmp.canonicalize().unwrap().display());
        assert!(check_include_source_root(&readme, &root, &[abs_miss]).is_err());

        // Symlink inside docs/ pointing to secret outside docs/ must canonicalize before matching.
        #[cfg(unix)]
        {
            let link = root.join("evil.md");
            std::os::unix::fs::symlink(&secret, &link).unwrap();
            assert!(check_include_source_root(&link, &root, &patterns).is_err());
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
