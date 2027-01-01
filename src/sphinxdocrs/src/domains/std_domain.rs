//! `sphinxdocrs::domains::std_domain` — Rust port of
//! `sphinx.domains.std.StandardDomain` (Tier **H3a**).
//!
//! Ported: labels/anonlabels (`:ref:`/`:numref:`/`:keyword:`), documents
//! (`:doc:`), glossary terms (`:term:`), `.. program::` / `:option:`
//! (`progoptions`), virtual `genindex`/`modindex`/`search` labels, and the
//! generic `objects` table backing them (mirrors
//! `StandardDomain.objects`/`.note_object`).
//!
//! **Deferred**: `:token:` / `.. productionlist::` registration and
//! resolution, and `numfig`-aware `:numref:` title formatting (**H5d**;
//! `:numref:` currently resolves targets like `:ref:` without `numfig_format`
//! numbering).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Domain, ObjectEntry, XrefTarget, normalize_id};
use crate::environment::BuildEnvironment;

/// `label name -> (docname, labelid, sectionname)`.
pub type Labels = HashMap<String, (String, String, String)>;
/// `label name -> (docname, labelid)`, used when a `:ref:` supplies an
/// explicit title (`refexplicit` in upstream).
pub type AnonLabels = HashMap<String, (String, String)>;

/// Rust port of `sphinx.domains.std.StandardDomain`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StdDomain {
    pub labels: Labels,
    pub anonlabels: AnonLabels,
    /// `(objtype, name) -> (docname, labelid)`. Mirrors `StandardDomain.objects`.
    #[serde(with = "crate::domains::tuple_key_map")]
    pub objects: HashMap<(String, String), (String, String)>,
    /// `(program, option) -> (docname, labelid)`, mirroring `progoptions`.
    #[serde(default, with = "crate::domains::tuple_key_map")]
    pub progoptions: HashMap<(Option<String>, String), (String, String)>,
    /// `term.lower() -> (docname, labelid)`. Mirrors `StandardDomain._terms`.
    pub terms: HashMap<String, (String, String)>,
    /// `(docname, term.lower()) -> labelid` for document-local glossary
    /// definitions, which take precedence over the global term entry.
    #[serde(default, with = "crate::domains::tuple_key_map")]
    pub local_terms: HashMap<(String, String), String>,
    /// Custom standard-domain directive type -> role type registrations.
    #[serde(default)]
    pub object_types: HashMap<String, String>,
}

impl Default for StdDomain {
    fn default() -> Self {
        // Mirrors `StandardDomain.initial_data`'s virtual doc labels.
        let mut labels = Labels::new();
        let mut anonlabels = AnonLabels::new();
        for (name, docname, title) in [
            ("genindex", "genindex", "Index"),
            ("modindex", "py-modindex", "Module Index"),
            ("py-modindex", "py-modindex", "Python Module Index"),
            ("search", "search", "Search Page"),
        ] {
            labels.insert(
                name.to_string(),
                (docname.to_string(), String::new(), title.to_string()),
            );
            anonlabels.insert(name.to_string(), (docname.to_string(), String::new()));
        }
        Self {
            labels,
            anonlabels,
            objects: HashMap::new(),
            progoptions: HashMap::new(),
            terms: HashMap::new(),
            local_terms: HashMap::new(),
            object_types: HashMap::new(),
        }
    }
}

impl StdDomain {
    pub fn new() -> Self {
        Self::default()
    }

    /// Note a hyperlink target for cross reference.
    ///
    /// Mirrors `StandardDomain.note_hyperlink_target`. `sectionname`
    /// empty means "not attached to a titled element" (still resolvable
    /// via an explicit-title `:ref:`, but not via a named one).
    pub fn note_label(
        &mut self,
        name: impl Into<String>,
        docname: impl Into<String>,
        labelid: impl Into<String>,
        sectionname: impl Into<String>,
    ) {
        let name = name.into();
        let docname = docname.into();
        let labelid = labelid.into();
        let sectionname = sectionname.into();
        self.anonlabels
            .insert(name.clone(), (docname.clone(), labelid.clone()));
        if !sectionname.is_empty() {
            self.labels.insert(name, (docname, labelid, sectionname));
        }
    }

