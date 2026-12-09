//! Lean source analysis through the pinned Arborium Lean grammar.
//!
//! Arborium/tree-sitter owns syntax structure and byte ranges here. The
//! lowering code intentionally keeps parser node types out of the public
//! declaration model so grammar upgrades can be versioned and snapshot-tested.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use arborium::tree_sitter::{Language, Node, Parser, Tree};

use super::{
    AnalysisDiagnostic, AnalysisError, AnalysisSnapshot, DeclarationKind, DiagnosticSeverity,
    SourceAnalysisRequest, SourceAnalyzer, SourceDeclaration, SourceLanguage, SourcePosition,
    SourceSpan, Visibility, normalize_text,
};

pub const BACKEND: &str = "arborium-lean";
pub const BACKEND_VERSION: &str = "2.18.2";

/// Syntax analyzer for one or more Lean source files.
#[derive(Debug, Clone, Default)]
pub struct ArboriumLeanAnalyzer;

impl SourceAnalyzer for ArboriumLeanAnalyzer {
    fn analyze(&self, request: &SourceAnalysisRequest) -> Result<AnalysisSnapshot, AnalysisError> {
        let files = source_files(request)?;
        if files.is_empty() {
            return Err(AnalysisError::BackendUnavailable {
                backend: BACKEND.to_string(),
                message: format!(
                    "no .lean source files found under {}",
                    request.source_root.display()
                ),
            });
        }

        let mut declarations = Vec::new();
        let mut diagnostics = Vec::new();
        let mut hash_input = Vec::new();
        for path in files {
            let bytes = fs::read(&path).map_err(|error| AnalysisError::Io {
                path: path.display().to_string(),
                message: error.to_string(),
            })?;
            hash_input.extend_from_slice(&bytes);
            let source = String::from_utf8_lossy(&bytes)
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            let mut parser = Parser::new();
            let language = Language::new(arborium_lean::language());
            parser
                .set_language(&language)
                .map_err(|error| AnalysisError::BackendUnavailable {
                    backend: BACKEND.to_string(),
                    message: error.to_string(),
                })?;
            let tree =
                parser
                    .parse(source.as_bytes(), None)
                    .ok_or_else(|| AnalysisError::Parse {
                        backend: BACKEND.to_string(),
                        message: format!("{}: parser returned no tree", path.display()),
                    })?;
            if tree.root_node().has_error() {
                diagnostics.push(AnalysisDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    backend: BACKEND.to_string(),
                    message: "Lean source contains recoverable syntax errors".to_string(),
                    source: Some(file_span(&path, &source)),
                    declaration: None,
                });
            }
            let module_name = module_name(&request.source_root, &path);
            let mut walker = Walker {
                source: &source,
                path: &path,
                declarations: &mut declarations,
                seen: BTreeSet::new(),
                include_private: request.include_private,
            };
            walker.visit(tree, module_name.as_deref());
        }

        let mut snapshot = AnalysisSnapshot::new(
            SourceLanguage::Lean,
            BACKEND,
            BACKEND_VERSION,
            &request.source_root,
            format_hash(&hash_input),
            declarations,
            diagnostics,
        );
        snapshot.set_request_identity(request);
        Ok(snapshot)
    }

    fn cache_identity(&self, request: &SourceAnalysisRequest) -> String {
        format!(
            "lean-source-v1:{BACKEND_VERSION}:{}:toolchain={}",
            request.cache_identity(),
            super::lean_workspace_config_hash(&request.source_root)
        )
    }
}

struct Walker<'a> {
    source: &'a str,
    path: &'a Path,
    declarations: &'a mut Vec<SourceDeclaration>,
    seen: BTreeSet<(usize, DeclarationKind, String)>,
    include_private: bool,
}

impl<'a> Walker<'a> {
    fn visit(&mut self, tree: Tree, module_name: Option<&str>) {
        self.visit_children_with_scope(tree.root_node(), module_name, None, None, None, false);
    }

