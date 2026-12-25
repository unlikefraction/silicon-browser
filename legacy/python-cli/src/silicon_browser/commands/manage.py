"""Auxiliary commands: status, sessions list, profile management."""

from __future__ import annotations

from datetime import datetime

from ..browserbase_client import get_client
from ..config import Options
from ..output import console, fail, info, success, warn
from ..profiles import delete_profile, list_profiles, save_browserbase_context_id
from .proxy import describe_session_proxy
from ..session import get_live_state
from ..state import SessionState


def _fmt_local(dt: datetime) -> str:
    return dt.astimezone().strftime("%Y-%m-%d %H:%M:%S %Z")


def cmd_status(opts: Options) -> None:
    state = get_live_state(opts.session)
    if state is None:
        info(f"No session named '{opts.session}'.")
        return
    info(f"[bold]Session:[/bold] {opts.session}  ([dim]{state.session_id}[/dim])")
    if state.profile:
        info(f"  profile: {state.profile}")
    if state.context_id:
        info(f"  context: {state.context_id}")
    if state.managed_by_glass:
        info(f"  status:  canonical generation {state.generation}")
        info(f"  registry: {state.registry_id}")
        info(f"  tab leases: {len(state.tab_leases)}")
        if state.auth_state == "reauth_required":
            warn(f"  auth: reauthentication required at {state.auth_url or 'current page'}")
        else:
            info(f"  auth: {state.auth_state}")
        expires = state.expires_at
    else:
        try:
            remote = get_client().get_session(state.session_id)
            info(f"  status:  {remote.get('status', '-')}")
            expires = str(remote.get("expiresAt") or state.expires_at or "")
            if remote.get("proxyBytes") is not None:
                info(f"  proxy bytes: {remote.get('proxyBytes')}")
        except Exception as exc:  # noqa: BLE001
            expires = state.expires_at
            warn(f"Could not reach Browserbase for live details: {exc}")
    if expires:
        try:
            expires_at = datetime.fromisoformat(expires.replace("Z", "+00:00"))
            info(f"  expires: {_fmt_local(expires_at)}")
        except ValueError:
            info(f"  expires: {expires}")
    info(f"  egress:  {describe_session_proxy(state, opts.session).split(': ', 1)[1]}")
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
    """Save the current session's Browserbase context id as a named profile."""
    state = get_live_state(opts.session)
    if state is None:
        fail(f"No active session named '{opts.session}' to save from.")
        return
    if not state.context_id:
        fail(
            "This session is not backed by a Browserbase context. Start a session "
            "with `--profile <name>` so Browserbase can persist identity."
        )
        return
    save_browserbase_context_id(name, state.context_id)
    success(f"Saved profile '{name}' from session '{opts.session}'.")


def cmd_profile_delete(opts: Options, name: str) -> None:
    if delete_profile(name):
        success(f"Deleted profile '{name}'.")
    else:
        warn(f"No profile named '{name}'.")