    /// Note a generic object for cross reference. Mirrors
    /// `StandardDomain.note_object`.
    pub fn note_object(
        &mut self,
        objtype: impl Into<String>,
        name: impl Into<String>,
        docname: impl Into<String>,
        labelid: impl Into<String>,
    ) {
        let objtype = objtype.into();
        let name = name.into();
        self.objects
            .insert((objtype, name), (docname.into(), labelid.into()));
    }

    /// Register a custom standard-domain object directive and role pair.
    pub fn note_object_type(
        &mut self,
        directivename: impl Into<String>,
        rolename: impl Into<String>,
    ) {
        self.object_types.insert(directivename.into(), rolename.into());
    }

    /// Find a custom object type for its interpreted-text role name.
    pub fn object_type_for_role(&self, rolename: &str) -> Option<&str> {
        self.object_types
            .iter()
            .find_map(|(directive, role)| (role == rolename).then_some(directive.as_str()))
    }

    /// Note one spelling of a command-line option for a program.
    pub fn note_program_option(
        &mut self,
        program: Option<&str>,
        option: impl Into<String>,
        docname: impl Into<String>,
        labelid: impl Into<String>,
    ) {
        self.progoptions
            .entry((program.map(str::to_string), option.into()))
            .or_insert((docname.into(), labelid.into()));
    }

    /// Resolve `:option:` using the active `.. program::` context.
    pub fn resolve_option_xref(&self, program: Option<&str>, target: &str) -> Option<XrefTarget> {
        let target = target.trim();
        let program = program.map(str::to_string);
        let lookup = |program: &Option<String>, option: &str| {
            self.progoptions.get(&(program.clone(), option.to_string()))
        };
        let mut found = lookup(&program, target);
        if found.is_none() {
            for separator in ["[=", "=", " "] {
                if let Some((stem, _)) = target.split_once(separator) {
                    found = lookup(&program, stem);
                    if found.is_some() {
                        break;
                    }
                }
            }
        }
        if found.is_none() {
            let mut command = Vec::new();
            let mut remainder = target;
            while let Some((subcommand, tail)) = remainder.split_once(char::is_whitespace) {
                command.push(subcommand);
                remainder = tail.trim_start();
                let program = Some(command.join("-"));
                found = lookup(&program, remainder);
                if found.is_some() {
                    break;
                }
            }
        }
        let (docname, anchor) = found?;
        Some(XrefTarget {
            docname: docname.clone(),
            anchor: anchor.clone(),
            title: target.to_string(),
        })
    }

    /// Note a glossary term. Mirrors `StandardDomain._note_term`.
    pub fn note_term(
        &mut self,
        term: impl Into<String>,
        docname: impl Into<String>,
        labelid: impl Into<String>,
    ) {
        let term = term.into();
        let docname = docname.into();
        let labelid = labelid.into();
        self.note_object("term", term.clone(), docname.clone(), labelid.clone());
        self.terms
            .insert(term.to_lowercase(), (docname.clone(), labelid.clone()));
        self.local_terms
            .insert((docname, term.to_lowercase()), labelid);
    }

    /// Auto-derive a label id from a label name, mirroring the common
    /// case where docutils assigns the explicit target's own normalized
    /// name as its id. See the module-level accepted-deviation note in
    /// `domains::scan` for what this simplifies away.
    pub fn label_id(name: &str) -> String {
        normalize_id(name)
    }

    /// `_resolve_ref_xref` / `_resolve_numref_xref` / `_resolve_keyword_xref`.
    fn resolve_ref(&self, target: &str, explicit_title: bool) -> Option<(String, String, String)> {
        if explicit_title {
            self.anonlabels
                .get(target)
                .map(|(d, l)| (d.clone(), l.clone(), String::new()))
        } else {
            self.labels.get(target).cloned()
        }
    }

    /// `_resolve_doc_xref`.
    fn resolve_doc(
        &self,
        env: &BuildEnvironment,
        fromdocname: &str,
        target: &str,
    ) -> Option<String> {
        let docname = super::docname_join(fromdocname, target);
        if env.found_docs().contains(&docname) {
            Some(docname)
        } else {
            None
        }
    }

