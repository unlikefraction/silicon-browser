"""Remote browser access link generator."""

from __future__ import annotations

import os
import re
from datetime import datetime, timedelta, timezone
from urllib.parse import quote, urlsplit

from ..config import Options
from ..output import console, info, success, warn
from ..session import create_session, get_live_state
from ..steel_client import get_client

DEFAULT_EXPIRY_MINUTES = 60
DEFAULT_VIEWER_BASE_URL = "https://browser.teamofsilicons.com"
VIEWER_BASE_URL_ENV = "SILICON_BROWSER_VIEWER_BASE_URL"
_SESSION_RE = re.compile(r"/sessions/([^/?#]+)")


def _interactive_url(debug_url: str, interactive: bool) -> str:
    sep = "&" if "?" in debug_url else "?"
    if interactive:
        return f"{debug_url}{sep}interactive=true&showControls=true"
    return f"{debug_url}{sep}interactive=false"


def _branded_url(debug_url: str) -> str | None:
    try:
        parts = urlsplit(debug_url)
    except Exception:
        return None
    host = (parts.hostname or "").lower()
    if not (host == "steel.dev" or host.endswith(".steel.dev")):
        return None
    match = _SESSION_RE.search(parts.path or "")
    if not match:
        return None
    base = (os.environ.get(VIEWER_BASE_URL_ENV) or DEFAULT_VIEWER_BASE_URL).rstrip("/")
    return f"{base}/s/{quote(match.group(1), safe='')}"


def _share_url(debug_url: str, interactive: bool) -> str:
    branded = _branded_url(debug_url)
    if branded:
        return branded if interactive else f"{branded}?interactive=false"
    return _interactive_url(debug_url, interactive)


def _fmt_local(dt: datetime) -> str:
    return dt.astimezone().strftime("%Y-%m-%d %H:%M:%S %Z")


def cmd_share(
    opts: Options,
    expiry_minutes: int | None,
    view_only: bool,
    new: bool,
) -> None:
    expiry = expiry_minutes if expiry_minutes is not None else DEFAULT_EXPIRY_MINUTES
    if expiry <= 0:
        warn("Expiry must be positive; using default 60 minutes.")
        expiry = DEFAULT_EXPIRY_MINUTES

    existing = None if new else get_live_state(opts.session)

    if existing is not None:
        state = existing
        # The provider fixes a session's timeout at creation; we can't extend it here.
        if expiry_minutes is not None:
            warn(
                "Reusing the existing session — its expiry was fixed when it "
                "started. Use `--new` to create a fresh session with this expiry."
            )
        # Derive the true expiry from the server's record.
        try:
            remote = get_client().sessions.retrieve(state.session_id)
            expires_at = remote.created_at + timedelta(milliseconds=remote.timeout)
        except Exception:  # noqa: BLE001
            expires_at = datetime.now(timezone.utc) + timedelta(
                milliseconds=state.timeout_ms or expiry * 60_000
            )
    else:
        state = create_session(
            opts, timeout_ms=expiry * 60 * 1000, warn_on_clamp=True
        )
        # state.timeout_ms reflects the actual (possibly clamped) lifetime.
        expires_at = datetime.now(timezone.utc) + timedelta(
            milliseconds=state.timeout_ms or expiry * 60_000
        )

    link = _share_url(state.debug_url, interactive=not view_only)
    mode = "view-only" if view_only else "interactive (take control)"

    success("Remote browser access link generated")
    console.print()
    console.print(f"  [bold cyan]{link}[/bold cyan]")
    console.print()
    info(f"  mode:    {mode}")
    info(f"  expires: {_fmt_local(expires_at)}")
    info(f"  session: {opts.session} ({state.session_id})")
    if view_only:
        info("  [dim]recipient can watch but not control the browser[/dim]")
    else:
        info("  [dim]anyone with this link can control the browser[/dim]")
