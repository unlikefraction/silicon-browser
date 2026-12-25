"""Playwright connection over the provider's remote CDP endpoint.

Every command opens a short-lived CDP connection to the already running cloud
browser, does its work, persists any state changes, and disconnects. Browserbase
sessions are created with keep-alive enabled, so disconnecting does not end the
session; explicit ``close``/``release`` or timeout does.
"""

from __future__ import annotations

import re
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


def _lease_tab_refs(state: SessionState) -> set[str]:
    return {
        str(lease.get("tab_ref") or "")
        for lease in state.tab_leases
        if lease.get("tab_ref")
    }


def _lease_for_ref(state: SessionState, tab_ref: str) -> dict | None:
    return next(
        (
            lease
            for lease in state.tab_leases
            if str(lease.get("tab_ref") or "") == tab_ref
        ),
        None,
    )


def _lease_for_target(state: SessionState, target_id: str) -> dict | None:
    if not target_id:
        return None
    return next(
        (
            lease
            for lease in state.tab_leases
            if str(lease.get("target_id") or "") == target_id
        ),
        None,
    )


def page_tab_ref(page: Page) -> str:
    """Read the legacy ownership marker persisted in ``window.name``."""
    try:
        return str(page.evaluate("() => window.name") or "")
    except Exception:  # noqa: BLE001
        return ""


def tag_page(page: Page, tab_ref: str) -> None:
    """Write the legacy marker used to migrate pre-target-id sessions."""
    page.evaluate("tabRef => { window.name = tabRef; }", tab_ref)


def page_target_id(context: BrowserContext, page: Page) -> str:
    """Return Chrome's stable CDP target id for ``page``.

    Unlike DOM state such as ``window.name``, a target id survives cross-origin
    navigation and browsing-context-group changes for the lifetime of the tab.
    """
    session = None
    try:
        session = context.new_cdp_session(page)
        result = session.send("Target.getTargetInfo")
        target = result.get("targetInfo") if isinstance(result, dict) else {}
        return str(target.get("targetId") or "") if isinstance(target, dict) else ""
    except Exception:  # noqa: BLE001
        return ""
    finally:
        if session is not None:
            try:
                session.detach()
            except Exception:  # noqa: BLE001
                pass


def bind_page(
    context: BrowserContext,
    page: Page,
    state: SessionState,
    tab_ref: str,
) -> str:
    """Bind one leased tab to a stable provider target id."""
    lease = _lease_for_ref(state, tab_ref)
    if lease is None:
        raise BrowserError("Cannot bind a browser page without an active tab lease.")
    target_id = page_target_id(context, page)
    if not target_id:
        raise BrowserError("Could not identify the browser page's CDP target.")
    lease["target_id"] = target_id
    # Keep writing the old marker for rolling compatibility, but never depend
    # on it after the stable target binding has been recorded.
    try:
        tag_page(page, tab_ref)
    except Exception:  # noqa: BLE001
        pass
    return target_id


def page_lease_ref(
    context: BrowserContext,
    page: Page,
    state: SessionState,
) -> str:
    """Return the lease ref owning ``page``, migrating legacy markers once."""
    target_id = page_target_id(context, page)
    lease = _lease_for_target(state, target_id)
    if lease is not None:
        return str(lease.get("tab_ref") or "")

    # Pre-target-id state has no target id. Adopt a matching legacy marker exactly
    # once; a marker can never override an existing target binding.
    tab_ref = page_tab_ref(page)
    lease = _lease_for_ref(state, tab_ref)
    if lease is None or lease.get("target_id"):
        return ""
    if target_id:
        lease["target_id"] = target_id
    return tab_ref


def owned_pages(context: BrowserContext, state: SessionState) -> list[Page]:
    """Return only this local session's leased pages in browser order."""
    if not state.managed_by_glass:
        return list(context.pages)
    return [
        page
        for page in context.pages
        if page_lease_ref(context, page, state) in _lease_tab_refs(state)
    ]


