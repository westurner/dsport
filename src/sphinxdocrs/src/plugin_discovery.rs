//! Metadata-only discovery for explicitly supported Python entry-point groups.

use pyo3::prelude::*;
use pyo3::types::PyDict;

#[cfg(test)]
static ENTRY_POINTS_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) struct EntryPointsTestGuard {
    original: Py<PyAny>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
pub(crate) fn entry_points_test_guard() -> EntryPointsTestGuard {
    let lock = ENTRY_POINTS_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let original = Python::attach(|py| -> PyResult<Py<PyAny>> {
        Ok(py
            .import("importlib.metadata")?
            .getattr("entry_points")?
            .unbind())
    })
    .expect("read importlib.metadata.entry_points");
    EntryPointsTestGuard {
        original,
        _lock: lock,
    }
}

#[cfg(test)]
impl Drop for EntryPointsTestGuard {
    fn drop(&mut self) {
        Python::attach(|py| -> PyResult<()> {
            py.import("importlib.metadata")?
                .setattr("entry_points", self.original.bind(py))
        })
        .expect("restore importlib.metadata.entry_points");
    }
}

/// Python entry-point groups consumed by SphinxDocRS and DocutilsRS.
pub const DISCOVERABLE_ENTRY_POINT_GROUPS: &[&str] = &[
    "docutilsrs.equivalents",
    "docutilsrs.parsers",
    "sphinx.html_themes",
    "sphinxdocrs.directives",
    "sphinxdocrs.domains",
    "sphinxdocrs.equivalents",
    "sphinxdocrs.roles",
];

/// A discovered entry point; discovery reads metadata only and never calls `load()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredEntryPoint {
    /// Entry-point group.
    pub group: String,
    /// Public entry-point name.
    pub name: String,
    /// Module and optional attribute target.
    pub value: String,
    /// Owning Python distribution, when available.
    pub distribution: Option<String>,
}

