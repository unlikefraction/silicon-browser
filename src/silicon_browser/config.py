"""Configuration: environment variables, paths, and global runtime options."""

from __future__ import annotations

import os
from dataclasses import dataclass
from pathlib import Path

from dotenv import load_dotenv

# ---------------------------------------------------------------------------
# Filesystem layout
# ---------------------------------------------------------------------------
HOME_DIR = Path(os.environ.get("SILICON_BROWSER_HOME", Path.home() / ".silicon-browser"))
SESSIONS_DIR = HOME_DIR / "sessions"      # one JSON state file per named session
SCREENSHOTS_DIR = HOME_DIR / "screenshots"
# Persistent credentials written by `silicon-browser login`.
CONFIG_ENV_FILE = HOME_DIR / "config.env"

# Resolution order (first wins): real environment > local ./.env > saved config.
# load_dotenv() never overrides values that are already set, so loading the
# project-local .env before the global config gives both the right precedence.
load_dotenv()                                   # ./.env in the current directory
load_dotenv(CONFIG_ENV_FILE)                    # ~/.silicon-browser/config.env


def ensure_dirs() -> None:
    """Create the on-disk directories Silicon Browser uses, if missing."""
    SESSIONS_DIR.mkdir(parents=True, exist_ok=True)
    SCREENSHOTS_DIR.mkdir(parents=True, exist_ok=True)


# ---------------------------------------------------------------------------
# Environment
# ---------------------------------------------------------------------------
SILICON_BROWSER_API_KEY_ENV = "SILICON_BROWSER_API_KEY"
SILICON_BROWSER_BASE_URL_ENV = "SILICON_BROWSER_BASE_URL"
SILICON_BROWSER_CONNECT_URL_ENV = "SILICON_BROWSER_CONNECT_URL"
SILICON_BROWSER_PROJECT_ID_ENV = "SILICON_BROWSER_PROJECT_ID"

BROWSERBASE_API_KEY_ENV = "BROWSERBASE_API_KEY"
BROWSERBASE_BASE_URL_ENV = "BROWSERBASE_BASE_URL"
BROWSERBASE_PROJECT_ID_ENV = "BROWSERBASE_PROJECT_ID"

# Legacy Steel names remain for old session/connect-url compatibility only.
STEEL_API_KEY_ENV = "STEEL_API_KEY"
STEEL_BASE_URL_ENV = "STEEL_BASE_URL"
STEEL_CONNECT_URL_ENV = "STEEL_CONNECT_URL"

DEFAULT_DIMENSIONS = {"width": 1280, "height": 800}


class ConfigError(Exception):
    """Raised when required configuration (e.g. the API key) is missing."""


def get_api_key() -> str:
    key = os.environ.get(SILICON_BROWSER_API_KEY_ENV, "").strip()
    if not key:
        key = os.environ.get(BROWSERBASE_API_KEY_ENV, "").strip()
    if not key:
        # On silicon boxes Glass holds the key; fetch it via .glass.json.
        from .glass import fetch_api_key_from_glass

        key = fetch_api_key_from_glass()
        if key:
            # Cache for the rest of this invocation (and any subprocesses).
            os.environ[SILICON_BROWSER_API_KEY_ENV] = key
    if not key:
        raise ConfigError(
            f"{SILICON_BROWSER_API_KEY_ENV} is not set. Run `silicon-browser login` to enter "
            "and save your Browserbase key (or set BROWSERBASE_API_KEY / a .env file). "
            "On a silicon box, run from a folder containing .glass.json so the key "
            "can be fetched from Glass. STEEL_API_KEY is no longer accepted for "
            "Browserbase sessions."
        )
    return key


def save_api_key(key: str) -> Path:
    """Persist the provider API key to ~/.silicon-browser/config.env.

    Updates the SILICON_BROWSER_API_KEY line in place if the file already has one,
    otherwise appends it; other lines are preserved. Also sets the value in
    the current process so the rest of this invocation can use it immediately.
    The file is written with owner-only (0600) permissions.
    """
    key = key.strip()
    HOME_DIR.mkdir(parents=True, exist_ok=True)

    lines: list[str] = []
    if CONFIG_ENV_FILE.exists():
        lines = CONFIG_ENV_FILE.read_text().splitlines()

    new_line = f"{SILICON_BROWSER_API_KEY_ENV}={key}"
    replaced = False
    for i, line in enumerate(lines):
        if line.strip().startswith(f"{SILICON_BROWSER_API_KEY_ENV}="):
            lines[i] = new_line
            replaced = True
            break
    if not replaced:
        lines.append(new_line)

    CONFIG_ENV_FILE.write_text("\n".join(lines) + "\n")
    try:
        CONFIG_ENV_FILE.chmod(0o600)
    except OSError:
        pass  # best-effort on filesystems without POSIX perms

    os.environ[SILICON_BROWSER_API_KEY_ENV] = key
    return CONFIG_ENV_FILE


def get_base_url() -> str | None:
    """Override the provider API base URL. None = cloud."""
    return (
        os.environ.get(SILICON_BROWSER_BASE_URL_ENV, "").strip()
        or os.environ.get(BROWSERBASE_BASE_URL_ENV, "").strip()
        or None
    )


def get_connect_url() -> str | None:
    """Legacy override for Steel/self-hosted CDP hosts. None = provider URL."""
    return (
        os.environ.get(SILICON_BROWSER_CONNECT_URL_ENV, "").strip()
        or os.environ.get(STEEL_CONNECT_URL_ENV, "").strip()
        or None
    )


def get_project_id() -> str | None:
    """Optional Browserbase project id; Browserbase can infer it from the key."""
    return (
        os.environ.get(SILICON_BROWSER_PROJECT_ID_ENV, "").strip()
        or os.environ.get(BROWSERBASE_PROJECT_ID_ENV, "").strip()
        or None
    )


@dataclass
class Options:
    """Per-invocation options collected from global CLI flags."""

    session: str = "default"
    profile: str | None = None
    incognito: bool = False
    proxy: str | None = None
    # Session-scoped proxy location "country[-state][-city]"; profile-pinned
    # proxy locations are managed via `silicon-browser proxy set-location`.
    location: str | None = None
    user_agent: str | None = None
    solve_captcha: bool = False
