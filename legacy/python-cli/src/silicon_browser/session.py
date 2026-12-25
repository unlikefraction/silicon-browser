"""Browserbase session lifecycle: create, reconnect, release.

A Silicon Browser "session" is a Browserbase cloud browser plus the local
:class:`~silicon_browser.state.SessionState` that remembers how to reach it.
"""

from __future__ import annotations

import time
from datetime import datetime, timezone
from uuid import uuid4
from urllib.parse import unquote, urlparse

from .browserbase_client import BrowserbaseError, get_client
from .config import DEFAULT_DIMENSIONS, Options
from .output import warn
from .proxy_config import ResolvedEgress, resolve_for_session
from .state import SessionState
from .viewer import build_session_viewer_url

DEFAULT_SESSION_TIMEOUT_MS = 180 * 60 * 1000  # 180 minutes
MAX_SESSION_TIMEOUT_MS = 6 * 60 * 60 * 1000   # Browserbase max: 6 hours
CONTEXT_SETTLE_SECONDS = 3.0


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
    """Return the assigned or locally named Browserbase context id.

    On Glass-managed installs the team-assigned context (created through the
    Glass browser-profile setup flow) takes precedence over a locally-minted
    one, so silicons browse with the identity the operator signed in there.
    This assignment is used even when no CLI ``--profile`` name was supplied.
    When a local name is present, the adopted id is also saved under that alias
    for offline reuse; the superseded local context is left untouched
    provider-side.
    """
    from .proxy_config import assigned_browserbase_context_id

    assigned = assigned_browserbase_context_id()
    if assigned:
        if profile:
            from .profiles import (
                load_browserbase_context_id,
                save_browserbase_context_id,
            )

            if assigned != load_browserbase_context_id(profile):
                save_browserbase_context_id(profile, assigned)
        return assigned

    if not profile:
        return None

    from .profiles import load_browserbase_context_id, save_browserbase_context_id

    context_id = load_browserbase_context_id(profile)
    if context_id:
        return context_id

    context = get_client().create_context()
    context_id = str(context.get("id") or "").strip()
    if not context_id:
        raise SessionError("Browserbase did not return a context id for the profile.")
    save_browserbase_context_id(profile, context_id)
    return context_id


def _context_override_id(context_override: dict | None) -> str | None:
    """Extract the provider context id carried across a session replacement."""
    if not context_override:
        return None
    context_id = str(
        context_override.get("browserbase_context_id")
        or context_override.get("context_id")
        or ""
    ).strip()
    return context_id or None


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


def _resolve_egress(opts: Options) -> ResolvedEgress | None:
    """Resolve Glass egress unless an explicit provider-neutral URL wins."""
    if opts.proxy:
        return None
    if opts.location:
        raise SessionError(
            "Geo-specific --location routing has been retired. Configure "
            "direct, Browserbase, or external egress in Glass, or pass --proxy URL."
        )
    return resolve_for_session()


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


def _glass_assignment_for(opts: Options):
    """Return the assigned Browserbase profile when Glass owns this browser.

    The live Glass fetch is intentional: if Glass is unavailable we must not
    start an independent writer against a context that may already have a
    canonical session.
    """
    if opts.incognito:
        return None
    from .proxy_config import is_glass_managed, load_config

    if not is_glass_managed():
        return None
    config = load_config()
    assigned = config.assigned
    if assigned is None or assigned.provider != "browserbase":
        return None
    return assigned