def activate_tab(state: SessionState, tab_ref: str, index: int) -> None:
    """Switch active tab while preserving each page's accessibility refs."""
    if state.active_tab_ref:
        state.refs_by_tab[state.active_tab_ref] = dict(state.refs)
    state.active_tab_ref = tab_ref
    state.active_tab = index
    state.refs = dict(state.refs_by_tab.get(tab_ref, {}))


def _active_page(context: BrowserContext, state: SessionState) -> Page:
    pages = owned_pages(context, state)
    if state.managed_by_glass:
        desired = state.active_tab_ref
        if not desired and state.tab_leases:
            desired = str(state.tab_leases[0].get("tab_ref") or "")
        for index, page in enumerate(pages):
            if page_lease_ref(context, page, state) == desired:
                activate_tab(state, desired, index)
                return page
        if not desired:
            raise BrowserError("This managed browser session has no active tab lease.")
        page = context.new_page()
        bind_page(context, page, state, desired)
        pages = owned_pages(context, state)
        activate_tab(state, desired, pages.index(page))
        return page
    if not pages:
        return context.new_page()
    idx = state.active_tab
    if idx < 0 or idx >= len(pages):
        idx = len(pages) - 1
        state.active_tab = idx
    return pages[idx]


def _tab_metadata(
    context: BrowserContext,
    state: SessionState | None = None,
) -> list[dict[str, object]]:
    """Capture metadata for this local session's tabs, never other clients'."""
    tabs: list[dict[str, object]] = []
    lease_by_ref = (
        {
            str(lease.get("tab_ref") or ""): lease
            for lease in state.tab_leases
        }
        if state is not None
        else {}
    )
    pages = owned_pages(context, state) if state is not None else list(context.pages)
    for index, page in enumerate(pages):
        try:
            title = page.title().strip()
        except Exception:  # noqa: BLE001
            title = ""
        try:
            url = str(page.url or "").strip()
        except Exception:  # noqa: BLE001
            url = ""
        target_id = page_target_id(context, page)
        tab_ref = (
            page_lease_ref(context, page, state)
            if state and state.managed_by_glass
            else ""
        )
        lease = lease_by_ref.get(tab_ref, {})
        tabs.append(
            {
                "index": index,
                "title": title,
                "url": url,
                **({"target_id": target_id} if target_id else {}),
                **(
                    {
                        "tab_ref": tab_ref,
                        "lease_id": str(lease.get("lease_id") or ""),
                        "client_tab_id": str(lease.get("client_tab_id") or ""),
                    }
                    if tab_ref
                    else {}
                ),
            }
        )
    return tabs


def active_target_id(state: SessionState) -> str:
    """Return the target id that a viewer link should open."""
    if state.managed_by_glass:
        lease = _lease_for_ref(state, state.active_tab_ref)
        return str(lease.get("target_id") or "") if lease is not None else ""
    if 0 <= state.active_tab < len(state.tabs):
        return str(state.tabs[state.active_tab].get("target_id") or "")
    return ""


def adopt_owned_popups(
    context: BrowserContext,
    state: SessionState,
) -> list[Page]:
    """Lease new popup targets whose opener is already owned by this session."""
    if not state.managed_by_glass:
        return []

    adopted: list[Page] = []
    while True:
        owned = owned_pages(context, state)
        candidate = None
        for page in context.pages:
            if page in owned:
                continue
            try:
                opener = page.opener()
            except Exception:  # noqa: BLE001
                opener = None
            if opener is not None and opener in owned:
                candidate = page
                break
        if candidate is None:
            break

        from .glass import GlassError, release_browser_tab
        from .session import acquire_managed_tab

        lease = acquire_managed_tab(state)
        try:
            bind_page(
                context,
                candidate,
                state,
                str(lease.get("tab_ref") or ""),
            )
        except Exception:
            try:
                release_browser_tab(str(lease.get("lease_id") or ""))
            except GlassError:
                pass
            state.tab_leases = [
                item
                for item in state.tab_leases
                if item.get("lease_id") != lease.get("lease_id")
            ]
            raise
        adopted.append(candidate)

    if adopted:
        pages = owned_pages(context, state)
        page = adopted[-1]
        tab_ref = page_lease_ref(context, page, state)
        activate_tab(state, tab_ref, pages.index(page))
    return adopted


