use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use std::cell::RefCell;
use std::rc::Rc;

use super::{BuildEnvironment, DynamicDomain, ObjectEntry, XrefTarget};
use crate::app_facade::{PyBuilderFacade, PyEnvironmentFacade, SharedConfig, SharedEnvAttributes};

/// Adapter for an explicitly loaded Python Sphinx domain.
pub struct PythonDomainAdapter {
    name: String,
    instance: Py<PyAny>,
    config: SharedConfig,
    env_attributes: SharedEnvAttributes,
    builder_name: String,
    directives: Vec<String>,
    roles: Vec<String>,
}

impl PythonDomainAdapter {
    /// Wrap a domain instance created by `PyAppFacade.add_domain`.
    pub fn new(
        name: String,
        instance: Py<PyAny>,
        config: SharedConfig,
        env_attributes: SharedEnvAttributes,
        builder_name: String,
        directives: Vec<String>,
        roles: Vec<String>,
    ) -> Self {
        Self {
            name,
            instance,
            config,
            env_attributes,
            builder_name,
            directives,
            roles,
        }
    }
}

impl DynamicDomain for PythonDomainAdapter {
    fn name(&self) -> &str {
        &self.name
    }

    fn directive_names(&self) -> Vec<String> {
        self.directives.clone()
    }

    fn role_names(&self) -> Vec<String> {
        self.roles.clone()
    }

    fn resolve_xref(
        &self,
        env: &BuildEnvironment,
        fromdocname: &str,
        reftype: &str,
        target: &str,
    ) -> Option<XrefTarget> {
        Python::attach(|py| {
            let environment = Py::new(
                py,
                PyEnvironmentFacade::new(
                    Rc::new(RefCell::new(env.clone())),
                    self.config.clone(),
                    self.env_attributes.clone(),
                ),
            )
            .ok()?;
            let method = self.instance.bind(py).getattr("resolve_xref").ok()?;
            let signature = py
                .import("inspect")
                .ok()?
                .call_method1("signature", (&method,))
                .ok()?;
            let parameter_count = signature.getattr("parameters").ok()?.len().ok()?;
            let result = if parameter_count == 4 {
                method
                    .call1((environment, fromdocname, reftype, target))
                    .ok()?
            } else {
                let builder = Py::new(py, PyBuilderFacade::new(self.builder_name.clone())).ok()?;
                let kwargs = PyDict::new(py);
                kwargs.set_item("refdomain", &self.name).ok()?;
                kwargs.set_item("reftype", reftype).ok()?;
                kwargs.set_item("reftarget", target).ok()?;
                kwargs.set_item("refdoc", fromdocname).ok()?;
                let addnodes = py.import("sphinx.addnodes").ok()?;
                let node = addnodes
                    .getattr("pending_xref")
                    .ok()?
                    .call(("",), Some(&kwargs))
                    .ok()?;
                let content = py
                    .import("docutils.nodes")
                    .ok()?
                    .getattr("inline")
                    .ok()?
                    .call1(("", target))
                    .ok()?;
                method
                    .call1((
                        environment,
                        fromdocname,
                        builder,
                        reftype,
                        target,
                        node,
                        content,
                    ))
                    .ok()?
            };
            if result.is_none() {
                return None;
            }
            if let Ok((docname, anchor, title)) = result.extract::<(String, String, String)>() {
                return Some(XrefTarget {
                    docname,
                    anchor,
                    title,
                });
            }
            if let Ok(result) = result.cast::<PyDict>() {
                return Some(XrefTarget {
                    docname: result.get_item("docname").ok()??.extract().ok()?,
                    anchor: result.get_item("anchor").ok()??.extract().ok()?,
                    title: result.get_item("title").ok()??.extract().ok()?,
                });
            }
            let get = result.getattr("get").ok()?;
            let refid = get.call1(("refid", "")).ok()?.extract::<String>().ok()?;
            if !refid.is_empty() {
                let title = get
                    .call1(("reftitle", ""))
                    .ok()?
                    .extract::<String>()
                    .ok()
                    .filter(|title| !title.is_empty())
                    .or_else(|| result.call_method0("astext").ok()?.extract().ok())?;
                return Some(XrefTarget {
                    docname: fromdocname.to_owned(),
                    anchor: refid,
                    title,
                });
            }
            let uri = get.call1(("refuri", "")).ok()?.extract::<String>().ok()?;
            if uri.contains("://") || uri.starts_with("mailto:") {
                return None;
            }
            let title = get
                .call1(("reftitle", ""))
                .ok()?
                .extract::<String>()
                .ok()
                .filter(|title| !title.is_empty())
                .or_else(|| result.call_method0("astext").ok()?.extract().ok())?;
            internal_uri_to_xref_target(fromdocname, &uri, &self.builder_name, title)
        })
    }

