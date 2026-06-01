"""Inspection commands: snapshot, get text/html/value, screenshot, evaluate."""

from __future__ import annotations

import json
from datetime import datetime, timezone
from pathlib import Path

from ..config import SCREENSHOTS_DIR, Options, ensure_dirs
from ..output import console, fail, info, render_snapshot, success
from ..refs import RefError, resolve, take_snapshot
from ._common import page_for


def cmd_snapshot(opts: Options, interactive_only: bool, as_json: bool) -> None:
    with page_for(opts) as conn:
        nodes = take_snapshot(conn.page, conn.state, interactive_only)
    if as_json:
        console.print_json(json.dumps(nodes))
    else:
        render_snapshot(nodes)
        info(f"\n[dim]{len(nodes)} element(s). Use @ref with click/fill/get.[/dim]")


def _get_one(opts: Options, kind: str, ref: str) -> None:
    with page_for(opts) as conn:
        try:
            loc = resolve(conn.page, conn.state, ref)
        except RefError as exc:
            fail(str(exc))
            return
        if kind == "text":
            out = loc.inner_text()
        elif kind == "html":
            out = loc.inner_html()
        elif kind == "value":
            out = loc.input_value()
        else:  # pragma: no cover - guarded by CLI
            fail(f"Unknown get target '{kind}'.")
            return
    console.print(out)


def cmd_get_text(opts: Options, ref: str) -> None:
    _get_one(opts, "text", ref)


def cmd_get_html(opts: Options, ref: str) -> None:
    _get_one(opts, "html", ref)


def cmd_get_value(opts: Options, ref: str) -> None:
    _get_one(opts, "value", ref)


def cmd_screenshot(opts: Options, path: str | None, full_page: bool) -> None:
    ensure_dirs()
    if path:
        out_path = Path(path).expanduser()
    else:
        stamp = datetime.now(timezone.utc).strftime("%Y%m%d-%H%M%S")
        out_path = SCREENSHOTS_DIR / f"{opts.session}-{stamp}.png"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with page_for(opts) as conn:
        conn.page.screenshot(path=str(out_path), full_page=full_page)
    success(f"Saved screenshot → [bold]{out_path}[/bold]")


def _evaluate(page, expression: str):
    """Evaluate JS, falling back to a function body for multi-statement code."""
    try:
        return page.evaluate(expression)
    except Exception as exc:  # noqa: BLE001
        msg = str(exc)
        if "SyntaxError" in msg or "Illegal return" in msg or "Unexpected" in msg:
            return page.evaluate(f"() => {{ {expression} }}")
        raise


def cmd_evaluate(opts: Options, expression: str) -> None:
    with page_for(opts) as conn:
        result = _evaluate(conn.page, expression)
    if result is None:
        info("[dim]undefined[/dim]")
    elif isinstance(result, (dict, list)):
        console.print_json(json.dumps(result, default=str))
    else:
        console.print(str(result))
