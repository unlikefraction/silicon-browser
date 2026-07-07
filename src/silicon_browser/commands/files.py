"""Browserbase session file commands and file inputs."""

from __future__ import annotations

import json
import uuid
from datetime import datetime
from pathlib import Path
from typing import Any
from urllib.parse import quote, urlparse

from rich.table import Table

from ..browserbase_client import BrowserbaseError, get_client
from ..config import Options
from ..output import console, fail, info, success
from ..refs import RefError, resolve
from ..session import get_live_state
from ._common import page_for


DOWNLOADS_DIR = Path.cwd()
UPLOADS_DIR = "/tmp/.uploads"
LEGACY_UPLOADS_DIR = "/tmp/uploads"


def _session_state_or_fail(opts: Options):
    state = get_live_state(opts.session)
    if state is None:
        fail(
            f"No active session named '{opts.session}'. "
            "Start one with `silicon-browser open <url>`."
        )
    return state


def _is_url(source: str) -> bool:
    parsed = urlparse(source)
    return parsed.scheme in {"http", "https"} and bool(parsed.netloc)


def _relative_file_path(path: str) -> str:
    """Return the relative filename for tracked upload/download paths."""
    p = path.strip()
    if p.startswith(f"{UPLOADS_DIR}/"):
        p = p[len(f"{UPLOADS_DIR}/") :]
    elif p.startswith(f"{LEGACY_UPLOADS_DIR}/"):
        p = p[len(f"{LEGACY_UPLOADS_DIR}/") :]
    elif p.startswith("uploads/"):
        p = p[len("uploads/") :]
    elif p.startswith("/files/"):
        p = p[len("/files/") :]
    elif p.startswith("files/"):
        p = p[len("files/") :]
    return p.lstrip("/")


def _session_file_path(path: str) -> str:
    """Return a browser-VM path usable with file inputs."""
    p = path.strip()
    if p.startswith(f"{UPLOADS_DIR}/"):
        return p
    if p.startswith(f"{LEGACY_UPLOADS_DIR}/"):
        p = p[len(f"{LEGACY_UPLOADS_DIR}/") :]
        return f"{UPLOADS_DIR}/" + p.lstrip("/")
    if p.startswith("uploads/"):
        p = p[len("uploads/") :]
        return f"{UPLOADS_DIR}/" + p.lstrip("/")
    if p.startswith("/files/") or p.startswith("files/"):
        p = _relative_file_path(p)
    return f"{UPLOADS_DIR}/" + p.lstrip("/")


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


def _download_rows(session_id: str) -> list[dict[str, Any]]:
    downloads = get_client().list_downloads(session_id)
    rows: list[dict[str, Any]] = []
    for item in downloads:
        filename = str(item.get("filename") or item.get("id") or "download")
        rows.append(
            {
                "path": f"/downloads/{filename}",
                "id": item.get("id"),
                "size": item.get("size"),
                "lastModified": item.get("createdAt"),
            }
        )
    return rows


def _find_download(session_id: str, remote_path: str) -> dict[str, Any] | None:
    needle = remote_path.strip()
    if needle.startswith("/downloads/"):
        needle = needle[len("/downloads/") :]
    if needle.startswith("downloads/"):
        needle = needle[len("downloads/") :]
    needle_name = Path(needle).name
    for item in get_client().list_downloads(session_id):
        if needle and needle == str(item.get("id") or ""):
            return item
        if needle_name and needle_name == str(item.get("filename") or ""):
            return item
    return None


def _upload_session_file(
    session_id: str,
    source: str,
    remote_path: str | None,
) -> dict[str, Any]:
    """Upload local bytes into a Browserbase session."""
    local = Path(source).expanduser()
    if _is_url(source):
        fail("Browserbase session uploads require a local file path; URL uploads are not supported.")
    if not local.exists():
        fail(f"Upload source does not exist: {local}")
    if not local.is_file():
        fail(f"Upload source is not a file: {local}")
    filename = Path(remote_path).name if remote_path else local.name
    if not filename:
        fail("Remote upload path must include a filename.")
    try:
        get_client().upload_session_file(session_id, local, filename=filename)
    except BrowserbaseError as exc:
        fail(str(exc))
    remote = f"{UPLOADS_DIR}/{filename}"
    stat = local.stat()
    return {
        "path": remote,
        "size": stat.st_size,
        "lastModified": datetime.fromtimestamp(stat.st_mtime).astimezone().isoformat(),
    }


def cmd_session_files_list(opts: Options, as_json: bool) -> None:
    state = _session_state_or_fail(opts)
    try:
        rows = [*state.uploaded_files, *_download_rows(state.session_id)]
    except BrowserbaseError as exc:
        fail(str(exc))
        return
    _print_files(rows, as_json)


def cmd_session_file_upload(opts: Options, source: str, path: str | None) -> None:
    state = _session_state_or_fail(opts)
    uploaded = _upload_session_file(state.session_id, source, path)
    state.uploaded_files = [
        item for item in state.uploaded_files if item.get("path") != uploaded.get("path")
    ]
    state.uploaded_files.append(uploaded)
    state.save()
    _print_file(uploaded)
    info("  use with file input: " + _session_file_path(str(uploaded.get("path", ""))))


def cmd_session_file_download(
    opts: Options,
    remote_path: str,
    output: str | None,
) -> None:
    state = _session_state_or_fail(opts)
    try:
        download = _find_download(state.session_id, remote_path)
        if not download:
            fail(f"No Browserbase download found for '{remote_path}'.")
            return
        filename = str(download.get("filename") or download.get("id") or "download")
        out_path = Path(output).expanduser() if output else _default_output_path(filename)
        get_client().download_file(str(download["id"]), out_path)
    except BrowserbaseError as exc:
        fail(str(exc))
        return
    success(f"Downloaded [bold]{remote_path}[/bold] → [bold]{out_path}[/bold]")


def cmd_session_file_archive(opts: Options, output: str | None) -> None:
    state = _session_state_or_fail(opts)
    out_path = Path(output).expanduser() if output else Path(f"{opts.session}-files.zip")
    try:
        get_client().download_session_archive(state.session_id, out_path)
    except BrowserbaseError as exc:
        fail(str(exc))
    success(f"Downloaded session archive → [bold]{out_path}[/bold]")


def cmd_session_file_delete(opts: Options, remote_path: str) -> None:
    state = _session_state_or_fail(opts)
    path = _session_file_path(remote_path)
    before = len(state.uploaded_files)
    state.uploaded_files = [item for item in state.uploaded_files if item.get("path") != path]
    state.save()
    if len(state.uploaded_files) == before:
        info(f"No tracked upload [bold]{remote_path}[/bold] in session '{opts.session}'.")
    else:
        success(f"Forgot tracked upload [bold]{remote_path}[/bold] from session '{opts.session}'.")


def cmd_session_files_clear(opts: Options) -> None:
    state = _session_state_or_fail(opts)
    state.uploaded_files = []
    state.save()
    success(f"Cleared tracked uploads for session '{opts.session}'.")


def cmd_global_files_list(as_json: bool) -> None:
    fail("Browserbase does not provide provider-global file storage.")


def cmd_global_file_upload(source: str, path: str | None) -> None:
    fail("Browserbase does not provide provider-global file storage.")


def cmd_global_file_download(remote_path: str, output: str | None) -> None:
    fail("Browserbase does not provide provider-global file storage.")


def cmd_global_file_delete(remote_path: str) -> None:
    fail("Browserbase does not provide provider-global file storage.")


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