    fn visit_children_with_scope(
        &mut self,
        parent: Node<'_>,
        namespace: Option<&str>,
        section: Option<&str>,
        inherited_attrs: Option<&str>,
        doc_anchor_byte: Option<usize>,
        inherited_private: bool,
    ) {
        let mut cur_namespace = namespace.map(str::to_string);
        let mut cur_section = section.map(str::to_string);

        for index in 0..parent.child_count() {
            let Some(child) = parent.child(index as u32) else {
                continue;
            };
            let child_kind = child.kind();

            // Handle flat sibling `end [Name]` commands if tree-sitter flattened a scope.
            if let Some(end_name) = parse_end_command(self.source_slice(child)) {
                if cur_section.is_some()
                    && (end_name.is_none()
                        || cur_section
                            .as_deref()
                            .is_some_and(|s| end_name.as_deref() == Some(s.rsplit('.').next().unwrap_or(s)) || end_name.as_deref() == Some(s)))
                {
                    cur_section = None;
                } else if cur_namespace.is_some() {
                    if let Some(target) = end_name {
                        let ns = cur_namespace.as_deref().unwrap_or_default();
                        if let Some(stripped) = ns.strip_suffix(&format!(".{target}")) {
                            cur_namespace = (!stripped.is_empty()).then(|| stripped.to_string());
                        } else if ns == target {
                            cur_namespace = None;
                        }
                    } else {
                        cur_namespace = cur_namespace
                            .as_deref()
                            .and_then(|ns| ns.rsplit_once('.').map(|(p, _)| p.to_string()));
                    }
                }
                continue;
            }

            if child_kind == "declaration" {
                let before_attrs = attributes_before(self.source, child.start_byte());
                let child_attrs = extract_child_attributes(self.source, child);
                let decl_attrs = match (before_attrs, child_attrs) {
                    (Some(b), Some(c)) if b != c => Some(format!("{b}\n{c}")),
                    (Some(b), _) => Some(b),
                    (None, Some(c)) => Some(c),
                    (None, None) => None,
                };
                let decl_private = header_keyword_and_privacy(self.source_slice(child))
                    .is_some_and(|(_, is_priv)| is_priv);
                self.visit_children_with_scope(
                    child,
                    cur_namespace.as_deref(),
                    cur_section.as_deref(),
                    decl_attrs.as_deref(),
                    Some(child.start_byte()),
                    inherited_private || decl_private,
                );
                continue;
            }

            if child_kind == "attributes" || child_kind == "comment" || child_kind == "import" {
                continue;
            }

            if child_kind == "namespace" {
                let slice = self.source_slice(child);
                if let Some(name) = declaration_name_for_kind(slice, "namespace") {
                    let full_name = if cur_section.is_none()
                        && cur_namespace
                            .as_deref()
                            .is_some_and(|current| current.rsplit('.').next() == Some(name.as_str()))
                    {
                        cur_namespace.clone().unwrap_or_default()
                    } else {
                        qualified_name(cur_namespace.as_deref(), cur_section.as_deref(), &name)
                    };
                    self.record_declaration(
                        child,
                        "namespace",
                        &full_name,
                        false,
                        inherited_attrs,
                        doc_anchor_byte.unwrap_or(child.start_byte()),
                    );
                    if child.child_by_field_name("body").is_some()
                        || has_matching_end_child(self.source, child)
                    {
                        self.visit_children_with_scope(
                            child,
                            Some(&full_name),
                            cur_section.as_deref(),
                            None,
                            None,
                            false,
                        );
                    } else {
                        cur_namespace = Some(full_name);
                    }
                    continue;
                }
            }

            if child_kind == "section" {
                let slice = self.source_slice(child);
                if let Some(name) = declaration_name_for_kind(slice, "section") {
                    let full_name =
                        qualified_name(cur_namespace.as_deref(), cur_section.as_deref(), &name);
                    self.record_declaration(
                        child,
                        "section",
                        &full_name,
                        false,
                        inherited_attrs,
                        doc_anchor_byte.unwrap_or(child.start_byte()),
                    );
                    self.visit_children_with_scope(
                        child,
                        cur_namespace.as_deref(),
                        Some(&full_name),
                        None,
                        None,
                        false,
                    );
                } else {
                    // Anonymous `section ... end`: keep enclosing scope without emitting a bogus declaration.
                    self.visit_children_with_scope(
                        child,
                        cur_namespace.as_deref(),
                        cur_section.as_deref(),
                        None,
                        None,
                        false,
                    );
                }
                continue;
            }

            let slice = self.source_slice(child);
            if let Some((keyword, is_private_mod)) = header_keyword_and_privacy(slice) {
                let kind = kind_for_keyword(keyword);
                let line_num = child.start_position().row + 1;
                let name = declaration_name_for_kind(slice, keyword).or_else(|| match keyword {
                    "example" => Some(format!("example_line_{line_num}")),
                    "macro" | "macro_rules" => Some(format!("macro_line_{line_num}")),
                    "module" => Some("Main".to_string()),
                    _ => None,
                });
                if let Some(name) = name {
                    let full_name =
                        qualified_name(cur_namespace.as_deref(), cur_section.as_deref(), &name);
                    let is_private = inherited_private || is_private_mod || name.starts_with('_');
                    if let Some(parent_idx) = self.record_declaration(
                        child,
                        keyword,
                        &full_name,
                        is_private,
                        inherited_attrs,
                        doc_anchor_byte.unwrap_or(child.start_byte()),
                    ) {
                        if matches!(child_kind, "structure" | "inductive" | "class_inductive") {
                            let children = self.collect_members(
                                child,
                                &full_name,
                                &kind,
                                is_private,
                            );
                            if let Some(parent_decl) = self.declarations.get_mut(parent_idx) {
                                for child_name in children {
                                    parent_decl.add_child(child_name);
                                }
                            }
                        }
                    }
                    if keyword == "namespace" {
                        cur_namespace = Some(full_name);
                    } else if keyword == "section" {
                        cur_section = Some(full_name);
                    }
                    continue;
                }
            }

            // Recurse into composite/ERROR nodes so declarations inside recovered trees are preserved.
            if child.child_count() > 0 {
                self.visit_children_with_scope(
                    child,
                    cur_namespace.as_deref(),
                    cur_section.as_deref(),
                    inherited_attrs,
                    doc_anchor_byte,
                    inherited_private,
                );
            }
        }
    }

    fn record_declaration(
        &mut self,
        node: Node<'_>,
        keyword: &str,
        full_name: &str,
        is_private: bool,
        inherited_attrs: Option<&str>,
        doc_anchor_byte: usize,
    ) -> Option<usize> {
        if !self.include_private && is_private {
            return None;
        }
        let kind = kind_for_keyword(keyword);
        let key = (node.start_byte(), kind.clone(), full_name.to_string());
        if !self.seen.insert(key) {
            return None;
        }
        let slice = self.source_slice(node);
        let span = node_span(self.path, node);
        let mut declaration = SourceDeclaration::new(
            SourceLanguage::Lean,
            BACKEND,
            full_name,
            ".",
            kind,
            Some(normalize_text(slice)),
            Some(normalize_text(slice)),
            documentation_before(self.source, doc_anchor_byte),
            if is_private {
                Visibility::Private
            } else {
                Visibility::Public
            },
            span,
        );
        let attrs = inherited_attrs
            .map(str::to_string)
            .or_else(|| attributes_before(self.source, doc_anchor_byte));
        if let Some(attributes) = attrs {
            declaration
                .attributes
                .insert("attributes".to_string(), attributes);
        }
        let idx = self.declarations.len();
        self.declarations.push(declaration);
        Some(idx)
    }

