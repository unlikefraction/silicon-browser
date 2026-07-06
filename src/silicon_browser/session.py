"""Steel session lifecycle: create, reconnect, release.

A Silicon Browser "session" is a Steel cloud browser plus the local
:class:`~silicon_browser.state.SessionState` that remembers how to reach it.
"""

from __future__ import annotations

import re

from .config import DEFAULT_DIMENSIONS, Options
from .output import warn
from .proxy import Location, parse_location
from .proxy_config import ResolvedProxy, resolve_for_session
from .state import SessionState
from .steel_client import get_client

# Steel's own default session timeout is short (~5 min). We pick a friendlier
# default so interactive CLI use doesn't get reaped mid-task. The Steel plan may
# cap this lower (e.g. 15 min on hobby) — we clamp automatically if so.
DEFAULT_SESSION_TIMEOUT_MS = 30 * 60 * 1000  # 30 minutes

_MAX_TIMEOUT_RE = re.compile(r"maximum allowed time of (\d+)\s*minutes", re.I)


class SessionError(Exception):
    """Raised for session lifecycle problems surfaced to the user."""


def _build_create_kwargs(opts: Options, timeout_ms: int, context: dict | None) -> dict:
    kwargs: dict = {
        "api_timeout": timeout_ms,
        "dimensions": DEFAULT_DIMENSIONS,
    }
    if opts.user_agent:
        kwargs["user_agent"] = opts.user_agent
    if opts.proxy:
        # A user-supplied proxy URL takes precedence over Steel's pool.
        kwargs["proxy_url"] = opts.proxy
    if opts.solve_captcha:
        kwargs["solve_captcha"] = True
    if context:
        kwargs["session_context"] = context
    return kwargs


def _create_clamping_timeout(client, kwargs: dict, requested_ms: int, warn_on_clamp: bool):
    """Create a session, clamping api_timeout to the plan max if Steel rejects it."""
    try:
        return client.sessions.create(**kwargs)
    except Exception as exc:  # noqa: BLE001
        match = _MAX_TIMEOUT_RE.search(str(exc))
        if not match:
            raise
        max_ms = int(match.group(1)) * 60 * 1000
        if requested_ms <= max_ms:
            raise  # Not a clamp situation — re-raise the real error.
        if warn_on_clamp:
            warn(
                f"Requested expiry exceeds your Steel plan's maximum "
                f"({max_ms // 60000} min); clamping to that."
            )
        kwargs["api_timeout"] = max_ms
        return client.sessions.create(**kwargs)


def _resolve_proxy(opts: Options, override: Location | None) -> ResolvedProxy | None:
    """Managed-proxy resolution for a new session; None if raw --proxy wins
    or no proxy is configured anywhere.

    Location is browser-profile based server-side; ``--location`` here is just a
    session-scoped override for the session being created (vpn-style)."""
    if opts.proxy:
        return None  # explicit proxy URL is the ultimate escape hatch
    if override is None and opts.location:
        override = parse_location(opts.location)
    return resolve_for_session(override)


def create_session(
    opts: Options,
    timeout_ms: int | None = None,
    warn_on_clamp: bool = False,
    *,
    override_location: Location | None = None,
    context_override: dict | None = None,
) -> SessionState:
    """Create a fresh Steel session and persist its state locally.

    ``override_location`` is the vpn-style session-scoped location (from
    ``proxy connect``); ``context_override`` carries live cookies/storage
    through a proxy swap instead of loading them from the profile file.
    """
    from .profiles import load_context

    client = get_client()
    timeout = timeout_ms or DEFAULT_SESSION_TIMEOUT_MS

    profile = None if opts.incognito else opts.profile
    if context_override is not None:
        context = context_override
    else:
        context = load_context(profile) if profile else None

    resolved = _resolve_proxy(opts, override_location)

    kwargs = _build_create_kwargs(opts, timeout, context)
    if resolved is not None:
        kwargs["proxy_url"] = resolved.proxy_url
    session = _create_clamping_timeout(client, kwargs, timeout, warn_on_clamp)

    st = SessionState(
        name=opts.session,
        session_id=session.id,
        websocket_url=session.websocket_url,
        debug_url=session.debug_url,
        session_viewer_url=session.session_viewer_url,
        profile=profile,
        timeout_ms=session.timeout,
        active_tab=0,
        refs={},
        proxy_location=str(resolved.location) if resolved else "",
        proxy_source=resolved.source if resolved else ("manual" if opts.proxy else ""),
        proxy_session_id=resolved.session_id if resolved else "",
    )
    st.save()
    return st


def get_live_state(name: str) -> SessionState | None:
    """Return the persisted state if its Steel session is still live, else None.

    Cleans up stale local state when the remote session has ended.
    """
    st = SessionState.load(name)
    if st is None:
        return None
    client = get_client()
    try:
        remote = client.sessions.retrieve(st.session_id)
    except Exception:
        return st  # Network hiccup: assume usable, let CDP connect decide.
    if remote.status != "live":
        SessionState.delete(name)
        return None
    return st


def ensure_session(opts: Options, timeout_ms: int | None = None) -> SessionState:
    """Return a live session for ``opts.session``, creating one if needed."""
    if not opts.incognito:
        existing = get_live_state(opts.session)
        if existing is not None:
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
    """Move the current session to a different proxy, keeping its identity.

    A Steel session's proxy is fixed at creation, so a "switch" is: capture
    the live cookies/storage, create a replacement session behind the new
    proxy with that context restored, then release the old session. With
    ``override_location=None`` the proxy re-resolves from profile/default —
    that's ``proxy disconnect``.

    If no session is live, one is simply created with the override.
    """
    from .profiles import normalize_context

    old = get_live_state(opts.session)
    context = None
    if old is not None:
        try:
            ctx = get_client().sessions.context(old.session_id)
            context = normalize_context(ctx.model_dump(exclude_none=True))
        except Exception:  # noqa: BLE001
            warn("Could not capture the old session's cookies; starting clean.")
        if old.profile and context:
            from .profiles import save_context

            save_context(old.profile, context)

    st = create_session(
        opts, override_location=override_location, context_override=context
    )
    if old is not None:
        try:
            get_client().sessions.release(old.session_id)
        except Exception:  # noqa: BLE001
            pass  # expired/gone — the new session already replaced it
    return st


def persist_profile_context(st: SessionState) -> None:
    """If the session is backed by a profile, save its current context to disk."""
    if not st.profile:
        return
    from .profiles import normalize_context, save_context

    try:
        ctx = get_client().sessions.context(st.session_id)
        save_context(st.profile, normalize_context(ctx.model_dump(exclude_none=True)))
    except Exception:
        pass  # Best-effort; never block close on context capture.


def release_session(name: str) -> bool:
    """Release the Steel session for ``name`` and clear local state.

    Returns True if there was a session to release.
    """
    st = SessionState.load(name)
    if st is None:
        return False
    persist_profile_context(st)
    try:
        get_client().sessions.release(st.session_id)
    except Exception:
        pass  # Already gone / network error — still clear local state.
    SessionState.delete(name)
    return True
