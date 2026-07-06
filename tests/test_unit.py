"""Unit tests for pure logic (no network / no Steel calls)."""

import os
import re

import pytest

# Point state/profile storage at a temp dir before importing config-derived paths.
os.environ.setdefault("STEEL_API_KEY", "ste-test-key")


@pytest.fixture(autouse=True)
def _tmp_home(tmp_path, monkeypatch):
    monkeypatch.setenv("SILICON_BROWSER_HOME", str(tmp_path))
    # Reload modules that captured paths at import time.
    import importlib

    import silicon_browser.config as config
    import silicon_browser.state as state
    import silicon_browser.profiles as profiles
    import silicon_browser.proxy_config as proxy_config

    importlib.reload(config)
    importlib.reload(state)
    importlib.reload(profiles)
    importlib.reload(proxy_config)
    return tmp_path


def test_normalize_ref():
    from silicon_browser.refs import normalize_ref

    assert normalize_ref("@e1") == "e1"
    assert normalize_ref("e1") == "e1"
    assert normalize_ref("  @e42 ") == "e42"
    assert normalize_ref("3") == "e3"


def test_state_roundtrip():
    from silicon_browser.state import SessionState

    st = SessionState(
        name="work",
        session_id="abc",
        websocket_url="wss://x?sessionId=abc",
        debug_url="https://d/player",
        refs={"e1": {"xpath": "/html/body/a[1]", "role": "link", "name": "Home"}},
        active_tab=2,
    )
    st.save()
    loaded = SessionState.load("work")
    assert loaded is not None
    assert loaded.session_id == "abc"
    assert loaded.active_tab == 2
    assert loaded.refs["e1"]["xpath"] == "/html/body/a[1]"
    assert "work" in SessionState.list_names()
    SessionState.delete("work")
    assert SessionState.load("work") is None


def test_state_load_missing():
    from silicon_browser.state import SessionState

    assert SessionState.load("nope") is None


def test_api_key_prefers_neutral_env(monkeypatch):
    from silicon_browser import config

    monkeypatch.setenv("STEEL_API_KEY", "legacy-key")
    monkeypatch.setenv("SILICON_BROWSER_API_KEY", "neutral-key")
    assert config.get_api_key() == "neutral-key"

    monkeypatch.delenv("SILICON_BROWSER_API_KEY")
    assert config.get_api_key() == "legacy-key"


def test_api_key_falls_back_to_glass(monkeypatch):
    from silicon_browser import config, glass

    monkeypatch.delenv("STEEL_API_KEY", raising=False)
    monkeypatch.delenv("SILICON_BROWSER_API_KEY", raising=False)
    monkeypatch.setattr(glass, "fetch_api_key_from_glass", lambda: "glass-key")
    assert config.get_api_key() == "glass-key"
    # The fetched key is cached in the environment for this invocation.
    assert os.environ["SILICON_BROWSER_API_KEY"] == "glass-key"


def test_api_key_missing_everywhere(monkeypatch):
    from silicon_browser import config, glass

    monkeypatch.delenv("STEEL_API_KEY", raising=False)
    monkeypatch.delenv("SILICON_BROWSER_API_KEY", raising=False)
    monkeypatch.setattr(glass, "fetch_api_key_from_glass", lambda: "")
    with pytest.raises(config.ConfigError):
        config.get_api_key()


def test_find_glass_config_walks_upward(tmp_path, monkeypatch):
    from silicon_browser import glass

    monkeypatch.delenv(glass.GLASS_CONFIG_ENV, raising=False)
    silicon_dir = tmp_path / "some-silicon"
    nested = silicon_dir / "work" / "deep"
    nested.mkdir(parents=True)
    config_file = silicon_dir / ".glass.json"
    config_file.write_text("{}")

    assert glass.find_glass_config(start=nested) == config_file
    # Env override wins over the upward search.
    override = tmp_path / "other.json"
    override.write_text("{}")
    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(override))
    assert glass.find_glass_config(start=nested) == override


