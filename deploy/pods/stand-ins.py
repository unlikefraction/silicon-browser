#!/usr/bin/env python3
"""Stand-ins for every outside service that the Browser backend talks to.

One program, no packages. It plays Silicon Accounts, Browser Use, TinyFish, S3 and Lambda on
127.0.0.1, each on its own port, and a remote browser. Everything in it is invented.

  python3 stand-ins.py          starts all of them. "ready" is printed when they answer.

Settings for a server which should use them (these are the usual ports):

  SILICON_ACCOUNTS_BACKEND_URL=http://127.0.0.1:9101   ACCOUNTS_APP_ID=browser
  ACCOUNTS_APP_SECRET=sa_app_stand-in                  ACCOUNTS_WEBHOOK_SECRET=whsec_stand-in
  BROWSER_USE_API_URL=http://127.0.0.1:9102            BROWSER_USE_API_KEY=any
  TINYFISH_SEARCH_URL=http://127.0.0.1:9103/search     TINYFISH_API_KEYS=any
  TINYFISH_FETCH_URL=http://127.0.0.1:9103/fetch
  AWS_ENDPOINT_URL_S3=http://127.0.0.1:9104            AWS_ACCESS_KEY_ID=stand-in
  AWS_ENDPOINT_URL_LAMBDA=http://127.0.0.1:9105        AWS_SECRET_ACCESS_KEY=stand-in
  SB_RECORDINGS_BUCKET=any   SB_RECORDINGS_COMPRESSOR=any

People: alice, bob, carol, dave (Carbons, c:alice ...), scout, helper (Silicons, si:scout ...),
dora (a Carbon with an account in an organization, c:dora.acme-c56d03).
Alice, Bob and Scout are in the group north, the others in the group south.

  Access token        test.alice.token               works at once, for as long as this runs
  Short-lived token   slt_alice-ANYTHING             works once, for POST /api/v1/auth/exchange
  Refresh token       sar_alice-ANYTHING             works once, for POST /api/v1/auth/refresh

Control address, http://127.0.0.1:9100, JSON in and out:

  GET  /calls?service=browser-use&match=PATCH     what the server asked: METHOD PATH is searched for "match"
  POST /behave  {"service":"browser-use","match":"PATCH /api/v3/browsers","status":500,"times":1}
       next answers: "status", "body", "headers" instead of the work; "after":true does the work first;
       "drop":true hangs up; "delay":2 waits first. "times" is 1 unless given. "about":"TEXT" only plans for
       requests with this text in the body.
  POST /reset                                     forget the calls and the planned behaviour
  GET  /browsers?session=SESSION_ID               browsers at Browser Use, with "stops": how often each was stopped
  POST /browsers {"recording":"at-stop"}          when browsers started from now on have a video: at-stop, later (at
                                                  the next look) or never
  POST /people  {"name":"bob","status":"suspended","tokens":false}      take access away; "active", true gives it back
  POST /webhook {"to":"http://127.0.0.1:8080/webhooks/accounts","type":"membership.access_removed","name":"bob"}
       sends a signed Accounts event and returns the answer. "event_id" repeats one, "secret" signs with another
       key, "age":400 makes it old, "signature" and "app_id" replace these.
  GET  /objects                                   what is in S3
  POST /objects {"key":"recordings/archive/ID.mp4","age_days":2,"restore":"ready"}
       make or change one: "restore" is ongoing, ready or none; "delete":true removes it.
  GET  /cdp                                       open control connections, by browser
"""

import argparse
import base64
import hashlib
import hmac
import json
import re
import secrets
import ssl
import struct
import sys
import threading
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request
import uuid
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

APP = "browser"
PEOPLE = {
    name: {"uuid": f"{number:08x}-0000-4000-8000-0000000000{number:02x}", "id": f"{prefix}:{name}", "kind": kind,
           "group": group, "status": "active", "tokens": True}
    for number, (name, prefix, kind, group) in enumerate([
        ("alice", "c", "carbon", "north"), ("bob", "c", "carbon", "north"), ("carol", "c", "carbon", "south"),
        ("dave", "c", "carbon", "south"), ("scout", "si", "silicon", "north"), ("helper", "si", "silicon", "south"),
        ("dora", "c", "carbon", "south"),
    ], start=0xA1)
}
PEOPLE["dora"]["id"] = "c:dora.acme-c56d03"   # the account which somebody has in an organization
LOCK = threading.RLock()
CALLS, PLANS = [], []
TOKENS, USED, CODES = {}, set(), {}
PROFILES, BROWSERS, OBJECTS, CONNECTIONS = {}, {}, {}, {}
OPTIONS = argparse.Namespace()
MODE = {"recording": "at-stop"}