/// List all entry points in groups recognized by SphinxDocRS and DocutilsRS.
///
/// The returned records are sorted by group, name, distribution, and target.
/// Entry-point code is never imported or executed.
pub fn list_discovered_entry_points() -> Result<Vec<DiscoveredEntryPoint>, String> {
    Python::attach(|py| -> PyResult<Vec<DiscoveredEntryPoint>> {
        let metadata = py.import("importlib.metadata")?;
        let mut discovered = Vec::new();
        for group in DISCOVERABLE_ENTRY_POINT_GROUPS {
            let kwargs = PyDict::new(py);
            kwargs.set_item("group", group)?;
            let entries = match metadata.call_method("entry_points", (), Some(&kwargs)) {
                Ok(entries) => entries,
                Err(error) if error.is_instance_of::<pyo3::exceptions::PyTypeError>(py) => {
                    let legacy = metadata.call_method0("entry_points")?;
                    let groups = legacy.cast::<PyDict>()?;
                    let Some(entries) = groups.get_item(group)? else {
                        continue;
                    };
                    entries
                }
                Err(error) => return Err(error),
            };
            let entries = if let Ok(groups) = entries.cast::<PyDict>() {
                let Some(entries) = groups.get_item(group)? else {
                    continue;
                };
                entries
            } else {
                entries
            };

            for entry in entries.try_iter()? {
                let entry = entry?;
                let name = entry.getattr("name")?.extract::<String>()?;
                let value = entry.getattr("value")?.extract::<String>()?;
                let dist = entry.getattr("dist")?;
                let distribution = if dist.is_none() {
                    None
                } else {
                    Some(dist.getattr("name")?.extract::<String>()?)
                };
                discovered.push(DiscoveredEntryPoint {
                    group: (*group).to_owned(),
                    name,
                    value,
                    distribution,
                });
            }
        }
        discovered.sort_by(|left, right| {
            (&left.group, &left.name, &left.distribution, &left.value).cmp(&(
                &right.group,
                &right.name,
                &right.distribution,
                &right.value,
            ))
        });
        Ok(discovered)
    })
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{DISCOVERABLE_ENTRY_POINT_GROUPS, list_discovered_entry_points};
    use pyo3::prelude::*;
    use pyo3::types::PyDict;
    use std::collections::BTreeSet;

    #[test]
    fn lists_supported_entry_point_metadata_without_loading_plugins() {
        let _entry_points = super::entry_points_test_guard();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"import importlib.metadata\n\nclass Distribution:\n    name = 'fixture-dist'\nclass Entry:\n    def __init__(self, group, name, value):\n        self.group, self.name, self.value, self.dist = group, name, value, Distribution()\n        self.loads = 0\n    def load(self):\n        self.loads += 1\n        raise AssertionError('metadata discovery must not load entry points')\nentries = [Entry('sphinxdocrs.roles', 'z-role', 'fixture:z'), Entry('docutilsrs.parsers', 'a-parser', 'fixture:a')]\ndef fake_entry_points(*, group):\n    return [entry for entry in entries if entry.group == group]\nimportlib.metadata.entry_points = fake_entry_points\n",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();

            let discovered = list_discovered_entry_points().unwrap();
            assert_eq!(discovered.len(), 2);
            assert_eq!(discovered[0].group, "docutilsrs.parsers");
            assert_eq!(discovered[0].name, "a-parser");
            assert_eq!(discovered[0].distribution.as_deref(), Some("fixture-dist"));
            assert_eq!(discovered[1].group, "sphinxdocrs.roles");
            assert_eq!(
                globals
                    .get_item("entries")
                    .unwrap()
                    .unwrap()
                    .get_item(0)
                    .unwrap()
                    .getattr("loads")
                    .unwrap()
                    .extract::<usize>()
                    .unwrap(),
                0
            );
        });
    }

    #[test]
    fn supports_legacy_entry_point_mappings_and_surfaces_metadata_errors() {
        let _entry_points = super::entry_points_test_guard();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"import importlib.metadata\nclass Entry:\n    name, value, dist = 'legacy', 'fixture:legacy', None\ndef legacy_entry_points():\n    return {'sphinxdocrs.directives': [Entry()]}\nimportlib.metadata.entry_points = legacy_entry_points\n",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let legacy = list_discovered_entry_points().unwrap();
            assert_eq!(legacy.len(), 1);
            assert_eq!(legacy[0].group, "sphinxdocrs.directives");
            assert_eq!(legacy[0].distribution, None);

            py.run(
                c"import importlib.metadata\nimportlib.metadata.entry_points = lambda **kwargs: (_ for _ in ()).throw(RuntimeError('metadata unavailable'))\n",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            assert!(
                list_discovered_entry_points()
                    .unwrap_err()
                    .contains("metadata unavailable")
            );
        });
    }

    #[test]
    fn supports_group_mappings_and_skips_missing_groups() {
        let _entry_points = super::entry_points_test_guard();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"import importlib.metadata\nclass Distribution:\n    name = 'mapping-fixture'\nclass Entry:\n    name, value, dist = 'mapped', 'fixture:mapped', Distribution()\ndef mapping_entry_points(*, group):\n    return {} if group == 'sphinx.html_themes' else {group: [Entry()]}\nimportlib.metadata.entry_points = mapping_entry_points\n",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let discovered = list_discovered_entry_points().unwrap();
            assert_eq!(discovered.len(), DISCOVERABLE_ENTRY_POINT_GROUPS.len() - 1);
            assert!(
                discovered
                    .iter()
                    .all(|entry| entry.group != "sphinx.html_themes")
            );
        });
    }

    #[test]
    fn queries_each_supported_group_and_returns_grouped_records() {
        let _entry_points = super::entry_points_test_guard();
        Python::attach(|py| {
            let globals = PyDict::new(py);
            py.run(
                c"import importlib.metadata\nclass Distribution:\n    name = 'fixture'\nclass Entry:\n    def __init__(self, group):\n        self.name, self.value, self.dist = group, 'fixture:plugin', Distribution()\ndef fake_entry_points(*, group):\n    return [Entry(group)]\nimportlib.metadata.entry_points = fake_entry_points\n",
                Some(&globals),
                Some(&globals),
            )
            .unwrap();
            let discovered = list_discovered_entry_points().unwrap();
            let groups = discovered
                .iter()
                .map(|entry| entry.group.as_str())
                .collect::<BTreeSet<_>>();
            assert_eq!(groups.len(), DISCOVERABLE_ENTRY_POINT_GROUPS.len());
            assert_eq!(discovered.len(), DISCOVERABLE_ENTRY_POINT_GROUPS.len());
        });
    }
}
