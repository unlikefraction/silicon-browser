"""Shared console + rendering helpers."""

from __future__ import annotations

import sys

from rich.console import Console

console = Console()
err_console = Console(stderr=True)


def info(msg: str) -> None:
    console.print(msg)


def success(msg: str) -> None:
    console.print(f"[green]✓[/green] {msg}")


def warn(msg: str) -> None:
    err_console.print(f"[yellow]![/yellow] {msg}")


def fail(msg: str, code: int = 1) -> None:
    err_console.print(f"[red]✗[/red] {msg}")
    raise SystemExit(code)


def render_snapshot(nodes: list[dict]) -> None:
    """Pretty-print a snapshot node list as an indented tree."""
    if not nodes:
        console.print("[dim](no elements)[/dim]")
        return
    for n in nodes:
        indent = "  " * min(n["depth"], 12)
        ref = f"[cyan]@{n['ref']}[/cyan]"
        role = f"[magenta]{n['role']}[/magenta]"
        name = n["name"]
        name_part = f' "{name}"' if name else ""
        marker = "" if n["interactive"] else " [dim](static)[/dim]"
        console.print(f"{indent}{ref} {role}{name_part}{marker}")


def is_tty() -> bool:
    return sys.stdout.isatty()
