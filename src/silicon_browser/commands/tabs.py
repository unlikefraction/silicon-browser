"""Tab commands: tabs (list), tab new, tab select."""

from __future__ import annotations

from ..config import Options
from ..output import console, fail, success
from ._common import page_for
from .navigate import _normalize_url


def cmd_tabs(opts: Options) -> None:
    with page_for(opts) as conn:
        pages = conn.context.pages
        active = conn.state.active_tab
        for i, pg in enumerate(pages):
            marker = "[green]*[/green]" if i == active else " "
            try:
                title = pg.title()
            except Exception:  # noqa: BLE001
                title = ""
            console.print(f"{marker} [cyan]{i}[/cyan]  {title or '(untitled)'}")
            console.print(f"     [dim]{pg.url}[/dim]")


def cmd_tab_new(opts: Options, url: str | None) -> None:
    with page_for(opts) as conn:
        page = conn.context.new_page()
        if url:
            page.goto(_normalize_url(url), wait_until="domcontentloaded")
        # New tab becomes active. Its index is the last one.
        conn.state.active_tab = len(conn.context.pages) - 1
        conn.state.refs = {}  # refs are page-specific; invalidate.
        idx = conn.state.active_tab
    success(f"Opened tab [cyan]{idx}[/cyan]" + (f" → {url}" if url else ""))


def cmd_tab_select(opts: Options, index: int) -> None:
    with page_for(opts) as conn:
        n = len(conn.context.pages)
        if index < 0 or index >= n:
            fail(f"Tab {index} does not exist (have {n} tab(s): 0–{n - 1}).")
            return
        conn.state.active_tab = index
        conn.state.refs = {}  # refs are page-specific; invalidate.
        conn.context.pages[index].bring_to_front()
    success(f"Switched to tab [cyan]{index}[/cyan]")