    fn get_objects(&self) -> Vec<ObjectEntry> {
        Python::attach(|py| {
            let Ok(objects) = self.instance.bind(py).call_method0("get_objects") else {
                return Vec::new();
            };
            let Ok(iter) = objects.try_iter() else {
                return Vec::new();
            };
            iter.flatten()
                .filter_map(|item| {
                    let tuple = item.cast::<PyTuple>().ok()?;
                    if tuple.len() >= 6 {
                        let name = tuple.get_item(0).ok()?.extract::<String>().ok()?;
                        let obj_type = tuple.get_item(2).ok()?.extract::<String>().ok()?;
                        let docname = tuple.get_item(3).ok()?.extract::<String>().ok()?;
                        let anchor = tuple.get_item(4).ok()?.extract::<String>().ok()?;
                        return Some(ObjectEntry {
                            obj_type,
                            name,
                            docname,
                            anchor,
                        });
                    }

                    let (name, obj_type, docname, anchor) =
                        item.extract::<(String, String, String, String)>().ok()?;
                    Some(ObjectEntry {
                        obj_type,
                        name,
                        docname,
                        anchor,
                    })
                })
                .collect()
        })
    }

    fn clear_doc(&mut self, docname: &str) {
        Python::attach(|py| {
            if let Ok(method) = self.instance.bind(py).getattr("clear_doc") {
                let _ = method.call1((docname,));
            }
        });
    }

    fn snapshot_json(&self) -> serde_json::Value {
        Python::attach(|py| {
            let value = self.instance.bind(py).getattr("data").ok()?;
            let json = py.import("json").ok()?;
            let serialized = json
                .call_method1("dumps", (value,))
                .ok()?
                .extract::<String>()
                .ok()?;
            serde_json::from_str(&serialized).ok()
        })
        .unwrap_or(serde_json::Value::Null)
    }

    fn restore_json(&mut self, data: &serde_json::Value) {
        Python::attach(|py| {
            let Ok(json) = py.import("json") else {
                return;
            };
            let Ok(serialized) = serde_json::to_string(data) else {
                return;
            };
            let Ok(value) = json.call_method1("loads", (serialized,)) else {
                return;
            };
            if self.instance.bind(py).setattr("data", &value).is_err() {
                return;
            }
            if let Some(domain_data) = self.env_attributes.borrow().get("domaindata")
                && let Ok(domain_data) = domain_data.bind(py).cast::<PyDict>()
            {
                let _ = domain_data.set_item(&self.name, value);
            }
        });
    }
}

fn uri_path_to_docname(fromdocname: &str, uri_path: &str, builder_name: &str) -> Option<String> {
    let suffix = match builder_name {
        "dirhtml" => "/",
        "latex" => ".tex",
        "man" => ".1",
        "text" => ".txt",
        _ => ".html",
    };
    let path = uri_path.strip_suffix(suffix).unwrap_or(uri_path);
    if path.is_empty() || path.starts_with('/') {
        return None;
    }
    let mut docname = std::path::Path::new(fromdocname)
        .parent()
        .unwrap_or_else(|| std::path::Path::new(""))
        .to_path_buf();
    for component in std::path::Path::new(path).components() {
        match component {
            std::path::Component::Normal(component) => docname.push(component),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if docname.pop() => {}
            _ => return None,
        }
    }
    Some(docname.to_string_lossy().replace('\\', "/"))
}

fn internal_uri_to_xref_target(
    fromdocname: &str,
    uri: &str,
    builder_name: &str,
    title: String,
) -> Option<XrefTarget> {
    let (path, anchor) = uri.split_once('#').unwrap_or((uri, ""));
    if path.is_empty() {
        if builder_name == "singlehtml"
            && let Some(document) = anchor.strip_prefix("document-")
        {
            let (docname, anchor) = document.split_once('#').unwrap_or((document, ""));
            return Some(XrefTarget {
                docname: docname.to_owned(),
                anchor: anchor.to_owned(),
                title,
            });
        }
        return Some(XrefTarget {
            docname: fromdocname.to_owned(),
            anchor: anchor.to_owned(),
            title,
        });
    }
    Some(XrefTarget {
        docname: uri_path_to_docname(fromdocname, path, builder_name)?,
        anchor: anchor.to_owned(),
        title,
    })
}

#[cfg(test)]
mod tests {
    use super::internal_uri_to_xref_target;
    use crate::domains::XrefTarget;

    #[test]
    fn converts_sphinx_internal_reference_uris_for_html_and_singlehtml() {
        assert_eq!(
            internal_uri_to_xref_target("guide/start", "../index.html#api", "html", "API".into()),
            Some(XrefTarget {
                docname: "index".into(),
                anchor: "api".into(),
                title: "API".into(),
            })
        );
        assert_eq!(
            internal_uri_to_xref_target(
                "guide/start",
                "#document-index#api",
                "singlehtml",
                "API".into()
            ),
            Some(XrefTarget {
                docname: "index".into(),
                anchor: "api".into(),
                title: "API".into(),
            })
        );
        assert_eq!(
            internal_uri_to_xref_target("index", "#api", "html", "API".into()),
            Some(XrefTarget {
                docname: "index".into(),
                anchor: "api".into(),
                title: "API".into(),
            })
        );
        assert!(
            internal_uri_to_xref_target("index", "/outside.html#api", "html", "API".into())
                .is_none()
        );
        assert!(
            internal_uri_to_xref_target("index", ".html#api", "html", "API".into()).is_none()
        );
        assert!(
            internal_uri_to_xref_target("index", "../../outside.html#api", "html", "API".into())
                .is_none()
        );
        assert_eq!(
            internal_uri_to_xref_target("index", "#local", "singlehtml", "Local".into()),
            Some(XrefTarget {
                docname: "index".into(),
                anchor: "local".into(),
                title: "Local".into(),
            })
        );
    }