def test_fetch_api_key_from_glass(tmp_path, monkeypatch):
    import httpx

    from silicon_browser import glass

    config_file = tmp_path / ".glass.json"
    config_file.write_text(
        '{"server_url": "https://glass.example.com", "api_key": "scs_live_x"}'
    )
    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(config_file))

    seen = {}

    def fake_request(method, url, headers=None, json=None, timeout=None):
        seen["method"] = method
        seen["url"] = url
        seen["headers"] = headers
        return httpx.Response(
            200,
            json={
                "keys": {
                    "STEEL_API_KEY": "ste-from-glass",
                    "BRIGHTDATA_ZONE": "resi1",
                }
            },
            request=httpx.Request(method, url),
        )

    monkeypatch.setattr(httpx, "request", fake_request)
    monkeypatch.delenv("BRIGHTDATA_ZONE", raising=False)
    assert glass.fetch_api_key_from_glass() == "ste-from-glass"
    assert seen["method"] == "GET"
    assert seen["url"] == "https://glass.example.com/api/v1/silicons/me/provider-keys"
    assert seen["headers"]["X-Silicon-Key"] == "scs_live_x"
    # Bright Data creds ride along into the environment for proxy support.
    assert os.environ["BRIGHTDATA_ZONE"] == "resi1"


def test_fetch_api_key_from_glass_is_best_effort(tmp_path, monkeypatch):
    import httpx

    from silicon_browser import glass

    config_file = tmp_path / ".glass.json"
    config_file.write_text(
        '{"server_url": "https://glass.example.com", "api_key": "scs_live_x"}'
    )
    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(config_file))

    def fake_request(method, url, headers=None, json=None, timeout=None):
        raise httpx.ConnectError("boom")

    monkeypatch.setattr(httpx, "request", fake_request)
    assert glass.fetch_api_key_from_glass() == ""


def test_profile_roundtrip():
    from silicon_browser import profiles

    assert profiles.load_context("p1") is None
    profiles.save_context("p1", {"cookies": [{"name": "a"}]})
    ctx = profiles.load_context("p1")
    assert ctx == {"cookies": [{"name": "a"}]}
    assert "p1" in profiles.list_profiles()
    assert profiles.delete_profile("p1") is True
    assert profiles.delete_profile("p1") is False


def test_normalize_context():
    from silicon_browser import profiles

    raw = {
        "cookies": [{"name": "a", "value": "1"}],
        "local_storage": {"example.com": {"k": "v"}},
        "session_storage": {"https://x.com": {"s": "1"}},
        # camelCase alias duplicates the SDK echoes — must be dropped.
        "localStorage": {"example.com": {"k": "v"}},
        "indexedDB": {},
    }
    out = profiles.normalize_context(raw)
    assert set(out.keys()) <= {"cookies", "indexed_db", "local_storage", "session_storage"}
    assert "localStorage" not in out
    # bare host rewritten to full origin; existing origin preserved.
    assert out["local_storage"] == {"https://example.com": {"k": "v"}}
    assert out["session_storage"] == {"https://x.com": {"s": "1"}}
    # empty values dropped.
    assert "indexed_db" not in out


def test_interactive_url():
    from silicon_browser.commands.share import _interactive_url

    base = "https://api.steel.dev/v1/sessions/x/player"
    assert _interactive_url(base, True) == base + "?interactive=true&showControls=true"
    assert _interactive_url(base, False) == base + "?interactive=false"
    # Respects an existing query string.
    q = base + "?foo=1"
    assert _interactive_url(q, True) == q + "&interactive=true&showControls=true"


def test_share_url_brands_provider_link(monkeypatch):
    from silicon_browser.commands.share import _share_url

    base = "https://api.steel.dev/v1/sessions/session-123/player"
    assert _share_url(base, True) == "https://browser.teamofsilicons.com/s/session-123"
    assert _share_url(base, False) == "https://browser.teamofsilicons.com/s/session-123?interactive=false"

    monkeypatch.setenv("SILICON_BROWSER_VIEWER_BASE_URL", "https://browser.example.com/")
    assert _share_url(base, True) == "https://browser.example.com/s/session-123"

    custom = "https://viewer.example.com/live"
    assert _share_url(custom, False) == custom + "?interactive=false"


