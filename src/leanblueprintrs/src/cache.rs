//! Content-addressed incremental cache and HTML/JSON/lean_decls site builder.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::schema::{
    BlueprintError, BlueprintNode, BlueprintSnapshot, import_leanarchitect_dir, validate_snapshot,
};
use crate::status::{
    NodeStatus, compute_statuses, escape_html, export_lean_decls, render_dep_graph_html,
    sanitize_anchor,
};
use crate::tex_ast::{BlueprintDocumentAst, SectionItem, SectionNode, parse_content_tex, render_safe_tex_text};

#[derive(Debug, Clone)]
pub struct BuildRequest {
    pub blueprint_json_dir: PathBuf,
    pub content_tex: Option<PathBuf>,
    pub docgen_sqlite: Option<PathBuf>,
    pub outdir: PathBuf,
    pub cache_manifest: PathBuf,
    pub toolchain: Option<String>,
    pub force_rebuild: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStats {
    pub total_modules: usize,
    pub rebuilt_modules: usize,
    pub cached_modules: usize,
    pub docgen_rebuilt: usize,
    pub docgen_cached: usize,
    pub hit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildReport {
    pub snapshot: BlueprintSnapshot,
    pub statuses: BTreeMap<String, NodeStatus>,
    pub stats: CacheStats,
    pub generated_files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CacheManifest {
    schema_version: u32,
    global_digest: String,
    module_digests: BTreeMap<String, String>,
    docgen_digests: BTreeMap<String, String>,
}

/// Build the blueprint web site (`index.html`, `sect0001.html`,
/// `dep_graph_document.html`, `blueprint_summary.json`, `lean_decls`, and
/// optional incremental `doc-gen4` API pages) using a content-addressed cache.
pub fn build_blueprint_site(req: &BuildRequest) -> Result<BuildReport, BlueprintError> {
    build_blueprint_site_with_resolver(req, &|_| None)
}

/// Variant of [`build_blueprint_site`] that consults a caller-supplied
/// declaration URL resolver (for example `sphinxdocrs`'s `LeanDomain`) before
/// falling back to local `doc-gen4` SQLite pages or `project_dochome`.
pub fn build_blueprint_site_with_resolver(
    req: &BuildRequest,
    external_decl_url: &dyn Fn(&str) -> Option<String>,
) -> Result<BuildReport, BlueprintError> {
    fs::create_dir_all(&req.outdir).map_err(|e| BlueprintError::Io {
        path: req.outdir.display().to_string(),
        message: e.to_string(),
    })?;

    let mut snapshot = import_leanarchitect_dir(&req.blueprint_json_dir, req.toolchain.clone())?;
    validate_snapshot(&mut snapshot);

    let ast = match &req.content_tex {
        Some(path) if path.is_file() => parse_content_tex(path)?,
        _ => BlueprintDocumentAst::default(),
    };

    let colors = ast.metadata.colors.clone();
    let statuses = compute_statuses(&snapshot, &colors);

    let mut local_decl_modules: BTreeMap<String, String> = BTreeMap::new();
    let mut docgen_digests: BTreeMap<String, String> = BTreeMap::new();
    #[cfg(feature = "doc-gen4-sqlite")]
    let docgen_modules = if let Some(db) = &req.docgen_sqlite
        && db.is_file()
    {
        let mods = crate::docgen::read_docgen_sqlite(db)?;
        for (mod_name, m) in &mods {
            docgen_digests.insert(mod_name.clone(), m.row_digest.clone());
            for decl in &m.declarations {
                local_decl_modules.insert(decl.name.clone(), mod_name.clone());
            }
        }
        Some(mods)
    } else {
        None
    };

    let mut module_digests: BTreeMap<String, String> = BTreeMap::new();
    for node in snapshot.nodes.values() {
        let mod_name = node
            .module
            .clone()
            .unwrap_or_else(|| "<unassigned>".to_string());
        let entry = module_digests.entry(mod_name).or_default();
        let node_bytes = serde_json::to_vec(node).unwrap_or_default();
        let status_bytes = serde_json::to_vec(&statuses[&node.label]).unwrap_or_default();
        let mut h = blake3::Hasher::new();
        h.update(entry.as_bytes());
        h.update(&node_bytes);
        h.update(&status_bytes);
        *entry = h.finalize().to_hex().to_string();
    }

    let mut global_hasher = blake3::Hasher::new();
    global_hasher.update(
        serde_json::to_string(&ast)
            .unwrap_or_default()
            .as_bytes(),
    );
    for (m, d) in &module_digests {
        global_hasher.update(m.as_bytes());
        global_hasher.update(d.as_bytes());
    }
    for (m, d) in &docgen_digests {
        global_hasher.update(m.as_bytes());
        global_hasher.update(d.as_bytes());
    }
    let global_digest = global_hasher.finalize().to_hex().to_string();

    let prev_manifest: CacheManifest = if !req.force_rebuild && req.cache_manifest.is_file() {
        fs::read_to_string(&req.cache_manifest)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    } else {
        CacheManifest::default()
    };

    let total_modules = module_digests.len();
    let unchanged_modules = module_digests
        .iter()
        .filter(|(m, d)| prev_manifest.module_digests.get(*m) == Some(*d))
        .count();
    let rebuilt_modules = total_modules - unchanged_modules;

    let mut generated_files = Vec::new();
    let index_path = req.outdir.join("index.html");
    let sect_path = req.outdir.join("sect0001.html");
    let dep_path = req.outdir.join("dep_graph_document.html");
    let summary_path = req.outdir.join("blueprint_summary.json");
    let lean_decls_path = req.outdir.join("lean_decls");

    let all_outputs_exist = index_path.is_file()
        && sect_path.is_file()
        && dep_path.is_file()
        && summary_path.is_file()
        && lean_decls_path.is_file();

    let cache_hit = !req.force_rebuild
        && prev_manifest.schema_version == crate::schema::BLUEPRINT_SCHEMA_VERSION
        && prev_manifest.global_digest == global_digest
        && all_outputs_exist;

    let (docgen_rebuilt, docgen_cached) = {
        #[cfg(feature = "doc-gen4-sqlite")]
        if let Some(mods) = &docgen_modules {
            let mut resolver = crate::docgen::DocGenUrlResolver::with_defaults(
                ast.metadata.dochome.clone(),
            );
            resolver.local_base_url = Some("api".to_string());
            let prev_dg = if req.force_rebuild {
                BTreeMap::new()
            } else {
                prev_manifest.docgen_digests.clone()
            };
            crate::docgen::render_docgen_modules_incremental(
                mods,
                &req.outdir.join("api"),
                &resolver,
                &prev_dg,
            )?
        } else {
            (0, 0)
        }
        #[cfg(not(feature = "doc-gen4-sqlite"))]
        {
            (0, 0)
        }
    };

    if !cache_hit {
        let resolve_url = |decl: &str| -> Option<String> {
            if let Some(url) = external_decl_url(decl) {
                return Some(url);
            }
            if let Some(mod_name) = local_decl_modules.get(decl) {
                return Some(format!(
                    "api/{}.html#{}",
                    mod_name.replace('.', "/"),
                    sanitize_anchor(decl)
                ));
            }
            let base = ast
                .metadata
                .dochome
                .as_deref()
                .unwrap_or("https://leanprover-community.github.io/mathlib4_docs");
            Some(format!("{base}/find/#doc/{decl}"))
        };

        let index_html = render_index_html(&ast, &snapshot);
        let sect_html = render_sect_html(&ast, &snapshot, &statuses, &resolve_url);
        let dep_html = render_dep_graph_html(&snapshot, &statuses, &colors, resolve_url);
        let summary_json = snapshot.to_json_pretty()?;
        let decls_txt = export_lean_decls(&snapshot);

        fs::write(&index_path, index_html).map_err(|e| BlueprintError::Io {
            path: index_path.display().to_string(),
            message: e.to_string(),
        })?;
        fs::write(&sect_path, sect_html).map_err(|e| BlueprintError::Io {
            path: sect_path.display().to_string(),
            message: e.to_string(),
        })?;
        fs::write(&dep_path, dep_html).map_err(|e| BlueprintError::Io {
            path: dep_path.display().to_string(),
            message: e.to_string(),
        })?;
        fs::write(&summary_path, summary_json).map_err(|e| BlueprintError::Io {
            path: summary_path.display().to_string(),
            message: e.to_string(),
        })?;
        fs::write(&lean_decls_path, decls_txt).map_err(|e| BlueprintError::Io {
            path: lean_decls_path.display().to_string(),
            message: e.to_string(),
        })?;

        let manifest = CacheManifest {
            schema_version: crate::schema::BLUEPRINT_SCHEMA_VERSION,
            global_digest,
            module_digests,
            docgen_digests,
        };
        if let Some(parent) = req.cache_manifest.parent() {
            fs::create_dir_all(parent).map_err(|e| BlueprintError::Io {
                path: parent.display().to_string(),
                message: e.to_string(),
            })?;
        }
        let manifest_json = serde_json::to_string_pretty(&manifest).unwrap_or_default();
        fs::write(&req.cache_manifest, manifest_json).map_err(|e| BlueprintError::Io {
            path: req.cache_manifest.display().to_string(),
            message: e.to_string(),
        })?;
    }

    generated_files.extend([index_path, sect_path, dep_path, summary_path, lean_decls_path]);

    Ok(BuildReport {
        snapshot,
        statuses,
        stats: CacheStats {
            total_modules,
            rebuilt_modules: if cache_hit { 0 } else { rebuilt_modules },
            cached_modules: if cache_hit { total_modules } else { unchanged_modules },
            docgen_rebuilt,
            docgen_cached,
            hit: cache_hit,
        },
        generated_files,
    })
}

fn render_index_html(ast: &BlueprintDocumentAst, snapshot: &BlueprintSnapshot) -> String {
    let title = ast
        .metadata
        .title
        .as_deref()
        .unwrap_or("Lean Blueprint");
    let mut out = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body>\n<h1>{}</h1>\n",
        escape_html(title),
        escape_html(title)
    );
    out.push_str("<nav class=\"blueprint-nav\"><a href=\"sect0001.html\">Blueprint Content</a> | <a href=\"dep_graph_document.html\">Dependency Graph</a></nav>\n");
    let _ = writeln!(
        out,
        "<p>{} formalized blueprint nodes.</p>\n</body></html>\n",
        snapshot.nodes.len()
    );
    out
}

fn render_sect_html<F>(
    ast: &BlueprintDocumentAst,
    snapshot: &BlueprintSnapshot,
    statuses: &BTreeMap<String, NodeStatus>,
    resolve_url: &F,
) -> String
where
    F: Fn(&str) -> Option<String>,
{
    let title = ast
        .metadata
        .title
        .as_deref()
        .unwrap_or("Blueprint");
    let mut out = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body>\n",
        escape_html(title)
    );
    let mut rendered_nodes = BTreeSet::new();
    for item in &ast.preamble_items {
        render_section_item(
            item,
            ast,
            snapshot,
            statuses,
            resolve_url,
            &mut rendered_nodes,
            &mut out,
        );
    }
    for section in &ast.sections {
        render_section_node(
            section,
            ast,
            snapshot,
            statuses,
            resolve_url,
            &mut rendered_nodes,
            &mut out,
        );
    }
    // Emit any blueprint nodes not explicitly placed by `\inputleanmodule` / `\inputleannode`.
    for (label, node) in &snapshot.nodes {
        if !rendered_nodes.contains(label) {
            render_blueprint_node(node, ast, statuses.get(label), resolve_url, &mut out);
        }
    }
    out.push_str("</body></html>\n");
    out
}

fn render_section_node<F>(
    section: &SectionNode,
    ast: &BlueprintDocumentAst,
    snapshot: &BlueprintSnapshot,
    statuses: &BTreeMap<String, NodeStatus>,
    resolve_url: &F,
    rendered_nodes: &mut BTreeSet<String>,
    out: &mut String,
) where
    F: Fn(&str) -> Option<String>,
{
    let tag = match section.level {
        1 => "h1",
        2 => "h2",
        3 => "h3",
        _ => "h4",
    };
    let _ = writeln!(out, "<section>\n<{tag}>{}</{tag}>", render_safe_tex_text(&section.title));
    for item in &section.items {
        render_section_item(item, ast, snapshot, statuses, resolve_url, rendered_nodes, out);
    }
    for child in &section.children {
        render_section_node(child, ast, snapshot, statuses, resolve_url, rendered_nodes, out);
    }
    out.push_str("</section>\n");
}

fn render_section_item<F>(
    item: &SectionItem,
    ast: &BlueprintDocumentAst,
    snapshot: &BlueprintSnapshot,
    statuses: &BTreeMap<String, NodeStatus>,
    resolve_url: &F,
    rendered_nodes: &mut BTreeSet<String>,
    out: &mut String,
) where
    F: Fn(&str) -> Option<String>,
{
    match item {
        SectionItem::Prose(text) => {
            let _ = writeln!(out, "<p>{}</p>", render_safe_tex_text(text));
        }
        SectionItem::LeanModule(module) => {
            for (label, node) in &snapshot.nodes {
                if node.module.as_deref() == Some(module.as_str())
                    && rendered_nodes.insert(label.clone())
                {
                    render_blueprint_node(node, ast, statuses.get(label), resolve_url, out);
                }
            }
        }
        SectionItem::LeanNode(label) => {
            if let Some(node) = snapshot.nodes.get(label)
                && rendered_nodes.insert(label.clone())
            {
                render_blueprint_node(node, ast, statuses.get(label), resolve_url, out);
            }
        }
        SectionItem::Environment {
            name,
            optional_arg,
            label,
            body,
        } => {
            if let Some(lbl) = label
                && let Some(node) = snapshot.nodes.get(lbl)
                && rendered_nodes.insert(lbl.clone())
            {
                render_blueprint_node(node, ast, statuses.get(lbl), resolve_url, out);
            } else {
                let id_attr = label
                    .as_deref()
                    .map(|l| format!(" id=\"{}\"", sanitize_anchor(l)))
                    .unwrap_or_default();
                let title_html = optional_arg
                    .as_deref()
                    .map(|t| format!(" <strong>{}</strong>", render_safe_tex_text(t)))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "<div class=\"tex-env tex-env-{}\"{id_attr}><span class=\"env-name\">{}</span>{title_html}<p>{}</p></div>",
                    escape_html(name),
                    escape_html(name),
                    render_safe_tex_text(body),
                );
            }
        }
    }
}

