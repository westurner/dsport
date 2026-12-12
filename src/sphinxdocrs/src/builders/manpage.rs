//! `sphinxdocrs::builders::manpage` — Rust port of
//! `sphinx.builders.manpage.ManualPageBuilder` (minimal path).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use docutilsrs::cli::{CommonOptions, ManOptions};
use docutilsrs::{manpage, parse_rst_with_source};

use super::{BuildError, BuildResult, Builder};
use crate::config::ConfigVal;
use crate::environment::BuildEnvironment;

use crate::config::SphinxConfig;

/// Compute the default `man_pages` tuple for `config`, mirroring
/// `sphinx.builders.manpage.default_man_pages`.
pub fn default_man_pages(config: &SphinxConfig) -> Vec<(String, String, String, Vec<String>, i64)> {
    let project = config.project();
    let release = config.release();
    let author = config.author();
    let filename = crate::util_osutil::make_filename_from_project(&project);
    let description = if release.is_empty() {
        project
    } else if project.is_empty() {
        release
    } else {
        format!("{project} {release}")
    };
    let authors = if author.is_empty() {
        Vec::new()
    } else {
        vec![author]
    };
    vec![(config.root_doc(), filename, description, authors, 1)]
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ManPageEntry {
    docname: String,
    name: String,
    description: Option<String>,
    section: String,
}

/// Minimal man-page builder.
#[derive(Debug, Default)]
pub struct ManpageBuilder {
    options: ManOptions,
    common: CommonOptions,
}

impl ManpageBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    fn configured_pages(env: &BuildEnvironment) -> Result<Option<Vec<ManPageEntry>>, BuildError> {
        let Some(ConfigVal::List(entries)) = env.config.get("man_pages") else {
            return Ok(None);
        };
        if entries.is_empty() && !env.config.raw_config().contains_key("man_pages") {
            return Ok(Some(
                default_man_pages(&env.config)
                    .into_iter()
                    .map(|(docname, name, description, _authors, section)| ManPageEntry {
                        docname,
                        name,
                        description: (!description.is_empty()).then_some(description),
                        section: section.to_string(),
                    })
                    .collect(),
            ));
        }
        let mut pages = Vec::with_capacity(entries.len());
        let mut outputs = HashSet::new();
        for entry in entries {
            let ConfigVal::List(fields) = entry else {
                return Err(BuildError::Other(
                    "man_pages entries must be sequences".into(),
                ));
            };
            let docname = fields.first().and_then(ConfigVal::as_str).ok_or_else(|| {
                BuildError::Other("man_pages entry has no source document".into())
            })?;
            let name = fields
                .get(1)
                .and_then(ConfigVal::as_str)
                .ok_or_else(|| BuildError::Other("man_pages entry has no command name".into()))?;
            let description = fields
                .get(2)
                .and_then(ConfigVal::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let section = match fields.get(4) {
                Some(ConfigVal::Str(s)) if !s.is_empty() => s.clone(),
                Some(ConfigVal::Int(n)) => n.to_string(),
                _ => {
                    return Err(BuildError::Other(
                        "man_pages entry has no section".into(),
                    ));
                }
            };
            if !outputs.insert((name.to_owned(), section.clone())) {
                return Err(BuildError::Other(format!(
                    "duplicate man page output: {name}.{section}"
                )));
            }
            pages.push(ManPageEntry {
                docname: docname.to_owned(),
                name: name.to_owned(),
                description,
                section,
            });
        }
        Ok(Some(pages))
    }

    fn render_document(
        &self,
        srcdir: &Path,
        env: &BuildEnvironment,
        docname: &str,
        title: Option<&str>,
        description: Option<&str>,
        section: Option<&str>,
    ) -> Result<String, BuildError> {
        let tree = match env.get_and_resolve_doctree(docname) {
            Ok(tree) => tree,
            Err(_) => {
                let src_path =
                    super::html::src_path_for_docname_with_suffixes(srcdir, docname, &env.config)?;
                let source =
                    crate::environment::read_source_file(&src_path, &env.config.source_encoding())
                        .map_err(|e| {
                            BuildError::Other(format!("failed to read {}: {e}", src_path.display()))
                        })?;
                docutilsrs::parse_rst_with_source(&source, docname)
            }
        };
        let mut opts = self.options.clone();
        if let Some(t) = title {
            opts.title = Some(t.to_string());
        }
        if let Some(s) = section {
            opts.section = Some(s.to_string());
        }
        let rendered = manpage(&tree, &opts, &self.common);
        let Some(name) = title.filter(|s| !s.is_empty()) else {
            return Ok(rendered);
        };
        let name_block = match description.map(str::trim).filter(|s| !s.is_empty()) {
            Some(desc) => format!(".SH NAME\n{} \\- {}\n", escape_man(name), escape_man(desc)),
            None => format!(".SH NAME\n{}\n", escape_man(name)),
        };
        Ok(insert_name_section(&rendered, &name_block))
    }
}

fn escape_man(text: &str) -> String {
    text.replace('\\', "\\\\").replace('-', "\\-")
}

fn insert_name_section(rendered: &str, name_block: &str) -> String {
    let mut lines = rendered.split_inclusive('\n');
    let mut out = String::with_capacity(rendered.len() + name_block.len());
    for line in &mut lines {
        out.push_str(line);
        if line.starts_with(".TH ") {
            out.push_str(name_block);
            break;
        }
    }
    for rest in lines {
        out.push_str(rest);
    }
    out
}

impl Builder for ManpageBuilder {
    fn name(&self) -> &str {
        "man"
    }
    fn format(&self) -> &str {
        "man"
    }
    fn out_suffix(&self) -> &str {
        ""
    }

    fn get_target_uri(&self, docname: &str) -> String {
        docname.to_string()
    }

    fn build_doc(&self, docname: &str, source: &str, outdir: &Path) -> Result<(), BuildError> {
        let tree = parse_rst_with_source(source, docname);
        let mut opts = self.options.clone();
        if opts.title.is_none() {
            opts.title = Some(docname.to_string());
        }
        let output = manpage(&tree, &opts, &self.common);
        let rel: PathBuf = docname.split('/').collect::<PathBuf>();
        let out_path = outdir.join(rel).with_extension("1");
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
        std::fs::create_dir_all(outdir)?;

        if let Some(configured) = Self::configured_pages(env)? {
            let make_section_dir = env
                .config
                .get("man_make_section_directory")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut result = BuildResult::default();
            for entry in configured {
                let output = self.render_document(
                    srcdir,
                    env,
                    &entry.docname,
                    Some(&entry.name),
                    entry.description.as_deref(),
                    Some(&entry.section),
                )?;
                let rel: PathBuf = if make_section_dir {
                    format!("man{}/{}.{}", entry.section, entry.name, entry.section)
                        .split('/')
                        .collect()
                } else {
                    format!("{}.{}", entry.name, entry.section)
                        .split('/')
                        .collect()
                };
                let out_path = outdir.join(rel);
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(out_path, output.as_bytes())?;
                result.written += 1;
            }
            return Ok(result);
        }
        Ok(BuildResult::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn name_and_format() {
        let b = ManpageBuilder::new();
        assert_eq!(b.name(), "man");
        assert_eq!(b.format(), "man");
        assert_eq!(b.out_suffix(), "");
        assert_eq!(b.get_target_uri("guide/command"), "guide/command");
    }

    #[test]
    fn build_doc_creates_man_file() {
        let tmp = TempDir::new().unwrap();
        ManpageBuilder::new()
            .build_doc("mycommand", "mycommand\n=========\n\nA tool.\n", tmp.path())
            .unwrap();
        assert!(tmp.path().join("mycommand.1").exists());
    }

    fn man_pages_config(entries: Vec<ConfigVal>) -> crate::config::SphinxConfig {
        let mut config = crate::config::SphinxConfig::new_defaults();
        config.set("man_pages", ConfigVal::List(entries));
        config
    }

    fn valid_man_page(docname: &str, name: &str, section: &str) -> ConfigVal {
        ConfigVal::List(vec![
            ConfigVal::Str(docname.into()),
            ConfigVal::Str(name.into()),
            ConfigVal::Str("A command".into()),
            ConfigVal::List(vec![ConfigVal::Str("Author".into())]),
            ConfigVal::Str(section.into()),
        ])
    }

    #[test]
    fn configured_pages_validates_shapes_and_duplicates() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);

        let env = crate::environment::BuildEnvironment::new(
            man_pages_config(vec![valid_man_page("index", "tool", "1")]),
            project.clone(),
            src.path(),
            out.path(),
        );
        assert_eq!(
            ManpageBuilder::configured_pages(&env)
                .unwrap()
                .unwrap()
                .len(),
            1
        );

        let int_section_entry = ConfigVal::List(vec![
            ConfigVal::Str("cli".into()),
            ConfigVal::Str("tool-int".into()),
            ConfigVal::Str("A command".into()),
            ConfigVal::List(vec![ConfigVal::Str("Author".into())]),
            ConfigVal::Int(1),
        ]);
        let env_int = crate::environment::BuildEnvironment::new(
            man_pages_config(vec![int_section_entry]),
            project.clone(),
            src.path(),
            out.path(),
        );
        assert_eq!(
            ManpageBuilder::configured_pages(&env_int).unwrap().unwrap(),
            vec![ManPageEntry {
                docname: "cli".into(),
                name: "tool-int".into(),
                description: Some("A command".into()),
                section: "1".into(),
            }]
        );

        let duplicate = crate::environment::BuildEnvironment::new(
            man_pages_config(vec![
                valid_man_page("index", "tool", "1"),
                valid_man_page("other", "tool", "1"),
            ]),
            project.clone(),
            src.path(),
            out.path(),
        );
        assert!(
            ManpageBuilder::configured_pages(&duplicate)
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );

        for entry in [
            ConfigVal::Str("not-a-sequence".into()),
            ConfigVal::List(vec![]),
            ConfigVal::List(vec![ConfigVal::Str("index".into())]),
            ConfigVal::List(vec![
                ConfigVal::Str("index".into()),
                ConfigVal::Str("tool".into()),
            ]),
            ConfigVal::List(vec![
                ConfigVal::Str("index".into()),
                ConfigVal::Str("tool".into()),
                ConfigVal::Str("title".into()),
                ConfigVal::List(vec![]),
            ]),
        ] {
            let env = crate::environment::BuildEnvironment::new(
                man_pages_config(vec![entry]),
                project.clone(),
                src.path(),
                out.path(),
            );
            assert!(ManpageBuilder::configured_pages(&env).is_err());
        }
    }

    #[test]
    fn build_all_renders_configured_and_default_pages_but_respects_explicit_empty() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Tool\n====\n\nA tool.\n").unwrap();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);

        let env = crate::environment::BuildEnvironment::new(
            man_pages_config(vec![valid_man_page("index", "tool", "1")]),
            project.clone(),
            src.path(),
            out.path(),
        );
        let result = ManpageBuilder::new()
            .build_all(src.path(), out.path(), &env)
            .unwrap();
        assert_eq!(result.written, 1);
        assert!(out.path().join("tool.1").is_file());
        let tool_man = std::fs::read_to_string(out.path().join("tool.1")).unwrap();
        assert!(tool_man.starts_with(".TH TOOL 1\n"));

        let mut default_config = crate::config::SphinxConfig::new_defaults();
        default_config.set("project", ConfigVal::Str("Parity Matrix".into()));
        default_config.set("author", ConfigVal::Str("Parity".into()));
        default_config.set("release", ConfigVal::Str("1.0".into()));
        let default_pages = crate::environment::BuildEnvironment::new(
            default_config,
            project.clone(),
            src.path(),
            out.path(),
        );
        let result = ManpageBuilder::new()
            .build_all(src.path(), out.path(), &default_pages)
            .unwrap();
        assert_eq!(result.written, 1);
        assert!(out.path().join("paritymatrix.1").is_file());

        let no_pages = crate::environment::BuildEnvironment::new(
            man_pages_config(vec![]),
            project,
            src.path(),
            out.path(),
        );
        let result = ManpageBuilder::new()
            .build_all(src.path(), out.path(), &no_pages)
            .unwrap();
        assert_eq!(result.written, 0);
    }

    #[test]
    fn render_document_uses_stored_doctree_when_available() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Tool\n====\n").unwrap();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env = crate::environment::BuildEnvironment::new(
            man_pages_config(vec![valid_man_page("index", "tool", "1")]),
            project,
            src.path(),
            out.path(),
        );
        let tree = env.parse_doc("index").unwrap();
        env.store_doctree("index", &tree).unwrap();
        let result = ManpageBuilder::new()
            .build_all(src.path(), out.path(), &env)
            .unwrap();
        assert_eq!(result.written, 1);
    }

    #[test]
    fn build_all_renders_tbl_tables_and_subsection_name() {
        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(
            src.path().join("cli.md"),
            "# CLI\n\n| Flag | Meaning |\n| --- | --- |\n| `--no-sandbox` | Disable sandbox |\n",
        )
        .unwrap();
        let mut config = man_pages_config(vec![valid_man_page("cli", "sg", "1rs")]);
        config.set(
            "source_suffix",
            ConfigVal::Map(vec![(
                ".md".to_string(),
                ConfigVal::Str("myst".to_string()),
            )]),
        );
        let project = crate::environment::EnvProject::new(src.path(), &[(".md", "myst")]);
        let mut env = BuildEnvironment::new(config, project, src.path(), out.path());
        env.find_files().unwrap();
        let tree = env.parse_doc("cli").unwrap();
        env.store_doctree("cli", &tree).unwrap();

        let result = ManpageBuilder::new()
            .build_all(src.path(), out.path(), &env)
            .unwrap();
        assert_eq!(result.written, 1);
        let rendered = std::fs::read_to_string(out.path().join("sg.1rs")).unwrap();
        assert!(rendered.starts_with("'\\\" t\n.TH SG 1rs\n"), "{rendered}");
        assert!(rendered.contains(".TS\nbox;\n"));
        assert!(rendered.contains(".TE\n"));
    }

    #[test]
    fn default_man_pages_and_render_document_handle_empty_metadata_and_direct_args() {
        let mut cfg = crate::config::SphinxConfig::new_defaults();
        cfg.set("project", ConfigVal::Str(String::new()));
        cfg.set("release", ConfigVal::Str("2.0".into()));
        cfg.set("author", ConfigVal::Str(String::new()));
        let pages = default_man_pages(&cfg);
        assert_eq!(pages[0].2, "2.0");
        assert!(pages[0].3.is_empty());

        let src = TempDir::new().unwrap();
        let out = TempDir::new().unwrap();
        std::fs::write(src.path().join("index.rst"), "Tool\n====\n\nBody.\n").unwrap();
        let project =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env = BuildEnvironment::new(cfg, project, src.path(), out.path());

        let builder = ManpageBuilder::new();
        // Empty title skips .SH NAME insertion, None title/section uses defaults.
        let no_title = builder
            .render_document(src.path(), &env, "index", None, None, None)
            .unwrap();
        assert!(!no_title.contains(".SH NAME"));
        let empty_title = builder
            .render_document(src.path(), &env, "index", Some(""), None, Some("3"))
            .unwrap();
        assert!(!empty_title.contains(".SH NAME"));

        // Configured man_pages entry with empty description omits ` \- desc` in .SH NAME.
        let mut cfg2 = man_pages_config(vec![ConfigVal::List(vec![
            ConfigVal::Str("index".into()),
            ConfigVal::Str("mycmd".into()),
            ConfigVal::Str(String::new()),
            ConfigVal::List(vec![]),
            ConfigVal::Str("3".into()),
        ])]);
        cfg2.set("project", ConfigVal::Str("MyCmd".into()));
        let project2 =
            crate::environment::EnvProject::new(src.path(), &[(".rst", "restructuredtext")]);
        let env2 = BuildEnvironment::new(cfg2, project2, src.path(), out.path());
        builder.build_all(src.path(), out.path(), &env2).unwrap();
        let man3 = std::fs::read_to_string(out.path().join("mycmd.3")).unwrap();
        assert!(man3.contains(".SH NAME\nmycmd\n"));
    }
}
