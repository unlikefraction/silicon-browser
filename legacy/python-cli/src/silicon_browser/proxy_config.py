"""Provider-neutral browser identity, region, and egress resolution.

On Glass-managed installs the live Glass response is authoritative. Its
secret-free portion is cached only so status output can remain useful; session
creation fails closed whenever Glass cannot confirm current egress or context
assignment. Standalone installs default to direct networking and may use the
CLI's explicit ``--proxy URL`` override.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .config import HOME_DIR
from .glass import BROWSER_PROXY_PATH, GlassError, find_glass_config, glass_request
from .proxy import ProxyError

_LOCAL_FILE = HOME_DIR / "egress.json"
_CACHE_FILE = HOME_DIR / "egress-cache.json"
EGRESS_MODES = {"direct", "browserbase", "external"}


@dataclass
class AssignedProfile:
    """The provider profile/context assigned to this silicon."""

    profile_id: str
    name: str = ""
    provider: str = "browserbase"


@dataclass
class EgressConfig:
    """How new provider sessions should reach the network."""

    mode: str = "direct"
    configured: bool = True
    proxy_url: str = ""

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> "EgressConfig":
        mode = str(data.get("mode") or "direct").strip().lower()
        if mode not in EGRESS_MODES:
            mode = "direct"
        return cls(
            mode=mode,
            configured=bool(data.get("configured", mode != "external")),
            proxy_url=str(data.get("proxy_url") or "").strip(),
        )

    def as_dict(self, *, include_secret: bool = False) -> dict[str, Any]:
        out = {"mode": self.mode, "configured": self.configured}
        if include_secret and self.proxy_url:
            out["proxy_url"] = self.proxy_url
        return out


@dataclass
class ProxyConfig:
    """Compatibility name for the complete browser runtime configuration."""

    assigned: AssignedProfile | None = None
    region: str = ""
    egress: EgressConfig = field(default_factory=EgressConfig)

    def has_any(self) -> bool:
        return self.egress.mode != "direct"

    def as_dict(self, *, include_secret: bool = False) -> dict[str, Any]:
        assigned = None
        if self.assigned is not None:
            assigned = {
                "profile_id": self.assigned.profile_id,
                "name": self.assigned.name,
                "provider": self.assigned.provider,
            }
        return {
            "assigned_profile": assigned,
            "region": self.region,
            "egress": self.egress.as_dict(include_secret=include_secret),
        }

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> "ProxyConfig":
        assigned = None
        raw = data.get("assigned_profile")
        if isinstance(raw, dict) and raw.get("profile_id"):
            assigned = AssignedProfile(
                profile_id=str(raw.get("profile_id") or ""),
                name=str(raw.get("name") or ""),
                provider=str(raw.get("provider") or "browserbase").lower(),
            )
        egress_raw = data.get("egress")
        return cls(
            assigned=assigned,
            region=str(data.get("region") or ""),
            egress=EgressConfig.from_dict(
                egress_raw if isinstance(egress_raw, dict) else {}
            ),
        )


@dataclass(frozen=True)
class ResolvedEgress:
    mode: str
    proxy_url: str = ""
    source: str = "glass"


def is_glass_managed() -> bool:
    return find_glass_config() is not None


def _read_json(path: Path) -> dict[str, Any] | None:
    if not path.exists():
        return None
    try:
        return json.loads(path.read_text())
    except (json.JSONDecodeError, OSError):
        return None


def _write_json(path: Path, data: dict[str, Any]) -> None:
    HOME_DIR.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2))


def load_config() -> ProxyConfig:
    """Load live Glass configuration, or local standalone defaults."""
    if is_glass_managed():
        config = ProxyConfig.from_dict(glass_request("GET", BROWSER_PROXY_PATH) or {})
        # Never cache an external proxy URL or any other egress secret.
        _write_json(_CACHE_FILE, config.as_dict(include_secret=False))
        return config
    return ProxyConfig.from_dict(_read_json(_LOCAL_FILE) or {})


def load_cached_config() -> ProxyConfig | None:
    data = _read_json(_CACHE_FILE)
    return ProxyConfig.from_dict(data) if data is not None else None


def load_region() -> str:
    if not is_glass_managed():
        return ""
    try:
        return load_config().region.strip()
    except GlassError:
        cached = load_cached_config()
        return cached.region.strip() if cached else ""


def assigned_browserbase_context_id() -> str:
    """Best-effort context lookup for compatibility/status code paths."""
    if not is_glass_managed():
        return ""
    try:
        config = load_config()
    except GlassError:
        config = load_cached_config()
    if config is None or config.assigned is None:
        return ""
    if config.assigned.provider != "browserbase":
        return ""
    return config.assigned.profile_id.strip()


def resolve_for_session() -> ResolvedEgress | None:
    """Resolve provider-neutral egress for a directly created session.

    Glass unavailability is a hard failure: silently falling back to another
    network route changes the browser fingerprint and may expose an unexpected
    address. Managed canonical sessions do not call this function because
    Glass already applied egress while creating the provider session.
    """
    try:
        config = load_config()
    except GlassError as exc:
        raise ProxyError(
            f"Glass is unreachable ({exc}); cannot verify browser egress. "
            "Refusing to start a session."
        ) from exc
    egress = config.egress
    if egress.mode == "direct":
        return None
    if egress.mode == "browserbase":
        return ResolvedEgress(mode="browserbase")
    if egress.mode == "external":
        if not egress.configured or not egress.proxy_url:
            raise ProxyError(
                "External browser egress is selected in Glass but its generic "
                "proxy URL is not configured."
            )
        return ResolvedEgress(mode="external", proxy_url=egress.proxy_url)
    raise ProxyError(f"Unsupported browser egress mode: {egress.mode}.")
