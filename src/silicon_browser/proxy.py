"""Provider-neutral browser egress helpers."""

from __future__ import annotations


class ProxyError(Exception):
    """Raised for browser-egress configuration problems."""


def is_proxy_tunnel_failure(exc: BaseException) -> bool:
    """Return whether an external proxy tunnel could not be established."""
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