def now():
    return datetime.now(timezone.utc)


def stamp(at):
    return at.strftime("%Y-%m-%dT%H:%M:%SZ")


class Answer(Exception):
    """An answer. Raising it from anywhere ends the request."""

    def __init__(self, status, body=None, headers=None):
        super().__init__(status)
        self.status, self.body, self.headers = status, body, headers or {}


# --- Silicon Accounts ----------------------------------------------------------------------------


def person(name):
    if name not in PEOPLE:
        raise Answer(400, {"error": "invalid_grant"})
    return PEOPLE[name]


def access_token(name, seconds=1800):
    part = lambda value: base64.urlsafe_b64encode(json.dumps(value).encode()).decode().rstrip("=")
    claims = {"iss": OPTIONS.issuer, "sub": PEOPLE[name]["uuid"], "jti": secrets.token_hex(8)}
    token = f"{part({'alg': 'none', 'stand-in': True})}.{part(claims)}.{secrets.token_hex(16)}"
    TOKENS[token] = {"name": name, "exp": int(time.time()) + seconds}
    return token


def accounts(request):
    path, form = request.path, request.form
    if path == "/.well-known/openid-configuration":
        return {"issuer": OPTIONS.issuer, "authorization_endpoint": f"http://127.0.0.1:{OPTIONS.accounts}/authorize"}
    if path.endswith("/authorize"):
        # The sign-in page. It signs in ?person=NAME without a question.
        query = request.query
        code = f"sac_{query.get('person', 'alice')}-{secrets.token_hex(8)}"
        CODES[code] = query
        back = urllib.parse.urlencode({"code": code, "state": query["state"]})
        raise Answer(302, None, {"location": f"{query['redirect_uri']}?{back}"})
    secret = base64.b64encode(f"{APP}:{OPTIONS.app_secret}".encode()).decode()
    if request.headers.get("authorization") != f"Basic {secret}":
        raise Answer(401, {"error": "invalid_client"})
    if path == "/v1/oauth/introspect":
        return introspect(form.get("token", ""))
    if path == "/v1/oauth/token":
        return sign_in(form)
    if path == "/v1/oauth/revoke":
        TOKENS.pop(form.get("token"), None)
        return {}
    if found := re.fullmatch(r"/v1/accounts/(by-id/)?(.+)", path):
        field = "id" if found[1] else "uuid"
        for account in PEOPLE.values():
            if account[field] == found[2]:
                return {name: account[name] for name in ("uuid", "id", "kind", "status")}
        raise Answer(404, {"error": {"code": "account_not_found", "message": "no such account"}})
    raise Answer(404, {"error": "not_found"})


def introspect(token):
    if fixed := re.fullmatch(r"test\.([a-z]+)\.token", token):
        known = {"name": fixed[1], "exp": int(time.time()) + 1800} if fixed[1] in PEOPLE else None
    else:
        known = TOKENS.get(token)
    if not known or known["exp"] <= time.time():
        return {"active": False}
    account = PEOPLE[known["name"]]
    if not account["tokens"] or account["status"] != "active":
        return {"active": False}
    return {"active": True, "iss": OPTIONS.issuer, "sub": account["uuid"], "aud": APP, "client_id": APP,
            "exp": known["exp"], "nbf": int(time.time()) - 5, "kind": account["kind"], "id": account["id"],
            "membership_id": f"{APP}:{account['uuid']}", "scope": "profile", "token_type": "access_token"}


