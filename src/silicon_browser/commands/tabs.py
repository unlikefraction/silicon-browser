"""Tab commands: tabs (list), tab new, tab select."""

from __future__ import annotations

from ..config import Options
from ..browser import activate_tab, bind_page, owned_pages, page_lease_ref
from ..output import console, fail, success
from ..session import acquire_managed_tab
from ._common import page_for
from .navigate import _normalize_url


def cmd_tabs(opts: Options) -> None:
    with page_for(opts) as conn:
        pages = owned_pages(conn.context, conn.state)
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
        lease = acquire_managed_tab(conn.state) if conn.state.managed_by_glass else None
        try:
            page = conn.context.new_page()
            if lease is not None:
                bind_page(
                    conn.context,
                    page,
                    conn.state,
                    str(lease.get("tab_ref") or ""),
                )
            if url:
                page.goto(_normalize_url(url), wait_until="domcontentloaded")
        except Exception:
            if lease is not None:
                from ..glass import GlassError, release_browser_tab

                try:
                    release_browser_tab(str(lease.get("lease_id") or ""))
                except GlassError:
                    pass
                conn.state.tab_leases = [
                    item
                    for item in conn.state.tab_leases
                    if item.get("lease_id") != lease.get("lease_id")
                ]
            raise
        pages = owned_pages(conn.context, conn.state)
        idx = pages.index(page)
        if conn.state.managed_by_glass:
            activate_tab(
                conn.state,
                page_lease_ref(conn.context, page, conn.state),
                idx,
            )
        else:
            conn.state.active_tab = idx
            conn.state.refs = {}
    success(f"Opened tab [cyan]{idx}[/cyan]" + (f" → {url}" if url else ""))


def cmd_tab_select(opts: Options, index: int) -> None:
    with page_for(opts) as conn:
        pages = owned_pages(conn.context, conn.state)
        n = len(pages)
        if index < 0 or index >= n:
            fail(f"Tab {index} does not exist (have {n} tab(s): 0–{n - 1}).")
            return
        page = pages[index]
        if conn.state.managed_by_glass:
            activate_tab(
                conn.state,
                page_lease_ref(conn.context, page, conn.state),
                index,
            )
        else:
            conn.state.active_tab = index
            conn.state.refs = {}
        page.bring_to_front()
    success(f"Switched to tab [cyan]{index}[/cyan]")
