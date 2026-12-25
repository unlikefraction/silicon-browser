"""Browserbase REST client used by Silicon Browser.

The public Python SDK is intentionally avoided here so the CLI can keep a small
surface and map Browserbase responses into our existing session state model.
"""

from __future__ import annotations

from functools import lru_cache
from pathlib import Path
from typing import Any
from urllib.parse import urlencode

import httpx

from .config import get_api_key, get_base_url, get_project_id

DEFAULT_BROWSERBASE_API_URL = "https://api.browserbase.com"


class BrowserbaseError(Exception):
    """Raised when Browserbase rejects a request or cannot be reached."""


class BrowserbaseClient:
    """Small wrapper around the Browserbase v1 API."""

    def __init__(
        self,
        *,
        api_key: str,
        base_url: str | None = None,
        project_id: str | None = None,
    ) -> None:
        self.api_key = api_key
        self.base_url = (base_url or DEFAULT_BROWSERBASE_API_URL).rstrip("/")
        self.project_id = project_id

    def _headers(self, extra: dict[str, str] | None = None) -> dict[str, str]:
        headers = {"X-BB-API-Key": self.api_key}
        if extra:
            headers.update(extra)
        return headers

    def _request(
        self,
        method: str,
        path: str,
        *,
        json_body: dict[str, Any] | None = None,
        files: dict[str, Any] | None = None,
        headers: dict[str, str] | None = None,
        timeout: float = 60,
    ) -> httpx.Response:
        request_headers = self._headers(
            headers if files else {"Content-Type": "application/json", **(headers or {})}
        )
        try:
            response = httpx.request(
                method,
                f"{self.base_url}{path}",
                headers=request_headers,
                json=json_body,
                files=files,
                timeout=timeout,
            )
            response.raise_for_status()
            return response
        except httpx.HTTPStatusError as exc:
            detail = exc.response.text.strip()
            try:
                body = exc.response.json()
                detail = body.get("message") or body.get("detail") or detail
            except Exception:  # noqa: BLE001
                pass
            raise BrowserbaseError(
                f"Browserbase returned {exc.response.status_code}"
                + (f": {detail}" if detail else "")
            ) from exc
        except httpx.HTTPError as exc:
            raise BrowserbaseError(f"Could not reach Browserbase: {exc}") from exc

    def create_session(self, payload: dict[str, Any]) -> dict[str, Any]:
        body = dict(payload)
        if self.project_id and "projectId" not in body:
            body["projectId"] = self.project_id
        return self._request("POST", "/v1/sessions", json_body=body).json()

    def list_sessions(self) -> list[dict[str, Any]]:
        data = self._request("GET", "/v1/sessions").json()
        if isinstance(data, list):
            return data
        if isinstance(data, dict):
            sessions = data.get("sessions") or data.get("data") or []
            return sessions if isinstance(sessions, list) else []
        return []

    def get_session(self, session_id: str) -> dict[str, Any]:
        return self._request("GET", f"/v1/sessions/{session_id}").json()

    def release_session(self, session_id: str) -> dict[str, Any]:
        body: dict[str, Any] = {"status": "REQUEST_RELEASE"}
        if self.project_id:
            body["projectId"] = self.project_id
        return self._request("POST", f"/v1/sessions/{session_id}", json_body=body).json()

    def get_debug_urls(self, session_id: str) -> dict[str, Any]:
        return self._request("GET", f"/v1/sessions/{session_id}/debug").json()

    def create_context(self) -> dict[str, Any]:
        body: dict[str, Any] = {}
        if self.project_id:
            body["projectId"] = self.project_id
        return self._request("POST", "/v1/contexts", json_body=body).json()

    def upload_session_file(
        self,
        session_id: str,
        source: Path,
        *,
        filename: str | None = None,
    ) -> dict[str, Any]:
        with source.open("rb") as fh:
            files = {"file": (filename or source.name, fh)}
            response = self._request(
                "POST",
                f"/v1/sessions/{session_id}/uploads",
                files=files,
                timeout=120,
            )
        return response.json()

    def download_session_archive(self, session_id: str, output: Path) -> None:
        downloads = self.list_downloads(session_id)
        import zipfile

        output.parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED) as archive:
            for item in downloads:
                download_id = str(item.get("id") or "")
                filename = str(item.get("filename") or download_id or "download")
                if not download_id:
                    continue
                archive.writestr(filename, self.get_download_bytes(download_id))

    def list_downloads(self, session_id: str) -> list[dict[str, Any]]:
        out: list[dict[str, Any]] = []
        limit = 100
        offset = 0
        while True:
            query = urlencode({"sessionId": session_id, "limit": limit, "offset": offset})
            data = self._request("GET", f"/v1/downloads?{query}").json()
            downloads = data.get("downloads") if isinstance(data, dict) else None
            if not isinstance(downloads, list) or not downloads:
                break
            out.extend(downloads)
            total = int(data.get("total") or len(out))
            if len(out) >= total or len(downloads) < limit:
                break
            offset += limit
        return out

    def get_download_bytes(self, download_id: str) -> bytes:
        response = self._request(
            "GET",
            f"/v1/downloads/{download_id}",
            headers={"Accept": "application/octet-stream"},
            timeout=120,
        )
        return response.content

    def download_file(self, download_id: str, output: Path) -> None:
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_bytes(self.get_download_bytes(download_id))


@lru_cache(maxsize=1)
def get_client() -> BrowserbaseClient:
    """Return a cached Browserbase client built from environment configuration."""
    return BrowserbaseClient(
        api_key=get_api_key(),
        base_url=get_base_url(),
        project_id=get_project_id(),
    )
