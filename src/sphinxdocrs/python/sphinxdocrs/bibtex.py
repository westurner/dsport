"""Python Sphinx adapter for the native SphinxDocRS BibTeX parser."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from docutils import nodes
from docutils.parsers.rst import Directive, directives
from sphinx.errors import ExtensionError

from . import parse_bibtex


_ROLES = (
    "cite",
    "cite:p",
    "cite:t",
    "cite:ps",
    "cite:ts",
    "cite:ct",
    "cite:cts",
    "cite:alp",
    "cite:alps",
    "cite:label",
    "cite:labelpar",
    "cite:author",
    "cite:authors",
    "cite:authorpar",
    "cite:authorpars",
    "cite:cauthor",
    "cite:cauthors",
    "cite:cauthorpar",
    "cite:cauthorpars",
    "cite:empty",
    "cite:year",
    "cite:yearpar",
    "footcite",
    "footcite:p",
    "footcite:t",
    "footcite:ps",
    "footcite:ts",
    "footcite:ct",
    "footcite:cts",
)


def _anchor(key: str) -> str:
    return f"bibtex-{nodes.make_id(key)}"


def _joined_names(record: dict[str, Any], full: bool) -> str:
    authors = record["authors"]
    names = [name["name"].strip() for name in (authors if full else authors[:1])]
    names = [name for name in names if name]
    if len(names) < 2:
        return names[0] if names else ""
    return f"{', '.join(names[:-1])} and {names[-1]}"


def _year(record: dict[str, Any]) -> str:
    fields = record["fields"]
    date = fields.get("year") or fields.get("date", "")
    return date.split("-", 1)[0].strip()


def _citation_label(record: dict[str, Any], key: str, role_name: str) -> str:
    mode = role_name.partition(":")[2]
    if mode in {"label", "labelpar"}:
        label = key
    elif mode in {"year", "yearpar"}:
        label = _year(record)
    elif mode in {"author", "authors", "authorpar", "authorpars", "cauthor", "cauthors", "cauthorpar", "cauthorpars"}:
        label = _joined_names(record, mode.endswith("s"))
    else:
        full = mode in {"ps", "ts", "cts", "alps"}
        author = _joined_names(record, full)
        year = _year(record)
        textual = mode in {"t", "ts", "ct", "cts"}
        if textual:
            label = f"{author} ({year})".strip()
        else:
            label = ", ".join(part for part in (author, year) if part)
            if mode not in {"alp", "alps"}:
                label = f"({label})" if label else ""

    if mode in {"ct", "cts", "cauthor", "cauthors", "cauthorpar", "cauthorpars"} and label:
        label = label[0].upper() + label[1:]
    if mode in {"authorpar", "authorpars", "cauthorpar", "cauthorpars", "yearpar", "labelpar"} and label:
        label = f"({label})"
    return label


def setup(app: Any) -> dict[str, Any]:
    """Register citation roles and bibliography directives with Sphinx."""
    app.add_config_value("bibtex_bibfiles", [], "env")
    app.add_config_value("bibtex_encoding", "utf-8-sig", "env")
    app.add_config_value("bibtex_include_uncited", False, "env")

    cache: dict[str, Any] = {"records": None}
    cited_keys: set[str] = set()

    def load_records() -> dict[str, dict[str, Any]]:
        if cache["records"] is not None:
            return cache["records"]
        records: dict[str, dict[str, Any]] = {}
        for configured in app.config.bibtex_bibfiles:
            path = Path(configured)
            if not path.is_absolute():
                path = Path(app.srcdir) / path
            try:
                source = path.read_text(encoding=app.config.bibtex_encoding)
                parsed = parse_bibtex(source)
            except (OSError, UnicodeError, ValueError) as error:
                raise ExtensionError(f"failed to read BibTeX file {path}: {error}") from error
            for record in parsed:
                key = record["id"]
                if key in records:
                    raise ExtensionError(f"duplicate BibTeX citation key {key!r} in {path}")
                records[key] = record
        cache["records"] = records
        return records

    def make_role(role_name: str):
        def citation_role(name, rawtext, text, lineno, inliner, options=None, content=None):
            del name, lineno, content
            options = options or {}
            keys = [key.strip() for key in text.split(",") if key.strip()]
            if role_name == "cite:empty":
                cited_keys.update(keys)
                return [], []

            records = load_records()
            result = []
            messages = []
            for key_index, key in enumerate(keys):
                record = records.get(key)
                if record is None:
                    message = inliner.reporter.warning(f"unknown BibTeX citation key {key!r}")
                    messages.append(message)
                    result.append(nodes.problematic(rawtext, text, refid=message["id"]))
                    continue
                cited_keys.add(key)
                if key_index:
                    result.append(nodes.Text(", "))
                result.append(
                    nodes.reference(
                        rawtext,
                        _citation_label(record, key, role_name),
                        refid=_anchor(key),
                        internal=True,
                        **options,
                    )
                )
            return result, messages

        return citation_role

    def make_bibliography_directive(footnotes: bool = False):
        class BibliographyDirective(Directive):
            has_content = True
            option_spec = {"all": directives.flag}

            def run(self):
                records = load_records()
                listed = [line.strip() for line in self.content if line.strip()]
                if "all" in self.options or app.config.bibtex_include_uncited:
                    keys = list(records)
                else:
                    keys = list(cited_keys)
                keys.extend(key for key in listed if key not in keys)
                container = nodes.container(classes=["footbibliography"] if footnotes else ["bibliography"])
                result = [container]
                for key in keys:
                    record = records.get(key)
                    if record is None:
                        result.append(self.state_machine.reporter.warning(f"unknown BibTeX key {key!r}"))
                        continue
                    fields = record["fields"]
                    author = _joined_names(record, True)
                    year = _year(record)
                    title = fields.get("title", key)
                    details = ". ".join(part for part in (author, year, title) if part)
                    item = nodes.list_item()
                    item += nodes.target(ids=[_anchor(key)])
                    item += nodes.paragraph(text=details)
                    container += item
                return result

        return BibliographyDirective

    for role_name in _ROLES:
        app.add_role(role_name, make_role(role_name))
    app.add_directive("bibliography", make_bibliography_directive())
    app.add_directive("footbibliography", make_bibliography_directive(footnotes=True))
    return {"version": "0.1.0", "parallel_read_safe": False, "parallel_write_safe": False}


setup.__upstream_requires__ = ">=2.7,<2.8"