_AUTH_PATH = re.compile(r"(?:^|[/_.-])(login|log-in|signin|sign-in|auth)(?:[/_.?-]|$)")


def _detect_auth_state(page: Page, state: SessionState) -> tuple[str, str, str]:
    """Conservatively detect a login wall and a subsequent recovery."""
    url = str(page.url or "")
    lower_url = url.lower()
    login_path = bool(_AUTH_PATH.search(lower_url))
    password_visible = False
    try:
        passwords = page.locator('input[type="password"]')
        password_visible = passwords.count() > 0 and passwords.first.is_visible()
    except Exception:  # noqa: BLE001
        pass
    if login_path or password_visible:
        reason = "login URL detected" if login_path else "password form detected"
        return "reauth_required", url, reason
    if state.auth_state in {"reauth_required", "recovering"} and lower_url.startswith(
        ("http://", "https://")
    ):
        return "authenticated", url, "login wall cleared"
    return "", "", ""


def _report_managed_page(state: SessionState, page: Page) -> None:
    if not state.managed_by_glass or not state.active_tab_ref:
        return
    lease = next(
        (
            item
            for item in state.tab_leases
            if item.get("tab_ref") == state.active_tab_ref
        ),
        None,
    )
    if lease is None:
        return
    try:
        title = page.title().strip()
    except Exception:  # noqa: BLE001
        title = ""
    url = str(page.url or "")
    auth_state, auth_url, auth_detail = _detect_auth_state(page, state)

    from .glass import GlassError, heartbeat_browser_tab

    try:
        runtime = heartbeat_browser_tab(
            str(lease.get("lease_id") or ""),
            title=title,
            url=url,
            auth_state=auth_state,
            auth_url=auth_url,
            auth_detail=auth_detail,
        )
    except GlassError:
        return
    from .session import _update_managed_runtime

    _update_managed_runtime(state, runtime)
    if state.auth_state == "reauth_required":
        from .output import warn

        # Authentication state is advisory. Never publish a viewer link or
        # force a sharing/login workflow from page detection; the Silicon may
        # choose when to invoke the explicit `share` command.
        warn("This site appears to require authentication again.")


def close_owned_pages(state: SessionState) -> None:
    """Best-effort close of leased pages, leaving other Silicons untouched."""
    if not state.managed_by_glass:
        return
    with sync_playwright() as p:
        try:
            browser = p.chromium.connect_over_cdp(state.websocket_url)
        except Exception:  # noqa: BLE001
            return
        try:
            contexts = browser.contexts
            if not contexts:
                return
            try:
                adopt_owned_popups(contexts[0], state)
            except Exception:  # noqa: BLE001
                pass
            for page in owned_pages(contexts[0], state):
                try:
                    page.close()
                except Exception:  # noqa: BLE001
                    pass
        finally:
            try:
                browser.close()
            except Exception:  # noqa: BLE001
                pass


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
        adopt_owned_popups(context, state)
        page = _active_page(context, state)
        try:
            yield Connection(browser=browser, context=context, page=page, state=state)
            adopt_owned_popups(context, state)
            page = _active_page(context, state)
            if state.managed_by_glass and state.active_tab_ref:
                state.refs_by_tab[state.active_tab_ref] = dict(state.refs)
            state.tabs = _tab_metadata(context, state)
            _report_managed_page(state, page)
            state.save()
        finally:
            try:
                browser.close()
            except Exception:  # noqa: BLE001
                pass
