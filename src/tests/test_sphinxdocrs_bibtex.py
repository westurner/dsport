"""Python Sphinx adapter tests for the native bibliography engine."""

from __future__ import annotations

from importlib.metadata import entry_points
from io import StringIO

from sphinx.application import Sphinx

from sphinxdocrs import parse_bibtex
from sphinxdocrs.bibtex import setup
from sphinxdocrs.plugins import discover, upstream_compatible


def test_native_parser_is_exposed_to_python() -> None:
    entries = parse_bibtex(
        "@article{lovelace, author={Ada Lovelace}, title={Computing}, year={1843}}"
    )
    assert entries[0]["id"] == "lovelace"
    assert entries[0]["fields"]["title"] == "Computing"
    assert entries[0]["authors"][0]["name"] == "Ada Lovelace"


def test_sphinx_equivalent_entry_point_is_installed() -> None:
    points = entry_points(group="sphinxdocrs.equivalents")
    entry = next(point for point in points if point.name == "sphinxcontrib.bibtex")
    assert entry.load() is setup

    equivalent = discover()["sphinxcontrib.bibtex"]
    assert equivalent.factory() is setup
    assert upstream_compatible(equivalent)


def test_python_adapter_builds_citations_and_bibliography(tmp_path) -> None:
    source = tmp_path / "src"
    output = tmp_path / "html"
    doctrees = tmp_path / "doctrees"
    source.mkdir()
    (source / "conf.py").write_text(
        "extensions = ['sphinxdocrs.bibtex']\n"
        "project = 'adapter test'\n"
        "root_doc = 'index'\n"
        "bibtex_bibfiles = ['refs.bib']\n",
        encoding="utf-8",
    )
    (source / "refs.bib").write_text(
        "@article{lovelace, author={Ada Lovelace}, title={Computing}, year={1843}}\n",
        encoding="utf-8",
    )
    (source / "index.rst").write_text(
        "Adapter\n=======\n\n"
        "See :cite:t:`lovelace` for the reference.\n\n"
        ".. bibliography::\n",
        encoding="utf-8",
    )

    application = Sphinx(
        source,
        source,
        output,
        doctrees,
        "html",
        status=StringIO(),
        warning=StringIO(),
        freshenv=True,
    )
    application.build(force_all=True)

    html = (output / "index.html").read_text(encoding="utf-8")
    assert application.statuscode == 0
    assert "Ada Lovelace (1843)" in html
    assert "Computing" in html
    assert 'href="#bibtex-lovelace"' in html
    assert 'id="bibtex-lovelace"' in html