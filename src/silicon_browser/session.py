"""Steel session lifecycle: create, reconnect, release.

A Silicon Browser "session" is a Steel cloud browser plus the local
:class:`~silicon_browser.state.SessionState` that remembers how to reach it.
"""

from __future__ import annotations

import re

from .config import DEFAULT_DIMENSIONS, Options
from .output import warn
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


def create_session(
    opts: Options, timeout_ms: int | None = None, warn_on_clamp: bool = False
) -> SessionState:
    """Create a fresh Steel session and persist its state locally."""
    from .profiles import load_context

    client = get_client()
    timeout = timeout_ms or DEFAULT_SESSION_TIMEOUT_MS

    profile = None if opts.incognito else opts.profile
    context = load_context(profile) if profile else None

    kwargs = _build_create_kwargs(opts, timeout, context)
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
            return existing
    return create_session(opts, timeout_ms)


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
