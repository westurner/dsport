//! `sphinxdocrs::genindex` — Rust port of the general index page adapter
//! (`sphinx.environment.adapters.indexentries.IndexEntries`) plus the
//! Python module index (Tier **H5e**).
//!
//! The general index uses `env.indexentries` (populated by
//! [`crate::domains::scan::scan_index_entries`], **H3d**), standard-domain
//! program options, and configuration values. The Python module index uses
//! `env.py_domain.get_objects()` (**H3b**).
//!
//! **Accepted deviation:** grouping/sorting mirrors
//! `IndexEntries.create_index`'s shape (alphabetical buckets, `pair`/
//! `triple` subentry nesting, `see`/`seealso` cross-links) but not every
//! upstream nuance — collapsing of near-duplicate keys
//! (`ignore_case`/normalization edge cases) and the `keyword`/`operator`
//! quirks specific to the `py`/`c`/`cpp` domains' generated index
//! entries aren't replicated. Explicit `.. index::` entries still use
//! page-level targets; program options and configuration values preserve
//! their registered anchors.

use std::collections::BTreeMap;

use crate::domains::IndexEntryKind;
use crate::environment::BuildEnvironment;

/// One grouped term in the generated index.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GenIndexTerm {
    /// The main index term as it should be displayed.
    pub name: String,
    /// Direct `(docname, anchor)` links for this term with no subentry.
    pub links: Vec<(String, String)>,
    /// `subterm -> [(docname, anchor), ...]`, sorted by subterm text.
    pub subterms: Vec<(String, Vec<(String, String)>)>,
    /// `(target term, is_seealso)` when this term is a cross-reference
    /// rather than a set of real links.
    pub see: Option<(String, bool)>,
}

/// Build the alphabetical general index from every document's
/// `.. index::` entries, standard-domain program options, and configuration
/// values, bucketed by first letter (uppercased) or `"Symbols"` for
/// non-alphabetic leading characters.
///
/// Mirrors `IndexEntries.create_index`'s overall shape.
pub fn build_genindex(env: &BuildEnvironment) -> Vec<(String, Vec<GenIndexTerm>)> {
    // main term (case-insensitive key) -> GenIndexTerm being assembled.
    let mut terms: BTreeMap<String, GenIndexTerm> = BTreeMap::new();

    let mut documents: Vec<_> = env.indexentries.iter().collect();
    documents.sort_by(|left, right| left.0.cmp(right.0));

    for (docname, entries) in documents {
        for entry in entries {
            match entry.kind {
                IndexEntryKind::See | IndexEntryKind::SeeAlso => {
                    let key = entry.text.to_lowercase();
                    let is_seealso = matches!(entry.kind, IndexEntryKind::SeeAlso);
                    let term = terms.entry(key).or_insert_with(|| GenIndexTerm {
                        name: entry.text.clone(),
                        ..Default::default()
                    });
                    if let Some(target) = &entry.see_target {
                        term.see = Some((target.clone(), is_seealso));
                    }
                }
                _ => {
                    // `"main; sub"` (from a `single`-with-subentry, `pair`,
                    // or `triple` entry) splits at the first `"; "`; a
                    // plain entry has no subterm.
                    let (main, sub) = match entry.text.split_once("; ") {
                        Some((m, s)) => (m.trim().to_string(), Some(s.trim().to_string())),
                        None => (entry.text.trim().to_string(), None),
                    };
                    let key = main.to_lowercase();
                    let term = terms.entry(key).or_insert_with(|| GenIndexTerm {
                        name: main.clone(),
                        ..Default::default()
                    });
                    let link = (docname.clone(), String::new());
                    match sub {
                        Some(sub_text) => {
                            match term.subterms.iter_mut().find(|(s, _)| *s == sub_text) {
                                Some((_, links)) => links.push(link),
                                None => term.subterms.push((sub_text, vec![link])),
                            }
                        }
                        None => term.links.push(link),
                    }
                }
            }
        }
    }

    let mut program_options: Vec<_> = env.std_domain.progoptions.iter().collect();
    program_options.sort_by(|left, right| left.0.cmp(right.0));
    for ((program, option), (docname, anchor)) in program_options {
        let description = program
            .as_ref()
            .map(|program| format!("{program} command line option"))
            .unwrap_or_else(|| "command line option".to_string());
        let link = (docname.clone(), anchor.clone());
        add_subterm_entry(&mut terms, &description, option, link.clone());
        add_subterm_entry(&mut terms, option, &description, link);
    }

    let mut confvals = env
        .std_domain
        .objects
        .iter()
        .filter(|((objtype, _), _)| objtype == "confval")
        .map(|((_, name), (docname, anchor))| (name.clone(), docname.clone(), anchor.clone()))
        .collect::<Vec<_>>();
    confvals.sort_by(|left, right| left.0.cmp(&right.0));
    for (name, docname, anchor) in confvals {
        let link = (docname, anchor);
        add_subterm_entry(&mut terms, &name, "configuration value", link.clone());
        add_subterm_entry(&mut terms, "configuration value", &name, link);
    }

    for term in terms.values_mut() {
        term.subterms.sort_by(|a, b| a.0.cmp(&b.0));
    }

    let mut buckets: BTreeMap<String, Vec<GenIndexTerm>> = BTreeMap::new();
    for term in terms.into_values() {
        let letter = term
            .name
            .chars()
            .next()
            .filter(|c| c.is_alphabetic())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "Symbols".to_string());
        buckets.entry(letter).or_default().push(term);
    }
    buckets.into_iter().collect()
}

