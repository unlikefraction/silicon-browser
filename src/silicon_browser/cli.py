"""Silicon Browser command-line interface (Typer)."""

from __future__ import annotations

from typing import Optional

import typer

from . import __version__
from .config import ConfigError, Options
from .glass import GlassError
from .output import fail
from .proxy import ProxyError
from .commands import files as file_cmds
from .commands import inspect as inspect_cmds
from .commands import interact as interact_cmds
from .commands import manage as manage_cmds
from .commands import navigate as navigate_cmds
from .commands import proxy as proxy_cmds
from .commands import share as share_cmd
from .commands import tabs as tab_cmds

app = typer.Typer(
    name="silicon-browser",
    help="Terminal-native cloud browser for AI agents.",
    no_args_is_help=True,
    add_completion=False,
)
get_app = typer.Typer(help="Extract data from an element by @ref.", no_args_is_help=True)
tab_app = typer.Typer(help="Manage browser tabs.", no_args_is_help=True)
profile_app = typer.Typer(help="Manage persistent profiles.", no_args_is_help=True)
proxy_app = typer.Typer(help="Manage proxy locations (Bright Data residential).", no_args_is_help=True)
file_app = typer.Typer(help="Manage remote browser files.", no_args_is_help=True)
file_session_app = typer.Typer(help="Manage files in the current browser session.", no_args_is_help=True)
file_global_app = typer.Typer(help="Legacy global file commands; unsupported on Browserbase.", no_args_is_help=True)
app.add_typer(get_app, name="get")
app.add_typer(tab_app, name="tab")
app.add_typer(profile_app, name="profile")
app.add_typer(proxy_app, name="proxy")
app.add_typer(file_app, name="file")
file_app.add_typer(file_session_app, name="session")
file_app.add_typer(file_global_app, name="global")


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
    location: Optional[str] = typer.Option(
        None, "--location",
        help="Session-scoped proxy location country[-state][-city], e.g. us-ny-newyork.",
    ),
    user_agent: Optional[str] = typer.Option(None, "--user-agent", help="Custom UA."),
    solve_captcha: bool = typer.Option(False, "--solve-captcha", help="Auto-solve CAPTCHAs."),
    _v: bool = typer.Option(False, "--version", callback=_version, is_eager=True),
) -> None:
    ctx.obj = Options(
        session=session,
        profile=profile,
        incognito=incognito,
        proxy=proxy,
        location=location,
        user_agent=user_agent,
        solve_captcha=solve_captcha,
    )


# --- navigation / lifecycle ------------------------------------------------
@app.command("open")
def open_(
    ctx: typer.Context,
    url: str = typer.Argument(..., help="URL to open."),
    timeout: Optional[int] = typer.Option(
        None,
        "--timeout",
        "--timeout-minutes",
        "-t",
        help="Session timeout in minutes (default 180; Browserbase max 360).",
    ),
):
    """Navigate to a URL (starts a session if none is active)."""
    navigate_cmds.cmd_open(_opts(ctx), url, timeout)


@app.command("close")
def close(ctx: typer.Context):
    """Close the session and release the remote browser."""
    navigate_cmds.cmd_close(_opts(ctx))


@app.command("login")
def login(
    ctx: typer.Context,
    key: Optional[str] = typer.Option(None, "--key", "-k", help="Provider API key (prompts if omitted)."),
):
    """Enter and save your provider API key (stored in ~/.silicon-browser/config.env)."""
    navigate_cmds.cmd_login(_opts(ctx), key)


@app.command("install")
def install(ctx: typer.Context):
    """Verify credentials and connectivity (no local Chrome needed)."""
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


# --- files -----------------------------------------------------------------
@file_session_app.command("list")
def file_session_list(
    ctx: typer.Context,
    json_out: bool = typer.Option(False, "--json", help="Emit JSON."),
):
    """List files attached to the current browser session."""
    file_cmds.cmd_session_files_list(_opts(ctx), json_out)


@file_session_app.command("upload")
def file_session_upload(
    ctx: typer.Context,
    source: str = typer.Argument(..., help="Local file to upload."),
    path: Optional[str] = typer.Option(None, "--path", "-p", help="Remote filename."),
):
    """Upload a local file into the current session."""
    file_cmds.cmd_session_file_upload(_opts(ctx), source, path)


@file_session_app.command("download")
def file_session_download(
    ctx: typer.Context,
    path: str = typer.Argument(..., help="Download filename, /downloads/name, or Browserbase download id."),
    output: Optional[str] = typer.Argument(None, help="Output path."),
):
    """Download one Browserbase download from the current session."""
    file_cmds.cmd_session_file_download(_opts(ctx), path, output)


@file_session_app.command("archive")
def file_session_archive(
    ctx: typer.Context,
    output: Optional[str] = typer.Argument(None, help="Output .zip path."),
):
    """Download all current session files as a zip archive."""
    file_cmds.cmd_session_file_archive(_opts(ctx), output)


