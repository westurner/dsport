//! Incremental `doc-gen4` SQLite reader and parallel streaming HTML renderer.
//!
//! Reads `doc-gen4`'s `modules` and `declarations` tables via `rusqlite`,
//! computes content-addressed per-module digests, and rewrites hosted-docs
//! (`Mathlib`, `Physlib`, `Init`, `Std`, `Lake`, `Lean`) and source links in a
//! single streaming pass without requiring a post-hoc Python regex sweep.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::schema::BlueprintError;
use crate::status::{escape_html, sanitize_anchor};

pub const DEFAULT_HOSTED_DOCS: &[(&str, &str)] = &[
    ("Mathlib", "https://leanprover-community.github.io/mathlib4_docs"),
    ("Physlib", "https://hephy-lean.github.io/Physlib/docs"),
    ("Init", "https://leanprover-community.github.io/mathlib4_docs"),
    ("Std", "https://leanprover-community.github.io/mathlib4_docs"),
    ("Lake", "https://leanprover-community.github.io/mathlib4_docs"),
    ("Lean", "https://leanprover-community.github.io/mathlib4_docs"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocGenDeclaration {
    pub module_name: String,
    pub name: String,
    pub kind: String,
    pub doc: Option<String>,
    pub signature: Option<String>,
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocGenModule {
    pub name: String,
    pub doc: Option<String>,
    pub declarations: Vec<DocGenDeclaration>,
    pub row_digest: String,
}

#[derive(Debug, Clone, Default)]
pub struct DocGenUrlResolver {
    pub local_base_url: Option<String>,
    pub hosted_docs: BTreeMap<String, String>,
    pub source_url_template: Option<String>,
}

impl DocGenUrlResolver {
    pub fn with_defaults(local_base_url: Option<String>) -> Self {
        let hosted_docs = DEFAULT_HOSTED_DOCS
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        Self {
            local_base_url,
            hosted_docs,
            source_url_template: None,
        }
    }

    /// Resolve a Lean declaration name to its API documentation URL, checking
    /// local `doc-gen4` modules first, then `HOSTED_DOCS` prefixes, then
    /// `local_base_url/find/#doc/<decl>`.
    pub fn resolve_decl_url(
        &self,
        decl: &str,
        local_modules: &BTreeMap<String, String>,
    ) -> Option<String> {
        if let Some(mod_name) = local_modules.get(decl) {
            let page = format!("{}.html#{}", mod_name.replace('.', "/"), sanitize_anchor(decl));
            return Some(match &self.local_base_url {
                Some(base) => format!("{}/{page}", base.trim_end_matches('/')),
                None => page,
            });
        }
        let top = decl.split('.').next().unwrap_or(decl);
        if let Some(base) = self.hosted_docs.get(top) {
            return Some(format!("{}/find/#doc/{decl}", base.trim_end_matches('/')));
        }
        self.local_base_url
            .as_ref()
            .map(|base| format!("{}/find/#doc/{decl}", base.trim_end_matches('/')))
    }

    pub fn format_source_link(&self, path: &str, line: usize) -> Option<String> {
        let template = self.source_url_template.as_deref()?;
        Some(
            template
                .replace("{path}", path)
                .replace("{line}", &line.to_string()),
        )
    }
}

/// Read all modules and declarations from a `doc-gen4` SQLite database.
///
/// Tolerates both the full `doc-gen4` schema (`modules`, `declarations` or
/// `name_info`) and minimal fixture schemas with `(name, doc)` /
/// `(module_name, name, kind, doc, signature)`.
pub fn read_docgen_sqlite(db_path: &Path) -> Result<BTreeMap<String, DocGenModule>, BlueprintError> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| BlueprintError::Io {
            path: db_path.display().to_string(),
            message: e.to_string(),
        })?;

    let mut modules: BTreeMap<String, DocGenModule> = BTreeMap::new();

    if table_exists(&conn, "modules") {
        let has_doc = column_exists(&conn, "modules", "doc");
        let sql = if has_doc {
            "SELECT name, doc FROM modules ORDER BY name"
        } else {
            "SELECT name, NULL FROM modules ORDER BY name"
        };
        let mut stmt = conn.prepare(sql).map_err(|e| BlueprintError::Parse {
            path: db_path.display().to_string(),
            message: e.to_string(),
        })?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(|e| BlueprintError::Parse {
                path: db_path.display().to_string(),
                message: e.to_string(),
            })?;
        for row in rows {
            let (name, doc) = row.map_err(|e| BlueprintError::Parse {
                path: db_path.display().to_string(),
                message: e.to_string(),
            })?;
            modules.insert(
                name.clone(),
                DocGenModule {
                    name,
                    doc,
                    declarations: Vec::new(),
                    row_digest: String::new(),
                },
            );
        }
    }

    let decl_table = if table_exists(&conn, "declarations") {
        Some("declarations")
    } else if table_exists(&conn, "name_info") {
        Some("name_info")
    } else {
        None
    };

    if let Some(table) = decl_table {
        let has_kind = column_exists(&conn, table, "kind");
        let has_doc = column_exists(&conn, table, "doc");
        let has_sig = column_exists(&conn, table, "signature");
        let has_src = column_exists(&conn, table, "source_url");
        let sql = format!(
            "SELECT module_name, name, {}, {}, {}, {} FROM {table} ORDER BY module_name, name",
            if has_kind { "kind" } else { "'def'" },
            if has_doc { "doc" } else { "NULL" },
            if has_sig { "signature" } else { "NULL" },
            if has_src { "source_url" } else { "NULL" },
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| BlueprintError::Parse {
            path: db_path.display().to_string(),
            message: e.to_string(),
        })?;
        let rows = stmt
            .query_map([], |row| {
                Ok(DocGenDeclaration {
                    module_name: row.get(0)?,
                    name: row.get(1)?,
                    kind: row.get::<_, Option<String>>(2)?.unwrap_or_else(|| "def".into()),
                    doc: row.get(3)?,
                    signature: row.get(4)?,
                    source_url: row.get(5)?,
                })
            })
            .map_err(|e| BlueprintError::Parse {
                path: db_path.display().to_string(),
                message: e.to_string(),
            })?;
        for row in rows {
            let decl = row.map_err(|e| BlueprintError::Parse {
                path: db_path.display().to_string(),
                message: e.to_string(),
            })?;
            let entry = modules
                .entry(decl.module_name.clone())
                .or_insert_with(|| DocGenModule {
                    name: decl.module_name.clone(),
                    doc: None,
                    declarations: Vec::new(),
                    row_digest: String::new(),
                });
            entry.declarations.push(decl);
        }
    }

    for module in modules.values_mut() {
        let mut hasher = blake3::Hasher::new();
        hasher.update(module.name.as_bytes());
        hasher.update(&[0]);
        if let Some(doc) = &module.doc {
            hasher.update(doc.as_bytes());
        }
        hasher.update(&[0]);
        for d in &module.declarations {
            hasher.update(d.name.as_bytes());
            hasher.update(&[0]);
            hasher.update(d.kind.as_bytes());
            hasher.update(&[0]);
            if let Some(sig) = &d.signature {
                hasher.update(sig.as_bytes());
            }
            hasher.update(&[0]);
            if let Some(doc) = &d.doc {
                hasher.update(doc.as_bytes());
            }
            hasher.update(&[0]);
        }
        module.row_digest = hasher.finalize().to_hex().to_string();
    }

    Ok(modules)
}

fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
        [table],
        |_| Ok(()),
    )
    .is_ok()
}

