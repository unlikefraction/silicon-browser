"""Compatibility shim for older imports.

The provider implementation moved from Steel to Browserbase, but a few external
callers may still import ``silicon_browser.steel_client.get_client``.
"""

from __future__ import annotations

from .browserbase_client import BrowserbaseClient, get_client

__all__ = ["BrowserbaseClient", "get_client"]
