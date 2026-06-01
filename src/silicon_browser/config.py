"""Configuration: environment variables, paths, and global runtime options."""

from __future__ import annotations

import os
from dataclasses import dataclass
from pathlib import Path

from dotenv import load_dotenv

# Load a local .env if present (does not override real env vars).
load_dotenv()

# ---------------------------------------------------------------------------
# Filesystem layout
# ---------------------------------------------------------------------------
HOME_DIR = Path(os.environ.get("SILICON_BROWSER_HOME", Path.home() / ".silicon-browser"))
SESSIONS_DIR = HOME_DIR / "sessions"      # one JSON state file per named session
SCREENSHOTS_DIR = HOME_DIR / "screenshots"


def ensure_dirs() -> None:
    """Create the on-disk directories Silicon Browser uses, if missing."""
    SESSIONS_DIR.mkdir(parents=True, exist_ok=True)
    SCREENSHOTS_DIR.mkdir(parents=True, exist_ok=True)


# ---------------------------------------------------------------------------
# Environment
# ---------------------------------------------------------------------------
STEEL_API_KEY_ENV = "STEEL_API_KEY"
# Optional override for self-hosted / custom Steel deployments.
STEEL_BASE_URL_ENV = "STEEL_BASE_URL"
STEEL_CONNECT_URL_ENV = "STEEL_CONNECT_URL"

DEFAULT_DIMENSIONS = {"width": 1280, "height": 800}


class ConfigError(Exception):
    """Raised when required configuration (e.g. the API key) is missing."""


def get_api_key() -> str:
    key = os.environ.get(STEEL_API_KEY_ENV, "").strip()
    if not key:
        raise ConfigError(
            f"{STEEL_API_KEY_ENV} is not set. Add it to your environment or a .env "
            "file, then run `silicon-browser install` to verify it."
        )
    return key


def get_base_url() -> str | None:
    """Override the Steel API base URL (for self-hosted Steel). None = cloud."""
    return os.environ.get(STEEL_BASE_URL_ENV, "").strip() or None


def get_connect_url() -> str | None:
    """Override the CDP connect host (for self-hosted Steel). None = cloud."""
    return os.environ.get(STEEL_CONNECT_URL_ENV, "").strip() or None


@dataclass
class Options:
    """Per-invocation options collected from global CLI flags."""

    session: str = "default"
    profile: str | None = None
    incognito: bool = False
    proxy: str | None = None
    user_agent: str | None = None
    solve_captcha: bool = False
