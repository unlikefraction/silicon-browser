"""Unit tests for pure logic (no network / no provider calls)."""

import os

import pytest

# Point state/profile storage at a temp dir before importing config-derived paths.
os.environ.setdefault("BROWSERBASE_API_KEY", "bb-test-key")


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
        tabs=[{"index": 0, "title": "Example Domain", "url": "https://example.com/"}],
    )
    st.save()
    loaded = SessionState.load("work")
    assert loaded is not None
    assert loaded.session_id == "abc"
    assert loaded.active_tab == 2
    assert loaded.tabs[0]["title"] == "Example Domain"
    assert loaded.refs["e1"]["xpath"] == "/html/body/a[1]"
    assert "work" in SessionState.list_names()
    SessionState.delete("work")
    assert SessionState.load("work") is None


def test_state_load_missing():
    from silicon_browser.state import SessionState

    assert SessionState.load("nope") is None


def test_api_key_prefers_neutral_env(monkeypatch):
    from silicon_browser import config

    monkeypatch.setenv("BROWSERBASE_API_KEY", "bb-key")
    monkeypatch.setenv("SILICON_BROWSER_API_KEY", "neutral-key")
    assert config.get_api_key() == "neutral-key"

    monkeypatch.delenv("SILICON_BROWSER_API_KEY")
    assert config.get_api_key() == "bb-key"

    monkeypatch.delenv("BROWSERBASE_API_KEY")
    with pytest.raises(config.ConfigError):
        config.get_api_key()


def test_api_key_falls_back_to_glass(monkeypatch):
    from silicon_browser import config, glass

    monkeypatch.delenv("BROWSERBASE_API_KEY", raising=False)
    monkeypatch.delenv("SILICON_BROWSER_API_KEY", raising=False)
    monkeypatch.setattr(glass, "fetch_api_key_from_glass", lambda: "glass-key")
    assert config.get_api_key() == "glass-key"
    # The fetched key is cached in the environment for this invocation.
    assert os.environ["SILICON_BROWSER_API_KEY"] == "glass-key"


def test_api_key_missing_everywhere(monkeypatch):
    from silicon_browser import config, glass

    monkeypatch.delenv("BROWSERBASE_API_KEY", raising=False)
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
                    "BROWSERBASE_API_KEY": "bb-from-glass",
                    "BROWSERBASE_PROJECT_ID": "proj-123",
                    "BRIGHTDATA_ZONE": "resi1",
                }
            },
            request=httpx.Request(method, url),
        )

    monkeypatch.setattr(httpx, "request", fake_request)
    monkeypatch.delenv("BRIGHTDATA_ZONE", raising=False)
    monkeypatch.delenv("BROWSERBASE_PROJECT_ID", raising=False)
    assert glass.fetch_api_key_from_glass() == "bb-from-glass"
    assert seen["method"] == "GET"
    assert seen["url"] == "https://glass.example.com/api/v1/silicons/me/provider-keys"
    assert seen["headers"]["X-Silicon-Key"] == "scs_live_x"
    # Bright Data creds ride along into the environment for proxy support.
    assert os.environ["BRIGHTDATA_ZONE"] == "resi1"
    assert os.environ["BROWSERBASE_PROJECT_ID"] == "proj-123"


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


