"""Silicon Browser command-line interface (Typer)."""

from __future__ import annotations

from typing import Optional

import typer

from . import __version__
from .config import ConfigError, Options
from .output import fail
from .commands import inspect as inspect_cmds
from .commands import interact as interact_cmds
from .commands import manage as manage_cmds
from .commands import navigate as navigate_cmds
from .commands import share as share_cmd
from .commands import tabs as tab_cmds

app = typer.Typer(
    name="silicon-browser",
    help="Terminal-native browser for AI agents, powered by Steel Browser.",
    no_args_is_help=True,
    add_completion=False,
)
get_app = typer.Typer(help="Extract data from an element by @ref.", no_args_is_help=True)
tab_app = typer.Typer(help="Manage browser tabs.", no_args_is_help=True)
profile_app = typer.Typer(help="Manage persistent profiles.", no_args_is_help=True)
app.add_typer(get_app, name="get")
app.add_typer(tab_app, name="tab")
app.add_typer(profile_app, name="profile")


def _opts(ctx: typer.Context) -> Options:
    return ctx.obj  # set in the root callback


def _version(value: bool) -> None:
    if value:
        typer.echo(f"silicon-browser {__version__}")
        raise typer.Exit()


@app.callback()
def main(
    ctx: typer.Context,
    session: str = typer.Option(
        "default", "--session", "-s", envvar="SILICON_BROWSER_SESSION",
        help="Named session (defaults to $SILICON_BROWSER_SESSION).",
    ),
    profile: Optional[str] = typer.Option(
        None, "--profile", envvar="SILICON_BROWSER_PROFILE",
        help="Persistent profile (defaults to $SILICON_BROWSER_PROFILE).",
    ),
    incognito: bool = typer.Option(False, "--incognito", help="Ephemeral session."),
    proxy: Optional[str] = typer.Option(None, "--proxy", help="Proxy URL."),
    user_agent: Optional[str] = typer.Option(None, "--user-agent", help="Custom UA."),
    solve_captcha: bool = typer.Option(False, "--solve-captcha", help="Auto-solve CAPTCHAs."),
    _v: bool = typer.Option(False, "--version", callback=_version, is_eager=True),
) -> None:
    ctx.obj = Options(
        session=session,
        profile=profile,
        incognito=incognito,
        proxy=proxy,
        user_agent=user_agent,
        solve_captcha=solve_captcha,
    )


# --- navigation / lifecycle ------------------------------------------------
@app.command("open")
def open_(ctx: typer.Context, url: str = typer.Argument(..., help="URL to open.")):
    """Navigate to a URL (starts a session if none is active)."""
    navigate_cmds.cmd_open(_opts(ctx), url)


@app.command("close")
def close(ctx: typer.Context):
    """Close the session and release the Steel browser."""
    navigate_cmds.cmd_close(_opts(ctx))


@app.command("login")
def login(
    ctx: typer.Context,
    key: Optional[str] = typer.Option(None, "--key", "-k", help="Steel API key (prompts if omitted)."),
):
    """Enter and save your Steel API key (stored in ~/.silicon-browser/config.env)."""
    navigate_cmds.cmd_login(_opts(ctx), key)


@app.command("install")
def install(ctx: typer.Context):
    """Verify Steel credentials and connectivity (no local Chrome needed)."""
    navigate_cmds.cmd_install(_opts(ctx))


# --- inspection ------------------------------------------------------------
@app.command("snapshot")
def snapshot(
    ctx: typer.Context,
    interactive: bool = typer.Option(False, "-i", "--interactive", help="Interactive elements only."),
    json_out: bool = typer.Option(False, "--json", help="Emit JSON."),
):
    """Capture the accessibility tree with @refs."""
    inspect_cmds.cmd_snapshot(_opts(ctx), interactive, json_out)


@app.command("screenshot")
def screenshot(
    ctx: typer.Context,
    path: Optional[str] = typer.Argument(None, help="Output path (default: auto)."),
    full_page: bool = typer.Option(False, "--full-page", help="Capture full page."),
):
    """Capture a screenshot."""
    inspect_cmds.cmd_screenshot(_opts(ctx), path, full_page)


@app.command("evaluate")
def evaluate(ctx: typer.Context, expression: str = typer.Argument(..., help="JS expression.")):
    """Execute JavaScript in the page and print the result."""
    inspect_cmds.cmd_evaluate(_opts(ctx), expression)


