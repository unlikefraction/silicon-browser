"""Bright Data residential proxy support.

A proxy "location" pins where a browser session appears to be. Bright Data
encodes everything — zone, geo targeting, and IP stickiness — in the proxy
username, so building a proxy is pure string construction:

    http://brd-customer-<id>-zone-<zone>-country-us-state-ny-city-newyork
        -session-<sid>:<password>@brd.superproxy.io:33335

Locations are written as ``country[-state][-city]`` (e.g. ``us``, ``us-ny``,
``us-ny-newyork``). A two-letter token after the country is a state; anything
longer is a city. City names are lowercase with no spaces, per Bright Data.

Profiles carry a persistent ``session`` id so they keep the same exit IP for
as long as that residential peer stays online (best-effort stickiness).
"""

from __future__ import annotations

import os
import re
import secrets
from dataclasses import dataclass

BRIGHTDATA_HOST = "brd.superproxy.io"
BRIGHTDATA_PORT = 33335

BRIGHTDATA_CUSTOMER_ID_ENV = "BRIGHTDATA_CUSTOMER_ID"
BRIGHTDATA_ZONE_ENV = "BRIGHTDATA_ZONE"
BRIGHTDATA_ZONE_PASSWORD_ENV = "BRIGHTDATA_ZONE_PASSWORD"

_TOKEN = re.compile(r"^[a-z0-9]+$")


class ProxyError(Exception):
    """Raised for proxy configuration problems surfaced to the user."""


def is_proxy_tunnel_failure(exc: BaseException) -> bool:
    """Return whether an error indicates that the configured proxy could not connect."""
    message = str(exc).lower()
    return any(
        marker in message
        for marker in (
            "err_tunnel_connection_failed",
            "err_proxy_connection_failed",
            "proxy tunnel failed",
            "proxy connection failed",
            "tunnel failed",
            "tunneling socket could not be established",
        )
    )


# ---------------------------------------------------------------------------
# Locations
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class Location:
    """A geo target: country (ISO 3166-1 alpha-2) with optional state/city."""

    country: str
    state: str = ""
    city: str = ""

    def __str__(self) -> str:
        return "-".join(p for p in (self.country, self.state, self.city) if p)

    def as_dict(self) -> dict[str, str]:
        return {"country": self.country, "state": self.state, "city": self.city}

    @classmethod
    def from_dict(cls, data: dict) -> "Location | None":
        country = str(data.get("country") or "").strip().lower()
        if not country:
            return None
        return cls(
            country=country,
            state=str(data.get("state") or "").strip().lower(),
            city=str(data.get("city") or "").strip().lower(),
        )


def parse_location(spec: str, *, allow_unknown_city: bool = False) -> Location:
    """Parse ``country[-state][-city]`` (e.g. ``us``, ``us-ny-newyork``).

    A two-letter token after the country is a state code; a longer token is a
    city. City names follow Bright Data's form: lowercase, no spaces
    (``newyork``, ``sanfrancisco``).
    """
    tokens = [t for t in spec.strip().lower().split("-") if t]
    if not tokens:
        raise ProxyError("Empty location. Use country[-state][-city], e.g. us-ny-newyork.")
    for t in tokens:
        if not _TOKEN.match(t):
            raise ProxyError(f"Invalid location token '{t}': letters/digits only.")

    country = tokens[0]
    if len(country) != 2 or not country.isalpha():
        raise ProxyError(
            f"'{country}' is not a 2-letter country code. "
            "Use country[-state][-city], e.g. us, de, us-ny-newyork."
        )

    state, city = "", ""
    for t in tokens[1:]:
        if len(t) == 2 and t.isalpha() and not state and not city:
            state = t
        elif not city:
            city = t
        else:
            raise ProxyError(
                f"Too many parts in location '{spec}'. "
                "Expected country[-state][-city], e.g. us-ny-newyork."
            )

    # Validate against the known dataset so Bright Data doesn't silently fail
    # on a country/city it has no peers for.
    from . import locations as _loc

    if not _loc.is_country(country):
        valid = ", ".join(
            f"{code} ({_loc.country_name(code)})" for code in sorted(_loc.GEO_COUNTRIES)
        )
        raise ProxyError(
            f"'{country}' is not a known country.\n"
            f"  Valid countries: {valid}"
        )
    if city and not allow_unknown_city and city not in _loc.known_cities(country):
        cities = _loc.known_cities(country)
        listed = ", ".join(f"{country}-{c}" for c in cities) if cities else "(none listed)"
        raise ProxyError(
            f"'{city}' isn't a known Bright Data city for '{country}' "
            f"({_loc.country_name(country)}). Bright Data may have no peers there "
            "and the session would fail to route.\n"
            f"  Valid options for '{country}': {country} (country-wide), {listed}\n"
            f"  Or pass --any-city to try '{spec}' anyway."
        )

    return Location(country=country, state=state, city=city)


def mint_session_id() -> str:
    """A fresh Bright Data session id (stickiness token, not a secret)."""
    return secrets.token_hex(6)


# ---------------------------------------------------------------------------
# Credentials + URL construction
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class BrightDataCredentials:
    customer_id: str
    zone: str
    zone_password: str


def get_credentials() -> BrightDataCredentials | None:
    """Bright Data credentials from the environment, or None if unset.

    On silicon boxes the stemcell exports these from Glass provider-keys; the
    CLI's Glass fallback (config.get_api_key path) also populates them when it
    fetches keys. Standalone users set them in ~/.silicon-browser/config.env.
    """
    customer = os.environ.get(BRIGHTDATA_CUSTOMER_ID_ENV, "").strip()
    zone = os.environ.get(BRIGHTDATA_ZONE_ENV, "").strip()
    password = os.environ.get(BRIGHTDATA_ZONE_PASSWORD_ENV, "").strip()
    if customer and zone and password:
        return BrightDataCredentials(customer, zone, password)
    return None


def build_proxy_url(
    creds: BrightDataCredentials,
    location: Location,
    session_id: str = "",
) -> str:
    """Construct the Bright Data proxy URL for a location.

    ``session_id`` pins the exit IP: the same id routes to the same residential
    peer while it stays online. Omit it for per-request IP rotation.
    """
    username = f"brd-customer-{creds.customer_id}-zone-{creds.zone}"
    username += f"-country-{location.country}"
    if location.state:
        username += f"-state-{location.state}"
    if location.city:
        username += f"-city-{location.city}"
    if session_id:
        username += f"-session-{session_id}"
    return f"http://{username}:{creds.zone_password}@{BRIGHTDATA_HOST}:{BRIGHTDATA_PORT}"