    /// `_resolve_term_xref` (falls back to a case-insensitive match).
    fn resolve_term(&self, fromdocname: &str, target: &str) -> Option<(String, String)> {
        let target = target.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(anchor) = self
            .local_terms
            .get(&(fromdocname.to_string(), target.to_lowercase()))
        {
            return Some((fromdocname.to_string(), anchor.clone()));
        }
        if let Some((d, l)) = self.objects.get(&("term".to_string(), target.clone())) {
            return Some((d.clone(), l.clone()));
        }
        self.terms.get(&target.to_lowercase()).cloned()
    }
}

impl Domain for StdDomain {
    fn name(&self) -> &'static str {
        "std"
    }

    fn resolve_xref(
        &self,
        env: &BuildEnvironment,
        fromdocname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<XrefTarget> {
        match reftype {
            "ref" | "numref" | "keyword" => {
                // Upstream distinguishes `refexplicit` per-node; here we
                // simply prefer the named-label lookup and fall back to
                // anonlabels, since our text-scan doesn't track
                // `refexplicit` before calling in (see `resolve_xref_explicit`).
                let (docname, anchor, sectionname) = self.resolve_ref(target, false)?;
                let title = if sectionname.is_empty() {
                    env.get_title(&docname).unwrap_or(&docname).to_string()
                } else {
                    sectionname
                };
                Some(XrefTarget {
                    docname,
                    anchor,
                    title,
                })
            }
            "term" => {
                let (docname, anchor) = self.resolve_term(fromdocname, target)?;
                Some(XrefTarget {
                    docname,
                    anchor,
                    title: target.to_string(),
                })
            }
            "confval" => {
                let (docname, anchor) = self
                    .objects
                    .get(&("confval".to_string(), target.to_string()))?;
                Some(XrefTarget {
                    docname: docname.clone(),
                    anchor: anchor.clone(),
                    title: target.to_string(),
                })
            }
            "event" => {
                let (docname, anchor) = self
                    .objects
                    .get(&("event".to_string(), target.to_string()))?;
                Some(XrefTarget {
                    docname: docname.clone(),
                    anchor: anchor.clone(),
                    title: target.to_string(),
                })
            }
            "doc" => {
                let docname = self.resolve_doc(env, fromdocname, target)?;
                let title = env.get_title(&docname).unwrap_or(&docname).to_string();
                Some(XrefTarget {
                    docname,
                    anchor: String::new(),
                    title,
                })
            }
            objtype => {
                let (docname, anchor) = self
                    .objects
                    .get(&(objtype.to_string(), target.to_string()))?;
                Some(XrefTarget {
                    docname: docname.clone(),
                    anchor: anchor.clone(),
                    title: target.to_string(),
                })
            }
        }
    }

    fn get_objects(&self) -> Vec<ObjectEntry> {
        self.objects
            .iter()
            .map(|((obj_type, name), (docname, anchor))| ObjectEntry {
                obj_type: obj_type.clone(),
                name: name.clone(),
                docname: docname.clone(),
                anchor: anchor.clone(),
            })
            .chain(
                self.progoptions
                    .iter()
                    .map(|((program, option), (docname, anchor))| {
                        let name = program
                            .as_ref()
                            .map(|program| format!("{program}.{option}"))
                            .unwrap_or_else(|| option.clone());
                        ObjectEntry {
                            obj_type: "cmdoption".to_string(),
                            name,
                            docname: docname.clone(),
                            anchor: anchor.clone(),
                        }
                    }),
            )
            .collect()
    }

    fn clear_doc(&mut self, docname: &str) {
        self.labels.retain(|_, (d, _, _)| d != docname);
        self.anonlabels.retain(|_, (d, _)| d != docname);
        self.objects.retain(|_, (d, _)| d != docname);
        self.progoptions.retain(|_, (d, _)| d != docname);
        self.terms.retain(|_, (d, _)| d != docname);
        self.local_terms.retain(|(d, _), _| d != docname);
    }
}

