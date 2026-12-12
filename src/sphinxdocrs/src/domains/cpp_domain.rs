//! Rust port of the local C++-domain object registry.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::signature::{
    declaration_source_line, function_parameter_range, last_top_level_word, matching_delimiter,
    parameter_name, split_parameters, strip_cpp_attributes, template_parameter_name,
};
use super::{DeclarationOrigin, Domain, ObjectEntry, XrefTarget, duplicate_declaration_warning};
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
    #[serde(default)]
    declaration_origins: Vec<DeclarationOrigin>,
}

fn cpp_function_name_prefix(prefix: &str) -> Option<String> {
    let prefix = prefix.trim_end();
    if let Some(operator) = prefix.rfind("operator") {
        let before_operator = prefix[..operator].trim_end();
        let scope = before_operator
            .split_whitespace()
            .last()
            .filter(|part| part.ends_with("::"))
            .unwrap_or_default();
        return Some(format!("{scope}{}", prefix[operator..].trim()));
    }
    prefix
        .split_whitespace()
        .last()
        .map(|name| name.trim_start_matches(['*', '&']).to_string())
}

fn cpp_function_declaration_name(declaration: &str) -> Option<String> {
    let declaration = strip_cpp_attributes(declaration);
    let (open, _) = function_parameter_range(&declaration)?;
    cpp_function_name_prefix(&declaration[..open])
}

