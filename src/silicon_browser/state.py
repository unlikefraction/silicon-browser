"""Local persistence of session state across CLI invocations.

Each named session (``--session <name>``) maps to one JSON file under
``~/.silicon-browser/sessions/<name>.json``. Because every CLI command runs as a
fresh process, this file is how we remember which cloud session to reconnect to,
which tab is active, and the ``@ref -> element`` map produced by the last
snapshot.
"""

from __future__ import annotations

import json
import re
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

from .config import SESSIONS_DIR, ensure_dirs

_SAFE_NAME = re.compile(r"[^a-zA-Z0-9._-]")


def _state_path(name: str) -> Path:
    safe = _SAFE_NAME.sub("_", name) or "default"
    return SESSIONS_DIR / f"{safe}.json"


@dataclass
class SessionState:
    """Everything we persist about one cloud-backed browser session."""

    name: str
    session_id: str
    websocket_url: str
    provider: str = "browserbase"
    debug_url: str = ""
    session_viewer_url: str = ""
    profile: str | None = None  # name of the local profile backing this session
    context_id: str = ""  # Browserbase Context ID, if profile-backed
    timeout_ms: int = 0
    created_at: str = ""
    expires_at: str = ""
    active_tab: int = 0
    # Glass-managed sessions share one provider browser per persisted context.
    # This local session owns only the tabs represented by these leases.
    managed_by_glass: bool = False
    registry_id: str = ""
    generation: int = 0
    active_tab_ref: str = ""
    tab_leases: list[dict[str, Any]] = field(default_factory=list)
    # Last observed browser tabs, reported to Glass when the session completes.
    tabs: list[dict[str, Any]] = field(default_factory=list)
    # Legacy-compatible, secret-free egress bookkeeping.
    proxy_location: str = ""
    proxy_source: str = ""     # "browserbase" | "external" | "manual"
    proxy_session_id: str = ""  # legacy field retained for old state files
    uploaded_files: list[dict[str, Any]] = field(default_factory=list)
    # ref ("e1") -> {"xpath": "...", "role": "...", "name": "..."}
    refs: dict[str, dict[str, Any]] = field(default_factory=dict)
    # Accessibility refs are page-specific. Keep a separate map for each
    # leased tab and mirror the active tab's map through ``refs`` for backward
    # compatibility with the command implementations.
    refs_by_tab: dict[str, dict[str, dict[str, Any]]] = field(default_factory=dict)
    auth_state: str = "unknown"
    auth_url: str = ""
    auth_detail: str = ""
    auth_checked_at: str = ""

    # -- persistence ----------------------------------------------------------
    def save(self) -> None:
        ensure_dirs()
        path = _state_path(self.name)
        path.write_text(json.dumps(asdict(self), indent=2))

    @classmethod
    def load(cls, name: str) -> "SessionState | None":
        path = _state_path(name)
        if not path.exists():
            return None
        try:
            data = json.loads(path.read_text())
        except (json.JSONDecodeError, OSError):
            return None
        if "provider" not in data:
            data["provider"] = "legacy"
        # Tolerate older/newer files by keeping only known fields.
        known = {f for f in cls.__dataclass_fields__}  # type: ignore[attr-defined]
        return cls(**{k: v for k, v in data.items() if k in known})

    @classmethod
    def delete(cls, name: str) -> None:
        path = _state_path(name)
        path.unlink(missing_ok=True)

    @staticmethod
    def list_names() -> list[str]:
        if not SESSIONS_DIR.exists():
            return []
        return sorted(p.stem for p in SESSIONS_DIR.glob("*.json"))
