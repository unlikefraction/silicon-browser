"""Lightweight persistent identities ("profiles").

A profile is a saved Steel *session context* — cookies, local/session storage and
IndexedDB — stored at ``~/.silicon-browser/profiles/<name>.json``. Passing
``--profile work`` reuses that context on the next session, and ``close`` (or
``profile save``) writes the current context back. This gives the original
silicon-browser's "persistent identity" without uploading user-data dirs.
"""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

from .config import HOME_DIR

_PROFILES_DIR = HOME_DIR / "profiles"
_SAFE = re.compile(r"[^a-zA-Z0-9._-]")


def _path(name: str) -> Path:
    safe = _SAFE.sub("_", name) or "default"
    return _PROFILES_DIR / f"{safe}.json"


# Only these keys are valid for session creation; the SDK response also echoes
# camelCase aliases (localStorage, etc.) which must NOT be sent back on create.
_CONTEXT_KEYS = ("cookies", "indexed_db", "local_storage", "session_storage")
_STORAGE_KEYS = ("local_storage", "session_storage")


def _as_origin(key: str) -> str:
    """Steel captures storage keyed by bare host but restores by full origin."""
    if "://" in key:
        return key
    return f"https://{key}"


def normalize_context(raw: dict[str, Any]) -> dict[str, Any]:
    """Make a captured Steel context safe to pass back into session create.

    - Drops the camelCase alias duplicates the SDK echoes.
    - Rewrites localStorage/sessionStorage origin keys from bare host
      (``example.com``) to a full origin (``https://example.com``), which is the
      form Steel requires on restore.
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