def _update_managed_runtime(st: SessionState, runtime: dict) -> None:
    """Apply the canonical runtime/lease response to local session state."""
    session_id = str(runtime.get("provider_session_id") or "").strip()
    websocket_url = str(runtime.get("connect_url") or "").strip()
    lease = runtime.get("lease") if isinstance(runtime.get("lease"), dict) else {}
    lease_id = str(lease.get("lease_id") or "").strip()
    tab_ref = str(lease.get("tab_ref") or "").strip()
    if not session_id or not websocket_url or not lease_id or not tab_ref:
        raise SessionError("Glass returned an incomplete canonical browser lease.")
    if st.session_id and st.session_id != session_id and st.tab_leases:
        raise SessionError(
            "Glass rolled this browser context to a new provider session while "
            "local tabs were still active; close and reopen the local session."
        )

    st.managed_by_glass = True
    st.registry_id = str(runtime.get("registry_id") or "")
    st.generation = int(runtime.get("generation") or 0)
    st.provider = str(runtime.get("provider") or "browserbase")
    st.session_id = session_id
    st.websocket_url = websocket_url
    st.debug_url = str(runtime.get("viewer_url") or st.debug_url)
    st.session_viewer_url = str(runtime.get("viewer_url") or st.session_viewer_url)
    st.context_id = str(runtime.get("provider_profile_id") or st.context_id)
    st.created_at = str(runtime.get("created_at") or st.created_at)
    st.expires_at = str(runtime.get("expires_at") or st.expires_at)

    auth = runtime.get("auth") if isinstance(runtime.get("auth"), dict) else {}
    st.auth_state = str(auth.get("state") or st.auth_state or "unknown")
    st.auth_url = str(auth.get("url") or "")
    st.auth_detail = str(auth.get("detail") or "")
    st.auth_checked_at = str(auth.get("checked_at") or "")

    normalized = {
        "lease_id": lease_id,
        "client_session_name": str(lease.get("client_session_name") or st.name),
        "client_tab_id": str(lease.get("client_tab_id") or ""),
        "tab_ref": tab_ref,
        "expires_at": str(lease.get("expires_at") or ""),
    }
    replaced = False
    for index, existing in enumerate(st.tab_leases):
        if existing.get("lease_id") == lease_id:
            # Target identity is learned locally after Playwright creates the
            # page; Glass heartbeat responses must not erase that binding.
            if existing.get("target_id"):
                normalized["target_id"] = str(existing["target_id"])
            st.tab_leases[index] = normalized
            replaced = True
            break
    if not replaced:
        st.tab_leases.append(normalized)
    if not st.active_tab_ref:
        st.active_tab_ref = tab_ref


def acquire_managed_tab(
    st: SessionState,
    *,
    client_tab_id: str | None = None,
) -> dict:
    """Acquire and attach one additional Glass-owned tab lease."""
    from .glass import GlassError, acquire_browser_tab

    try:
        runtime = acquire_browser_tab(st.name, client_tab_id or uuid4().hex)
    except GlassError as exc:
        raise SessionError(str(exc)) from exc
    _update_managed_runtime(st, runtime)
    st.save()
    return st.tab_leases[-1]


def _managed_state(opts: Options, assignment) -> SessionState:
    from .glass import GlassError, acquire_browser_tab

    try:
        runtime = acquire_browser_tab(opts.session, uuid4().hex)
    except GlassError as exc:
        raise SessionError(str(exc)) from exc
    st = SessionState(
        name=opts.session,
        session_id="",
        websocket_url="",
        profile=opts.profile or assignment.name or None,
        context_id=assignment.profile_id,
        active_tab=0,
        refs={},
        managed_by_glass=True,
    )
    _update_managed_runtime(st, runtime)
    st.save()
    return st


def refresh_managed_session(st: SessionState) -> SessionState | None:
    """Renew every owned tab lease and refresh the canonical connect URL."""
    from .glass import GlassError, heartbeat_browser_tab

    live_leases: list[dict] = []
    tab_by_ref = {str(tab.get("tab_ref") or ""): tab for tab in st.tabs}
    rollover_required = False
    for lease in st.tab_leases:
        lease_id = str(lease.get("lease_id") or "")
        if not lease_id:
            continue
        tab = tab_by_ref.get(str(lease.get("tab_ref") or ""), {})
        try:
            runtime = heartbeat_browser_tab(
                lease_id,
                title=str(tab.get("title") or ""),
                url=str(tab.get("url") or ""),
            )
        except GlassError as exc:
            if exc.status_code == 410:
                continue
            raise SessionError(
                "Glass could not renew this browser's tab leases; refusing to "
                "drive an uncoordinated shared context. " + str(exc)
            ) from exc
        _update_managed_runtime(st, runtime)
        refreshed = next(
            (
                item
                for item in st.tab_leases
                if item.get("lease_id") == lease_id
            ),
            lease,
        )
        live_leases.append(refreshed)
        rollover_required = rollover_required or bool(runtime.get("rollover_required"))

    st.tab_leases = live_leases
    live_refs = {str(lease.get("tab_ref") or "") for lease in live_leases}
    st.refs_by_tab = {
        key: value for key, value in st.refs_by_tab.items() if key in live_refs
    }
    if not live_leases:
        SessionState.delete(st.name)
        return None
    if st.active_tab_ref not in live_refs:
        st.active_tab_ref = str(live_leases[0].get("tab_ref") or "")
        st.active_tab = 0
        st.refs = dict(st.refs_by_tab.get(st.active_tab_ref, {}))
    if rollover_required:
        warn(
            "This shared browser session is nearing its provider limit. Glass "
            "will roll it over after all tab leases close."
        )
    st.save()
    return st


