"""Helpers shared across command implementations."""

from __future__ import annotations

from contextlib import contextmanager
from typing import Iterator

from ..browser import Connection, connect
from ..config import Options
from ..output import fail
from ..session import ensure_session, get_live_state


@contextmanager
def page_for(
    opts: Options,
    *,
    create: bool = False,
    timeout_ms: int | None = None,
) -> Iterator[Connection]:
    """Yield a live :class:`Connection` for the requested session.

    With ``create=True`` a session is started if none exists (used by ``open``).
    Otherwise a missing/expired session is a hard error with guidance.
    """
    if create:
        state = ensure_session(opts, timeout_ms=timeout_ms)
    else:
        state = get_live_state(opts.session)
        if state is None:
            fail(
                f"No active session named '{opts.session}'. "
                "Start one with `silicon-browser open <url>`."
            )
    with connect(state) as conn:
        yield conn
