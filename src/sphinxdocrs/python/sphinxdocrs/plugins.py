"""Entry-point discovery for SphinxDocRS Python adapters."""

from __future__ import annotations

import importlib
import importlib.metadata
from dataclasses import dataclass
from typing import Any, Callable

GROUP = "sphinxdocrs.equivalents"


@dataclass(frozen=True)
class Equivalent:
    target: str
    factory: Callable[[], Any]
    upstream_requires: str | None = None


_REGISTRY: dict[str, Equivalent] = {}


def register(
    target: str,
    factory: Callable[[], Any],
    *,
    upstream_requires: str | None = None,
) -> None:
    _REGISTRY[target] = Equivalent(target, factory, upstream_requires)


def clear_registry() -> None:
    _REGISTRY.clear()


def _entry_points(target: str | None = None) -> dict[str, Equivalent]:
    try:
        entries = importlib.metadata.entry_points(group=GROUP)
    except TypeError:  # Python 3.9 compatibility
        entries = importlib.metadata.entry_points().get(GROUP, [])
    found = {}
    for entry in entries:
        if target is not None and entry.name != target:
            continue

        def factory(entry=entry):
            return entry.load()

        upstream_requires = None
        if target is not None:
            try:
                upstream_requires = getattr(entry.load(), "__upstream_requires__", None)
            except Exception:
                upstream_requires = None
        found[entry.name] = Equivalent(entry.name, factory, upstream_requires)
    return found


def discover(target: str | None = None) -> dict[str, Equivalent]:
    """Return equivalent metadata, loading only an explicitly requested target."""
    equivalents = _entry_points(target)
    if target is None:
        equivalents.update(_REGISTRY)
    elif target in _REGISTRY:
        equivalents[target] = _REGISTRY[target]
    return equivalents


def _upstream_version(target: str) -> str | None:
    distribution = target.split(".", 1)[0]
    try:
        return importlib.metadata.version(distribution)
    except importlib.metadata.PackageNotFoundError:
        try:
            return getattr(importlib.import_module(distribution), "__version__", None)
        except Exception:
            return None


def upstream_compatible(equivalent: Equivalent) -> bool:
    if not equivalent.upstream_requires:
        return True
    version = _upstream_version(equivalent.target)
    if version is None:
        return True
    from packaging.specifiers import SpecifierSet
    from packaging.version import Version

    try:
        return Version(version) in SpecifierSet(equivalent.upstream_requires)
    except Exception:
        return False