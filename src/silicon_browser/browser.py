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


def _active_page(context: BrowserContext, state: SessionState) -> Page:
    pages = context.pages
    if not pages:
        return context.new_page()
    idx = state.active_tab
    if idx < 0 or idx >= len(pages):
        idx = len(pages) - 1
        state.active_tab = idx
    return pages[idx]


def _tab_metadata(context: BrowserContext) -> list[dict[str, object]]:
    """Capture stable, serializable metadata for every open browser tab."""
    tabs: list[dict[str, object]] = []
    for index, page in enumerate(context.pages):
        try:
            title = page.title().strip()
        except Exception:  # noqa: BLE001
            title = ""
        try:
            url = str(page.url or "").strip()
        except Exception:  # noqa: BLE001
            url = ""
        tabs.append({"index": index, "title": title, "url": url})
    return tabs


@contextmanager
def connect(state: SessionState) -> Iterator[Connection]:
    """Connect to the session's remote browser and yield the active page.

    State is saved automatically on clean exit.
    """
    with sync_playwright() as p:
        try:
            browser = p.chromium.connect_over_cdp(state.websocket_url)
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
            state.tabs = _tab_metadata(context)
            state.save()
        finally:
            try:
                browser.close()
            except Exception:  # noqa: BLE001
                pass