@get_app.command("text")
def get_text(ctx: typer.Context, ref: str):
    """Get an element's text."""
    inspect_cmds.cmd_get_text(_opts(ctx), ref)


@get_app.command("html")
def get_html(ctx: typer.Context, ref: str):
    """Get an element's inner HTML."""
    inspect_cmds.cmd_get_html(_opts(ctx), ref)


@get_app.command("value")
def get_value(ctx: typer.Context, ref: str):
    """Get an input element's value."""
    inspect_cmds.cmd_get_value(_opts(ctx), ref)


# --- interaction -----------------------------------------------------------
@app.command("click")
def click(ctx: typer.Context, ref: str):
    """Click an element by @ref."""
    interact_cmds.cmd_click(_opts(ctx), ref)


@app.command("fill")
def fill(ctx: typer.Context, ref: str, text: str):
    """Fill an input by @ref."""
    interact_cmds.cmd_fill(_opts(ctx), ref, text)


@app.command("type")
def type_(
    ctx: typer.Context,
    text: str,
    delay: float = typer.Option(0.0, "--delay", help="Per-keystroke delay (ms)."),
):
    """Type text at the keyboard level."""
    interact_cmds.cmd_type(_opts(ctx), text, delay)


@app.command("select")
def select(ctx: typer.Context, ref: str, value: str):
    """Select a dropdown option by @ref."""
    interact_cmds.cmd_select(_opts(ctx), ref, value)


@app.command("hover")
def hover(ctx: typer.Context, ref: str):
    """Hover over an element by @ref."""
    interact_cmds.cmd_hover(_opts(ctx), ref)


@app.command("scroll")
def scroll(
    ctx: typer.Context,
    direction: str = typer.Argument("down", help="down | up | top | bottom."),
    amount: Optional[int] = typer.Option(None, "--amount", help="Pixels for up/down."),
):
    """Scroll the page."""
    interact_cmds.cmd_scroll(_opts(ctx), direction, amount)


# --- tabs ------------------------------------------------------------------
@app.command("tabs")
def tabs(ctx: typer.Context):
    """List open tabs."""
    tab_cmds.cmd_tabs(_opts(ctx))


@tab_app.command("new")
def tab_new(ctx: typer.Context, url: Optional[str] = typer.Argument(None)):
    """Open a new tab (optionally at a URL)."""
    tab_cmds.cmd_tab_new(_opts(ctx), url)


@tab_app.command("select")
def tab_select(ctx: typer.Context, index: int):
    """Switch to a tab by index."""
    tab_cmds.cmd_tab_select(_opts(ctx), index)


# --- remote access link ----------------------------------------------------
@app.command("share")
def share(
    ctx: typer.Context,
    expiry: Optional[int] = typer.Option(None, "--expiry", "-e", help="Minutes (default 60)."),
    view_only: bool = typer.Option(False, "--view-only", help="Disable take-control."),
    new: bool = typer.Option(False, "--new", help="Force a fresh session for this link."),
):
    """Generate a remote browser access link with an expiry (default 60 min)."""
    share_cmd.cmd_share(_opts(ctx), expiry, view_only, new)


# --- management ------------------------------------------------------------
@app.command("status")
def status(ctx: typer.Context):
    """Show the current session's status and expiry."""
    manage_cmds.cmd_status(_opts(ctx))


@app.command("sessions")
def sessions(ctx: typer.Context):
    """List local sessions and whether they're still live."""
    manage_cmds.cmd_sessions_list(_opts(ctx))


@profile_app.command("list")
def profile_list(ctx: typer.Context):
    """List saved profiles."""
    manage_cmds.cmd_profile_list(_opts(ctx))


@profile_app.command("save")
def profile_save(ctx: typer.Context, name: str):
    """Save the current session's context into a profile."""
    manage_cmds.cmd_profile_save(_opts(ctx), name)


@profile_app.command("delete")
def profile_delete(ctx: typer.Context, name: str):
    """Delete a saved profile."""
    manage_cmds.cmd_profile_delete(_opts(ctx), name)


def run() -> None:
    try:
        app()
    except ConfigError as exc:
        fail(str(exc))


if __name__ == "__main__":
    run()
