//! Built-in Lean 4 blueprint extension powered by `leanblueprintrs`.
//!
//! Registers LeanArchitect blueprint labels (`def:*`, `lem:*`, `thm:*`, etc.)
//! in `std:label` so RST/MyST documents can cross-reference formal nodes via
//! `:ref:` / `{ref}`, and emits incremental HTML, dependency-graph,
//! `lean_decls`, and optional `doc-gen4` API pages into `app.outdir`.

use std::path::{Path, PathBuf};

use crate::application::{AppError, SphinxApp};
use crate::domains::Domain as _;

pub const METADATA: super::BuiltinMetadata = super::BuiltinMetadata {
    name: "sphinxdocrs::extensions::lean_blueprint",
    version: "0.1.0",
    parallel_read_safe: true,
    parallel_write_safe: true,
};

fn config_str(app: &SphinxApp, key: &str) -> Option<String> {
    app.config
        .get(key)
        .and_then(|v| v.as_str().map(str::to_owned))
}

fn resolve_config_path(base: &Path, value: Option<&str>) -> Option<PathBuf> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    let p = Path::new(raw);
    Some(if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    })
}

pub fn setup(app: &mut SphinxApp) -> Result<(), AppError> {
    let json_dir_cfg = config_str(app, "lean_blueprint_json_dir");
    let json_dir = resolve_config_path(&app.srcdir, json_dir_cfg.as_deref());
    let Some(json_dir) = json_dir else {
        return Ok(());
    };
    if !json_dir.is_dir() {
        return Ok(());
    }
    let mut snapshot = leanblueprintrs::import_leanarchitect_dir(&json_dir, None)
        .map_err(|e| AppError::Extension(e.to_string()))?;
    leanblueprintrs::validate_snapshot(&mut snapshot);

    let out_subdir = config_str(app, "lean_blueprint_outdir")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "blueprint".to_string());
    let docname = config_str(app, "lean_blueprint_docname")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{out_subdir}/sect0001"));

    let mut env = app.env.borrow_mut();
    for (label, node) in &snapshot.nodes {
        let anchor = leanblueprintrs::status::sanitize_anchor(label);
        let section_name = node
            .title
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| node.kind.display_name());
        env.std_domain
            .note_label(label.clone(), &docname, anchor, section_name.to_string());
    }
    Ok(())
}

pub fn build_finished(app: &SphinxApp) -> Result<(), AppError> {
    let json_dir_cfg = config_str(app, "lean_blueprint_json_dir");
    let Some(json_dir) = resolve_config_path(&app.srcdir, json_dir_cfg.as_deref()) else {
        return Ok(());
    };
    if !json_dir.is_dir() {
        return Ok(());
    }
    let content_tex_cfg = config_str(app, "lean_blueprint_content_tex");
    let content_tex = resolve_config_path(&app.srcdir, content_tex_cfg.as_deref());
    let docgen_sqlite_cfg = config_str(app, "lean_blueprint_docgen_sqlite");
    let docgen_sqlite = resolve_config_path(&app.srcdir, docgen_sqlite_cfg.as_deref());
    let out_subdir = config_str(app, "lean_blueprint_outdir")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "blueprint".to_string());
    let outdir = app.outdir.join(&out_subdir);
    let cache_manifest = app.doctreedir.join("leanblueprintrs-cache.json");
    let docname = config_str(app, "lean_blueprint_docname")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{out_subdir}/sect0001"));

    let env = app.env.borrow();
    leanblueprintrs::build_blueprint_site_with_resolver(
        &leanblueprintrs::BuildRequest {
            blueprint_json_dir: json_dir,
            content_tex,
            docgen_sqlite,
            outdir,
            cache_manifest,
            toolchain: None,
            force_rebuild: false,
        },
        &|decl| {
            env.lean_domain
                .resolve_xref(&env, &docname, "decl", decl)
                .map(|target| format!("../{}.html#{}", target.docname, target.anchor))
        },
    )
    .map_err(|e| AppError::Extension(e.to_string()))?;

    Ok(())
}
