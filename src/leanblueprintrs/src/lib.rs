//! `leanblueprintrs` — Rust core for LeanArchitect `:blueprintJson`,
//! `doc-gen4` SQLite rendering, `content.tex` section AST parsing,
//! dependency graph status/SVG generation, and content-addressed caching.

pub mod cache;
pub mod cli;
#[cfg(feature = "doc-gen4-sqlite")]
pub mod docgen;
#[cfg(feature = "extension-module")]
pub mod python_ext;
pub mod schema;
pub mod status;
pub mod tex_ast;

pub use cache::{
    BuildReport, BuildRequest, CacheStats, build_blueprint_site,
    build_blueprint_site_with_resolver,
};
pub use schema::{
    BLUEPRINT_SCHEMA_VERSION, BlueprintDiagnostic, BlueprintEdge, BlueprintError, BlueprintNode,
    BlueprintNodeKind, BlueprintSnapshot, BlueprintSourceSpan, EdgeKind, RpcDeclarationSemantics,
    RpcParityReport, Severity, compare_rpc_with_blueprint_snapshot, import_leanarchitect_dir,
    import_leanarchitect_file, validate_snapshot,
};
pub use status::{
    BlueprintColors, NodeStatus, compute_statuses, export_lean_decls, render_dep_graph_html,
    render_legend_html,
};
pub use docutilsrs::LatexDocumentAst;
pub use tex_ast::{
    BlueprintDocumentAst, BlueprintMetadata, SectionItem, SectionNode, parse_content_tex,
    parse_content_tex_str,
};
