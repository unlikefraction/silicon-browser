"""Provider-neutral browser egress status commands."""

from __future__ import annotations

from ..config import Options
from ..glass import GlassError
from ..output import fail, info, warn
from ..proxy_config import is_glass_managed, load_cached_config, load_config
from ..state import SessionState


def describe_session_proxy(st: SessionState | None, session_name: str) -> str:
    """Human-readable, secret-free summary of a session's active egress."""
    if st is None:
        return f"session '{session_name}': [dim]not running[/dim]"
    if st.managed_by_glass:
        return f"session '{session_name}': Glass-managed canonical egress"
    if st.proxy_source == "manual":
        return f"session '{session_name}': external --proxy URL ([dim]value not stored[/dim])"
    if st.proxy_source == "browserbase":
        return f"session '{session_name}': Browserbase egress"
    if st.proxy_source == "external":
        return f"session '{session_name}': external Glass egress ([dim]URL not stored[/dim])"
    return f"session '{session_name}': direct"


def cmd_proxy_current(opts: Options) -> None:
    """Show the current session's provider-neutral egress."""
    info(describe_session_proxy(SessionState.load(opts.session), opts.session))


def cmd_proxy_status(opts: Options) -> None:
    """Show configured egress, assigned context, and current session usage."""
    try:
        config = load_config()
        stale = False
    except GlassError as exc:
        warn(f"Glass unreachable ({exc}); showing last-known secret-free config.")
        cached = load_cached_config()
        if cached is None:
            fail("No cached browser-egress config is available.")
            return
        config, stale = cached, True

    source = "Glass" if is_glass_managed() else "local config"
    info(f"[bold]Browser egress[/bold] ({source}{', cached' if stale else ''})")
    configured = "configured" if config.egress.configured else "[yellow]missing URL[/yellow]"
    info(f"  mode: {config.egress.mode} ({configured})")
    info(f"  region: {config.region or '[dim]provider default[/dim]'}")
    if config.assigned is not None:
        label = config.assigned.name or config.assigned.profile_id
        info(
            f"  assigned context: {label} "
            f"[dim]({config.assigned.provider}:{config.assigned.profile_id})[/dim]"
        )
    else:
        info("  assigned context: [dim]none[/dim]")
    info("  " + describe_session_proxy(SessionState.load(opts.session), opts.session))
