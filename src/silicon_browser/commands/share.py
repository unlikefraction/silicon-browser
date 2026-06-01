"""Remote browser access link generator.

Generates a shareable live-view link to the session's Steel browser. The link's
lifetime is the Steel session timeout, so the expiry chosen here *is* enforced
server-side: when it elapses Steel tears the browser down and the link dies.
Default expiry is 60 minutes.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone

from ..config import Options
from ..output import console, info, success, warn
from ..session import create_session, get_live_state
from ..steel_client import get_client

DEFAULT_EXPIRY_MINUTES = 60


def _interactive_url(debug_url: str, interactive: bool) -> str:
    sep = "&" if "?" in debug_url else "?"
    if interactive:
        return f"{debug_url}{sep}interactive=true&showControls=true"
    return f"{debug_url}{sep}interactive=false"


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
        # Steel fixes a session's timeout at creation; we can't extend it here.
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

    link = _interactive_url(state.debug_url, interactive=not view_only)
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
