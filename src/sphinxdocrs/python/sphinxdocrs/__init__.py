"""Python package facade for the native SphinxDocRS extension."""

from . import sphinxdocrs
from .sphinxdocrs import *  # noqa: F403

__doc__ = sphinxdocrs.__doc__
if hasattr(sphinxdocrs, "__all__"):
    __all__ = sphinxdocrs.__all__