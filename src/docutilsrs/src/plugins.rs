//! Python directive plugin bridge.
//!
//! Allows Python callers to register a callable directive handler. When the
//! rST parser encounters that directive, it invokes the callable with the
//! directive's argument string and indented body and re-parses the returned
//! string as a block of rST. Native handlers use the same registry boundary
//! and run before built-in directives.
//!
//! This is the Phase 3 interop surface: Rust prefers its own directive
//! implementations, falling back to a Python plugin (if registered)
//! before degrading to the comment-swallow default.

#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};

use crate::doctree::{Doctree, NodeAttributeValue, NodeId, NodeKind};

/// A parsed source document and the files it included while parsing.
#[derive(Debug)]
pub struct ParsedSource {
    /// The resulting native document tree.
    pub tree: Doctree,
    /// Files included or read during parsing.
    pub included_files: Vec<PathBuf>,
}

/// Native parser extension point shared by `docutilsrs` and Sphinx.
pub trait NativeSourceParser: Send + Sync {
    /// Stable parser name, used by extension diagnostics.
    fn name(&self) -> &str;
    /// Source suffix mappings understood by this parser.
    fn supported_filetypes(&self) -> &[&str];
    /// File suffixes that may be used for automatic parser discovery.
    fn suffixes(&self) -> &[&str];
    /// Parse in-memory source using the caller's centralized safety options.
    fn parse(
        &self,
        source: &str,
        source_path: &str,
        parser_options: &crate::ParserOptions,
    ) -> Result<ParsedSource, String>;
}

#[derive(Default)]
struct NativeParserRegistry {
    filetypes: HashMap<String, Arc<dyn NativeSourceParser>>,
    suffixes: HashMap<String, String>,
}

fn native_parser_registry() -> &'static RwLock<NativeParserRegistry> {
    static REGISTRY: OnceLock<RwLock<NativeParserRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(NativeParserRegistry::default()))
}

fn python_parser_registry() -> &'static Mutex<HashMap<String, Py<PyAny>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Py<PyAny>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Register a native source parser for its declared file types and suffixes.
///
/// Registering a second parser for an existing file type is an error unless
/// it has the same stable parser name, in which case the registration is
/// refreshed. Parser callbacks run after the registry lock has been released.
pub fn register_native_parser(parser: Box<dyn NativeSourceParser>) -> Result<(), String> {
    let name = parser.name().to_owned();
    let filetypes = parser
        .supported_filetypes()
        .iter()
        .map(|filetype| (*filetype).to_owned())
        .collect::<Vec<_>>();
    let suffixes = parser
        .suffixes()
        .iter()
        .map(|suffix| (*suffix).to_owned())
        .collect::<Vec<_>>();
    if filetypes.is_empty() {
        return Err(format!("native parser {name:?} supports no file types"));
    }
    if suffixes
        .iter()
        .any(|suffix| !suffix.starts_with('.') || suffix.len() < 2)
    {
        return Err(format!(
            "native parser {name:?} declares an invalid file suffix"
        ));
    }

    let parser: Arc<dyn NativeSourceParser> = Arc::from(parser);
    let mut registry = native_parser_registry()
        .write()
        .map_err(|_| "native parser registry lock is poisoned".to_owned())?;
    for filetype in &filetypes {
        if let Some(existing) = registry.filetypes.get(filetype)
            && existing.name() != name
        {
            return Err(format!(
                "native parser for file type {filetype:?} is already registered as {:?}",
                existing.name()
            ));
        }
    }
    for filetype in &filetypes {
        registry
            .filetypes
            .insert(filetype.clone(), Arc::clone(&parser));
    }
    for suffix in suffixes {
        registry.suffixes.insert(suffix, filetypes[0].clone());
    }
    Ok(())
}

/// Return whether a native parser is registered for `filetype`.
pub fn has_native_parser(filetype: &str) -> bool {
    native_parser_registry()
        .read()
        .map(|registry| registry.filetypes.contains_key(filetype))
        .unwrap_or(false)
}

/// Invoke the parser registered for `filetype`.
///
/// `Ok(None)` means no parser is registered. Parse and lock errors are
/// returned explicitly rather than being converted into a fallback parse.
pub fn invoke_native_parser(
    filetype: &str,
    source: &str,
    source_path: &str,
    options: &crate::ParserOptions,
) -> Result<Option<ParsedSource>, String> {
    let parser = native_parser_registry()
        .read()
        .map_err(|_| "native parser registry lock is poisoned".to_owned())?
        .filetypes
        .get(filetype)
        .cloned();
    let Some(parser) = parser else {
        return Ok(None);
    };
    let mut parsed = parser.parse(source, source_path, options)?;
    if !options.raw_enabled {
        remove_raw_nodes(&mut parsed.tree);
    }
    Ok(Some(parsed))
}

fn remove_raw_nodes(tree: &mut Doctree) {
    let mut pending = vec![tree.root()];
    let mut raw_nodes = Vec::new();
    while let Some(id) = pending.pop() {
        let node = tree.node(id);
        if matches!(node.kind, NodeKind::Raw { .. }) {
            raw_nodes.push(id);
        } else {
            pending.extend(node.children.iter().copied());
        }
    }
    for id in raw_nodes {
        let children = tree.node(id).children.clone();
        let mut descendants = children;
        while let Some(descendant) = descendants.pop() {
            descendants.extend(tree.node(descendant).children.iter().copied());
            let node = tree.node_mut(descendant);
            node.kind = NodeKind::Comment;
            node.parent = None;
            node.children.clear();
        }
        let line = tree.node(id).line;
        tree.node_mut(id).children.clear();
        tree.set_kind(
            id,
            NodeKind::SystemMessage {
                level: 2,
                line,
                ty: "WARNING",
                ids: String::new(),
                backrefs: String::new(),
            },
        );
        let paragraph = tree.append(id, NodeKind::Paragraph);
        tree.append(paragraph, NodeKind::Text("raw content is disabled".into()));
    }
}

/// Find the registered file type for a source suffix such as `.ipynb`.
pub fn discover_parser_for_suffix(suffix: &str) -> Option<String> {
    native_parser_registry()
        .read()
        .ok()?
        .suffixes
        .get(suffix)
        .cloned()
}

/// Register a Python parser class for an explicitly opted-in file type.
pub fn register_python_source_parser(
    filetype: &str,
    parser_class: Py<PyAny>,
) -> Result<(), String> {
    if filetype.trim().is_empty() {
        return Err("Python source parser file type must not be empty".into());
    }
    python_parser_registry()
        .lock()
        .map_err(|_| "Python parser registry lock is poisoned".to_owned())?
        .insert(filetype.to_owned(), parser_class);
    Ok(())
}

/// Invoke the explicitly registered Python parser for `filetype`.
///
/// Python receives the same parser safety settings as native parsers. When a
/// source root is configured, Python file insertion is disabled because
/// upstream docutils cannot enforce the Rust root-confinement callback.
pub fn invoke_python_source_parser(
    filetype: &str,
    source: &str,
    source_path: &str,
    options: &crate::ParserOptions,
) -> Result<Option<ParsedSource>, String> {
    Python::attach(|py| -> Result<Option<ParsedSource>, String> {
        let parser_class = python_parser_registry()
            .lock()
            .map_err(|_| "Python parser registry lock is poisoned".to_owned())?
            .get(filetype)
            .map(|parser| parser.clone_ref(py));
        let Some(parser_class) = parser_class else {
            return Ok(None);
        };
        let parser = parser_class
            .bind(py)
            .call0()
            .map_err(|error| error.to_string())?;
        let frontend = py
            .import("docutils.frontend")
            .map_err(|error| error.to_string())?;
        let settings = frontend
            .call_method1("get_default_settings", (&parser,))
            .map_err(|error| error.to_string())?;
        settings
            .setattr(
                "file_insertion_enabled",
                options.file_insertion_enabled && options.source_root.is_none(),
            )
            .map_err(|error| error.to_string())?;
        settings
            .setattr("raw_enabled", options.raw_enabled)
            .map_err(|error| error.to_string())?;
        let root_prefix = options
            .root_prefix
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        settings
            .setattr("root_prefix", root_prefix)
            .map_err(|error| error.to_string())?;
        let kwargs = PyDict::new(py);
        kwargs
            .set_item("settings", settings)
            .map_err(|error| error.to_string())?;
        let document = py
            .import("docutils.utils")
            .and_then(|utils| {
                utils.call_method("new_document", (source_path,), Some(&kwargs))
            })
            .map_err(|error| error.to_string())?;
        parser
            .call_method1("parse", (source, &document))
            .map_err(|error| error.to_string())?;

        let mut blocks = Vec::new();
        for node in python_children(&document) {
            if let Some(block) = python_node_to_block(node.bind(py)) {
                blocks.push(block);
            }
        }
        let blocks = enforce_raw_policy(blocks, options.raw_enabled);
        let tree = crate::parser::lower_plugin_blocks(blocks, source_path, options);
        Ok(Some(ParsedSource {
            tree,
            included_files: Vec::new(),
        }))
    })
}

