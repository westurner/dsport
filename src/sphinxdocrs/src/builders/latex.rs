//! `sphinxdocrs::builders::latex` — Rust port of
//! `sphinx.builders.latex.LaTeXBuilder` (minimal path).
//!
//! Reads RST source files, parses with `docutilsrs::parse_rst_with_source`,
//! renders to LaTeX via `docutilsrs::latex`, and writes `.tex` output files.

use std::path::{Path, PathBuf};

use docutilsrs::cli::{CommonOptions, LatexOptions};
use docutilsrs::{latex, parse_rst_with_source};

use super::{BuildError, BuildResult, Builder};
use crate::config::ConfigVal;
use crate::environment::BuildEnvironment;

type LatexDocument = (String, String, String, String, String);

/// Minimal LaTeX builder.
///
/// Mirrors `sphinx.builders.latex.LaTeXBuilder` core path.
#[derive(Debug, Default)]
pub struct LatexBuilder {
    options: LatexOptions,
    common: CommonOptions,
}

impl LatexBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    fn write_support_files(outdir: &Path) -> Result<(), BuildError> {
        const STATIC_ASSETS: &[(&str, &[u8])] = &[
            (
                "LICRcyr2utf8.xdy",
                include_bytes!("../../../sphinx/sphinx/texinputs/LICRcyr2utf8.xdy"),
            ),
            (
                "LICRlatin2utf8.xdy",
                include_bytes!("../../../sphinx/sphinx/texinputs/LICRlatin2utf8.xdy"),
            ),
            (
                "LatinRules.xdy",
                include_bytes!("../../../sphinx/sphinx/texinputs/LatinRules.xdy"),
            ),
            (
                "python.ist",
                include_bytes!("../../../sphinx/sphinx/texinputs/python.ist"),
            ),
            (
                "sphinx.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinx.sty"),
            ),
            (
                "sphinx.xdy",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinx.xdy"),
            ),
            (
                "sphinxhowto.cls",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxhowto.cls"),
            ),
            (
                "sphinxlatexadmonitions.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexadmonitions.sty"),
            ),
            (
                "sphinxlatexcontainers.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexcontainers.sty"),
            ),
            (
                "sphinxlatexgraphics.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexgraphics.sty"),
            ),
            (
                "sphinxlatexindbibtoc.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexindbibtoc.sty"),
            ),
            (
                "sphinxlatexlists.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexlists.sty"),
            ),
            (
                "sphinxlatexliterals.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexliterals.sty"),
            ),
            (
                "sphinxlatexnumfig.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexnumfig.sty"),
            ),
            (
                "sphinxlatexobjects.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexobjects.sty"),
            ),
            (
                "sphinxlatexshadowbox.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexshadowbox.sty"),
            ),
            (
                "sphinxlatexstyleheadings.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexstyleheadings.sty"),
            ),
            (
                "sphinxlatexstylepage.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexstylepage.sty"),
            ),
            (
                "sphinxlatexstyletext.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatexstyletext.sty"),
            ),
            (
                "sphinxlatextables.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxlatextables.sty"),
            ),
            (
                "sphinxmanual.cls",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxmanual.cls"),
            ),
            (
                "sphinxoptionsgeometry.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxoptionsgeometry.sty"),
            ),
            (
                "sphinxoptionshyperref.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxoptionshyperref.sty"),
            ),
            (
                "sphinxpackageboxes.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxpackageboxes.sty"),
            ),
            (
                "sphinxpackagecyrillic.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxpackagecyrillic.sty"),
            ),
            (
                "sphinxpackagefootnote.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxpackagefootnote.sty"),
            ),
            (
                "sphinxpackagesubstitutefont.sty",
                include_bytes!("../../../sphinx/sphinx/texinputs/sphinxpackagesubstitutefont.sty"),
            ),
        ];
        for (name, contents) in STATIC_ASSETS {
            std::fs::write(outdir.join(name), contents)?;
        }

        let templates = [
            (
                "Makefile",
                include_str!("../../../sphinx/sphinx/texinputs/Makefile.jinja"),
            ),
            (
                "make.bat",
                include_str!("../../../sphinx/sphinx/texinputs/make.bat.jinja"),
            ),
            (
                "latexmkrc",
                include_str!("../../../sphinx/sphinx/texinputs/latexmkrc.jinja"),
            ),
            (
                "latexmkjarc",
                include_str!("../../../sphinx/sphinx/texinputs/latexmkjarc.jinja"),
            ),
        ];
        for (name, template) in templates {
            std::fs::write(
                outdir.join(name),
                Self::render_support_template(template).as_bytes(),
            )?;
        }
        Ok(())
    }

    fn render_support_template(template: &str) -> String {
        let mut output = String::new();
        let mut stack: Vec<(bool, bool)> = Vec::new();
        let mut active = true;
        for line in template.lines() {
            let directive = line
                .trim()
                .strip_prefix("{%")
                .and_then(|v| v.strip_suffix("%}"))
                .map(|v| v.trim_end_matches('-').trim());
            if let Some(expression) = directive.and_then(|v| v.strip_prefix("if ")) {
                let condition = Self::support_condition(expression.trim());
                stack.push((active, condition));
                active = active && condition;
            } else if let Some(expression) = directive.and_then(|v| v.strip_prefix("elif ")) {
                if let Some((parent, taken)) = stack.last_mut() {
                    let condition = !*taken && Self::support_condition(expression.trim());
                    active = *parent && condition;
                    *taken |= condition;
                }
            } else if directive == Some("else") {
                if let Some((parent, taken)) = stack.last_mut() {
                    active = *parent && !*taken;
                    *taken = true;
                }
            } else if directive == Some("endif") {
                active = stack.pop().map(|(parent, _)| parent).unwrap_or(true);
            } else if active {
                output.push_str(
                    &line
                        .replace("{{ latex_engine }}", "pdflatex")
                        .replace("{{ xindy_lang_option }}", "-L general -C utf8")
                        .replace("{{ xindy_use }}", "false")
                        .replace("{{ xindy_cyrillic }}", "false"),
                );
                output.push('\n');
            }
        }
        output
    }

    fn support_condition(expression: &str) -> bool {
        matches!(
            expression,
            "latex_engine == 'pdflatex'" | "latex_engine != 'xelatex'"
        )
    }

    fn configured_documents(
        env: &BuildEnvironment,
    ) -> Option<Vec<LatexDocument>> {
        let Some(ConfigVal::List(entries)) = env.config.get("latex_documents") else {
            return None;
        };
        if entries.is_empty() && !env.config.raw_config().contains_key("latex_documents") {
            let project = env.config.project();
            let author = env.config.author();
            let documentclass = env
                .config
                .raw_config()
                .get("latex_theme")
                .and_then(ConfigVal::as_str)
                .unwrap_or("manual")
                .to_string();
            return Some(vec![(
                env.config.root_doc(),
                format!(
                    "{}.tex",
                    crate::util_osutil::make_filename_from_project(&project)
                ),
                escape_latex_abbreviations(&project),
                escape_latex_abbreviations(&author),
                documentclass,
            )]);
        }
        Some(
            entries
                .iter()
                .filter_map(|entry| {
                    let ConfigVal::List(fields) = entry else {
                        return None;
                    };
                    Some((
                        fields.first()?.as_str()?.to_owned(),
                        fields.get(1)?.as_str()?.to_owned(),
                        fields.get(2)?.as_str()?.to_owned(),
                        fields.get(3)?.as_str()?.to_owned(),
                        fields.get(4)?.as_str()?.to_owned(),
                    ))
                })
                .collect(),
        )
    }

    fn configure_master(body: &str, title: &str, author: &str, documentclass: &str) -> String {
        let class = match documentclass {
            "manual" => "sphinxmanual",
            "howto" => "sphinxhowto",
            other if !other.is_empty() => other,
            _ => "article",
        };
        format!(
            "\\documentclass{{{class}}}\n\\usepackage[utf8]{{inputenc}}\n\\usepackage{{hyperref}}\n\\begin{{document}}\n\\title{{{}}}\n\\author{{{}}}\n\\maketitle\n{}\\end{{document}}\n",
            escape_latex(title),
            escape_latex(author),
            body,
        )
    }

    fn render_document_body(
        &self,
        srcdir: &Path,
        env: &BuildEnvironment,
        docname: &str,
        documentclass: &str,
    ) -> Result<String, BuildError> {
        let mut tree = self.load_document(srcdir, env, docname)?;
        let use_sphinx_env = matches!(
            documentclass,
            "manual" | "howto" | "sphinxmanual" | "sphinxhowto"
        );
        rewrite_bibtex_bibliographies_for_latex(&mut tree, use_sphinx_env);
        Ok(docutilsrs::latex_body(&tree, &self.options, &self.common))
    }

    fn load_document(
        &self,
        srcdir: &Path,
        env: &BuildEnvironment,
        docname: &str,
    ) -> Result<docutilsrs::Doctree, BuildError> {
        let tree = match env.get_and_resolve_doctree(docname) {
            Ok(tree) => tree,
            Err(_) => {
                if env.config.extensions().iter().any(|name| {
                    matches!(
                        name.as_str(),
                        "sphinxdocrs::extensions::bibtex"
                            | "sphinxdocrs.extensions.bibtex"
                            | "sphinxcontrib.bibtex"
                    )
                }) {
                    crate::extensions::bibtex::register_parser_components();
                }
                let src_path =
                    super::html::src_path_for_docname_with_suffixes(srcdir, docname, &env.config)?;
                let source =
                    crate::environment::read_source_file(&src_path, &env.config.source_encoding())
                        .map_err(|e| {
                            BuildError::Other(format!("failed to read {}: {e}", src_path.display()))
                        })?;
                let mut tree = env.parse_source(docname, &source)?;
                env.resolve_doctree_for_write(docname, &mut tree)?;
                tree
            }
        };
        Ok(tree)
    }

    fn project_document_order(env: &BuildEnvironment, start: &str) -> Vec<String> {
        let mut ordered = vec![start.to_string()];
        let mut seen = std::collections::HashSet::from([start.to_string()]);
        let found = env.found_docs();
        fn append(
            entries: &[crate::toctree::TocEntry],
            found: &std::collections::HashSet<String>,
            ordered: &mut Vec<String>,
            seen: &mut std::collections::HashSet<String>,
        ) {
            for entry in entries {
                if (found.is_empty() || found.contains(&entry.docname))
                    && seen.insert(entry.docname.clone())
                {
                    ordered.push(entry.docname.clone());
                }
                append(&entry.children, found, ordered, seen);
            }
        }
        let entries = crate::toctree::resolve(env, start, 0);
        append(&entries, found, &mut ordered, &mut seen);
        ordered
    }
}