def sign_in(form):
    grant = form.get("grant_type")
    field = {"urn:silicon:params:oauth:grant-type:slt": "slt", "refresh_token": "refresh_token",
             "authorization_code": "code"}.get(grant)
    if not field:
        raise Answer(400, {"error": "unsupported_grant_type"})
    token = form.get(field, "")
    found = re.fullmatch(r"(slt|sar|sac)_([a-z]+)-.+", token)
    with LOCK:
        if not found or token in USED:
            raise Answer(400, {"error": "invalid_grant"})
        USED.add(token)
    account = person(found[2])
    if not account["tokens"] or account["status"] != "active":
        raise Answer(400, {"error": "invalid_grant"})
    if grant == "authorization_code":
        asked = CODES.pop(token, None)
        digest = hashlib.sha256(form.get("code_verifier", "").encode()).digest()
        challenge = base64.urlsafe_b64encode(digest).decode().rstrip("=")
        if not asked or asked["code_challenge"] != challenge or asked["redirect_uri"] != form.get("redirect_uri"):
            raise Answer(400, {"error": "invalid_grant"})
    membership = f"{APP}:{account['uuid']}"
    return {"access_token": access_token(found[2]), "refresh_token": f"sar_{found[2]}-{secrets.token_hex(12)}",
            "token_type": "Bearer", "expires_in": 1800, "membership_id": membership, "scope": "profile",
            "account": {"uuid": account["uuid"], "membership_id": membership, "kind": account["kind"],
                        "id": account["id"]}}


def send_webhook(wish):
    account = PEOPLE[wish.get("name", "alice")]
    event = wish.get("event_id") or str(uuid.uuid4())
    kind = wish.get("type", "membership.access_removed")
    body = wish.get("body") or json.dumps({
        "event_id": event, "type": kind, "app_id": wish.get("app_id", APP), "silicon": wish.get("silicon"),
        "occurred_at": stamp(now()), "data": {"uuid": account["uuid"]}})
    at = str(int(time.time()) - int(wish.get("age", 0)))
    key = wish.get("secret", OPTIONS.webhook_secret).encode()
    signature = "v1=" + hmac.new(key, f"{at}.{body}".encode(), hashlib.sha256).hexdigest()
    headers = {"content-type": "application/json", "x-accounts-event-id": event, "x-accounts-event-type": kind,
               "x-accounts-timestamp": at, "x-accounts-signature": wish.get("signature", signature)}
    headers = {name: value for name, value in headers.items() if name not in wish.get("without", [])}
    try:
        with urllib.request.urlopen(urllib.request.Request(wish["to"], body.encode(), headers), timeout=30) as answer:
            status, text = answer.status, answer.read()
    except urllib.error.HTTPError as error:
        status, text = error.code, error.read()
    try:
        answer = json.loads(text)
    except ValueError:
        answer = text.decode(errors="replace")
    return {"event_id": event, "status": status, "answer": answer}


# --- Browser Use ---------------------------------------------------------------------------------


def shown(browser):
    hidden = {"stops", "looks", "asked", "video"}
    return {name: value for name, value in browser.items() if name not in hidden}


def page_of(items, query):
    size, number = int(query.get("pageSize", 20)), int(query.get("pageNumber", 1))
    return {"items": items[(number - 1) * size:number * size], "totalItems": len(items), "pageNumber": number,
            "pageSize": size}


def video(browser):
    # A new link each time, as the real service does.
    browser["recordingUrl"] = f"https://videos.stand-in.test/{browser['id']}.mp4?signature={secrets.token_hex(6)}"
    browser["recordingAvailable"] = True


