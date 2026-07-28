"""Branded Silicon Browser viewer URLs."""

from __future__ import annotations

import os
from urllib.parse import quote, urlencode

DEFAULT_INTERFACE_URL = "https://browser.teamofsilicons.com"
INTERFACE_URL_ENVS = (
    "SILICON_BROWSER_INTERFACE_URL",
    "SILICON_BROWSER_VIEWER_URL",
)


def get_interface_base_url() -> str:
    for name in INTERFACE_URL_ENVS:
        value = os.environ.get(name, "").strip()
        if value:
            return value.rstrip("/")
    return DEFAULT_INTERFACE_URL


def build_session_viewer_url(
    session_id: str,
    *,
    interactive: bool = True,
    target_id: str = "",
) -> str:
    params = {"interactive": "true" if interactive else "false"}
    if target_id:
        params["target"] = target_id
    query = urlencode(params)
    return f"{get_interface_base_url()}/s/{quote(session_id, safe='')}?{query}"
