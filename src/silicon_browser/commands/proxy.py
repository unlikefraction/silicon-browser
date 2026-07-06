"""Proxy commands: vpn-style connect/disconnect, status, default, and migration."""

from __future__ import annotations

from ..config import Options
from ..glass import GlassError
from ..output import console, fail, info, success, warn
from ..profiles import delete_profile, list_profiles
from ..proxy import Location, ProxyError, parse_location
from ..proxy_config import (
    clear_profile_location,
    credentials_available,
    is_glass_managed,
    load_cached_config,
    load_config,
    set_default_location,
    set_profile_location,
)
from ..session import get_live_state, swap_session_proxy
from ..state import SessionState


def cmd_proxy_connect(opts: Options, location_spec: str) -> None:
    """Route the current session through a location (this session only)."""
    try:
        location = parse_location(location_spec)
        had_session = SessionState.load(opts.session) is not None
        st = swap_session_proxy(opts, location)
    except (ProxyError, GlassError) as exc:
        fail(str(exc))
        return
    verb = "moved to" if had_session else "started via"
    success(
        f"Session '{opts.session}' {verb} [bold]{location}[/bold] "
        "(sticky IP for this session; profiles/default are unchanged)."
    )
    info(f"  viewer: {st.session_viewer_url}")


def cmd_proxy_disconnect(opts: Options) -> None:
    """Drop the session's location override, back to profile/default routing."""
    st = SessionState.load(opts.session)
    if st is None:
        info(f"No session named '{opts.session}'; nothing to disconnect.")
        return
    if st.proxy_source != "override":
        info(
            f"Session '{opts.session}' has no location override "
            f"(proxy source: {st.proxy_source or 'none'})."
        )
        return
    try:
        new = swap_session_proxy(opts, None)
    except (ProxyError, GlassError) as exc:
        fail(str(exc))
        return
    if new.proxy_location:
        success(f"Override dropped; back to {new.proxy_location} ({new.proxy_source}).")
    else:
        success("Override dropped; session now runs without a proxy.")


def cmd_proxy_set_default(opts: Options, location_spec: str | None, clear: bool) -> None:
    """Permanently set (or clear) the browser default proxy location."""
    if clear:
        try:
            set_default_location(None)
        except GlassError as exc:
            fail(str(exc))
            return
        success("Default proxy location cleared; new sessions run unproxied.")
        return
    if not location_spec:
        fail("Give a location (e.g. `proxy set-default us-ny-newyork`) or --clear.")
        return
    try:
        location = parse_location(location_spec)
        set_default_location(location)
    except (ProxyError, GlassError) as exc:
        fail(str(exc))
        return
    scope = "Glass" if is_glass_managed() else "local config"
    success(
        f"Default proxy location set to [bold]{location}[/bold] (saved to {scope}). "
        "Applies to new sessions; live ones keep their proxy until closed."
    )


def cmd_proxy_status(opts: Options) -> None:
    """Show configured locations and what the current session is using."""
    try:
        config = load_config()
        stale = False
    except GlassError as exc:
        warn(f"Glass unreachable ({exc}); showing last-known config.")
        cached = load_cached_config()
        if cached is None:
            fail("No cached proxy config available.")
            return
        config, stale = cached, True

    source = "Glass" if is_glass_managed() else "local config"
    info(f"[bold]Proxy config[/bold] ({source}{', cached' if stale else ''})")
    info(f"  default: {config.default or '[dim]none[/dim]'}")
    if config.profiles:
        for name, entry in sorted(config.profiles.items()):
            info(f"  profile {name}: {entry.location}  [dim]ip:{entry.session_id}[/dim]")
    else:
        info("  profiles: [dim]none pinned[/dim]")
    info(
        "  credentials: "
        + ("configured" if credentials_available() else "[yellow]missing[/yellow]")
    )

    st = SessionState.load(opts.session)
    if st is None:
        info(f"  session '{opts.session}': [dim]not running[/dim]")
    elif st.proxy_location:
        info(
            f"  session '{opts.session}': {st.proxy_location} "
            f"([dim]{st.proxy_source}, ip:{st.proxy_session_id}[/dim])"
        )
    elif st.proxy_source == "manual":
        info(f"  session '{opts.session}': manual --proxy URL")
    else:
        info(f"  session '{opts.session}': [dim]no proxy[/dim]")