fn column_exists(conn: &Connection, table: &str, col: &str) -> bool {
    let sql = format!("PRAGMA table_info({table})");
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) else {
        return false;
    };
    rows.flatten().any(|name| name == col)
}

/// Render `modules` into `<outdir>/<Module/Path>.html` using parallel `rayon`
/// workers, skipping modules whose `row_digest` matches `previous_digests`.
pub fn render_docgen_modules_incremental(
    modules: &BTreeMap<String, DocGenModule>,
    outdir: &Path,
    resolver: &DocGenUrlResolver,
    previous_digests: &BTreeMap<String, String>,
) -> Result<(usize, usize), BlueprintError> {
    let dirty: Vec<&DocGenModule> = modules
        .values()
        .filter(|m| previous_digests.get(&m.name) != Some(&m.row_digest))
        .collect();
    let cached_count = modules.len() - dirty.len();

    let rendered: Vec<(std::path::PathBuf, String)> = dirty
        .par_iter()
        .map(|module| {
            let rel = format!("{}.html", module.name.replace('.', "/"));
            let out_path = outdir.join(rel);
            let html = render_module_html(module, resolver);
            (out_path, html)
        })
        .collect();

    for (path, html) in &rendered {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| BlueprintError::Io {
                path: parent.display().to_string(),
                message: e.to_string(),
            })?;
        }
        fs::write(path, html).map_err(|e| BlueprintError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
    }

    Ok((rendered.len(), cached_count))
}

fn render_module_html(module: &DocGenModule, resolver: &DocGenUrlResolver) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body>",
        escape_html(&module.name)
    );
    let _ = writeln!(out, "<h1>{}</h1>", escape_html(&module.name));
    if let Some(doc) = &module.doc {
        let _ = writeln!(out, "<p class=\"module-doc\">{}</p>", escape_html(doc));
    }
    for decl in &module.declarations {
        let anchor = sanitize_anchor(&decl.name);
        let _ = write!(
            out,
            "<div class=\"decl\" id=\"{anchor}\"><span class=\"decl-kind\">{}</span> <code>{}</code>",
            escape_html(&decl.kind),
            escape_html(&decl.name),
        );
        if let Some(sig) = &decl.signature {
            let _ = write!(out, "<pre class=\"decl-sig\">{}</pre>", escape_html(sig));
        }
        if let Some(src_url) = decl
            .source_url
            .as_deref()
            .map(|u| rewrite_hosted_url(u, resolver))
        {
            let _ = write!(
                out,
                "<a class=\"source-link\" href=\"{}\">[source]</a>",
                escape_html(&src_url)
            );
        }
        if let Some(doc) = &decl.doc {
            let _ = write!(out, "<div class=\"decl-doc\">{}</div>", escape_html(doc));
        }
        out.push_str("</div>\n");
    }
    out.push_str("</body></html>\n");
    out
}

fn rewrite_hosted_url(raw: &str, resolver: &DocGenUrlResolver) -> String {
    for (prefix, base) in &resolver.hosted_docs {
        let token = format!("/{prefix}/");
        if raw.starts_with(prefix) && !raw.starts_with("http") {
            return format!("{}/{}", base.trim_end_matches('/'), raw.trim_start_matches('/'));
        }
        if let Some((_, rest)) = raw.split_once(&token)
            && !raw.starts_with("http")
        {
            return format!("{}/{prefix}/{rest}", base.trim_end_matches('/'));
        }
    }
    raw.to_string()
}