fn registry() -> &'static Mutex<HashMap<String, Py<PyAny>>> {
    static R: OnceLock<Mutex<HashMap<String, Py<PyAny>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

fn transform_registry() -> &'static Mutex<Vec<(String, Py<PyAny>)>> {
    static R: OnceLock<Mutex<Vec<(String, Py<PyAny>)>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Vec::new()))
}

pub type NativeDirectiveHandler = Arc<
    dyn Fn(&str, &[&str], &crate::ParserOptions, &std::path::Path, usize) -> Option<Vec<crate::parser::Block>>
        + Send
        + Sync,
>;

pub type NativeRoleHandler =
    Box<dyn Fn(&str, &str, &crate::ParserOptions) -> Option<NodeKind> + Send + Sync>;

fn native_directives() -> &'static Mutex<HashMap<String, NativeDirectiveHandler>> {
    static R: OnceLock<Mutex<HashMap<String, NativeDirectiveHandler>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

fn native_roles() -> &'static Mutex<HashMap<String, NativeRoleHandler>> {
    static R: OnceLock<Mutex<HashMap<String, NativeRoleHandler>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Register a native Rust directive handler for `name`.
pub fn register_native_directive<F>(name: &str, handler: F)
where
    F: Fn(
            &str,
            &[&str],
            &crate::ParserOptions,
            &std::path::Path,
            usize,
        ) -> Option<Vec<crate::parser::Block>>
        + Send
        + Sync
        + 'static,
{
    if let Ok(mut map) = native_directives().lock() {
        map.insert(name.to_string(), Arc::new(handler));
    }
}

/// Invoke a registered native directive handler for `name`.
pub fn invoke_native_directive(
    name: &str,
    args: &str,
    content: &[&str],
    options: &crate::ParserOptions,
    base_dir: &std::path::Path,
    include_depth: usize,
) -> Option<Vec<crate::parser::Block>> {
    if is_security_sensitive_directive(name) {
        return None;
    }
    let handler = native_directives().lock().ok()?.get(name)?.clone();
    let blocks = handler(args, content, options, base_dir, include_depth)?;
    Some(enforce_raw_policy(blocks, options.raw_enabled))
}

/// Return whether a native directive handler is registered for `name`.
pub fn has_native_directive(name: &str) -> bool {
    native_directives()
        .lock()
        .map(|registry| registry.contains_key(name))
        .unwrap_or(false)
}

fn is_security_sensitive_directive(name: &str) -> bool {
    matches!(
        name.rsplit(':').next().unwrap_or(name),
        "include" | "literalinclude" | "raw" | "csv-table"
    )
}

fn enforce_raw_policy(
    blocks: Vec<crate::parser::Block>,
    raw_enabled: bool,
) -> Vec<crate::parser::Block> {
    use crate::parser::Block;

    fn filter(blocks: Vec<Block>) -> Vec<Block> {
        blocks
            .into_iter()
            .map(|mut block| {
                match &mut block {
                    Block::Raw { .. } => {
                        block = Block::Warning {
                            line: 0,
                            message: "raw content is disabled".into(),
                        };
                    }
                    Block::BulletList { items, .. }
                    | Block::EnumeratedList { items, .. } => {
                        for item in items {
                            *item = filter(std::mem::take(item));
                        }
                    }
                    Block::DefinitionList { items } => {
                        for item in items {
                            item.definition = filter(std::mem::take(&mut item.definition));
                        }
                    }
                    Block::FieldList { items } => {
                        for item in items {
                            item.body = filter(std::mem::take(&mut item.body));
                        }
                    }
                    Block::BlockQuote(children)
                    | Block::Section { children, .. }
                    | Block::Admonition { children, .. }
                    | Block::Container { children, .. }
                    | Block::GenericAdmonition { children, .. }
                    | Block::Epigraph { children, .. }
                    | Block::ObjectDescription { children, .. }
                    | Block::VersionModified { children, .. }
                    | Block::PluginResult(children)
                    | Block::Extension { children, .. } => {
                        *children = filter(std::mem::take(children));
                    }
                    Block::Figure { legend, .. } => {
                        *legend = filter(std::mem::take(legend));
                    }
                    Block::Footnote { body, .. } | Block::Citation { body, .. } => {
                        *body = filter(std::mem::take(body));
                    }
                    _ => {}
                }
                block
            })
            .collect()
    }

    if raw_enabled { blocks } else { filter(blocks) }
}

/// Register a native Rust role handler for `name`.
pub fn register_native_role<F>(name: &str, handler: F)
where
    F: Fn(&str, &str, &crate::ParserOptions) -> Option<NodeKind> + Send + Sync + 'static,
{
    if let Ok(mut map) = native_roles().lock() {
        map.insert(name.to_string(), Box::new(handler));
    }
}

/// Invoke a registered native role handler for `name`.
pub fn invoke_native_role(
    name: &str,
    role_name: &str,
    content: &str,
    options: &crate::ParserOptions,
) -> Option<NodeKind> {
    if let Ok(map) = native_roles().lock() {
        if let Some(handler) = map.get(name) {
            return handler(role_name, content, options);
        }
    }
    None
}

/// True if any Python transform plugin is currently registered.
pub fn has_transforms() -> bool {
    transform_registry()
        .lock()
        .map(|v| !v.is_empty())
        .unwrap_or(false)
}

/// Invoke every registered Python transform against `tree`. Each
/// transform is a Python callable that receives a read-only
/// [`crate::python::PyDoctree`] handle and returns a list of
/// `(node_id, new_text)` tuples; each tuple replaces the text of the
/// referenced `Text` node in-place.
///
/// Transforms that raise or return a non-list value are silently
/// skipped (the parser must not fail because of plugin bugs).
pub fn apply_transforms(tree: &mut Doctree) {
    if !has_transforms() {
        return;
    }
    let edits: Vec<(NodeId, String)> = Python::try_attach(|py| {
        let mut edits: Vec<(NodeId, String)> = Vec::new();
        // Clone callables out under the lock so the Python call below
        // does not hold the registry mutex.
        let callables: Vec<(String, Py<PyAny>)> = match transform_registry().lock() {
            Ok(g) => g
                .iter()
                .map(|(n, c)| (n.clone(), c.clone_ref(py)))
                .collect(),
            Err(_) => return edits,
        };
        // Build a single shared PyDoctree view by moving the current
        // tree out, handing it to Python, then taking it back. This is
        // safe because the GIL prevents concurrent access.
        let snapshot = std::mem::replace(tree, Doctree::new_document("<transient>"));
        let py_tree = Py::new(py, crate::python::PyDoctree::new(snapshot)).ok();
        let Some(py_tree) = py_tree else {
            return edits;
        };
        for (_name, cb) in callables {
            let Ok(result) = cb.bind(py).call1((py_tree.clone_ref(py),)) else {
                continue;
            };
            // Expected return: iterable of (int, str).
            let Ok(iter) = result.try_iter() else {
                continue;
            };
            for item in iter.flatten() {
                if let Ok((id, text)) = item.extract::<(usize, String)>() {
                    edits.push((id, text));
                }
            }
        }
        // Reclaim the doctree.
        let reclaimed = py_tree.borrow_mut(py).take_inner();
        *tree = reclaimed;
        edits
    })
    .unwrap_or_default();
    for (id, text) in edits {
        if id < tree.nodes_len() {
            if let NodeKind::Text(s) = &mut tree.node_mut(id).kind {
                *s = text;
            }
        }
    }
}

