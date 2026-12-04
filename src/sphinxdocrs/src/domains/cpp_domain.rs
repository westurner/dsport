//! Rust port of the local C++-domain object registry.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Domain, ObjectEntry, XrefTarget};
use crate::environment::BuildEnvironment;

/// C++ declarations and function parameters registered by the read phase.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CPPDomain {
    /// `(objtype, fullname) -> (docname, anchor, signature)`.
    #[serde(with = "crate::domains::tuple_key_map")]
    pub objects: HashMap<(String, String), (String, String, String)>,
}

impl CPPDomain {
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

    /// Register declarations and parameter targets from parsed C++ signatures.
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
            let Some(("cpp", objtype)) = qualified_type.split_once(':') else {
                continue;
            };
            if ids.is_empty() {
                continue;
            }
            let name_part = if objtype == "function" {
                declaration.split_once('(').map(|(name, _)| name)
            } else {
                declaration.split(['=', '(']).next()
            };
            let Some(name) = name_part
                .and_then(|name| name.split_whitespace().last())
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let qualified_name = cpp_qualified_name(tree, id, name);
            self.note_object(
                objtype,
                qualified_name.clone(),
                docname,
                ids.clone(),
                sig_text.clone(),
            );
            if qualified_name != name {
                self.note_object(objtype, name, docname, ids.clone(), sig_text.clone());
            }
            if !name.starts_with('@') {
                let without_anonymous_scopes = qualified_name
                    .split("::")
                    .filter(|part| !part.starts_with('@'))
                    .collect::<Vec<_>>()
                    .join("::");
                if without_anonymous_scopes != qualified_name {
                    self.note_object(
                        objtype,
                        without_anonymous_scopes,
                        docname,
                        ids.clone(),
                        sig_text.clone(),
                    );
                }
            }
            if objtype != "function" {
                continue;
            }
            let Some(open_paren) = declaration.find('(') else {
                continue;
            };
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
                    format!("{name}::{parameter_name}"),
                    format!("{qualified_name}::{parameter_name}"),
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

    fn lookup(&self, objtypes: &[&str], target: &str) -> Option<(String, String)> {
        for objtype in objtypes {
            if let Some((docname, anchor, _)) =
                self.objects.get(&(objtype.to_string(), target.to_string()))
            {
                return Some((docname.clone(), anchor.clone()));
            }
        }
        let target = strip_template_parameter_prefixes(target);
        for objtype in objtypes {
            if let Some((docname, anchor, _)) =
                self.objects.get(&(objtype.to_string(), target.clone()))
            {
                return Some((docname.clone(), anchor.clone()));
            }
        }
        if target.contains('<') || target.contains('>') {
            return None;
        }
        for objtype in objtypes {
            let mut matches = self.objects.iter().filter(|((kind, name), _)| {
                kind == objtype && name.ends_with(&format!("::{target}"))
            });
            if let Some((_, (docname, anchor, _))) = matches.next()
                && matches.next().is_none()
            {
                return Some((docname.clone(), anchor.clone()));
            }
        }
        None
    }
}

fn cpp_qualified_name(tree: &docutilsrs::doctree::Doctree, node_id: usize, name: &str) -> String {
    fn declaration_name(object_type: &str, signature: &str) -> Option<String> {
        let (_, declaration) = signature.split_once(' ')?;
        let declaration = if matches!(object_type, "function" | "alias") {
            declaration
                .split_once('(')
                .map_or(declaration, |(name, _)| name)
        } else {
            declaration
                .split_once(" : ")
                .map_or(declaration, |(name, _)| name)
                .split(['(', '='])
                .next()?
        };
        declaration.split_whitespace().last().map(str::to_string)
    }

    let mut ancestors = Vec::new();
    let mut parent = tree.node(node_id).parent;
    while let Some(parent_id) = parent {
        if let docutilsrs::doctree::NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(parent_id).kind
            && classes.split_whitespace().any(|class| class == "cpp")
        {
            let parent_type = classes.split_whitespace().last().unwrap_or_default();
            if matches!(
                parent_type,
                "class" | "struct" | "union" | "enum" | "concept"
            ) && let Some(parent_name) = declaration_name(parent_type, sig_text)
            {
                ancestors.push(parent_name);
            }
        }
        parent = tree.node(parent_id).parent;
    }
    ancestors.reverse();

    let mut qualified = Vec::new();
    for ancestor in ancestors {
        extend_cpp_scope(&mut qualified, &ancestor);
    }
    extend_cpp_scope(&mut qualified, name);
    qualified.join("::")
}

fn extend_cpp_scope(scope: &mut Vec<String>, name: &str) {
    let parts = name
        .split("::")
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    if parts.is_empty() {
        return;
    }
    if parts.starts_with(&scope.iter().map(String::as_str).collect::<Vec<_>>()) {
        *scope = parts.into_iter().map(str::to_string).collect();
    } else {
        scope.extend(parts.into_iter().map(str::to_string));
    }
}

fn strip_template_parameter_prefixes(target: &str) -> String {
    let mut target = target.trim();
    loop {
        let Some(rest) = target.strip_prefix("template") else {
            break;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('<') else {
            break;
        };
        let mut depth = 1;
        let mut closing = None;
        for (index, character) in rest.char_indices() {
            match character {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        closing = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(closing) = closing else {
            break;
        };
        target = rest[closing + 1..].trim_start();
    }
    target.to_string()
}

impl Domain for CPPDomain {
    fn name(&self) -> &'static str {
        "cpp"
    }

    fn resolve_xref(
        &self,
        _env: &BuildEnvironment,
        _fromdocname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<XrefTarget> {
        let all_types = &[
            "class",
            "struct",
            "union",
            "enum",
            "enumerator",
            "concept",
            "type",
            "function",
            "member",
            "var",
            "functionParam",
            "templateParam",
        ][..];
        let objtypes = match reftype {
            "func" | "function" => &["function"][..],
            "member" | "var" => &["member", "var", "functionParam", "templateParam"][..],
            "class" => &[
                "class",
                "struct",
                "type",
                "templateParam",
                "union",
                "enum",
                "concept",
            ][..],
            "struct" => &[
                "struct",
                "class",
                "type",
                "templateParam",
                "union",
                "enum",
                "concept",
            ][..],
            "union" => &[
                "union",
                "type",
                "templateParam",
                "class",
                "struct",
                "enum",
                "concept",
            ][..],
            "enum" => &["enum"][..],
            "enumerator" => &["enumerator"][..],
            "concept" => &["concept"][..],
            "templateparam" => &["templateParam"][..],
            "expr" => &[
                "function",
                "member",
                "var",
                "functionParam",
                "templateParam",
                "enumerator",
            ][..],
            "texpr" => &[
                "type",
                "class",
                "struct",
                "union",
                "enum",
                "concept",
                "templateParam",
            ][..],
            "type" => &[
                "type",
                "class",
                "struct",
                "union",
                "enum",
                "concept",
                "templateParam",
                "function",
            ][..],
            "any" => all_types,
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