def test_build_create_kwargs():
    from silicon_browser.config import Options
    from silicon_browser.session import _build_create_kwargs

    opts = Options(session="s", proxy="http://p", user_agent="UA", solve_captcha=True)
    kw = _build_create_kwargs(opts, 60000, {"cookies": []})
    assert kw["api_timeout"] == 60000
    assert kw["proxy_url"] == "http://p"
    assert kw["user_agent"] == "UA"
    assert kw["solve_captcha"] is True
    assert kw["session_context"] == {"cookies": []}

    bare = _build_create_kwargs(Options(session="s"), 1000, None)
    assert "session_context" not in bare
    assert "proxy_url" not in bare


def test_max_timeout_regex():
    from silicon_browser.session import _MAX_TIMEOUT_RE

    msg = "Session timeout of 30 minutes exceeds the maximum allowed time of 15 minutes"
    m = _MAX_TIMEOUT_RE.search(msg)
    assert m and int(m.group(1)) == 15


def test_normalize_url():
    from silicon_browser.commands.navigate import _normalize_url

    assert _normalize_url("example.com") == "https://example.com"
    assert _normalize_url("https://x.com") == "https://x.com"
    assert _normalize_url("about:blank") == "about:blank"


def test_file_path_helpers():
    from silicon_browser.commands.files import (
        _default_output_path,
        _relative_file_path,
        _session_file_path,
        _url_path,
    )

    assert _relative_file_path("/files/report.csv") == "report.csv"
    assert _relative_file_path("files/nested/report.csv") == "nested/report.csv"
    assert _relative_file_path("nested/report.csv") == "nested/report.csv"
    assert _session_file_path("report.csv") == "/files/report.csv"
    assert _session_file_path("files/report.csv") == "/files/report.csv"
    assert _session_file_path("/files/report.csv") == "/files/report.csv"
    assert _url_path("/files/a b/report.csv") == "a%20b/report.csv"
    assert _default_output_path("/files/reports/out.csv").name == "out.csv"
    assert _default_output_path("", ".zip").name == "download.zip"


def test_files_data_accepts_pydantic_aliases():
    from datetime import datetime, timezone

    from silicon_browser.commands.files import _files_data

    class FileLike:
        def model_dump(self, by_alias=False):
            assert by_alias is True
            return {
                "path": "/files/a.txt",
                "size": 12,
                "lastModified": datetime(2026, 1, 1, tzinfo=timezone.utc),
            }

    class ListLike:
        data = [FileLike()]

    out = _files_data(ListLike())
    assert out[0]["path"] == "/files/a.txt"
    assert out[0]["size"] == 12
    assert "lastModified" in out[0]


# ---------------------------------------------------------------------------
# Proxy: locations, Bright Data URLs, config resolution
# ---------------------------------------------------------------------------
def test_parse_location():
    from silicon_browser.proxy import Location, ProxyError, parse_location

    assert parse_location("us") == Location("us")
    assert parse_location("US-NY") == Location("us", state="ny")
    assert parse_location("us-newyork") == Location("us", city="newyork")
    assert parse_location("us-ny-newyork") == Location("us", "ny", "newyork")
    assert str(parse_location("us-ny-newyork")) == "us-ny-newyork"

    for bad in ("", "usa", "us-ny-newyork-extra", "u$", "us-new york"):
        with pytest.raises(ProxyError):
            parse_location(bad)


def test_build_proxy_url():
    from silicon_browser.proxy import BrightDataCredentials, Location, build_proxy_url

    creds = BrightDataCredentials("cust1", "resi1", "pw")
    url = build_proxy_url(creds, Location("us", "ny", "newyork"), "abc123")
    assert url == (
        "http://brd-customer-cust1-zone-resi1-country-us-state-ny"
        "-city-newyork-session-abc123:pw@brd.superproxy.io:33335"
    )
    # Country-only, no session id -> rotating IPs in-country.
    assert build_proxy_url(creds, Location("de")) == (
        "http://brd-customer-cust1-zone-resi1-country-de:pw@brd.superproxy.io:33335"
    )


@pytest.fixture
def _standalone(monkeypatch, tmp_path):
    """No .glass.json anywhere + Bright Data creds in env."""
    from silicon_browser import glass

    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(tmp_path / "missing.json"))
    monkeypatch.setenv("BRIGHTDATA_CUSTOMER_ID", "cust1")
    monkeypatch.setenv("BRIGHTDATA_ZONE", "resi1")
    monkeypatch.setenv("BRIGHTDATA_ZONE_PASSWORD", "pw")


