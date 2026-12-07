//! Rust port of the local C++-domain object registry.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Domain, ObjectEntry, XrefTarget};
use crate::environment::BuildEnvironment;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CppFunctionOverload {
    names: Vec<String>,
    docname: String,
    anchor: String,
    signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CppAliasSignature {
    pub signature: String,
    pub name_start: usize,
    pub name_end: usize,
    pub docname: String,
    pub anchor: String,
}

/// C++ declarations and function parameters registered by the read phase.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CPPDomain {
    /// `(objtype, fullname) -> (docname, anchor, signature)`.
    #[serde(with = "crate::domains::tuple_key_map")]
    pub objects: HashMap<(String, String), (String, String, String)>,
    #[serde(default)]
    function_overloads: Vec<CppFunctionOverload>,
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
        let objtype = objtype.into();
        let key = (objtype.clone(), fullname.into());
        let value = (docname.into(), anchor.into(), signature.into());
        if objtype == "function" {
            // An unqualified overload reference selects the first declaration.
            self.objects.entry(key).or_insert(value);
        } else {
            self.objects.insert(key, value);
        }
    }

    /// Register declarations and parameter targets from parsed C++ signatures.
    pub fn note_tree(&mut self, docname: &str, tree: &docutilsrs::doctree::Doctree) {
        let namespace_contexts = cpp_namespace_contexts(tree);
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
            let mut scope = namespace_contexts.get(&id).cloned().unwrap_or_default();
            let object_name = cpp_qualified_name(tree, id, name);
            extend_cpp_scope(&mut scope, &object_name);
            let qualified_name = scope.join("::");
            let mut names = vec![qualified_name.clone()];
            if qualified_name != name {
                names.push(name.to_string());
            }
            if !name.starts_with('@') {
                let without_anonymous_scopes = qualified_name
                    .split("::")
                    .filter(|part| !part.starts_with('@'))
                    .collect::<Vec<_>>()
                    .join("::");
                if without_anonymous_scopes != qualified_name
                    && !names.contains(&without_anonymous_scopes)
                {
                    names.push(without_anonymous_scopes);
                }
            }
            for parameter in cpp_template_parameter_names(sig_text) {
                self.note_object(
                    "templateParam",
                    format!("{qualified_name}::{parameter}"),
                    docname,
                    ids.clone(),
                    sig_text.clone(),
                );
            }
            if objtype == "function" {
                let overload = CppFunctionOverload {
                    names: names.clone(),
                    docname: docname.to_string(),
                    anchor: ids.clone(),
                    signature: sig_text.clone(),
                };
                if !self.function_overloads.contains(&overload) {
                    self.function_overloads.push(overload);
                }
            }
            for name in names {
                self.note_object(objtype, name, docname, ids.clone(), sig_text.clone());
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

    fn lookup_function(&self, target: &str) -> Option<(String, String)> {
        if let Some(requested) = parse_cpp_function_signature(target)
            && requested.is_signature
        {
            return self.function_overloads.iter().find_map(|overload| {
                let name_matches = overload.names.iter().any(|name| {
                    name == &requested.name
                        || name
                            .strip_suffix(&requested.name)
                            .is_some_and(|prefix| prefix.ends_with("::"))
                });
                if !name_matches {
                    return None;
                }
                let declaration = overload.signature.strip_prefix("cpp:function ")?;
                let candidate = parse_cpp_function_signature(declaration)?;
                (candidate.name
                    == requested
                        .name
                        .rsplit("::")
                        .next()
                        .unwrap_or(&requested.name)
                    && candidate.parameters == requested.parameters
                    && candidate.qualifiers == requested.qualifiers)
                    .then(|| (overload.docname.clone(), overload.anchor.clone()))
            });
        }

        let target = target.strip_suffix("()").unwrap_or(target).trim_end();
        self.lookup(&["function"], target)
    }

    pub(crate) fn alias_signatures(&self, target: &str) -> Vec<CppAliasSignature> {
        let target = target.trim();
        if let Some(requested) = parse_cpp_function_signature(target)
            && requested.is_signature
        {
            let function_signatures = self.function_overloads.iter().filter_map(|overload| {
                let name_matches = overload.names.iter().any(|name| {
                    name == &requested.name
                        || name
                            .strip_suffix(&requested.name)
                            .is_some_and(|prefix| prefix.ends_with("::"))
                });
                if !name_matches {
                    return None;
                }
                let declaration = overload.signature.strip_prefix("cpp:function ")?;
                let candidate = parse_cpp_function_signature(declaration)?;
                if candidate.name
                    == requested
                        .name
                        .rsplit("::")
                        .next()
                        .unwrap_or(&requested.name)
                    && candidate.parameters == requested.parameters
                    && candidate.qualifiers == requested.qualifiers
                {
                    alias_signature(overload)
                } else {
                    None
                }
            });
            let matches = function_signatures.collect::<Vec<_>>();
            if !matches.is_empty() {
                return matches;
            }
        } else {
            let function_signatures = self.function_overloads.iter().filter_map(|overload| {
                let matches = overload
                    .names
                    .iter()
                    .any(|name| cpp_name_matches(name, target));
                if matches {
                    alias_signature(overload)
                } else {
                    None
                }
            });
            let matches = function_signatures.collect::<Vec<_>>();
            if !matches.is_empty() {
                return matches;
            }
        }

        for objtype in [
            "function",
            "member",
            "var",
            "class",
            "struct",
            "union",
            "enum",
            "concept",
            "type",
            "enumerator",
        ] {
            if let Some((docname, anchor, signature)) =
                self.objects.get(&(objtype.to_string(), target.to_string()))
            {
                if let Some(alias) = alias_signature_parts(signature, docname, anchor) {
                    return vec![alias];
                }
            }
        }
        Vec::new()
    }
}

fn cpp_name_matches(candidate: &str, target: &str) -> bool {
    candidate == target
        || candidate
            .strip_suffix(target)
            .is_some_and(|prefix| prefix.ends_with("::"))
}

fn alias_signature(overload: &CppFunctionOverload) -> Option<CppAliasSignature> {
    alias_signature_parts(&overload.signature, &overload.docname, &overload.anchor)
}

fn alias_signature_parts(
    signature: &str,
    docname: &str,
    anchor: &str,
) -> Option<CppAliasSignature> {
    let (_, declaration) = signature.split_once(' ')?;
    let name_end = declaration.find(['(', '=']).unwrap_or(declaration.len());
    let qualified_name = declaration[..name_end].split_whitespace().last()?;
    let local_name = qualified_name.rsplit("::").next()?;
    let name_start = declaration[..name_end].rfind(qualified_name)?;
    let mut display_signature = declaration.to_string();
    display_signature.replace_range(name_start..name_start + qualified_name.len(), local_name);
    Some(CppAliasSignature {
        signature: display_signature,
        name_start,
        name_end: name_start + local_name.len(),
        docname: docname.to_string(),
        anchor: anchor.to_string(),
    })
}

pub(crate) fn cpp_template_parameter_names(signature: &str) -> Vec<String> {
    let Some(template_start) = signature.find("template") else {
        return Vec::new();
    };
    let Some(open_angle) = signature[template_start..]
        .find('<')
        .map(|offset| template_start + offset)
    else {
        return Vec::new();
    };
    let mut depth = 1usize;
    let mut close_angle = None;
    for (offset, character) in signature[open_angle + 1..].char_indices() {
        match character {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    close_angle = Some(open_angle + 1 + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close_angle) = close_angle else {
        return Vec::new();
    };

    let parameters = &signature[open_angle + 1..close_angle];
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (offset, character) in parameters.char_indices().chain(std::iter::once((
        parameters.len(),
        ',',
    ))) {
        match character {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let parameter = parameters[start..offset]
                    .split('=')
                    .next()
                    .unwrap_or_default()
                    .trim();
                if let Some(name) = parameter.split_whitespace().last() {
                    let name = name
                        .trim_start_matches("...")
                        .trim_end_matches("...")
                        .trim_matches(['*', '&']);
                    if !name.is_empty()
                        && name.chars().all(|character| {
                            character == '_' || character.is_ascii_alphanumeric()
                        })
                    {
                        names.push(name.to_string());
                    }
                }
                start = offset + character.len_utf8();
            }
            _ => {}
        }
    }
    names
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

fn cpp_namespace_contexts(tree: &docutilsrs::doctree::Doctree) -> HashMap<usize, Vec<String>> {
    let mut contexts = HashMap::new();
    let mut namespace = Vec::new();
    let mut stack = Vec::new();

    for node_id in 0..tree.nodes_len() {
        let docutilsrs::doctree::NodeKind::ObjectDescription {
            classes, sig_text, ..
        } = &tree.node(node_id).kind
        else {
            continue;
        };
        if !classes.split_whitespace().any(|class| class == "cpp") {
            continue;
        }
        let object_type = classes.split_whitespace().last().unwrap_or_default();
        match object_type {
            "namespace-pop" => namespace = stack.pop().unwrap_or_default(),
            "namespace-push" | "namespace" => {
                let Some((_, declaration)) = sig_text.split_once(' ') else {
                    continue;
                };
                let Some(name) = declaration
                    .split(['=', '('])
                    .next()
                    .and_then(|declaration| declaration.split_whitespace().last())
                else {
                    continue;
                };
                let parts = name
                    .split("::")
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                if object_type == "namespace-push" {
                    stack.push(namespace.clone());
                    extend_cpp_scope(&mut namespace, &parts.join("::"));
                } else {
                    namespace = parts;
                }
            }
            _ => {
                contexts.insert(node_id, namespace.clone());
            }
        }
    }

    contexts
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

struct ParsedCppFunctionSignature {
    name: String,
    parameters: Vec<String>,
    qualifiers: String,
    is_signature: bool,
}

fn parse_cpp_function_signature(signature: &str) -> Option<ParsedCppFunctionSignature> {
    let signature = signature.trim();
    let open = signature.find('(')?;
    let close = matching_cpp_parenthesis(signature, open)?;
    let name = signature[..open]
        .split_whitespace()
        .last()?
        .trim()
        .to_string();
    let parameters = split_cpp_parameters(&signature[open + 1..close])
        .into_iter()
        .map(normalize_cpp_parameter)
        .collect::<Vec<_>>();
    let parameters = if parameters.len() == 1 && parameters[0] == "void" {
        Vec::new()
    } else {
        parameters
    };
    let qualifiers = signature[close + 1..]
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let is_signature = signature[..open].split_whitespace().count() > 1
        || !parameters.is_empty()
        || !qualifiers.is_empty();
    Some(ParsedCppFunctionSignature {
        name,
        parameters,
        qualifiers,
        is_signature,
    })
}

fn matching_cpp_parenthesis(source: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, character) in source[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_cpp_parameters(parameters: &str) -> Vec<&str> {
    if parameters.trim().is_empty() {
        return Vec::new();
    }
    let mut result = Vec::new();
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut start = 0;
    for (index, character) in parameters.char_indices() {
        match character {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            ',' if angle == 0 && paren == 0 && bracket == 0 && brace == 0 => {
                result.push(parameters[start..index].trim());
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    result.push(parameters[start..].trim());
    result
}

fn normalize_cpp_parameter(parameter: &str) -> String {
    const TYPE_WORDS: &[&str] = &[
        "auto", "bool", "char", "char8_t", "char16_t", "char32_t", "double", "float", "int",
        "long", "short", "signed", "unsigned", "void", "wchar_t",
    ];

    let parameter = parameter.split('=').next().unwrap_or(parameter).trim();
    let mut words = parameter
        .split_whitespace()
        .map(str::to_string)
        .collect::<Vec<_>>();
    if words.len() > 1 {
        let last = words.last().cloned().unwrap_or_default();
        let pointer_prefix = last
            .chars()
            .take_while(|ch| matches!(ch, '*' | '&'))
            .count();
        let candidate = &last[pointer_prefix..];
        let is_identifier = candidate
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
            && candidate
                .chars()
                .all(|ch| ch == '_' || ch.is_ascii_alphanumeric());
        if is_identifier && !TYPE_WORDS.contains(&candidate) {
            words.pop();
            if pointer_prefix > 0 {
                if let Some(previous) = words.last_mut() {
                    previous.push_str(&last[..pointer_prefix]);
                } else {
                    words.push(last[..pointer_prefix].to_string());
                }
            }
        }
    }
    words.concat()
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
        let (docname, anchor) = if matches!(reftype, "func" | "function") {
            self.lookup_function(target)?
        } else {
            self.lookup(objtypes, target)?
        };
        Some(XrefTarget {
            docname,
            anchor,
            title: target.to_string(),
        })
    }

    fn get_objects(&self) -> Vec<ObjectEntry> {
        self.objects
            .iter()
            .filter(|((objtype, _), _)| {
                objtype != "functionParam" && objtype != "templateParam"
            })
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
        self.function_overloads
            .retain(|overload| overload.docname != docname);
        for overload in self.function_overloads.clone() {
            for name in overload.names {
                self.note_object(
                    "function",
                    name,
                    overload.docname.clone(),
                    overload.anchor.clone(),
                    overload.signature.clone(),
                );
            }
        }
    }
}