/// True if a Python plugin is registered for `name`.
pub fn has_plugin(name: &str) -> bool {
    registry()
        .lock()
        .map(|m| m.contains_key(name))
        .unwrap_or(false)
}

/// Invoke the registered plugin for `name`, passing `args` and `body`.
/// Returns the replacement rST string on success, or `None` if no plugin
/// is registered or the callable raised.
pub fn invoke_plugin(name: &str, args: &str, body: &str) -> Option<String> {
    Python::try_attach(|py| -> Option<String> {
        let cb = {
            let guard = registry().lock().ok()?;
            guard.get(name)?.clone_ref(py)
        };
        let result = cb.bind(py).call1((args, body)).ok()?;
        result.extract::<String>().ok()
    })?
}

/// Invoke a registered Python directive. Plain callables use the compact
/// `(arguments, body) -> replacement RST` contract. Callable classes receive
/// the standard docutils Directive constructor arguments and may return a
/// list of docutils nodes; those nodes are lowered into native blocks.
pub fn invoke_python_directive(
    name: &str,
    args: &str,
    content: &[String],
    source_line: usize,
    parser_options: &crate::ParserOptions,
    base_dir: &std::path::Path,
    include_depth: usize,
) -> Option<Vec<crate::parser::Block>> {
    Python::try_attach(|py| -> Option<Vec<crate::parser::Block>> {
        if is_security_sensitive_directive(name) {
            return None;
        }
        if include_depth >= 16 {
            return Some(vec![crate::parser::Block::Warning {
                line: source_line as u32,
                message: "extension directive nesting depth limit exceeded".into(),
            }]);
        }
        let callable = {
            let guard = registry().lock().ok()?;
            guard.get(name)?.clone_ref(py)
        };
        let body = content.join("\n");
        if let Ok(result) = callable.bind(py).call1((args, body.as_str())) {
            if let Ok(rst) = result.extract::<String>() {
                return Some(parse_plugin_rst(
                    &rst,
                    parser_options,
                    base_dir,
                    include_depth.saturating_add(1),
                ));
            }
        }

        let options = PyDict::new(py);
        let mut body_lines = Vec::new();
        let option_spec = callable.bind(py).getattr("option_spec").ok();
        for line in content {
            if let Some((key, value)) = line
                .trim()
                .strip_prefix(':')
                .and_then(|s| s.split_once(':'))
                && !key.trim().is_empty()
            {
                let key = key.trim();
                let value = value.trim();
                let converted = option_spec
                    .as_ref()
                    .and_then(|spec| spec.get_item(key).ok())
                    .and_then(|converter| converter.call1((value,)).ok())
                    .unwrap_or_else(|| value.into_pyobject(py).unwrap().into_any());
                options.set_item(key, converted).ok()?;
            } else {
                body_lines.push(line.clone());
            }
        }
        let arguments: Vec<String> = if args.trim().is_empty() {
            Vec::new()
        } else {
            args.split_whitespace().map(str::to_owned).collect()
        };
        let content_list = PyList::new(py, &body_lines).ok()?;
        let state_machine_globals = PyDict::new(py);
        state_machine_globals
            .set_item(
                "_file_insertion_enabled",
                parser_options.file_insertion_enabled,
            )
            .ok()?;
        state_machine_globals
            .set_item("_raw_enabled", parser_options.raw_enabled)
            .ok()?;
        state_machine_globals
            .set_item(
                "_root_prefix",
                parser_options
                    .root_prefix
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned()),
            )
            .ok()?;
        state_machine_globals
            .set_item("_source_root_set", parser_options.source_root.is_some())
            .ok()?;
        py.run(
            c"from docutils.frontend import get_default_settings
from docutils.parsers.rst import Parser
from docutils.utils import new_document

class DocutilsRsStateMachine:
    reporter = None
    def __init__(self, source, line):
        self.source = source
        self.line = line
    def get_source_and_line(self, lineno=None):
        return self.source, self.line
    def nested_parse(self, content, offset, node):
        parser = Parser()
        settings = get_default_settings(parser)
        settings.file_insertion_enabled = _file_insertion_enabled and not _source_root_set
        settings.raw_enabled = _raw_enabled
        settings.root_prefix = _root_prefix
        document = new_document(self.source, settings=settings)
        parser.parse('\\n'.join(content), document)
        node.extend(document.children)
",
            Some(&state_machine_globals),
            Some(&state_machine_globals),
        )
        .ok()?;
        let state_machine = state_machine_globals
            .get_item("DocutilsRsStateMachine")
            .ok()??
            .call1((
                base_dir.join(format!("<{name}>")).to_string_lossy().as_ref(),
                source_line,
            ))
            .ok()?;
        let instance = callable
            .bind(py)
            .call1((
                name,
                arguments,
                options,
                content_list,
                0,
                0,
                format!(".. {name}:: {args}"),
                state_machine.clone(),
                state_machine,
            ))
            .ok()?;
        let result = instance.call_method0("run").ok()?;
        let nodes = result.cast::<PyList>().ok()?;
        let mut blocks = Vec::new();
        for node in nodes.iter() {
            if let Some(block) = python_node_to_block(&node) {
                blocks.push(block);
            }
        }
        Some(enforce_raw_policy(blocks, parser_options.raw_enabled))
    })?
}

fn parse_plugin_rst(
    rst: &str,
    options: &crate::ParserOptions,
    base_dir: &std::path::Path,
    include_depth: usize,
) -> Vec<crate::parser::Block> {
    let lines: Vec<&str> = rst.lines().collect();
    crate::parser::parse_plugin_blocks(&lines, options, base_dir, include_depth)
}