def test_browser_session_lifecycle_is_reported_to_glass(monkeypatch):
    import httpx

    from silicon_browser import glass
    from silicon_browser.state import SessionState

    requests = []
    monkeypatch.setattr(
        glass,
        "_load_identity",
        lambda: ("https://glass.example.com", "silicon-key"),
    )

    def fake_request(method, url, headers=None, json=None, timeout=None):
        requests.append((method, url, headers, json))
        return httpx.Response(200, json={}, request=httpx.Request(method, url))

    monkeypatch.setattr(httpx, "request", fake_request)
    state = SessionState(
        name="research",
        session_id="bb-session",
        websocket_url="wss://browserbase.example",
        session_viewer_url="https://browser.example/s/bb-session",
        profile="work",
        proxy_location="us",
        proxy_source="profile",
        created_at="2026-07-11T09:00:00Z",
        tabs=[{"index": 0, "title": "Example Domain", "url": "https://example.com/"}],
    )

    assert glass.report_browser_session(
        state,
        initial_url="https://example.com",
        final_url="https://example.com/home",
        title="Example",
    )
    assert glass.complete_browser_session(state, ended_at="2026-07-11T10:00:00Z")

    assert requests[0][0:2] == (
        "POST",
        "https://glass.example.com/api/v1/silicons/me/browser-sessions",
    )
    assert requests[0][3]["provider_session_id"] == "bb-session"
    assert requests[0][3]["title"] == "Example"
    assert requests[0][3]["tabs"][0]["title"] == "Example Domain"
    assert requests[1][1].endswith(
        "/api/v1/silicons/me/browser-sessions/bb-session/complete"
    )
    assert requests[1][3]["ended_at"] == "2026-07-11T10:00:00Z"
    assert requests[1][3]["tabs"][0]["url"] == "https://example.com/"


def test_tab_metadata_captures_titles_and_urls():
    from silicon_browser.browser import _tab_metadata

    class Page:
        def __init__(self, title, url):
            self._title = title
            self.url = url

        def title(self):
            return self._title

    context = type(
        "Context",
        (),
        {
            "pages": [
                Page("Example Domain", "https://example.com/"),
                Page("IANA-managed Reserved Domains", "https://www.iana.org/help/example-domains"),
            ]
        },
    )()

    assert _tab_metadata(context) == [
        {"index": 0, "title": "Example Domain", "url": "https://example.com/"},
        {
            "index": 1,
            "title": "IANA-managed Reserved Domains",
            "url": "https://www.iana.org/help/example-domains",
        },
    ]


def test_profile_roundtrip():
    from silicon_browser import profiles

    assert profiles.load_context("p1") is None
    profiles.save_context("p1", {"cookies": [{"name": "a"}]})
    ctx = profiles.load_context("p1")
    assert ctx == {"cookies": [{"name": "a"}]}
    assert "p1" in profiles.list_profiles()
    assert profiles.delete_profile("p1") is True
    assert profiles.delete_profile("p1") is False


def test_profile_context_prefers_glass_assigned(monkeypatch):
    from silicon_browser import profiles, proxy_config
    from silicon_browser.session import _profile_context_id

    # The local profile already has its own context…
    profiles.save_browserbase_context_id("silicon", "ctx_local")
    # …but Glass assigned a team context: it wins and is saved locally.
    monkeypatch.setattr(proxy_config, "assigned_browserbase_context_id", lambda: "ctx_team")
    assert _profile_context_id("silicon") == "ctx_team"
    assert profiles.load_browserbase_context_id("silicon") == "ctx_team"

    # No assignment → the saved local id is used as before.
    monkeypatch.setattr(proxy_config, "assigned_browserbase_context_id", lambda: "")
    assert _profile_context_id("silicon") == "ctx_team"


def test_interactive_url():
    from silicon_browser.commands.share import _interactive_url

    base = "https://viewer.example.com/session/x"
    assert _interactive_url(base, True) == base + "?interactive=true&showControls=true"
    assert _interactive_url(base, False) == base + "?interactive=false"
    # Respects an existing query string.
    q = base + "?foo=1"
    assert _interactive_url(q, True) == q + "&interactive=true&showControls=true"


def test_share_url_adds_interaction_params(monkeypatch):
    from silicon_browser.commands.share import _share_url

    monkeypatch.delenv("SILICON_BROWSER_INTERFACE_URL", raising=False)
    monkeypatch.delenv("SILICON_BROWSER_VIEWER_URL", raising=False)
    assert (
        _share_url("sess_123", True)
        == "https://browser.teamofsilicons.com/s/sess_123?interactive=true"
    )
    assert (
        _share_url("sess_123", False)
        == "https://browser.teamofsilicons.com/s/sess_123?interactive=false"
    )