    fn collect_members(
        &mut self,
        parent: Node<'_>,
        parent_full_name: &str,
        parent_kind: &DeclarationKind,
        parent_private: bool,
    ) -> Vec<String> {
        let mut child_names = Vec::new();
        let mut stack = Vec::new();
        for index in (0..parent.child_count()).rev() {
            if let Some(child) = parent.child(index as u32) {
                stack.push(child);
            }
        }
        while let Some(node) = stack.pop() {
            let nk = node.kind();
            let member_kind = if nk == "field" {
                Some(DeclarationKind::Field)
            } else if nk == "constructor" {
                Some(DeclarationKind::Variant)
            } else {
                None
            };
            if let Some(kind) = member_kind {
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.source_slice(n).trim().trim_matches('`').to_string())
                    .or_else(|| first_member_name(self.source_slice(node)));
                if let Some(name) = name
                    && !name.is_empty()
                {
                    let full_name = format!("{parent_full_name}.{name}");
                    let is_private = parent_private || name.starts_with('_');
                    if self.include_private || !is_private {
                        let key = (node.start_byte(), kind.clone(), full_name.clone());
                        if self.seen.insert(key) {
                            let slice = normalize_text(self.source_slice(node));
                            let type_text = node
                                .child_by_field_name("type")
                                .map(|n| normalize_text(self.source_slice(n)))
                                .or_else(|| Some(slice.clone()));
                            let mut decl = SourceDeclaration::new(
                                SourceLanguage::Lean,
                                BACKEND,
                                &full_name,
                                ".",
                                kind,
                                Some(slice),
                                type_text,
                                documentation_before(self.source, node.start_byte()),
                                if is_private {
                                    Visibility::Private
                                } else {
                                    Visibility::Public
                                },
                                node_span(self.path, node),
                            );
                            if let Some(attributes) =
                                attributes_before(self.source, node.start_byte())
                            {
                                decl.attributes
                                    .insert("attributes".to_string(), attributes);
                            }
                            self.declarations.push(decl);
                            child_names.push(full_name);
                        }
                    }
                }
                continue;
            }
            if !matches!(
                nk,
                "declaration" | "structure" | "inductive" | "class_inductive"
            ) || *parent_kind == DeclarationKind::Structure
            {
                for index in (0..node.child_count()).rev() {
                    if let Some(child) = node.child(index as u32) {
                        stack.push(child);
                    }
                }
            }
        }
        child_names
    }

    fn source_slice(&self, node: Node<'_>) -> &str {
        self.source.get(node.byte_range()).unwrap_or_default()
    }
}

fn source_files(request: &SourceAnalysisRequest) -> Result<Vec<PathBuf>, AnalysisError> {
    let mut files = if !request.selected.is_empty() {
        request.selected.clone()
    } else if request.source_root.is_file() {
        vec![request.source_root.clone()]
    } else {
        let mut files = Vec::new();
        collect_lean_files(&request.source_root, &request.source_root, &mut files).map_err(
            |error| AnalysisError::Io {
                path: request.source_root.display().to_string(),
                message: error.to_string(),
            },
        )?;
        files
    };
    files.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "lean")
    });
    files.sort();
    files.dedup();
    Ok(files)
}

fn collect_lean_files(
    source_root: &Path,
    current: &Path,
    output: &mut Vec<PathBuf>,
) -> Result<(), std::io::Error> {
    for entry in fs::read_dir(current)? {
        let path = entry?.path();
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            if file_name.starts_with('.') {
                continue;
            }
            collect_lean_files(source_root, &path, output)?;
        } else if path
            .extension()
            .is_some_and(|extension| extension == "lean")
        {
            if file_name == "lakefile.lean" && current == source_root {
                continue;
            }
            output.push(path);
        }
    }
    Ok(())
}

fn module_name(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let mut parts = relative
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .map(str::to_string)
        .collect::<Vec<_>>();
    let last = parts.last_mut()?;
    *last = last.strip_suffix(".lean").unwrap_or(last).to_string();
    Some(parts.join("."))
}

fn has_matching_end_child(source: &str, node: Node<'_>) -> bool {
    let slice = source.get(node.byte_range()).unwrap_or_default();
    slice.lines().last().is_some_and(|line| {
        let trimmed = line.trim_start();
        trimmed == "end" || trimmed.starts_with("end ")
    })
}

fn parse_end_command(source: &str) -> Option<Option<String>> {
    let trimmed = strip_leading_trivia(source).trim();
    if trimmed == "end" {
        return Some(None);
    }
    let rest = trimmed.strip_prefix("end")?.trim_start();
    if rest.is_empty() || rest.starts_with("--") || rest.starts_with("/-") {
        return Some(None);
    }
    let name = rest
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '/'))
        .find(|part| !part.is_empty())?;
    Some(Some(name.trim_matches('`').to_string()))
}

