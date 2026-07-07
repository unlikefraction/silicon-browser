"""Lightweight persistent identities ("profiles").

For Browserbase, a profile is a local name for a Browserbase Context ID. The
context stores the browser user-data directory provider-side so cookies,
localStorage, IndexedDB, and login state can be reused across sessions.

Older local Steel context JSON is still readable by the pure helpers below, but
new sessions use Browserbase contexts.
"""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

from .config import HOME_DIR

_PROFILES_DIR = HOME_DIR / "profiles"
_SAFE = re.compile(r"[^a-zA-Z0-9._-]")
_PROVIDER = "browserbase"
_CONTEXT_ID_KEY = "browserbase_context_id"


def _path(name: str) -> Path:
    safe = _SAFE.sub("_", name) or "default"
    return _PROFILES_DIR / f"{safe}.json"


# Only these keys are valid for session creation; the SDK response also echoes
# camelCase aliases (localStorage, etc.) which must NOT be sent back on create.
_CONTEXT_KEYS = ("cookies", "indexed_db", "local_storage", "session_storage")
_STORAGE_KEYS = ("local_storage", "session_storage")


def _as_origin(key: str) -> str:
    """Normalize storage keys from bare hosts to full origins."""
    if "://" in key:
        return key
    return f"https://{key}"


def normalize_context(raw: dict[str, Any]) -> dict[str, Any]:
    """Make an older captured context safe for local storage.

    - Drops the camelCase alias duplicates the SDK echoes.
    - Rewrites localStorage/sessionStorage origin keys from bare host
      (``example.com``) to a full origin (``https://example.com``).
    """
    out: dict[str, Any] = {k: raw[k] for k in _CONTEXT_KEYS if raw.get(k)}
    for sk in _STORAGE_KEYS:
        store = out.get(sk)
        if isinstance(store, dict):
            out[sk] = {_as_origin(origin): kv for origin, kv in store.items()}
    return out


def load_context(name: str) -> dict[str, Any] | None:
    """Return the saved session context for a profile, or None if absent."""
    path = _path(name)
    if not path.exists():
        return None
    try:
        return json.loads(path.read_text())
    except (json.JSONDecodeError, OSError):
        return None


def save_context(name: str, context: dict[str, Any]) -> None:
    _PROFILES_DIR.mkdir(parents=True, exist_ok=True)
    _path(name).write_text(json.dumps(context, indent=2))


def load_browserbase_context_id(name: str) -> str | None:
    """Return the Browserbase context id linked to a local profile name."""
    raw = load_context(name)
    if not isinstance(raw, dict):
        return None
    if raw.get("provider") != _PROVIDER:
        return None
    context_id = str(raw.get(_CONTEXT_ID_KEY) or "").strip()
    return context_id or None


def save_browserbase_context_id(name: str, context_id: str) -> None:
    """Persist a Browserbase context id under a local profile name."""
    save_context(
        name,
        {
            "provider": _PROVIDER,
            _CONTEXT_ID_KEY: context_id,
        },
    )


def has_legacy_context(name: str) -> bool:
    """Whether a profile file exists but is not a Browserbase context mapping."""
    raw = load_context(name)
    return isinstance(raw, dict) and raw.get("provider") != _PROVIDER


def list_profiles() -> list[str]:
    if not _PROFILES_DIR.exists():
        return []
    return sorted(p.stem for p in _PROFILES_DIR.glob("*.json"))


def delete_profile(name: str) -> bool:
    path = _path(name)
    if path.exists():
        path.unlink()
        return True
    return False
