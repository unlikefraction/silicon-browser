"""Steel Files API commands: session files, global files, and file inputs."""

from __future__ import annotations

import json
import uuid
from datetime import datetime
from pathlib import Path
from typing import Any
from urllib.parse import quote, urlparse

import httpx
from rich.table import Table

from ..config import Options, get_api_key
from ..output import console, fail, info, success
from ..refs import RefError, resolve
from ..session import get_live_state
from ..steel_client import get_client
from ._common import page_for


DOWNLOADS_DIR = Path.cwd()


def _session_state_or_fail(opts: Options):
    state = get_live_state(opts.session)
    if state is None:
        fail(
            f"No active session named '{opts.session}'. "
            "Start one with `silicon-browser open <url>`."
        )
    return state


def _base_url() -> str:
    return str(get_client().base_url).rstrip("/")


def _headers() -> dict[str, str]:
    return {"steel-api-key": get_api_key()}


def _is_url(source: str) -> bool:
    parsed = urlparse(source)
    return parsed.scheme in {"http", "https"} and bool(parsed.netloc)


def _relative_file_path(path: str) -> str:
    """Return the Files API relative path for a listed/global/session path."""
    p = path.strip()
    if p.startswith("/files/"):
        p = p[len("/files/") :]
    elif p.startswith("files/"):
        p = p[len("files/") :]
    return p.lstrip("/")


def _session_file_path(path: str) -> str:
    """Return a browser-VM path usable with file inputs."""
    p = path.strip()
    if p.startswith("/files/"):
        return p
    if p.startswith("files/"):
        return "/" + p
    return "/files/" + p.lstrip("/")


def _url_path(path: str) -> str:
    return quote(_relative_file_path(path), safe="/")


def _default_output_path(remote_path: str, suffix: str | None = None) -> Path:
    name = Path(_relative_file_path(remote_path)).name or "download"
    if suffix and not name.endswith(suffix):
        name += suffix
    return DOWNLOADS_DIR / name


def _fmt_size(size: int | float | None) -> str:
    if size is None:
        return "-"
    value = float(size)
    for unit in ("B", "KB", "MB", "GB"):
        if value < 1024 or unit == "GB":
            if unit == "B":
                return f"{int(value)} {unit}"
            return f"{value:.1f} {unit}"
        value /= 1024
    return f"{value:.1f} GB"


def _fmt_time(value: Any) -> str:
    if not value:
        return "-"
    if isinstance(value, datetime):
        return value.astimezone().strftime("%Y-%m-%d %H:%M:%S %Z")
    return str(value)


def _as_dict(file_obj: Any) -> dict[str, Any]:
    if hasattr(file_obj, "model_dump"):
        data = file_obj.model_dump(by_alias=True)
    elif isinstance(file_obj, dict):
        data = dict(file_obj)
    else:
        data = {
            "path": getattr(file_obj, "path", ""),
            "size": getattr(file_obj, "size", None),
            "lastModified": getattr(file_obj, "last_modified", None),
        }
    if "last_modified" in data and "lastModified" not in data:
        data["lastModified"] = data.pop("last_modified")
    return data


def _files_data(files_obj: Any) -> list[dict[str, Any]]:
    data = getattr(files_obj, "data", files_obj)
    if data is None:
        return []
    return [_as_dict(item) for item in data]


def _print_file(file_obj: Any) -> None:
    data = _as_dict(file_obj)
    success(f"Uploaded [bold]{data.get('path', '')}[/bold]")
    if data.get("size") is not None:
        info(f"  size: {_fmt_size(data.get('size'))}")


def _print_files(files_obj: Any, as_json: bool) -> None:
    rows = _files_data(files_obj)
    if as_json:
        console.print_json(json.dumps(rows, default=str))
        return
    if not rows:
        info("No files.")
        return
    table = Table(show_header=True, header_style="bold", box=None)
    table.add_column("Path")
    table.add_column("Size", justify="right")
    table.add_column("Last modified")
    for row in rows:
        table.add_row(
            str(row.get("path", "")),
            _fmt_size(row.get("size")),
            _fmt_time(row.get("lastModified")),
        )
    console.print(table)


def _raise_http_failure(exc: httpx.HTTPError) -> None:
    if isinstance(exc, httpx.HTTPStatusError):
        detail = exc.response.text.strip()
        msg = f"Steel Files API returned {exc.response.status_code}"
        if detail:
            msg += f": {detail}"
        fail(msg)
    fail(f"Steel Files API request failed: {exc}")


def _upload(
    endpoint: str,
    source: str,
    remote_path: str | None,
) -> dict[str, Any]:
    """Upload local bytes, an absolute URL, or a global file path via multipart."""
    local = Path(source).expanduser()
    opened = None
    try:
        multipart: dict[str, Any] = {}
        if local.exists():
            if not local.is_file():
                fail(f"Upload source is not a file: {local}")
            opened = local.open("rb")
            multipart["file"] = (local.name, opened)
        else:
            # Steel accepts an absolute URL or a global file path string here.
            multipart["file"] = (None, source)
            if not _is_url(source) and not source.strip():
                fail("Upload source cannot be empty.")
        if remote_path:
            multipart["path"] = (None, remote_path)
        response = httpx.post(
            endpoint,
            headers=_headers(),
            files=multipart,
            timeout=120,
        )
        response.raise_for_status()
        return response.json()
    except httpx.HTTPError as exc:
        _raise_http_failure(exc)
        raise AssertionError("unreachable")
    finally:
        if opened is not None:
            opened.close()


