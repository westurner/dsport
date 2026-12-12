//! Provider-neutral linked-data records and deterministic enrichment.

use std::collections::BTreeMap;
use std::path::Path;
#[cfg(feature = "linked-data-oxigraph")]
use std::{fs::File, io::BufReader};

use super::bibtex::{Bibliography, ReferenceRecord};
use crate::config::SphinxConfig;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldProvenance {
    pub provider: String,
    pub source_iri: Option<String>,
    pub source_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedDataRecord {
    pub identifier: String,
    pub source_iri: String,
    pub fields: BTreeMap<String, String>,
    pub field_provenance: BTreeMap<String, FieldProvenance>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RdfFieldMapping {
    pub identifier_iris: BTreeMap<String, String>,
    pub field_predicates: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkedDataError {
    #[error("invalid RDF source {path}: {message}")]
    Source { path: String, message: String },
    #[error("invalid linked-data IRI {iri}: {message}")]
    InvalidIri { iri: String, message: String },
    #[error("linked-data provider failed: {0}")]
    Provider(String),
}

pub trait LinkedDataProvider {
    fn resolve(&self, iri: &str) -> Result<Option<LinkedDataRecord>, LinkedDataError>;
}

impl RdfFieldMapping {
    pub fn identifier_iri(&self, field: &str, value: &str) -> Option<String> {
        let template = self.identifier_iris.get(field)?;
        Some(if template.contains("{value}") {
            template.replace("{value}", value)
        } else {
            let separator = if template.ends_with('/') || template.ends_with('#') {
                ""
            } else {
                "/"
            };
            format!("{template}{separator}{value}")
        })
    }
}

pub fn configured_mapping(config: &SphinxConfig) -> RdfFieldMapping {
    RdfFieldMapping {
        identifier_iris: configured_string_map(config, "bibtex_linked_data_identifier_iris"),
        field_predicates: configured_string_map(config, "bibtex_linked_data_field_predicates"),
    }
}

fn configured_string_map(config: &SphinxConfig, key: &str) -> BTreeMap<String, String> {
    config
        .get(key)
        .and_then(|value| {
            value.as_map().map(|entries| {
                entries
                    .iter()
                    .filter_map(|(name, value)| {
                        value
                            .as_str()
                            .map(|value| (name.clone(), value.to_string()))
                    })
                    .collect()
            })
        })
        .unwrap_or_default()
}

pub fn enrich_bibliography(
    bibliography: &mut Bibliography,
    config: &SphinxConfig,
    srcdir: &Path,
) -> Result<(), LinkedDataError> {
    let backend = config
        .get("bibtex_linked_data_backend")
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    if backend.trim().is_empty() || backend == "none" {
        return Ok(());
    }

    let sources: Vec<std::path::PathBuf> = config
        .get("bibtex_linked_data_sources")
        .and_then(|value| {
            value.as_list().map(|values| {
                values
                    .iter()
                    .filter_map(|value| value.as_str())
                    .map(|value| {
                        let path = Path::new(value);
                        if path.is_absolute() {
                            path.to_path_buf()
                        } else {
                            srcdir.join(path)
                        }
                    })
                    .collect::<Vec<_>>()
            })
        })
        .unwrap_or_default();
    let mapping = configured_mapping(config);
    let provider = configured_provider(&backend, &sources, &mapping)?;

    for reference in bibliography.records_mut() {
        let lookup_iris: Vec<_> = mapping
            .identifier_iris
            .keys()
            .filter_map(|field| {
                reference
                    .fields
                    .get(field)
                    .and_then(|value| mapping.identifier_iri(field, value))
            })
            .collect();
        for iri in lookup_iris {
            if let Some(enrichment) = provider.resolve(&iri)? {
                merge_missing_fields(reference, enrichment);
            }
        }
    }
    Ok(())
}

#[allow(unused_variables)]
fn configured_provider(
    backend: &str,
    sources: &[impl AsRef<Path>],
    mapping: &RdfFieldMapping,
) -> Result<Box<dyn LinkedDataProvider>, LinkedDataError> {
    match backend {
        "oxigraph" => {
            #[cfg(feature = "linked-data-oxigraph")]
            {
                Ok(Box::new(OxigraphProvider::from_files(sources, mapping)?))
            }
            #[cfg(not(feature = "linked-data-oxigraph"))]
            {
                Err(LinkedDataError::Provider(
                    "linked-data backend 'oxigraph' requires the linked-data-oxigraph feature"
                        .into(),
                ))
            }
        }
        "oxirs" => {
            #[cfg(feature = "linked-data-oxirs")]
            {
                Ok(Box::new(OxirsProvider::from_files(sources, mapping)?))
            }
            #[cfg(not(feature = "linked-data-oxirs"))]
            {
                Err(LinkedDataError::Provider(
                    "linked-data backend 'oxirs' requires the linked-data-oxirs feature".into(),
                ))
            }
        }
        other => Err(LinkedDataError::Provider(format!(
            "unknown linked-data backend {other:?}; choose 'oxigraph' or 'oxirs'"
        ))),
    }
}

#[cfg(feature = "linked-data-oxigraph")]
pub struct OxigraphProvider {
    store: oxigraph::store::Store,
    field_names: BTreeMap<String, String>,
}

#[cfg(feature = "linked-data-oxigraph")]
impl OxigraphProvider {
    pub fn from_files(
        paths: &[impl AsRef<Path>],
        mapping: &RdfFieldMapping,
    ) -> Result<Self, LinkedDataError> {
        let store = oxigraph::store::Store::new()
            .map_err(|error| LinkedDataError::Provider(error.to_string()))?;
        for path in paths {
            let path = path.as_ref();
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            let format = oxigraph::io::RdfFormat::from_extension(extension).ok_or_else(|| {
                LinkedDataError::Source {
                    path: path.display().to_string(),
                    message: format!("unsupported RDF file extension {extension:?}"),
                }
            })?;
            let file = File::open(path).map_err(|error| LinkedDataError::Source {
                path: path.display().to_string(),
                message: error.to_string(),
            })?;
            store
                .load_from_reader(format, BufReader::new(file))
                .map_err(|error| LinkedDataError::Source {
                    path: path.display().to_string(),
                    message: error.to_string(),
                })?;
        }
        Ok(Self {
            store,
            field_names: predicate_field_names(mapping),
        })
    }
}

#[cfg(feature = "linked-data-oxigraph")]
impl LinkedDataProvider for OxigraphProvider {
    fn resolve(&self, iri: &str) -> Result<Option<LinkedDataRecord>, LinkedDataError> {
        use oxigraph::model::{NamedNode, Term};

        let subject = NamedNode::new(iri).map_err(|error| LinkedDataError::InvalidIri {
            iri: iri.to_string(),
            message: error.to_string(),
        })?;
        let quads = self
            .store
            .quads_for_pattern(Some(subject.as_ref().into()), None, None, None)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| LinkedDataError::Provider(error.to_string()))?;
        let mut fields = BTreeMap::new();
        for quad in quads {
            let predicate = quad.predicate.as_str();
            let Some(field) = self.field_names.get(predicate) else {
                continue;
            };
            let value = match quad.object {
                Term::Literal(literal) => literal.value().to_string(),
                Term::NamedNode(node) => node.as_str().to_string(),
                Term::BlankNode(node) => node.as_str().to_string(),
            };
            fields.entry(field.clone()).or_insert(value);
        }
        Ok(linked_record_from_fields(iri, "oxigraph", fields))
    }
}

#[cfg(feature = "linked-data-oxirs")]
pub struct OxirsProvider {
    store: oxirs_core::RdfStore,
    field_names: BTreeMap<String, String>,
}

#[cfg(feature = "linked-data-oxirs")]
impl OxirsProvider {
    pub fn from_files(
        paths: &[impl AsRef<Path>],
        mapping: &RdfFieldMapping,
    ) -> Result<Self, LinkedDataError> {
        let mut store = oxirs_core::RdfStore::new()
            .map_err(|error| LinkedDataError::Provider(error.to_string()))?;
        for path in paths {
            let path = path.as_ref();
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            let format =
                oxirs_core::parser::RdfFormat::from_extension(extension).ok_or_else(|| {
                    LinkedDataError::Source {
                        path: path.display().to_string(),
                        message: format!("unsupported RDF file extension {extension:?}"),
                    }
                })?;
            let source =
                std::fs::read_to_string(path).map_err(|error| LinkedDataError::Source {
                    path: path.display().to_string(),
                    message: error.to_string(),
                })?;
            let quads = oxirs_core::parser::Parser::new(format)
                .parse_str_to_quads(&source)
                .map_err(|error| LinkedDataError::Source {
                    path: path.display().to_string(),
                    message: error.to_string(),
                })?;
            for quad in quads {
                store
                    .insert_quad(quad)
                    .map_err(|error| LinkedDataError::Source {
                        path: path.display().to_string(),
                        message: error.to_string(),
                    })?;
            }
        }
        Ok(Self {
            store,
            field_names: predicate_field_names(mapping),
        })
    }
}

#[cfg(feature = "linked-data-oxirs")]
impl LinkedDataProvider for OxirsProvider {
    fn resolve(&self, iri: &str) -> Result<Option<LinkedDataRecord>, LinkedDataError> {
        use oxirs_core::model::{NamedNode, Object, Subject};

        let subject = Subject::NamedNode(NamedNode::new(iri).map_err(|error| {
            LinkedDataError::InvalidIri {
                iri: iri.to_string(),
                message: error.to_string(),
            }
        })?);
        let quads = self
            .store
            .query_quads(Some(&subject), None, None, None)
            .map_err(|error| LinkedDataError::Provider(error.to_string()))?;
        let mut fields = BTreeMap::new();
        for quad in quads {
            let oxirs_core::model::Predicate::NamedNode(predicate) = quad.predicate() else {
                continue;
            };
            let Some(field) = self.field_names.get(predicate.as_str()) else {
                continue;
            };
            let value = match quad.object() {
                Object::Literal(literal) => literal.value().to_string(),
                Object::NamedNode(node) => node.as_str().to_string(),
                Object::BlankNode(node) => node.as_str().to_string(),
                _ => continue,
            };
            fields.entry(field.clone()).or_insert(value);
        }
        Ok(linked_record_from_fields(iri, "oxirs", fields))
    }
}

#[cfg(any(feature = "linked-data-oxigraph", feature = "linked-data-oxirs"))]
fn predicate_field_names(mapping: &RdfFieldMapping) -> BTreeMap<String, String> {
    mapping
        .field_predicates
        .iter()
        .map(|(field, predicate)| (predicate.clone(), field.clone()))
        .collect()
}

#[cfg(any(feature = "linked-data-oxigraph", feature = "linked-data-oxirs"))]
fn linked_record_from_fields(
    iri: &str,
    provider: &str,
    fields: BTreeMap<String, String>,
) -> Option<LinkedDataRecord> {
    if fields.is_empty() {
        return None;
    }
    let field_provenance = fields
        .keys()
        .map(|field| {
            (
                field.clone(),
                FieldProvenance {
                    provider: provider.into(),
                    source_iri: Some(iri.into()),
                    source_file: None,
                },
            )
        })
        .collect();
    Some(LinkedDataRecord {
        identifier: iri.into(),
        source_iri: iri.into(),
        fields,
        field_provenance,
    })
}

pub fn merge_missing_fields(reference: &mut ReferenceRecord, enrichment: LinkedDataRecord) {
    if reference.source_iri.is_none() {
        reference.source_iri = Some(enrichment.source_iri.clone());
    }
    for (field, value) in enrichment.fields {
        let is_missing = reference
            .fields
            .get(&field)
            .is_none_or(|existing| existing.trim().is_empty());
        if !is_missing || value.trim().is_empty() {
            continue;
        }
        reference.fields.insert(field.clone(), value);
        let provenance = enrichment
            .field_provenance
            .get(&field)
            .cloned()
            .unwrap_or_else(|| FieldProvenance {
                provider: "linked-data".into(),
                source_iri: Some(enrichment.source_iri.clone()),
                source_file: None,
            });
        reference.field_provenance.insert(field, provenance);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        FieldProvenance, LinkedDataError, LinkedDataProvider, LinkedDataRecord,
        merge_missing_fields,
    };
    #[cfg(all(feature = "linked-data-oxigraph", feature = "linked-data-oxirs"))]
    use crate::config::{ConfigVal, SphinxConfig};
    use crate::extensions::bibtex::Bibliography;

    struct FixtureProvider(LinkedDataRecord);

    impl LinkedDataProvider for FixtureProvider {
        fn resolve(&self, identifier: &str) -> Result<Option<LinkedDataRecord>, LinkedDataError> {
            Ok((identifier == self.0.identifier).then(|| self.0.clone()))
        }
    }

    #[test]
    fn provider_lookup_and_merge_preserve_explicit_bibtex_values() {
        let linked_record = LinkedDataRecord {
            identifier: "work".into(),
            source_iri: "https://example.test/work".into(),
            fields: BTreeMap::from([
                ("title".into(), "Enriched title".into()),
                ("abstract".into(), "Linked abstract".into()),
            ]),
            field_provenance: BTreeMap::from([(
                "abstract".into(),
                FieldProvenance {
                    provider: "fixture".into(),
                    source_iri: Some("https://example.test/work".into()),
                    source_file: None,
                },
            )]),
        };
        let provider = FixtureProvider(linked_record);
        let mut reference =
            Bibliography::parse("@article{work, title={Explicit title}, doi={10.1000/work}}")
                .unwrap()
                .records()[0]
                .clone();

        merge_missing_fields(&mut reference, provider.resolve("work").unwrap().unwrap());

        assert_eq!(reference.fields["title"], "Explicit title");
        assert_eq!(reference.fields["abstract"], "Linked abstract");
        assert_eq!(
            reference.source_iri.as_deref(),
            Some("https://doi.org/10.1000/work")
        );
        assert_eq!(reference.field_provenance["title"].provider, "bibtex");
        assert_eq!(reference.field_provenance["abstract"].provider, "fixture");
        assert!(provider.resolve("unknown").unwrap().is_none());
    }

    #[test]
    fn identifier_templates_preserve_explicit_delimiters() {
        let mapping = super::RdfFieldMapping {
            identifier_iris: BTreeMap::from([
                ("doi".into(), "https://doi.org/".into()),
                ("orcid".into(), "https://example.test/ids".into()),
                ("custom".into(), "https://example.test/{value}".into()),
            ]),
            ..Default::default()
        };
        assert_eq!(
            mapping.identifier_iri("doi", "10.1000/work").as_deref(),
            Some("https://doi.org/10.1000/work")
        );
        assert_eq!(
            mapping.identifier_iri("orcid", "0000-1").as_deref(),
            Some("https://example.test/ids/0000-1")
        );
        assert_eq!(
            mapping.identifier_iri("custom", "x").as_deref(),
            Some("https://example.test/x")
        );
        assert_eq!(
            mapping.identifier_iri("orcid", "0000-1").as_deref(),
            Some("https://example.test/ids/0000-1")
        );
    }

    #[test]
    fn enrich_bibliography_skips_none_backend_and_merge_fills_missing_source_iri() {
        use crate::config::{ConfigVal, SphinxConfig};
        use std::path::Path;

        let mut bib = Bibliography::parse("@misc{item, title={T}}").unwrap();
        let mut cfg = SphinxConfig::new_defaults();
        super::enrich_bibliography(&mut bib, &cfg, Path::new(".")).unwrap();
        cfg.set("bibtex_linked_data_backend", ConfigVal::Str("none".into()));
        super::enrich_bibliography(&mut bib, &cfg, Path::new(".")).unwrap();

        let mut reference = bib.records()[0].clone();
        assert!(reference.source_iri.is_none());
        let enrichment = super::LinkedDataRecord {
            identifier: "urn:item".into(),
            source_iri: "https://example.test/item".into(),
            fields: BTreeMap::from([
                ("title".into(), "Overwrite attempt".into()),
                ("abstract".into(), "   ".into()),
                ("note".into(), "Added note".into()),
            ]),
            field_provenance: BTreeMap::new(),
        };
        merge_missing_fields(&mut reference, enrichment);
        assert_eq!(
            reference.source_iri.as_deref(),
            Some("https://example.test/item")
        );
        assert_eq!(reference.fields["title"], "T");
        assert!(!reference.fields.contains_key("abstract"));
        assert_eq!(reference.fields["note"], "Added note");
    }

    #[cfg(all(feature = "linked-data-oxigraph", feature = "linked-data-oxirs"))]
    #[test]
    fn oxigraph_and_oxirs_share_local_provider_contract() {
        use super::{OxigraphProvider, OxirsProvider, RdfFieldMapping};

        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("refs.ttl");
        std::fs::write(
            &source,
            r#"@prefix schema: <https://schema.org/> .
<https://doi.org/10.1000/work> schema:name "A linked paper" ;
    schema:abstract "Local RDF only" .
"#,
        )
        .unwrap();
        let mapping = RdfFieldMapping {
            identifier_iris: BTreeMap::from([("doi".into(), "https://doi.org/{value}".into())]),
            field_predicates: BTreeMap::from([
                ("title".into(), "https://schema.org/name".into()),
                ("abstract".into(), "https://schema.org/abstract".into()),
            ]),
        };
        let iri = mapping.identifier_iri("doi", "10.1000/work").unwrap();
        let oxigraph = OxigraphProvider::from_files(&[&source], &mapping).unwrap();
        let oxirs = OxirsProvider::from_files(&[&source], &mapping).unwrap();
        let oxigraph_record = oxigraph.resolve(&iri).unwrap().unwrap();
        let oxirs_record = oxirs.resolve(&iri).unwrap().unwrap();

        assert_eq!(oxigraph_record.identifier, iri);
        assert_eq!(oxigraph_record.source_iri, oxirs_record.source_iri);
        assert_eq!(oxigraph_record.fields, oxirs_record.fields);
        assert_eq!(oxigraph_record.fields["title"], "A linked paper");
        assert_eq!(oxigraph_record.fields["abstract"], "Local RDF only");
        assert_eq!(
            oxigraph_record.field_provenance["title"].source_iri,
            Some(iri.clone())
        );

        for backend in ["oxigraph", "oxirs"] {
            let mut config = SphinxConfig::new_defaults();
            config.set("bibtex_linked_data_backend", ConfigVal::Str(backend.into()));
            config.set(
                "bibtex_linked_data_sources",
                ConfigVal::List(vec![ConfigVal::Str("refs.ttl".into())]),
            );
            config.set(
                "bibtex_linked_data_identifier_iris",
                ConfigVal::Map(vec![(
                    "doi".into(),
                    ConfigVal::Str("https://doi.org/{value}".into()),
                )]),
            );
            config.set(
                "bibtex_linked_data_field_predicates",
                ConfigVal::Map(vec![
                    (
                        "title".into(),
                        ConfigVal::Str("https://schema.org/name".into()),
                    ),
                    (
                        "abstract".into(),
                        ConfigVal::Str("https://schema.org/abstract".into()),
                    ),
                ]),
            );
            let mut bibliography =
                Bibliography::parse("@article{work, title={Explicit title}, doi={10.1000/work}}")
                    .unwrap();

            super::enrich_bibliography(&mut bibliography, &config, directory.path()).unwrap();

            let reference = bibliography.get("work").unwrap();
            assert_eq!(reference.fields["title"], "Explicit title");
            assert_eq!(reference.fields["abstract"], "Local RDF only");
            assert_eq!(reference.field_provenance["title"].provider, "bibtex");
            assert_eq!(reference.field_provenance["abstract"].provider, backend);
        }

        let empty_oxigraph =
            OxigraphProvider::from_files(&[] as &[&std::path::Path], &mapping).unwrap();
        let empty_oxirs = OxirsProvider::from_files(&[] as &[&std::path::Path], &mapping).unwrap();
        assert!(empty_oxigraph.resolve(&iri).unwrap().is_none());
        assert!(empty_oxirs.resolve(&iri).unwrap().is_none());
    }
}
