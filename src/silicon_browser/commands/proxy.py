"""Proxy commands: vpn-style connect/disconnect, status, and location setting.

Locations are browser-profile based (managed centrally in Glass). These
commands let a silicon read its resolved proxy, do a session-scoped location
hop, set the location of its assigned browser profile, or set the team default.
"""

from __future__ import annotations

from ..config import Options
from ..glass import GlassError
from ..output import fail, info, success, warn
from ..proxy import ProxyError, parse_location
from ..proxy_config import (
    clear_assigned_profile_location,
    credentials_available,
    is_glass_managed,
    load_cached_config,
    load_config,
    set_assigned_profile_location,
    set_default_location,
)
from ..session import swap_session_proxy
from ..state import SessionState


def describe_session_proxy(st: SessionState | None, session_name: str) -> str:
    """Human-readable, secret-free summary of a session's active proxy."""
    if st is None:
        return f"session '{session_name}': [dim]not running[/dim]"
    if st.proxy_location:
        source = st.proxy_source or "managed"
        suffix = f", ip:{st.proxy_session_id}" if st.proxy_session_id else ""
        return f"session '{session_name}': {st.proxy_location} ([dim]{source}{suffix}[/dim])"
    if st.proxy_source == "manual":
        return f"session '{session_name}': manual --proxy URL ([dim]value not stored[/dim])"
    return f"session '{session_name}': [dim]no proxy[/dim]"


def cmd_proxy_connect(opts: Options, location_spec: str, any_city: bool = False) -> None:
    """Route the current session through a location (this session only)."""
    try:
        location = parse_location(location_spec, allow_unknown_city=any_city)
        had_session = SessionState.load(opts.session) is not None
        st = swap_session_proxy(opts, location)
    except (ProxyError, GlassError) as exc:
        fail(str(exc))
        return
    verb = "moved to" if had_session else "started via"
    success(
        f"Session '{opts.session}' {verb} [bold]{location}[/bold] "
        "(this session only; the profile/default are unchanged)."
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


def cmd_proxy_current(opts: Options) -> None:
    """Show what proxy the current session is using."""
    info(describe_session_proxy(SessionState.load(opts.session), opts.session))


def cmd_proxy_set_location(opts: Options, location_spec: str | None, clear: bool, any_city: bool = False) -> None:
    """Set the location of this silicon's assigned browser profile.

    The location follows the profile, so it applies to every silicon that
    shares it.
    """
    if clear:
        try:
            clear_assigned_profile_location()
        except (ProxyError, GlassError) as exc:
            fail(str(exc))
            return
        success("Cleared the assigned profile's location; its silicons fall back to the default.")
        return
    if not location_spec:
        fail("Give a location (e.g. `proxy set-location in-mumbai`) or --clear.")
        return
    try:
        location = parse_location(location_spec, allow_unknown_city=any_city)
        entry = set_assigned_profile_location(location)
    except (ProxyError, GlassError) as exc:
        fail(str(exc))
        return
    label = entry.name or entry.profile_id
    success(
        f"Browser profile '{label}' set to [bold]{location}[/bold] "
        f"(sticky IP [dim]{entry.session_id}[/dim]). Applies to every silicon "
        "assigned this profile, on its next session."
    )


def cmd_proxy_set_default(opts: Options, location_spec: str | None, clear: bool, any_city: bool = False) -> None:
    """Permanently set (or clear) the team default proxy location."""
    if clear:
        try:
            set_default_location(None)
        except GlassError as exc:
            fail(str(exc))
            return
        success("Default proxy location cleared; profile-less sessions run unproxied.")
        return
    if not location_spec:
        fail("Give a location (e.g. `proxy set-default us-ny-newyork`) or --clear.")
        return
    try:
        location = parse_location(location_spec, allow_unknown_city=any_city)
        set_default_location(location)
    except (ProxyError, GlassError) as exc:
        fail(str(exc))
        return
    scope = "Glass (team-wide)" if is_glass_managed() else "local config"
    success(
        f"Default proxy location set to [bold]{location}[/bold] (saved to {scope}). "
        "Applies to profile-less sessions; live ones keep their proxy until closed."
    )


def cmd_proxy_locations(opts: Options, country: str | None) -> None:
    """List valid location tokens (countries, or one country's cities)."""
    from .. import locations as loc

    if country:
        code = country.strip().lower()
        if not loc.is_country(code):
            fail(f"'{code}' is not a known country. Run `proxy locations` for the list.")
            return
        cities = loc.known_cities(code)
        info(f"[bold]{loc.country_name(code)}[/bold] ({code})")
        if cities:
            info(f"  country-wide: [cyan]{code}[/cyan]")
            for c in cities:
                info(f"  [cyan]{code}-{c}[/cyan]")
        else:
            info(f"  [cyan]{code}[/cyan]  [dim](no cities listed; country-wide only)[/dim]")
        return
    info("[bold]Countries[/bold] (use `proxy locations <code>` for a country's cities):")
    for code in sorted(loc.GEO_COUNTRIES):
        ncity = len(loc.known_cities(code))
        suffix = f"  [dim]{ncity} cities[/dim]" if ncity else ""
        info(f"  [cyan]{code}[/cyan]  {loc.country_name(code)}{suffix}")


def cmd_proxy_status(opts: Options) -> None:
    """Show the resolved proxy and what the current session is using."""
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
    if config.assigned is not None:
        a = config.assigned
        label = a.name or a.profile_id
        if a.location is not None:
            info(f"  assigned profile '{label}': {a.location}  [dim]ip:{a.session_id}[/dim]")
        else:
            info(f"  assigned profile '{label}': [dim]no location (uses default)[/dim]")
    else:
        info("  assigned profile: [dim]none[/dim]")
    info(
        "  credentials: "
        + ("configured" if credentials_available() else "[yellow]missing[/yellow]")
    )

    st = SessionState.load(opts.session)
    info("  " + describe_session_proxy(SessionState.load(opts.session), opts.session))
