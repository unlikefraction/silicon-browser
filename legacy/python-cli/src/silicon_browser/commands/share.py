"""Remote browser access link generator."""

from __future__ import annotations

from datetime import datetime, timedelta, timezone

from ..browser import active_target_id, connect
from ..browserbase_client import get_client
from ..config import Options
from ..output import console, fail, info, success, warn
from ..session import create_session, get_live_state
from ..viewer import build_session_viewer_url

DEFAULT_EXPIRY_MINUTES = 120


def _interactive_url(debug_url: str, interactive: bool) -> str:
    sep = "&" if "?" in debug_url else "?"
    if interactive:
        return f"{debug_url}{sep}interactive=true&showControls=true"
    return f"{debug_url}{sep}interactive=false"


def _share_url(session_id: str, interactive: bool, target_id: str = "") -> str:
    return build_session_viewer_url(
        session_id,
        interactive=interactive,
        target_id=target_id,
    )


def _fmt_local(dt: datetime) -> str:
    return dt.astimezone().strftime("%Y-%m-%d %H:%M:%S %Z")


def _parse_dt(value: str) -> datetime | None:
    if not value:
        return None
    try:
        return datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None


def _debug_url(session_id: str, fallback: str = "") -> str:
    try:
        debug = get_client().get_debug_urls(session_id)
    except Exception:  # noqa: BLE001
        return fallback
    return str(
        debug.get("debuggerFullscreenUrl")
        or debug.get("debuggerUrl")
        or fallback
    )


def cmd_share(
    opts: Options,
    expiry_minutes: int | None,
    view_only: bool,
    new: bool,
) -> None:
    expiry = expiry_minutes if expiry_minutes is not None else DEFAULT_EXPIRY_MINUTES
    if expiry <= 0:
        warn("Expiry must be positive; using default 120 minutes.")
        expiry = DEFAULT_EXPIRY_MINUTES

    existing = None if new else get_live_state(opts.session)

    if existing is not None:
        state = existing
        if expiry_minutes is not None:
            warn(
                "Reusing the existing session; its timeout was fixed when it "
                "started. Use `--new` to create a fresh session with this expiry."
            )
        if not state.managed_by_glass:
            state.debug_url = _debug_url(state.session_id, state.debug_url)
            state.session_viewer_url = build_session_viewer_url(state.session_id)
        state.save()
        expires_at = _parse_dt(state.expires_at) or (
            datetime.now(timezone.utc)
            + timedelta(milliseconds=state.timeout_ms or expiry * 60_000)
        )
    elif new:
        state = create_session(
            opts, timeout_ms=expiry * 60 * 1000, warn_on_clamp=True
        )
        if not state.managed_by_glass:
            state.debug_url = _debug_url(state.session_id, state.debug_url)
            state.session_viewer_url = build_session_viewer_url(state.session_id)
        state.save()
        expires_at = _parse_dt(state.expires_at) or (
            datetime.now(timezone.utc)
            + timedelta(milliseconds=state.timeout_ms or expiry * 60_000)
        )
    else:
        fail(
            f"No active session named '{opts.session}' to share. "
            "Open a page first, or pass --new to create a fresh blank shared session."
        )

    target_id = active_target_id(state)
    if not target_id:
        # Migrate an already-running pre-target-id session before exposing it.
        with connect(state):
            pass
        target_id = active_target_id(state)
    link = _share_url(
        state.session_id,
        interactive=not view_only,
        target_id=target_id,
    )
    mode = "view-only" if view_only else "interactive (take control)"

    if state.managed_by_glass:
        warn(
            "This is a viewer for the canonical shared browser session and may "
            "include tabs leased to other Silicons using the same Context."
        )
    success("Remote browser access link generated")
    console.print()
    console.print(f"  [bold cyan]{link}[/bold cyan]")
    console.print()
    info(f"  mode:    {mode}")
    if view_only:
        info("  view-only is enforced by the Silicon Browser interface.")
    info(f"  expires: {_fmt_local(expires_at)}")
    info(f"  session: {opts.session} ({state.session_id})")
    if view_only:
        info("  [dim]recipient should be limited to watching if Browserbase honors interactive=false[/dim]")
    else:
        info("  [dim]anyone with this link can control the browser[/dim]")