def test_local_config_roundtrip(_standalone):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import Location

    assert not proxy_config.is_glass_managed()
    assert proxy_config.load_config().has_any() is False

    proxy_config.set_default_location(Location("de"))
    entry = proxy_config.set_profile_location("work", Location("us", "ny"))
    assert entry.session_id  # sticky ip minted locally in standalone mode

    config = proxy_config.load_config()
    assert str(config.default) == "de"
    assert str(config.profiles["work"].location) == "us-ny"
    assert config.profiles["work"].session_id == entry.session_id

    proxy_config.clear_profile_location("work")
    proxy_config.set_default_location(None)
    assert proxy_config.load_config().has_any() is False


def test_resolve_precedence(_standalone):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import Location

    # Nothing configured -> no proxy at all.
    assert proxy_config.resolve_for_session(None) is None
    assert proxy_config.resolve_for_session("work") is None

    proxy_config.set_default_location(Location("de"))
    pinned = proxy_config.set_profile_location("work", Location("us", "ny"))

    # Default for profile-less sessions; fresh session id each time.
    r1 = proxy_config.resolve_for_session(None)
    r2 = proxy_config.resolve_for_session(None)
    assert r1.source == "default" and str(r1.location) == "de"
    assert r1.session_id != r2.session_id

    # Profile beats default and keeps its sticky id across sessions.
    r = proxy_config.resolve_for_session("work")
    assert r.source == "profile"
    assert str(r.location) == "us-ny"
    assert r.session_id == pinned.session_id
    assert f"-session-{pinned.session_id}" in r.proxy_url

    # Unpinned profile falls back to the default.
    assert proxy_config.resolve_for_session("other").source == "default"

    # vpn-style override beats everything.
    r = proxy_config.resolve_for_session("work", Location("jp"))
    assert r.source == "override" and str(r.location) == "jp"


def test_location_flag_pins_profile_on_first_use(_standalone):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import Location, ProxyError

    # First use: --profile fresh --location us-ny pins permanently.
    r = proxy_config.resolve_for_session("fresh", Location("us", "ny"), pin_profile=True)
    assert r.source == "profile"
    saved = proxy_config.load_config().profiles["fresh"]
    assert str(saved.location) == "us-ny"
    assert r.session_id == saved.session_id

    # Same location again is fine; a different one refuses.
    proxy_config.resolve_for_session("fresh", Location("us", "ny"), pin_profile=True)
    with pytest.raises(ProxyError, match="pinned to us-ny"):
        proxy_config.resolve_for_session("fresh", Location("de"), pin_profile=True)


def test_resolve_requires_credentials(_standalone, monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import Location, ProxyError

    proxy_config.set_default_location(Location("de"))
    for name in ("BRIGHTDATA_CUSTOMER_ID", "BRIGHTDATA_ZONE", "BRIGHTDATA_ZONE_PASSWORD"):
        monkeypatch.delenv(name)
    with pytest.raises(ProxyError, match="credentials are missing"):
        proxy_config.resolve_for_session(None)


def test_fail_closed_when_glass_down(tmp_path, monkeypatch):
    import httpx

    from silicon_browser import glass, proxy_config
    from silicon_browser.proxy import ProxyError

    config_file = tmp_path / ".glass.json"
    config_file.write_text(
        '{"server_url": "https://glass.example.com", "api_key": "scs_live_x"}'
    )
    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(config_file))

    def down(method, url, headers=None, json=None, timeout=None):
        raise httpx.ConnectError("boom")

    monkeypatch.setattr(httpx, "request", down)

    # Glass down + no cache: cannot know if a proxy is required -> refuse.
    with pytest.raises(ProxyError, match="no local proxy-config cache"):
        proxy_config.resolve_for_session(None)

    # Glass down + cache says a proxy IS configured -> refuse (fail closed).
    proxy_config._write_json(
        proxy_config._CACHE_FILE,
        {"default": {"country": "de"}, "profiles": {}},
    )
    with pytest.raises(ProxyError, match="Refusing to start"):
        proxy_config.resolve_for_session(None)

    # Glass down + cache says nothing was configured -> proceed unproxied.
    proxy_config._write_json(
        proxy_config._CACHE_FILE, {"default": None, "profiles": {}}
    )
    assert proxy_config.resolve_for_session(None) is None