def test_share_without_existing_session_requires_new(monkeypatch):
    from silicon_browser.config import Options
    from silicon_browser.commands import share

    created = []
    monkeypatch.setattr(share, "get_live_state", lambda _name: None)
    monkeypatch.setattr(share, "create_session", lambda *args, **kwargs: created.append(1))

    with pytest.raises(SystemExit):
        share.cmd_share(Options(session="missing"), None, False, False)

    assert created == []


def test_build_create_kwargs():
    from silicon_browser.config import Options
    from silicon_browser.session import _build_create_kwargs

    opts = Options(session="s", proxy="http://p", user_agent="UA", solve_captcha=True)
    kw = _build_create_kwargs(opts, 60000, "ctx-1")
    assert kw["timeout"] == 60
    assert kw["keepAlive"] is True
    assert kw["browserSettings"]["viewport"] == {"width": 1280, "height": 800}
    assert kw["browserSettings"]["solveCaptchas"] is True
    assert kw["browserSettings"]["context"] == {"id": "ctx-1", "persist": True}
    assert kw["proxies"][0] == {"type": "external", "server": "http://p"}

    bare = _build_create_kwargs(Options(session="s"), 1000, None)
    assert bare["timeout"] == 60
    assert "context" not in bare["browserSettings"]
    assert "proxies" not in bare


def test_browserbase_timeout_clamps():
    from silicon_browser.session import _timeout_seconds

    assert _timeout_seconds(180 * 60 * 1000, False) == 180 * 60
    assert _timeout_seconds(10 * 1000, False) == 60
    assert _timeout_seconds(10 * 60 * 60 * 1000, False) == 6 * 60 * 60


def test_create_session_can_explicitly_bypass_proxy(monkeypatch):
    from silicon_browser import session
    from silicon_browser.config import Options

    class FakeClient:
        def __init__(self):
            self.payloads = []

        def create_session(self, payload):
            self.payloads.append(dict(payload))
            return {"id": "direct", "connectUrl": "wss://direct"}

        def get_debug_urls(self, session_id):
            return {}

    client = FakeClient()
    monkeypatch.setattr(session, "get_client", lambda: client)
    monkeypatch.setattr(session, "_profile_context_id", lambda profile: None)
    monkeypatch.setattr(
        session,
        "_resolve_proxy",
        lambda opts, override: pytest.fail("proxy resolution should be bypassed"),
    )

    state = session.create_session(
        Options(session="s", proxy="http://proxy.example:8080"),
        without_proxy=True,
    )

    assert len(client.payloads) == 1
    assert "proxies" not in client.payloads[0]
    assert state.session_id == "direct"
    assert state.proxy_location == ""
    assert state.proxy_source == ""
    assert state.proxy_session_id == ""


def test_normalize_url():
    from silicon_browser.commands.navigate import _normalize_url

    assert _normalize_url("example.com") == "https://example.com"
    assert _normalize_url("https://x.com") == "https://x.com"
    assert _normalize_url("about:blank") == "about:blank"


def test_proxy_tunnel_failure_detection():
    from silicon_browser.proxy import is_proxy_tunnel_failure

    assert is_proxy_tunnel_failure(RuntimeError("net::ERR_TUNNEL_CONNECTION_FAILED"))
    assert is_proxy_tunnel_failure(RuntimeError("Proxy tunnel failed"))
    assert is_proxy_tunnel_failure(RuntimeError("ERR_PROXY_CONNECTION_FAILED"))
    assert not is_proxy_tunnel_failure(RuntimeError("net::ERR_NAME_NOT_RESOLVED"))