def create_session(
    opts: Options,
    timeout_ms: int | None = None,
    warn_on_clamp: bool = False,
    *,
    override_location: object | None = None,
    context_override: dict | None = None,
    without_proxy: bool = False,
) -> SessionState:
    """Create a fresh Browserbase session and persist its state locally."""
    assignment = _glass_assignment_for(opts)
    if assignment is not None:
        if opts.proxy or opts.location:
            warn(
                "Glass owns egress for the assigned browser context; this "
                "session's --proxy/--location override is ignored."
            )
        return _managed_state(opts, assignment)
    if override_location is not None:
        raise SessionError(
            "Geo-specific session overrides have been retired; use a generic "
            "--proxy URL or configure egress in Glass."
        )

    timeout_seconds = _timeout_seconds(
        timeout_ms or DEFAULT_SESSION_TIMEOUT_MS,
        warn_on_clamp=warn_on_clamp,
    )
    profile = None if opts.incognito else opts.profile
    context_id = _context_override_id(context_override) or _profile_context_id(profile)
    resolved = None if without_proxy else _resolve_egress(opts)

    payload = _build_create_kwargs(opts, timeout_seconds * 1000, context_id)
    if without_proxy:
        payload.pop("proxies", None)
    elif resolved is not None:
        if resolved.mode == "browserbase":
            payload["proxies"] = True
        elif resolved.mode == "external":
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
        proxy_location="",
        proxy_source=(
            resolved.mode
            if resolved
            else ("manual" if opts.proxy and not without_proxy else "")
        ),
        proxy_session_id="",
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
    if st.managed_by_glass:
        return refresh_managed_session(st)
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
        desired_context_id = _profile_context_id(opts.profile)
        existing = get_live_state(opts.session)
        if existing is not None:
            from .proxy_config import is_glass_managed

            glass_managed = is_glass_managed()
            if (
                existing.managed_by_glass
                and glass_managed
                and not desired_context_id
            ):
                warn(
                    f"Session '{opts.session}' no longer has an assigned Glass "
                    "browser context; releasing its managed tab leases."
                )
                release_session(opts.session)
                return create_session(opts, timeout_ms)
            if glass_managed and desired_context_id and not existing.managed_by_glass:
                warn(
                    f"Session '{opts.session}' predates the Glass browser registry; "
                    "releasing it before adopting the canonical shared session."
                )
                if not release_session(opts.session):
                    raise SessionError(
                        "Could not release the legacy browser session safely; "
                        "refusing to start a competing writer for its context."
                    )
                if CONTEXT_SETTLE_SECONDS > 0:
                    time.sleep(CONTEXT_SETTLE_SECONDS)
                return create_session(opts, timeout_ms)
            if desired_context_id and existing.context_id != desired_context_id:
                warn(
                    f"Session '{opts.session}' uses a different browser profile; "
                    "replacing it with the currently assigned context."
                )
                release_session(opts.session)
                return create_session(
                    opts,
                    timeout_ms,
                    context_override={"browserbase_context_id": desired_context_id},
                )
            if timeout_ms is not None:
                warn(
                    f"Session '{opts.session}' is already live; its timeout was "
                    "fixed when it started. Close it or use another --session name "
                    "to apply a new timeout."
                )
            return existing
        if desired_context_id:
            return create_session(
                opts,
                timeout_ms,
                context_override={"browserbase_context_id": desired_context_id},
            )
    return create_session(opts, timeout_ms)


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
    if st.managed_by_glass:
        from .browser import close_owned_pages
        from .glass import GlassError, release_browser_tab

        close_owned_pages(st)
        remaining: list[dict] = []
        tab_by_ref = {str(tab.get("tab_ref") or ""): tab for tab in st.tabs}
        for lease in st.tab_leases:
            tab = tab_by_ref.get(str(lease.get("tab_ref") or ""), {})
            try:
                release_browser_tab(
                    str(lease.get("lease_id") or ""),
                    title=str(tab.get("title") or ""),
                    url=str(tab.get("url") or ""),
                )
            except GlassError:
                remaining.append(lease)
        if remaining:
            st.tab_leases = remaining
            st.save()
            warn(
                "Glass could not release every managed browser tab. The local "
                "state was kept so close can be retried; stale leases also expire automatically."
            )
            return False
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
