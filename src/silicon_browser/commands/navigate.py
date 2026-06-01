"""Navigation & lifecycle commands: open, close, install."""

from __future__ import annotations

import os

import typer

from ..config import Options, STEEL_API_KEY_ENV, get_api_key, save_api_key
from ..output import fail, info, success, warn
from ..session import release_session
from ..steel_client import get_client
from ._common import page_for


def _normalize_url(url: str) -> str:
    if "://" not in url and not url.startswith("about:"):
        return "https://" + url
    return url


def cmd_open(opts: Options, url: str) -> None:
    target = _normalize_url(url)
    with page_for(opts, create=True) as conn:
        conn.page.goto(target, wait_until="domcontentloaded")
        title = conn.page.title()
        final_url = conn.page.url
    success(f"Opened [bold]{final_url}[/bold]")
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
    """Prompt for a Steel API key, save it persistently, and verify it."""
    if not key:
        key = typer.prompt("Steel API key", hide_input=True).strip()
    else:
        key = key.strip()
    if not key:
        fail("No API key entered.")
        return

    info("Verifying key with Steel…")
    try:
        os.environ[STEEL_API_KEY_ENV] = key  # make it visible for verification
        get_client.cache_clear()             # rebuild client against this key
        get_client().sessions.list()
    except Exception as exc:  # noqa: BLE001
        fail(f"That key didn't work: {exc}")
        return

    path = save_api_key(key)  # only persist a key we know works
    success("Steel API key saved and verified.")
    info(f"  stored in: {path}")
    info(f"  key: …{key[-6:]}")
    info("You're ready: `silicon-browser open example.com`")


def cmd_install(opts: Options) -> None:
    """No Chrome to download with Steel — verify connectivity & credentials."""
    try:
        key = get_api_key()
    except Exception as exc:  # ConfigError
        fail(str(exc))
        return
    info("Verifying Steel credentials…")
    try:
        client = get_client()
        # A cheap authenticated call to confirm the key works.
        client.sessions.list()
    except Exception as exc:  # noqa: BLE001
        fail(f"Could not authenticate with Steel: {exc}")
        return
    success("Steel is reachable and your API key works.")
    info(f"  key: …{key[-6:]}")
    info("You're ready: `silicon-browser open example.com`")