impl StdDomain {
    /// Like [`resolve_xref`](Domain::resolve_xref), but honours whether
    /// the role site gave an explicit title (`` `Title <target>` ``),
    /// matching upstream's `node['refexplicit']` branch for `ref`.
    pub fn resolve_xref_explicit(
        &self,
        env: &BuildEnvironment,
        fromdocname: &str,
        reftype: &str,
        target: &str,
        has_explicit_title: bool,
    ) -> Option<XrefTarget> {
        if matches!(reftype, "ref" | "numref") {
            let (docname, anchor, sectionname) = self.resolve_ref(target, has_explicit_title)?;
            let title = if sectionname.is_empty() {
                env.get_title(&docname).unwrap_or(&docname).to_string()
            } else {
                sectionname
            };
            return Some(XrefTarget {
                docname,
                anchor,
                title,
            });
        }
        self.resolve_xref(env, fromdocname, reftype, target)
    }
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

    #[test]
    fn seeded_virtual_labels() {
        let domain = StdDomain::new();
        assert_eq!(
            domain.labels.get("genindex"),
            Some(&("genindex".to_string(), String::new(), "Index".to_string()))
        );
        assert!(domain.anonlabels.contains_key("search"));
        assert_eq!(
            domain.labels.get("py-modindex"),
            Some(&(
                "py-modindex".to_string(),
                String::new(),
                "Python Module Index".to_string()
            ))
        );
    }

    #[test]
    fn note_label_and_resolve_ref() {
        let mut env = make_env();
        env.set_title("intro", "Introduction");
        env.std_domain
            .note_label("my-label", "intro", "my-label", "Introduction");
        let target = env
            .std_domain
            .resolve_xref(&env, "other", "ref", "my-label")
            .unwrap();
        assert_eq!(target.docname, "intro");
        assert_eq!(target.title, "Introduction");
    }

    #[test]
    fn resolves_confval_objects() {
        let env = make_env();
        let mut domain = StdDomain::new();
        domain.note_object(
            "confval",
            "root_doc",
            "usage/configuration",
            "confval-root_doc",
        );

        let target = domain
            .resolve_xref(&env, "usage/theming", "confval", "root_doc")
            .unwrap();

        assert_eq!(target.docname, "usage/configuration");
        assert_eq!(target.anchor, "confval-root_doc");
        assert_eq!(target.title, "root_doc");
    }

    #[test]
    fn resolves_program_options_to_primary_anchor() {
        let mut domain = StdDomain::new();
        domain.note_program_option(
            Some("sphinx-apidoc"),
            "--full",
            "man/sphinx-apidoc",
            "cmdoption-sphinx-apidoc-F",
        );

        let target = domain
            .resolve_option_xref(Some("sphinx-apidoc"), "--full")
            .unwrap();

        assert_eq!(target.docname, "man/sphinx-apidoc");
        assert_eq!(target.anchor, "cmdoption-sphinx-apidoc-F");
        assert_eq!(target.title, "--full");
        assert!(
            domain
                .resolve_option_xref(Some("sphinx-build"), "--full")
                .is_none()
        );
    }

    #[test]
    fn resolve_ref_missing_is_none() {
        let env = make_env();
        assert!(
            env.std_domain
                .resolve_xref(&env, "other", "ref", "nope")
                .is_none()
        );
    }

    #[test]
    fn note_term_and_resolve_case_insensitive() {
        let mut env = make_env();
        env.std_domain
            .note_term("Widget", "glossary", "term-widget");
        let target = env
            .std_domain
            .resolve_xref(&env, "other", "term", "widget")
            .unwrap();
        assert_eq!(target.docname, "glossary");
        assert_eq!(target.anchor, "term-widget");
    }

    #[test]
    fn resolve_term_collapses_whitespace_across_source_lines() {
        let mut env = make_env();
        env.std_domain
            .note_term("root document", "glossary", "term-root-document");

        let target = env
            .std_domain
            .resolve_xref(&env, "usage", "term", "root\n    document")
            .unwrap();
        assert_eq!(target.docname, "glossary");
        assert_eq!(target.anchor, "term-root-document");
    }

