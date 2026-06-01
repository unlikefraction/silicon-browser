"""Thin wrapper around the Steel SDK so the rest of the code stays decoupled."""

from __future__ import annotations

from functools import lru_cache

from steel import Steel

from .config import get_api_key, get_base_url


@lru_cache(maxsize=1)
def get_client() -> Steel:
    """Return a cached Steel client built from environment configuration."""
    kwargs: dict = {"steel_api_key": get_api_key()}
    base_url = get_base_url()
    if base_url:
        kwargs["base_url"] = base_url
    return Steel(**kwargs)
