//! Rust port of the local C-domain object registry.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Domain, ObjectEntry, XrefTarget};
use crate::environment::BuildEnvironment;

fn without_anonymous_scopes(name: &str) -> String {
    name.split('.')
        .filter(|part| !part.starts_with('@'))
        .collect::<Vec<_>>()
        .join(".")
}

/// C declarations and function parameters registered by the read phase.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CDomain {
    /// `(objtype, fullname) -> (docname, anchor, signature)`.
    #[serde(with = "crate::domains::tuple_key_map")]
    pub objects: HashMap<(String, String), (String, String, String)>,
}

impl CDomain {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn note_object(
        &mut self,
        objtype: impl Into<String>,
        fullname: impl Into<String>,
        docname: impl Into<String>,
        anchor: impl Into<String>,
        signature: impl Into<String>,
    ) {
        self.objects.insert(
            (objtype.into(), fullname.into()),
            (docname.into(), anchor.into(), signature.into()),
        );
    }

    /// Register declarations and parameter targets from parsed C signatures.
    pub fn note_tree(&mut self, docname: &str, tree: &docutilsrs::doctree::Doctree) {
        for id in 0..tree.nodes_len() {
            let docutilsrs::doctree::NodeKind::ObjectDescription { ids, sig_text, .. } =
                &tree.node(id).kind
            else {
                continue;
            };
            let Some((qualified_type, declaration)) = sig_text.split_once(' ') else {
                continue;
            };
            let Some(("c", objtype)) = qualified_type.split_once(':') else {
                continue;
            };
            if ids.is_empty() {
                continue;
            }
            let fullname = ids.strip_prefix("c.").unwrap_or(ids).to_string();
            self.note_object(
                objtype,
                fullname.clone(),
                docname,
                ids.clone(),
                sig_text.clone(),
            );
            if objtype != "function" {
                continue;
            }
            let Some(open_paren) = declaration.find('(') else {
                continue;
            };
            let function_name = declaration[..open_paren]
                .split_whitespace()
                .last()
                .unwrap_or_default();
            let Some(parameters) = declaration[open_paren + 1..].split_once(')') else {
                continue;
            };
            for parameter in parameters.0.split(',') {
                let parameter = parameter.split('=').next().unwrap_or(parameter).trim();
                let parameter_name = parameter
                    .split_whitespace()
                    .last()
                    .unwrap_or_default()
                    .trim_start_matches(['*', '&'])
                    .trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_');
                if parameter_name.is_empty() || parameter_name == "void" {
                    continue;
                }
                for alias in [
                    parameter_name.to_string(),
                    format!("{function_name}.{parameter_name}"),
                    format!("{fullname}.{parameter_name}"),
                ] {
                    self.note_object(
                        "functionParam",
                        alias,
                        docname,
                        ids.clone(),
                        sig_text.clone(),
                    );
                }
            }
        }
    }

    fn lookup_entry(&self, objtypes: &[&str], target: &str) -> Option<(String, String, String)> {
        for objtype in objtypes {
            if let Some((docname, anchor, signature)) =
                self.objects.get(&(objtype.to_string(), target.to_string()))
            {
                return Some((docname.clone(), anchor.clone(), signature.clone()));
            }
        }
        let short_target = target.trim_start_matches('.');
        for objtype in objtypes {
            let mut matches = self.objects.iter().filter(|((kind, name), _)| {
                let without_anonymous = without_anonymous_scopes(name);
                kind == objtype
                    && (name == short_target
                        || name.ends_with(&format!(".{short_target}"))
                        || name.ends_with(&format!("::{short_target}"))
                        || without_anonymous == short_target
                        || without_anonymous.ends_with(&format!(".{short_target}")))
            });
            if let Some((_, (docname, anchor, signature))) = matches.next()
                && matches.next().is_none()
            {
                return Some((docname.clone(), anchor.clone(), signature.clone()));
            }
        }
        None
    }

    fn lookup(&self, objtypes: &[&str], target: &str) -> Option<(String, String)> {
        self.lookup_entry(objtypes, target)
            .map(|(docname, anchor, _)| (docname, anchor))
    }

    pub(crate) fn alias_signature(
        &self,
        target: &str,
        scope: Option<&str>,
    ) -> Option<(String, String, String)> {
        let objtypes = [
            "function",
            "member",
            "var",
            "functionParam",
            "type",
            "struct",
            "union",
            "enum",
            "enumerator",
            "macro",
        ];
        if !target.starts_with('.')
            && let Some(scope) = scope
            && let Some(entry) = self.lookup_entry(&objtypes, &format!("{scope}.{target}"))
        {
            return Some(entry);
        }
        self.lookup_entry(&objtypes, target)
    }
}

impl Domain for CDomain {
    fn name(&self) -> &'static str {
        "c"
    }

    fn resolve_xref(
        &self,
        _env: &BuildEnvironment,
        _fromdocname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<XrefTarget> {
        let objtypes = match reftype {
            "func" | "function" => &["function"][..],
            "member" | "var" | "data" => &["member", "var", "functionParam"][..],
            "type" => &["type", "struct", "union", "enum", "function"][..],
            "struct" => &["struct", "type"][..],
            "union" => &["union", "type"][..],
            "enum" => &["enum", "type"][..],
            "enumerator" => &["enumerator"][..],
            "macro" => &["macro"][..],
            "any" => &[
                "function",
                "member",
                "var",
                "functionParam",
                "type",
                "struct",
                "union",
                "enum",
                "enumerator",
                "macro",
            ][..],
            _ => &[][..],
        };
        let (docname, anchor) = self.lookup(objtypes, target)?;
        Some(XrefTarget {
            docname,
            anchor,
            title: target.to_string(),
        })
    }

    fn get_objects(&self) -> Vec<ObjectEntry> {
        self.objects
            .iter()
            .filter(|((objtype, _), _)| objtype != "functionParam")
            .map(|((obj_type, name), (docname, anchor, _))| ObjectEntry {
                obj_type: obj_type.clone(),
                name: name.clone(),
                docname: docname.clone(),
                anchor: anchor.clone(),
            })
            .collect()
    }

    fn clear_doc(&mut self, docname: &str) {
        self.objects.retain(|_, (owner, _, _)| owner != docname);
    }
}
