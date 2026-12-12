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
    }
}