fn escape_latex(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\textbackslash{}"),
            '{' => escaped.push_str("\\{"),
            '}' => escaped.push_str("\\}"),
            '$' => escaped.push_str("\\$"),
            '&' => escaped.push_str("\\&"),
            '%' => escaped.push_str("\\%"),
            '#' => escaped.push_str("\\#"),
            '_' => escaped.push_str("\\_"),
            '^' => escaped.push_str("\\textasciicircum{}"),
            '~' => escaped.push_str("\\textasciitilde{}"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn escape_latex_abbreviations(value: &str) -> String {
    let escaped = escape_latex(value);
    let characters: Vec<char> = escaped.chars().collect();
    let mut output = String::with_capacity(escaped.len());
    for (index, character) in characters.iter().enumerate() {
        output.push(*character);
        if *character == '.'
            && characters
                .get(index + 1)
                .is_none_or(|next| next.is_whitespace())
        {
            output.push_str(r"\@{}");
        }
    }
    output
}

impl Builder for LatexBuilder {
    fn name(&self) -> &str {
        "latex"
    }
    fn format(&self) -> &str {
        "latex"
    }
    fn out_suffix(&self) -> &str {
        ".tex"
    }

    fn get_target_uri(&self, docname: &str) -> String {
        format!("{docname}.tex")
    }

    fn build_doc(&self, docname: &str, source: &str, outdir: &Path) -> Result<(), BuildError> {
        let tree = parse_rst_with_source(source, docname);
        let output = latex(&tree, &self.options, &self.common);
        let rel: PathBuf = docname
            .split('/')
            .collect::<PathBuf>()
            .with_extension("tex");
        let out_path = outdir.join(rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&out_path, output.as_bytes())?;
        Ok(())
    }

    fn build_all(
        &self,
        srcdir: &Path,
        outdir: &Path,
        env: &BuildEnvironment,
    ) -> Result<BuildResult, BuildError> {
        let mut result = BuildResult::default();
        let docnames: Vec<String> = if !env.all_docs.is_empty() {
            env.all_docs.keys().cloned().collect()
        } else {
            super::html::discover_docnames_pub(srcdir, &env.config)
        };
        std::fs::create_dir_all(outdir)?;

        if let Some(configured) = Self::configured_documents(env) {
            Self::write_support_files(outdir)?;
            let mut result = BuildResult::default();
            for (docname, targetname, title, author, documentclass) in configured {
                let mut body = self.render_document_body(srcdir, env, &docname, &documentclass)?;
                for child in Self::project_document_order(env, &docname)
                    .into_iter()
                    .skip(1)
                {
                    body.push_str(&self.render_document_body(srcdir, env, &child, &documentclass)?);
                }
                let output = Self::configure_master(&body, &title, &author, &documentclass);
                let rel: PathBuf = targetname
                    .split('/')
                    .collect::<PathBuf>()
                    .with_extension("tex");
                let out_path = outdir.join(rel);
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(out_path, output.as_bytes())?;
                result.written += 1;
            }
            return Ok(result);
        }
        for docname in &docnames {
            let mut tree = self.load_document(srcdir, env, docname)?;
            rewrite_bibtex_bibliographies_for_latex(&mut tree, false);
            let output = latex(&tree, &self.options, &self.common);
            let rel: PathBuf = docname
                .split('/')
                .collect::<PathBuf>()
                .with_extension("tex");
            let out_path = outdir.join(rel);
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&out_path, output.as_bytes())?;
            result.written += 1;
        }
        Ok(result)
    }
}

fn rewrite_bibtex_bibliographies_for_latex(tree: &mut docutilsrs::Doctree, use_sphinx_env: bool) {
    use docutilsrs::doctree::{NodeId, NodeKind};

    fn collect_text(tree: &docutilsrs::Doctree, id: NodeId, out: &mut String) {
        if let NodeKind::Text(t) = &tree.node(id).kind {
            out.push_str(t);
        }
        for &child in &tree.node(id).children {
            collect_text(tree, child, out);
        }
    }

    fn collect_entries(tree: &docutilsrs::Doctree, container_id: NodeId) -> Vec<(String, String)> {
        let mut entries = Vec::new();
        let mut list_items = Vec::new();
        for &child in &tree.node(container_id).children {
            if matches!(tree.node(child).kind, NodeKind::BulletList { .. }) {
                list_items.extend(tree.node(child).children.iter().copied());
            } else if matches!(tree.node(child).kind, NodeKind::ListItem) {
                list_items.push(child);
            }
        }
        for item_id in list_items {
            if !matches!(tree.node(item_id).kind, NodeKind::ListItem) {
                continue;
            }
            let mut key = String::new();
            let mut text = String::new();
            for &child in &tree.node(item_id).children {
                match &tree.node(child).kind {
                    NodeKind::Target { names, ids, .. } => {
                        if !names.is_empty() {
                            key = names.clone();
                        } else if let Some(stripped) = ids.strip_prefix("bibtex-") {
                            key = stripped.to_string();
                        }
                    }
                    _ => collect_text(tree, child, &mut text),
                }
            }
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                entries.push((key, trimmed.to_string()));
            }
        }
        entries
    }

    let container_ids: Vec<NodeId> = (0..tree.nodes_len())
        .filter(|&id| {
            matches!(
                &tree.node(id).kind,
                NodeKind::Container { classes } if classes == "bibtex-bibliography"
            )
        })
        .collect();

    let env_name = if use_sphinx_env {
        "sphinxthebibliography"
    } else {
        "thebibliography"
    };

    for cid in container_ids {
        let entries = collect_entries(tree, cid);
        tree.node_mut(cid).children.clear();
        if entries.is_empty() {
            tree.set_kind(
                cid,
                NodeKind::Container {
                    classes: "bibtex-bibliography".into(),
                },
            );
            continue;
        }
        let tex = crate::extensions::bibtex::render_thebibliography_body(&entries, env_name);
        tree.set_kind(
            cid,
            NodeKind::Raw {
                format: "latex".into(),
            },
        );
        tree.append(cid, NodeKind::Text(tex));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn name_and_format() {
        let b = LatexBuilder::new();
        assert_eq!(b.name(), "latex");
        assert_eq!(b.format(), "latex");
        assert_eq!(b.out_suffix(), ".tex");
    }

    #[test]
    fn get_target_uri() {
        assert_eq!(LatexBuilder::new().get_target_uri("index"), "index.tex");
    }

    #[test]
    fn build_doc_creates_tex_file() {
        let tmp = TempDir::new().unwrap();
        LatexBuilder::new()
            .build_doc("index", "Title\n=====\n\nContent.\n", tmp.path())
            .unwrap();
        let out = tmp.path().join("index.tex");
        assert!(out.exists());
        let contents = std::fs::read_to_string(out).unwrap();
        assert!(contents.contains("\\documentclass") || contents.contains("section"));
    }

    #[test]
    fn helpers_cover_template_branches_escaping_and_bibliography_rewriting() {
        use docutilsrs::doctree::{Doctree, NodeKind};

        let tpl = "{% if latex_engine == 'xelatex' %}\nX\n{% elif latex_engine == 'pdflatex' -%}\nP\n{% else %}\nE\n{% endif %}\n";
        assert_eq!(LatexBuilder::render_support_template(tpl).trim(), "P");
        let tpl_taken = "{% if latex_engine == 'pdflatex' %}\nP1\n{% elif latex_engine == 'pdflatex' %}\nP2\n{% endif %}\n";
        assert_eq!(LatexBuilder::render_support_template(tpl_taken).trim(), "P1");
        let tpl_else = "{% if latex_engine == 'xelatex' %}\nX\n{% else %}\nE\n{% endif %}\n";
        assert_eq!(LatexBuilder::render_support_template(tpl_else).trim(), "E");

        assert_eq!(
            escape_latex("\\{} $&%#_^~"),
            "\\textbackslash{}\\{\\} \\$\\&\\%\\#\\_\\textasciicircum{}\\textasciitilde{}"
        );
        assert_eq!(
            escape_latex_abbreviations("Dr. A.B."),
            "Dr.\\@{} A.B.\\@{}"
        );
        assert!(
            LatexBuilder::configure_master("body", "T", "A", "")
                .starts_with("\\documentclass{article}\n")
        );

        let mut tree = Doctree::new_document("bib.rst");
        let bib = tree.append(
            tree.root(),
            NodeKind::Container {
                classes: "bibtex-bibliography".into(),
            },
        );
        tree.append(bib, NodeKind::Paragraph); // non-ListItem child ignored cleanly
        let direct_item = tree.append(bib, NodeKind::ListItem);
        tree.append(
            direct_item,
            NodeKind::Target {
                ids: "bibtex-direct".into(),
                names: String::new(),
                refuri: String::new(),
                anonymous: false,
            },
        );
        let p = tree.append(direct_item, NodeKind::Paragraph);
        tree.append(p, NodeKind::Text("Direct entry".into()));
        let plain_target_item = tree.append(bib, NodeKind::ListItem);
        tree.append(
            plain_target_item,
            NodeKind::Target {
                ids: "plain-id".into(),
                names: String::new(),
                refuri: String::new(),
                anonymous: false,
            },
        );
        let p2 = tree.append(plain_target_item, NodeKind::Paragraph);
        tree.append(p2, NodeKind::Text("Fallback entry".into()));
        let empty_item = tree.append(bib, NodeKind::ListItem);
        tree.append(empty_item, NodeKind::Paragraph);

        let empty_bib = tree.append(
            tree.root(),
            NodeKind::Container {
                classes: "bibtex-bibliography".into(),
            },
        );
        tree.append(empty_bib, NodeKind::BulletList { bullet: '*' });

        rewrite_bibtex_bibliographies_for_latex(&mut tree, false);
        let tex = docutilsrs::latex(&tree, &LatexOptions::default(), &CommonOptions::default());
        assert!(tex.contains(r"\bibitem{direct} Direct entry"));
        assert!(tex.contains(r"\bibitem{sfref2} Fallback entry"));

        let mut tree2 = Doctree::new_document("bib2.rst");
        let bib2 = tree2.append(
            tree2.root(),
            NodeKind::Container {
                classes: "bibtex-bibliography".into(),
            },
        );
        let li2 = tree2.append(bib2, NodeKind::ListItem);
        tree2.append(
            li2,
            NodeKind::Target {
                ids: "bibtex-sphinx_env".into(),
                names: String::new(),
                refuri: String::new(),
                anonymous: false,
            },
        );
        let p3 = tree2.append(li2, NodeKind::Paragraph);
        tree2.append(p3, NodeKind::Text("Sphinx env entry".into()));
        rewrite_bibtex_bibliographies_for_latex(&mut tree2, true);
        let tex2 = docutilsrs::latex(&tree2, &LatexOptions::default(), &CommonOptions::default());
        assert!(tex2.contains(r"\begin{sphinxthebibliography}{1}"));
    }

    #[test]
    fn configured_documents_and_build_all_cover_errors_discovery_and_elements() {
        use crate::config::ConfigVal;

        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Main\n====\n\nBody.\n").unwrap();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);

        // Non-list entry in latex_documents returns an error.
        let mut bad_cfg = crate::config::SphinxConfig::new_defaults();
        bad_cfg.set(
            "latex_documents",
            ConfigVal::List(vec![ConfigVal::Str("bad".into())]),
        );
        let bad_env = crate::environment::BuildEnvironment::new(
            bad_cfg,
            project.clone(),
            src.path(),
            out.path(),
        );
        assert!(LatexBuilder::configured_documents(&bad_env).unwrap().is_empty());

        // Custom latex_elements key + empty env.all_docs (discovers from srcdir).
        let mut cfg = crate::config::SphinxConfig::new_defaults();
        cfg.set(
            "latex_elements",
            ConfigVal::Map(vec![(
                "preamble".into(),
                ConfigVal::Str("\\usepackage{custom}".into()),
            )]),
        );
        let env =
            crate::environment::BuildEnvironment::new(cfg, project, src.path(), out.path());
        let result = LatexBuilder::new()
            .build_all(src.path(), out.path(), &env)
            .unwrap();
        assert_eq!(result.written, 1);
    }
}
