//! `sphinxdocrs::search` — Rust port of the search-index core of
//! `sphinx.search.IndexBuilder`.
//!
//! Produces a `searchindex.js` file with the same top-level schema Sphinx
//! emits (`docnames`, `filenames`, `titles`, `terms`, `titleterms`,
//! `alltitles`, `objects`, `objtypes`, `objnames`, `indexentries`,
//! `envversion`), wrapped in the `Search.setIndex(...)` call the JS runtime
//! expects.
//!
//! ## What is ported
//!
//! | upstream symbol | Rust target | notes |
//! |-----------------|-------------|-------|
//! | `IndexBuilder.feed` | [`SearchIndex::feed`] | collect body + title words |
//! | `IndexBuilder.get_terms` | term int/list encoding | single doc → int, many → sorted list |
//! | `IndexBuilder.freeze` | [`SearchIndex::to_json`] | assemble the final object |
//! | `_word_re = \w+` | [`split_words`] | word tokeniser |
//! | `word_filter` | [`SearchIndex::is_indexable`] | drop digits + stopwords |
//! | `SearchEnglish.stem` | [`crate::stemmer::stem`] | Porter2, behind the `search-stemming` feature |
//!
//! ## Accepted deviations
//!
//! - `objects` (**H3d**) is populated from every registered domain's
//!   `get_objects()` via [`SearchIndex::set_objects`], encoded the same
//!   way as upstream's `IndexBuilder.get_objects` (`prefix -> [[docindex,
//!   typeindex, priority, shortanchor, name], ...]`), except every entry
//!   is treated as default priority (`0`) since [`ObjectEntry`] doesn't
//!   carry `sphinx.domains.Domain.get_objects()`'s per-object priority,
//!   and the human-readable type name shown in `objnames` is just the
//!   raw `objtype` string rather than a localized display name.
//! - `indexentries` (**H5e** input) is populated from `.. index::`
//!   scans via [`SearchIndex::set_index_entries`]; entries aren't
//!   attached to a real in-page anchor id (`entry_id` is a synthetic
//!   `"index-N"` per document), matching the page-level granularity
//!   the label/toctree scanners already use.
//! - Only the English stemmer exists; other `search_language` values index the
//!   lowercased surface form. Building without the `search-stemming` feature
//!   does the same, and then term keys differ from Python for inflected words.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use docutilsrs::doctree::{Doctree, NodeId, NodeKind};

use crate::domains::{IndexEntry, ObjectEntry, SourceObjectEntry};

/// The `envversion` block Sphinx writes.  Values track the on-disk format
/// version of each environment component; consumers only check `sphinx`.
const ENV_VERSION_SPHINX: i64 = 66;

/// Minimal English stopword set (matches `sphinx.search._stopwords.en`).
/// Words containing apostrophes are omitted because the `\w+` tokeniser
/// never produces them.
const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "above",
    "after",
    "again",
    "against",
    "all",
    "am",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
    "be",
    "because",
    "been",
    "before",
    "being",
    "below",
    "between",
    "both",
    "but",
    "by",
    "cannot",
    "could",
    "did",
    "do",
    "does",
    "doing",
    "down",
    "during",
    "each",
    "few",
    "for",
    "from",
    "further",
    "had",
    "has",
    "have",
    "having",
    "he",
    "her",
    "here",
    "hers",
    "herself",
    "him",
    "himself",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "itself",
    "me",
    "more",
    "most",
    "my",
    "myself",
    "no",
    "nor",
    "not",
    "of",
    "off",
    "on",
    "once",
    "only",
    "or",
    "other",
    "ought",
    "our",
    "ours",
    "ourselves",
    "out",
    "over",
    "own",
    "same",
    "she",
    "should",
    "so",
    "some",
    "such",
    "than",
    "that",
    "the",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "through",
    "to",
    "too",
    "under",
    "until",
    "up",
    "very",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "whom",
    "why",
    "with",
    "would",
    "you",
    "your",
    "yours",
    "yourself",
    "yourselves",
];

/// Tokenise `text` into `\w+` words (Unicode word characters), preserving
/// source casing for Sphinx's post-stemming fallback behavior.
///
/// Mirrors Sphinx's `_word_re = re.compile(r'\w+')` split, lowercased.
pub fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            cur.push(ch);
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Per-document word data collected from a doctree.
struct WordStore {
    /// The document's main title (first `Title` in document order).
    title: String,
    /// Lowercased words found in any title/section heading.
    title_words: Vec<String>,
    /// Lowercased words found in the document body (outside titles).
    body_words: Vec<String>,
    /// Section titles and their containing section IDs (for `alltitles`).
    all_titles: Vec<(String, Option<String>)>,
}