fn python_node_attributes(node: &Bound<'_, PyAny>) -> BTreeMap<String, NodeAttributeValue> {
    node.getattr("attributes")
        .ok()
        .and_then(|value| value.cast::<PyDict>().ok().cloned())
        .map(|dict| {
            dict.iter()
                .filter_map(|(key, value)| {
                    Some((
                        key.extract::<String>().ok()?,
                        python_attribute_value(&value),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn python_attribute_value(value: &Bound<'_, PyAny>) -> NodeAttributeValue {
    if value.is_none() {
        return NodeAttributeValue::None;
    }
    if let Ok(value) = value.extract::<bool>() {
        return NodeAttributeValue::Bool(value);
    }
    if let Ok(value) = value.extract::<i64>() {
        return NodeAttributeValue::Signed(value);
    }
    if let Ok(value) = value.extract::<u64>() {
        return NodeAttributeValue::Unsigned(value);
    }
    if let Ok(value) = value.extract::<f64>() {
        return if value.is_finite() {
            NodeAttributeValue::Float(value)
        } else {
            NodeAttributeValue::Opaque {
                type_name: "float".to_string(),
                repr: value.to_string(),
            }
        };
    }
    if let Ok(items) = value.cast::<PyList>() {
        return NodeAttributeValue::List(
            items
                .iter()
                .map(|item| python_attribute_value(&item))
                .collect(),
        );
    }
    if let Ok(dict) = value.cast::<PyDict>() {
        let mut values = BTreeMap::new();
        for (key, item) in dict.iter() {
            if let Ok(key) = key.extract::<String>() {
                values.insert(key, python_attribute_value(&item));
            } else {
                return NodeAttributeValue::Opaque {
                    type_name: value
                        .get_type()
                        .name()
                        .map(|name| name.to_string())
                        .unwrap_or_default(),
                    repr: value.str().map(|v| v.to_string()).unwrap_or_default(),
                };
            }
        }
        return NodeAttributeValue::Map(values);
    }
    NodeAttributeValue::Opaque {
        type_name: value
            .get_type()
            .name()
            .map(|name| name.to_string())
            .unwrap_or_default(),
        repr: value.str().map(|v| v.to_string()).unwrap_or_default(),
    }
}

fn attribute_text(attrs: &BTreeMap<String, NodeAttributeValue>, name: &str) -> String {
    match attrs.get(name) {
        Some(NodeAttributeValue::String(value)) => value.clone(),
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

fn python_children(node: &Bound<'_, PyAny>) -> Vec<Py<PyAny>> {
    node.getattr("children")
        .ok()
        .and_then(|value| value.cast::<PyList>().ok().cloned())
        .map(|items| items.iter().map(|child| child.unbind()).collect())
        .unwrap_or_default()
}

fn python_node_to_inline(node: &Bound<'_, PyAny>) -> Option<crate::parser::InlineBlock> {
    enum Task {
        Enter(Py<PyAny>),
        Build {
            tag: String,
            classes: String,
            child_count: usize,
        },
    }

    let py = node.py();
    let mut tasks = vec![Task::Enter(node.clone().unbind())];
    let mut values: Vec<Option<crate::parser::InlineBlock>> = Vec::new();
    while let Some(task) = tasks.pop() {
        match task {
            Task::Enter(node) => {
                let node = node.bind(py);
                // A node that can't yield a `tagname` string (or, for a
                // `#text` node, an `astext()` string) is simply
                // unconvertible. Push `None` and move on rather than
                // aborting the whole conversion: the enclosing `Build`
                // task's `values.drain(..).flatten()` already treats a
                // `None` entry as "omit this child", matching the original
                // recursive implementation's `filter_map` behavior of
                // skipping one bad node instead of dropping every sibling
                // and ancestor still queued on the stack.
                let Some(tag) = node
                    .getattr("tagname")
                    .ok()
                    .and_then(|t| t.extract::<String>().ok())
                else {
                    values.push(None);
                    continue;
                };
                if tag == "#text" {
                    let Some(text) = node
                        .call_method0("astext")
                        .ok()
                        .and_then(|t| t.extract::<String>().ok())
                    else {
                        values.push(None);
                        continue;
                    };
                    values.push(Some(crate::parser::InlineBlock::Text(text)));
                    continue;
                }
                let children = python_children(node);
                let classes = attribute_text(&python_node_attributes(node), "classes");
                let child_count = children.len();
                tasks.push(Task::Build {
                    tag,
                    classes,
                    child_count,
                });
                for child in children.into_iter().rev() {
                    tasks.push(Task::Enter(child));
                }
            }
            Task::Build {
                tag,
                classes,
                child_count,
            } => {
                let start = values.len().saturating_sub(child_count);
                let children = values.drain(start..).flatten().collect();
                let value = match tag.as_str() {
                    "emphasis" => crate::parser::InlineBlock::Emphasis(children),
                    "strong" => crate::parser::InlineBlock::Strong(children),
                    "literal" => crate::parser::InlineBlock::Literal(children),
                    "title_reference" => crate::parser::InlineBlock::TitleReference(children),
                    "inline" => crate::parser::InlineBlock::Inline { classes, children },
                    _ => crate::parser::InlineBlock::Inline {
                        classes: format!("role-{tag}"),
                        children,
                    },
                };
                values.push(Some(value));
            }
        }
    }
    values.pop().flatten()
}

fn python_node_to_block(node: &Bound<'_, PyAny>) -> Option<crate::parser::Block> {
    enum Task {
        Enter(Py<PyAny>),
        Build {
            node: Py<PyAny>,
            tag: String,
            text: String,
            attrs: BTreeMap<String, NodeAttributeValue>,
            child_count: usize,
        },
    }

    let py = node.py();
    let mut tasks = vec![Task::Enter(node.clone().unbind())];
    let mut values: Vec<Option<crate::parser::Block>> = Vec::new();
    while let Some(task) = tasks.pop() {
        let (node, tag, text, attrs, child_count) = match task {
            Task::Enter(node) => {
                let bound = node.bind(py);
                // See the matching comment in `python_node_to_inline`: skip
                // a single unconvertible node instead of aborting the
                // whole (stack-based) conversion.
                let Some(tag) = bound
                    .getattr("tagname")
                    .ok()
                    .and_then(|t| t.extract::<String>().ok())
                else {
                    values.push(None);
                    continue;
                };
                let text = bound
                    .call_method0("astext")
                    .ok()
                    .and_then(|value| value.extract::<String>().ok())
                    .unwrap_or_default();
                let attrs = python_node_attributes(bound);
                let children = python_children(bound);
                let child_count = children.len();
                tasks.push(Task::Build {
                    node,
                    tag,
                    text,
                    attrs,
                    child_count,
                });
                for child in children.into_iter().rev() {
                    tasks.push(Task::Enter(child));
                }
                continue;
            }
            Task::Build {
                node,
                tag,
                text,
                attrs,
                child_count,
            } => (node, tag, text, attrs, child_count),
        };
        let start = values.len().saturating_sub(child_count);
        let children: Vec<crate::parser::Block> = values.drain(start..).flatten().collect();
        let value = match tag.as_str() {
            "paragraph" | "title" | "term" | "rubric" => {
                let bound = node.bind(py);
                let inline_children: Vec<crate::parser::InlineBlock> = python_children(bound)
                    .into_iter()
                    .filter_map(|child| python_node_to_inline(child.bind(py)))
                    .collect();
                if inline_children.is_empty() && !text.is_empty() {
                    crate::parser::Block::Paragraph { text, line: 0 }
                } else {
                    crate::parser::Block::RichParagraph {
                        children: inline_children,
                        line: 0,
                    }
                }
            }
            "literal_block" => crate::parser::Block::LiteralBlock {
                classes: attribute_text(&attrs, "classes"),
                text,
                caption: None,
                tokens: None,
            },
            "raw" => crate::parser::Block::Raw {
                format: attribute_text(&attrs, "format"),
                text,
            },
            "bullet_list" => crate::parser::Block::BulletList {
                bullet: '*',
                items: children.into_iter().map(|child| vec![child]).collect(),
            },
            _ => crate::parser::Block::Extension {
                class_name: node
                    .bind(py)
                    .getattr("__class__")
                    .ok()
                    .and_then(|class| class.getattr("__name__").ok())
                    .and_then(|name| name.extract::<String>().ok())
                    .unwrap_or(tag),
                attrs,
                children,
            },
        };
        values.push(Some(value));
    }
    values.pop().flatten()
}

/// Register a Python callable as a parse-time directive handler.
///
/// The callable receives `(arguments, body)` and returns replacement RST.
/// This is the native parser's intentionally small extension contract; full
/// docutils `Directive` class construction remains outside this bridge.
pub fn register_python_directive(name: &str, callable: Py<PyAny>) {
    if let Ok(mut guard) = registry().lock() {
        guard.insert(name.to_string(), callable);
    }
}

/// Register a Python callable as a parse-time interpreted-text role handler.
///
/// The preferred bridge contract is `(text) -> replacement_text`. For
/// compatibility with the common docutils role shape, invocation also tries
/// `(name, rawtext, text, lineno, inliner, options, content)` before the
/// compact form. A returned string becomes an inline node.
pub fn register_python_role(name: &str, callable: Py<PyAny>) {
    if let Ok(mut guard) = role_registry().lock() {
        guard.insert(name.to_string(), callable);
    }
}

pub struct PythonRoleNode {
    pub kind: NodeKind,
    pub text: String,
}

pub struct PythonRoleResult {
    pub nodes: Vec<PythonRoleNode>,
    pub messages: Vec<String>,
}

fn role_registry() -> &'static Mutex<HashMap<String, Py<PyAny>>> {
    static R: OnceLock<Mutex<HashMap<String, Py<PyAny>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Invoke a registered Python role and return replacement inline text.
pub fn invoke_python_role(
    name: &str,
    content: &str,
    options: &crate::ParserOptions,
) -> Option<PythonRoleResult> {
    Python::try_attach(|py| -> Option<PythonRoleResult> {
        let callable = {
            let guard = role_registry().lock().ok()?;
            guard.get(name)?.clone_ref(py)
        };
        let fallback = callable.bind(py).call1((content,));
        if let Ok(result) = fallback {
            if let Some(result) = role_result_nodes(&result) {
                return Some(result);
            }
        }
        let role_options = PyDict::new(py);
        role_options
            .set_item("file_insertion_enabled", options.file_insertion_enabled)
            .ok()?;
        role_options.set_item("raw_enabled", options.raw_enabled).ok()?;
        role_options
            .set_item(
                "root_prefix",
                options
                    .root_prefix
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned()),
            )
            .ok()?;
        role_options
            .set_item("source_root", options.source_root.as_ref().map(|path| {
                path.to_string_lossy().into_owned()
            }))
            .ok()?;
        role_options
            .set_item(
                "include_outside_srcroot_patterns",
                &options.include_outside_srcroot_patterns,
            )
            .ok()?;
        let result = callable.bind(py).call(
            (
                name,
                content,
                content,
                0,
                py.None(),
                role_options,
                Vec::<String>::new(),
            ),
            None,
        );
        role_result_nodes(&result.ok()?)
    })?
}

fn role_result_nodes(result: &Bound<'_, PyAny>) -> Option<PythonRoleResult> {
    if let Ok(text) = result.extract::<String>() {
        return Some(PythonRoleResult {
            nodes: vec![PythonRoleNode {
                kind: NodeKind::Inline {
                    classes: "role".to_string(),
                },
                text,
            }],
            messages: Vec::new(),
        });
    }
    let tuple = result.cast::<PyTuple>().ok()?;
    let nodes_item = tuple.get_item(0).ok()?;
    let nodes = nodes_item.cast::<PyList>().ok()?;
    let mut output = Vec::new();
    for node in nodes.iter() {
        let tag = node.getattr("tagname").ok()?.extract::<String>().ok()?;
        let text = node.call_method0("astext").ok()?.extract::<String>().ok()?;
        let kind = match tag.as_str() {
            "emphasis" => NodeKind::Emphasis,
            "strong" => NodeKind::Strong,
            "literal" => NodeKind::Literal,
            "title_reference" => NodeKind::TitleReference,
            "inline" => NodeKind::Inline {
                classes: "role".to_string(),
            },
            _ => NodeKind::Inline {
                classes: format!("role-{tag}"),
            },
        };
        output.push(PythonRoleNode { kind, text });
    }
    let messages_item = tuple.get_item(1).ok()?;
    let messages = messages_item
        .cast::<PyList>()
        .ok()?
        .iter()
        .filter_map(|message| message.call_method0("astext").ok()?.extract().ok())
        .collect();
    Some(PythonRoleResult {
        nodes: output,
        messages,
    })
}

#[pyfunction(name = "register_directive")]
pub(crate) fn py_register_directive(name: &str, callable: Py<PyAny>) -> PyResult<()> {
    let mut guard = registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("plugin registry poisoned"))?;
    guard.insert(name.to_string(), callable);
    Ok(())
}

#[pyfunction(name = "register_role")]
pub(crate) fn py_register_role(name: &str, callable: Py<PyAny>) -> PyResult<()> {
    let mut guard = role_registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("role registry poisoned"))?;
    guard.insert(name.to_string(), callable);
    Ok(())
}

#[pyfunction(name = "unregister_role")]
pub(crate) fn py_unregister_role(name: &str) -> PyResult<bool> {
    let mut guard = role_registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("role registry poisoned"))?;
    Ok(guard.remove(name).is_some())
}

#[pyfunction(name = "unregister_directive")]
pub(crate) fn py_unregister_directive(name: &str) -> PyResult<bool> {
    let mut guard = registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("plugin registry poisoned"))?;
    Ok(guard.remove(name).is_some())
}

#[pyfunction(name = "registered_directives")]
pub(crate) fn py_registered_directives(py: Python<'_>) -> PyResult<Vec<Py<PyString>>> {
    let guard = registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("plugin registry poisoned"))?;
    Ok(guard
        .keys()
        .map(|k| PyString::new(py, k).unbind())
        .collect())
}

#[pyfunction(name = "clear_directives")]
pub(crate) fn py_clear_directives() -> PyResult<()> {
    let mut guard = registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("plugin registry poisoned"))?;
    guard.clear();
    Ok(())
}

#[pyfunction(name = "register_transform")]
pub(crate) fn py_register_transform(name: &str, callable: Py<PyAny>) -> PyResult<()> {
    let mut guard = transform_registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("transform registry poisoned"))?;
    // Replace any existing entry with the same name to preserve uniqueness
    // by name while keeping insertion order otherwise.
    if let Some(slot) = guard.iter_mut().find(|(n, _)| n == name) {
        slot.1 = callable;
    } else {
        guard.push((name.to_string(), callable));
    }
    Ok(())
}

#[pyfunction(name = "unregister_transform")]
pub(crate) fn py_unregister_transform(name: &str) -> PyResult<bool> {
    let mut guard = transform_registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("transform registry poisoned"))?;
    let before = guard.len();
    guard.retain(|(n, _)| n != name);
    Ok(guard.len() != before)
}

