"""Navigation & lifecycle commands: open, close, install."""

from __future__ import annotations

import os

import typer

from ..browser import connect
from ..browserbase_client import get_client
from ..config import Options, SILICON_BROWSER_API_KEY_ENV, get_api_key, save_api_key
from ..output import fail, info, success, warn
from ..proxy import is_proxy_tunnel_failure
from ..session import create_session, ensure_session, release_session
from ..state import SessionState


def _normalize_url(url: str) -> str:
    if "://" not in url and not url.startswith("about:"):
        return "https://" + url
    return url


def _navigate(state: SessionState, target: str) -> tuple[str, str]:
    """Navigate one session and return its title and final URL."""
    with connect(state) as conn:
        conn.page.goto(target, wait_until="domcontentloaded")
        return conn.page.title(), conn.page.url


def cmd_open(opts: Options, url: str, timeout_minutes: int | None = None) -> None:
    target = _normalize_url(url)
    timeout_ms = timeout_minutes * 60 * 1000 if timeout_minutes is not None else None
    try:
        state = ensure_session(opts, timeout_ms=timeout_ms)
    except Exception as exc:
        if not is_proxy_tunnel_failure(exc):
            raise
        warn(
            "Proxy tunnel failed while starting the browser; opening without "
            "a proxy. The replacement session will use its direct IP."
        )
        state = create_session(opts, timeout_ms=timeout_ms, without_proxy=True)
    try:
        title, final_url = _navigate(state, target)
    except Exception as exc:
        has_proxy = bool(state.proxy_location or state.proxy_source == "manual")
        if not has_proxy or not is_proxy_tunnel_failure(exc):
            raise
        warn(
            "Proxy tunnel failed; opening without a proxy. "
            "The replacement session will use its direct IP."
        )
        fallback_timeout_ms = state.timeout_ms or timeout_ms
        release_session(opts.session)
        state = create_session(
            opts,
            timeout_ms=fallback_timeout_ms,
            without_proxy=True,
        )
        title, final_url = _navigate(state, target)
    success(f"Opened [bold]{final_url}[/bold]")
    from ..glass import report_browser_session

    report_browser_session(state, initial_url=target, final_url=final_url, title=title)
    if title:
        info(f"  title: {title}")
    info(f"  session: {opts.session}")


def cmd_close(opts: Options) -> None:
    released = release_session(opts.session)
    if released:
        success(f"Closed session '{opts.session}'.")
    else:
        warn(f"No active session named '{opts.session}'.")


def cmd_login(opts: Options, key: str | None) -> None:
    """Prompt for a provider API key, save it persistently, and verify it."""
    if not key:
        key = typer.prompt("Provider API key", hide_input=True).strip()
    else:
        key = key.strip()
    if not key:
        fail("No API key entered.")
        return

    info("Verifying key…")
    try:
        os.environ[SILICON_BROWSER_API_KEY_ENV] = key  # make it visible for verification
        get_client.cache_clear()             # rebuild client against this key
        get_client().list_sessions()
    except Exception as exc:  # noqa: BLE001
        fail(f"That key didn't work: {exc}")
        return

    path = save_api_key(key)  # only persist a key we know works
    success("API key saved and verified.")
    info(f"  stored in: {path}")
    info(f"  key: …{key[-6:]}")
    info("You're ready: `silicon-browser open example.com`")


def cmd_install(opts: Options) -> None:
    """No local Chrome to download; verify connectivity and credentials."""
    try:
        key = get_api_key()
    except Exception as exc:  # ConfigError
        fail(str(exc))
        return
    info("Verifying credentials…")
    try:
        client = get_client()
        # A cheap authenticated call to confirm the key works.
        client.list_sessions()
    except Exception as exc:  # noqa: BLE001
        fail(f"Could not authenticate: {exc}")
        return
    success("Provider is reachable and your API key works.")
    info(f"  key: …{key[-6:]}")
    info("You're ready: `silicon-browser open example.com`")
