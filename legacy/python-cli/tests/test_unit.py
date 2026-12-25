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
                }
            },
            request=httpx.Request(method, url),
        )

    monkeypatch.setattr(httpx, "request", fake_request)
    monkeypatch.delenv("BROWSERBASE_PROJECT_ID", raising=False)
    assert glass.fetch_api_key_from_glass() == "bb-from-glass"
    assert seen["method"] == "GET"
    assert seen["url"] == "https://glass.example.com/api/v1/silicons/me/provider-keys"
    assert seen["headers"]["X-Silicon-Key"] == "scs_live_x"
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


def test_profile_context_uses_glass_assignment_without_cli_profile(monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.session import _profile_context_id

    monkeypatch.setattr(proxy_config, "assigned_browserbase_context_id", lambda: "ctx_team")

    assert _profile_context_id(None) == "ctx_team"


def test_profile_context_without_assignment_or_name_is_ephemeral(monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.session import _profile_context_id

    monkeypatch.setattr(proxy_config, "assigned_browserbase_context_id", lambda: "")

    assert _profile_context_id(None) is None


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
    assert (
        _share_url("sess_123", True, "target-a")
        == "https://browser.teamofsilicons.com/s/sess_123"
        "?interactive=true&target=target-a"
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


def test_create_session_honors_context_override(monkeypatch):
    from silicon_browser import session
    from silicon_browser.config import Options

    class FakeClient:
        def __init__(self):
            self.payloads = []

        def create_session(self, payload):
            self.payloads.append(dict(payload))
            return {"id": "replacement", "connectUrl": "wss://replacement"}

        def get_debug_urls(self, session_id):
            return {}

    client = FakeClient()
    monkeypatch.setattr(session, "get_client", lambda: client)
    monkeypatch.setattr(
        session,
        "_profile_context_id",
        lambda profile: pytest.fail("profile lookup should be bypassed by the override"),
    )
    monkeypatch.setattr(session, "_resolve_egress", lambda opts: None)
    monkeypatch.setattr(session, "load_region", lambda: "", raising=False)

    state = session.create_session(
        Options(session="s"),
        context_override={"browserbase_context_id": "ctx-assigned"},
    )

    assert client.payloads[0]["browserSettings"]["context"] == {
        "id": "ctx-assigned",
        "persist": True,
    }
    assert state.context_id == "ctx-assigned"


def test_ensure_session_replaces_live_session_with_wrong_context(monkeypatch):
    from silicon_browser import session
    from silicon_browser.config import Options
    from silicon_browser.state import SessionState

    existing = SessionState(
        name="s",
        session_id="old",
        websocket_url="wss://old",
        context_id="ctx-old",
    )
    replacement = SessionState(
        name="s",
        session_id="new",
        websocket_url="wss://new",
        context_id="ctx-assigned",
    )
    released = []
    created = []

    monkeypatch.setattr(session, "_profile_context_id", lambda profile: "ctx-assigned")
    monkeypatch.setattr(session, "get_live_state", lambda name: existing)
    monkeypatch.setattr(session, "release_session", lambda name: released.append(name) or True)
    monkeypatch.setattr(
        session,
        "create_session",
        lambda opts, timeout_ms=None, **kwargs: created.append((timeout_ms, kwargs))
        or replacement,
    )

    result = session.ensure_session(Options(session="s"), timeout_ms=120_000)

    assert result is replacement
    assert released == ["s"]
    assert created == [
        (120_000, {"context_override": {"browserbase_context_id": "ctx-assigned"}})
    ]


def test_ensure_session_adopts_registry_after_releasing_legacy_writer(monkeypatch):
    from silicon_browser import proxy_config, session
    from silicon_browser.config import Options
    from silicon_browser.state import SessionState

    existing = SessionState(
        name="s",
        session_id="legacy",
        websocket_url="wss://legacy",
        context_id="ctx-assigned",
    )
    replacement = SessionState(
        name="s",
        session_id="canonical",
        websocket_url="wss://canonical",
        context_id="ctx-assigned",
        managed_by_glass=True,
    )
    released = []
    slept = []

    monkeypatch.setattr(session, "_profile_context_id", lambda profile: "ctx-assigned")
    monkeypatch.setattr(session, "get_live_state", lambda name: existing)
    monkeypatch.setattr(proxy_config, "is_glass_managed", lambda: True)
    monkeypatch.setattr(session, "release_session", lambda name: released.append(name) or True)
    monkeypatch.setattr(session.time, "sleep", lambda seconds: slept.append(seconds))
    monkeypatch.setattr(session, "create_session", lambda opts, timeout_ms=None: replacement)

    assert session.ensure_session(Options(session="s")) is replacement
    assert released == ["s"]
    assert slept == [session.CONTEXT_SETTLE_SECONDS]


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
        "_resolve_egress",
        lambda opts: pytest.fail("egress resolution should be bypassed"),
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


def test_open_never_silently_changes_egress_after_tunnel_failure(monkeypatch):
    from silicon_browser.commands import navigate
    from silicon_browser.config import Options
    from silicon_browser.state import SessionState

    opts = Options(session="s")
    proxied = SessionState(
        name="s",
        session_id="proxied",
        websocket_url="wss://proxied",
        timeout_ms=120_000,
        proxy_source="external",
    )

    monkeypatch.setattr(navigate, "ensure_session", lambda *args, **kwargs: proxied)
    monkeypatch.setattr(
        navigate,
        "_navigate",
        lambda state, target: (_ for _ in ()).throw(
            RuntimeError("net::ERR_TUNNEL_CONNECTION_FAILED")
        ),
    )

    with pytest.raises(RuntimeError, match="ERR_TUNNEL_CONNECTION_FAILED"):
        navigate.cmd_open(opts, "example.com")


def test_open_never_silently_retries_startup_without_proxy(monkeypatch):
    from silicon_browser.commands import navigate
    from silicon_browser.config import Options

    opts = Options(session="s", proxy="http://proxy.example:8080")
    monkeypatch.setattr(
        navigate,
        "ensure_session",
        lambda *args, **kwargs: (_ for _ in ()).throw(RuntimeError("Proxy tunnel failed")),
    )

    with pytest.raises(RuntimeError, match="Proxy tunnel failed"):
        navigate.cmd_open(opts, "example.com", timeout_minutes=2)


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
# Provider-neutral egress resolution
# ---------------------------------------------------------------------------
def test_egress_config_parses_supported_modes():
    from silicon_browser.proxy_config import EgressConfig

    assert EgressConfig.from_dict({}).mode == "direct"
    assert EgressConfig.from_dict({"mode": "browserbase"}).mode == "browserbase"
    external = EgressConfig.from_dict(
        {
            "mode": "external",
            "configured": True,
            "proxy_url": "http://user:pass@proxy.example:8080",
        }
    )
    assert external.mode == "external"
    assert external.configured is True
    assert external.proxy_url.endswith("proxy.example:8080")


@pytest.fixture
def _standalone(monkeypatch, tmp_path):
    """No .glass.json anywhere."""
    from silicon_browser import glass

    monkeypatch.setenv(glass.GLASS_CONFIG_ENV, str(tmp_path / "missing.json"))


def test_standalone_defaults_to_direct_egress(_standalone):
    from silicon_browser import proxy_config

    assert not proxy_config.is_glass_managed()
    assert proxy_config.load_config().has_any() is False
    assert proxy_config.resolve_for_session() is None


def test_config_from_dict_parses_assigned_profile():
    from silicon_browser.proxy_config import ProxyConfig

    cfg = ProxyConfig.from_dict({
        "assigned_profile": {
            "profile_id": "p1",
            "name": "team-browser",
            "provider": "browserbase",
        },
        "egress": {"mode": "browserbase", "configured": True},
    })
    assert cfg.assigned.profile_id == "p1"
    assert cfg.assigned.name == "team-browser"
    assert cfg.assigned.provider == "browserbase"
    assert cfg.egress.mode == "browserbase"
    assert cfg.has_any() is True


def test_config_parses_region_and_roundtrips():
    from silicon_browser.proxy_config import ProxyConfig

    cfg = ProxyConfig.from_dict({"region": "ap-southeast-1"})
    assert cfg.region == "ap-southeast-1"
    assert cfg.as_dict()["region"] == "ap-southeast-1"
    assert ProxyConfig.from_dict({}).region == ""


def test_resolve_browserbase_egress(_standalone, monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.proxy_config import EgressConfig, ProxyConfig

    cfg = ProxyConfig(egress=EgressConfig(mode="browserbase", configured=True))
    monkeypatch.setattr(proxy_config, "load_config", lambda: cfg)
    r = proxy_config.resolve_for_session()
    assert r.mode == "browserbase"
    assert r.proxy_url == ""


def test_resolve_external_egress(_standalone, monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.proxy_config import EgressConfig, ProxyConfig

    monkeypatch.setattr(
        proxy_config,
        "load_config",
        lambda: ProxyConfig(
            egress=EgressConfig(
                mode="external",
                configured=True,
                proxy_url="http://proxy.example:8080",
            )
        ),
    )
    resolved = proxy_config.resolve_for_session()
    assert resolved.mode == "external"
    assert resolved.proxy_url == "http://proxy.example:8080"


def test_resolve_external_requires_generic_url(_standalone, monkeypatch):
    from silicon_browser import proxy_config
    from silicon_browser.proxy import ProxyError
    from silicon_browser.proxy_config import EgressConfig, ProxyConfig

    monkeypatch.setattr(
        proxy_config,
        "load_config",
        lambda: ProxyConfig(
            egress=EgressConfig(mode="external", configured=False)
        ),
    )
    with pytest.raises(ProxyError, match="generic proxy URL"):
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

    # A cache is status-only: session creation always requires live Glass so a
    # route/context change can never happen silently.
    with pytest.raises(ProxyError, match="cannot verify browser egress"):
        proxy_config.resolve_for_session()

    proxy_config._write_json(
        proxy_config._CACHE_FILE,
        {"assigned_profile": None, "egress": {"mode": "direct"}},
    )
    with pytest.raises(ProxyError, match="Refusing to start"):
        proxy_config.resolve_for_session()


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
            json={
                "assigned_profile": {
                    "profile_id": "p1",
                    "name": "b",
                    "provider": "browserbase",
                },
                "region": "ap-southeast-1",
                "egress": {
                    "mode": "external",
                    "configured": True,
                    "proxy_url": "http://user:pass@proxy.example:8080",
                },
            },
            request=httpx.Request(method, url),
        )

    monkeypatch.setattr(httpx, "request", fake_request)
    config = proxy_config.load_config()
    assert config.assigned.profile_id == "p1"
    assert config.egress.proxy_url.endswith("proxy.example:8080")
    cached = proxy_config.load_cached_config()
    assert cached is not None
    assert cached.egress.mode == "external"
    assert cached.egress.proxy_url == ""  # secrets are never cached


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
        managed_by_glass=True,
    )
    assert "Glass-managed canonical egress" in describe_session_proxy(st, "s")

    manual = SessionState(
        name="s",
        session_id="x",
        websocket_url="wss://x",
        proxy_source="manual",
    )
    assert "external --proxy URL" in describe_session_proxy(manual, "s")
    assert "http://" not in describe_session_proxy(manual, "s")


def test_managed_session_state_roundtrip_keeps_tab_leases_and_refs():
    from silicon_browser.state import SessionState

    st = SessionState(
        name="shared",
        session_id="provider-session",
        websocket_url="wss://connect",
        managed_by_glass=True,
        registry_id="registry-1",
        generation=3,
        active_tab_ref="tab-a",
        tab_leases=[
            {
                "lease_id": "lease-a",
                "client_tab_id": "client-a",
                "tab_ref": "tab-a",
                "target_id": "target-a",
            }
        ],
        refs_by_tab={"tab-a": {"e1": {"xpath": "/html/body/a"}}},
    )
    st.save()
    loaded = SessionState.load("shared")
    assert loaded.managed_by_glass is True
    assert loaded.registry_id == "registry-1"
    assert loaded.tab_leases[0]["lease_id"] == "lease-a"
    assert loaded.tab_leases[0]["target_id"] == "target-a"
    assert loaded.refs_by_tab["tab-a"]["e1"]["xpath"] == "/html/body/a"


def _runtime_payload(*, lease_id="lease-a", tab_ref="tab-a", client_tab_id="client-a"):
    return {
        "managed": True,
        "registry_id": "registry-1",
        "generation": 1,
        "provider": "browserbase",
        "provider_profile_id": "context-1",
        "provider_session_id": "provider-session",
        "connect_url": "wss://connect.example/provider-session",
        "viewer_url": "https://live.example/provider-session",
        "status": "live",
        "created_at": "2026-07-17T00:00:00Z",
        "expires_at": "2026-07-17T06:00:00Z",
        "auth": {"state": "unknown", "url": "", "detail": ""},
        "lease": {
            "lease_id": lease_id,
            "client_session_name": "default",
            "client_tab_id": client_tab_id,
            "tab_ref": tab_ref,
            "expires_at": "2026-07-17T00:30:00Z",
        },
    }


def test_managed_session_is_acquired_from_glass_without_provider_client(monkeypatch):
    from silicon_browser import glass, session
    from silicon_browser.config import Options
    from silicon_browser.proxy_config import AssignedProfile

    monkeypatch.setattr(
        session,
        "_glass_assignment_for",
        lambda opts: AssignedProfile("context-1", "Team browser", "browserbase"),
    )
    monkeypatch.setattr(glass, "acquire_browser_tab", lambda *args: _runtime_payload())
    monkeypatch.setattr(
        session,
        "get_client",
        lambda: pytest.fail("managed sessions must not use a local provider key"),
    )

    state = session.create_session(Options(session="default"))
    assert state.managed_by_glass is True
    assert state.registry_id == "registry-1"
    assert state.context_id == "context-1"
    assert state.session_id == "provider-session"
    assert state.tab_leases[0]["lease_id"] == "lease-a"


def test_managed_session_heartbeats_every_owned_tab(monkeypatch):
    from silicon_browser import glass
    from silicon_browser.session import refresh_managed_session
    from silicon_browser.state import SessionState

    state = SessionState(
        name="default",
        session_id="provider-session",
        websocket_url="wss://connect.example/provider-session",
        managed_by_glass=True,
        active_tab_ref="tab-a",
        tab_leases=[
            {"lease_id": "lease-a", "client_tab_id": "client-a", "tab_ref": "tab-a"},
            {"lease_id": "lease-b", "client_tab_id": "client-b", "tab_ref": "tab-b"},
        ],
        tabs=[
            {"tab_ref": "tab-a", "title": "A", "url": "https://a.example"},
            {"tab_ref": "tab-b", "title": "B", "url": "https://b.example"},
        ],
    )
    calls = []

    def heartbeat(lease_id, **kwargs):
        calls.append((lease_id, kwargs["title"], kwargs["url"]))
        suffix = lease_id[-1]
        return _runtime_payload(
            lease_id=lease_id,
            tab_ref=f"tab-{suffix}",
            client_tab_id=f"client-{suffix}",
        )

    monkeypatch.setattr(glass, "heartbeat_browser_tab", heartbeat)
    refreshed = refresh_managed_session(state)
    assert refreshed is state
    assert calls == [
        ("lease-a", "A", "https://a.example"),
        ("lease-b", "B", "https://b.example"),
    ]
    assert len(state.tab_leases) == 2


def test_managed_runtime_refresh_preserves_local_target_binding():
    from silicon_browser.session import _update_managed_runtime
    from silicon_browser.state import SessionState

    state = SessionState(
        name="default",
        session_id="provider-session",
        websocket_url="wss://connect.example/provider-session",
        managed_by_glass=True,
        active_tab_ref="tab-a",
        tab_leases=[
            {
                "lease_id": "lease-a",
                "client_tab_id": "client-a",
                "tab_ref": "tab-a",
                "target_id": "target-a",
            }
        ],
    )

    _update_managed_runtime(state, _runtime_payload())

    assert state.tab_leases == [
        {
            "lease_id": "lease-a",
            "client_session_name": "default",
            "client_tab_id": "client-a",
            "tab_ref": "tab-a",
            "target_id": "target-a",
            "expires_at": "2026-07-17T00:30:00Z",
        }
    ]


def test_managed_release_closes_and_releases_only_owned_tabs(monkeypatch):
    from silicon_browser import browser, glass, session
    from silicon_browser.state import SessionState

    state = SessionState(
        name="default",
        session_id="provider-session",
        websocket_url="wss://connect.example/provider-session",
        managed_by_glass=True,
        tab_leases=[
            {"lease_id": "lease-a", "tab_ref": "tab-a"},
            {"lease_id": "lease-b", "tab_ref": "tab-b"},
        ],
    )
    state.save()
    closed = []
    released = []
    monkeypatch.setattr(browser, "close_owned_pages", lambda st: closed.append(st.name))
    monkeypatch.setattr(
        glass,
        "release_browser_tab",
        lambda lease_id, **kwargs: released.append(lease_id) or {"released": True},
    )
    monkeypatch.setattr(
        session,
        "get_client",
        lambda: pytest.fail("managed close must not release the provider directly"),
    )

    assert session.release_session("default") is True
    assert closed == ["default"]
    assert released == ["lease-a", "lease-b"]
    assert SessionState.load("default") is None


def test_activate_tab_preserves_per_tab_refs():
    from silicon_browser.browser import activate_tab
    from silicon_browser.state import SessionState

    state = SessionState(
        name="default",
        session_id="provider-session",
        websocket_url="wss://connect",
        managed_by_glass=True,
        active_tab_ref="tab-a",
        refs={"e1": {"xpath": "/a"}},
        refs_by_tab={"tab-b": {"e2": {"xpath": "/b"}}},
    )
    activate_tab(state, "tab-b", 1)
    assert state.refs_by_tab["tab-a"]["e1"]["xpath"] == "/a"
    assert state.refs["e2"]["xpath"] == "/b"
    assert state.active_tab == 1


def test_owned_pages_excludes_other_silicons_tabs():
    from silicon_browser.browser import owned_pages
    from silicon_browser.state import SessionState

    class Page:
        def __init__(self, tab_ref):
            self.tab_ref = tab_ref

        def evaluate(self, expression):
            return self.tab_ref

    own = Page("tab-a")
    other = Page("tab-other")
    unowned = Page("")
    context = type("Context", (), {"pages": [own, other, unowned]})()
    state = SessionState(
        name="default",
        session_id="provider-session",
        websocket_url="wss://connect",
        managed_by_glass=True,
        tab_leases=[{"lease_id": "lease-a", "tab_ref": "tab-a"}],
    )
    assert owned_pages(context, state) == [own]


def test_owned_page_survives_lost_window_name_when_target_is_stable():
    from silicon_browser.browser import _active_page, active_target_id, owned_pages
    from silicon_browser.state import SessionState

    class Page:
        def __init__(self, target_id, tab_ref=""):
            self.target_id = target_id
            self.tab_ref = tab_ref

        def evaluate(self, expression):
            return self.tab_ref

    class CDPSession:
        def __init__(self, target_id):
            self.target_id = target_id

        def send(self, method):
            assert method == "Target.getTargetInfo"
            return {"targetInfo": {"targetId": self.target_id}}

        def detach(self):
            pass

    class Context:
        def __init__(self, pages):
            self.pages = pages

        def new_cdp_session(self, page):
            return CDPSession(page.target_id)

        def new_page(self):
            pytest.fail("stable target ownership must not create a replacement blank page")

    aws = Page("target-a")  # Chrome/AWS cleared window.name during navigation.
    other = Page("target-other", "tab-a")  # A stale/spoofed DOM marker is ignored.
    context = Context([aws, other])
    state = SessionState(
        name="default",
        session_id="provider-session",
        websocket_url="wss://connect",
        managed_by_glass=True,
        active_tab_ref="tab-a",
        tab_leases=[
            {
                "lease_id": "lease-a",
                "tab_ref": "tab-a",
                "target_id": "target-a",
            }
        ],
    )

    assert owned_pages(context, state) == [aws]
    assert _active_page(context, state) is aws
    assert active_target_id(state) == "target-a"


def test_legacy_window_name_is_migrated_to_target_id_once():
    from silicon_browser.browser import owned_pages
    from silicon_browser.state import SessionState

    class Page:
        def __init__(self, target_id, tab_ref):
            self.target_id = target_id
            self.tab_ref = tab_ref

        def evaluate(self, expression):
            return self.tab_ref

    class CDPSession:
        def __init__(self, target_id):
            self.target_id = target_id

        def send(self, method):
            return {"targetInfo": {"targetId": self.target_id}}

        def detach(self):
            pass

    class Context:
        def __init__(self, pages):
            self.pages = pages

        def new_cdp_session(self, page):
            return CDPSession(page.target_id)

    legacy = Page("target-a", "tab-a")
    context = Context([legacy])
    state = SessionState(
        name="default",
        session_id="provider-session",
        websocket_url="wss://connect",
        managed_by_glass=True,
        tab_leases=[{"lease_id": "lease-a", "tab_ref": "tab-a"}],
    )

    assert owned_pages(context, state) == [legacy]
    assert state.tab_leases[0]["target_id"] == "target-a"

    # Once bound, changing the page-controlled marker cannot transfer ownership.
    legacy.tab_ref = "tab-other"
    assert owned_pages(context, state) == [legacy]


def test_popup_inherits_ownership_only_from_an_owned_opener(monkeypatch):
    from silicon_browser import session
    from silicon_browser.browser import adopt_owned_popups, owned_pages
    from silicon_browser.state import SessionState

    class Page:
        def __init__(self, target_id, opener=None):
            self.target_id = target_id
            self._opener = opener
            self.tab_ref = ""

        def evaluate(self, expression, value=None):
            if value is not None:
                self.tab_ref = value
                return None
            return self.tab_ref

        def opener(self):
            return self._opener

    class CDPSession:
        def __init__(self, target_id):
            self.target_id = target_id

        def send(self, method):
            return {"targetInfo": {"targetId": self.target_id}}

        def detach(self):
            pass

    class Context:
        def __init__(self, pages):
            self.pages = pages

        def new_cdp_session(self, page):
            return CDPSession(page.target_id)

    parent = Page("target-parent")
    popup = Page("target-popup", opener=parent)
    unrelated = Page("target-unrelated")
    context = Context([parent, popup, unrelated])
    state = SessionState(
        name="default",
        session_id="provider-session",
        websocket_url="wss://connect",
        managed_by_glass=True,
        active_tab_ref="tab-parent",
        tab_leases=[
            {
                "lease_id": "lease-parent",
                "tab_ref": "tab-parent",
                "target_id": "target-parent",
            }
        ],
    )

    def acquire(st):
        lease = {
            "lease_id": "lease-popup",
            "tab_ref": "tab-popup",
            "target_id": "",
        }
        st.tab_leases.append(lease)
        return lease

    monkeypatch.setattr(session, "acquire_managed_tab", acquire)

    assert adopt_owned_popups(context, state) == [popup]
    assert owned_pages(context, state) == [parent, popup]
    assert state.active_tab_ref == "tab-popup"
    assert state.tab_leases[-1]["target_id"] == "target-popup"
    assert unrelated not in owned_pages(context, state)