#[pyfunction(name = "registered_transforms")]
pub(crate) fn py_registered_transforms(py: Python<'_>) -> PyResult<Vec<Py<PyString>>> {
    let guard = transform_registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("transform registry poisoned"))?;
    Ok(guard
        .iter()
        .map(|(k, _)| PyString::new(py, k).unbind())
        .collect())
}

#[pyfunction(name = "clear_transforms")]
pub(crate) fn py_clear_transforms() -> PyResult<()> {
    let mut guard = transform_registry()
        .lock()
        .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("transform registry poisoned"))?;
    guard.clear();
    Ok(())
}

// ── extension-node visit/depart registry (ADR 0006) ────────────────────────
//
// Backs `NodeKind::Extension`: a real Sphinx extension's
// `app.add_node(cls, **format_pairs)` registers a `(visit, depart)`
// callable pair per builder *format* (`"html"`, `"latex"`, `"man"`,
// `"text"`, `"odt"`, `"xml"`, ...) for its own node class. Keyed by
// `(class_name, format)` rather than just `class_name` because upstream's
// model is exactly that granular (a format with no registered pair falls
// back to rendering children only, matching upstream's
// `unknown_visit`/base-class dispatch fallback).
//
// Unlike the directive/transform registries above, this one is populated
// via a plain Rust function ([`register_node_visitor`]), not a
// `#[pyfunction]` — the only caller is
// `sphinxdocrs::app_facade::PyAppFacade::add_node`, a normal Rust call
// site (`docutilsrs` is an ordinary path dependency of `sphinxdocrs`, so
// no Python round-trip is needed to reach this registry from there).

fn node_visitor_registry()
-> &'static Mutex<HashMap<(String, String), (Py<PyAny>, Option<Py<PyAny>>)>> {
    static R: OnceLock<Mutex<HashMap<(String, String), (Py<PyAny>, Option<Py<PyAny>>)>>> =
        OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Register a `(visit, depart)` callable pair for `class_name` under
