"""Where proxy locations live and how they are resolved for a session.

On a Glass-managed silicon box, Glass is the source of truth: the browser
default location and each profile's location (+ sticky session id) are
fetched from ``/api/v1/silicons/me/browser-proxy`` and written back through
the same endpoints. The last successful fetch is cached locally so we can
fail *closed*: if Glass is unreachable and the cache says a proxy was
configured, we refuse to start a session rather than leak the box's real IP.
If the cache says no proxy was configured (or there is no cache), sessions
start proxy-less with a warning — today's behavior.

Standalone installs (no ``.glass.json``) keep the same config shape in
``~/.silicon-browser/proxy.json`` instead.
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass, field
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

_LOCAL_FILE = HOME_DIR / "proxy.json"      # standalone source of truth
_CACHE_FILE = HOME_DIR / "proxy-cache.json"  # last successful Glass fetch


@dataclass
class ProfileProxy:
    """A profile's pinned location plus its sticky Bright Data session id."""

    location: Location
    session_id: str = ""


@dataclass
class ProxyConfig:
    """The full browser-proxy picture for this silicon/install."""

    default: Location | None = None
    profiles: dict[str, ProfileProxy] = field(default_factory=dict)

    def has_any(self) -> bool:
        return self.default is not None or bool(self.profiles)

    def as_dict(self) -> dict[str, Any]:
        return {
            "default": self.default.as_dict() if self.default else None,
            "profiles": {
                name: {**p.location.as_dict(), "session_id": p.session_id}
                for name, p in self.profiles.items()
            },
        }

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> "ProxyConfig":
        default = Location.from_dict(data.get("default") or {})
        profiles: dict[str, ProfileProxy] = {}
        for name, raw in (data.get("profiles") or {}).items():
            loc = Location.from_dict(raw or {})
            if loc is not None:
                profiles[name] = ProfileProxy(
                    location=loc, session_id=str(raw.get("session_id") or "")
                )
        return cls(default=default, profiles=profiles)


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
    """Fetch the current proxy config (Glass on silicon boxes, else local).

    Glass mode raises :class:`GlassError` on failure — callers decide whether
    that means fail-closed (session create) or just an error message.
    """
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
    """Permanently set (or clear) the browser default proxy location."""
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


def set_profile_location(name: str, location: Location) -> ProfileProxy:
    """Pin a profile's location. A new sticky session id is minted (a new
    location means a new exit IP anyway); Glass mints it server-side so every
    box sharing the profile agrees on it."""
    if is_glass_managed():
        data = glass_request(
            "PUT", f"{BROWSER_PROXY_PATH}/profiles/{name}", location.as_dict()
        )
        _refresh_cache_best_effort()
        loc = Location.from_dict(data or {}) or location
        return ProfileProxy(location=loc, session_id=str((data or {}).get("session_id") or ""))
    data = _read_json(_LOCAL_FILE) or {}
    profiles = data.setdefault("profiles", {})
    entry = {**location.as_dict(), "session_id": mint_session_id()}
    profiles[name] = entry
    _write_json(_LOCAL_FILE, data)
    return ProfileProxy(location=location, session_id=entry["session_id"])


def clear_profile_location(name: str) -> None:
    if is_glass_managed():
        glass_request("DELETE", f"{BROWSER_PROXY_PATH}/profiles/{name}")
        _refresh_cache_best_effort()
        return
    data = _read_json(_LOCAL_FILE) or {}
    if name in (data.get("profiles") or {}):
        del data["profiles"][name]
        _write_json(_LOCAL_FILE, data)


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
    """Whether Bright Data credentials are resolvable (env or Glass)."""
    try:
        _ensure_credentials()
        return True
    except ProxyError:
        return False


def resolve_for_session(
    profile: str | None,
    override: Location | None = None,
    *,
    pin_profile: bool = False,
    override_session_id: str = "",
) -> ResolvedProxy | None:
    """Decide the proxy for a new session, failing closed when Glass is down.

    Precedence: ``override`` (vpn-style, session-scoped) > profile location >
    browser default. Returns None when no proxy is configured anywhere.

    ``pin_profile`` is the ``--location`` + ``--profile`` first-use path: the
    override becomes the profile's permanent location if the profile has none
    yet; if the profile is already pinned elsewhere, we refuse rather than
    silently split the profile's identity across two locations.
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

    if override is not None and pin_profile and profile:
        existing = config.profiles.get(profile)
        if existing is not None and existing.location != override:
            raise ProxyError(
                f"Profile '{profile}' is pinned to {existing.location} but "
                f"--location says {override}. Use `silicon-browser profile "
                f"set-location {profile} {override}` to move it permanently, "
                "or `silicon-browser proxy connect` for a one-session change."
            )
        if existing is None:
            existing = set_profile_location(profile, override)
            config.profiles[profile] = existing
        override = None  # fall through to the profile path below

    if override is not None:
        creds = _ensure_credentials()
        sid = override_session_id or mint_session_id()
        return ResolvedProxy(
            proxy_url=build_proxy_url(creds, override, sid),
            location=override,
            source="override",
            session_id=sid,
        )

    if profile and profile in config.profiles:
        entry = config.profiles[profile]
        creds = _ensure_credentials()
        return ResolvedProxy(
            proxy_url=build_proxy_url(creds, entry.location, entry.session_id),
            location=entry.location,
            source="profile",
            session_id=entry.session_id,
        )

    if config.default is not None:
        creds = _ensure_credentials()
        # Fresh session id per session: sticky IP within the session only.
        sid = mint_session_id()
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
