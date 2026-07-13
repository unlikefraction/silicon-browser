"""Browserbase session lifecycle: create, reconnect, release.

A Silicon Browser "session" is a Browserbase cloud browser plus the local
:class:`~silicon_browser.state.SessionState` that remembers how to reach it.
"""

from __future__ import annotations

from datetime import datetime, timezone
from urllib.parse import unquote, urlparse

from .browserbase_client import BrowserbaseError, get_client
from .config import DEFAULT_DIMENSIONS, Options
from .output import warn
from .proxy import Location, parse_location
from .proxy_config import ResolvedProxy, resolve_for_session
from .state import SessionState
from .viewer import build_session_viewer_url

DEFAULT_SESSION_TIMEOUT_MS = 180 * 60 * 1000  # 180 minutes
MAX_SESSION_TIMEOUT_MS = 6 * 60 * 60 * 1000   # Browserbase max: 6 hours


class SessionError(Exception):
    """Raised for session lifecycle problems surfaced to the user."""


def _timeout_seconds(timeout_ms: int, warn_on_clamp: bool) -> int:
    requested = timeout_ms or DEFAULT_SESSION_TIMEOUT_MS
    if requested > MAX_SESSION_TIMEOUT_MS:
        if warn_on_clamp:
            warn("Requested timeout exceeds Browserbase's 360 min maximum; clamping to 360 min.")
        requested = MAX_SESSION_TIMEOUT_MS
    if requested < 60_000:
        if warn_on_clamp:
            warn("Requested timeout is below Browserbase's 1 min minimum; using 1 min.")
        requested = 60_000
    return requested // 1000


def _external_proxy(proxy_url: str) -> dict:
    """Convert a standard proxy URL into Browserbase's external proxy object."""
    parsed = urlparse(proxy_url)
    if not parsed.scheme or not parsed.hostname:
        raise SessionError(f"Invalid proxy URL: {proxy_url}")
    server = f"{parsed.scheme}://{parsed.hostname}"
    if parsed.port:
        server += f":{parsed.port}"
    out = {
        "type": "external",
        "server": server,
    }
    if parsed.username:
        out["username"] = unquote(parsed.username)
    if parsed.password:
        out["password"] = unquote(parsed.password)
    return out


def _profile_context_id(profile: str | None) -> str | None:
    """Return or create the Browserbase context id backing a local profile.

    On Glass-managed installs the team-assigned context (created through the
    Glass browser-profile setup flow) takes precedence over a locally-minted
    one, so silicons browse with the identity the operator signed in there.
    The adopted id is saved locally for offline reuse; the superseded local
    context is left untouched provider-side.
    """
    if not profile:
        return None

    from .profiles import (
        load_browserbase_context_id,
        save_browserbase_context_id,
    )
    from .proxy_config import assigned_browserbase_context_id

    context_id = load_browserbase_context_id(profile)
    assigned = assigned_browserbase_context_id()
    if assigned:
        if assigned != context_id:
            save_browserbase_context_id(profile, assigned)
        return assigned
    if context_id:
        return context_id

    context = get_client().create_context()
    context_id = str(context.get("id") or "").strip()
    if not context_id:
        raise SessionError("Browserbase did not return a context id for the profile.")
    save_browserbase_context_id(profile, context_id)
    return context_id


def _build_create_kwargs(
    opts: Options,
    timeout_ms: int,
    context_id: str | None,
) -> dict:
    browser_settings: dict = {
        "viewport": DEFAULT_DIMENSIONS,
        "recordSession": True,
        "logSession": True,
    }
    if opts.solve_captcha:
        browser_settings["solveCaptchas"] = True
    if context_id:
        browser_settings["context"] = {"id": context_id, "persist": True}

    payload: dict = {
        "timeout": _timeout_seconds(timeout_ms, warn_on_clamp=False),
        "keepAlive": True,
        "browserSettings": browser_settings,
    }
    if opts.proxy:
        payload["proxies"] = [_external_proxy(opts.proxy)]
    return payload


def _resolve_proxy(opts: Options, override: Location | None) -> ResolvedProxy | None:
    """Managed-proxy resolution for a new session; None if raw --proxy wins
    or no proxy is configured anywhere.

    Location is browser-profile based server-side; ``--location`` here is just a
    session-scoped override for the session being created (vpn-style).
    """
    if opts.proxy:
        return None  # explicit proxy URL is the ultimate escape hatch
    if override is None and opts.location:
        override = parse_location(opts.location)
    return resolve_for_session(override)


def _session_debug_url(session_id: str) -> str:
    try:
        debug = get_client().get_debug_urls(session_id)
    except Exception:  # noqa: BLE001
        return ""
    return str(
        debug.get("debuggerFullscreenUrl")
        or debug.get("debuggerUrl")
        or ""
    )


