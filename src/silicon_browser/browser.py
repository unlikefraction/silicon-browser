"""Playwright connection over the provider's remote CDP endpoint.

Every command opens a short-lived CDP connection to the already running cloud
browser, does its work, persists any state changes, and disconnects. Browserbase
sessions are created with keep-alive enabled, so disconnecting does not end the
session; explicit ``close``/``release`` or timeout does.
"""

from __future__ import annotations

from contextlib import contextmanager
from dataclasses import dataclass
from typing import Iterator

from playwright.sync_api import Browser, BrowserContext, Page, sync_playwright

from .config import get_api_key, get_connect_url
from .state import SessionState

NAV_TIMEOUT_MS = 30_000
ACTION_TIMEOUT_MS = 15_000


class BrowserError(Exception):
    """Raised when the remote browser cannot be reached or driven."""


@dataclass
class Connection:
    browser: Browser
    context: BrowserContext
    page: Page
    state: SessionState


def _cdp_url(state: SessionState) -> str:
    if state.provider == "browserbase":
        return state.websocket_url

    key = get_api_key()
    base = state.websocket_url
    override = get_connect_url()
    if override:
        # Replace just the scheme+host for self-hosted Steel, keep the query.
        from urllib.parse import urlparse, urlunparse

        ws = urlparse(base)
        ov = urlparse(override)
        base = urlunparse((ov.scheme or ws.scheme, ov.netloc, ws.path,
                           ws.params, ws.query, ws.fragment))
    sep = "&" if "?" in base else "?"
    return f"{base}{sep}apiKey={key}"


def _active_page(context: BrowserContext, state: SessionState) -> Page:
    pages = context.pages
    if not pages:
        return context.new_page()
    idx = state.active_tab
    if idx < 0 or idx >= len(pages):
        idx = len(pages) - 1
        state.active_tab = idx
    return pages[idx]


@contextmanager
def connect(state: SessionState) -> Iterator[Connection]:
    """Connect to the session's remote browser and yield the active page.

    State is saved automatically on clean exit.
    """
    with sync_playwright() as p:
        try:
            browser = p.chromium.connect_over_cdp(_cdp_url(state))
        except Exception as exc:  # noqa: BLE001
            raise BrowserError(
                f"Could not connect to the browser session ({state.session_id}). "
                "It may have expired — run `silicon-browser open <url>` to start a "
                f"new one.\n  underlying error: {exc}"
            ) from exc

        contexts = browser.contexts
        context = contexts[0] if contexts else browser.new_context()
        # Fail loudly rather than hang forever on a stuck navigation/action.
        context.set_default_navigation_timeout(NAV_TIMEOUT_MS)
        context.set_default_timeout(ACTION_TIMEOUT_MS)
        page = _active_page(context, state)
        try:
            yield Connection(browser=browser, context=context, page=page, state=state)
            state.save()
        finally:
            try:
                browser.close()
            except Exception:  # noqa: BLE001
                pass
