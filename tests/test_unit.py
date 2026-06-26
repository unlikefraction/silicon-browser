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

    importlib.reload(config)
    importlib.reload(state)
    importlib.reload(profiles)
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
