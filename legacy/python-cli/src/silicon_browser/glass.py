"""Glass integration: browser runtime, identity, and provider configuration.

On a provisioned silicon box, Glass is the single source of truth for browser
context assignment, canonical provider sessions, tab leases, and egress.
Nothing sensitive is stored on disk.
The stemcell exports the keys into the environment of the processes it
spawns, but a manual shell (e.g. an SSH session) never inherits them. This
module lets the CLI talk to Glass itself using the silicon's identity file
(``.glass.json``).

Lookup order for ``.glass.json``:
  1. ``SILICON_GLASS_CONFIG`` env var (explicit path to the file)
  2. the current directory and its parents
  3. ``~/.glass.json``
"""

from __future__ import annotations

import json
import os
from pathlib import Path

import httpx

GLASS_CONFIG_NAME = ".glass.json"
GLASS_CONFIG_ENV = "SILICON_GLASS_CONFIG"
PROVIDER_KEYS_PATH = "/api/v1/silicons/me/provider-keys"
BROWSER_PROXY_PATH = "/api/v1/silicons/me/browser-proxy"
BROWSER_SESSIONS_PATH = "/api/v1/silicons/me/browser-sessions"
BROWSER_RUNTIME_PATH = "/api/v1/silicons/me/browser-runtime"
SILICON_ME_PATH = "/api/v1/silicons/me"
_TIMEOUT_SECONDS = 15.0

# Provider keys the CLI itself consumes; exported to os.environ when fetched.
_BROWSER_KEY_NAMES = (
    "SILICON_BROWSER_API_KEY",
    "BROWSERBASE_API_KEY",
)
_BROWSERBASE_CONFIG_NAMES = (
    "BROWSERBASE_PROJECT_ID",
    "SILICON_BROWSER_PROJECT_ID",
)
class GlassError(Exception):
    """Glass was needed but could not be reached or refused the request."""

    def __init__(self, message: str, *, status_code: int = 0, detail: str = ""):
        super().__init__(message)
        self.status_code = status_code
        self.detail = detail


def find_glass_config(start: Path | None = None) -> Path | None:
    """Locate the silicon's .glass.json, or None if this isn't a silicon box."""
    override = os.environ.get(GLASS_CONFIG_ENV, "").strip()
    if override:
        path = Path(override).expanduser()
        return path if path.is_file() else None

    current = (start or Path.cwd()).resolve()
    for candidate in [current, *current.parents]:
        path = candidate / GLASS_CONFIG_NAME
        if path.is_file():
            return path

    home_config = Path.home() / GLASS_CONFIG_NAME
    return home_config if home_config.is_file() else None


def _load_identity() -> tuple[str, str] | None:
    """Return (server_url, silicon_key) from .glass.json, or None."""
    path = find_glass_config()
    if path is None:
        return None
    try:
        config = json.loads(path.read_text(encoding="utf-8"))
    except (json.JSONDecodeError, OSError):
        return None
    server = str(config.get("server_url") or "").rstrip("/")
    silicon_key = str(
        config.get("api_key") or config.get("silicon_api_key") or ""
    ).strip()
    if not server or not silicon_key:
        return None
    return server, silicon_key


def glass_request(method: str, path: str, json_body: dict | None = None) -> dict:
    """Make a silicon-authenticated request to Glass and return the JSON body.

    Raises :class:`GlassError` if this isn't a silicon box, Glass is
    unreachable, or the request fails.
    """
    identity = _load_identity()
    if identity is None:
        raise GlassError("No .glass.json found; not a Glass-managed silicon.")
    server, silicon_key = identity
    try:
        resp = httpx.request(
            method,
            f"{server}{path}",
            headers={"X-Silicon-Key": silicon_key},
            json=json_body,
            timeout=_TIMEOUT_SECONDS,
        )
        resp.raise_for_status()
        return resp.json() if resp.content else {}
    except httpx.HTTPStatusError as exc:
        detail = ""
        try:
            detail = (exc.response.json() or {}).get("detail", "")
        except Exception:  # noqa: BLE001
            pass
        raise GlassError(
            f"Glass rejected {method} {path}: {exc.response.status_code}"
            + (f" ({detail})" if detail else ""),
            status_code=exc.response.status_code,
            detail=detail,
        ) from exc
    except httpx.HTTPError as exc:
        raise GlassError(f"Could not reach Glass: {exc}") from exc