/// builder `format`. Overwrites any existing registration for the same
/// `(class_name, format)` pair (mirrors `override=True` semantics — the
/// caller is expected to have already checked `override` if that matters).
pub fn register_node_visitor(
    class_name: String,
    format: String,
    visit: Py<PyAny>,
    depart: Option<Py<PyAny>>,
) {
    if let Ok(mut guard) = node_visitor_registry().lock() {
        guard.insert((class_name, format), (visit, depart));
    }
}

/// True if a visit callable is registered for `(class_name, format)`.
pub fn has_node_visitor(class_name: &str, format: &str) -> bool {
    node_visitor_registry()
        .lock()
        .map(|g| g.contains_key(&(class_name.to_string(), format.to_string())))
        .unwrap_or(false)
}

/// Invoke the registered `visit` callable for `(class_name, format)`,
/// passing `attrs` as a plain `dict`. Returns the text it produced (the
/// node's "opening" markup, emitted before its children are rendered), or
/// `None` if nothing is registered or the callable raised / didn't return
/// a `str` — a plugin bug must never abort the surrounding build, the same
/// fail-soft contract as [`invoke_plugin`].
pub fn invoke_node_visit(
    class_name: &str,
    format: &str,
    attrs: &BTreeMap<String, NodeAttributeValue>,
) -> Option<String> {
    invoke_node_hook(class_name, format, attrs, true)
}

/// Same as [`invoke_node_visit`] but calls the `depart` callable (the
/// node's "closing" markup, emitted after its children have been
/// rendered). Returns `None` (renders no closing text) if no `depart` was
/// registered for this pair, even if a `visit` was.
pub fn invoke_node_depart(
    class_name: &str,
    format: &str,
    attrs: &BTreeMap<String, NodeAttributeValue>,
) -> Option<String> {
    invoke_node_hook(class_name, format, attrs, false)
}

fn invoke_node_hook(
    class_name: &str,
    format: &str,
    attrs: &BTreeMap<String, NodeAttributeValue>,
    is_visit: bool,
) -> Option<String> {
    Python::try_attach(|py| -> Option<String> {
        let cb = {
            let guard = node_visitor_registry().lock().ok()?;
            let (visit, depart) = guard.get(&(class_name.to_string(), format.to_string()))?;
            if is_visit {
                visit.clone_ref(py)
            } else {
                depart.as_ref()?.clone_ref(py)
            }
        };
        let dict = pyo3::types::PyDict::new(py);
        for (k, v) in attrs {
            dict.set_item(k, node_attribute_to_py(py, v)).ok()?;
        }
        let result = cb.bind(py).call1((dict,)).ok()?;
        result.extract::<String>().ok()
    })?
}

pub(crate) fn node_attribute_to_py<'py>(
    py: Python<'py>,
    value: &NodeAttributeValue,
) -> Bound<'py, PyAny> {
    match value {
        NodeAttributeValue::String(value) => value.into_pyobject(py).unwrap().into_any(),
        NodeAttributeValue::Bool(value) => {
            pyo3::types::PyBool::new(py, *value).to_owned().into_any()
        }
        NodeAttributeValue::Signed(value) => value.into_pyobject(py).unwrap().into_any(),
        NodeAttributeValue::Unsigned(value) => value.into_pyobject(py).unwrap().into_any(),
        NodeAttributeValue::Float(value) => value.into_pyobject(py).unwrap().into_any(),
        NodeAttributeValue::None => py.None().into_bound(py),
        NodeAttributeValue::Opaque { repr, .. } => repr.into_pyobject(py).unwrap().into_any(),
        NodeAttributeValue::List(values) => {
            let list = PyList::empty(py);
            for item in values {
                list.append(node_attribute_to_py(py, item)).unwrap();
            }
            list.into_any()
        }
        NodeAttributeValue::Map(values) => {
            let dict = PyDict::new(py);
            for (key, item) in values {
                dict.set_item(key, node_attribute_to_py(py, item)).unwrap();
            }
            dict.into_any()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{Block, InlineBlock};

    #[test]
    fn python_paragraph_conversion_preserves_inline_children() {
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"from docutils import nodes
p = nodes.paragraph(text='before ')
p += nodes.emphasis(text='inside')
",
                None,
                Some(&globals),
            )
            .unwrap();
            let paragraph = globals.get_item("p").unwrap().unwrap();

            let block = python_node_to_block(&paragraph).expect("paragraph conversion");
            match block {
                Block::RichParagraph { children, .. } => {
                    assert!(
                        matches!(children[0], InlineBlock::Text(ref text) if text == "before ")
                    );
                    assert!(matches!(children[1], InlineBlock::Emphasis(ref nested)
                        if matches!(nested.as_slice(), [InlineBlock::Text(text)] if text == "inside")));
                }

                _ => panic!("expected rich paragraph"),
            }
        });
    }

    #[test]
    fn python_block_conversion_skips_unconvertible_child_instead_of_aborting() {
        // Regression test: `python_node_to_block`'s stack-based rewrite
        // used `?` to bail out of the whole conversion the moment any
        // single node (anywhere in the subtree) lacked a usable
        // `tagname`. The original recursive implementation instead used
        // `filter_map`, which drops only the unconvertible node and keeps
        // its siblings/ancestors. A single malformed child (e.g. from a
        // buggy extension) should not silently delete the rest of the
        // document.
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"from docutils import nodes
class Bogus:
    pass
p = nodes.paragraph()
p += nodes.Text('good text')
p.children.append(Bogus())
",
                None,
                Some(&globals),
            )
            .unwrap();
            let paragraph = globals.get_item("p").unwrap().unwrap();

            let block = python_node_to_block(&paragraph);
            assert!(
                block.is_some(),
                "a single unconvertible child must not abort the whole conversion"
            );
            match block.unwrap() {
                Block::RichParagraph { children, .. } => {
                    assert!(
                        children
                            .iter()
                            .any(|c| matches!(c, InlineBlock::Text(t) if t == "good text")),
                        "the convertible sibling should still be present"
                    );
                }
                _ => panic!("expected rich paragraph"),
            }
        });
    }

    #[test]
    fn python_inline_conversion_skips_unconvertible_child_instead_of_aborting() {
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"from docutils import nodes
class Bogus:
    pass
e = nodes.emphasis()
e += nodes.Text('good text')
e.children.append(Bogus())
",
                None,
                Some(&globals),
            )
            .unwrap();
            let emphasis = globals.get_item("e").unwrap().unwrap();

            let inline = python_node_to_inline(&emphasis);
            assert!(
                inline.is_some(),
                "a single unconvertible child must not abort the whole conversion"
            );
            match inline.unwrap() {
                InlineBlock::Emphasis(children) => {
                    assert!(
                        children
                            .iter()
                            .any(|c| matches!(c, InlineBlock::Text(t) if t == "good text")),
                        "the convertible sibling should still be present"
                    );
                }
                _ => panic!("expected emphasis"),
            }
        });
    }
}

#[cfg(test)]
mod native_source_parser_tests {
    use super::{NativeSourceParser, ParsedSource, has_native_parser, invoke_native_parser};
    use crate::ParserOptions;
    use crate::doctree::Doctree;
    use pyo3::prelude::*;
    use pyo3::types::PyDict;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    struct RawFixtureParser;

    impl NativeSourceParser for RawFixtureParser {
        fn name(&self) -> &str {
            "fixture-raw-filter"
        }

        fn supported_filetypes(&self) -> &[&str] {
            &["fixture-raw-filter"]
        }

        fn suffixes(&self) -> &[&str] {
            &[".fixture-raw-filter"]
        }

        fn parse(
            &self,
            _source: &str,
            source_path: &str,
            _options: &ParserOptions,
        ) -> Result<ParsedSource, String> {
            let mut tree = Doctree::new_document(source_path);
            let raw = tree.append(
                tree.root(),
                crate::doctree::NodeKind::Raw {
                    format: "html".into(),
                },
            );
            tree.append(
                raw,
                crate::doctree::NodeKind::Text("<script>unsafe</script>".into()),
            );
            Ok(ParsedSource {
                tree,
                included_files: Vec::new(),
            })
        }
    }