    #[test]
    fn python_domain_adapter_covers_xref_variants_objects_clear_and_restore() {
        use super::PythonDomainAdapter;
        use crate::domains::DynamicDomain;
        use pyo3::prelude::*;
        use pyo3::types::PyDict;
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::rc::Rc;

        let srcdir = std::path::PathBuf::from("/tmp");
        let doctreedir = std::path::PathBuf::from("/tmp/doctrees");
        let config = crate::config::SphinxConfig::new_defaults();
        let project = crate::environment::EnvProject::new(&srcdir, &[(".rst", "restructuredtext")]);
        let env = crate::environment::BuildEnvironment::new(config, project, srcdir, doctreedir);

        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"
from docutils import nodes

class AdapterDom:
    def __init__(self):
        self.data = {'initial': 1}
        self.cleared = []
    def resolve_xref(self, env, fromdocname, builder, typ, target, node, contnode):
        if target == 'dict':
            return {'docname': 'target_doc', 'anchor': 'sec', 'title': 'DictTarget'}
        if target == 'ext_http':
            ref = nodes.reference('', target)
            ref['refuri'] = 'https://example.test/doc'
            return ref
        if target == 'ext_mail':
            ref = nodes.reference('', target)
            ref['refuri'] = 'mailto:test@example.test'
            return ref
        if target == 'internal':
            ref = nodes.reference('', target)
            ref['refuri'] = 'other.html#frag'
            ref['reftitle'] = 'OtherTitle'
            return ref
        return None
    def get_objects(self):
        return 'not-implemented-or-non-tuple'
    def clear_doc(self, docname):
        self.cleared.append(docname)

class BrokenObjectsDom:
    @property
    def data(self):
        return {}
    def get_objects(self):
        return 42
    def resolve_xref(self, env, fromdocname, typ, target):
        return ('doc', 'id', target)
",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();

            let dom_obj = globals.get_item("AdapterDom").unwrap().unwrap().call0().unwrap();
            let shared_cfg = Rc::new(RefCell::new(HashMap::new()));
            let env_attrs = Rc::new(RefCell::new(HashMap::new()));
            let domaindata = PyDict::new(py);
            env_attrs.borrow_mut().insert(
                "domaindata".to_string(),
                domaindata.into_any().unbind(),
            );
            let mut adapter = PythonDomainAdapter::new(
                "pyadapt".into(),
                dom_obj.unbind(),
                shared_cfg.clone(),
                env_attrs.clone(),
                "html".into(),
                vec![],
                vec![],
            );

            assert_eq!(
                adapter.resolve_xref(&env, "index", "ref", "dict"),
                Some(XrefTarget {
                    docname: "target_doc".into(),
                    anchor: "sec".into(),
                    title: "DictTarget".into(),
                })
            );
            assert!(adapter.resolve_xref(&env, "index", "ref", "ext_http").is_none());
            assert!(adapter.resolve_xref(&env, "index", "ref", "ext_mail").is_none());
            assert_eq!(
                adapter.resolve_xref(&env, "index", "ref", "internal"),
                Some(XrefTarget {
                    docname: "other".into(),
                    anchor: "frag".into(),
                    title: "OtherTitle".into(),
                })
            );

            // Restore JSON syncs into instance.data AND cached env_attributes["domaindata"]
            adapter.restore_json(&serde_json::json!({"restored": true}));
            assert_eq!(adapter.snapshot_json()["restored"], true);
            assert!(
                env_attrs.borrow()["domaindata"]
                    .bind(py)
                    .cast::<PyDict>()
                    .unwrap()
                    .get_item("pyadapt")
                    .unwrap()
                    .is_some()
            );

            adapter.clear_doc("index");
            // AdapterDom.get_objects returns a string (chars aren't 4/6-tuples -> empty vec)
            assert!(adapter.get_objects().is_empty());

            // Domain without get_objects or clear_doc
            let broken_obj = globals
                .get_item("BrokenObjectsDom")
                .unwrap()
                .unwrap()
                .call0()
                .unwrap();
            let mut broken_adapter = PythonDomainAdapter::new(
                "broken".into(),
                broken_obj.unbind(),
                shared_cfg,
                env_attrs.clone(),
                "html".into(),
                vec![],
                vec![],
            );
            assert!(broken_adapter.get_objects().is_empty());
            broken_adapter.clear_doc("index");
            // Read-only `data` property hits setattr failure in restore_json.
            broken_adapter.restore_json(&serde_json::json!({"k": 1}));
            // Non-dict domaindata attribute hits cast::<PyDict>() failure in restore_json.
            env_attrs
                .borrow_mut()
                .insert("domaindata".to_string(), py.None());
            adapter.restore_json(&serde_json::json!({"k": 2}));
        });
    }
}