def create_session(
    opts: Options,
    timeout_ms: int | None = None,
    warn_on_clamp: bool = False,
    *,
    override_location: Location | None = None,
    context_override: dict | None = None,
    without_proxy: bool = False,
) -> SessionState:
    """Create a fresh Browserbase session and persist its state locally."""
    timeout_seconds = _timeout_seconds(
        timeout_ms or DEFAULT_SESSION_TIMEOUT_MS,
        warn_on_clamp=warn_on_clamp,
    )
    profile = None if opts.incognito else opts.profile
    context_id = _profile_context_id(profile)
    resolved = None if without_proxy else _resolve_proxy(opts, override_location)

    payload = _build_create_kwargs(opts, timeout_seconds * 1000, context_id)
    if without_proxy:
        payload.pop("proxies", None)
    elif resolved is not None:
        payload["proxies"] = [_external_proxy(resolved.proxy_url)]

    # Co-locate the session in the team's chosen Browserbase region (latency).
    from .proxy_config import load_region

    region = load_region()
    if region:
        payload["region"] = region

    if opts.user_agent:
        warn("Browserbase sessions do not support this CLI's --user-agent option; ignoring it.")

    session = get_client().create_session(payload)
    session_id = str(session.get("id") or "").strip()
    websocket_url = str(session.get("connectUrl") or "").strip()
    if not session_id or not websocket_url:
        raise SessionError("Browserbase did not return a usable session id/connect URL.")

    timeout_ms_actual = timeout_seconds * 1000
    debug_url = _session_debug_url(session_id)
    st = SessionState(
        name=opts.session,
        provider="browserbase",
        session_id=session_id,
        websocket_url=websocket_url,
        debug_url=debug_url,
        session_viewer_url=build_session_viewer_url(session_id),
        profile=profile,
        context_id=str(session.get("contextId") or context_id or ""),
        timeout_ms=timeout_ms_actual,
        created_at=str(session.get("createdAt") or datetime.now(timezone.utc).isoformat()),
        expires_at=str(session.get("expiresAt") or ""),
        active_tab=0,
        refs={},
        proxy_location=str(resolved.location) if resolved else "",
        proxy_source=(
            resolved.source
            if resolved
            else ("manual" if opts.proxy and not without_proxy else "")
        ),
        proxy_session_id=resolved.session_id if resolved else "",
    )
    st.save()
    from .glass import report_browser_session

    report_browser_session(st)
    return st


def get_live_state(name: str) -> SessionState | None:
    """Return the persisted state if its Browserbase session is still live."""
    st = SessionState.load(name)
    if st is None:
        return None
    if st.provider != "browserbase":
        SessionState.delete(name)
        return None
    try:
        remote = get_client().get_session(st.session_id)
    except BrowserbaseError as exc:
        if "404" in str(exc):
            SessionState.delete(name)
            return None
        return st
    except Exception:
        return st  # Network hiccup: assume usable, let CDP connect decide.
    status = str(remote.get("status") or "").upper()
    if status not in {"PENDING", "RUNNING"}:
        from .glass import complete_browser_session

        complete_browser_session(st, ended_at=str(remote.get("endedAt") or ""))
        SessionState.delete(name)
        return None
    if remote.get("connectUrl"):
        st.websocket_url = str(remote["connectUrl"])
    if remote.get("expiresAt"):
        st.expires_at = str(remote["expiresAt"])
    if remote.get("contextId"):
        st.context_id = str(remote["contextId"])
    st.save()
    return st


def ensure_session(opts: Options, timeout_ms: int | None = None) -> SessionState:
    """Return a live session for ``opts.session``, creating one if needed."""
    if not opts.incognito:
        existing = get_live_state(opts.session)
        if existing is not None:
            if timeout_ms is not None:
                warn(
                    f"Session '{opts.session}' is already live; its timeout was "
                    "fixed when it started. Close it or use another --session name "
                    "to apply a new timeout."
                )
            if opts.location and opts.location != existing.proxy_location:
                warn(
                    f"Session '{opts.session}' is already live; --location is "
                    "ignored. Use `silicon-browser proxy connect "
                    f"{opts.location}` to switch it."
                )
            return existing
    return create_session(opts, timeout_ms)


def swap_session_proxy(
    opts: Options, override_location: Location | None
) -> SessionState:
    """Move the current session to a different proxy, keeping Browserbase context."""
    old = get_live_state(opts.session)
    context_override = None
    if old is not None and old.context_id:
        context_override = {"browserbase_context_id": old.context_id}
        if old.profile:
            from .profiles import save_browserbase_context_id

            save_browserbase_context_id(old.profile, old.context_id)

    st = create_session(
        opts, override_location=override_location, context_override=context_override
    )
    if old is not None:
        try:
            get_client().release_session(old.session_id)
        except Exception:  # noqa: BLE001
            pass
        from .glass import complete_browser_session

        complete_browser_session(old)
    return st


def persist_profile_context(st: SessionState) -> None:
    """Remember the Browserbase context id backing a named local profile."""
    if st.profile and st.context_id:
        from .profiles import save_browserbase_context_id

        save_browserbase_context_id(st.profile, st.context_id)


def release_session(name: str) -> bool:
    """Release the Browserbase session for ``name`` and clear local state."""
    st = SessionState.load(name)
    if st is None:
        return False
    if st.provider != "browserbase":
        SessionState.delete(name)
        return True
    persist_profile_context(st)
    try:
        get_client().release_session(st.session_id)
    except Exception:
        pass
    from .glass import complete_browser_session

    complete_browser_session(st)
    SessionState.delete(name)
    return True