def _download(endpoint: str, output_path: Path) -> None:
    try:
        with httpx.stream("GET", endpoint, headers=_headers(), timeout=120) as response:
            response.raise_for_status()
            output_path.parent.mkdir(parents=True, exist_ok=True)
            with output_path.open("wb") as fh:
                for chunk in response.iter_bytes():
                    fh.write(chunk)
    except httpx.HTTPError as exc:
        _raise_http_failure(exc)


def _delete(endpoint: str) -> None:
    try:
        response = httpx.delete(endpoint, headers=_headers(), timeout=60)
        response.raise_for_status()
    except httpx.HTTPError as exc:
        _raise_http_failure(exc)


def cmd_session_files_list(opts: Options, as_json: bool) -> None:
    state = _session_state_or_fail(opts)
    files = get_client().sessions.files.list(state.session_id)
    _print_files(files, as_json)


def cmd_session_file_upload(opts: Options, source: str, path: str | None) -> None:
    state = _session_state_or_fail(opts)
    uploaded = _upload(
        f"{_base_url()}/v1/sessions/{state.session_id}/files",
        source,
        path,
    )
    _print_file(uploaded)
    info("  use with file input: " + _session_file_path(str(uploaded.get("path", ""))))


def cmd_session_file_download(
    opts: Options,
    remote_path: str,
    output: str | None,
) -> None:
    state = _session_state_or_fail(opts)
    out_path = Path(output).expanduser() if output else _default_output_path(remote_path)
    _download(
        f"{_base_url()}/v1/sessions/{state.session_id}/files/{_url_path(remote_path)}",
        out_path,
    )
    success(f"Downloaded [bold]{remote_path}[/bold] → [bold]{out_path}[/bold]")


def cmd_session_file_archive(opts: Options, output: str | None) -> None:
    state = _session_state_or_fail(opts)
    out_path = Path(output).expanduser() if output else Path(f"{opts.session}-files.zip")
    _download(f"{_base_url()}/v1/sessions/{state.session_id}/files.zip", out_path)
    success(f"Downloaded session archive → [bold]{out_path}[/bold]")


def cmd_session_file_delete(opts: Options, remote_path: str) -> None:
    state = _session_state_or_fail(opts)
    _delete(f"{_base_url()}/v1/sessions/{state.session_id}/files/{_url_path(remote_path)}")
    success(f"Deleted [bold]{remote_path}[/bold] from session '{opts.session}'.")


def cmd_session_files_clear(opts: Options) -> None:
    state = _session_state_or_fail(opts)
    _delete(f"{_base_url()}/v1/sessions/{state.session_id}/files")
    success(f"Deleted all files from session '{opts.session}'.")


def cmd_global_files_list(as_json: bool) -> None:
    files = get_client().files.list()
    _print_files(files, as_json)


def cmd_global_file_upload(source: str, path: str | None) -> None:
    uploaded = _upload(f"{_base_url()}/v1/files", source, path)
    _print_file(uploaded)


def cmd_global_file_download(remote_path: str, output: str | None) -> None:
    out_path = Path(output).expanduser() if output else _default_output_path(remote_path)
    _download(f"{_base_url()}/v1/files/{_url_path(remote_path)}", out_path)
    success(f"Downloaded [bold]{remote_path}[/bold] → [bold]{out_path}[/bold]")


def cmd_global_file_delete(remote_path: str) -> None:
    _delete(f"{_base_url()}/v1/files/{_url_path(remote_path)}")
    success(f"Deleted [bold]{remote_path}[/bold] from global storage.")


def cmd_file_input(opts: Options, ref: str, paths: list[str]) -> None:
    if not paths:
        fail("Provide at least one session file path.")
        return
    session_paths = [_session_file_path(path) for path in paths]
    with page_for(opts) as conn:
        try:
            loc = resolve(conn.page, conn.state, ref)
        except RefError as exc:
            fail(str(exc))
            return
        is_file_input = loc.evaluate(
            """el => el instanceof HTMLInputElement && el.type === 'file'"""
        )
        if not is_file_input:
            fail(f"@{ref.lstrip('@')} is not an <input type=\"file\"> element.")
            return

        marker = f"silicon-file-input-{uuid.uuid4().hex}"
        loc.evaluate(
            """(el, marker) => el.setAttribute('data-silicon-file-input', marker)""",
            marker,
        )
        cdp = conn.context.new_cdp_session(conn.page)
        try:
            document = cdp.send("DOM.getDocument")
            node = cdp.send(
                "DOM.querySelector",
                {
                    "nodeId": document["root"]["nodeId"],
                    "selector": f'[data-silicon-file-input="{marker}"]',
                },
            )
            node_id = node.get("nodeId")
            if not node_id:
                fail(f"Could not resolve @{ref.lstrip('@')} for file input binding.")
                return
            cdp.send("DOM.setFileInputFiles", {"nodeId": node_id, "files": session_paths})
        finally:
            try:
                loc.evaluate("""el => el.removeAttribute('data-silicon-file-input')""")
            except Exception:  # noqa: BLE001
                pass
    success(f"Set @{ref.lstrip('@')} to {len(session_paths)} file(s).")