@file_session_app.command("delete")
def file_session_delete(ctx: typer.Context, path: str):
    """Delete one file from the current session."""
    file_cmds.cmd_session_file_delete(_opts(ctx), path)


@file_session_app.command("clear")
def file_session_clear(ctx: typer.Context):
    """Delete all files from the current session."""
    file_cmds.cmd_session_files_clear(_opts(ctx))


@file_app.command("input")
def file_input(ctx: typer.Context, ref: str, paths: list[str]):
    """Set an <input type=file> @ref to one or more session file paths."""
    file_cmds.cmd_file_input(_opts(ctx), ref, paths)


@file_global_app.command("list")
def file_global_list(
    json_out: bool = typer.Option(False, "--json", help="Emit JSON."),
):
    """List global remote-browser files (unsupported on Browserbase)."""
    file_cmds.cmd_global_files_list(json_out)


@file_global_app.command("upload")
def file_global_upload(
    source: str = typer.Argument(..., help="Ignored; unsupported on Browserbase."),
    path: Optional[str] = typer.Option(None, "--path", "-p", help="Ignored; unsupported on Browserbase."),
):
    """Upload into global storage (unsupported on Browserbase)."""
    file_cmds.cmd_global_file_upload(source, path)


@file_global_app.command("download")
def file_global_download(
    path: str = typer.Argument(..., help="Global file path."),
    output: Optional[str] = typer.Argument(None, help="Output path."),
):
    """Download one global file (unsupported on Browserbase)."""
    file_cmds.cmd_global_file_download(path, output)


@file_global_app.command("delete")
def file_global_delete(path: str):
    """Delete one global file (unsupported on Browserbase)."""
    file_cmds.cmd_global_file_delete(path)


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
    expiry: Optional[int] = typer.Option(None, "--expiry", "-e", help="Minutes (default 120)."),
    view_only: bool = typer.Option(False, "--view-only", help="Disable take-control."),
    new: bool = typer.Option(False, "--new", help="Create a fresh blank session for this link."),
):
    """Generate a remote browser access link with an expiry (default 120 min)."""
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


# --- proxy -------------------------------------------------------------------
@proxy_app.command("connect")
def proxy_connect(
    ctx: typer.Context,
    location: str = typer.Argument(..., help="country[-state][-city], e.g. de or us-ny-newyork."),
    any_city: bool = typer.Option(False, "--any-city", help="Allow a city not in the known list."),
):
    """Route the current session through a location, vpn-style (this session only)."""
    proxy_cmds.cmd_proxy_connect(_opts(ctx), location, any_city)


@proxy_app.command("locations")
def proxy_locations(
    ctx: typer.Context,
    country: Optional[str] = typer.Argument(None, help="Country code to list its cities (e.g. in)."),
):
    """List valid proxy locations (countries, or one country's cities)."""
    proxy_cmds.cmd_proxy_locations(_opts(ctx), country)


@proxy_app.command("disconnect")
def proxy_disconnect(ctx: typer.Context):
    """Drop the session's location override (back to profile/default routing)."""
    proxy_cmds.cmd_proxy_disconnect(_opts(ctx))


@proxy_app.command("current")
def proxy_current(ctx: typer.Context):
    """Show what proxy the current session is using."""
    proxy_cmds.cmd_proxy_current(_opts(ctx))


@proxy_app.command("status")
def proxy_status(ctx: typer.Context):
    """Show configured proxy locations and what the current session uses."""
    proxy_cmds.cmd_proxy_status(_opts(ctx))


@proxy_app.command("set-location")
def proxy_set_location(
    ctx: typer.Context,
    location: Optional[str] = typer.Argument(None, help="country[-state][-city], e.g. in-mumbai."),
    clear: bool = typer.Option(False, "--clear", help="Clear the profile's location."),
    any_city: bool = typer.Option(False, "--any-city", help="Allow a city not in the known list."),
):
    """Set the location of this silicon's assigned browser profile (applies to
    every silicon that shares the profile)."""
    proxy_cmds.cmd_proxy_set_location(_opts(ctx), location, clear, any_city)


@proxy_app.command("set-default")
def proxy_set_default(
    ctx: typer.Context,
    location: Optional[str] = typer.Argument(None, help="country[-state][-city]."),
    clear: bool = typer.Option(False, "--clear", help="Remove the default location."),
    any_city: bool = typer.Option(False, "--any-city", help="Allow a city not in the known list."),
):
    """Permanently set the team default proxy location (profile-less sessions)."""
    proxy_cmds.cmd_proxy_set_default(_opts(ctx), location, clear, any_city)


def run() -> None:
    try:
        app()
    except (ConfigError, ProxyError, GlassError) as exc:
        fail(str(exc))


if __name__ == "__main__":
    run()