/// Return `true` when `id` is a descendant of any `Title` node.
fn under_title(tree: &Doctree, id: NodeId) -> bool {
    let mut cur = tree.node(id).parent;
    while let Some(p) = cur {
        if matches!(tree.node(p).kind, NodeKind::Title | NodeKind::Caption) {
            return true;
        }
        cur = tree.node(p).parent;
    }
    false
}

fn under_system_message(tree: &Doctree, id: NodeId) -> bool {
    let mut cur = tree.node(id).parent;
    while let Some(parent) = cur {
        if matches!(tree.node(parent).kind, NodeKind::SystemMessage { .. }) {
            return true;
        }
        cur = tree.node(parent).parent;
    }
    false
}

fn title_anchor(tree: &Doctree, id: NodeId) -> Option<String> {
    let parent = tree.node(id).parent?;
    let NodeKind::Section { ids, .. } = &tree.node(parent).kind else {
        return None;
    };
    ids.split_whitespace().next().map(str::to_owned)
}

/// Collect the full text under a node (all descendant `Text` nodes joined).
fn node_text(tree: &Doctree, id: NodeId) -> String {
    let mut out = String::new();
    fn walk(tree: &Doctree, id: NodeId, out: &mut String) {
        if let NodeKind::Text(s) = &tree.node(id).kind {
            out.push_str(s);
        }
        for &c in &tree.node(id).children {
            walk(tree, c, out);
        }
    }
    walk(tree, id, &mut out);
    out
}

fn sort_json_keys(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(object) => {
            let mut entries: Vec<_> = object.into_iter().collect();
            entries.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
            serde_json::Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, sort_json_keys(value)))
                    .collect(),
            )
        }
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.into_iter().map(sort_json_keys).collect())
        }
        value => value,
    }
}

/// Walk a doctree and gather the words that feed the search index.
fn collect_words(tree: &Doctree) -> WordStore {
    let mut title = String::new();
    let mut title_words = Vec::new();
    let mut body_words = Vec::new();
    let mut all_titles = Vec::new();

    for id in 0..tree.nodes_len() {
        match &tree.node(id).kind {
            NodeKind::Title => {
                let t = node_text(tree, id).trim().to_owned();
                if !t.is_empty() {
                    let is_document_title = title.is_empty();
                    if is_document_title {
                        title = t.clone();
                    }
                    all_titles.push((
                        t.clone(),
                        if is_document_title {
                            None
                        } else {
                            title_anchor(tree, id)
                        },
                    ));
                    title_words.extend(split_words(&t));
                }
            }
            NodeKind::Caption => {
                let caption = node_text(tree, id).trim().to_owned();
                if !caption.is_empty() {
                    all_titles.push((caption.clone(), None));
                    title_words.extend(split_words(&caption));
                }
            }
            NodeKind::VersionModified { kind, version } => {
                body_words.extend(split_words(kind));
                body_words.extend(split_words("version"));
                body_words.extend(split_words(version));
                if *kind == "deprecated" {
                    body_words.extend(split_words("since"));
                }
            }
            NodeKind::Text(s) if !under_title(tree, id) && !under_system_message(tree, id) => {
                body_words.extend(split_words(s));
            }
            _ => {}
        }
    }

    WordStore {
        title,
        title_words,
        body_words,
        all_titles,
    }
}

/// Accumulating search-index builder.
#[derive(Default)]
pub struct SearchIndex {
    /// docname → title text.
    titles: BTreeMap<String, String>,
    /// docname → source filename (`{docname}.rst`).
    filenames: BTreeMap<String, String>,
    /// body term → set of docnames.
    mapping: BTreeMap<String, BTreeSet<String>>,
    /// title term → set of docnames.
    title_mapping: BTreeMap<String, BTreeSet<String>>,
    /// title text → set of docnames (for `alltitles`).
    all_titles: BTreeMap<String, BTreeSet<(String, Option<String>)>>,
    /// `(domain, ObjectEntry)` pairs from every registered domain
    /// (**H3d** — see [`SearchIndex::set_objects`]).
    objects: Vec<(String, ObjectEntry)>,
    /// Rich Rust/Lean declaration metadata for source-aware search clients.
    source_objects: Vec<SourceObjectEntry>,
    /// docname → `.. index::` entries (**H5e** input).
    index_entries: BTreeMap<String, Vec<IndexEntry>>,
    /// Stemmer for the configured `search_language`.
    #[cfg(feature = "search-stemming")]
    stemmer: crate::stemmer::Stemmer,
}