fn add_subterm_entry(
    terms: &mut BTreeMap<String, GenIndexTerm>,
    name: &str,
    subterm: &str,
    link: (String, String),
) {
    let term = terms
        .entry(name.to_lowercase())
        .or_insert_with(|| GenIndexTerm {
            name: name.to_string(),
            ..Default::default()
        });
    match term.subterms.iter_mut().find(|(text, _)| text == subterm) {
        Some((_, links)) => links.push(link),
        None => term.subterms.push((subterm.to_string(), vec![link])),
    }
}

/// One module entry in the Python module index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModIndexEntry {
    pub name: String,
    pub docname: String,
    pub anchor: String,
}

/// Build the Python module index (`py-modindex`) from `env.py_domain`'s
/// registered `"module"` objects, bucketed the same way as
/// [`build_genindex`]. A distinct index from the general one, matching
/// upstream (`sphinx.domains.python.PythonModuleIndex`).
pub fn build_modindex(env: &BuildEnvironment) -> Vec<(String, Vec<ModIndexEntry>)> {
    use crate::domains::Domain as _;

    let mut modules: Vec<ModIndexEntry> = env
        .py_domain
        .get_objects()
        .into_iter()
        .filter(|e| e.obj_type == "module")
        .map(|e| ModIndexEntry {
            name: e.name,
            docname: e.docname,
            anchor: e.anchor,
        })
        .collect();
    modules.sort_by(|a, b| a.name.cmp(&b.name));

    let mut buckets: BTreeMap<String, Vec<ModIndexEntry>> = BTreeMap::new();
    for module in modules {
        let letter = module
            .name
            .chars()
            .next()
            .filter(|c| c.is_alphabetic())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "Symbols".to_string());
        buckets.entry(letter).or_default().push(module);
    }
    buckets.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SphinxConfig;
    use crate::environment::EnvProject;

    fn make_env() -> BuildEnvironment {
        let config = SphinxConfig::new_defaults();
        let project = EnvProject::new("/tmp/src", &[(".rst", "restructuredtext")]);
        BuildEnvironment::new(config, project, "/tmp/src", "/tmp/doctrees")
    }

    fn single(text: &str) -> crate::domains::IndexEntry {
        crate::domains::IndexEntry {
            kind: IndexEntryKind::Single,
            text: text.to_string(),
            see_target: None,
            main: false,
        }
    }

    #[test]
    fn groups_by_first_letter() {
        let mut env = make_env();
        env.indexentries
            .insert("guide".to_string(), vec![single("Widget"), single("apple")]);
        let index = build_genindex(&env);
        let (letters, _): (Vec<&String>, Vec<_>) = index.iter().map(|(l, t)| (l, t)).unzip();
        assert!(letters.contains(&&"A".to_string()));
        assert!(letters.contains(&&"W".to_string()));
    }

    #[test]
    fn pair_entry_creates_subentry() {
        let mut env = make_env();
        env.indexentries.insert(
            "guide".to_string(),
            vec![crate::domains::IndexEntry {
                kind: IndexEntryKind::Pair,
                text: "Widget; rendering".to_string(),
                see_target: None,
                main: false,
            }],
        );
        let index = build_genindex(&env);
        let (_, terms) = index.iter().find(|(l, _)| l == "W").unwrap();
        assert_eq!(terms[0].name, "Widget");
        assert_eq!(terms[0].subterms.len(), 1);
        assert_eq!(terms[0].subterms[0].0, "rendering");
    }

    #[test]
    fn see_entry_records_cross_link() {
        let mut env = make_env();
        env.indexentries.insert(
            "guide".to_string(),
            vec![crate::domains::IndexEntry {
                kind: IndexEntryKind::See,
                text: "widget".to_string(),
                see_target: Some("gadget".to_string()),
                main: false,
            }],
        );
        let index = build_genindex(&env);
        let (_, terms) = index.iter().find(|(l, _)| l == "W").unwrap();
        assert_eq!(terms[0].see, Some(("gadget".to_string(), false)));
    }

    #[test]
    fn seealso_entry_records_cross_link() {
        let mut env = make_env();
        env.indexentries.insert(
            "guide".to_string(),
            vec![crate::domains::IndexEntry {
                kind: IndexEntryKind::SeeAlso,
                text: "widget".to_string(),
                see_target: Some("gadget".to_string()),
                main: false,
            }],
        );
        let index = build_genindex(&env);
        let (_, terms) = index.iter().find(|(letter, _)| letter == "W").unwrap();
        assert_eq!(terms[0].see, Some(("gadget".to_string(), true)));
    }

    #[test]
    fn see_entry_without_target_does_not_create_cross_link() {
        let mut env = make_env();
        env.indexentries.insert(
            "guide".to_string(),
            vec![crate::domains::IndexEntry {
                kind: IndexEntryKind::See,
                text: "widget".to_string(),
                see_target: None,
                main: false,
            }],
        );

        let index = build_genindex(&env);
        let (_, terms) = index.iter().find(|(letter, _)| letter == "W").unwrap();
        assert_eq!(terms[0].see, None);
    }

    #[test]
    fn non_alphabetic_terms_bucket_under_symbols() {
        let mut env = make_env();
        env.indexentries
            .insert("guide".to_string(), vec![single("42-widget")]);
        let index = build_genindex(&env);
        assert!(index.iter().any(|(l, _)| l == "Symbols"));
    }

    #[test]
    fn program_options_are_indexed_in_both_directions_with_their_anchor() {
        let mut env = make_env();
        env.indexentries.insert(
            "man/sphinx-build".to_string(),
            vec![single("--builder; sphinx-build command line option")],
        );
        env.std_domain.note_program_option(
            Some("sphinx-build"),
            "--builder",
            "man/sphinx-build",
            "cmdoption-sphinx-build-b",
        );
        env.std_domain.note_program_option(
            Some("sphinx-build"),
            "-b",
            "man/sphinx-build",
            "cmdoption-sphinx-build-b",
        );
        env.std_domain
            .note_program_option(None, "--help", "man/tool", "cmdoption-tool-help");

        let index = build_genindex(&env);
        let term = |name: &str| {
            index
                .iter()
                .flat_map(|(_, terms)| terms)
                .find(|term| term.name == name)
                .unwrap()
        };
        let option = term("--builder");
        assert_eq!(
            option.subterms[0].1,
            vec![
                ("man/sphinx-build".to_string(), String::new()),
                (
                    "man/sphinx-build".to_string(),
                    "cmdoption-sphinx-build-b".to_string()
                )
            ]
        );
        let option_aliases = &term("sphinx-build command line option").subterms;
        assert_eq!(
            option_aliases,
            &vec![
                (
                    "--builder".to_string(),
                    vec![(
                        "man/sphinx-build".to_string(),
                        "cmdoption-sphinx-build-b".to_string(),
                    )],
                ),
                (
                    "-b".to_string(),
                    vec![(
                        "man/sphinx-build".to_string(),
                        "cmdoption-sphinx-build-b".to_string(),
                    )],
                )
            ]
        );
        assert_eq!(
            term("command line option").subterms,
            vec![(
                "--help".to_string(),
                vec![("man/tool".to_string(), "cmdoption-tool-help".to_string())]
            )]
        );
    }

    #[test]
    fn configuration_values_are_indexed_in_both_directions_with_their_anchor() {
        let mut env = make_env();
        env.std_domain.note_object(
            "confval",
            "html_sidebars",
            "usage/configuration",
            "confval-html_sidebars",
        );

        let index = build_genindex(&env);
        let term = |name: &str| {
            index
                .iter()
                .flat_map(|(_, terms)| terms)
                .find(|term| term.name == name)
                .unwrap()
        };
        assert_eq!(
            term("html_sidebars").subterms,
            vec![(
                "configuration value".to_string(),
                vec![(
                    "usage/configuration".to_string(),
                    "confval-html_sidebars".to_string()
                )]
            )]
        );
        assert_eq!(
            term("configuration value").subterms,
            vec![(
                "html_sidebars".to_string(),
                vec![(
                    "usage/configuration".to_string(),
                    "confval-html_sidebars".to_string()
                )]
            )]
        );
    }

    #[test]
    fn modindex_groups_python_modules() {
        let mut env = make_env();
        env.py_domain
            .note_object("module", "pkg.alpha", "api", "py-module-pkg-alpha", "");
        env.py_domain
            .note_object("module", "pkg.beta", "api", "py-module-pkg-beta", "");
        let index = build_modindex(&env);
        let (_, mods) = index.iter().find(|(l, _)| l == "P").unwrap();
        assert_eq!(mods.len(), 2);
        assert_eq!(mods[0].name, "pkg.alpha");
    }

    #[test]
    fn modindex_ignores_non_module_objects() {
        let mut env = make_env();
        env.py_domain
            .note_object("function", "pkg.func", "api", "id", "");
        assert!(build_modindex(&env).is_empty());
    }
}