def test_open_retries_without_proxy_after_tunnel_failure(monkeypatch):
    from silicon_browser.commands import navigate
    from silicon_browser.config import Options
    from silicon_browser.state import SessionState

    opts = Options(session="s")
    proxied = SessionState(
        name="s",
        session_id="proxied",
        websocket_url="wss://proxied",
        timeout_ms=120_000,
        proxy_location="us",
        proxy_source="default",
    )
    direct = SessionState(
        name="s",
        session_id="direct",
        websocket_url="wss://direct",
    )
    navigated = []
    created = []
    released = []

    monkeypatch.setattr(navigate, "ensure_session", lambda *args, **kwargs: proxied)

    def fake_navigate(state, target):
        navigated.append((state.session_id, target))
        if state is proxied:
            raise RuntimeError("net::ERR_TUNNEL_CONNECTION_FAILED")
        return "Example", target

    def fake_create(opts, **kwargs):
        created.append(kwargs)
        return direct

    monkeypatch.setattr(navigate, "_navigate", fake_navigate)
    monkeypatch.setattr(navigate, "create_session", fake_create)
    monkeypatch.setattr(navigate, "release_session", lambda name: released.append(name))

    navigate.cmd_open(opts, "example.com")

    assert navigated == [
        ("proxied", "https://example.com"),
        ("direct", "https://example.com"),
    ]
    assert created == [{"timeout_ms": 120_000, "without_proxy": True}]
    assert released == ["s"]


def test_open_retries_without_proxy_when_session_startup_tunnel_fails(monkeypatch):
    from silicon_browser.commands import navigate
    from silicon_browser.config import Options
    from silicon_browser.state import SessionState

    opts = Options(session="s", proxy="http://proxy.example:8080")
    direct = SessionState(
        name="s",
        session_id="direct",
        websocket_url="wss://direct",
    )
    created = []

    def fail_start(*args, **kwargs):
        raise RuntimeError("Proxy tunnel failed")

    monkeypatch.setattr(navigate, "ensure_session", fail_start)
    monkeypatch.setattr(
        navigate,
        "create_session",
        lambda opts, **kwargs: created.append(kwargs) or direct,
    )
    monkeypatch.setattr(
        navigate,
        "_navigate",
        lambda state, target: ("Example", target),
    )

    navigate.cmd_open(opts, "example.com", timeout_minutes=2)

    assert created == [{"timeout_ms": 120_000, "without_proxy": True}]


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
    assert _session_file_path("report.csv") == "/tmp/.uploads/report.csv"
    assert _session_file_path("uploads/report.csv") == "/tmp/.uploads/report.csv"
    assert _session_file_path("/tmp/uploads/report.csv") == "/tmp/.uploads/report.csv"
    assert _session_file_path("/tmp/.uploads/report.csv") == "/tmp/.uploads/report.csv"
    assert _session_file_path("files/report.csv") == "/tmp/.uploads/report.csv"
    assert _session_file_path("/files/report.csv") == "/tmp/.uploads/report.csv"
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


def test_local_default_roundtrip(_standalone):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import Location

    assert not proxy_config.is_glass_managed()
    assert proxy_config.load_config().has_any() is False

    proxy_config.set_default_location(Location("de"))
    config = proxy_config.load_config()
    assert str(config.default) == "de"
    assert config.assigned is None

    proxy_config.set_default_location(None)
    assert proxy_config.load_config().has_any() is False


def test_config_from_dict_parses_assigned_profile():
    from silicon_browser.proxy_config import ProxyConfig

    cfg = ProxyConfig.from_dict({
        "default": {"country": "de"},
        "assigned_profile": {
            "profile_id": "p1", "name": "team-browser",
            "location": {"country": "in", "city": "mumbai"}, "session_id": "abc",
        },
    })
    assert str(cfg.default) == "de"
    assert cfg.assigned.profile_id == "p1"
    assert cfg.assigned.name == "team-browser"
    assert str(cfg.assigned.location) == "in-mumbai"
    assert cfg.assigned.session_id == "abc"
    assert cfg.has_any() is True


