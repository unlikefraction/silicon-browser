"""Auxiliary commands: status, sessions list, profile management."""

from __future__ import annotations

from datetime import datetime, timedelta, timezone

from ..config import Options
from ..output import console, fail, info, success, warn
from ..profiles import delete_profile, list_profiles, normalize_context, save_context
from ..session import get_live_state
from ..state import SessionState
from ..steel_client import get_client


def _fmt_local(dt: datetime) -> str:
    return dt.astimezone().strftime("%Y-%m-%d %H:%M:%S %Z")


def cmd_status(opts: Options) -> None:
    state = SessionState.load(opts.session)
    if state is None:
        info(f"No session named '{opts.session}'.")
        return
    info(f"[bold]Session:[/bold] {opts.session}  ([dim]{state.session_id}[/dim])")
    if state.profile:
        info(f"  profile: {state.profile}")
    try:
        remote = get_client().sessions.retrieve(state.session_id)
        expires_at = remote.created_at + timedelta(milliseconds=remote.timeout)
        info(f"  status:  {remote.status}")
        info(f"  expires: {_fmt_local(expires_at)}")
        info(f"  credits: {remote.credits_used}")
    except Exception as exc:  # noqa: BLE001
        warn(f"Could not reach Steel for live details: {exc}")
    info(f"  viewer:  {state.session_viewer_url}")


def cmd_sessions_list(opts: Options) -> None:
    names = SessionState.list_names()
    if not names:
        info("No local sessions.")
        return
    for name in names:
        st = SessionState.load(name)
        if st is None:
            continue
        live = get_live_state(name) is not None
        dot = "[green]●[/green]" if live else "[red]○[/red]"
        console.print(f"{dot} [bold]{name}[/bold]  [dim]{st.session_id}[/dim]")


def cmd_profile_list(opts: Options) -> None:
    profiles = list_profiles()
    if not profiles:
        info("No saved profiles.")
        return
    for p in profiles:
        console.print(f"  {p}")


def cmd_profile_save(opts: Options, name: str) -> None:
    """Capture the current session's context into a named profile."""
    state = get_live_state(opts.session)
    if state is None:
        fail(f"No active session named '{opts.session}' to save from.")
        return
    try:
        ctx = get_client().sessions.context(state.session_id)
    except Exception as exc:  # noqa: BLE001
        fail(f"Could not fetch session context: {exc}")
        return
    save_context(name, normalize_context(ctx.model_dump(exclude_none=True)))
    success(f"Saved profile '{name}' from session '{opts.session}'.")


def cmd_profile_delete(opts: Options, name: str) -> None:
    if delete_profile(name):
        success(f"Deleted profile '{name}'.")
    else:
        warn(f"No profile named '{name}'.")