def _live_profile_usage() -> dict[str, str]:
    """Map each profile name -> a live session that is currently using it."""
    usage: dict[str, str] = {}
    for sess_name in SessionState.list_names():
        st = get_live_state(sess_name)
        if st is not None and st.profile:
            usage.setdefault(st.profile, sess_name)
    return usage


def cmd_profile_migrate(opts: Options, location_spec: str | None, apply: bool) -> None:
    """Migrate pre-proxy profiles: pin the ones backing a live session to a
    location (moving the live session onto the proxy), and delete the rest.

    A profile counts as "in use" only if a currently-live session references
    it. Everything else is treated as abandoned and cleared, locally and in
    Glass. Dry-run by default; pass ``apply=True`` to perform it.
    """
    usage = _live_profile_usage()
    profiles = list_profiles()
    used = [p for p in profiles if p in usage]
    unused = [p for p in profiles if p not in usage]

    # Where to pin migrated profiles: explicit --location, else the default.
    location: Location | None = None
    try:
        config = load_config()
    except GlassError as exc:
        fail(f"Cannot read proxy config: {exc}")
        return
    if location_spec:
        try:
            location = parse_location(location_spec)
        except ProxyError as exc:
            fail(str(exc))
            return
    else:
        location = config.default
    if used and location is None:
        fail(
            "Profiles are in use but no target location was given and no default "
            "is set. Pass a location (e.g. `profile migrate in-mumbai`) or set a "
            "default first."
        )
        return

    # ---- plan ----
    info(f"[bold]Profile migration plan[/bold] ({'APPLY' if apply else 'dry run'})")
    if used:
        info(f"  migrate → [bold]{location}[/bold]:")
        for p in used:
            already = " [dim](already pinned)[/dim]" if p in config.profiles else ""
            info(f"    • {p}  [dim](live session '{usage[p]}')[/dim]{already}")
    else:
        info("  migrate: [dim]none — no profile backs a live session[/dim]")
    if unused:
        info("  delete (unused):")
        for p in unused:
            info(f"    • {p}")
    else:
        info("  delete: [dim]none[/dim]")

    if not apply:
        info("\nDry run. Re-run with --apply to perform this.")
        return

    console.print()
    # ---- migrate used profiles ----
    for p in used:
        try:
            if p not in config.profiles:
                set_profile_location(p, location)  # type: ignore[arg-type]
            sess_name = usage[p]
            live = get_live_state(sess_name)
            if live is not None and not live.proxy_location:
                swap_session_proxy(Options(session=sess_name, profile=p), None)
                success(f"Migrated '{p}': session '{sess_name}' now routes via {location}.")
            else:
                success(f"Pinned '{p}' to {location} (session already proxied).")
        except (ProxyError, GlassError) as exc:
            warn(f"Skipped '{p}': {exc}")

    # ---- clear unused profiles ----
    for p in unused:
        delete_profile(p)
        try:
            clear_profile_location(p)
        except GlassError:
            pass  # local delete already done; Glass row is orphaned at worst
        info(f"Cleared unused profile '{p}'.")

    success(f"Migration complete: {len(used)} migrated, {len(unused)} cleared.")


def cmd_profile_set_location(opts: Options, name: str, location_spec: str | None, clear: bool) -> None:
    """Pin (or unpin) a profile's permanent proxy location."""
    if clear:
        try:
            clear_profile_location(name)
        except GlassError as exc:
            fail(str(exc))
            return
        success(f"Profile '{name}' unpinned; its sessions fall back to the default location.")
        return
    if not location_spec:
        fail("Give a location (e.g. `profile set-location work us-ny`) or --clear.")
        return
    try:
        location = parse_location(location_spec)
        entry = set_profile_location(name, location)
    except (ProxyError, GlassError) as exc:
        fail(str(exc))
        return
    success(
        f"Profile '{name}' pinned to [bold]{location}[/bold] "
        f"(new sticky exit IP [dim]{entry.session_id}[/dim]). "
        "Takes effect on the profile's next session."
    )