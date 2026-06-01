"""Interaction commands: click, fill, type, select, hover, scroll."""

from __future__ import annotations

from ..config import Options
from ..output import fail, success
from ..refs import RefError, resolve
from ._common import page_for


def _resolve_or_fail(conn, ref: str):
    try:
        return resolve(conn.page, conn.state, ref)
    except RefError as exc:
        fail(str(exc))
        raise SystemExit(1)


def cmd_click(opts: Options, ref: str) -> None:
    with page_for(opts) as conn:
        _resolve_or_fail(conn, ref).click()
    success(f"Clicked @{ref.lstrip('@')}")


def cmd_fill(opts: Options, ref: str, text: str) -> None:
    with page_for(opts) as conn:
        _resolve_or_fail(conn, ref).fill(text)
    success(f"Filled @{ref.lstrip('@')}")


def cmd_type(opts: Options, text: str, delay: float) -> None:
    with page_for(opts) as conn:
        conn.page.keyboard.type(text, delay=delay)
    success(f"Typed {len(text)} character(s)")


def cmd_select(opts: Options, ref: str, value: str) -> None:
    with page_for(opts) as conn:
        _resolve_or_fail(conn, ref).select_option(value)
    success(f"Selected '{value}' on @{ref.lstrip('@')}")


def cmd_hover(opts: Options, ref: str) -> None:
    with page_for(opts) as conn:
        _resolve_or_fail(conn, ref).hover()
    success(f"Hovered @{ref.lstrip('@')}")


_AMOUNTS = {"down": 600, "up": -600, "top": None, "bottom": None}


def cmd_scroll(opts: Options, direction: str, amount: int | None) -> None:
    direction = direction.lower()
    with page_for(opts) as conn:
        if direction == "top":
            conn.page.evaluate("window.scrollTo(0, 0)")
        elif direction == "bottom":
            conn.page.evaluate("window.scrollTo(0, document.body.scrollHeight)")
        elif direction in ("down", "up"):
            dy = amount if amount is not None else abs(_AMOUNTS[direction])
            if direction == "up":
                dy = -dy
            conn.page.mouse.wheel(0, dy)
        else:
            fail("Scroll direction must be one of: down, up, top, bottom.")
            return
    success(f"Scrolled {direction}")
