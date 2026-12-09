//! Blueprint-specific extension of `docutilsrs::LatexDocumentAst`.
//!
//! `BlueprintDocumentAst` extends `LatexDocumentAst` (via composition + `Deref`
//! and `From<LatexDocumentAst>`), reusing `docutilsrs`'s `.tex` parser while
//! interpreting blueprint-specific commands (`\home`, `\github`, `\dochome`,
//! `\graphcolor`, `\inputleanmodule`, `\inputleannode`) and eliminating
//! `plasTeX` tokenization hazards (`[0, 1)`, `%`, `&`, `$876k/yr`).

use std::ops::{Deref, DerefMut};
use std::path::Path;

use docutilsrs::latex_ast::{LatexDocumentAst, LatexItem, LatexSectionNode};
use serde::{Deserialize, Serialize};

use crate::schema::BlueprintError;
use crate::status::BlueprintColors;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintMetadata {
    pub home: Option<String>,
    pub github: Option<String>,
    pub dochome: Option<String>,
    pub title: Option<String>,
    pub colors: BlueprintColors,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectionItem {
    Prose(String),
    LeanModule(String),
    LeanNode(String),
    Environment {
        name: String,
        optional_arg: Option<String>,
        label: Option<String>,
        body: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionNode {
    pub level: u8,
    pub title: String,
    pub label: Option<String>,
    pub items: Vec<SectionItem>,
    pub children: Vec<SectionNode>,
}

/// Blueprint AST extending [`docutilsrs::LatexDocumentAst`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlueprintDocumentAst {
    pub latex: LatexDocumentAst,
    pub metadata: BlueprintMetadata,
    pub preamble_items: Vec<SectionItem>,
    pub sections: Vec<SectionNode>,
}

impl Deref for BlueprintDocumentAst {
    type Target = LatexDocumentAst;

    fn deref(&self) -> &Self::Target {
        &self.latex
    }
}

impl DerefMut for BlueprintDocumentAst {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.latex
    }
}

impl From<LatexDocumentAst> for BlueprintDocumentAst {
    fn from(latex: LatexDocumentAst) -> Self {
        let mut metadata = BlueprintMetadata {
            title: latex.metadata.title.clone(),
            ..Default::default()
        };
        for (cmd, args) in &latex.metadata.commands {
            apply_blueprint_command(cmd, args, &mut metadata);
        }
        let preamble_items = convert_items(&latex.preamble_items, &mut metadata);
        let sections = latex
            .sections
            .iter()
            .map(|sec| convert_section(sec, &mut metadata))
            .collect();
        Self {
            latex,
            metadata,
            preamble_items,
            sections,
        }
    }
}

/// Parse `content.tex` via `docutilsrs`'s `.tex` parser and promote it into
/// [`BlueprintDocumentAst`].
pub fn parse_content_tex(path: &Path) -> Result<BlueprintDocumentAst, BlueprintError> {
    let latex = docutilsrs::parse_tex_file(path).map_err(|e| BlueprintError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    Ok(BlueprintDocumentAst::from(latex))
}

/// Parse an in-memory `.tex` string via `docutilsrs`'s `.tex` parser and
/// promote it into [`BlueprintDocumentAst`].
pub fn parse_content_tex_str(
    source: &str,
    base_dir: &Path,
) -> Result<BlueprintDocumentAst, BlueprintError> {
    let latex = docutilsrs::parse_tex_str(source, base_dir).map_err(|e| BlueprintError::Io {
        path: base_dir.display().to_string(),
        message: e.to_string(),
    })?;
    Ok(BlueprintDocumentAst::from(latex))
}

fn apply_blueprint_command(cmd: &str, args: &[String], metadata: &mut BlueprintMetadata) {
    match cmd {
        "home" => {
            if let Some(url) = args.first() {
                metadata.home = Some(url.clone());
            }
        }
        "github" => {
            if let Some(url) = args.first() {
                metadata.github = Some(url.trim_end_matches('/').to_string());
            }
        }
        "dochome" => {
            if let Some(url) = args.first() {
                metadata.dochome = Some(url.trim_end_matches('/').to_string());
            }
        }
        "graphcolor" if args.len() >= 3 => {
            metadata.colors.set_override(&args[0], &args[1], &args[2]);
        }
        _ => {}
    }
}

fn convert_section(sec: &LatexSectionNode, metadata: &mut BlueprintMetadata) -> SectionNode {
    let items = convert_items(&sec.items, metadata);
    let children = sec
        .children
        .iter()
        .map(|child| convert_section(child, metadata))
        .collect();
    SectionNode {
        level: sec.level,
        title: sec.title.clone(),
        label: sec.label.clone(),
        items,
        children,
    }
}

fn convert_items(items: &[LatexItem], metadata: &mut BlueprintMetadata) -> Vec<SectionItem> {
    let mut out = Vec::new();
    for item in items {
        match item {
            LatexItem::Prose(text) => out.push(SectionItem::Prose(text.clone())),
            LatexItem::Command { name, args } => {
                apply_blueprint_command(name, args, metadata);
                match name.as_str() {
                    "inputleanmodule" => {
                        if let Some(mod_name) = args.first() {
                            out.push(SectionItem::LeanModule(mod_name.trim().to_string()));
                        }
                    }
                    "inputleannode" => {
                        if let Some(label) = args.first() {
                            out.push(SectionItem::LeanNode(label.trim().to_string()));
                        }
                    }
                    _ => {}
                }
            }
            LatexItem::Environment {
                name,
                optional_arg,
                label,
                body,
            } => {
                out.push(SectionItem::Environment {
                    name: name.clone(),
                    optional_arg: optional_arg.clone(),
                    label: label.clone(),
                    body: body.clone(),
                });
            }
        }
    }
    out
}

/// Sanitize raw LeanArchitect / LaTeX strings for HTML output (neutralizing
/// TeX hazards such as `[0, 1)`, `%`, `&`, and `$876k/yr`).
/// Sanitize raw LeanArchitect / LaTeX strings for HTML output (neutralizing
/// TeX hazards such as `[0, 1)`, `%`, `&`, and `$876k/yr`).
pub fn render_safe_tex_text(raw: &str) -> String {
    crate::status::escape_html(raw.trim())
}
