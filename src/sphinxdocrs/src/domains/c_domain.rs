//! Rust port of the local C-domain object registry.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::signature::{declaration_source_line, function_parameter_range, split_parameters};
use super::{DeclarationOrigin, Domain, ObjectEntry, XrefTarget, duplicate_declaration_warning};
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
    #[serde(default)]
    declaration_origins: Vec<DeclarationOrigin>,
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
        self.objects
            .entry((objtype.into(), fullname.into()))
            .or_insert_with(|| (docname.into(), anchor.into(), signature.into()));
    }

    /// Register declarations and parameter targets from parsed C signatures.
    pub fn note_tree(
        &mut self,
        docname: &str,
        source: &str,
        tree: &docutilsrs::doctree::Doctree,
        id_attributes: &[String],
        paren_attributes: &[String],
        extra_keywords: &[String],
    ) -> Vec<String> {
        let mut warnings = Vec::new();
        let mut signature_occurrences = HashMap::<String, usize>::new();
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
            let attributed_declaration = crate::domains::strip_cpp_attributes(declaration);
            let occurrence = signature_occurrences.entry(sig_text.clone()).or_default();
            let line =
                declaration_source_line(source, sig_text, *occurrence).or(tree.node(id).line);
            *occurrence += 1;
            let declaration = match crate::domains::strip_c_user_attributes(
                &attributed_declaration,
                objtype,
                id_attributes,
                paren_attributes,
            ) {
                Ok(declaration) => declaration,
                Err(error) => {
                    warnings.push(format!(
                        "{docname}:{}: WARNING: Invalid C {objtype} declaration ({error}): {sig_text}",
                        line.unwrap_or_default()
                    ));
                    continue;
                }
            };
            let declared_name =
                crate::domains::c_declared_identifier(&declaration, objtype, objtype == "function");
            if let Some(name) = declared_name
                && extra_keywords.iter().any(|keyword| keyword == name)
            {
                warnings.push(format!(
                    "{docname}:{}: WARNING: Invalid C {objtype} declaration (user-defined keyword {name}): {sig_text}",
                    line.unwrap_or_default()
                ));
                continue;
            }
            let function_parameters = if objtype == "function" {
                let Some((open_paren, close_paren)) = function_parameter_range(&declaration) else {
                    warnings.push(format!(
                        "{docname}:{}: WARNING: Invalid C function declaration (expected parameter list): {sig_text}",
                        line.unwrap_or_default()
                    ));
                    continue;
                };
                let parameters = split_parameters(&declaration[open_paren + 1..close_paren]);
                let mut invalid_parameter = false;
                for parameter in &parameters {
                    if let Some(name) = crate::domains::c_parameter_identifier(parameter)
                        && extra_keywords.iter().any(|keyword| keyword == name)
                    {
                        warnings.push(format!(
                            "{docname}:{}: WARNING: Invalid C function parameter (user-defined keyword {name}): {sig_text}",
                            line.unwrap_or_default()
                        ));
                        invalid_parameter = true;
                    }
                }
                if invalid_parameter {
                    continue;
                }
                Some((&declaration[..open_paren], parameters))
            } else {
                None
            };
            if ids.is_empty() {
                continue;
            }
            let fullname = ids.strip_prefix("c.").unwrap_or(ids).to_string();
            if let Some(first) = self
                .declaration_origins
                .iter()
                .find(|origin| origin.objtype == objtype && origin.fullname == fullname)
            {
                warnings.push(duplicate_declaration_warning(
                    "c", sig_text, docname, line, first,
                ));
                continue;
            }
            self.declaration_origins.push(DeclarationOrigin {
                objtype: objtype.to_string(),
                fullname: fullname.clone(),
                signature: sig_text.clone(),
                docname: docname.to_string(),
                line,
            });
            self.note_object(
                objtype,
                fullname.clone(),
                docname,
                ids.clone(),
                sig_text.clone(),
            );
            let Some((function_declaration, parameters)) = function_parameters else {
                continue;
            };
            let function_name = function_declaration
                .split_whitespace()
                .last()
                .unwrap_or_default();
            for parameter in parameters {
                let Some(parameter_name) = crate::domains::c_parameter_identifier(parameter) else {
                    continue;
                };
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
        warnings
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
            title: super::display_anonymous_scope(target),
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
        self.declaration_origins
            .retain(|origin| origin.docname != docname);
    }
}

#[cfg(test)]
mod tests {
    use super::CDomain;
    use crate::domains::Domain;

    #[test]
    fn alias_signature_and_lookup_cover_scope_suffix_and_attribute_warnings() {
        let mut domain = CDomain::new();
        domain.note_object("type", "MyScope.Widget", "api", "c.MyScope.Widget", "typedef int Widget");
        domain.note_object("struct", "Other::Node", "api", "c.Other.Node", "struct Node");
        domain.note_object("struct", "Dup::Node", "api", "c.Dup.Node", "struct Node");

        // Scope-qualified alias lookup succeeds; dotted target falls back to global lookup.
        let scoped = domain.alias_signature("Widget", Some("MyScope")).unwrap();
        assert_eq!(scoped.1, "c.MyScope.Widget");
        assert!(domain.alias_signature(".Widget", Some("MyScope")).is_some());
        // Ambiguous suffix across Other::Node and Dup::Node returns None.
        assert!(domain.alias_signature("Node", None).is_none());

        // Missing identifier after stripped user attribute produces a warning,
        // and function declaration without `(` triggers expected parameter list warning.
        let tree = docutilsrs::parse_rst_with_source(
            ".. c:var:: MY_ATTR\n\n.. c:function:: int bad_fn\n",
            "api",
        );
        let warnings = domain.note_tree(
            "api",
            ".. c:var:: MY_ATTR\n\n.. c:function:: int bad_fn\n",
            &tree,
            &["MY_ATTR".into()],
            &[],
            &[],
        );
        assert!(warnings
            .iter()
            .any(|w| w.contains("Expected identifier in declarator.")));
        assert!(warnings
            .iter()
            .any(|w| w.contains("expected parameter list")));
        assert!(domain.resolve_xref(&crate::environment::BuildEnvironment::new(
            crate::config::SphinxConfig::new_defaults(),
            crate::environment::EnvProject::new(std::path::Path::new("/tmp"), &[(".rst", "restructuredtext")]),
            "/tmp",
            "/tmp/dt",
        ), "index", "unknown", "Widget").is_none());
    }
}