def test_config_parses_region_and_roundtrips():
    from silicon_browser.proxy_config import ProxyConfig

    cfg = ProxyConfig.from_dict({"region": "ap-southeast-1"})
    assert cfg.region == "ap-southeast-1"
    assert cfg.as_dict()["region"] == "ap-southeast-1"
    assert ProxyConfig.from_dict({}).region == ""


def test_resolve_precedence_profile_over_default(_standalone, monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import Location
    from silicon_browser.proxy_config import AssignedProfile, ProxyConfig

    # Craft a resolved config as Glass would return it.
    cfg = ProxyConfig(
        default=Location("de"),
        assigned=AssignedProfile("p1", "team-browser", location=Location("in", city="mumbai"), session_id="stick1"),
    )
    monkeypatch.setattr(proxy_config, "load_config", lambda: cfg)

    # Assigned profile beats the default; keeps its sticky id.
    r = proxy_config.resolve_for_session()
    assert r.source == "profile" and str(r.location) == "in-mumbai"
    assert r.session_id == "stick1"
    assert "-session-stick1" in r.proxy_url

    # Session override beats everything.
    r = proxy_config.resolve_for_session(Location("jp"))
    assert r.source == "override" and str(r.location) == "jp"


def test_resolve_falls_back_to_default(_standalone, monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import Location
    from silicon_browser.proxy_config import ProxyConfig

    # No assigned profile -> team default; fresh session id each time.
    monkeypatch.setattr(proxy_config, "load_config", lambda: ProxyConfig(default=Location("de")))
    r1 = proxy_config.resolve_for_session()
    r2 = proxy_config.resolve_for_session()
    assert r1.source == "default" and str(r1.location) == "de"
    assert r1.session_id != r2.session_id

    # Assigned profile with no location -> still falls back to default.
    from silicon_browser.proxy_config import AssignedProfile
    monkeypatch.setattr(proxy_config, "load_config",
                        lambda: ProxyConfig(default=Location("de"),
                                            assigned=AssignedProfile("p1", "x", location=None, session_id="")))
    assert proxy_config.resolve_for_session().source == "default"

    # Nothing configured -> no proxy.
    monkeypatch.setattr(proxy_config, "load_config", lambda: ProxyConfig())
    assert proxy_config.resolve_for_session() is None


def test_resolve_requires_credentials(_standalone, monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import Location, ProxyError
    from silicon_browser.proxy_config import ProxyConfig

    monkeypatch.setattr(proxy_config, "load_config", lambda: ProxyConfig(default=Location("de")))
    for name in ("BRIGHTDATA_CUSTOMER_ID", "BRIGHTDATA_ZONE", "BRIGHTDATA_ZONE_PASSWORD"):
        monkeypatch.delenv(name)
    with pytest.raises(ProxyError, match="credentials are missing"):
        proxy_config.resolve_for_session()


def test_fail_closed_when_glass_down(tmp_path, monkeypatch):
    import httpx

    from silicon_browser import glass, proxy_config
    from silicon_browser.proxy import ProxyError

    config_file = tmp_path / ".glass.json"
    config_file.write_text('{"server_url": "https://glass.example.com", "api_key": "scs_live_x"}')
    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(config_file))

    def down(method, url, headers=None, json=None, timeout=None):
        raise httpx.ConnectError("boom")

    monkeypatch.setattr(httpx, "request", down)

    # Glass down + no cache -> refuse (can't tell if a proxy is required).
    with pytest.raises(ProxyError, match="no local proxy-config cache"):
        proxy_config.resolve_for_session()

    # Glass down + cache has a proxy -> refuse (fail closed).
    proxy_config._write_json(proxy_config._CACHE_FILE, {"default": {"country": "de"}, "assigned_profile": None})
    with pytest.raises(ProxyError, match="Refusing to start"):
        proxy_config.resolve_for_session()

    # Glass down + cache says nothing configured -> proceed unproxied.
    proxy_config._write_json(proxy_config._CACHE_FILE, {"default": None, "assigned_profile": None})
    assert proxy_config.resolve_for_session() is None


def test_glass_config_fetch_updates_cache(tmp_path, monkeypatch):
    import httpx

    from silicon_browser import glass, proxy_config

    config_file = tmp_path / ".glass.json"
    config_file.write_text('{"server_url": "https://glass.example.com", "api_key": "scs_live_x"}')
    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(config_file))

    def fake_request(method, url, headers=None, json=None, timeout=None):
        assert url.endswith("/api/v1/silicons/me/browser-proxy")
        return httpx.Response(
            200,
            json={"default": {"country": "de"},
                  "assigned_profile": {"profile_id": "p1", "name": "b",
                                       "location": {"country": "us", "state": "ny"}, "session_id": "abc"}},
            request=httpx.Request(method, url),
        )

    monkeypatch.setattr(httpx, "request", fake_request)
    config = proxy_config.load_config()
    assert str(config.default) == "de"
    assert config.assigned.session_id == "abc"
    assert str(config.assigned.location) == "us-ny"
    cached = proxy_config.load_cached_config()
    assert cached is not None and str(cached.default) == "de"


def test_session_state_proxy_fields_roundtrip():
    from silicon_browser.state import SessionState

    st = SessionState(name="s", session_id="x", websocket_url="wss://x",
                      proxy_location="in-mumbai", proxy_source="profile", proxy_session_id="abc")
    st.save()
    loaded = SessionState.load("s")
    assert loaded.proxy_location == "in-mumbai"
    assert loaded.proxy_source == "profile"

    # Pre-proxy state files load fine with defaults.
    import json

    from silicon_browser.state import _state_path

    path = _state_path("s")
    raw = json.loads(path.read_text())
    for k in ("proxy_location", "proxy_source", "proxy_session_id"):
        raw.pop(k)
    path.write_text(json.dumps(raw))
    legacy = SessionState.load("s")
    assert legacy is not None and legacy.proxy_location == ""


def test_describe_session_proxy():
    from silicon_browser.commands.proxy import describe_session_proxy
    from silicon_browser.state import SessionState

    assert describe_session_proxy(None, "s") == "session 's': [dim]not running[/dim]"

    st = SessionState(
        name="s",
        session_id="x",
        websocket_url="wss://x",
        proxy_location="in-mumbai",
        proxy_source="profile",
        proxy_session_id="stick1",
    )
    assert describe_session_proxy(st, "s") == "session 's': in-mumbai ([dim]profile, ip:stick1[/dim])"

    manual = SessionState(
        name="s",
        session_id="x",
        websocket_url="wss://x",
        proxy_source="manual",
    )
    assert "manual --proxy URL" in describe_session_proxy(manual, "s")
    assert "http://" not in describe_session_proxy(manual, "s")


def test_parse_location_validates_country_and_city():
    from silicon_browser.proxy import ProxyError, parse_location

    # Valid: known country + known city.
    assert str(parse_location("in-mumbai")) == "in-mumbai"
    assert str(parse_location("in-bengaluru")) == "in-bengaluru"
    assert str(parse_location("in")) == "in"  # country-only always fine

    # Unknown country -> rejected.
    with pytest.raises(ProxyError, match="not a known country"):
        parse_location("xx-somewhere")

    # Unknown city (in-una) -> rejected with a helpful message.
    with pytest.raises(ProxyError, match="isn't a known Bright Data city"):
        parse_location("in-una")
    # bangalore (wrong spelling) is caught too.
    with pytest.raises(ProxyError, match="isn't a known Bright Data city"):
        parse_location("in-bangalore")

    # --any-city bypass allows an uncurated city.
    assert str(parse_location("in-una", allow_unknown_city=True)) == "in-una"


def test_cli_dataset_matches_glass_snapshot():
    # Guards against the CLI dataset silently drifting from a sane baseline.
    from silicon_browser import locations

    assert locations.is_country("in") and locations.is_country("us")
    assert "bengaluru" in locations.known_cities("in")
    assert "bangalore" not in locations.known_cities("in")
    assert locations.country_name("in") == "India"