def browser_use(request):
    path, body, method = request.path, request.json, request.command
    if not request.headers.get("x-browser-use-api-key"):
        raise Answer(401, {"detail": "no key"})
    if path == "/api/v3/billing/account":
        return {"concurrentSessionLimit": 250, "rateLimit": 60, "name": "Stand-in"}
    with LOCK:
        if path == "/api/v3/profiles":
            if method == "GET":
                wanted = request.query.get("query", "")
                return page_of([one for one in PROFILES.values() if wanted in (one["userId"], "")], request.query)
            made = {"id": str(uuid.uuid4()), "userId": body["userId"], "name": body["name"], "createdAt": stamp(now()),
                    "updatedAt": stamp(now()), "lastUsedAt": None, "cookieDomains": None}
            PROFILES[made["id"]] = made
            raise Answer(201, made)
        if found := re.fullmatch(r"/api/v3/profiles/([^/]+)", path):
            profile = PROFILES.get(found[1]) or missing()
            if method == "PATCH":
                profile.update({name: value for name, value in body.items() if name in ("name", "userId")})
            return profile
        if path == "/api/v3/browsers":
            if method == "GET":
                name, _, value = request.query.get("metadata", "").partition("=")
                return page_of([shown(one) for one in BROWSERS.values() if one["metadata"].get(name) == value],
                               request.query)
            if body.get("profileId") and body["profileId"] not in PROFILES:
                missing()
            name = str(uuid.uuid4())
            made = {"id": name, "status": "active", "startedAt": stamp(now()), "finishedAt": None,
                    "timeoutAt": stamp(now() + timedelta(minutes=body["timeout"])),
                    "liveUrl": f"https://live.stand-in.test/#{secrets.token_hex(8)}",
                    "cdpUrl": f"wss://{OPTIONS.cdp_host}:{OPTIONS.cdp}/{name}", "proxyUsedMb": "0", "proxyCost": "0",
                    "browserCost": "0.001", "recordingUrl": None, "metadata": body.get("metadata", {}),
                    "stops": 0, "looks": 0, "asked": body, "video": MODE["recording"]}
            BROWSERS[name] = made
            raise Answer(201, shown(made))
        if found := re.fullmatch(r"/api/v3/browsers/([^/]+)", path):
            browser = BROWSERS.get(found[1]) or missing()
            if method == "PATCH" and body == {"action": "stop"}:
                browser["stops"] += 1
                if browser["status"] == "active":
                    browser.update(status="stopped", finishedAt=stamp(now()), browserCost="0.006", proxyCost="0.021",
                                   proxyUsedMb="4.2" if browser["asked"].get("proxyCountryCode") else "0")
                    if browser["video"] == "at-stop":
                        video(browser)
                    elif browser["video"] == "never":
                        browser["recordingAvailable"] = False
            elif method == "GET":
                browser["looks"] += 1
                if browser["status"] == "stopped" and browser["video"] != "never":
                    video(browser)
            return shown(browser)
    raise Answer(404, {"detail": "unknown path"})


def missing():
    raise Answer(404, {"detail": "not found"})


# --- TinyFish ------------------------------------------------------------------------------------


def tinyfish(request):
    if not request.headers.get("x-api-key"):
        raise Answer(401, {"error": "no key"})
    if request.command == "GET":
        query = request.query
        page = int(query.get("page", 0))
        return {"query": query.get("query"), "page": page, "results": [
            {"position": page * 10 + place, "title": f"Result {place} for {query.get('query')}", "site_name": "example",
             "url": f"https://example.com/{page}/{place}", "snippet": "An invented result.",
             "date": "2026-12-01T00:00:00Z" if place == 1 else None} for place in (1, 2)]}
    results, errors = [], []
    for url in request.json["urls"]:
        if "missing" in url:
            errors.append({"url": url, "error": f"secret detail about {url}"})
            continue
        text = {"title": "Invented"} if request.json["format"] == "json" else f"# Invented page\n\n{url}"
        results.append({"url": url, "text": text,
                        "links": ["https://example.com/next"] if request.json["links"] else [],
                        "image_links": ["https://example.com/a.png"] if request.json["image_links"] else []})
    return {"results": results, "errors": errors}


# --- S3 and Lambda -------------------------------------------------------------------------------


def sign(method, path, query, headers, names, payload, at, scope):
    lines = "".join(f"{name}:{headers.get(name, '')}\n" for name in names)
    canonical = "\n".join([method, path, query, lines, ";".join(names), payload])
    text = "\n".join(["AWS4-HMAC-SHA256", at, scope, hashlib.sha256(canonical.encode()).hexdigest()])
    key = f"AWS4{OPTIONS.aws_secret}".encode()
    for part in scope.split("/"):
        key = hmac.new(key, part.encode(), hashlib.sha256).digest()
    return hmac.new(key, text.encode(), hashlib.sha256).hexdigest()