def fetch_identity() -> dict:
    """This silicon's Glass record (silicon_id, owner_team_slug, …).

    Raises :class:`GlassError` if this isn't a silicon box or Glass is down.
    """
    return glass_request("GET", SILICON_ME_PATH)


def fetch_api_key_from_glass() -> str:
    """Fetch this silicon's browser provider API key from Glass.

    Best-effort: returns "" on any failure so the caller can fall through to
    its normal missing-key error. The secret is never written to disk.
    """
    try:
        keys = (glass_request("GET", PROVIDER_KEYS_PATH) or {}).get("keys") or {}
    except GlassError:
        return ""

    for name in _BROWSERBASE_CONFIG_NAMES:
        value = keys.get(name)
        if isinstance(value, str) and value.strip() and not os.environ.get(name):
            os.environ[name] = value.strip()

    for name in _BROWSER_KEY_NAMES:
        value = keys.get(name)
        if isinstance(value, str) and value.strip():
            return value.strip()
    return ""


def acquire_browser_tab(
    session_name: str,
    client_tab_id: str,
) -> dict:
    """Acquire one tab lease in the assigned context's canonical session."""
    return glass_request(
        "POST",
        f"{BROWSER_RUNTIME_PATH}/acquire",
        {
            "session_name": session_name,
            "client_tab_id": client_tab_id,
        },
    )


def heartbeat_browser_tab(
    lease_id: str,
    *,
    title: str = "",
    url: str = "",
    auth_state: str = "",
    auth_url: str = "",
    auth_detail: str = "",
) -> dict:
    """Renew a tab lease and optionally report page/authentication state."""
    payload = {"title": title, "url": url}
    if auth_state:
        payload.update(
            {
                "auth_state": auth_state,
                "auth_url": auth_url,
                "auth_detail": auth_detail,
            }
        )
    return glass_request(
        "POST",
        f"{BROWSER_RUNTIME_PATH}/leases/{lease_id}/heartbeat",
        payload,
    )


def release_browser_tab(
    lease_id: str,
    *,
    title: str = "",
    url: str = "",
) -> dict:
    """Release one owned tab without affecting other clients' leases."""
    return glass_request(
        "POST",
        f"{BROWSER_RUNTIME_PATH}/leases/{lease_id}/release",
        {"title": title, "url": url},
    )


def report_browser_session(
    state,
    *,
    initial_url: str = "",
    final_url: str = "",
    title: str = "",
) -> bool:
    """Best-effort registration of a live browser session with Glass."""
    if getattr(state, "managed_by_glass", False):
        return True
    payload = {
        "provider_session_id": state.session_id,
        "session_name": state.name,
        "profile_name": state.profile or "",
        "viewer_url": state.session_viewer_url,
        "proxy_location": state.proxy_location,
        "proxy_source": state.proxy_source,
        "created_at": state.created_at,
        "initial_url": initial_url,
        "final_url": final_url,
        "title": title,
        "tabs": state.tabs,
    }
    try:
        glass_request("POST", BROWSER_SESSIONS_PATH, payload)
        return True
    except GlassError:
        return False


def complete_browser_session(state, *, ended_at: str = "") -> bool:
    """Best-effort request for Glass to archive a completed provider session."""
    if getattr(state, "managed_by_glass", False):
        return True
    payload = {
        "session_name": state.name,
        "profile_name": state.profile or "",
        "viewer_url": state.session_viewer_url,
        "proxy_location": state.proxy_location,
        "proxy_source": state.proxy_source,
        "created_at": state.created_at,
        "ended_at": ended_at,
        "tabs": state.tabs,
    }
    try:
        glass_request(
            "POST",
            f"{BROWSER_SESSIONS_PATH}/{state.session_id}/complete",
            payload,
        )
        return True
    except GlassError:
        return False