fn extract_child_attributes(source: &str, decl_node: Node<'_>) -> Option<String> {
    let mut attrs = Vec::new();
    for index in 0..decl_node.child_count() {
        if let Some(child) = decl_node.child(index as u32) {
            if matches!(child.kind(), "attributes" | "attribute")
                && let Some(slice) = source.get(child.byte_range())
            {
                let trimmed = slice.trim();
                if !trimmed.is_empty() {
                    attrs.push(normalize_text(trimmed));
                }
            }
        }
    }
    (!attrs.is_empty()).then(|| attrs.join("\n"))
}

fn first_member_name(source: &str) -> Option<String> {
    let trimmed = strip_leading_trivia(source).trim_start();
    let trimmed = trimmed.strip_prefix('|').map(str::trim_start).unwrap_or(trimmed);
    let name = trimmed
        .split(|character: char| {
            character.is_whitespace() || matches!(character, ':' | '(' | '{' | '[' | '=' | ',')
        })
        .find(|part| !part.is_empty())?;
    Some(name.trim_matches('`').to_string())
}

fn strip_leading_trivia(mut source: &str) -> &str {
    loop {
        source = source.trim_start();
        if let Some(rest) = source.strip_prefix("--") {
            source = rest.split_once('\n').map_or("", |(_, tail)| tail);
            continue;
        }
        if source.starts_with("/-") {
            if let Some(end) = find_closing_block_comment(source) {
                source = &source[end..];
                continue;
            }
            return "";
        }
        if source.starts_with("@[") {
            if let Some(end) = find_closing_attribute_block(source) {
                source = &source[end..];
                continue;
            }
            return "";
        }
        return source;
    }
}