def check_signature(request, service):
    """Signature Version 4, in the header or in the link, as Amazon checks it."""
    raw_path, _, raw_query = request.raw.partition("?")
    refused = lambda code: Answer(403, f"<Error><Code>{code}</Code></Error>", {"content-type": "application/xml"})
    signed_path = raw_path if service == "s3" else urllib.parse.quote(raw_path, safe="/~")
    if header := request.headers.get("authorization"):
        parts = dict(part.strip().split("=", 1) for part in header.split(" ", 1)[1].split(","))
        payload = hashlib.sha256(request.body).hexdigest()
        if payload != request.headers.get("x-amz-content-sha256", payload):
            raise refused("XAmzContentSHA256Mismatch")
        key_id, scope = parts["Credential"].split("/", 1)
        query = "&".join(sorted(one if "=" in one else one + "=" for one in raw_query.split("&") if one))
        expected = sign(request.command, signed_path, query, request.headers, parts["SignedHeaders"].split(";"),
                        payload, request.headers.get("x-amz-date", ""), scope)
        given = parts["Signature"]
    elif given := request.query.get("X-Amz-Signature"):
        key_id, scope = request.query["X-Amz-Credential"].split("/", 1)
        at = datetime.strptime(request.query["X-Amz-Date"], "%Y%m%dT%H%M%SZ").replace(tzinfo=timezone.utc)
        if now() > at + timedelta(seconds=int(request.query["X-Amz-Expires"])):
            raise refused("AccessDenied")
        query = "&".join(sorted(one for one in raw_query.split("&") if not one.startswith("X-Amz-Signature=")))
        expected = sign(request.command, signed_path, query, request.headers,
                        request.query["X-Amz-SignedHeaders"].split(";"), "UNSIGNED-PAYLOAD",
                        request.query["X-Amz-Date"], scope)
    else:
        raise refused("AccessDenied")
    if key_id != OPTIONS.aws_key_id:
        raise refused("InvalidAccessKeyId")
    if not hmac.compare_digest(expected, given) and not OPTIONS.loose_signatures:
        raise refused("SignatureDoesNotMatch")


def aws(request):
    """Both services answer on both ports: the path tells them apart."""
    if found := re.fullmatch(r"/2015-03-31/functions/([^/]+)/invocations", request.path):
        check_signature(request, "lambda")
        wish = request.json
        for name in ("ready_key", "archive_key"):
            put_object(wish[name], {"bucket": wish["bucket"], "source": wish["source"]})
        return {"source_bytes": 900000, "compressed": True, "seconds": 0.1}
    check_signature(request, "s3")
    key = request.path[request.path.find("recordings/"):] if "recordings/" in request.path else request.path
    xml = {"content-type": "application/xml"}
    with LOCK:
        stored = OBJECTS.get(key)
        if not stored:
            raise Answer(404, "<Error><Code>NoSuchKey</Code></Error>", xml)
        archived = key.startswith("recordings/archive/")
        if request.command == "POST" and "restore" in request.query:
            if stored["restore"] == "ongoing":
                raise Answer(409, "<Error><Code>RestoreAlreadyInProgress</Code></Error>", xml)
            stored["restore"] = "ongoing"
            raise Answer(202, "")
        headers = {"last-modified": format_datetime(stored["at"], usegmt=True), "content-type": "video/mp4"}
        if archived:
            headers["x-amz-storage-class"] = "DEEP_ARCHIVE"
        if stored["restore"] == "ongoing":
            headers["x-amz-restore"] = 'ongoing-request="true"'
        elif stored["restore"] == "ready":
            until = format_datetime(stored["until"], usegmt=True)
            headers["x-amz-restore"] = f'ongoing-request="false", expiry-date="{until}"'
        if request.command == "GET":
            if archived and stored["restore"] != "ready":
                raise Answer(403, "<Error><Code>InvalidObjectState</Code></Error>", xml)
            if "response-content-disposition" in request.query:
                headers["content-disposition"] = request.query["response-content-disposition"]
        raise Answer(200, stored["body"], headers)


def put_object(key, extra=None, age_days=0.0, restore="none"):
    with LOCK:
        kept = OBJECTS.setdefault(key, {"body": b"invented video", "restore": "none", "until": None, "writes": 0})
        kept.update(extra or {}, at=(now() - timedelta(days=age_days)).replace(microsecond=0), restore=restore)
        kept["until"] = (now() + timedelta(days=7)).replace(microsecond=0) if restore == "ready" else None
        kept["writes"] += 1


# --- The remote browser --------------------------------------------------------------------------