fn call_operator_reference(target: &str) -> Option<String> {
    let operator = target.find("operator()")?;
    let name_end = operator + "operator()".len();
    let suffix = target[name_end..].trim();
    if suffix.is_empty() || suffix == "()" {
        return Some(format!("{}operator()", target[..operator].trim_end()));
    }
    None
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
            self.objects.entry(key).or_insert(value);
        }
    }

    pub fn merge_domaindata(&mut self, other: &Self, docnames: &[String]) {
        for (key, value) in &other.objects {
            if docnames.contains(&value.0) {
                self.objects
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
        }
        for overload in &other.function_overloads {
            if docnames.contains(&overload.docname)
                && !self.function_overloads.contains(overload)
            {
                self.function_overloads.push(overload.clone());
            }
        }
        for origin in &other.declaration_origins {
            if docnames.contains(&origin.docname) && !self.declaration_origins.contains(origin) {
                self.declaration_origins.push(origin.clone());
            }
        }
    }

    /// Register declarations and parameter targets from parsed C++ signatures.
    pub fn note_tree(
        &mut self,
        docname: &str,
        source: &str,
        tree: &docutilsrs::doctree::Doctree,
    ) -> Vec<String> {
        let namespace_contexts = cpp_namespace_contexts(tree);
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
            let Some(("cpp", objtype)) = qualified_type.split_once(':') else {
                continue;
            };
            let objtype = match objtype {
                "enum-class" | "enum-struct" => "enum",
                other => other,
            };
            if ids.is_empty() {
                continue;
            }
            let occurrence = signature_occurrences.entry(sig_text.clone()).or_default();
            let line =
                declaration_source_line(source, sig_text, *occurrence).or(tree.node(id).line);
            *occurrence += 1;
            let cleaned_declaration = strip_cpp_attributes(declaration);
            let name_declaration = cpp_template_introduction_declaration(&cleaned_declaration)
                .unwrap_or(&cleaned_declaration);
            let name = if objtype == "function" {
                cpp_function_declaration_name(declaration)
            } else if name_declaration.trim_start().starts_with("template") {
                last_top_level_word(name_declaration).map(str::to_string)
            } else {
                parameter_name(name_declaration)
                    .or_else(|| last_top_level_word(name_declaration))
                    .map(str::to_string)
            };
            let Some(name) = name else {
                continue;
            };
            let mut scope = namespace_contexts.get(&id).cloned().unwrap_or_default();
            let object_name = cpp_qualified_name(tree, id, &name);
            extend_cpp_scope(&mut scope, &object_name);
            let qualified_name = scope.join("::");
            let template_parameters = cpp_template_parameter_names(sig_text);
            let normalized_name =
                cpp_normalize_unspecialized_template_args(&qualified_name, &template_parameters);
            let mut names = vec![qualified_name.clone()];
            if normalized_name != qualified_name {
                names.push(normalized_name.clone());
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
            let identity_signature = if objtype == "function" {
                sig_text.clone()
            } else {
                String::new()
            };
            if let Some(first) = self.declaration_origins.iter().find(|origin| {
                origin.fullname == qualified_name
                    && (origin.objtype != "function"
                        || objtype != "function"
                        || origin.signature == identity_signature)
            }) {
                warnings.push(duplicate_declaration_warning(
                    "cpp", sig_text, docname, line, first,
                ));
                continue;
            }
            self.declaration_origins.push(DeclarationOrigin {
                objtype: objtype.to_string(),
                fullname: qualified_name.clone(),
                signature: identity_signature,
                docname: docname.to_string(),
                line,
            });
            for parameter in &template_parameters {
                self.note_object(
                    "templateParam",
                    format!("{qualified_name}::{parameter}"),
                    docname,
                    ids.clone(),
                    sig_text.clone(),
                );
                if normalized_name != qualified_name {
                    self.note_object(
                        "templateParam",
                        format!("{normalized_name}::{parameter}"),
                        docname,
                        ids.clone(),
                        sig_text.clone(),
                    );
                }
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
            let Some((open_paren, close_paren)) = function_parameter_range(declaration) else {
                continue;
            };
            for parameter in split_parameters(&declaration[open_paren + 1..close_paren]) {
                let Some(parameter_name) = parameter_name(parameter) else {
                    continue;
                };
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
        warnings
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

    pub(crate) fn object_type_for_target(&self, target: &str) -> Option<&'static str> {
        const OBJECT_TYPES: &[&str] = &[
            "class",
            "struct",
            "union",
            "function",
            "member",
            "var",
            "type",
            "concept",
            "enum",
            "enumerator",
            "functionParam",
            "templateParam",
        ];
        for &object_type in OBJECT_TYPES {
            if self.lookup(&[object_type], target).is_some() {
                return Some(object_type);
            }
        }
        None
    }

    fn lookup_function(&self, target: &str) -> Option<(String, String)> {
        if let Some(name) = call_operator_reference(target)
            && let Some(target) = self.lookup(&["function"], &name)
        {
            return Some(target);
        }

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
                (local_cpp_name(&candidate.name) == local_cpp_name(&requested.name)
                    && candidate.parameters == requested.parameters
                    && candidate.qualifiers == requested.qualifiers)
                    .then(|| (overload.docname.clone(), overload.anchor.clone()))
            });
        }

        let target = target.strip_suffix("()").unwrap_or(target).trim_end();
        self.lookup(&["function"], target)
    }

    fn is_function_target(&self, docname: &str, anchor: &str) -> bool {
        self.objects
            .iter()
            .any(|((objtype, _), (owner, target, _))| {
                objtype == "function" && owner == docname && target == anchor
            })
    }

    fn function_reference_title(&self, env: &BuildEnvironment, target: &str) -> String {
        let add_parentheses = env
            .config
            .get("add_function_parentheses")
            .and_then(|value| value.as_bool())
            .unwrap_or(true);
        let parsed_signature = parse_cpp_function_signature(target);
        let is_signature = parsed_signature
            .as_ref()
            .is_some_and(|signature| signature.is_signature);
        let title = parsed_signature
            .map(|signature| {
                if signature.is_signature {
                    target.trim().to_string()
                } else {
                    signature.name
                }
            })
            .unwrap_or_else(|| target.to_string());
        if is_signature {
            return title;
        }
        if add_parentheses {
            if title.ends_with("operator()") || !title.ends_with("()") {
                format!("{title}()")
            } else {
                title
            }
        } else if title.ends_with("operator()") {
            title
        } else {
            title.strip_suffix("()").unwrap_or(&title).to_string()
        }
    }

    pub(crate) fn resolve_xref_in_scope(
        &self,
        env: &BuildEnvironment,
        fromdocname: &str,
        reftype: &str,
        target: &str,
        scope: &[String],
    ) -> Option<XrefTarget> {
        if !target.contains("::") && !target.starts_with("::") {
            for scope_length in (1..=scope.len()).rev() {
                let contextual_target = format!("{}::{target}", scope[..scope_length].join("::"));
                if let Some(mut resolution) =
                    self.resolve_xref(env, fromdocname, reftype, &contextual_target)
                {
                    resolution.title = if matches!(reftype, "func" | "function")
                        || (reftype == "any"
                            && self.is_function_target(&resolution.docname, &resolution.anchor))
                    {
                        self.function_reference_title(env, target)
                    } else {
                        target.to_string()
                    };
                    return Some(resolution);
                }
            }
        }
        self.resolve_xref(env, fromdocname, reftype, target)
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
                if local_cpp_name(&candidate.name) == local_cpp_name(&requested.name)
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

fn local_cpp_name(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

fn alias_signature(overload: &CppFunctionOverload) -> Option<CppAliasSignature> {
    alias_signature_parts(&overload.signature, &overload.docname, &overload.anchor)
}

fn alias_signature_parts(
    signature: &str,
    docname: &str,
    anchor: &str,
) -> Option<CppAliasSignature> {
    let (qualified_type, declaration) = signature.split_once(' ')?;
    let object_type = qualified_type.strip_prefix("cpp:")?;
    let qualified_name = if object_type == "function" {
        cpp_function_declaration_name(declaration)?
    } else {
        last_top_level_word(declaration)?.to_string()
    };
    let local_name = qualified_name.rsplit("::").next()?;
    let name_start = declaration.rfind(&qualified_name)?;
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
    let mut remaining = signature;
    let mut names = Vec::new();
    while let Some(template_start) = remaining.find("template") {
        let after_template = &remaining[template_start + "template".len()..];
        let Some(open_offset) = after_template.find('<') else {
            break;
        };
        let open_angle = template_start + "template".len() + open_offset;
        let Some(close_angle) = matching_delimiter(remaining, open_angle, '<', '>') else {
            break;
        };
        for parameter in split_parameters(&remaining[open_angle + 1..close_angle]) {
            if let Some(name) = template_parameter_name(parameter) {
                names.push(name.to_string());
            }
        }
        remaining = &remaining[close_angle + 1..];
    }
    names
}

fn cpp_template_introduction_span(declaration: &str) -> Option<(usize, usize)> {
    let mut angle_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    let mut open = None;

    for (index, character) in declaration.char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '<' => angle_depth += 1,
            '>' => angle_depth = angle_depth.saturating_sub(1),
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '{' if angle_depth == 0 && paren_depth == 0 && bracket_depth == 0 => {
                open = Some(index);
                break;
            }
            _ => {}
        }
    }
    let open = open?;
    let concept = declaration[..open].trim();
    if concept.is_empty() || concept.chars().any(char::is_whitespace) {
        return None;
    }
    Some((open, matching_delimiter(declaration, open, '{', '}')?))
}

fn cpp_template_introduction_declaration(declaration: &str) -> Option<&str> {
    let (_, close) = cpp_template_introduction_span(declaration)?;
    let declaration = declaration[close + 1..].trim_start();
    (!declaration.is_empty()).then_some(declaration)
}

fn cpp_qualified_name(tree: &docutilsrs::doctree::Doctree, node_id: usize, name: &str) -> String {
    fn declaration_name(object_type: &str, signature: &str) -> Option<String> {
        let (_, declaration) = signature.split_once(' ')?;
        if object_type == "function" {
            cpp_function_declaration_name(declaration)
        } else {
            let declaration =
                cpp_template_introduction_declaration(declaration).unwrap_or(declaration);
            last_top_level_word(declaration).map(str::to_string)
        }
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
                "class" | "struct" | "union" | "enum" | "enum-class" | "enum-struct" | "concept"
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

fn cpp_normalize_unspecialized_template_args(
    qualified_name: &str,
    template_parameters: &[String],
) -> String {
    let Some((scope, local_name)) = qualified_name.rsplit_once("::") else {
        return qualified_name.to_string();
    };
    if template_parameters.is_empty() {
        return qualified_name.to_string();
    }

    let mut scope_parts = Vec::new();
    let (mut depth, mut start, mut index) = (0usize, 0usize, 0usize);
    while index < scope.len() {
        let Some(character) = scope[index..].chars().next() else {
            break;
        };
        if character == ':' && depth == 0 && scope[index..].starts_with("::") {
            scope_parts.push(&scope[start..index]);
            index += 2;
            start = index;
            continue;
        }
        match character {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
        index += character.len_utf8();
    }
    scope_parts.push(&scope[start..]);

    let normalized_scope = scope_parts
        .iter()
        .map(|part| {
            let Some(open) = part.find('<') else {
                return (*part).to_string();
            };
            let Some(close) = matching_delimiter(part, open, '<', '>') else {
                return (*part).to_string();
            };
            if close + 1 != part.len() {
                return (*part).to_string();
            }
            let arguments = split_parameters(&part[open + 1..close]);
            if !arguments.is_empty()
                && arguments.iter().all(|argument| {
                    template_parameters
                        .iter()
                        .any(|parameter| parameter == argument.trim())
                })
            {
                part[..open].to_string()
            } else {
                (*part).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("::");
    format!("{normalized_scope}::{local_name}")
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
    let signature = strip_cpp_attributes(signature);
    let signature = signature.trim();
    let (open, close) = function_parameter_range(signature)?;
    let name = cpp_function_name_prefix(&signature[..open])?;
    let parameters = split_parameters(&signature[open + 1..close])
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
        let is_function_signature = matches!(reftype, "func" | "function")
            || (reftype == "any"
                && parse_cpp_function_signature(target)
                    .is_some_and(|signature| signature.is_signature));
        let (docname, anchor) = if is_function_signature {
            self.lookup_function(target)?
        } else {
            self.lookup(objtypes, target)?
        };
        let title = if matches!(reftype, "func" | "function")
            || (reftype == "any" && self.is_function_target(&docname, &anchor))
        {
            self.function_reference_title(_env, target)
        } else {
            target.to_string()
        };
        let title = super::display_anonymous_scope(&title);
        Some(XrefTarget {
            docname,
            anchor,
            title,
        })
    }

    fn get_objects(&self) -> Vec<ObjectEntry> {
        self.objects
            .iter()
            .filter(|((objtype, _), _)| objtype != "functionParam" && objtype != "templateParam")
            .map(|((obj_type, name), (docname, anchor, _))| ObjectEntry {
                obj_type: obj_type.clone(),
                name: name.clone(),
                docname: docname.clone(),
                anchor: anchor.clone(),
            })
            .collect()
    }

    fn clear_doc(&mut self, docname: &str) {
        self.declaration_origins
            .retain(|origin| origin.docname != docname);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_domaindata_call_operator_templates_and_void_params() {
        let mut a = CPPDomain::new();
        let mut b = CPPDomain::new();
        b.note_object("class", "Foo", "doc1", "Foo", "class Foo");
        b.note_object("class", "Bar", "doc2", "Bar", "class Bar");
        b.declaration_origins.push(DeclarationOrigin {
            objtype: "class".into(),
            fullname: "Foo".into(),
            signature: "class Foo".into(),
            docname: "doc1".into(),
            line: Some(1),
        });
        b.declaration_origins.push(DeclarationOrigin {
            objtype: "class".into(),
            fullname: "Bar".into(),
            signature: "class Bar".into(),
            docname: "doc2".into(),
            line: Some(2),
        });
        a.merge_domaindata(&b, &["doc1".into()]);
        a.merge_domaindata(&b, &["doc1".into()]);
        assert!(a.objects.contains_key(&("class".into(), "Foo".into())));
        assert!(!a.objects.contains_key(&("class".into(), "Bar".into())));

        assert_eq!(
            call_operator_reference("Foo::operator()").as_deref(),
            Some("Foo::operator()")
        );
        assert!(call_operator_reference("Foo::operator()(int)").is_none());

        assert!(cpp_template_introduction_declaration("Bad Concept{T} void f()").is_none());
        assert_eq!(
            cpp_normalize_unspecialized_template_args("Box<T>*::f", &["T".into()]),
            "Box<T>*::f"
        );
        assert_eq!(
            cpp_normalize_unspecialized_template_args("Box<U>::f", &["T".into()]),
            "Box<U>::f"
        );
        assert_eq!(
            cpp_function_declaration_name("void f(void)").as_deref(),
            Some("f")
        );
    }
}