fn find_closing_block_comment(source: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    if !bytes.starts_with(b"/-") {
        return None;
    }
    let mut depth = 0usize;
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'/' && bytes[i + 1] == b'-' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'-' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return Some(i);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn find_closing_attribute_block(source: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    if !bytes.starts_with(b"@[") {
        return None;
    }
    let mut depth = 0usize;
    let mut i = 1usize;
    let mut in_string = false;
    while i < bytes.len() {
        if in_string {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            in_string = true;
            i += 1;
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'-' {
            if let Some(len) = find_closing_block_comment(&source[i..]) {
                i += len;
            } else {
                return None;
            }
        } else if bytes[i] == b'[' {
            depth += 1;
            i += 1;
        } else if bytes[i] == b']' {
            depth = depth.saturating_sub(1);
            i += 1;
            if depth == 0 {
                return Some(i);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn header_keyword_and_privacy(source: &str) -> Option<(&'static str, bool)> {
    let mut line = strip_leading_trivia(source);
    let mut is_private = false;
    loop {
        let mut stripped = false;
        for modifier in [
            "private",
            "protected",
            "scoped",
            "unsafe",
            "noncomputable",
            "partial",
            "mutual",
        ] {
            if let Some(rest) = line.strip_prefix(modifier)
                && rest.starts_with(char::is_whitespace)
            {
                if modifier == "private" {
                    is_private = true;
                }
                line = strip_leading_trivia(rest);
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    let keyword = [
        "namespace",
        "section",
        "def",
        "theorem",
        "lemma",
        "example",
        "inductive",
        "structure",
        "class",
        "instance",
        "abbrev",
        "axiom",
        "opaque",
        "notation",
        "macro_rules",
        "macro",
        "syntax",
        "elab",
        "attribute",
        "module",
    ]
    .into_iter()
    .find(|keyword| {
        line == *keyword
            || line
                .strip_prefix(*keyword)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace) || rest.starts_with(':'))
    })?;
    Some((keyword, is_private))
}

#[cfg(test)]
fn header_keyword(source: &str) -> Option<&'static str> {
    header_keyword_and_privacy(source).map(|(kw, _)| kw)
}

fn declaration_name_for_kind(source: &str, keyword: &str) -> Option<String> {
    let mut line = strip_leading_trivia(source);
    loop {
        let mut stripped = false;
        for modifier in [
            "private",
            "protected",
            "scoped",
            "unsafe",
            "noncomputable",
            "partial",
            "mutual",
        ] {
            if let Some(rest) = line.strip_prefix(modifier)
                && rest.starts_with(char::is_whitespace)
            {
                line = strip_leading_trivia(rest);
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    let rest = line.strip_prefix(keyword)?;
    // Keep section/namespace header inspection on the current line so `section\nvariable ...`
    // is treated as an anonymous section rather than naming the section `variable`.
    let same_line_rest = rest.split('\n').next().unwrap_or(rest).trim_start();
    if matches!(keyword, "section" | "namespace")
        && (same_line_rest.is_empty()
            || same_line_rest.starts_with("--")
            || same_line_rest.starts_with("/-"))
    {
        return None;
    }
    let rest = rest.trim_start();
    if rest.is_empty()
        || rest.starts_with(':')
        || rest.starts_with("=>")
        || rest.starts_with('(')
        || rest.starts_with('{')
        || rest.starts_with('[')
    {
        return None;
    }
    let name = rest
        .split(|character: char| {
            character.is_whitespace() || matches!(character, ':' | '(' | '{' | '[' | '=' | ',')
        })
        .find(|part| !part.is_empty())?;
    Some(name.trim_matches('`').to_string())
}

fn kind_for_keyword(keyword: &str) -> DeclarationKind {
    match keyword {
        "abbrev" => DeclarationKind::Abbrev,
        "attribute" => DeclarationKind::Attribute,
        "axiom" => DeclarationKind::Axiom,
        "class" => DeclarationKind::Class,
        "def" => DeclarationKind::Definition,
        "elab" => DeclarationKind::Tactic,
        "example" => DeclarationKind::Example,
        "inductive" => DeclarationKind::Inductive,
        "instance" => DeclarationKind::Instance,
        "lemma" => DeclarationKind::Lemma,
        "macro" | "macro_rules" => DeclarationKind::Macro,
        "module" => DeclarationKind::Module,
        "namespace" => DeclarationKind::Namespace,
        "notation" => DeclarationKind::Notation,
        "opaque" => DeclarationKind::Opaque,
        "section" => DeclarationKind::Namespace,
        "structure" => DeclarationKind::Structure,
        "syntax" => DeclarationKind::Syntax,
        "theorem" => DeclarationKind::Theorem,
        _ => DeclarationKind::Other(keyword.to_string()),
    }
}

fn qualified_name(namespace: Option<&str>, section: Option<&str>, name: &str) -> String {
    let context = section.or(namespace).unwrap_or_default();
    if name.contains('.') || context.is_empty() {
        name.to_string()
    } else {
        format!("{context}.{name}")
    }
}

fn skip_trailing_attributes_and_modifiers(prefix: &str) -> &str {
    let mut rest = prefix.trim_end();
    loop {
        // Strip trailing `@[...]` blocks by matching brackets backward.
        if rest.ends_with(']') {
            let bytes = rest.as_bytes();
            let mut depth = 0usize;
            let mut i = bytes.len();
            let mut in_string = false;
            let mut matched_at = None;
            while i > 0 {
                i -= 1;
                if in_string {
                    if bytes[i] == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                        in_string = false;
                    }
                    continue;
                }
                if bytes[i] == b'"' {
                    in_string = true;
                } else if bytes[i] == b']' {
                    depth += 1;
                } else if bytes[i] == b'[' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 && i > 0 && bytes[i - 1] == b'@' {
                        matched_at = Some(i - 1);
                        break;
                    }
                }
            }
            if let Some(start) = matched_at {
                rest = rest[..start].trim_end();
                continue;
            }
        }
        let mut stripped_modifier = false;
        for modifier in [
            "private",
            "protected",
            "scoped",
            "unsafe",
            "noncomputable",
            "partial",
            "mutual",
        ] {
            if let Some(head) = rest.strip_suffix(modifier)
                && (head.is_empty() || head.ends_with(char::is_whitespace))
            {
                rest = head.trim_end();
                stripped_modifier = true;
                break;
            }
        }
        if !stripped_modifier {
            break;
        }
    }
    rest
}

fn dedent_doc_body(body: &str) -> String {
    let trimmed = body.trim_matches(|c| c == '\n' || c == '\r');
    let lines = trimmed.lines().collect::<Vec<_>>();
    let min_indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let dedented = lines
        .into_iter()
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else {
                line.get(min_indent..).unwrap_or(line).trim_end().to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    normalize_text(&dedented)
}

fn documentation_before(source: &str, byte: usize) -> String {
    let prefix = skip_trailing_attributes_and_modifiers(source.get(..byte).unwrap_or_default());
    if prefix.ends_with("-/") {
        let bytes = prefix.as_bytes();
        let mut depth = 0usize;
        let mut i = bytes.len();
        while i >= 2 {
            i -= 1;
            if i >= 1 && bytes[i - 1] == b'-' && bytes[i] == b'/' {
                depth += 1;
                i -= 1;
            } else if i >= 1 && bytes[i - 1] == b'/' && bytes[i] == b'-' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let comment = &prefix[i - 1..];
                    if let Some(body) = comment
                        .strip_prefix("/--")
                        .or_else(|| comment.strip_prefix("/-!"))
                        .and_then(|rest| rest.strip_suffix("-/"))
                    {
                        return dedent_doc_body(body);
                    }
                    return String::new();
                }
                i -= 1;
            }
        }
    }

    let mut comments = Vec::new();
    for line in prefix.lines().rev() {
        let trimmed = line.trim();
        if let Some(value) = trimmed.strip_prefix("///") {
            comments.push(value.trim_start().to_string());
        } else if trimmed.is_empty() && !comments.is_empty() {
            continue;
        } else {
            break;
        }
    }
    comments.reverse();
    normalize_text(&comments.join("\n"))
}

fn attributes_before(source: &str, byte: usize) -> Option<String> {
    let mut rest = source.get(..byte)?.trim_end();
    let mut blocks = Vec::new();
    while rest.ends_with(']') {
        let bytes = rest.as_bytes();
        let mut depth = 0usize;
        let mut i = bytes.len();
        let mut in_string = false;
        let mut matched_at = None;
        while i > 0 {
            i -= 1;
            if in_string {
                if bytes[i] == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                    in_string = false;
                }
                continue;
            }
            if bytes[i] == b'"' {
                in_string = true;
            } else if bytes[i] == b']' {
                depth += 1;
            } else if bytes[i] == b'[' {
                depth = depth.saturating_sub(1);
                if depth == 0 && i > 0 && bytes[i - 1] == b'@' {
                    matched_at = Some(i - 1);
                    break;
                }
            }
        }
        let Some(start) = matched_at else {
            break;
        };
        blocks.push(normalize_text(&rest[start..]));
        rest = rest[..start].trim_end();
    }
    if blocks.is_empty() {
        None
    } else {
        blocks.reverse();
        Some(blocks.join("\n"))
    }
}

fn node_span(path: &Path, node: Node<'_>) -> SourceSpan {
    let start = node.start_position();
    let end = node.end_position();
    SourceSpan::new(
        path,
        SourcePosition {
            byte: node.start_byte(),
            line: start.row + 1,
            column: start.column,
        },
        Some(SourcePosition {
            byte: node.end_byte(),
            line: end.row + 1,
            column: end.column,
        }),
    )
}

fn file_span(path: &Path, source: &str) -> SourceSpan {
    let end = source.len();
    let line = source.lines().count().max(1);
    let column = source.rsplit('\n').next().map_or(0, str::len);
    SourceSpan::new(
        path,
        SourcePosition {
            byte: 0,
            line: 1,
            column: 0,
        },
        Some(SourcePosition {
            byte: end,
            line,
            column,
        }),
    )
}

fn format_hash(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_analysis::{normalize_path, source_input_hash};
    use tempfile::tempdir;

    #[test]
    fn discovers_lean_files_and_normalizes_module_names() {
        let directory = tempdir().unwrap();
        let nested = directory.path().join("Demo");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("Basic.lean"), "def answer : Nat := 42\n").unwrap();
        let request = SourceAnalysisRequest::new(directory.path());
        let snapshot = ArboriumLeanAnalyzer.analyze(&request).unwrap();
        assert_eq!(snapshot.source_root, normalize_path(directory.path()));
        assert!(
            snapshot
                .declarations
                .iter()
                .any(|declaration| declaration.qualified_name == "Demo.Basic.answer")
        );
    }

    #[test]
    fn cache_identity_includes_lean_grammar_version_and_request_options() {
        let request = SourceAnalysisRequest::new("fixture");
        let analyzer = ArboriumLeanAnalyzer;
        let identity = analyzer.cache_identity(&request);
        let mut include_private = request.clone();
        include_private.include_private = true;

        assert!(identity.starts_with(&format!("lean-source-v1:{BACKEND_VERSION}:")));
        assert_ne!(identity, analyzer.cache_identity(&include_private));
        assert_ne!(identity, request.cache_identity());
    }

    #[test]
    fn doc_comments_attach_to_the_following_declaration() {
        let source = "/-- theorem docs -/\n";
        assert_eq!(documentation_before(source, source.len()), "theorem docs");
        assert_eq!(kind_for_keyword("theorem"), DeclarationKind::Theorem);
    }

    #[test]
    fn multiline_docstrings_attributes_modifiers_and_line_comments_attach() {
        let directory = tempdir().unwrap();
        let file = directory.path().join("DocAttrs.lean");
        fs::write(
            &file,
            r#"namespace DocAttrs

/--
  First line of docstring.

  Second line with /- nested comment -/ inside.
-/
@[simp]
@[blueprint
  (title := "Interval [0, 1)")
  (statement := /-- statement text -/)]
protected noncomputable def scaled (x : Nat) : Nat := x + 1

/// Line one
/// Line two
private def secretHelper : Nat := 7

/-- Anonymous section should not become a bogus scope. -/
section
def afterAnonSection : Nat := 1
end

end DocAttrs
"#,
        )
        .unwrap();

        let request = SourceAnalysisRequest::new(directory.path());
        let snapshot = ArboriumLeanAnalyzer.analyze(&request).unwrap();
        let scaled = snapshot
            .declarations
            .iter()
            .find(|decl| decl.qualified_name == "DocAttrs.scaled")
            .unwrap();
        assert!(scaled.documentation.contains("First line of docstring."));
        assert!(
            scaled
                .documentation
                .contains("Second line with /- nested comment -/ inside.")
        );
        let attrs = scaled.attributes.get("attributes").unwrap();
        assert!(attrs.contains("@[simp]"));
        assert!(attrs.contains("Interval [0, 1)"));

        // Private declarations are hidden by default.
        assert!(
            !snapshot
                .declarations
                .iter()
                .any(|decl| decl.qualified_name == "DocAttrs.secretHelper")
        );

        // Anonymous section preserves enclosing namespace without inventing a scope.
        assert!(
            snapshot
                .declarations
                .iter()
                .any(|decl| decl.qualified_name == "DocAttrs.afterAnonSection")
        );
        assert!(
            !snapshot
                .declarations
                .iter()
                .any(|decl| decl.qualified_name.contains("afterAnonSection.afterAnonSection"))
        );

        // include_private exposes `private def` with `///` docstrings.
        let mut private_req = request.clone();
        private_req.include_private = true;
        let private_snapshot = ArboriumLeanAnalyzer.analyze(&private_req).unwrap();
        let secret = private_snapshot
            .declarations
            .iter()
            .find(|decl| decl.qualified_name == "DocAttrs.secretHelper")
            .unwrap();
        assert_eq!(secret.visibility, Visibility::Private);
        assert_eq!(secret.documentation, "Line one\nLine two");
    }

    #[test]
    fn excludes_dot_lake_and_root_lakefile_unless_explicitly_selected() {
        let directory = tempdir().unwrap();
        fs::create_dir_all(directory.path().join(".lake/packages/Mathlib")).unwrap();
        fs::write(
            directory.path().join(".lake/packages/Mathlib/Hidden.lean"),
            "def mathlibHidden : Nat := 0\n",
        )
        .unwrap();
        fs::write(
            directory.path().join("lakefile.lean"),
            "import Lake\nopen Lake DSL\npackage demo\n",
        )
        .unwrap();
        fs::write(
            directory.path().join("Main.lean"),
            "def rootMain : Nat := 1\n",
        )
        .unwrap();

        let request = SourceAnalysisRequest::new(directory.path());
        let snapshot = ArboriumLeanAnalyzer.analyze(&request).unwrap();
        assert!(
            snapshot
                .declarations
                .iter()
                .any(|decl| decl.qualified_name == "Main.rootMain")
        );
        assert!(
            !snapshot
                .declarations
                .iter()
                .any(|decl| decl.source.path.contains(".lake")
                    || decl.source.path.ends_with("lakefile.lean"))
        );
        assert_eq!(
            source_input_hash(&request, SourceLanguage::Lean).unwrap(),
            snapshot.source_hash
        );

        // Explicit selection of lakefile.lean still works.
        let mut explicit = SourceAnalysisRequest::new(directory.path());
        explicit.selected = vec![directory.path().join("lakefile.lean")];
        assert!(ArboriumLeanAnalyzer.analyze(&explicit).is_ok());

        // Missing explicitly-selected file returns AnalysisError::Io.
        let mut missing_sel = SourceAnalysisRequest::new(directory.path());
        missing_sel.selected = vec![
            directory.path().join("does_not_exist.lean"),
            directory.path().join("not_lean.rs"),
        ];
        assert!(matches!(
            ArboriumLeanAnalyzer.analyze(&missing_sel),
            Err(AnalysisError::Io { .. })
        ));
    }

    #[test]
    fn scope_pop_nested_declarations_and_flat_end_commands() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("Scopes.lean");
        fs::write(
            &file,
            r#"namespace Outer.Inner
section SecA
def inside_sec : Nat := 1
end SecA
def after_sec : Nat := 2
end Inner
def after_inner : Nat := 3
end
def after_outer : Nat := 4

structure PrivateFields where
  _hiddenField : Nat
  visibleField : Nat

inductive PrivateCtors where
  | _hiddenCtor : PrivateCtors
  | visibleCtor : PrivateCtors

@[simp]
theorem attr_on_decl : True := trivial

module_broken syntax error (
"#,
        )
        .unwrap();

        let snap = ArboriumLeanAnalyzer
            .analyze(&SourceAnalysisRequest::new(&file))
            .unwrap();
        let names = snap
            .declarations
            .iter()
            .map(|d| d.qualified_name.as_str())
            .collect::<BTreeSet<_>>();
        assert!(names.contains("Outer.Inner.SecA.inside_sec"));
        assert!(names.contains("Outer.Inner.after_sec"));
        assert!(names.contains("after_inner") || names.contains("Outer.after_inner"));
        assert!(names.contains("after_outer"));
        assert!(names.contains("PrivateFields.visibleField"));
        assert!(!names.contains("PrivateFields._hiddenField"));
        assert!(names.contains("PrivateCtors.visibleCtor"));
        assert!(!names.contains("PrivateCtors._hiddenCtor"));
        assert!(!snap.diagnostics.is_empty());

        let mut priv_req = SourceAnalysisRequest::new(&file);
        priv_req.include_private = true;
        let priv_snap = ArboriumLeanAnalyzer.analyze(&priv_req).unwrap();
        let priv_names = priv_snap
            .declarations
            .iter()
            .map(|d| d.qualified_name.as_str())
            .collect::<BTreeSet<_>>();
        assert!(priv_names.contains("PrivateFields._hiddenField"));
        assert!(priv_names.contains("PrivateCtors._hiddenCtor"));
    }

    #[test]
    fn extracts_structure_fields_inductive_constructors_examples_and_macros() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/lean");
        let request = SourceAnalysisRequest::new(&root);
        let snapshot = ArboriumLeanAnalyzer.analyze(&request).unwrap();
        let names = snapshot
            .declarations
            .iter()
            .map(|decl| (decl.qualified_name.as_str(), decl.kind.clone()))
            .collect::<Vec<_>>();

        assert!(names.contains(&("Demo.Arithmetic.Point.x", DeclarationKind::Field)));
        assert!(names.contains(&("Demo.Arithmetic.Point.y", DeclarationKind::Field)));
        assert!(names.contains(&("Demo.Arithmetic.Color.red", DeclarationKind::Variant)));
        assert!(names.contains(&("Demo.Arithmetic.Color.blue", DeclarationKind::Variant)));
        assert!(
            snapshot
                .declarations
                .iter()
                .any(|decl| decl.kind == DeclarationKind::Example
                    && decl.qualified_name.starts_with("Demo.Arithmetic.example_line_"))
        );

        let point = snapshot
            .declarations
            .iter()
            .find(|decl| decl.qualified_name == "Demo.Arithmetic.Point")
            .unwrap();
        assert_eq!(
            point.children,
            vec![
                "Demo.Arithmetic.Point.x".to_string(),
                "Demo.Arithmetic.Point.y".to_string()
            ]
        );
        let color = snapshot
            .declarations
            .iter()
            .find(|decl| decl.qualified_name == "Demo.Arithmetic.Color")
            .unwrap();
        assert_eq!(
            color.children,
            vec![
                "Demo.Arithmetic.Color.blue".to_string(),
                "Demo.Arithmetic.Color.red".to_string()
            ]
        );
    }

    #[test]
    fn helper_edge_cases_cover_flat_end_and_trivia_branches() {
        assert_eq!(parse_end_command("end"), Some(None));
        assert_eq!(parse_end_command("end -- trailing comment"), Some(None));
        assert_eq!(parse_end_command("end Foo.Bar"), Some(Some("Foo.Bar".into())));
        assert_eq!(parse_end_command("def x := 1"), None);

        assert_eq!(header_keyword("/* not lean */"), None);
        assert_eq!(
            header_keyword("-- line\n/- nested /- inner -/ -/\n@[simp]\ntheorem t : True := trivial"),
            Some("theorem")
        );
        assert_eq!(header_keyword("/- unterminated"), None);
        assert_eq!(header_keyword("@[unterminated"), None);
        assert_eq!(
            header_keyword("@[simp, doc \"[not bracket]\"]\nmacro \"m\" : term => `(1)"),
            Some("macro")
        );

        assert_eq!(
            declaration_name_for_kind("section\nvariable (x : Nat)", "section"),
            None
        );
        assert_eq!(
            declaration_name_for_kind("example : True := trivial", "example"),
            None
        );
        assert_eq!(
            declaration_name_for_kind("def `myOp` (x : Nat) := x", "def"),
            Some("myOp".into())
        );

        assert_eq!(
            attributes_before("@[a]\n@[b \"[x]\"]\ndef f := 1", "@[a]\n@[b \"[x]\"]\n".len()),
            Some("@[a]\n@[b \"[x]\"]".into())
        );
        assert_eq!(
            attributes_before(
                "@[a \"escaped \\\"[quote]\\\"\"]\ndef f := 1",
                "@[a \"escaped \\\"[quote]\\\"\"]\n".len()
            ),
            Some("@[a \"escaped \\\"[quote]\\\"\"]".into())
        );
        assert_eq!(attributes_before("def f := 1", 0), None);
        assert_eq!(documentation_before("/- plain comment -/\ndef f := 1", 20), "");
        let mod_doc_src = "/-! module doc -/\n\nprivate noncomputable def f := 1";
        assert_eq!(
            documentation_before(mod_doc_src, mod_doc_src.find("def").unwrap()),
            "module doc"
        );
        assert_eq!(first_member_name("| `ctor` : Type"), Some("ctor".into()));
        assert_eq!(
            kind_for_keyword("macro"),
            DeclarationKind::Macro
        );
        assert_eq!(
            kind_for_keyword("unknown_kw"),
            DeclarationKind::Other("unknown_kw".into())
        );
        assert_eq!(
            strip_leading_trivia("@[a \"x\\\"y\", /- c -/ b]\ndef f := 1"),
            "def f := 1"
        );

        let empty_dir = tempdir().unwrap();
        assert!(matches!(
            ArboriumLeanAnalyzer.analyze(&SourceAnalysisRequest::new(empty_dir.path())),
            Err(AnalysisError::BackendUnavailable { .. })
        ));

        // Additional branches: single-file root, non-lean selected filter, bracket without `@`,
        // `--` comment without trailing newline, `end` scope pops, `kind_for_keyword` all variants.
        let single = empty_dir.path().join("Single.lean");
        fs::write(&single, "namespace A.B\ndef x := 1\nend A.B\n").unwrap();
        let single_snap = ArboriumLeanAnalyzer
            .analyze(&SourceAnalysisRequest::new(&single))
            .unwrap();
        assert!(single_snap.declarations.iter().any(|d| d.qualified_name == "A.B.x"));
        assert_eq!(attributes_before("[not_attr]\ndef f := 1", 11), None);
        assert_eq!(strip_leading_trivia("-- eof comment without newline"), "");
        for (kw, kind) in [
            ("abbrev", DeclarationKind::Abbrev),
            ("attribute", DeclarationKind::Attribute),
            ("axiom", DeclarationKind::Axiom),
            ("class", DeclarationKind::Class),
            ("def", DeclarationKind::Definition),
            ("elab", DeclarationKind::Tactic),
            ("example", DeclarationKind::Example),
            ("inductive", DeclarationKind::Inductive),
            ("instance", DeclarationKind::Instance),
            ("lemma", DeclarationKind::Lemma),
            ("module", DeclarationKind::Module),
            ("namespace", DeclarationKind::Namespace),
            ("notation", DeclarationKind::Notation),
            ("opaque", DeclarationKind::Opaque),
            ("section", DeclarationKind::Namespace),
            ("structure", DeclarationKind::Structure),
            ("syntax", DeclarationKind::Syntax),
        ] {
            assert_eq!(kind_for_keyword(kw), kind);
        }
    }

    #[test]
    fn fixture_corpus_covers_declarations_comments_and_recoverable_errors() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/h14/lean");
        let request = SourceAnalysisRequest::new(&root);
        let snapshot = crate::source_analysis::provider_contract::assert_provider_contract(
            &ArboriumLeanAnalyzer,
            &request,
        );
        let names = snapshot
            .declarations
            .iter()
            .map(|declaration| declaration.qualified_name.as_str())
            .collect::<BTreeSet<_>>();
        for expected in [
            "Demo",
            "Demo.Arithmetic",
            "Demo.Arithmetic.add",
            "Demo.Arithmetic.add_zero",
            "Demo.Arithmetic.Color",
            "Demo.Arithmetic.Point",
            "Demo.Arithmetic.SemigroupLike",
            "Malformed.Broken",
            "Malformed.Broken.incomplete",
        ] {
            assert!(
                names.contains(expected),
                "missing declaration {expected}: {names:?}"
            );
        }
        let add = snapshot
            .declarations
            .iter()
            .find(|declaration| declaration.qualified_name == "Demo.Arithmetic.add")
            .unwrap();
        assert!(add.documentation.contains("Add two natural numbers"));
        assert!(
            add.source
                .end
                .as_ref()
                .is_some_and(|end| end.byte > add.source.start.byte)
        );
        assert!(
            snapshot
                .diagnostics
                .iter()
                .any(|diagnostic| { diagnostic.message.contains("recoverable syntax errors") })
        );
    }
}
