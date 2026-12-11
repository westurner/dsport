use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use std::cell::RefCell;
use std::rc::Rc;

use super::{BuildEnvironment, DynamicDomain, ObjectEntry, XrefTarget};
use crate::app_facade::{PyEnvironmentFacade, SharedConfig, SharedEnvAttributes};

/// Adapter for an explicitly loaded Python Sphinx domain.
pub struct PythonDomainAdapter {
    name: String,
    instance: Py<PyAny>,
    config: SharedConfig,
    env_attributes: SharedEnvAttributes,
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
        directives: Vec<String>,
        roles: Vec<String>,
    ) -> Self {
        Self {
            name,
            instance,
            config,
            env_attributes,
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
            let result = self
                .instance
                .bind(py)
                .call_method1("resolve_xref", (environment, fromdocname, reftype, target))
                .ok()?;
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
            let result = result.cast::<PyDict>().ok()?;
            Some(XrefTarget {
                docname: result.get_item("docname").ok()??.extract().ok()?,
                anchor: result.get_item("anchor").ok()??.extract().ok()?,
                title: result.get_item("title").ok()??.extract().ok()?,
            })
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
            let _ = self.instance.bind(py).setattr("data", value);
        });
    }
}
