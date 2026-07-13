"""Where proxy locations live and how they resolve for a session.

Locations are **browser-profile based**: a silicon browses from the location
of whichever browser profile it is assigned (resolved server-side by Glass),
falling back to a single team default for profile-less/incognito sessions.

On a Glass-managed silicon box, Glass is the source of truth:
``GET /api/v1/silicons/me/browser-proxy`` returns this silicon's resolved
config (team default + its assigned profile's location). The last successful
fetch is cached locally so we can fail *closed*: if Glass is unreachable and
the cache says a proxy was configured, we refuse to start a session rather
than leak the box's real IP. If the cache says no proxy (or there's no cache),
sessions start proxy-less with a warning.

Standalone installs (no ``.glass.json``) keep a simple local default in
``~/.silicon-browser/proxy.json``.
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .config import HOME_DIR
from .glass import (
    BROWSER_PROXY_PATH,
    PROVIDER_KEYS_PATH,
    GlassError,
    find_glass_config,
    glass_request,
)
from .proxy import (
    BrightDataCredentials,
    Location,
    ProxyError,
    build_proxy_url,
    get_credentials,
    mint_session_id,
)

_LOCAL_FILE = HOME_DIR / "proxy.json"        # standalone source of truth
_CACHE_FILE = HOME_DIR / "proxy-cache.json"  # last successful Glass fetch


@dataclass
class AssignedProfile:
    """This silicon's assigned browser profile and its (optional) location.

    ``provider`` records which provider minted ``profile_id``; when it is
    ``"browserbase"`` the id is a Browserbase context id this install adopts
    for its persistent sessions.
    """

    profile_id: str
    name: str = ""
    provider: str = ""
    location: Location | None = None
    session_id: str = ""


@dataclass
class ProxyConfig:
    """Resolved browser-proxy picture for this silicon/install."""

    default: Location | None = None
    assigned: AssignedProfile | None = None
    # Browserbase region the team chose (latency co-location); "" = provider
    # default. Independent of the proxy exit location.
    region: str = ""

    def has_any(self) -> bool:
        return self.default is not None or (
            self.assigned is not None and self.assigned.location is not None
        )

    def as_dict(self) -> dict[str, Any]:
        assigned = None
        if self.assigned is not None:
            assigned = {
                "profile_id": self.assigned.profile_id,
                "name": self.assigned.name,
                "provider": self.assigned.provider,
                "location": self.assigned.location.as_dict() if self.assigned.location else None,
                "session_id": self.assigned.session_id,
            }
        return {
            "default": self.default.as_dict() if self.default else None,
            "assigned_profile": assigned,
            "region": self.region,
        }

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> "ProxyConfig":
        default = Location.from_dict(data.get("default") or {})
        assigned = None
        raw = data.get("assigned_profile")
        if isinstance(raw, dict) and raw.get("profile_id"):
            assigned = AssignedProfile(
                profile_id=str(raw.get("profile_id") or ""),
                name=str(raw.get("name") or ""),
                provider=str(raw.get("provider") or ""),
                location=Location.from_dict(raw.get("location") or {}),
                session_id=str(raw.get("session_id") or ""),
            )
        return cls(default=default, assigned=assigned, region=str(data.get("region") or ""))


def is_glass_managed() -> bool:
    return find_glass_config() is not None


# ---------------------------------------------------------------------------
# Load / store
# ---------------------------------------------------------------------------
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
    """Fetch this silicon's resolved proxy config (Glass on silicon boxes, else
    local). Glass mode raises :class:`GlassError` on failure."""
    if is_glass_managed():
        data = glass_request("GET", BROWSER_PROXY_PATH)
        config = ProxyConfig.from_dict(data or {})
        _write_json(_CACHE_FILE, config.as_dict())
        return config
    return ProxyConfig.from_dict(_read_json(_LOCAL_FILE) or {})


def load_cached_config() -> ProxyConfig | None:
    """The last config successfully fetched from Glass, if any."""
    data = _read_json(_CACHE_FILE)
    return ProxyConfig.from_dict(data) if data is not None else None


def set_default_location(location: Location | None) -> None:
    """Permanently set (or clear) the team default proxy location."""
    if is_glass_managed():
        if location is None:
            glass_request("DELETE", f"{BROWSER_PROXY_PATH}/default")
        else:
            glass_request("PUT", f"{BROWSER_PROXY_PATH}/default", location.as_dict())
        _refresh_cache_best_effort()
        return
    data = _read_json(_LOCAL_FILE) or {}
    data["default"] = location.as_dict() if location else None
    _write_json(_LOCAL_FILE, data)


def set_assigned_profile_location(location: Location) -> AssignedProfile:
    """Set the location of THIS silicon's assigned browser profile (Glass only).

    The location follows the profile, so it applies to every silicon that
    shares it. Raises :class:`ProxyError` if the silicon has no assigned
    profile, or :class:`GlassError` on transport failure.
    """
    if not is_glass_managed():
        raise ProxyError(
            "Setting a profile location requires Glass; this is a standalone "
            "install. Use `proxy set-default` for the local default instead."
        )
    try:
        glass_request("PUT", f"{BROWSER_PROXY_PATH}/profile", location.as_dict())
    except GlassError as exc:
        # Glass returns 400 with a clear message when no profile is assigned.
        raise ProxyError(str(exc)) from exc
    _refresh_cache_best_effort()
    config = load_config()
    if config.assigned is None:
        raise ProxyError("No browser profile is assigned to this silicon.")
    return config.assigned


def clear_assigned_profile_location() -> None:
    """Clear this silicon's assigned browser profile's location (Glass only)."""
    if not is_glass_managed():
        raise ProxyError(
            "Profile locations require Glass; use `proxy set-default` locally."
        )
    glass_request("DELETE", f"{BROWSER_PROXY_PATH}/profile")
    _refresh_cache_best_effort()


def load_region() -> str:
    """The team's chosen Browserbase region for this silicon, best-effort.

    Glass-managed installs only; falls back to the cached config when Glass is
    unreachable and never raises — co-locating the session is an optimization,
    not a requirement (empty → Browserbase picks its default region).
    """
    if not is_glass_managed():
        return ""
    config: ProxyConfig | None
    try:
        config = load_config()
    except GlassError:
        config = load_cached_config()
    return config.region.strip() if config else ""


def assigned_browserbase_context_id() -> str:
    """The Browserbase context id Glass assigned to this silicon, or ``""``.

    Glass-managed installs only. Falls back to the cached config when Glass is
    unreachable and never raises: adopting the team profile is best-effort and
    must not add a hard Glass dependency to session creation (the fail-closed
    proxy check in :func:`resolve_for_session` still runs separately).
    """
    if not is_glass_managed():
        return ""
    config: ProxyConfig | None
    try:
        config = load_config()
    except GlassError:
        config = load_cached_config()
    if config is None or config.assigned is None:
        return ""
    if config.assigned.provider != "browserbase":
        return ""
    return config.assigned.profile_id.strip()


def _refresh_cache_best_effort() -> None:
    try:
        config = ProxyConfig.from_dict(glass_request("GET", BROWSER_PROXY_PATH) or {})
        _write_json(_CACHE_FILE, config.as_dict())
    except GlassError:
        pass


# ---------------------------------------------------------------------------
# Resolution for session creation
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class ResolvedProxy:
    """What a new session should use, and why."""

    proxy_url: str
    location: Location
    source: str  # "override" | "profile" | "default"
    session_id: str = ""


def _ensure_credentials() -> BrightDataCredentials:
    """Bright Data credentials from env, falling back to a Glass fetch."""
    creds = get_credentials()
    if creds is None and is_glass_managed():
        try:
            keys = (glass_request("GET", PROVIDER_KEYS_PATH) or {}).get("keys") or {}
            for name, value in keys.items():
                if name.startswith("BRIGHTDATA_") and isinstance(value, str):
                    os.environ.setdefault(name, value.strip())
        except GlassError:
            pass
        creds = get_credentials()
    if creds is None:
        raise ProxyError(
            "A proxy location is configured but Bright Data credentials are missing "
            "(BRIGHTDATA_CUSTOMER_ID / BRIGHTDATA_ZONE / BRIGHTDATA_ZONE_PASSWORD). "
            "Refusing to start an unproxied session. Configure the keys in Glass "
            "or your environment, or clear the proxy location."
        )
    return creds


def credentials_available() -> bool:
    try:
        _ensure_credentials()
        return True
    except ProxyError:
        return False


def resolve_for_session(override: Location | None = None) -> ResolvedProxy | None:
    """Decide the proxy for a new session, failing closed when Glass is down.

    Precedence: ``override`` (vpn-style, session-scoped) > this silicon's
    assigned browser profile's location > team default. Returns None when no
    proxy is configured anywhere.
    """
    config: ProxyConfig
    degraded = False
    try:
        config = load_config()
    except GlassError as exc:
        cached = load_cached_config()
        if cached is None:
            raise ProxyError(
                f"Glass is unreachable ({exc}) and no local proxy-config cache "
                "exists. Cannot verify whether a proxy is required; refusing to "
                "start. Retry when Glass is reachable."
            ) from exc
        if override is not None or cached.has_any():
            raise ProxyError(
                f"Glass is unreachable ({exc}) and the last-known config has a "
                "proxy configured. Refusing to start a session that would leak "
                "the real IP. Retry when Glass is reachable."
            ) from exc
        config = cached
        degraded = True

    if override is not None:
        creds = _ensure_credentials()
        sid = mint_session_id()
        return ResolvedProxy(
            proxy_url=build_proxy_url(creds, override, sid),
            location=override,
            source="override",
            session_id=sid,
        )

    if config.assigned is not None and config.assigned.location is not None:
        creds = _ensure_credentials()
        sid = config.assigned.session_id or mint_session_id()
        return ResolvedProxy(
            proxy_url=build_proxy_url(creds, config.assigned.location, sid),
            location=config.assigned.location,
            source="profile",
            session_id=sid,
        )

    if config.default is not None:
        creds = _ensure_credentials()
        sid = mint_session_id()  # per-session sticky within the session only
        return ResolvedProxy(
            proxy_url=build_proxy_url(creds, config.default, sid),
            location=config.default,
            source="default",
            session_id=sid,
        )

    if degraded:
        from .output import warn

        warn("Glass unreachable; proceeding without a proxy (none was configured).")
    return None