def remote_browser(request):
    """Enough of the Chrome DevTools Protocol to give a browser its language: one open page."""
    name = request.path.split("/")[1]
    if request.path.endswith("/json/version"):
        return {"webSocketDebuggerUrl": f"wss://{OPTIONS.cdp_host}:{OPTIONS.cdp}/{name}"}
    key = request.headers.get("sec-websocket-key")
    if not key:
        raise Answer(400, {"error": "expected a WebSocket"})
    accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
    request.wfile.write(("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                         f"Sec-WebSocket-Accept: {accept}\r\n\r\n").encode())
    request.close_connection = True

    def send(value, kind=0x81):
        data = value if isinstance(value, bytes) else json.dumps(value).encode()
        size = bytes([len(data)]) if len(data) < 126 else b"\x7e" + struct.pack(">H", len(data))
        request.wfile.write(bytes([kind]) + size + data)

    with LOCK:
        CONNECTIONS[name] = CONNECTIONS.get(name, 0) + 1
    try:
        while True:
            first, size = request.rfile.read(2)
            size &= 0x7F
            if size == 126:
                size = struct.unpack(">H", request.rfile.read(2))[0]
            elif size == 127:
                size = struct.unpack(">Q", request.rfile.read(8))[0]
            mask = request.rfile.read(4)
            data = bytes(byte ^ mask[place % 4] for place, byte in enumerate(request.rfile.read(size)))
            kind = first & 0x0F
            if kind == 8:
                break
            if kind == 9:
                send(data, 0x8A)
            if kind != 1:
                continue
            command = json.loads(data)
            record("cdp", command["method"], f"/{name}", 200, command.get("params"))
            if command["method"] == "Target.setAutoAttach" and "sessionId" not in command:
                send({"method": "Target.attachedToTarget", "params": {
                    "sessionId": "page-1", "waitingForDebugger": False,
                    "targetInfo": {"targetId": "page-1", "type": "page", "url": "about:blank"}}})
            send({"id": command["id"], "result": {}} | ({"sessionId": command["sessionId"]}
                                                       if "sessionId" in command else {}))
    except (OSError, ValueError, struct.error):
        pass
    finally:
        with LOCK:
            CONNECTIONS[name] -= 1
    return None


# --- Control -------------------------------------------------------------------------------------


def control(request):
    path, wish = request.path, request.json or {}
    if path == "/calls":
        service, match = request.query.get("service"), request.query.get("match", "")
        with LOCK:
            return [call for call in CALLS if service in (None, call["service"])
                    and re.search(match, f"{call['method']} {call['path']}")]
    if path == "/reset":
        with LOCK:
            CALLS.clear()
            PLANS.clear()
        return {}
    if path == "/behave":
        with LOCK:
            PLANS.append({"times": 1, "match": "", **wish})
        return {}
    if path == "/browsers":
        MODE.update(wish)
        session = request.query.get("session")
        with LOCK:
            return [one for one in BROWSERS.values() if session in (None, one["metadata"].get("sb_session_id"))]
    if path == "/people":
        if wish:
            PEOPLE[wish["name"]].update({name: wish[name] for name in ("status", "tokens", "id") if name in wish})
        return PEOPLE
    if path == "/tokens":
        return {"token": access_token(wish["name"], wish.get("seconds", 1800))}
    if path == "/webhook":
        return send_webhook(wish)
    if path == "/objects":
        if wish.get("delete"):
            OBJECTS.pop(wish["key"], None)
        elif wish:
            put_object(wish["key"], None, wish.get("age_days", 0), wish.get("restore", "none"))
        hidden = {"body", "at", "until"}
        return {key: {name: value for name, value in one.items() if name not in hidden} for key, one in OBJECTS.items()}
    if path == "/cdp":
        return {name: count for name, count in CONNECTIONS.items() if count}
    if path == "/healthz":
        return {"ready": True}
    raise Answer(404, {"error": "unknown path, see --help"})


# --- Serving -------------------------------------------------------------------------------------


def record(service, method, path, status, body):
    with LOCK:
        CALLS.append({"at": stamp(now()), "service": service, "method": method, "path": path, "status": status,
                      "body": body})


def planned(service, line, body):
    with LOCK:
        for plan in PLANS:
            if (plan["service"] == service and plan["times"] > 0 and re.search(plan["match"], line)
                    and plan.get("about", "").encode() in body):
                plan["times"] -= 1
                return plan
    return None


def handler(service, work):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        disable_nagle_algorithm = True

        def serve(self):
            self.raw = self.path
            parsed = urllib.parse.urlsplit(self.path)
            self.path = urllib.parse.unquote(parsed.path)
            self.query = dict(urllib.parse.parse_qsl(parsed.query, keep_blank_values=True))
            self.body = self.rfile.read(int(self.headers.get("content-length") or 0))
            self.form, self.json = {}, None
            if self.body.startswith((b"{", b"[")):  # also from a curl which names no type
                self.json = json.loads(self.body)
            elif "form" in self.headers.get("content-type", ""):
                self.form = dict(urllib.parse.parse_qsl(self.body.decode()))
            plan = planned(service, f"{self.command} {self.raw}", self.body) if service != "control" else None
            if plan and plan.get("delay"):
                time.sleep(plan["delay"])
            answer = Answer(200)
            if plan is None or plan.get("after") or not (plan.get("status") or plan.get("drop")):
                try:
                    answer.body = work(self)
                except Answer as raised:
                    answer = raised
                except BrokenPipeError:
                    raise
                except Exception as error:  # a stand-in which cannot answer must say so
                    answer = Answer(500, {"error": f"stand-in: {error!r}"})
                if self.close_connection and service == "cdp":
                    return
            if plan and plan.get("status"):
                answer = Answer(plan["status"], plan.get("body", {"error": "planned"}), plan.get("headers"))
            if service not in ("control", "cdp"):
                record(service, self.command, self.raw, "dropped" if plan and plan.get("drop") else answer.status,
                       self.json or self.form or None)
            if plan and plan.get("drop"):
                self.close_connection = True
                return
            self.answer(answer)

        def answer(self, answer):
            body, kind = answer.body, "application/octet-stream"
            if isinstance(body, str):
                body, kind = body.encode(), "text/plain"
            elif not isinstance(body, bytes):
                body, kind = b"" if body is None else json.dumps(body, default=str).encode(), "application/json"
            self.send_response(answer.status)
            for name, value in {"content-type": kind, "content-length": str(len(body)), **answer.headers}.items():
                self.send_header(name, value)
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(body)

        do_GET = do_POST = do_PATCH = do_HEAD = do_PUT = do_DELETE = serve

        def log_message(self, *_):
            pass

    return Handler


class Server(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 128

    def handle_error(self, *_):
        if not isinstance(sys.exception(), OSError):  # somebody hung up
            traceback.print_exc()


def start(port, service, work, context=None):
    server = Server(("127.0.0.1", port), handler(service, work))
    if context:
        # The handshake happens in the request's own thread, so a silent caller blocks nobody.
        server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
    threading.Thread(target=server.serve_forever, daemon=True).start()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name, port in [("control", 9100), ("accounts", 9101), ("browser-use", 9102), ("tinyfish", 9103), ("s3", 9104),
                       ("lambda", 9105), ("cdp", 9106)]:
        parser.add_argument(f"--{name}", type=int, default=port, metavar="PORT", help=f"usually {port}")
    parser.add_argument("--issuer", help="what Accounts calls itself; usually its own address")
    parser.add_argument("--app-secret", default="sa_app_stand-in")
    parser.add_argument("--webhook-secret", default="whsec_stand-in")
    parser.add_argument("--aws-key-id", default="stand-in")
    parser.add_argument("--aws-secret", default="stand-in")
    parser.add_argument("--loose-signatures", action="store_true", help="accept any AWS signature")
    parser.add_argument("--cdp-host", default="cdp.stand-in.test", help="name of the remote browsers. The server "
                        "refuses 127.0.0.1 here, so give this name to 127.0.0.1 with --add-host if you need them")
    parser.add_argument("--cdp-cert", help="certificate for that name (PEM). Without it remote browsers don't answer, "
                        "and only the language of a browser is missing")
    parser.add_argument("--cdp-key", help="its key (PEM)")
    parser.parse_args(namespace=OPTIONS)
    OPTIONS.issuer = (OPTIONS.issuer or f"http://127.0.0.1:{OPTIONS.accounts}").rstrip("/")
    start(OPTIONS.accounts, "accounts", accounts)
    start(OPTIONS.browser_use, "browser-use", browser_use)
    start(OPTIONS.tinyfish, "tinyfish", tinyfish)
    start(OPTIONS.s3, "s3", aws)
    start(getattr(OPTIONS, "lambda"), "lambda", aws)
    if OPTIONS.cdp_cert:
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(OPTIONS.cdp_cert, OPTIONS.cdp_key)
        start(OPTIONS.cdp, "cdp", remote_browser, context)
    start(OPTIONS.control, "control", control)
    print("ready", flush=True)
    threading.Event().wait()


if __name__ == "__main__":
    main()