impl SearchIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build an index for a specific `search_language`.
    ///
    /// Mirrors `html_search_language` / `search_language` selecting a
    /// `SearchLanguage` subclass in `sphinx.search`.
    #[cfg(feature = "search-stemming")]
    pub fn with_language(language: &str) -> Self {
        Self {
            stemmer: crate::stemmer::Stemmer::new(language),
            ..Self::default()
        }
    }

    /// Build an index for a specific `search_language` without stemming
    /// support compiled in. The argument is accepted so callers need no
    /// `cfg` of their own; only the tokeniser differs.
    #[cfg(not(feature = "search-stemming"))]
    pub fn with_language(_language: &str) -> Self {
        Self::default()
    }

    /// Pin specific words to the stem Python produces.
    ///
    /// Surfaces the `search_stemming_overrides` configuration value, letting a
    /// project reach exact parity when `rust_stemmers` and `snowballstemmer`
    /// disagree on a word.
    #[cfg(feature = "search-stemming")]
    pub fn with_stemming_overrides(mut self, overrides: crate::stemmer::ParityOverrides) -> Self {
        self.stemmer =
            crate::stemmer::Stemmer::new(self.stemmer.language()).with_overrides(overrides);
        self
    }

    /// Return `true` when a word should be indexed: not purely numeric and
    /// not a stopword.  Mirrors `SearchLanguage.word_filter`.
    fn is_indexable(word: &str) -> bool {
        if word.is_empty() {
            return false;
        }
        if word.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        !STOPWORDS.contains(&word)
    }

    /// Stem a word for use as a term key.
    ///
    /// Mirrors the memoised `stem()` closure in `IndexBuilder.feed`, which is
    /// `self.lang.stem(word).lower()`.
    #[cfg(feature = "search-stemming")]
    fn stem(&self, word: &str) -> String {
        self.stemmer.stem(word)
    }

    /// Identity stem used when the `search-stemming` feature is disabled.
    #[cfg(not(feature = "search-stemming"))]
    fn stem(&self, word: &str) -> String {
        word.to_lowercase()
    }

    /// Feed one parsed document into the index.
    ///
    /// `docname` is the relative name (no extension); `tree` is its parsed
    /// doctree.
    pub fn feed(&mut self, docname: &str, tree: &Doctree) {
        self.feed_with_filename(docname, &format!("{docname}.rst"), tree);
    }

    fn feed_with_filename(&mut self, docname: &str, filename: &str, tree: &Doctree) {
        let ws = collect_words(tree);
        self.titles.insert(docname.to_owned(), ws.title.clone());
        self.filenames
            .insert(docname.to_owned(), filename.to_owned());

        for word in &ws.title_words {
            // Index the stemmed form, falling back to the surface form: the
            // stemmer must not drop words from the index.
            let stemmed = self.stem(word);
            let key = if Self::is_indexable(&stemmed) {
                stemmed
            } else if Self::is_indexable(word) {
                word.clone()
            } else {
                continue;
            };
            self.title_mapping
                .entry(key)
                .or_default()
                .insert(docname.to_owned());
        }
        for word in &ws.body_words {
            let stemmed = self.stem(word);
            let key = if !Self::is_indexable(&stemmed) && Self::is_indexable(word) {
                word.clone()
            } else {
                stemmed
            };
            if !Self::is_indexable(&key) {
                continue;
            }
            // Skip body words already indexed as title words for this doc
            // (matches upstream `already_indexed` behaviour).
            if self
                .title_mapping
                .get(&key)
                .is_some_and(|s| s.contains(docname))
            {
                continue;
            }
            self.mapping
                .entry(key)
                .or_default()
                .insert(docname.to_owned());
        }
        for (t, anchor) in &ws.all_titles {
            self.all_titles
                .entry(t.clone())
                .or_default()
                .insert((docname.to_owned(), anchor.clone()));
        }
    }

    /// Register every domain-registered object for `objects`/`objtypes`/
    /// `objnames` population (**H3d**).
    ///
    /// `objects` is `(domain_name, ObjectEntry)` pairs, typically
    /// `env.domain_objects()`.
    pub fn set_objects(&mut self, objects: Vec<(String, ObjectEntry)>) {
        self.objects = objects;
    }

    /// Register source declarations with their canonical names, aliases,
    /// documentation, and source locations (**H14f**).
    pub fn set_source_objects(&mut self, objects: Vec<SourceObjectEntry>) {
        self.source_objects = objects;
    }

    /// Register `.. index::` entries recovered per document (**H5e**
    /// input), typically `env.indexentries.clone()`.
    pub fn set_index_entries(&mut self, index_entries: BTreeMap<String, Vec<IndexEntry>>) {
        self.index_entries = index_entries;
    }

    /// Encode `self.objects` into `(objects, objtypes, objnames)`,
    /// matching `IndexBuilder.get_objects`'s schema:
    /// `objects: {prefix: [[docindex, typeindex, priority, shortanchor, name], ...]}`,
    /// `objtypes: {typeindex: "domain:objtype"}`,
    /// `objnames: {typeindex: [domain, objtype, human_readable_name]}`.
    fn encode_objects(
        &self,
        fn2index: &BTreeMap<String, usize>,
    ) -> (serde_json::Value, serde_json::Value, serde_json::Value) {
        let mut all_objects = self.objects.clone();
        for source in &self.source_objects {
            all_objects.push((
                source.domain.clone(),
                ObjectEntry {
                    obj_type: source.kind.as_str().to_string(),
                    name: source.canonical_name.clone(),
                    docname: source.docname.clone(),
                    anchor: source.anchor.clone(),
                },
            ));
            for alias in &source.aliases {
                all_objects.push((
                    source.domain.clone(),
                    ObjectEntry {
                        obj_type: source.kind.as_str().to_string(),
                        name: alias.clone(),
                        docname: source.docname.clone(),
                        anchor: source.anchor.clone(),
                    },
                ));
            }
        }
        let mut sorted = all_objects;
        sorted.sort_by(|a, b| (&a.0, &a.1.name).cmp(&(&b.0, &b.1.name)));

        let mut otypes: BTreeMap<(String, String), usize> = BTreeMap::new();
        let mut onames: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
        let mut rv: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();

        for (domain, entry) in &sorted {
            let Some(&docindex) = fn2index.get(&entry.docname) else {
                continue;
            };
            let separator = if domain == "rust" { "::" } else { "." };
            let (prefix, name) = match entry.name.rfind(separator) {
                Some(pos) => (
                    entry.name[..pos].to_string(),
                    entry.name[pos + separator.len()..].to_string(),
                ),
                None => (String::new(), entry.name.clone()),
            };
            let key = (domain.clone(), entry.obj_type.clone());
            let typeindex = *otypes.entry(key.clone()).or_insert_with(|| {
                let idx = onames.len();
                onames.insert(
                    idx,
                    (
                        domain.clone(),
                        entry.obj_type.clone(),
                        entry.obj_type.clone(),
                    ),
                );
                idx
            });
            let shortanchor = if entry.anchor == entry.name {
                String::new()
            } else if entry.anchor == format!("{}-{}", entry.obj_type, entry.name) {
                "-".to_string()
            } else {
                entry.anchor.clone()
            };
            rv.entry(prefix).or_default().push(serde_json::json!([
                docindex,
                typeindex,
                0,
                shortanchor,
                name
            ]));
        }

        let objects = serde_json::Value::Object(
            rv.into_iter()
                .map(|(k, v)| (k, serde_json::Value::Array(v)))
                .collect(),
        );
        let objtypes = serde_json::Value::Object(
            otypes
                .iter()
                .map(|((domain, ty), idx)| {
                    (idx.to_string(), serde_json::json!(format!("{domain}:{ty}")))
                })
                .collect(),
        );
        let objnames = serde_json::Value::Object(
            onames
                .iter()
                .map(|(idx, (domain, ty, human))| {
                    (idx.to_string(), serde_json::json!([domain, ty, human]))
                })
                .collect(),
        );
        (objects, objtypes, objnames)
    }

    /// Encode `self.index_entries` into `entry.lower() -> [[docindex,
    /// entry_id, main], ...]`, matching `IndexBuilder.freeze`'s
    /// `index_entries` key.
    fn encode_index_entries(&self, fn2index: &BTreeMap<String, usize>) -> serde_json::Value {
        let mut rv: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
        for (docname, entries) in &self.index_entries {
            let Some(&docindex) = fn2index.get(docname) else {
                continue;
            };
            for (i, entry) in entries.iter().enumerate() {
                let entry_id = format!("index-{i}");
                let key = entry.text.to_lowercase();
                rv.entry(key)
                    .or_default()
                    .push(serde_json::json!([docindex, entry_id, entry.main]));
            }
        }
        serde_json::Value::Object(
            rv.into_iter()
                .map(|(k, v)| (k, serde_json::Value::Array(v)))
                .collect(),
        )
    }

    fn encode_source_objects(&self) -> serde_json::Value {
        let mut objects = self.source_objects.clone();
        objects.sort_by(|left, right| {
            left.domain
                .cmp(&right.domain)
                .then(left.canonical_name.cmp(&right.canonical_name))
                .then(left.docname.cmp(&right.docname))
        });
        serde_json::Value::Array(
            objects
                .into_iter()
                .map(|object| {
                    serde_json::json!({
                        "noindex": object.noindex,
                        "domain": object.domain,
                        "language": object.language,
                        "kind": object.kind.as_str(),
                        "name": object.name,
                        "canonical_name": object.canonical_name,
                        "aliases": object.aliases,
                        "docname": object.docname,
                        "anchor": object.anchor,
                        "documentation": object.documentation,
                        "signature": object.signature,
                        "source": object.source,
                        "deprecated": object.deprecated,
                    })
                })
                .collect(),
        )
    }

    /// Encode a term mapping into `term → int | sorted[int]`, matching
    /// `IndexBuilder.get_terms`.
    fn encode_terms(
        mapping: &BTreeMap<String, BTreeSet<String>>,
        fn2index: &BTreeMap<String, usize>,
    ) -> serde_json::Value {
        let mut obj = serde_json::Map::new();
        for (term, docs) in mapping {
            let mut indices: Vec<usize> = docs
                .iter()
                .filter_map(|d| fn2index.get(d).copied())
                .collect();
            indices.sort_unstable();
            let val = if indices.len() == 1 {
                serde_json::json!(indices[0])
            } else {
                serde_json::json!(indices)
            };
            obj.insert(term.clone(), val);
        }
        serde_json::Value::Object(obj)
    }

    /// Serialise the index to the JSON object Sphinx wraps in
    /// `Search.setIndex(...)`.
    pub fn to_json(&self) -> serde_json::Value {
        // docnames sorted; parallel filenames / titles.
        let docnames: Vec<String> = self.titles.keys().cloned().collect();
        let fn2index: BTreeMap<String, usize> = docnames
            .iter()
            .enumerate()
            .map(|(i, d)| (d.clone(), i))
            .collect();

        let filenames: Vec<String> = docnames
            .iter()
            .map(|d| self.filenames.get(d).cloned().unwrap_or_default())
            .collect();
        let titles: Vec<String> = docnames
            .iter()
            .map(|d| self.titles.get(d).cloned().unwrap_or_default())
            .collect();

        let terms = Self::encode_terms(&self.mapping, &fn2index);
        let titleterms = Self::encode_terms(&self.title_mapping, &fn2index);

        // alltitles: title → [[docindex, section_anchor]].
        let mut alltitles = serde_json::Map::new();
        for (title, docs) in &self.all_titles {
            let entries: Vec<serde_json::Value> = docs
                .iter()
                .filter_map(|(docname, anchor)| {
                    fn2index
                        .get(docname)
                        .map(|&i| serde_json::json!([i, anchor]))
                })
                .collect();
            alltitles.insert(title.clone(), serde_json::Value::Array(entries));
        }

        let (objects, objtypes, objnames) = self.encode_objects(&fn2index);
        let indexentries = self.encode_index_entries(&fn2index);
        let sourceobjects = self.encode_source_objects();

        let envversion = serde_json::json!({
            "sphinx": ENV_VERSION_SPHINX,
            "sphinx.domains.c": 3,
            "sphinx.domains.changeset": 1,
            "sphinx.domains.citation": 1,
            "sphinx.domains.cpp": 9,
            "sphinx.domains.index": 1,
            "sphinx.domains.javascript": 3,
            "sphinx.domains.math": 2,
            "sphinx.domains.python": 4,
            "sphinx.domains.rst": 2,
            "sphinx.domains.std": 2,
        });
        serde_json::json!({
            "docnames": docnames,
            "filenames": filenames,
            "titles": titles,
            "terms": terms,
            "titleterms": titleterms,
            "alltitles": alltitles,
            "objects": objects,
            "objtypes": objtypes,
            "objnames": objnames,
            "sourceobjects": sourceobjects,
            "indexentries": indexentries,
            "envversion": envversion,
        })
    }

    /// Render the full `searchindex.js` file contents.
    ///
    /// The JS runtime expects `Search.setIndex(<json>)`.
    pub fn to_js(&self) -> String {
        let json = serde_json::to_string(&sort_json_keys(self.to_sphinx_json()))
            .expect("search index JSON serialization cannot fail");
        format!("Search.setIndex({json})")
    }

    fn to_sphinx_json(&self) -> serde_json::Value {
        let mut json = self.to_json();
        if let Some(fields) = json.as_object_mut() {
            fields.remove("sourceobjects");
        }
        json
    }

    /// Build a search index by feeding every `.rst` document under `srcdir`
    /// and write `searchindex.js` into `outdir`.
    pub fn build_and_write(
        srcdir: &Path,
        outdir: &Path,
        docnames: &[String],
    ) -> std::io::Result<()> {
        use docutilsrs::parse_rst_with_source;
        let mut idx = SearchIndex::new();
        for docname in docnames {
            let src_path = srcdir.join(format!("{docname}.rst"));
            let Ok(bytes) = std::fs::read(&src_path) else {
                continue;
            };
            let source = match docutilsrs::decode_source_auto(&bytes) {
                Ok(source) => source,
                Err(error) => {
                    eprintln!(
                        "WARNING: search index skipped {docname:?}: unable to decode source: {error}"
                    );
                    continue;
                }
            };
            let tree = parse_rst_with_source(&source, docname);
            idx.feed(docname, &tree);
        }
        std::fs::write(outdir.join("searchindex.js"), idx.to_js().as_bytes())
    }

    /// Like [`build_and_write`](Self::build_and_write), but also
    /// populates `objects`/`objtypes`/`objnames`/`indexentries` from the
    /// domain data an [`BuildEnvironment`](crate::environment::BuildEnvironment)
    /// accumulated during the read phase (**H3d**).
    pub fn build_and_write_with_env(
        env: &crate::environment::BuildEnvironment,
        srcdir: &Path,
        outdir: &Path,
        docnames: &[String],
    ) -> std::io::Result<()> {
        let idx = Self::build_with_env(env, srcdir, docnames);
        std::fs::write(outdir.join("searchindex.js"), idx.to_js().as_bytes())
    }

    /// Build the same index used by `searchindex.js` and serialize its JSON
    /// payload for serializing builders such as `JSONHTMLBuilder`.
    pub fn build_and_write_json_with_env(
        env: &crate::environment::BuildEnvironment,
        srcdir: &Path,
        outdir: &Path,
    ) -> std::io::Result<()> {
        let docnames: Vec<String> = if env.all_docs.is_empty() {
            Vec::new()
        } else {
            env.all_docs.keys().cloned().collect()
        };
        let idx = Self::build_with_env(env, srcdir, &docnames);
        let bytes = serde_json::to_vec_pretty(&idx.to_json()).map_err(std::io::Error::other)?;
        std::fs::write(outdir.join("searchindex.json"), bytes)
    }

    fn build_with_env(
        env: &crate::environment::BuildEnvironment,
        srcdir: &Path,
        docnames: &[String],
    ) -> Self {
        let mut idx = SearchIndex::with_language(&env.config.language());
        for docname in docnames {
            let src_path = env.doc2path(docname);
            let tree = match env.parse_doc(docname) {
                Ok(tree) => tree,
                Err(error) => {
                    eprintln!("WARNING: search index skipped {docname:?}: {error}");
                    continue;
                }
            };
            let mut tree = tree;
            env.resolve_toctree_nodes(&mut tree, docname);
            let filename = src_path
                .strip_prefix(srcdir)
                .unwrap_or(&src_path)
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            idx.feed_with_filename(docname, &filename, &tree);
        }
        idx.set_objects(env.domain_objects());
        idx.set_source_objects(env.source_domain_objects());
        idx.set_index_entries(env.indexentries.clone().into_iter().collect());
        idx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ConfigVal, SphinxConfig};
    use crate::environment::{BuildEnvironment, EnvProject};
    use crate::source_docs::{DeclarationKind, SourceLanguage, SourcePosition, SourceSpan};
    use docutilsrs::parse_rst_with_source;

    #[test]
    fn split_words_basic() {
        assert_eq!(split_words("Hello, World!"), vec!["Hello", "World"]);
        assert_eq!(split_words("foo_bar baz123"), vec!["foo_bar", "baz123"]);
        assert!(split_words("   ").is_empty());
    }

    #[test]
    fn stopwords_and_digits_filtered() {
        assert!(!SearchIndex::is_indexable("the"));
        assert!(!SearchIndex::is_indexable("123"));
        assert!(!SearchIndex::is_indexable(""));
        assert!(SearchIndex::is_indexable("widget"));
        assert!(SearchIndex::is_indexable("foo42"));
    }

    #[test]
    fn feed_collects_title_and_body_terms() {
        let rst = "\
Widget Guide\n\
============\n\
\n\
The widget handles rendering and layout.\n";
        let tree = parse_rst_with_source(rst, "guide");
        let mut idx = SearchIndex::new();
        idx.feed("guide", &tree);
        let json = idx.to_json();

        // Title recorded.
        assert_eq!(json["titles"][0], "Widget Guide");
        // "widget" appears in the title → titleterms.
        assert!(json["titleterms"].get("widget").is_some());
        // Body words present (stemmed), stopwords absent.
        assert!(json["terms"].get("render").is_some());
        assert!(json["terms"].get("layout").is_some());
        assert!(json["terms"].get("the").is_none());
        assert!(json["terms"].get("and").is_none());
    }

    #[test]
    fn feed_indexes_stemmed_body_terms() {
        let tree = parse_rst_with_source("Title\n=====\n\nThis is the guide document.\n", "guide");
        let mut idx = SearchIndex::new();
        idx.feed("guide", &tree);

        assert_eq!(idx.to_json()["terms"]["guid"], 0);
    }

    #[test]
    fn feed_indexes_toctree_captions_as_titles() {
        let mut tree = docutilsrs::doctree::Doctree::new_document("index");
        let caption = tree.append(tree.root(), NodeKind::Caption);
        tree.append(caption, NodeKind::Text("Package documentation".to_string()));
        let mut idx = SearchIndex::new();
        idx.feed("index", &tree);
        let json = idx.to_json();

        assert_eq!(
            json["alltitles"]["Package documentation"][0],
            serde_json::json!([0, null])
        );
        assert_eq!(json["titleterms"]["document"], 0);
        assert!(json["terms"].get("document").is_none());
    }

    #[test]
    fn feed_indexes_version_modified_labels() {
        let tree = parse_rst_with_source(
            "Reference\n=========\n\n.. versionadded:: 1.0\n\n   A documented feature.\n",
            "reference",
        );
        let mut idx = SearchIndex::new();
        idx.feed("reference", &tree);
        let terms = &idx.to_json()["terms"];

        assert_eq!(terms["add"], 0);
        assert_eq!(terms["version"], 0);
    }

    #[test]
    fn term_encoding_int_vs_list() {
        // "shared" stems to "share", which appears in two docs → list;
        // "only1" in one → int.
        let d1 = parse_rst_with_source("T1\n==\n\nshared only1 word.\n", "d1");
        let d2 = parse_rst_with_source("T2\n==\n\nshared other word.\n", "d2");
        let mut idx = SearchIndex::new();
        idx.feed("d1", &d1);
        idx.feed("d2", &d2);
        let json = idx.to_json();
        assert!(json["terms"]["share"].is_array(), "share should be a list");
        assert!(json["terms"]["only1"].is_number(), "only1 should be an int");
    }

    #[test]
    fn to_js_wraps_setindex() {
        let tree = parse_rst_with_source("Title\n=====\n\nBody text.\n", "index");
        let mut idx = SearchIndex::new();
        idx.feed("index", &tree);
        let js = idx.to_js();
        assert!(js.starts_with("Search.setIndex("));
        assert!(js.ends_with(')'));
        // The payload must be valid JSON.
        let inner = &js["Search.setIndex(".len()..js.len() - 1];
        let v: serde_json::Value = serde_json::from_str(inner).unwrap();
        assert!(v["docnames"].is_array());
        assert!(idx.to_json().get("sourceobjects").is_some());
        assert!(v.get("sourceobjects").is_none());
    }

    #[test]
    fn to_js_sorts_nested_keys_and_preserves_array_order() {
        let mut object = serde_json::Map::new();
        object.insert(
            "z".to_string(),
            serde_json::json!({"nested-z": 1, "nested-a": 2}),
        );
        object.insert("a".to_string(), serde_json::json!(["first", "second"]));

        let json =
            serde_json::to_string(&sort_json_keys(serde_json::Value::Object(object))).unwrap();
        assert_eq!(
            json,
            r#"{"a":["first","second"],"z":{"nested-a":2,"nested-z":1}}"#
        );

        let first = parse_rst_with_source("First\n=====\n", "z");
        let second = parse_rst_with_source("Second\n======\n", "a");
        let mut idx = SearchIndex::new();
        idx.feed("z", &first);
        idx.feed("a", &second);
        let js = idx.to_js();
        let payload = &js["Search.setIndex(".len()..js.len() - 1];
        assert!(!payload.contains(' '));
        assert!(payload.starts_with(r#"{"alltitles""#));
        assert!(payload.find(r#""alltitles"#).unwrap() < payload.find(r#""docnames"#).unwrap());
        assert!(payload.find(r#""docnames"#).unwrap() < payload.find(r#""envversion"#).unwrap());
        assert!(payload.contains(r#""envversion":{"sphinx":66,"sphinx.domains.c":3"#));
        let value: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(value["docnames"], serde_json::json!(["a", "z"]));
    }

    #[test]
    fn required_schema_keys_present() {
        let tree = parse_rst_with_source("A\n=\n\ntext.\n", "index");
        let mut idx = SearchIndex::new();
        idx.feed("index", &tree);
        let json = idx.to_json();
        for key in [
            "docnames",
            "filenames",
            "titles",
            "terms",
            "titleterms",
            "alltitles",
            "objects",
            "objtypes",
            "objnames",
            "indexentries",
            "envversion",
        ] {
            assert!(json.get(key).is_some(), "missing key {key}");
        }
        assert_eq!(json["envversion"]["sphinx"], ENV_VERSION_SPHINX);
    }

    #[test]
    fn build_and_write_creates_file() {
        use tempfile::TempDir;
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(
            src.path().join("index.rst"),
            "Home\n====\n\nWelcome to the docs.\n",
        )
        .unwrap();
        SearchIndex::build_and_write(src.path(), out.path(), &["index".to_string()]).unwrap();
        let path = out.path().join("searchindex.js");
        assert!(path.exists());
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("Search.setIndex("));
        assert!(content.contains("\"docnames\""));
    }

    #[test]
    fn env_search_index_reads_markdown_and_preserves_section_anchors() {
        let src = tempfile::TempDir::new().unwrap();
        let doctrees = tempfile::TempDir::new().unwrap();
        std::fs::write(
            src.path().join("index.md"),
            "# Home\n\n## Bibliography directives\n\nWalnut.\n",
        )
        .unwrap();
        let mut config = SphinxConfig::new_defaults();
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(
                ".md".to_string(),
                ConfigVal::Str("myst".to_string()),
            )]),
        );
        let project = EnvProject::new(src.path(), &[(".md", "myst")]);
        let mut env = BuildEnvironment::new(config, project, src.path(), doctrees.path());
        env.find_files().unwrap();

        let index = SearchIndex::build_with_env(&env, src.path(), &["index".to_string()]);
        let json = index.to_json();

        assert_eq!(json["docnames"], serde_json::json!(["index"]));
        assert_eq!(json["filenames"], serde_json::json!(["index.md"]));
        assert_eq!(
            json["alltitles"]["Bibliography directives"][0],
            serde_json::json!([0, "bibliography-directives"])
        );
        assert!(json["terms"].get("walnut").is_some());
    }

    #[test]
    fn set_objects_populates_objects_objtypes_objnames() {
        let tree = parse_rst_with_source("Guide\n=====\n\nText.\n", "guide");
        let mut idx = SearchIndex::new();
        idx.feed("guide", &tree);
        idx.set_objects(vec![(
            "py".to_string(),
            ObjectEntry {
                obj_type: "function".to_string(),
                name: "pkg.mod.greet".to_string(),
                docname: "guide".to_string(),
                anchor: "py-function-greet".to_string(),
            },
        )]);
        let json = idx.to_json();
        assert_eq!(json["objtypes"]["0"], "py:function");
        assert_eq!(json["objnames"]["0"][0], "py");
        let prefix_entries = json["objects"]["pkg.mod"].as_array().unwrap();
        assert_eq!(prefix_entries.len(), 1);
        assert_eq!(prefix_entries[0][4], "greet");
    }

    #[test]
    fn source_objects_preserve_aliases_and_language_namespace_splitting() {
        let rust = SourceObjectEntry {
            noindex: false,
            domain: "rust".to_owned(),
            language: SourceLanguage::Rust,
            kind: DeclarationKind::Struct,
            name: "crate::api::Thing".to_owned(),
            canonical_name: "crate::api::Thing".to_owned(),
            aliases: vec!["crate::api::ThingAlias".to_owned()],
            docname: "rust-api".to_owned(),
            anchor: "rust-struct-crate-api-thing".to_owned(),
            documentation: "A Rust thing.".to_owned(),
            signature: Some("struct Thing".to_owned()),
            source: SourceSpan::new(
                "src/lib.rs",
                SourcePosition {
                    byte: 3,
                    line: 1,
                    column: 3,
                },
                None,
            ),
            deprecated: false,
        };
        let lean = SourceObjectEntry {
            noindex: false,
            domain: "lean".to_owned(),
            language: SourceLanguage::Lean,
            kind: DeclarationKind::Structure,
            name: "Demo.Widget".to_owned(),
            canonical_name: "Demo.Widget".to_owned(),
            aliases: Vec::new(),
            docname: "lean-api".to_owned(),
            anchor: "lean-structure-demo-widget".to_owned(),
            documentation: "A Lean widget.".to_owned(),
            signature: None,
            source: SourceSpan::new(
                "Demo.lean",
                SourcePosition {
                    byte: 0,
                    line: 1,
                    column: 0,
                },
                None,
            ),
            deprecated: false,
        };

        let mut idx = SearchIndex::new();
        for (docname, title) in [("rust-api", "Rust API"), ("lean-api", "Lean API")] {
            idx.feed(
                docname,
                &parse_rst_with_source(&format!("{title}\n=====\n"), docname),
            );
        }
        idx.set_source_objects(vec![rust, lean]);
        let json = idx.to_json();
        assert_eq!(json["objects"]["crate::api"][0][4], "Thing");
        assert_eq!(json["objects"]["crate::api"][1][4], "ThingAlias");
        assert_eq!(json["objects"]["Demo"][0][4], "Widget");
        let source_objects = json["sourceobjects"].as_array().unwrap();
        let rust_object = source_objects
            .iter()
            .find(|object| object["canonical_name"] == "crate::api::Thing")
            .unwrap();
        assert_eq!(rust_object["documentation"], "A Rust thing.");
        assert_eq!(rust_object["source"]["path"], "src/lib.rs");
    }

    #[test]
    fn set_index_entries_populates_indexentries() {
        let tree = parse_rst_with_source("Guide\n=====\n\nText.\n", "guide");
        let mut idx = SearchIndex::new();
        idx.feed("guide", &tree);
        let mut entries = BTreeMap::new();
        entries.insert(
            "guide".to_string(),
            vec![IndexEntry {
                kind: crate::domains::IndexEntryKind::Single,
                text: "Widget".to_string(),
                see_target: None,
                main: false,
            }],
        );
        idx.set_index_entries(entries);
        let json = idx.to_json();
        let hits = json["indexentries"]["widget"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0][1], "index-0");
        assert_eq!(hits[0][2], false);
    }
}