    #[test]
    fn resolve_term_prefers_a_local_definition_over_the_global_one() {
        let env = make_env();
        let mut domain = StdDomain::new();
        domain.note_term("source directory", "glossary", "term-source-directory");
        domain.note_term(
            "source directory",
            "usage/restructuredtext/directives",
            "term-source-directory",
        );

        let glossary = domain
            .resolve_xref(&env, "glossary", "term", "source directory")
            .unwrap();
        assert_eq!(glossary.docname, "glossary");
        assert_eq!(glossary.anchor, "term-source-directory");

        let directives = domain
            .resolve_xref(
                &env,
                "usage/restructuredtext/directives",
                "term",
                "source directory",
            )
            .unwrap();
        assert_eq!(directives.docname, "usage/restructuredtext/directives");
        assert_eq!(directives.anchor, "term-source-directory");

        let other = domain
            .resolve_xref(&env, "usage/index", "term", "source directory")
            .unwrap();
        assert_eq!(other.docname, "usage/restructuredtext/directives");
    }

    #[test]
    fn resolve_doc_relative_and_absolute() {
        let mut env = make_env();
        env.project.docnames.insert("guide/setup".to_string());
        env.project.docnames.insert("index".to_string());
        env.set_title("guide/setup", "Setup");

        let target = env
            .std_domain
            .resolve_xref(&env, "guide/intro", "doc", "setup")
            .unwrap();
        assert_eq!(target.docname, "guide/setup");
        assert_eq!(target.title, "Setup");

        let target = env
            .std_domain
            .resolve_xref(&env, "guide/intro", "doc", "/index")
            .unwrap();
        assert_eq!(target.docname, "index");
    }

    #[test]
    fn clear_doc_removes_all_entries() {
        let mut domain = StdDomain::new();
        domain.note_label("a", "docA", "a", "A");
        domain.note_term("t", "docA", "term-t");
        domain.note_program_option(Some("prog"), "-x", "docA", "cmdoption-prog-x");
        domain.clear_doc("docA");
        assert!(!domain.labels.contains_key("a"));
        assert!(!domain.anonlabels.contains_key("a"));
        assert!(domain.terms.is_empty());
        assert!(domain.progoptions.is_empty());
    }

    #[test]
    fn explicit_title_ref_uses_anonlabels() {
        let mut env = make_env();
        // A label with no attached section (sectionname empty) is only
        // reachable via the explicit-title lookup path.
        env.std_domain
            .note_label("anon-target", "page", "anon-target", "");
        assert!(
            env.std_domain
                .resolve_xref(&env, "other", "ref", "anon-target")
                .is_none()
        );
        let target = env
            .std_domain
            .resolve_xref_explicit(&env, "other", "ref", "anon-target", true)
            .unwrap();
        assert_eq!(target.docname, "page");
    }

    #[test]
    fn resolves_option_stems_subcommands_and_empty_section_labels() {
        let mut env = make_env();
        env.set_title("guide", "Guide Title");
        // Named label with empty sectionname falls back to page title.
        env.std_domain.labels.insert(
            "bare-label".into(),
            ("guide".into(), "bare-label".into(), String::new()),
        );
        let bare = env
            .std_domain
            .resolve_xref(&env, "index", "ref", "bare-label")
            .unwrap();
        assert_eq!(bare.title, "Guide Title");

        // Option with `=` separator and subcommand prefix.
        env.std_domain
            .note_program_option(Some("cmd"), "--out", "cli", "cmdoption-cmd-out");
        env.std_domain.note_program_option(
            Some("git-commit"),
            "--amend",
            "git",
            "cmdoption-git-commit-amend",
        );

        let eq_opt = env
            .std_domain
            .resolve_option_xref(Some("cmd"), "--out=file.txt")
            .unwrap();
        assert_eq!(eq_opt.anchor, "cmdoption-cmd-out");

        let sub_opt = env
            .std_domain
            .resolve_option_xref(None, "git commit --amend")
            .unwrap();
        assert_eq!(sub_opt.anchor, "cmdoption-git-commit-amend");
    }
}