    struct FixtureParser {
        name: &'static str,
        filetypes: &'static [&'static str],
        suffixes: &'static [&'static str],
        fail: bool,
    }

    impl NativeSourceParser for FixtureParser {
        fn name(&self) -> &str {
            self.name
        }

        fn supported_filetypes(&self) -> &[&str] {
            self.filetypes
        }

        fn suffixes(&self) -> &[&str] {
            self.suffixes
        }

        fn parse(
            &self,
            source: &str,
            source_path: &str,
            options: &ParserOptions,
        ) -> Result<ParsedSource, String> {
            if self.fail {
                return Err("fixture parser failure".into());
            }
            assert!(!source.is_empty());
            assert!(options.raw_enabled);
            Ok(ParsedSource {
                tree: Doctree::new_document(source_path),
                included_files: vec![PathBuf::from("included.txt")],
            })
        }
    }

    #[test]
    fn native_parser_registration_validation_dispatch_and_errors() {
        assert!(
            super::register_native_parser(Box::new(FixtureParser {
                name: "empty",
                filetypes: &[],
                suffixes: &[],
                fail: false,
            }))
            .is_err()
        );
        assert!(
            super::register_native_parser(Box::new(FixtureParser {
                name: "bad-suffix",
                filetypes: &["bad-suffix"],
                suffixes: &["ipynb"],
                fail: false,
            }))
            .is_err()
        );

        let parser = || {
            Box::new(FixtureParser {
                name: "fixture-native",
                filetypes: &["fixture-native"],
                suffixes: &[".fixture-native"],
                fail: false,
            }) as Box<dyn NativeSourceParser>
        };
        super::register_native_parser(parser()).unwrap();
        super::register_native_parser(parser()).unwrap();

        assert!(has_native_parser("fixture-native"));
        assert!(!has_native_parser("missing-fixture"));
        assert_eq!(
            super::discover_parser_for_suffix(".fixture-native").as_deref(),
            Some("fixture-native")
        );
        assert_eq!(
            super::discover_parser_for_suffix(".missing-fixture"),
            None
        );

        let options = ParserOptions::default();
        let parsed = invoke_native_parser(
            "fixture-native",
            "source",
            "example.fixture-native",
            &options,
        )
        .unwrap()
        .unwrap();
        assert!(matches!(
            &parsed.tree.node(parsed.tree.root()).kind,
            crate::doctree::NodeKind::Document { source, .. }
                if source == "example.fixture-native"
        ));
        assert_eq!(parsed.included_files, [PathBuf::from("included.txt")]);
        assert!(
            invoke_native_parser("missing-fixture", "source", "missing", &options)
                .unwrap()
                .is_none()
        );

        assert!(
            super::register_native_parser(Box::new(FixtureParser {
                name: "different-fixture",
                filetypes: &["fixture-native"],
                suffixes: &[".different-fixture"],
                fail: false,
            }))
            .is_err()
        );
        super::register_native_parser(Box::new(FixtureParser {
            name: "fixture-native-error",
            filetypes: &["fixture-native-error"],
            suffixes: &[".fixture-native-error"],
            fail: true,
        }))
        .unwrap();
        assert_eq!(
            invoke_native_parser(
                "fixture-native-error",
                "source",
                "example.fixture-native-error",
                &options
            )
            .unwrap_err(),
            "fixture parser failure"
        );

        assert_eq!(
            crate::DocumentFormat::from_path(std::path::Path::new("input.fixture-native")),
            crate::DocumentFormat::Custom("fixture-native".into())
        );
        assert_eq!(
            crate::DocumentFormat::from_path(std::path::Path::new("input.tex")),
            crate::DocumentFormat::Tex
        );
        assert_eq!(
            crate::DocumentFormat::from_path(std::path::Path::new("input.unknown")),
            crate::DocumentFormat::Rst
        );
        let parsed = crate::parse_document_with_options(
            "source",
            "input.fixture-native",
            crate::DocumentFormat::Custom("fixture-native".into()),
            &options,
        );
        assert_eq!(parsed.nodes_len(), 1);
        for (filetype, expected) in [
            ("missing-fixture", "no native parser is registered"),
            ("fixture-native-error", "fixture parser failure"),
        ] {
            let failed = crate::parse_document_with_options(
                "source",
                "input.custom",
                crate::DocumentFormat::Custom(filetype.into()),
                &options,
            );
            assert!(matches!(
                &failed.node(failed.root()).kind,
                crate::doctree::NodeKind::Document { .. }
            ));
            assert!(
                (0..failed.nodes_len()).any(|node| matches!(
                    &failed.node(node).kind,
                    crate::doctree::NodeKind::Text(text) if text.contains(expected)
                )),
                "custom parser errors must be represented in the returned tree"
            );
        }
    }

    #[test]
    fn native_parser_raw_nodes_are_filtered_when_raw_is_disabled() {
        super::register_native_parser(Box::new(RawFixtureParser)).unwrap();
        let parsed = invoke_native_parser(
            "fixture-raw-filter",
            "source",
            "example.fixture-raw-filter",
            &ParserOptions {
                raw_enabled: false,
                ..ParserOptions::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(parsed.tree.node(parsed.tree.root()).children.len(), 1);
        assert!((0..parsed.tree.nodes_len()).any(|id| matches!(
            parsed.tree.node(id).kind,
            crate::doctree::NodeKind::SystemMessage { level: 2, .. }
        )));
        assert!(
            !(0..parsed.tree.nodes_len())
                .any(|id| matches!(parsed.tree.node(id).kind, crate::doctree::NodeKind::Raw { .. }))
        );
        assert!(
            !String::from_utf8(parsed.tree.to_bytes())
                .unwrap()
                .contains("<script>unsafe</script>")
        );
    }

    #[test]
    fn native_directives_inherit_safety_options_and_filter_raw_nodes() {
        use crate::parser::Block;

        super::register_native_directive(
            "fixture-native-directive",
            |args, content, options, base_dir, include_depth| {
                assert_eq!(args, "argument");
                assert_eq!(content, ["body"]);
                assert_eq!(base_dir, std::path::Path::new("/fixture"));
                assert_eq!(include_depth, 7);
                assert!(!options.file_insertion_enabled);
                let raw = || Block::Raw {
                    format: "html".into(),
                    text: "<script>unsafe()</script>".into(),
                };
                Some(vec![
                    Block::BlockQuote(vec![raw()]),
                    Block::BulletList {
                        bullet: '*',
                        items: vec![vec![raw()]],
                    },
                    Block::EnumeratedList {
                        enumtype: "arabic",
                        prefix: "1".into(),
                        suffix: ".".into(),
                        start: Some(1),
                        items: vec![vec![raw()]],
                    },
                    Block::DefinitionList {
                        items: vec![crate::parser::DefItem {
                            terms: Vec::new(),
                            definition: vec![raw()],
                        }],
                    },
                    Block::FieldList {
                        items: vec![crate::parser::FieldItem {
                            name: "field".into(),
                            body: vec![raw()],
                            body_text: String::new(),
                        }],
                    },
                    Block::Section {
                        title: "section".into(),
                        level: 1,
                        classes: String::new(),
                        children: vec![raw()],
                    },
                    Block::Admonition {
                        kind: "note",
                        children: vec![raw()],
                    },
                    Block::Container {
                        classes: String::new(),
                        children: vec![raw()],
                    },
                    Block::GenericAdmonition {
                        title: "title".into(),
                        classes: String::new(),
                        children: vec![raw()],
                    },
                    Block::Epigraph {
                        classes: String::new(),
                        children: vec![raw()],
                    },
                    Block::ObjectDescription {
                        classes: String::new(),
                        ids: String::new(),
                        no_contents_entry: false,
                        sig_text: String::new(),
                        aliases: Vec::new(),
                        children: vec![raw()],
                    },
                    Block::VersionModified {
                        kind: "versionadded",
                        version: "1".into(),
                        children: vec![raw()],
                    },
                    Block::PluginResult(vec![raw()]),
                    Block::Extension {
                        class_name: "FixtureNode".into(),
                        attrs: BTreeMap::new(),
                        children: vec![raw()],
                    },
                    Block::Figure {
                        uri: "image.png".into(),
                        alt: None,
                        width: None,
                        height: None,
                        classes: String::new(),
                        target: None,
                        caption: None,
                        legend: vec![raw()],
                    },
                    Block::Footnote {
                        label: "1".into(),
                        body: vec![raw()],
                    },
                    Block::Citation {
                        label: "key".into(),
                        body: vec![raw()],
                    },
                    Block::Paragraph {
                        text: "preserved text".into(),
                        line: 0,
                    },
                ])
            },
        );
        let mut options = ParserOptions {
            file_insertion_enabled: false,
            raw_enabled: false,
            ..ParserOptions::default()
        };
        let blocks = super::invoke_native_directive(
            "fixture-native-directive",
            "argument",
            &["body"],
            &options,
            std::path::Path::new("/fixture"),
            7,
        )
        .unwrap();
        let is_warning = |blocks: &[Block]| {
            matches!(blocks, [Block::Warning { message, .. }] if message == "raw content is disabled")
        };
        assert!(matches!(&blocks[0], Block::BlockQuote(children) if is_warning(children)));
        assert!(matches!(&blocks[1], Block::BulletList { items, .. } if is_warning(&items[0])));
        assert!(matches!(&blocks[2], Block::EnumeratedList { items, .. } if is_warning(&items[0])));
        assert!(matches!(&blocks[3], Block::DefinitionList { items } if is_warning(&items[0].definition)));
        assert!(matches!(&blocks[4], Block::FieldList { items } if is_warning(&items[0].body)));
        assert!(matches!(&blocks[5], Block::Section { children, .. } if is_warning(children)));
        assert!(matches!(&blocks[6], Block::Admonition { children, .. } if is_warning(children)));
        assert!(matches!(&blocks[7], Block::Container { children, .. } if is_warning(children)));
        assert!(matches!(&blocks[8], Block::GenericAdmonition { children, .. } if is_warning(children)));
        assert!(matches!(&blocks[9], Block::Epigraph { children, .. } if is_warning(children)));
        assert!(matches!(&blocks[10], Block::ObjectDescription { children, .. } if is_warning(children)));
        assert!(matches!(&blocks[11], Block::VersionModified { children, .. } if is_warning(children)));
        assert!(matches!(&blocks[12], Block::PluginResult(children) if is_warning(children)));
        assert!(matches!(&blocks[13], Block::Extension { children, .. } if is_warning(children)));
        assert!(matches!(&blocks[14], Block::Figure { legend, .. } if is_warning(legend)));
        assert!(matches!(&blocks[15], Block::Footnote { body, .. } if is_warning(body)));
        assert!(matches!(&blocks[16], Block::Citation { body, .. } if is_warning(body)));
        assert!(matches!(&blocks[17], Block::Paragraph { text, .. } if text == "preserved text"));

        options.raw_enabled = true;
        let blocks = super::invoke_native_directive(
            "fixture-native-directive",
            "argument",
            &["body"],
            &options,
            std::path::Path::new("/fixture"),
            7,
        )
        .unwrap();
        assert!(matches!(
            &blocks[0],
            Block::BlockQuote(children) if matches!(children.as_slice(), [Block::Raw { .. }])
        ));
        assert!(
            super::invoke_native_directive(
                "include",
                "outside.rst",
                &[],
                &options,
                std::path::Path::new("/fixture"),
                0,
            )
            .is_none()
        );
        assert!(super::is_security_sensitive_directive("custom:literalinclude"));
        assert!(super::is_security_sensitive_directive("raw"));
        assert!(!super::is_security_sensitive_directive("fixture-native-directive"));
    }

    #[test]
    fn python_parser_receives_fail_closed_safety_options_and_raw_nodes_are_filtered() {
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"from docutils import nodes
from docutils.parsers.rst import Parser

class FixtureParser(Parser):
    supported = ('fixture-python-safety',)
    def parse(self, source, document):
        settings = document.settings
        document += nodes.paragraph(
            text=f'file={settings.file_insertion_enabled};raw={settings.raw_enabled};root={settings.root_prefix}'
        )
        document += nodes.raw('', '<script>unsafe()</script>', format='html')

FixtureParser",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let parser = globals
                .get_item("FixtureParser")
                .unwrap()
                .unwrap()
                .unbind();
            super::register_python_source_parser("fixture-python-safety", parser).unwrap();
        });

        let options = ParserOptions {
            file_insertion_enabled: true,
            raw_enabled: false,
            root_prefix: Some(PathBuf::from("/root-prefix")),
            source_root: Some(PathBuf::from("/source-root")),
            include_outside_srcroot_patterns: vec!["../README.md".into()],
        };
        let parsed = super::invoke_python_source_parser(
            "fixture-python-safety",
            "fixture source",
            "/source-root/example.fixture",
            &options,
        )
        .unwrap()
        .unwrap();
        let text = (0..parsed.tree.nodes_len())
            .filter_map(|id| match &parsed.tree.node(id).kind {
                crate::doctree::NodeKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert!(text.contains("file=False;raw=False;root=/root-prefix"));
        assert!(text.contains("raw content is disabled"));
        assert!(
            !(0..parsed.tree.nodes_len())
                .any(|id| matches!(&parsed.tree.node(id).kind, crate::doctree::NodeKind::Raw { .. }))
        );
    }

    #[test]
    fn python_directive_nested_parse_disables_file_reads_under_source_root() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "docutilsrs-plugin-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("secret.txt"), "outside parser boundary").unwrap();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"from docutils import nodes
from docutils.parsers.rst import Directive

class FixtureDirective(Directive):
    has_content = True
    def run(self):
        container = nodes.container()
        self.state.nested_parse(self.content, 0, container)
        return [nodes.paragraph(text=container.astext())]

FixtureDirective",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let directive = globals
                .get_item("FixtureDirective")
                .unwrap()
                .unwrap()
                .unbind();
            super::register_python_directive("fixture-nested-sandbox", directive);
        });

        let options = ParserOptions {
            file_insertion_enabled: true,
            raw_enabled: false,
            root_prefix: None,
            source_root: Some(directory.clone()),
            include_outside_srcroot_patterns: Vec::new(),
        };
        let blocks = super::invoke_python_directive(
            "fixture-nested-sandbox",
            "",
            &[
                ".. include:: secret.txt".into(),
                ".. raw:: html".into(),
                "   <script>unsafe()</script>".into(),
            ],
            1,
            &options,
            &directory,
            0,
        )
        .unwrap();
        let tree = crate::parser::lower_plugin_blocks(
            blocks,
            &directory.join("document.rst").to_string_lossy(),
            &options,
        );
        let text = (0..tree.nodes_len())
            .filter_map(|id| match &tree.node(id).kind {
                crate::doctree::NodeKind::Text(value) => Some(value.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert!(text.contains("include"));
        assert!(text.contains("raw"));
        assert!(!text.contains("outside parser boundary"));
        assert!(
            !(0..tree.nodes_len())
                .any(|id| matches!(&tree.node(id).kind, crate::doctree::NodeKind::Raw { .. }))
        );
        let rendered = crate::html5_writer::html5(
            &tree,
            &crate::cli::Html5Options::default(),
            &crate::cli::CommonOptions::default(),
        );
        assert!(!rendered.contains("<script>unsafe()"));
        assert!(rendered.contains("&lt;script&gt;unsafe()&lt;/script&gt;"));
        std::fs::remove_file(directory.join("secret.txt")).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
}
