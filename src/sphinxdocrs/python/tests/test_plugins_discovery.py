import unittest
from types import SimpleNamespace
from unittest.mock import patch

import docutilsrs_plugins
from sphinxdocrs import plugins as sphinx_plugins


class FakeEntryPoint:
    def __init__(self, name):
        self.name = name
        self.loads = 0

    def load(self):
        self.loads += 1
        return SimpleNamespace(__upstream_requires__=">=1")


class EntryPointDiscoveryTests(unittest.TestCase):
    def test_listing_equivalents_does_not_load_unrequested_entry_points(self):
        docutils_entries = [FakeEntryPoint("one"), FakeEntryPoint("two")]
        sphinx_entries = [FakeEntryPoint("three"), FakeEntryPoint("four")]
        def entry_points(*, group):
            return {
                docutilsrs_plugins.GROUP: docutils_entries,
                sphinx_plugins.GROUP: sphinx_entries,
            }[group]

        with patch.object(docutilsrs_plugins.importlib.metadata, "entry_points", entry_points):
            self.assertEqual(set(docutilsrs_plugins.discover()), {"one", "two"})
            self.assertEqual(set(sphinx_plugins.discover()), {"three", "four"})
        self.assertEqual([entry.loads for entry in docutils_entries], [0, 0])
        self.assertEqual([entry.loads for entry in sphinx_entries], [0, 0])

    def test_targeted_discovery_loads_only_the_requested_entry_point(self):
        docutils_entries = [FakeEntryPoint("requested"), FakeEntryPoint("other")]
        sphinx_entries = [FakeEntryPoint("requested"), FakeEntryPoint("other")]
        def entry_points(*, group):
            return {
                docutilsrs_plugins.GROUP: docutils_entries,
                sphinx_plugins.GROUP: sphinx_entries,
            }[group]

        with patch.object(docutilsrs_plugins.importlib.metadata, "entry_points", entry_points):
            self.assertIn("requested", docutilsrs_plugins.discover("requested"))
            self.assertIn("requested", sphinx_plugins.discover("requested"))
        self.assertEqual([entry.loads for entry in docutils_entries], [1, 0])
        self.assertEqual([entry.loads for entry in sphinx_entries], [1, 0])

    def test_legacy_entry_point_api_is_metadata_only(self):
        entry = FakeEntryPoint("legacy")

        def legacy_entry_points(*, group=None):
            if group is not None:
                raise TypeError("group keyword is unavailable")
            return {
                docutilsrs_plugins.GROUP: [entry],
                sphinx_plugins.GROUP: [entry],
            }

        with patch.object(
            docutilsrs_plugins.importlib.metadata,
            "entry_points",
            side_effect=legacy_entry_points,
        ), patch.object(
            sphinx_plugins.importlib.metadata,
            "entry_points",
            side_effect=legacy_entry_points,
        ):
            self.assertIn("legacy", docutilsrs_plugins.discover())
            self.assertIn("legacy", sphinx_plugins.discover())
        self.assertEqual(entry.loads, 0)


if __name__ == "__main__":
    unittest.main()