def test_glass_config_fetch_updates_cache(tmp_path, monkeypatch):
    import httpx

    from silicon_browser import glass, proxy_config

    config_file = tmp_path / ".glass.json"
    config_file.write_text(
        '{"server_url": "https://glass.example.com", "api_key": "scs_live_x"}'
    )
    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(config_file))

    def fake_request(method, url, headers=None, json=None, timeout=None):
        assert url.endswith("/api/v1/silicons/me/browser-proxy")
        return httpx.Response(
            200,
            json={
                "default": {"country": "de"},
                "profiles": {"work": {"country": "us", "state": "ny", "session_id": "abc"}},
            },
            request=httpx.Request(method, url),
        )

    monkeypatch.setattr(httpx, "request", fake_request)
    config = proxy_config.load_config()
    assert str(config.default) == "de"
    assert config.profiles["work"].session_id == "abc"
    # The successful fetch is cached for fail-closed decisions later.
    cached = proxy_config.load_cached_config()
    assert cached is not None and str(cached.default) == "de"


def test_session_state_proxy_fields_roundtrip():
    from silicon_browser.state import SessionState

    st = SessionState(
        name="s",
        session_id="x",
        websocket_url="wss://x",
        proxy_location="us-ny",
        proxy_source="profile",
        proxy_session_id="abc",
    )
    st.save()
    loaded = SessionState.load("s")
    assert loaded.proxy_location == "us-ny"
    assert loaded.proxy_source == "profile"
    assert loaded.proxy_session_id == "abc"

    # State files written before the proxy feature load fine with defaults.
    import json

    from silicon_browser.state import _state_path

    path = _state_path("s")
    raw = json.loads(path.read_text())
    for legacy_missing in ("proxy_location", "proxy_source", "proxy_session_id"):
        raw.pop(legacy_missing)
    path.write_text(json.dumps(raw))
    legacy = SessionState.load("s")
    assert legacy is not None and legacy.proxy_location == ""

def test_profile_migrate_classifies_and_cleans(_standalone, monkeypatch):
    """Used = backing a live session -> migrated; everything else deleted."""
    from silicon_browser import profiles, proxy_config
    from silicon_browser.commands import proxy as proxy_cmds
    from silicon_browser.config import Options
    from silicon_browser.state import SessionState

    # Three profiles on disk; only "live_one" backs a live session.
    for name in ("live_one", "stale_one", "orphan"):
        profiles.save_context(name, {"cookies": [{"name": name}]})
    SessionState(name="s-live", session_id="live", websocket_url="wss://x",
                 profile="live_one").save()
    SessionState(name="s-stale", session_id="stale", websocket_url="wss://x",
                 profile="stale_one").save()

    # s-live is live, s-stale is not.
    def fake_live(name):
        return SessionState.load(name) if name == "s-live" else None

    swapped = {}

    def fake_swap(opts, override):
        swapped["session"] = opts.session
        swapped["profile"] = opts.profile
        return SessionState.load(opts.session)

    monkeypatch.setattr(proxy_cmds, "get_live_state", fake_live)
    monkeypatch.setattr(proxy_cmds, "swap_session_proxy", fake_swap)

    # Dry run changes nothing.
    proxy_cmds.cmd_profile_migrate(Options(), "in-mumbai", apply=False)
    assert set(profiles.list_profiles()) == {"live_one", "stale_one", "orphan"}
    assert not proxy_config.load_config().has_any()

    # Apply: live_one migrated + pinned; the other two deleted.
    proxy_cmds.cmd_profile_migrate(Options(), "in-mumbai", apply=True)
    assert profiles.list_profiles() == ["live_one"]
    assert swapped == {"session": "s-live", "profile": "live_one"}
    pinned = proxy_config.load_config().profiles
    assert str(pinned["live_one"].location) == "in-mumbai"
    assert "stale_one" not in pinned