fn render_blueprint_node<F>(
    node: &BlueprintNode,
    ast: &BlueprintDocumentAst,
    status: Option<&NodeStatus>,
    resolve_url: &F,
    out: &mut String,
) where
    F: Fn(&str) -> Option<String>,
{
    let anchor = sanitize_anchor(&node.label);
    let env_class = format!("{:?}", node.kind).to_ascii_lowercase();
    let _ = writeln!(
        out,
        "<div class=\"{env_class}_thmwrapper theorem-style-plain\" id=\"{anchor}\">"
    );
    let _ = write!(
        out,
        "  <div class=\"{env_class}_thmheading\"><span class=\"{env_class}_thmcaption\">{}</span>",
        node.kind.display_name()
    );
    if let Some(title) = &node.title {
        let _ = write!(
            out,
            " <span class=\"{env_class}_thmtitle\">{}</span>",
            render_safe_tex_text(title)
        );
    }
    if status.is_some_and(|s| s.stated && s.proved) {
        out.push_str(" <span class=\"leanok\">✓</span>");
    }
    if !node.leandecls.is_empty() {
        let links = node
            .leandecls
            .iter()
            .map(|decl| match resolve_url(decl) {
                Some(url) => format!(
                    "<a class=\"lean_decl\" href=\"{}\">{}</a>",
                    escape_html(&url),
                    escape_html(decl)
                ),
                None => escape_html(decl),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let _ = write!(out, " <span class=\"lean_decls\">[{links}]</span>");
    }
    if let (Some(gh), Some(issue)) = (ast.metadata.github.as_deref(), node.discussion.as_deref()) {
        let _ = write!(
            out,
            " <a class=\"github_link\" href=\"{}/issues/{}\">Discussion</a>",
            escape_html(gh),
            escape_html(issue)
        );
    }
    out.push_str("</div>\n");
    if !node.statement.is_empty() {
        let _ = writeln!(
            out,
            "  <div class=\"{env_class}_thmcontent\"><p>{}</p></div>",
            render_safe_tex_text(&node.statement)
        );
    }
    if let Some(proof) = &node.proof {
        let _ = writeln!(
            out,
            "  <div class=\"proof_wrapper\"><p>{}</p></div>",
            render_safe_tex_text(proof)
        );
    }
    out.push_str("</div>\n");
}
