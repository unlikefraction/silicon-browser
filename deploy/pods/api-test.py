#!/usr/bin/env python3
"""Calls every API route of the Browser backend over HTTP, spread over two running copies.

It needs two copies of the server on one database, and stand-ins.py for everything outside.
api-test.sh starts all of that. By hand:

  python3 api-test.py --copy http://127.0.0.1:8081 --copy http://127.0.0.1:8082 \\
      --database postgres://postgres@127.0.0.1:5432/postgres --source ../../crates/backend/src

One line for each check, the count at the end, and exit code 1 if one failed. The list of routes
comes from the running server's openapi.json and from the router in the source: a route without a
test is a failure too. Give the same address twice to test a single server.
"""

import argparse
import collections
import concurrent.futures
import itertools
import json
import os
import re
import signal
import socket
import sqlite3
import statistics
import struct
import subprocess
import sys
import threading
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request
import uuid
from datetime import datetime, timedelta, timezone
from http.client import HTTPConnection
from pathlib import Path

NORMAL, NOBODY, OTHER, WRONG = "normal", "without sign-in", "somebody else", "wrong input"
API = "/api/v1"
NOT_THERE = "01a2ab33-7c26-7fe3-826c-5df812a60a0c"
IDS = {name: f"{0xA1 + place:08x}-0000-4000-8000-0000000000{0xA1 + place:02x}"
       for place, name in enumerate(["alice", "bob", "carol", "dave", "scout", "helper", "dora"])}
DORA = "c:dora.acme-c56d03"   # an account in an organization

OPTIONS = argparse.Namespace()
RESULTS = {"ok": 0, "failed": collections.Counter()}
ENOUGH = 20  # equal failures: more of them say nothing new
PRINTING = threading.Lock()
TESTED = {}  # (method, route) -> kinds of checks
SPEC = {}
SHAPES = {"checked": 0}
UNSEEN = {}  # name of an ID in the API -> state -> an item which Dave cannot see
TURN = itertools.count()


# --- Asking --------------------------------------------------------------------------------------


class Answer:
    def __init__(self, method, path, sent, copy, status, headers, body):
        self.method, self.path, self.sent, self.copy = method, path, sent, copy
        self.status, self.headers, self.body = status, headers, body
        try:
            self.json = json.loads(body)
        except ValueError:
            self.json = None

    @property
    def data(self):
        return self.json.get("data") if isinstance(self.json, dict) else None

    @property
    def error(self):
        return (self.json.get("error") or {}) if isinstance(self.json, dict) else {}

    @property
    def next(self):
        return self.json.get("next_cursor")

    def __str__(self):
        text = self.body.decode(errors="replace")
        return f"{self.status} {text[:400]}"


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_):
        return None


OPENER = urllib.request.build_opener(NoRedirect, urllib.request.ProxyHandler({}))


def http(method, url, body=None, headers=None, timeout=60):
    try:
        with OPENER.open(urllib.request.Request(url, body, headers or {}, method=method), timeout=timeout) as answer:
            return answer.status, answer.headers, answer.read()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read()
    except OSError as error:
        return 0, {}, f"no answer: {error}".encode()


def ask(who, method, path, body=None, copy=None, key=None, broken=False, **headers):
    """One API call. Without `copy`, the two copies take turns. Only with `broken` may the answer be 500."""
    copy = next(TURN) % 2 if copy is None else copy
    headers = {name.replace("_", "-"): value for name, value in headers.items()}
    if who:
        headers["authorization"] = "Bearer " + (who if "." in who else f"test.{who}.token")
    if key:
        headers["idempotency-key"] = key
    data = body
    if body is not None and not isinstance(body, bytes):
        data = json.dumps(body).encode()
    if data is not None:
        headers.setdefault("content-type", "application/json")
    full = path if path.startswith(("/healthz", "/readyz", "/webhooks", "/api", "/nothing")) else API + path
    status, received, text = http(method, OPTIONS.copy[copy] + full, data, headers)
    answer = Answer(method, full, data, copy + 1, status, received, text)
    if status in (0, 500) and not broken:  # nothing that is planned here may end like this, whatever the check around it says
        when = time.strftime("%H:%M:%S", time.gmtime())
        report(False, f"{method} {template(method, full)} [every call]", "is never answered with 500", "another status",
               f"{answer} (copy {copy + 1}, {when} UTC, request {received.get('x-request-id')})")
    documented_shape(answer)
    return answer


def together(*calls):
    with concurrent.futures.ThreadPoolExecutor(len(calls)) as pool:
        return [one.result() for one in [pool.submit(call) for call in calls]]


def stand_in(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    status, _, text = http("GET" if body is None else "POST", OPTIONS.control + path, data)
    if status != 200:
        raise RuntimeError(f"stand-ins: {path}: {status} {text.decode()}")
    return json.loads(text)


def outside(service, match=""):
    return stand_in(f"/calls?{urllib.parse.urlencode({'service': service, 'match': match})}")


def next_answer(service, match, **plan):
    stand_in("/behave", {"service": service, "match": match, **plan})


def wait_for(seconds, look):
    until = time.time() + seconds
    while True:
        found = look()
        if found or time.time() > until:
            return found
        time.sleep(1)


# --- Checking ------------------------------------------------------------------------------------


def template(method, path):
    path = path.split("?")[0]
    known = [route for made, route in TESTED if made == method]
    for route in sorted(known, key=lambda route: route.count("{")):
        if re.fullmatch(re.sub(r"\{[^}]+\}", "[^/]+", route), path):
            return route
    return path


def report(good, name, what, expected="", came=""):
    with PRINTING:
        if good:
            RESULTS["ok"] += 1
            print(f"ok    {name}: {what}", flush=True)
            return good
        RESULTS["failed"][f"{name}: {what}"] += 1
        times = RESULTS["failed"][f"{name}: {what}"]
        if times <= ENOUGH:
            print(f"FAIL  {name}: {what}\n      expected: {expected}\n      came:     {came}", flush=True)
        if times == ENOUGH:
            print(f"      This was the {ENOUGH}th time. From now on it is only counted.", flush=True)
    return good


def covered(answer, kind):
    TESTED.setdefault((answer.method, template(answer.method, answer.path)), set()).add(kind)
    return f"{answer.method} {template(answer.method, answer.path)} [{kind}]"


def matches(wanted, came):
    if callable(wanted):
        return wanted(came)
    if isinstance(wanted, dict):
        return isinstance(came, dict) and all(matches(value, came.get(name)) for name, value in wanted.items())
    return wanted == came


def expect(answer, kind, what, status=200, wanted=None):
    """`wanted` is an error code, or the part of `data` which matters. Functions in it judge a value."""
    name = covered(answer, kind)
    if isinstance(wanted, str) and status >= 400:
        good = answer.status == status and answer.error.get("code") == wanted
        good = good and answer.error.get("request_id") == answer.headers.get("x-request-id")
    else:
        try:
            good = answer.status == status and (wanted is None or matches(wanted, answer.data))
        except Exception:  # a judge got something it cannot read
            good = False
    if callable(wanted):
        wanted = "what the line says"
    elif isinstance(wanted, dict):
        wanted = {name: "(judged)" if callable(value) else value for name, value in wanted.items()}
    where = f"copy {answer.copy}, sent {(answer.sent or b'')[:200].decode(errors='replace') or 'no body'}"
    return report(good, name, what, f"{status} {wanted if wanted is not None else ''}", f"{answer} ({where})")


def expect_same(hidden, unknown, what="a hidden item answers like one which does not exist"):
    strip = lambda answer: (answer.status, {**answer.error, "request_id": None})
    name = covered(hidden, OTHER)
    return report(strip(hidden) == strip(unknown) and hidden.status in (400, 404), name, what,
                  f"the answer for an unknown id: {unknown}", str(hidden))


def fact(good, name, what, expected="", came=""):
    return report(bool(good), name, what, expected, came)


def documented_shape(answer):
    """Every good answer has to look the way openapi.json says."""
    if not SPEC or answer.status != 200 or not answer.path.startswith("/api/v1/") or answer.path.endswith(".json"):
        return
    described = SPEC["paths"].get(template(answer.method, answer.path), {}).get(answer.method.lower())
    if not described:
        return
    SHAPES["checked"] += 1
    schema = described["responses"]["200"]["content"]["application/json"]["schema"]
    if wrong := misfit(schema, answer.json, "answer"):
        report(False, f"{answer.method} {template(answer.method, answer.path)} [documentation]",
               "the answer has the documented form", wrong[0], f"{wrong[1]!r} in {answer}")


def misfit(schema, value, place):
    if schema is True or schema == {}:
        return None
    if "$ref" in schema:
        return misfit(SPEC["components"]["schemas"][schema["$ref"].split("/")[-1]], value, place)
    for choice in ("anyOf", "oneOf"):
        if choice in schema and all(misfit(one, value, place) for one in schema[choice]):
            return f"{place} is one of the {len(schema[choice])} forms", value
    if "const" in schema and value != schema["const"] or "enum" in schema and value not in schema["enum"]:
        return f"{place} is {schema.get('const', schema.get('enum'))}", value
    kinds = {"object": dict, "array": list, "string": str, "integer": int, "number": (int, float), "boolean": bool,
             "null": type(None)}
    allowed = schema.get("type", [])
    allowed = [allowed] if isinstance(allowed, str) else allowed
    if allowed and not any(isinstance(value, kinds[one]) and not (isinstance(value, bool) and one != "boolean")
                           for one in allowed):
        return f"{place} is {' or '.join(allowed)}", value
    if isinstance(value, dict):
        for name in schema.get("required", []):
            if name not in value:
                return f"{place}.{name} is there", sorted(value)
        for name, part in schema.get("properties", {}).items():
            if name in value and (wrong := misfit(part, value[name], f"{place}.{name}")):
                return wrong
    if isinstance(value, list) and "items" in schema:
        for number, item in enumerate(value):
            if wrong := misfit(schema["items"], item, f"{place}[{number}]"):
                return wrong
    return None


# --- The database, only to make time pass --------------------------------------------------------


def sql(statement, database=None):
    database = database or OPTIONS.database
    if database.startswith("sqlite:"):
        with sqlite3.connect(database.removeprefix("sqlite:"), timeout=20) as file:
            return file.execute(statement).fetchall()
    url = urllib.parse.urlsplit(database)
    with socket.create_connection((url.hostname, url.port or 5432), timeout=20) as connection:
        stream = connection.makefile("rwb")
        name = url.path.strip("/") or url.username
        fields = b"".join(part.encode() + b"\0" for part in ("user", url.username, "database", name)) + b"\0"
        stream.write(struct.pack(">II", len(fields) + 8, 196608) + fields)
        text = statement.encode() + b"\0"
        stream.write(b"Q" + struct.pack(">I", len(text) + 4) + text)
        stream.flush()
        rows, ready = [], 0
        while ready < 2:  # once after the sign-in, once after the statement
            kind, size = struct.unpack(">cI", stream.read(5))
            body = stream.read(size - 4)
            if kind == b"R" and struct.unpack(">I", body[:4])[0] != 0:
                raise RuntimeError("the test needs a database which asks for no password")
            if kind == b"E":
                raise RuntimeError(f"database: {body.decode(errors='replace')}")
            if kind == b"D":
                row, at = [], 2
                for _ in range(struct.unpack(">H", body[:2])[0]):
                    length = struct.unpack(">i", body[at:at + 4])[0]
                    at += 4
                    row.append(None if length < 0 else body[at:at + length].decode())
                    at += max(length, 0)
                rows.append(tuple(row))
            ready += kind == b"Z"
        return rows


def run_out(session, database=None):
    """Move the session back in time, so that it ended a minute ago."""
    over = sql(f"SELECT expires_at FROM sessions WHERE id = '{session}'", database)[0][0]
    move_back(session, datetime.fromisoformat(over) - datetime.now(timezone.utc) + timedelta(minutes=1), database)


def move_back(session, back, database=None):
    """Both times by the same seconds, because the server allows only some lengths of a session."""
    times = sql(f"SELECT started_at, expires_at FROM sessions WHERE id = '{session}'", database)[0]
    start, over = (datetime.fromisoformat(one) for one in times)
    back -= timedelta(microseconds=back.microseconds)  # whole seconds, so the rest of the text stays as it is
    start, over = ((one - back).strftime("%Y-%m-%dT%H:%M:%S") + text[19:] for one, text in zip((start, over), times))
    sql(f"UPDATE sessions SET started_at = '{start}', expires_at = '{over}' WHERE id = '{session}'", database)


# --- Making things -------------------------------------------------------------------------------


def new_profile(who="alice", **more):
    answer = ask(who, "POST", "/profiles", {"name": "Test", "location": "de", **more})
    if answer.status != 200:
        raise RuntimeError(f"could not make a profile: {answer}")
    return answer.data


def new_session(who="alice", **more):
    body = {"name": "Test", "description": "A test", "ttl": "15m", **more}
    if "profile_id" not in body:
        body["incognito"] = True
    answer = ask(who, "POST", "/sessions", body)
    if answer.status != 200:
        raise RuntimeError(f"could not start a session: {answer}")
    return answer.data


def end(session, who="alice", copy=None):
    return ask(who, "POST", f"/sessions/{session}/end", {"note": "done"}, copy=copy)


def at_provider(session):
    found = stand_in(f"/browsers?session={session}")
    return found[0] if found else {}


def stops(session):
    return at_provider(session).get("stops")


# --- The checks ----------------------------------------------------------------------------------


def health_and_documents():
    for copy in (0, 1):
        expect(ask(None, "GET", "/healthz", copy=copy), NORMAL, f"copy {copy + 1} runs", 200, {"status": "ok"})
        if ("GET", "/readyz") in TESTED:
            answer = ask(None, "GET", "/readyz", copy=copy)
            fact(answer.status == 200, covered(answer, NORMAL), f"copy {copy + 1} can work", 200, answer)
    one, two = (ask(None, "GET", f"{API}/openapi.json", copy=copy) for copy in (0, 1))
    fact(one.json == two.json and one.json["openapi"] == "3.1.0", covered(one, NORMAL),
         "both copies describe the same API", "the same document", "two different ones")
    fact(one.headers.get("cache-control") == "public, max-age=300", covered(one, NORMAL), "may be kept for 5 minutes",
         "public, max-age=300", one.headers.get("cache-control"))
    if OPTIONS.backend:
        fact(one.json["servers"] == [{"url": OPTIONS.backend}], covered(one, NORMAL), "names this backend",
             OPTIONS.backend, one.json["servers"])
    expect(ask(None, "GET", "/accounts"), NORMAL, "names the Accounts app", 200, {"app_id": "browser"})
    answer = ask("alice", "GET", "/nothing-here")
    fact((answer.status, answer.error.get("code")) == (404, "route_not_found"), "GET an unknown route",
         "says so", "404 route_not_found", answer)
    for method, route in sorted(TESTED):
        other = "DELETE" if method != "DELETE" else "PUT"
        answer = ask("alice", other, re.sub(r"\{[^}]+\}", NOT_THERE, route))
        fact(answer.status == 405, f"{other} {route}", "a wrong method is refused", "405 method_not_allowed", answer)


def interfaces_on_other_sites():
    def allowed(route, origin):
        answer = ask(None, "OPTIONS", route, origin=origin, access_control_request_method="POST",
                     access_control_request_headers="authorization,content-type,idempotency-key")
        return answer.headers.get("access-control-allow-origin")

    foreign = "https://interface.example"
    fact(allowed("/sessions", foreign) == foreign, "OPTIONS /api/v1/sessions", "a page of another site may call",
         foreign, allowed("/sessions", foreign))
    fact(allowed("/auth/attempts", foreign) is None, "OPTIONS /api/v1/auth/attempts",
         "another site may not start the website's sign-in", None, allowed("/auth/attempts", foreign))
    fact(allowed("/auth/attempts", OPTIONS.website) == OPTIONS.website, "OPTIONS /api/v1/auth/attempts",
         "the website may", OPTIONS.website, allowed("/auth/attempts", OPTIONS.website))
    answer = ask("alice", "GET", "/me", origin=foreign)
    fact("x-request-id" in (answer.headers.get("access-control-expose-headers") or ""), "GET /api/v1/me",
         "a page may read the request id", "x-request-id", answer.headers.get("access-control-expose-headers"))


def every_route_without_sign_in_and_with_a_broken_body():
    """For each operation in openapi.json, so a new one is covered by itself."""
    for route, methods in SPEC["paths"].items():
        for method, described in methods.items():
            method, path = method.upper(), re.sub(r"\{[^}]+\}", NOT_THERE, route)
            example = None
            if "requestBody" in described:
                example = described["requestBody"]["content"]["application/json"]["example"]
            if described.get("security") != []:
                answer = ask(None, method, path, example)
                expect(answer, NOBODY, "is refused", 401, "unauthenticated")
                fact(answer.headers.get("x-sb-auth-rejected") == "1", covered(answer, NOBODY),
                     "says that nothing happened", "x-sb-auth-rejected: 1", answer.headers.get("x-sb-auth-rejected"))
                expect(ask("un.known.token", method, path, example), NOBODY, "an unknown token is refused", 401,
                       "unauthenticated")
            if example is not None:
                who = "alice" if described.get("security") != [] else None
                expect(ask(who, method, path, b"{"), WRONG, "half a body is refused", 400, "invalid_json")
                expect(ask(who, method, path, {**example, "surprise": 1}), WRONG, "an unknown field is refused", 400,
                       "invalid_json")
                expect(ask(who, method, path, json.dumps(example).encode(), content_type="text/plain"), WRONG,
                       "a body which is not JSON is refused", 400, "invalid_json")
            if "{" in route and method == "GET":
                expect(ask("alice", method, path), WRONG, "an unknown id is not found", 404, "not_found")
                expect(ask("alice", method, re.sub(r"\{[^}]+\}", "%27%20OR%201=1", route)), WRONG,
                       "a strange id is not found", 404, "not_found")


def every_field_of_every_body():
    """From openapi.json: each field with a wrong type and just past each of its limits, and each one that is needed
    left out. Nothing of this may reach an outside service."""
    items = {"urls": "https://example.com/{}", "access": "c:limit-{}", "include_domains": "site-{}.example",
             "exclude_domains": "site-{}.example"}
    asked = len(outside("tinyfish")) + len(outside("browser-use", "POST|PATCH"))
    for route, methods in SPEC["paths"].items():
        for method, described in methods.items():
            content = described.get("requestBody", {}).get("content", {}).get("application/json")
            if not content:
                continue
            method, path = method.upper(), re.sub(r"\{[^}]+\}", NOT_THERE, route)
            who = "alice" if described.get("security") != [] else None
            example = json.loads(json.dumps(content["example"]).replace("\\u2026", "x"))
            schemas = SPEC["components"]["schemas"]
            resolve = lambda part: schemas.get(part.get("$ref", "").split("/")[-1], part)
            schema = resolve(content["schema"])
            for name, part in schema["properties"].items():
                part = resolve(next((one for one in part.get("anyOf", []) if "$ref" in one), part))
                wrong = {"of a wrong type": {"wrong": 1}}
                if "maxLength" in part:
                    wrong[f"of {part['maxLength'] + 1} letters"] = "x" * (part["maxLength"] + 1)
                if part.get("minLength"):
                    wrong["which is empty"] = ""
                if "maximum" in part:
                    wrong["past its maximum"] = part["maximum"] + 1
                if "minimum" in part:
                    wrong["below its minimum"] = part["minimum"] - 1
                if "maxItems" in part:
                    wrong[f"with {part['maxItems'] + 1} entries"] = [items.get(name, "x{}").format(number)
                                                                    for number in range(part["maxItems"] + 1)]
                if part.get("minItems"):
                    wrong["without entries"] = []
                for what, value in wrong.items():
                    answer = ask(who, method, path, {**example, name: value})
                    fact(answer.status == 400 and answer.error.get("code") in ("invalid_json", "invalid_request"),
                         covered(answer, WRONG), f"{name} {what} is refused", "400 invalid_json or invalid_request", answer)
            for name in schema.get("required", []):
                if name == "contract_version":  # programs from before version 2 leave it out
                    continue
                answer = ask(who, method, path, {one: value for one, value in example.items() if one != name})
                expect(answer, WRONG, f"without {name} it is refused", 400, "invalid_json")
    now = len(outside("tinyfish")) + len(outside("browser-use", "POST|PATCH"))
    fact(now == asked, "wrong input", "never reaches an outside service", asked, now)


def signing_in():
    exchange, refresh = "/auth/exchange", "/auth/refresh"
    token = f"slt_scout-{uuid.uuid4()}"
    body = {"short_lived_token": token, "contract_version": 2}
    first = ask(None, "POST", exchange, body, copy=0)
    expect(first, NORMAL, "a Silicon signs in", 200, {
        "identity": {"id": IDS["scout"], "name": "si:scout", "kind": "silicon"}, "org": None,
        "refresh_token": lambda value: value.startswith("sar_"), "services": lambda value: "session" in value})
    fact(first.headers.get("cache-control") == "no-store", covered(first, NORMAL), "nobody may keep the answer",
         "no-store", first.headers.get("cache-control"))
    session = first.data or {}
    expect(ask(session["access_token"], "GET", "/me", copy=1), NORMAL,
           "a sign-in on copy 1 works on copy 2", 200, {"name": "si:scout"})
    expect(ask(None, "POST", exchange, body, copy=1), WRONG, "the same token a second time, on the other copy", 409,
           "accounts_token_already_submitted")
    asked = [call for call in outside("accounts", "oauth/token") if (call["body"] or {}).get("slt") == token]
    fact(len(asked) == 1, covered(first, NORMAL), "Accounts saw the token once", 1, len(asked))
    dora = ask(None, "POST", exchange, {"short_lived_token": f"slt_dora-{uuid.uuid4()}", "contract_version": 2}, copy=0)
    expect(dora, NORMAL, "somebody signs in with the account of an organization", 200,
           {"identity": {"id": IDS["dora"], "name": DORA, "kind": "carbon"}})
    expect(ask((dora.data or {}).get("access_token"), "GET", "/me", copy=1), NORMAL,
           "and is known on the other copy", 200, {"id": IDS["dora"], "name": DORA})
    old = ask(None, "POST", exchange, {"token": f"slt_alice-{uuid.uuid4()}", "org_id": "browser"})
    expect(old, NORMAL, "an older program still gets its form", 200, {"org": {"id": "browser", "name": "Browser"}})
    expect(ask(None, "POST", exchange, {"short_lived_token": "wrong", "contract_version": 2}), WRONG,
           "a token of another kind", 400, "invalid_request")
    expect(ask(None, "POST", exchange, {"short_lived_token": f"slt_nobody-{uuid.uuid4()}", "contract_version": 2}),
           WRONG, "a token which Accounts does not know", 401, "unauthenticated")
    expect(ask(None, "POST", exchange, {"short_lived_token": "slt_bob-x", "contract_version": 3}), WRONG,
           "an unknown contract version", 400, "invalid_request")
    expect(ask(None, "POST", exchange, {"short_lived_token": "slt_bob-x", "org_id": "other"}), WRONG,
           "a sign-in for something else", 403, "forbidden")
    token = f"slt_bob-{uuid.uuid4()}"
    calls = [lambda copy=copy: ask(None, "POST", exchange, {"short_lived_token": token, "contract_version": 2},
                                   copy=copy) for copy in (0, 1)]
    both = together(*calls)
    fact(sorted(one.status for one in both) == [200, 409], covered(both[0], "two copies"),
         "one token on both copies at once works once", [200, 409], [str(one) for one in both])

    body = {"refresh_token": session["refresh_token"], "contract_version": 2}
    renewed = ask(None, "POST", refresh, body, copy=1)
    expect(renewed, NORMAL, "a sign-in from copy 1 is renewed on copy 2", 200, {
        "identity": {"id": IDS["scout"]}, "refresh_token": lambda value: value != session["refresh_token"]})
    expect(ask(None, "POST", refresh, body, copy=0), WRONG, "the same refresh token a second time", 409,
           "accounts_token_already_submitted")
    expect(ask(None, "POST", refresh, {"refresh_token": "slt_scout-x", "contract_version": 2}), WRONG,
           "a token of another kind", 400, "invalid_request")
    expect(ask(None, "POST", refresh, {"refresh_token": f"sar_nobody-{uuid.uuid4()}", "contract_version": 2}), WRONG,
           "a token which Accounts does not know", 401, "unauthenticated")


def signing_in_on_the_website():
    begin = "/auth/attempts"

    def attempt(person, copy=0):
        started = ask(None, "POST", begin, {"identity_kind": "carbon"}, copy=copy)
        status, headers, _ = http("GET", f"{started.data['authorize_url']}&person={person}")
        back = urllib.parse.urlsplit(headers.get("location", ""))
        query = dict(urllib.parse.parse_qsl(back.query))
        return started, back, query

    started, back, query = attempt("alice")
    expect(started, NORMAL, "a sign-in starts", 200, {"state": lambda value: len(value) == 101})
    fact(f"{back.scheme}://{back.netloc}{back.path}" == f"{OPTIONS.website}/auth/callback", covered(started, NORMAL),
         "Accounts sends the person back to the website", f"{OPTIONS.website}/auth/callback", back.geturl())
    finish = f"{begin}/{started.data['attempt_id']}/exchange"
    body = {"state": query["state"], "code": query["code"], "contract_version": 2}
    expect(ask(None, "POST", finish, {**body, "state": query["state"][:-1] + "x"}), WRONG, "another state is refused",
           401, "unauthenticated")
    expect(ask(None, "POST", f"{begin}/{uuid.uuid4()}/exchange", body), WRONG, "another attempt is refused", 401,
           "unauthenticated")
    done = ask(None, "POST", finish, body, copy=1)
    expect(done, NORMAL, "a sign-in from copy 1 finishes on copy 2", 200,
           {"identity": {"id": IDS["alice"], "kind": "carbon"}, "org": None})
    fact(done.headers.get("cache-control") == "no-store", covered(done, NORMAL), "nobody may keep the answer",
         "no-store", done.headers.get("cache-control"))
    expect(ask(None, "POST", finish, body, copy=0), WRONG, "the same code a second time", 401, "unauthenticated")
    expect(ask(None, "POST", finish, b"{"), WRONG, "half a body", 400, "invalid_json")
    expect(ask(None, "POST", begin, {"identity_kind": "silicon"}), WRONG, "Silicons sign in another way", 400,
           "invalid_request")
    expect(ask(None, "POST", begin, {"identity_kind": "robot"}), WRONG, "an unknown kind", 400, "invalid_json")
    started, _, query = attempt("scout")
    finish = f"{begin}/{started.data['attempt_id']}/exchange"
    expect(ask(None, "POST", finish, {"state": query["state"], "code": query["code"], "contract_version": 2}), WRONG,
           "a Silicon on the website's sign-in", 403, "forbidden")
    started, _, query = attempt("bob")
    finish = f"{begin}/{started.data['attempt_id']}/exchange"
    calls = [lambda copy=copy: ask(None, "POST", finish, {"state": query["state"], "code": query["code"]}, copy=copy)
             for copy in (0, 1)]
    both = together(*calls)
    fact(sorted(one.status for one in both) == [200, 401], covered(both[0], "two copies"),
         "one code on both copies at once works once", [200, 401], [str(one) for one in both])
    started, _, query = attempt("bob")
    sql(f"UPDATE accounts_login_attempts SET expires_at = 1 WHERE id = '{started.data['attempt_id']}'")
    expect(ask(None, "POST", f"{begin}/{started.data['attempt_id']}/exchange",
               {"state": query["state"], "code": query["code"], "contract_version": 2}), "timer",
           "an attempt ends after ten minutes", 401, "unauthenticated")


def the_account():
    expect(ask("alice", "GET", "/me"), NORMAL, "names the account", 200,
           {"id": IDS["alice"], "name": "c:alice", "kind": "carbon"})
    expect(ask("helper", "GET", "/me"), OTHER, "names the other account", 200, {"name": "si:helper", "kind": "silicon"})
    expect(ask("alice", "GET", "/services"), NORMAL, "lists what is offered", 200,
           lambda data: data == ["profile", "proxy", "session", "recording", "usage", "search", "fetch"])
    expect(ask("alice", "GET", "/proxy-locations"), NORMAL, "lists the countries", 200,
           lambda data: {"code": "de", "name": "Germany", "country": "DE"} in data and len(data) > 100)
    answer = ask("alice", "GET", "/me", authorization_extra="x")
    fact("x-sb-auth-rejected" not in answer.headers, covered(answer, NORMAL), "a good answer has no refusal in it",
         "no x-sb-auth-rejected", "it has one")
    short = stand_in("/tokens", {"name": "dave", "seconds": 3})["token"]
    expect(ask(short, "GET", "/me"), NORMAL, "a short sign-in works", 200, {"name": "c:dave"})
    time.sleep(3.5)
    expect(ask(short, "GET", "/me"), NOBODY, "and ends on time", 401, "unauthenticated")


def usage_limits():
    path = "/usage/limits"
    next_answer("browser-use", "billing", status=500)
    failed = ask("alice", "GET", path, copy=0)
    expect(failed, "outside fails", "Browser Use fails", 503, "usage_limits_unavailable")
    fact(failed.headers.get("retry-after") == "5", covered(failed, "outside fails"), "says when to try again", "5",
         failed.headers.get("retry-after"))
    time.sleep(5.2)
    before = len(outside("browser-use", "billing"))
    for _ in range(3):
        answer = ask("bob", "GET", path, copy=0)
    expect(answer, NORMAL, "tells how many browsers fit", 200, {"concurrent_browser_limit": 250, "rate_limit": 60})
    fact(len(outside("browser-use", "billing")) == before + 1, covered(answer, NORMAL),
         "asks Browser Use once a minute", 1, len(outside("browser-use", "billing")) - before)
    expect(ask("alice", "GET", path, copy=1), NORMAL, "the other copy too", 200, {"concurrent_browser_limit": 250})


def profiles():
    key, body = str(uuid.uuid4()), {"name": "Mail", "location": "DE", "access": ["si:scout", "@c:newcomer"]}
    made = ask("alice", "POST", "/profiles", body, copy=0, key=key)
    profile = made.data or {}
    expect(made, NORMAL, "makes a profile", 200, {
        "name": "Mail", "owner_id": IDS["alice"], "status": "active", "sessions_run": 0,
        "location": {"code": "de", "country": "DE"}, "fingerprint": lambda value: value.startswith("sbf_"),
        "access": lambda value: set(value) == {f"@{IDS['alice']}", f"@{IDS['scout']}", "@c:newcomer"},
        "access_grants": lambda value: {"selector": "@c:newcomer", "id": "c:newcomer", "pending": True} in value})
    one = f"/profiles/{profile['id']}"
    read = ask("alice", "GET", one, copy=1)
    expect(read, NORMAL, "made on copy 1, read on copy 2", 200, lambda data: data == profile)
    expect(ask("scout", "GET", one), OTHER, "somebody it is shared with reads it", 200, {"id": profile["id"]})
    expect_same(ask("carol", "GET", one), ask("carol", "GET", f"/profiles/{NOT_THERE}"))
    again = ask("alice", "POST", "/profiles", body, copy=1, key=key)
    expect(again, "same key twice", "gives the first profile again, on the other copy", 200, {"id": profile["id"]})
    at_browser_use = [call for call in outside("browser-use", "^POST /api/v3/profiles")
                      if (call["body"] or {}).get("userId") == profile["id"]]
    fact(len(at_browser_use) == 1, covered(again, "same key twice"), "Browser Use made one", 1, len(at_browser_use))
    expect(ask("alice", "POST", "/profiles", {**body, "name": "Other"}, key=key), "same key twice",
           "the key belongs to one request", 409, "idempotency_key_reused")
    expect(ask("bob", "POST", "/profiles", {"name": "Bob's", "location": "us"}, key=key), OTHER,
           "somebody else's same key makes their own", 200, {"id": lambda value: value != profile["id"]})
    key = str(uuid.uuid4())
    next_answer("browser-use", "^POST /api/v3/profiles", delay=1)
    both = together(*[lambda copy=copy: ask("alice", "POST", "/profiles", {"name": "Twin", "location": "fr"},
                                            copy=copy, key=key) for copy in (0, 1)])
    codes = sorted((one.status, one.error.get("code") or "") for one in both)
    fact(codes == [(200, ""), (409, "request_in_progress")] or
         (codes == [(200, ""), (200, "")] and both[0].data["id"] == both[1].data["id"]),
         covered(both[0], "two copies"), "one key on both copies at once makes one profile",
         "200, and 409 request_in_progress", [str(one) for one in both])
    twins = [one for one in ask("alice", "GET", "/profiles").data if one["name"] == "Twin"]
    fact(len(twins) == 1, covered(both[0], "two copies"), "and there is one", 1, len(twins))

    for what, wrong, code in [
        ("no name", {"name": " ", "location": "de"}, "invalid_request"),
        ("a name of 101 letters", {"name": "ü" * 101, "location": "de"}, "invalid_request"),
        ("an unknown country", {"name": "x", "location": "zz"}, "invalid_request"),
        ("a country of three letters", {"name": "x", "location": "deu"}, "invalid_request"),
        ("a missing country", {"name": "x"}, "invalid_json"),
        ("a wrong ID in access", {"name": "x", "location": "de", "access": ["c:Not An Id"]}, "invalid_"),
    ]:
        answer = ask("alice", "POST", "/profiles", wrong)
        code = answer.error.get("code") if code == "invalid_" and str(answer.error.get("code")).startswith(code) else code
        expect(answer, WRONG, what, 400, code)
    expect(ask("alice", "POST", "/profiles", {"name": "x", "location": "de"}, key="two words"), WRONG,
           "a key with a space", 400, "invalid_request")
    long = new_profile(name="ü" * 100)
    expect(ask("alice", "GET", f"/profiles/{long['id']}"), NORMAL, "a name of 100 letters fits", 200, {"name": "ü" * 100})
    odd = new_profile(name="Ärger 🦊 'quotes' \\ %")
    expect(ask("alice", "GET", f"/profiles/{odd['id']}"), NORMAL, "keeps every letter", 200,
           {"name": "Ärger 🦊 'quotes' \\ %"})

    changed = ask("alice", "PATCH", one, {"name": "Post", "access": ["c:bob"]}, copy=1)
    expect(changed, NORMAL, "renames and shares", 200, {
        "name": "Post", "access": lambda value: set(value) == {f"@{IDS['alice']}", f"@{IDS['bob']}"}})
    expect(ask("alice", "GET", one, copy=0), NORMAL, "changed on copy 2, read on copy 1", 200, {"name": "Post"})
    expect(ask("scout", "GET", one), OTHER, "nobody keeps access that was taken away", 404, "not_found")
    expect(ask("bob", "PATCH", one, {"name": "Mine"}), OTHER, "somebody it is shared with may not change it", 403,
           "forbidden")
    expect_same(ask("carol", "PATCH", one, {"name": "Mine"}), ask("carol", "PATCH", f"/profiles/{NOT_THERE}", {"name": "Mine"}))
    expect(ask("alice", "PATCH", one, {}), WRONG, "an empty change", 400, "invalid_request")
    expect(ask("alice", "PATCH", one, {"name": ""}), WRONG, "an empty name", 400, "invalid_request")
    expect(ask("alice", "PATCH", f"/profiles/{NOT_THERE}", {"name": "x"}), WRONG, "an unknown profile", 404, "not_found")
    next_answer("browser-use", "PATCH /api/v3/profiles", status=500)
    expect(ask("alice", "PATCH", one, {"name": "Lost"}), "outside fails", "Browser Use fails", 502, "provider_failure")
    expect(ask("alice", "GET", one), "outside fails", "and the name stays", 200, {"name": "Post"})

    stand_in("/people", {"name": "helper", "id": "si:future"})
    waiting = new_profile(name="Waiting", access=["si:tomorrow"])
    expect_same(ask("helper", "GET", f"/profiles/{waiting['id']}"), ask("helper", "GET", f"/profiles/{NOT_THERE}"),
                "a waiting invitation gives nothing yet")
    stand_in("/people", {"name": "helper", "id": "si:tomorrow"})
    fresh = stand_in("/tokens", {"name": "helper"})["token"]
    expect(ask(fresh, "GET", f"/profiles/{waiting['id']}", copy=1), OTHER,
           "an invitation counts once the ID exists", 200,
           {"access": lambda value: f"@{IDS['helper']}" in value and "@si:tomorrow" not in value})
    stand_in("/people", {"name": "helper", "id": "si:helper"})
    shared = new_profile(name="For an organization", access=[DORA])
    expect(ask("dora", "GET", f"/profiles/{shared['id']}", copy=1), OTHER,
           "shared with the account of an organization", 200, {"name": "For an organization"})
    expect(ask("alice", "PATCH", one, {"access": ["c:dora.acme.more"]}), WRONG, "a name with two dots", 400,
           "invalid_request")

    expect(ask("alice", "POST", f"{one}/end", {"note": ""}), WRONG, "a retirement needs a note", 400, "invalid_request")
    expect(ask("alice", "POST", f"/profiles/{NOT_THERE}/end", {"note": "x"}), WRONG, "an unknown profile", 404,
           "not_found")
    expect(ask("bob", "POST", f"{one}/end", {"note": "x"}), OTHER, "somebody it is shared with may not retire it", 403,
           "forbidden")
    expect(ask("alice", "POST", f"{one}/end", {"note": "No longer needed"}, copy=0), NORMAL, "retires it", 200,
           {"status": "retired", "end_note": "No longer needed", "ended_at": lambda value: bool(value)})
    expect(ask("alice", "GET", one, copy=1), NORMAL, "a retired one can still be read", 200, {"status": "retired"})
    expect(ask("alice", "PATCH", one, {"access": []}), WRONG, "a retired one cannot change", 409, "profile_retired")
    expect(ask("alice", "POST", "/sessions", {"profile_id": profile["id"], "name": "x", "description": "x",
                                              "ttl": "15m"}), WRONG, "a retired one cannot start", 409, "profile_retired")


def browser_use_fails_at_profiles():
    match, body = "^POST /api/v3/profiles", {"name": "Fragile", "location": "us"}
    key = str(uuid.uuid4())
    next_answer("browser-use", match, status=500)
    expect(ask("alice", "POST", "/profiles", body, key=key), "outside fails", "Browser Use fails", 502, "provider_failure")
    expect(ask("alice", "POST", "/profiles", body, key=key), "outside fails", "and the same key works afterwards", 200,
           {"status": "active"})
    next_answer("browser-use", match, status=429)
    expect(ask("alice", "POST", "/profiles", body), "outside fails", "Browser Use is too busy", 429,
           "provider_rate_limited")
    next_answer("browser-use", match, drop=True)
    expect(ask("alice", "POST", "/profiles", body), "outside fails", "Browser Use hangs up", 503, "provider_unavailable")
    next_answer("browser-use", match, status=500, after=True)
    expect(ask("alice", "POST", "/profiles", {**body, "name": "Found"}), "outside fails",
           "a profile whose answer got lost is found again", 200, {"name": "Found", "status": "active"})


def a_profile_that_gets_ready_later():
    """Browser Use made it, the answer got lost, and so did the look afterwards. The timer finishes it."""
    key, body = str(uuid.uuid4()), {"name": "Later", "location": "us"}
    next_answer("browser-use", "^POST /api/v3/profiles", status=500, after=True)
    next_answer("browser-use", "^GET /api/v3/profiles", status=500)
    answer = ask("alice", "POST", "/profiles", body, key=key)
    expect(answer, "outside fails", "Browser Use fails twice", 502, "provider_failure")

    def finish():
        done = wait_for(45, lambda: next((one for one in [ask("alice", "POST", "/profiles", body, key=key)]
                                          if one.status == 200), None))
        fact(done, covered(answer, "timer"), "a timer finishes a profile whose answer got lost", "200 within 45 s",
             done or ask("alice", "POST", "/profiles", body, key=key))
        made = [call for call in outside("browser-use", "^POST /api/v3/profiles")
                if (call["body"] or {}).get("name") == "Later"]
        fact(len(made) == 1, covered(answer, "timer"), "and Browser Use made one", 1, len(made))
    return finish


def sessions():
    key = str(uuid.uuid4())
    body = {"incognito": True, "name": "Prices", "description": "Compare shops", "ttl": "15m"}
    made = ask("alice", "POST", "/sessions", body, copy=0, key=key)
    session = made.data or {}
    expect(made, NORMAL, "starts a browser", 200, {
        "incognito": True, "status": "active", "ttl": "15m", "language": "en-US", "initiator_id": IDS["alice"],
        "participant_ids": [IDS["alice"]], "profile_id": None})
    one, provider = f"/sessions/{session['id']}", at_provider(session["id"])
    asked = provider.get("asked", {})
    fact(asked.get("timeout") == 15 and asked.get("enableRecording") is True and not asked.get("proxyCountryCode"),
         covered(made, NORMAL), "asks Browser Use for 15 minutes with a recording", "timeout 15, recording", asked)
    expect(ask("alice", "GET", one, copy=1), NORMAL, "started on copy 1, read on copy 2", 200,
           {"id": session["id"], "status": "active", "usage": {"sessions": 1}})
    expect_same(ask("bob", "GET", one), ask("bob", "GET", f"/sessions/{NOT_THERE}"))
    again = ask("alice", "POST", "/sessions", body, copy=1, key=key)
    expect(again, "same key twice", "gives the first browser again, on the other copy", 200, {"id": session["id"]})
    fact(len(stand_in(f"/browsers?session={session['id']}")) == 1, covered(again, "same key twice"),
         "Browser Use started one", 1, len(stand_in(f"/browsers?session={session['id']}")))
    expect(ask("alice", "POST", "/sessions", {**body, "name": "Other"}, key=key), "same key twice",
           "the key belongs to one request", 409, "idempotency_key_reused")
    expect(ask("carol", "POST", "/sessions", body, key=key), OTHER, "somebody else's same key starts their own", 200,
           {"id": lambda value: value != session["id"], "initiator_id": IDS["carol"]})
    key = str(uuid.uuid4())
    next_answer("browser-use", "^POST /api/v3/browsers", delay=1)
    both = together(*[lambda copy=copy: ask("alice", "POST", "/sessions", {**body, "name": "Twin"}, copy=copy, key=key)
                      for copy in (0, 1)])
    codes = sorted((one.status, one.error.get("code") or "") for one in both)
    fact(codes == [(200, ""), (409, "request_in_progress")] or
         (codes == [(200, ""), (200, "")] and both[0].data["id"] == both[1].data["id"]),
         covered(both[0], "two copies"), "one key on both copies at once starts one browser",
         "200, and 409 request_in_progress", [str(one) for one in both])
    waiting = next((one for one in both if one.status == 409), None)
    if waiting:
        fact(waiting.headers.get("retry-after") == "1", covered(waiting, "two copies"), "says when to ask again", "1",
             waiting.headers.get("retry-after"))
    twins = ask("alice", "GET", "/sessions?filter=name:Twin").data
    fact(len(twins) == 1, covered(both[0], "two copies"), "and there is one", 1, len(twins))

    for what, wrong, code in [
        ("a profile and incognito", {**body, "profile_id": NOT_THERE}, "invalid_request"),
        ("neither profile nor incognito", {**body, "incognito": False}, "invalid_request"),
        ("an unknown length", {**body, "ttl": "5m"}, "invalid_json"),
        ("no name", {**body, "name": ""}, "invalid_request"),
        ("a name of 121 letters", {**body, "name": "x" * 121}, "invalid_request"),
        ("a description of 2,001 letters", {**body, "description": "x" * 2001}, "invalid_request"),
        ("an unknown language", {**body, "language": "x"}, "invalid_json"),
    ]:
        expect(ask("alice", "POST", "/sessions", wrong), WRONG, what, 400, code)

    profile = new_profile(access=["c:bob"])
    with_profile = {"profile_id": profile["id"], "name": "Inbox", "description": "Read mail", "ttl": "30m"}
    expect_same(ask("carol", "POST", "/sessions", with_profile),
                ask("carol", "POST", "/sessions", {**with_profile, "profile_id": NOT_THERE}),
                "a hidden profile answers like one which does not exist")
    started = ask("bob", "POST", "/sessions", with_profile, copy=0)
    expect(started, OTHER, "somebody it is shared with starts it", 200,
           {"profile_id": profile["id"], "location": {"code": "de"}, "initiator_id": IDS["bob"]})
    asked = at_provider(started.data["id"]).get("asked", {})
    fact(asked.get("proxyCountryCode") == "de" and asked.get("profileId"), covered(started, NORMAL),
         "the browser goes through the profile's country", "de, with a profile", asked)
    busy = ask("alice", "POST", "/sessions", with_profile, copy=1)
    expect(busy, WRONG, "a profile runs one browser at a time, on both copies", 409, "profile_busy")
    fact(busy.error.get("details", {}).get("session_id") == started.data["id"] and
         busy.error["details"].get("actor_id") == IDS["bob"], covered(busy, WRONG), "says who uses it",
         started.data["id"], busy.error.get("details"))
    expect(ask("alice", "POST", f"/profiles/{profile['id']}/end", {"note": "x"}), WRONG,
           "a profile in use cannot be retired", 409, "profile_busy")
    expect(ask("alice", "GET", f"/sessions/{started.data['id']}"), OTHER, "the profile's owner sees it", 200,
           {"id": started.data["id"]})
    end(started.data["id"], "bob")
    both = together(*[lambda copy=copy: ask("alice", "POST", "/sessions", with_profile, copy=copy) for copy in (0, 1)])
    codes = sorted((one.status, one.error.get("code") or "") for one in both)
    fact(codes == [(200, ""), (409, "profile_busy")], covered(both[0], "two copies"),
         "one profile on both copies at once starts one browser", "200, and 409 profile_busy", [str(one) for one in both])
    for one_of_both in both:
        if one_of_both.status == 200:
            end(one_of_both.data["id"])
    expect(ask("alice", "GET", f"/profiles/{profile['id']}"), NORMAL, "a profile counts its sessions", 200,
           {"sessions_run": 2})
    return session["id"]


def connecting_and_watching(session):
    path = f"/sessions/{session}/connection"
    answer = ask("alice", "GET", path, copy=1)
    expect(answer, NORMAL, "gives the address of the browser", 200, {
        "cdp_url": at_provider(session)["cdpUrl"], "principal_id": IDS["alice"], "session_id": session})
    fact(answer.headers.get("cache-control") == "no-store", covered(answer, NORMAL), "nobody may keep the answer",
         "no-store", answer.headers.get("cache-control"))
    expect_same(ask("carol", "GET", path), ask("carol", "GET", f"/sessions/{NOT_THERE}/connection"))

    path = f"/sessions/{session}/live"
    link = ask("alice", "POST", path, copy=0)
    expect(link, NORMAL, "makes a link to the website", 200,
           {"url": lambda value: value.startswith(f"{OPTIONS.website}/sessions/{session}/live#grant=")})
    expect_same(ask("carol", "POST", path), ask("carol", "POST", f"/sessions/{NOT_THERE}/live"))
    expect(ask("alice", "POST", f"/sessions/{NOT_THERE}/live"), WRONG, "an unknown session", 404, "not_found")
    grant = link.data["url"].split("#grant=")[1]
    redeem = f"{path}/redeem"
    expect(ask("carol", "POST", redeem, {"grant": grant[:-4] + "abcd"}), WRONG, "a changed link", 400,
           "invalid_live_grant")
    expect(ask("carol", "POST", redeem, {"grant": "two words"}), WRONG, "a link with a space", 400, "invalid_request")
    expect(ask("alice", "GET", f"/sessions/{session}"), OTHER, "a wrong link lets nobody in", 200,
           {"participant_ids": [IDS["alice"]]})
    other = new_session()
    expect(ask("carol", "POST", f"/sessions/{other['id']}/live/redeem", {"grant": grant}), WRONG,
           "the link of another session", 400, "invalid_live_grant")
    expect_same(ask("carol", "POST", redeem, {"grant": "wrong"}),
                ask("carol", "POST", f"/sessions/{NOT_THERE}/live/redeem", {"grant": "wrong"}))
    seen = ask("carol", "POST", redeem, {"grant": grant}, copy=1)
    expect(seen, NORMAL, "a link from copy 1 opens on copy 2", 200, {"url": at_provider(session)["liveUrl"]})
    fact(seen.headers.get("cache-control") == "no-store", covered(seen, NORMAL), "nobody may keep the answer",
         "no-store", seen.headers.get("cache-control"))
    expect(ask("carol", "GET", f"/sessions/{session}", copy=0), OTHER, "who opened a link takes part", 200,
           {"participant_ids": lambda value: sorted(value) == sorted([IDS["alice"], IDS["carol"]])})
    expect(ask("carol", "POST", redeem, {"grant": grant}), "same key twice", "a link can be opened again", 200)
    end(other["id"])
    expect(ask("alice", "GET", f"/sessions/{other['id']}/connection"), WRONG, "not after the end", 409, None)
    expect(ask("alice", "POST", f"/sessions/{other['id']}/live"), WRONG, "no link after the end", 409,
           "session_not_active")


def ending(session):
    path = f"/sessions/{session}/end"
    expect(ask("alice", "POST", path, {"note": ""}), WRONG, "an end needs a note", 400, "invalid_request")
    expect(ask("alice", "POST", f"/sessions/{NOT_THERE}/end", {"note": "x"}), WRONG, "an unknown session", 404,
           "not_found")
    expect_same(ask("bob", "POST", path, {"note": "x"}), ask("bob", "POST", f"/sessions/{NOT_THERE}/end", {"note": "x"}))
    fact(stops(session) == 0, "POST /api/v1/sessions/{session_id}/end [somebody else]", "and nothing was stopped", 0,
         stops(session))
    done = ask("alice", "POST", path, {"note": "Prices saved"}, copy=1)
    expect(done, NORMAL, "started on copy 1, ended on copy 2", 200, {
        "status": "ended", "end_note": "Prices saved", "ended_at": lambda value: bool(value),
        "usage": {"cost": {"browser": {"currency": "USD", "micros": 6000}}}})
    again = ask("alice", "POST", path, {"note": "Again"}, copy=0)
    expect(again, "same key twice", "a second end is refused", 409, "invalid_state")
    fact(again.error.get("details") == {"status": "ended"}, covered(again, "same key twice"), "says the present state",
         {"status": "ended"}, again.error.get("details"))
    twin = new_session()["id"]
    next_answer("browser-use", "PATCH /api/v3/browsers", delay=1)
    both = together(*[lambda copy=copy: end(twin, copy=copy) for copy in (0, 1)])
    fact(sorted(one.status for one in both) == [200, 409], covered(both[0], "two copies"),
         "an end on both copies at once", [200, 409], [str(one) for one in both])
    fact(stops(twin) == 1, covered(both[0], "two copies"), "stops the browser once", 1, stops(twin))
    lost = new_session()["id"]
    next_answer("browser-use", "PATCH /api/v3/browsers", status=500, after=True)
    expect(end(lost), "outside fails", "a stop whose answer got lost still counts", 200, {"status": "ended"})
    fact(stops(lost) == 1, "POST /api/v1/sessions/{session_id}/end [outside fails]", "and was sent once", 1, stops(lost))
    stuck = new_session()["id"]
    next_answer("browser-use", "PATCH /api/v3/browsers", status=500)
    expect(end(stuck), "outside fails", "Browser Use does not stop it", 502, "provider_failure")
    expect(end(stuck), "outside fails", "and a second try does", 200, {"status": "ended", "end_note": "done"})


def browser_use_fails_at_sessions():
    match = "^POST /api/v3/browsers"
    body = {"incognito": True, "name": "Fragile", "description": "x", "ttl": "15m"}
    key = str(uuid.uuid4())
    next_answer("browser-use", match, status=429)
    expect(ask("alice", "POST", "/sessions", body, key=key), "outside fails", "Browser Use is too busy", 429,
           "provider_rate_limited")
    expect(ask("alice", "POST", "/sessions", body, key=key), "outside fails", "and the same key works afterwards", 200,
           {"status": "active"})
    next_answer("browser-use", match, status=500, after=True)
    found = ask("alice", "POST", "/sessions", body)
    expect(found, "outside fails", "a browser whose answer got lost is found again", 200, {"status": "active"})
    end(found.data["id"])
    next_answer("browser-use", match, status=201, body={"id": "strange-1", "status": "active", "cdpUrl":
                "https://127.0.0.1/x", "liveUrl": "https://live.stand-in.test/"})
    expect(ask("alice", "POST", "/sessions", body), "outside fails", "an address inside our own network is refused",
           502, "provider_failure")
    if OPTIONS.long_waits:
        next_answer("browser-use", match, status=500)
        expect(ask("alice", "POST", "/sessions", body), "outside fails", "Browser Use fails", 502, "provider_failure")


def languages():
    """A German browser gets its language through one control connection, wherever the session was started."""
    session = new_session("dave", language="de")
    path, name = f"/sessions/{session['id']}/connection", at_provider(session["id"])["id"]
    answer = ask("dave", "GET", path, copy=1)
    expect(answer, NORMAL, "a browser in another language", 200)
    told = [call["body"]["acceptLanguage"] for call in outside("cdp", f"setUserAgentOverride /{name}")]
    fact(told and set(told) == {"de,en-US,en"}, covered(answer, NORMAL), "its pages have the language before it is given out",
         "de,en-US,en", told)
    time.sleep(16)  # the timer looks after languages every 15 seconds
    open_now = stand_in("/cdp").get(name, 0)
    fact(open_now == 1, covered(answer, "two copies"), "one copy keeps the control connection", 1, open_now)
    end(session["id"], "dave", copy=1)
    left = wait_for(20, lambda: stand_in("/cdp").get(name, 0) == 0)
    fact(left, covered(answer, "two copies"), "which ends with the session, also from the other copy", 0,
         stand_in("/cdp").get(name, 0))


def lists():
    """A list with a limit is the whole list in pieces, from either copy."""
    made = [new_session("dave", name=f"Page {number}")["id"] for number in range(5)]
    for number in range(2):
        new_profile("dave", name=f"Page {number}")
    for path in ("/sessions", "/recordings", "/usage", "/profiles"):
        whole = ask("dave", "GET", path)
        expect(whole, NORMAL, "lists everything without a limit", 200, lambda data: len(data) >= 2)
        fact(whole.next is None, covered(whole, NORMAL), "and then there is no next page", None, whole.next)
        pieces, cursor, sizes = [], None, []
        while len(sizes) < 50:
            answer = ask("dave", "GET", f"{path}?limit=2" + (f"&cursor={cursor}" if cursor else ""))
            if answer.status != 200:
                break
            pieces += answer.data
            sizes.append(len(answer.data))
            cursor = answer.next
            if len(sizes) == 1 and path == "/sessions":
                extra = new_session("dave", name="Made while reading")["id"]
            if not cursor:
                break
        fact(pieces == [strip(one, whole.data) for one in whole.data], covered(answer, "pages"),
             "pages of two, read from both copies in turn, make the whole list", [ident(one) for one in whole.data],
             [ident(one) for one in pieces])
        for query, field in [("limit=0", "limit"), ("limit=201", "limit"), ("cursor=abc", "limit"),
                             ("limit=5&cursor=abc", "cursor")]:
            answer = ask("dave", "GET", f"{path}?{query}")
            expect(answer, WRONG, f"?{query}", 400, "invalid_request")
            fact([one["field"] for one in answer.error.get("fields", [])] == [field], covered(answer, WRONG),
                 "names the field", field, answer.error.get("fields"))
        expect(ask("dave", "GET", f"{path}?limit=many"), WRONG, "?limit=many", 400, "invalid_query")
        expect(ask("dave", "GET", f"{path}?surprise=1"), WRONG, "?surprise=1", 400, "invalid_query")
        expect(ask("dave", "GET", f"{path}?filter=color:red"), WRONG, "an unknown filter", 400, "invalid_filter")
        theirs = {ident(one) for one in ask("scout", "GET", path).data}
        answer = ask("scout", "GET", path)
        fact(not theirs & {ident(one) for one in whole.data}, covered(answer, OTHER), "shows nothing of somebody else",
             "nothing in common", theirs)
    for path, filter_, wanted in [
        ("/sessions", "name:page*", 5), ("/sessions", "is:active -> name:Page 3", 1), ("/sessions", "is:ended -> name:page*", 0),
        ("/sessions", "is:mine -> is:incognito -> description:a test -> name:page*", 5),
        ("/sessions", "for:c:dave -> name:page 1", 1), ("/sessions", "for:c:alice", 0),
        ("/recordings", "contains:PAGE", 5), ("/recordings", "is:mine -> name:Page 1", 1), ("/recordings", "is:shared", 0),
        ("/usage", "between:01-01-2020=02-01-2020", 0), ("/usage", "for:c:dave -> between:01-01-2020=01-01-2099", None),
    ]:
        answer = ask("dave", "GET", f"{path}?{urllib.parse.urlencode({'filter': filter_})}")
        expect(answer, "filter", f"{filter_}", 200,
               lambda data, wanted=wanted: len(data) >= 5 if wanted is None else len(data) == wanted)
    # Account IDs are public: everybody may look one up, here as well as when sharing a profile.
    for path in ("/sessions", "/recordings", "/usage"):
        expect(ask("dave", "GET", f"{path}?filter=for:c:alice"), "filter", "the ID of an account", 200, [])
        expect(ask("dave", "GET", f"{path}?filter=for:{DORA}"), "filter", "the account of an organization", 200, [])
        expect(ask("dave", "GET", f"{path}?filter=for:c:nobody"), "filter", "an ID which no account has", 400,
               "invalid_request")
    return made + [extra]


def ident(item):
    return item.get("id") or item.get("session_id")


def strip(item, _):
    return item


def usage(session):
    path = f"/usage/{session}"
    answer = ask("alice", "GET", path, copy=1)
    expect(answer, NORMAL, "tells what an ended session cost", 200, {
        "session_id": session, "cost": {"browser": {"currency": "USD", "micros": 6000}, "total": {"micros": 27000}}})
    expect(ask("carol", "GET", path), OTHER, "who took part sees it", 200, {"session_id": session})
    expect_same(ask("bob", "GET", path), ask("bob", "GET", f"/usage/{NOT_THERE}"))
    running = new_session("bob")["id"]
    before = at_provider(running)["looks"]
    expect(ask("bob", "GET", f"/usage/{running}"), NORMAL, "a running session is brought up to date", 200,
           {"cost": {"browser": {"micros": 1000}}})
    fact(at_provider(running)["looks"] > before, "GET /api/v1/usage/{session_id} [normal]", "by asking Browser Use",
         "one look", at_provider(running)["looks"] - before)
    next_answer("browser-use", "^GET /api/v3/browsers", status=500)
    expect(ask("bob", "GET", f"/usage/{running}"), "outside fails", "and still answers when Browser Use fails", 200)
    end(running, "bob")


def reading_the_web():
    answer = ask("alice", "POST", "/search", {"query": "browser tests", "language": "en", "location": "US", "page": 1,
                                              "include_domains": ["example.com"], "exclude_domains": ["bad.example"]})
    expect(answer, NORMAL, "searches", 200, {"page": 1, "results": lambda value: len(value) == 2 and value[0]["rank"] == 11
                                             and value[0]["published_at"] == "2026-12-01T00:00:00Z"})
    sent = urllib.parse.unquote_plus(outside("tinyfish", "^GET")[-1]["path"])
    fact("query=browser tests (site:example.com) -site:bad.example" in sent and "language=en" in sent,
         covered(answer, NORMAL), "asks TinyFish with the sites in the question", "site:… -site:…", sent)
    for what, wrong, status, code in [
        ("no question", {"query": " "}, 400, "invalid_request"),
        ("page 11", {"query": "x", "page": 11}, 400, "invalid_request"),
        ("a wrong site", {"query": "x", "include_domains": ["https://example.com/"]}, 400, "invalid_request"),
        ("news", {"query": "x", "type": "news"}, 501, "provider_unsupported"),
        ("only new results", {"query": "x", "recency_minutes": 5}, 501, "provider_unsupported"),
        ("a day after the other", {"query": "x", "after": "2026-02-02", "before": "2026-01-01"}, 400, "invalid_request"),
    ]:
        expect(ask("alice", "POST", "/search", wrong), WRONG, what, status, code)
    next_answer("tinyfish", "^GET", status=500)
    expect(ask("alice", "POST", "/search", {"query": "x"}), "outside fails", "TinyFish fails", 502, "provider_failure")
    next_answer("tinyfish", "^GET", status=429, headers={"retry-after": "1"}, times=2)  # one for each key
    expect(ask("alice", "POST", "/search", {"query": "patience"}), "outside fails",
           "TinyFish asks to wait, and the server does", 200, {"queued_ms": lambda value: value >= 500})

    urls = [f"https://example.com/{number}" for number in range(11)] + ["https://example.com/missing"]
    answer = ask("scout", "POST", "/fetch", {"urls": urls, "format": "markdown", "links": True})
    expect(answer, NORMAL, "reads 12 pages in the order asked", 200, {"items": lambda items:
           [one["url"] for one in items] == urls and [one["status"] for one in items] == ["ok"] * 11 + ["error"]
           and items[0]["links"] == ["https://example.com/next"]})
    fact("secret detail" not in str(answer), covered(answer, NORMAL), "tells nothing about TinyFish's own error",
         "a general text", answer.data["items"][-1] if answer.data else answer)
    batches = [len(call["body"]["urls"]) for call in outside("tinyfish", "^POST")]
    fact(batches == [10, 2], covered(answer, NORMAL), "in groups of ten", [10, 2], batches)
    expect(ask("alice", "POST", "/fetch", {"urls": ["https://example.com/x"], "format": "json"}), NORMAL,
           "reads a page as JSON", 200, {"items": lambda items: json.loads(items[0]["content"]) == {"title": "Invented"}})
    for what, wrong, status, code in [
        ("no address", {"urls": []}, 400, "invalid_request"),
        ("1,001 addresses", {"urls": ["https://example.com/"] * 1001}, 400, "invalid_request"),
        ("an address of another kind", {"urls": ["file:///etc/passwd"]}, 400, "invalid_request"),
        ("an unknown format", {"urls": ["https://example.com/"], "format": "pdf"}, 400, "invalid_json"),
        ("parts of a page", {"urls": ["https://example.com/"], "include_selectors": ["main"]}, 501, "provider_unsupported"),
        ("a body of 3 MB", {"urls": ["https://example.com/" + "x" * 3_000_000]}, 400, "invalid_json"),
    ]:
        expect(ask("alice", "POST", "/fetch", wrong), WRONG, what, status, code)
    next_answer("tinyfish", "^POST", drop=True)
    expect(ask("alice", "POST", "/fetch", {"urls": ["https://example.com/"]}), "outside fails", "TinyFish hangs up", 503,
           "provider_unavailable")


def a_record_which_makes_no_sense():
    """A length of 17 minutes does not exist. The server must not guess, and api-test.sh looks for the cause in its log."""
    session = new_session("helper", name="Broken record")["id"]
    right = sql(f"SELECT expires_at FROM sessions WHERE id = '{session}'")[0][0]
    wrong = (datetime.fromisoformat(right) + timedelta(minutes=2)).strftime("%Y-%m-%dT%H:%M:%S") + right[19:]
    sql(f"UPDATE sessions SET expires_at = '{wrong}' WHERE id = '{session}'")
    try:
        for path in (f"/sessions/{session}", "/recordings"):
            expect(ask("helper", "GET", path, broken=True), "broken record", "is an error, and no guess", 500, "internal")
        expect(ask("alice", "GET", "/recordings"), "broken record", "and nobody else notices", 200)
    finally:
        sql(f"UPDATE sessions SET expires_at = '{right}' WHERE id = '{session}'")
    expect(ask("helper", "GET", f"/sessions/{session}"), "broken record", "repaired, it can be read again", 200)
    end(session, "helper")


def a_character_which_postgres_cannot_keep():
    """NUL in every kind of text. The answer says 400, or that there is no such item, but never 500."""
    session = {"incognito": True, "name": "x", "description": "x", "ttl": "15m"}
    for method, path, body in [
        ("POST", "/profiles", {"name": "a\0b", "location": "de"}),
        ("POST", "/sessions", {**session, "name": "a\0b"}), ("POST", "/sessions", {**session, "description": "a\0b"}),
        ("POST", "/sessions", {**session, "incognito": False, "profile_id": "a\0b"}),
        ("GET", "/profiles/a%00b", None), ("GET", "/sessions/a%00b", None), ("GET", "/recordings/a%00b", None),
        ("GET", "/usage/a%00b", None), ("POST", "/sessions/a%00b/end", {"note": "x"}),
        ("GET", "/sessions?filter=name:a%00b", None), ("GET", "/recordings?filter=profile:a%00b", None),
        ("GET", "/recordings?filter=contains:a%00b", None), ("GET", "/sessions?limit=5&cursor=a%00b", None),
    ]:
        answer = ask("alice", method, path, body)
        kept = method == "GET" and "?" in path and answer.status == 200 and answer.data == []
        fact(answer.status in (400, 404) or kept, covered(answer, WRONG), f"a NUL in {path if body is None else body}",
             "400, 404 or an empty list", answer)


def removed_operations():
    for method, path in [("GET", f"/sessions/{NOT_THERE}/logs"), ("POST", f"/sessions/{NOT_THERE}/commands")]:
        answer = ask(None, method, path, b"private" if method == "POST" else None)
        name = covered(answer, NORMAL)
        fact((answer.status, answer.error.get("code")) == (410, "command_history_removed"), name, "says it is gone",
             "410 command_history_removed", answer)


def accounts_fails():
    fresh = stand_in("/tokens", {"name": "alice"})["token"]
    next_answer("accounts", "introspect", status=500)
    answer = ask(fresh, "GET", "/me", copy=0)
    expect(answer, "outside fails", "Accounts fails", 503, "accounts_unavailable")
    next_answer("accounts", "introspect", status=429, headers={"retry-after": "7"})
    answer = ask(fresh, "GET", "/me", copy=0)
    expect(answer, "outside fails", "Accounts is too busy", 429, "accounts_unavailable")
    fact(answer.headers.get("retry-after") == "7", covered(answer, "outside fails"), "says when to try again", "7",
         answer.headers.get("retry-after"))
    if ("GET", "/readyz") in TESTED:
        next_answer("accounts", "", status=500, times=5)
        answer = ask(None, "GET", "/readyz", copy=0)
        fact(answer.status == 200, covered(answer, "outside fails"), "a copy is ready also without Accounts", 200, answer)
    stand_in("/reset", {})
    expect(ask(fresh, "GET", "/me", copy=0), NORMAL, "and it works again afterwards", 200, {"name": "c:alice"})


def webhooks():
    def send(copy, path="/webhooks/accounts", **wish):
        answer = stand_in("/webhook", {"to": OPTIONS.copy[copy] + path, "name": "bob", **wish})
        shown = Answer("POST", path, None, copy + 1, answer["status"], {}, json.dumps(answer["answer"]).encode())
        return shown, answer["event_id"]

    first, event = send(0)
    fact((first.status, first.json) == (200, {"received": True, "duplicate": False}), covered(first, NORMAL),
         "a signed event is taken", {"received": True, "duplicate": False}, first)
    again, _ = send(1, event_id=event)
    fact((again.status, again.json) == (200, {"received": True, "duplicate": True}), covered(again, "same key twice"),
         "the other copy knows the same event", {"received": True, "duplicate": True}, again)
    slash, _ = send(1, path="/webhooks/accounts/")
    fact(slash.status == 200, covered(slash, NORMAL), "also with a slash at the end", 200, slash)
    for what, wish in [
        ("another key", {"secret": "whsec_other"}), ("a wrong signature", {"signature": "v1=" + "0" * 64}),
        ("a signature which is no signature", {"signature": "hello"}), ("an old event", {"age": 301}),
        ("an event from the future", {"age": -301}), ("an event for another app", {"app_id": "other"}),
        ("an event for a Silicon's own hook", {"silicon": "si:scout"}), ("a body which is no event", {"body": "{}"}),
        ("no signature", {"without": ["x-accounts-signature"]}), ("no time", {"without": ["x-accounts-timestamp"]}),
        ("no event id", {"without": ["x-accounts-event-id"]}),
    ]:
        for path in ("/webhooks/accounts", "/webhooks/accounts/") if what == "another key" else ("/webhooks/accounts",):
            answer, _ = send(0, path=path, **wish)
            fact(answer.status == 401, covered(answer, WRONG), f"{what} is refused", 401, answer)
    kept = sql("SELECT count(*) FROM accounts_webhook_receipts")
    fact(int(kept[0][0]) == 2, covered(first, NORMAL), "each event is written down once", 2, kept)

    # Taking access away has to reach the copy which did not get the event.
    for copy in (0, 1):
        expect(ask("bob", "GET", "/me", copy=copy), NORMAL, f"Bob is signed in on copy {copy + 1}", 200)
    stand_in("/people", {"name": "bob", "tokens": False})
    send(0)
    here = ask("bob", "GET", "/me", copy=0)
    expect(here, NOBODY, "access taken away ends at once on the copy which was told", 401, "unauthenticated")
    there = wait_for(3, lambda: next((one for one in [ask("bob", "GET", "/me", copy=1)] if one.status == 401), None))
    fact(there, covered(here, "two copies"), "and within 3 seconds on the other one", "401 unauthenticated",
         there or "still signed in")
    stand_in("/people", {"name": "bob", "tokens": True})
    expect(ask("bob", "GET", "/me", copy=0), NORMAL, "access given back works", 200)
    ask("bob", "GET", "/me", copy=1)
    stand_in("/people", {"name": "bob", "tokens": False})
    gone = wait_for(16, lambda: all(ask("bob", "GET", "/me", copy=copy).status == 401 for copy in (0, 1)))
    fact(gone, covered(here, "timer"), "without an event it ends within 15 seconds, on both copies", 401, "still signed in")
    stand_in("/people", {"name": "bob", "tokens": True})


# --- The same answer for everything a person cannot see -------------------------------------------


def calls_with_an_id():
    """(name of the ID, method, route with ID in it, body) for every call which takes one, from openapi.json and the
    router. The second result has what this does not understand, such as an ID with a new name."""
    calls, unknown = [], []
    for method, route in sorted(TESTED):
        described = SPEC["paths"].get(route, {}).get(method.lower(), {})
        content = described.get("requestBody", {}).get("content", {}).get("application/json", {})
        body = json.loads(json.dumps(content.get("example")).replace("\\u2026", "x"))
        if "{attempt_id}" in route:
            body = {"state": "x", "code": "x", "contract_version": 2}
        names = re.findall(r"\{([^}]+)\}", route)
        if names:
            calls.append((names[0], method, re.sub(r"\{[^}]+\}", "ID", route), body))
        schema = content.get("schema", {})
        schema = SPEC["components"]["schemas"].get(schema.get("$ref", "").split("/")[-1], schema)
        inside = [name for name in schema.get("properties", {}) if re.search(r"(^|_)ids?$", name)]
        calls += [(name, method, route, {**body, name: "ID"}) for name in inside]
        for parameter in described.get("parameters", []):
            if parameter["in"] == "query" and parameter["name"] == "filter":
                for word, value in re.findall(r"(\w+):<([^>]+)>", parameter["description"]):
                    if value.endswith(" id"):
                        calls.append((value.replace(" ", "_"), method, f"{route}?filter={word}:ID", None))
                    elif value not in ("text", "pattern", "account"):
                        unknown.append(f"{method} {route}?filter={word}:<{value}>")
            elif parameter["name"] not in ("limit", "cursor", "Idempotency-Key", *names):
                unknown.append(f"{method} {route}: {parameter['name']}")
        unknown += [f"{method} {route}: {name}" for name in names[1:]]
    return calls, unknown + [f"{method} {route}: {name}" for name, method, route, _ in calls if name not in UNSEEN]


def times(method, *calls, count=100):
    """Milliseconds of `count` requests for each of the calls, which take turns on one open connection."""
    address = urllib.parse.urlsplit(OPTIONS.copy[0])
    connection = HTTPConnection(address.hostname, address.port, timeout=30)
    headers = {"authorization": "Bearer test.dave.token", "content-type": "application/json"}
    taken = [[] for _ in calls]
    for turn in range(count):
        for number in range(len(calls)) if turn % 2 else reversed(range(len(calls))):
            path, body = calls[number]
            path = path if path.startswith("/api") else API + path
            started = time.perf_counter()
            connection.request(method, path, None if body is None else json.dumps(body), headers)
            connection.getresponse().read()
            taken[number].append((time.perf_counter() - started) * 1000)
    connection.close()
    return taken


def what_a_person_cannot_see():
    """An item which is hidden from Dave, and an ID which nobody has: he gets the same answer in the same time."""
    retired, used = new_profile()["id"], new_profile()["id"]
    ask("alice", "POST", f"/profiles/{retired}/end", {"note": "x"})
    running, ended = new_session(profile_id=used)["id"], new_session()["id"]
    end(ended)
    UNSEEN["profile_id"] = {"free": new_profile()["id"], "in use": used, "retired": retired}
    UNSEEN.setdefault("session_id", {}).update({"running": running, "ended": ended})
    UNSEEN["attempt_id"] = {"started": ask(None, "POST", "/auth/attempts", {"identity_kind": "carbon"}).data["attempt_id"]}
    calls, unknown = calls_with_an_id()
    fact(not unknown, "what a person cannot see", f"all {len(calls)} calls with an ID are tested", "nothing new", unknown)

    def filled(value, item):
        return json.loads(json.dumps(value).replace("ID", item))

    def seen(answer, item):
        headers = {name.lower(): value for name, value in answer.headers.items()}
        for name in ("date", "x-request-id"):
            headers.pop(name, None)
        text = answer.body.decode(errors="replace").replace(item, "ID")
        return answer.status, re.sub(r'"request_id":"[^"]*"', "", text), headers

    for name, method, route, body in calls:
        for state, item in UNSEEN.get(name, {}).items():
            made_up = str(uuid.uuid4()) if name == "attempt_id" else NOT_THERE
            answers = [ask("dave", method, filled(route, one), filled(body, one), copy=0) for one in (item, made_up)]
            kind = f"{covered(answers[0], OTHER)}{' ' + route[route.index('?'):] if '?' in route else ''}, {state}"
            hidden, nothing = seen(answers[0], item), seen(answers[1], made_up)
            fact(hidden == nothing, kind, "the same answer for everything a person cannot see", nothing, hidden)
            asked = [(filled(route, one), filled(body, one)) for one in (item, made_up)]
            hidden, nothing = times(method, *asked)
            # A real difference shows in both halves of the measurement, chance does not.
            half = len(hidden) // 2
            middle = [(statistics.median(hidden[part]), statistics.median(nothing[part]))
                      for part in (slice(None), slice(half), slice(half, None))]
            clear = all(max(pair) > 1.3 * min(pair) and max(pair) - min(pair) > 0.5 for pair in middle)
            fact(not clear, kind, f"in the same time: {middle[0][0]:.2f} ms, and {middle[0][1]:.2f} ms for a made-up ID",
                 "no clear difference", f"both halves: {middle[1:]}")
    end(running)


# --- Work on timers ------------------------------------------------------------------------------


def sessions_that_run_out():
    many = [new_session("carol", name=f"Runs out {number}")["id"] for number in range(6)]
    UNSEEN.setdefault("session_id", {})["run out"] = many[0]
    slow = new_session("carol", name="Stops at the second try")["id"]
    name = "session time limit [timer]"
    match = f"PATCH /api/v3/browsers/{at_provider(slow)['id']}"
    next_answer("browser-use", match, status=500)
    for session in many + [slow]:
        run_out(session)
    # The timers take these sessions within 15 seconds. All that time the lists are read from both copies.
    lists_read, wrong, until = [], [], time.time() + 25

    def read_lists(number):
        for turn in itertools.count(number):
            if time.time() > until or len(wrong) >= ENOUGH:
                return
            path = ["/recordings", "/recordings?filter=is:mine", "/sessions", "/usage"][turn % 4]
            answer = ask("carol", "GET", path, copy=number % 2)
            (lists_read if answer.status == 200 else wrong).append(answer)

    readers = [threading.Thread(target=read_lists, args=(number,), daemon=True) for number in range(4)]
    for reader in readers:
        reader.start()

    def finish():
        for reader in readers:
            reader.join(40)
        fact(lists_read and not wrong, name, f"{len(lists_read)} lists read at that time from both copies all come",
             "200 each time", f"{len(wrong)} others, the first: {wrong[0] if wrong else 'none was read'}")
        strange = []

        def states():
            read = [ask("carol", "GET", f"/sessions/{one}") for one in many + [slow]]
            strange.extend(str(answer) for answer in read if answer.status != 200)
            return [answer.data["status"] if answer.data else answer.status for answer in read]

        # Answers which are no state are no reason to wait for the full time.
        wait_for(60, lambda: set(states()) == {"expired"} or len(strange) >= ENOUGH)
        came = states()
        fact(set(came) == {"expired"}, name, "sessions which run out end by themselves", "expired", came)
        fact(not strange, name, "and can be read all the time", "200", strange[:3])
        return lambda: [
            fact([stops(one) for one in many] == [1] * 6, name, "each was stopped exactly once at Browser Use", [1] * 6,
                 [stops(one) for one in many]),
            fact(stops(slow) == 1, name, "one which did not stop at first was tried again", 1, stops(slow)),
            expect(end(many[0], "carol"), WRONG, "one which ran out cannot be ended", 409, "invalid_state"),
        ]
    return finish


def recordings(session):
    """`session` belongs to Alice, Carol watched it, and it has ended."""
    path = f"/recordings/{session}"
    first = ask("alice", "GET", path)
    expect(first, NORMAL, "there is one for an ended session", 200,
           {"status": lambda value: value in ("pending", "available"), "owner_id": IDS["alice"]})
    expect(ask("carol", "GET", path), OTHER, "who watched sees it", 200, {"session_id": session})
    expect_same(ask("bob", "GET", path), ask("bob", "GET", f"/recordings/{NOT_THERE}"))
    expect(ask("alice", "POST", f"/recordings/{NOT_THERE}/request"), WRONG, "an unknown recording", 404, "not_found")
    expect(ask("alice", "POST", f"/recordings/{NOT_THERE}/trash"), WRONG, "an unknown recording", 404, "not_found")
    running = new_session()["id"]
    expect(ask("alice", "POST", f"/recordings/{running}/trash"), WRONG, "not while the session runs", 409, "invalid_state")
    expect(ask("alice", "POST", f"/recordings/{running}/request"), WRONG, "nothing to ask for while it runs", 409,
           "invalid_state")
    end(running)

    # Three more, each with something going wrong.
    stand_in("/browsers", {"recording": "never"})
    without = new_session(name="No video")["id"]
    end(without)
    stand_in("/browsers", {"recording": "later"})
    later = new_session(name="Video comes later")["id"]
    end(later)
    stand_in("/browsers", {"recording": "at-stop"})
    broken = new_session(name="Compressor fails once")["id"]
    key = f"recordings/archive/{broken}.mp4"

    def state(one):
        return (ask("alice", "GET", f"/recordings/{one}").data or {}).get("status")

    def finish():
        done = wait_for(75, lambda: state(session) == "available")
        answer = ask("alice", "GET", path, copy=1)
        expect(answer, "timer", "the video is ready some time after the end", 200, {
            "status": "available", "storage": "ready", "briefcase_link": lambda value: bool(value),
            "size_bytes": 14, "ready_until": lambda value: bool(value), "purge_at": lambda value: bool(value)})
        if done:
            link = answer.data["briefcase_link"]
            status, headers, body = http("GET", link)
            fact((status, body, headers.get("content-type")) == (200, b"invented video", "video/mp4"),
                 covered(answer, "timer"), "the link opens the video", 200, f"{status} {body[:200]}")
            fact(f'{session}.mp4' in (headers.get("content-disposition") or ""), covered(answer, "timer"),
                 "with a name for the file", f"{session}.mp4", headers.get("content-disposition"))
            theirs = ask("carol", "GET", "/recordings?filter=is:shared", copy=0)
            expect(theirs, OTHER, "who watched finds it in the list, with a link", 200, lambda data: any(
                one["session_id"] == session and one.get("briefcase_link") for one in data))
        objects = stand_in("/objects")
        writes = [objects.get(f"recordings/{kind}/{session}.mp4", {}).get("writes") for kind in ("ready", "archive")]
        fact(writes == [1, 1], covered(answer, "timer"), "it was stored once", [1, 1], writes)
        failed = wait_for(60, lambda: state(without) == "failed")
        fact(failed, covered(answer, "timer"), "a session without a video says so", "failed", state(without))
        came = wait_for(75, lambda: state(later) == "available")
        fact(came, covered(answer, "timer"), "a video which comes later is stored too", "available", state(later))
        # Now the compressor fails once. The next try is five minutes later, so the clock is helped.
        next_answer("lambda", "", about=broken, status=200, body={"errorType": "Sandbox.Timedout", "errorMessage": "invented"},
                    headers={"x-amz-function-error": "Unhandled"})
        end(broken)
        tried = wait_for(40, lambda: any((call["body"] or {}).get("archive_key") == key for call in outside("lambda")))
        time.sleep(1)
        waits = sql(f"SELECT attempts FROM outbox WHERE id = 'recording.store:{broken}' AND done_at IS NULL")
        fact(tried and waits and int(waits[0][0]) == 1 and state(broken) == "pending", covered(answer, "outside fails"),
             "a compressor which fails is asked again later", "pending, 1 try", f"{state(broken)}, tries {waits}")
        sql(f"UPDATE outbox SET next_attempt_at = '2026-01-01T00:00:00.000Z' WHERE id = 'recording.store:{broken}'")
        came = wait_for(45, lambda: state(broken) == "available")
        fact(came, covered(answer, "outside fails"), "and then stores the video", "available", state(broken))

        trash = f"{path}/trash"
        expect(ask("carol", "POST", trash), OTHER, "who only watched may not trash it", 403, "forbidden")
        gone = ask("alice", "POST", trash, copy=0)
        UNSEEN.setdefault("session_id", {})["with a deleted video"] = session
        expect(gone, NORMAL, "who started the session trashes it", 200,
               {"status": "trashed", "briefcase_link": None, "trashed_at": lambda value: bool(value)})
        expect(ask("alice", "POST", trash, copy=1), "same key twice", "a second time changes nothing", 200,
               {"trashed_at": gone.data["trashed_at"]})
        left = [one["session_id"] for one in ask("carol", "GET", "/recordings", copy=1).data]
        hidden = ask("carol", "GET", path, copy=1)
        fact(session not in left or hidden.data.get("status") == "trashed", covered(gone, OTHER),
             "it is gone for the others too", "not in the list, or trashed", hidden)
        # Not `key`: Python would take that name from the function around this one as well.
        twice = {stored: one["writes"] for stored, one in stand_in("/objects").items()
                 if one["writes"] != 1 and "recordings/" in stored}
        fact(not twice, covered(answer, "timer"), "no video was stored twice", {}, twice)
    return finish


def an_archived_recording():
    """The archive says that the video is two days old, so it has to be asked for."""
    session = new_session(name="From the archive", profile_id=new_profile(access=["si:scout"])["id"])["id"]
    path, key = f"/recordings/{session}", f"recordings/archive/{session}.mp4"
    stand_in("/objects", {"key": key, "age_days": 2})
    end(session)

    def finish():
        there = wait_for(45, lambda: ask("alice", "GET", path).data.get("storage") == "archived")
        answer = ask("alice", "GET", path)
        expect(answer, "timer", "a day later the video is in the archive, without a link", 200,
               {"status": "available", "storage": "archived", "briefcase_link": None})
        request = f"{path}/request"
        next_answer("s3", "^POST", status=503, body="<Error><Code>SlowDown</Code></Error>")
        expect(ask("alice", "POST", request), "outside fails", "the archive does not take the request", 503,
               "archive_unavailable")
        expect_same(ask("bob", "POST", request), ask("bob", "POST", f"/recordings/{NOT_THERE}/request"))
        asked = ask("scout", "POST", request, copy=0)
        expect(asked, NORMAL, "somebody who sees it asks for it", 200, {
            "storage": "requested", "briefcase_link": None, "requested_at": lambda value: bool(value)})
        expect(ask("alice", "POST", request, copy=1), "same key twice", "asking again changes nothing", 200,
               {"storage": "requested", "requested_at": asked.data and asked.data["requested_at"]})
        restores = [call for call in outside("s3", f"^POST .*{session}") if call["status"] == 202]
        fact(len(restores) == 1, covered(asked, NORMAL), "the archive was asked once", 1, len(restores))
        stand_in("/objects", {"key": key, "age_days": 2, "restore": "ready"})
        if not there or not OPTIONS.long_waits:
            return
        # The archive is looked at every five minutes.
        back = wait_for(330, lambda: ask("alice", "GET", path).data.get("storage") == "ready")
        answer = ask("alice", "GET", path)
        expect(answer, "timer", "the requested video is back within five minutes", 200,
               {"storage": "ready", "briefcase_link": lambda value: "recordings/archive/" in value})
        if back:
            status, _, body = http("GET", answer.data["briefcase_link"])
            fact((status, body) == (200, b"invented video"), covered(answer, "timer"), "and its link opens the video", 200,
                 f"{status} {body[:200]}")
    return finish


# --- Starting and stopping -----------------------------------------------------------------------


class Alone:
    """The same server program with a database and stand-ins of its own, so that nothing else touches them."""

    control = "http://127.0.0.1:9200"

    def __init__(self):
        """Port 8083 for the server, 9200 to 9206 for the stand-ins."""
        ports = dict(zip(["control", "accounts", "browser-use", "tinyfish", "s3", "lambda", "cdp"], range(9200, 9207)))
        certificate = Path(os.environ.get("SSL_CERT_FILE", "none")).with_name("cdp.crt")
        remote = [f"--cdp-cert={certificate}", f"--cdp-key={certificate.with_suffix('.key')}"]
        self.stand_ins = subprocess.Popen([sys.executable, Path(__file__).with_name("stand-ins.py"),
                                           *(f"--{name}={port}" for name, port in ports.items()),
                                           *(remote if certificate.exists() else [])], stdout=subprocess.DEVNULL)
        name = f"alone_{uuid.uuid4().hex}"
        sql(f"CREATE DATABASE {name}")
        self.database = urllib.parse.urlsplit(OPTIONS.database)._replace(path=f"/{name}").geturl()
        address = "http://127.0.0.1:{}".format
        self.settings = {**os.environ, "PORT": "8083", "SB_DATABASE_URL": self.database,
                         "SILICON_ACCOUNTS_BACKEND_URL": address(ports["accounts"]),
                         "BROWSER_USE_API_URL": address(ports["browser-use"]),
                         "TINYFISH_SEARCH_URL": address(ports["tinyfish"]) + "/search",
                         "TINYFISH_FETCH_URL": address(ports["tinyfish"]) + "/fetch",
                         "AWS_ENDPOINT_URL_S3": address(ports["s3"]), "AWS_ENDPOINT_URL_LAMBDA": address(ports["lambda"])}
        self.kept, self.servers = (OPTIONS.copy, OPTIONS.control), []

    def __enter__(self):
        OPTIONS.copy, OPTIONS.control = ["http://127.0.0.1:8083"] * 2, self.control
        wait_for(20, lambda: http("GET", self.control + "/healthz")[0] == 200)
        subprocess.run([OPTIONS.program, "migrate"], env=self.settings, check=True, timeout=60)
        return self

    def __exit__(self, *_):
        OPTIONS.copy, OPTIONS.control = self.kept
        self.stand_ins.kill()
        self.stand_ins.wait()
        self.end_all()

    def end_all(self):
        for server in self.servers:
            server.kill()
            server.wait()

    def start(self, **more):
        self.end_all()  # a check which failed may have left one
        server = subprocess.Popen([OPTIONS.program, "serve"], env={**self.settings, **more})
        self.servers.append(server)
        if not wait_for(20, lambda: http("GET", OPTIONS.copy[0] + "/readyz")[0] == 200):
            server.kill()
            raise RuntimeError("the server did not start")
        return server


def on_its_own(*works):
    with Alone() as alone:
        for work in works:
            section(work, alone)


def leaves(server, seconds):
    """Ask it to stop. Gives the seconds it took and its exit code."""
    started = time.time()
    server.send_signal(signal.SIGTERM)
    try:
        code = server.wait(seconds)
    except subprocess.TimeoutExpired:
        server.kill()
        code = f"still running after {seconds} s"
    return time.time() - started, code


def a_practice_copy(alone):
    """It has the records, the sign-in with Accounts, and nothing else from outside."""
    server = alone.start()
    expired, profile = new_session(name="Ran out")["id"], new_profile()["id"]
    took, code = leaves(server, 60)
    fact(took < 8 and code == 0, "stopping", "a copy with nothing to do leaves within a few seconds", "under 8 s, code 0",
         f"{took:.1f} s, code {code}")
    run_out(expired, alone.database)
    stand_in("/reset", {})
    server = alone.start(SB_PRACTICE_COPY="true", BROWSER_USE_API_KEY="practice", TINYFISH_API_KEYS="practice",
                         SB_RECORDINGS_COMPRESSOR="practice")
    name = "practice copy"
    time.sleep(40)  # longer than two rounds of the timers
    for path in ("/me", "/sessions", f"/sessions/{expired}", "/profiles", "/recordings", "/usage"):
        expect(ask("alice", "GET", path), name, "shows the records", 200)
    session = {"incognito": True, "name": "x", "description": "x", "ttl": "15m"}
    for method, path, body in [
        ("POST", "/profiles", {"name": "x", "location": "de"}), ("PATCH", f"/profiles/{profile}", {"name": "x"}),
        ("POST", "/sessions", session), ("POST", "/sessions", {**session, "incognito": False, "profile_id": profile}),
        ("POST", f"/sessions/{expired}/end", {"note": "x"}), ("GET", f"/sessions/{expired}/connection", None),
        ("GET", "/usage/limits", None), ("POST", "/search", {"query": "x"}),
        ("POST", "/fetch", {"urls": ["https://example.com/"]}),
    ]:
        expect(ask("alice", method, path, body), name, "says that it can not do this", 503, "practice_copy")
    asked = [f"{call['service']} {call['method']} {call['path']}" for call in stand_in("/calls")]
    fact(not [one for one in asked if not one.startswith("accounts ")], name,
         "asks nobody outside but Accounts, although a session has run out", "nothing", asked[:5])
    state = sql(f"SELECT status FROM sessions WHERE id = '{expired}'", alone.database)
    fact(state == [("active",)], name, "leaves that session as it is", "active", state)
    leaves(server, 60)
    server = alone.start()
    over = wait_for(45, lambda: ask("alice", "GET", f"/sessions/{expired}").data["status"] == "expired")
    fact(over and stops(expired) == 1, name, "a normal copy afterwards ends that session once", "expired, 1 stop",
         f"{over}, {stops(expired)} stops")
    leaves(server, 60)


def stopping_in_the_middle_of_work(alone):
    """The normal case: 30 seconds to stop, while Browser Use and the compressor need 40."""
    server = alone.start()
    found, lost = new_profile(name="Found")["id"], new_profile(name="Lost")["id"]
    shop = new_profile(name="Ends")["id"]
    ending = new_session(name="Ends", profile_id=shop)["id"]
    video = new_session(name="Video")["id"]
    end(video)
    next_answer("lambda", "", about=video, delay=40)
    tries = lambda: sql(f"SELECT attempts FROM outbox WHERE id = 'recording.store:{video}' AND done_at IS NULL",
                        alone.database)
    storing = wait_for(45, lambda: tries() and int(tries()[0][0]) == 1)
    starts = {
        found: ({"profile_id": found, "name": "Found", "description": "x", "ttl": "15m"}, str(uuid.uuid4())),
        lost: ({"profile_id": lost, "name": "Lost", "description": "x", "ttl": "30m"}, str(uuid.uuid4())),
    }
    # The browser of the first start exists in the end, but its answer comes too late. The second never exists.
    next_answer("browser-use", "^POST /api/v3/browsers", about='"timeout":15', delay=40)
    next_answer("browser-use", "^POST /api/v3/browsers", about='"timeout":30', delay=40, drop=True)
    next_answer("browser-use", f"PATCH /api/v3/browsers/{at_provider(ending)['id']}", delay=40)
    with concurrent.futures.ThreadPoolExecutor() as pool:
        pool.submit(ask, "alice", "POST", f"/sessions/{ending}/end", {"note": "All saved"}, broken=True)
        for body, key in starts.values():
            pool.submit(ask, "alice", "POST", "/sessions", body, key=key, broken=True)
        time.sleep(2)
        took, code = leaves(server, 60)
    fact(storing and took <= 30, "stopping", "a copy in the middle of two starts, an end and a recording is gone within 30 s",
         "30 s at most", f"{took:.1f} s, code {code}, a recording was being stored: {bool(storing)}")
    ids = dict(sql("SELECT name, id FROM sessions WHERE status = 'starting'", alone.database))
    fact(set(ids) == {"Found", "Lost"}, "stopping", "both starts are still open", "Found and Lost", ids)
    time.sleep(max(0, 45 - took))  # until Browser Use and the compressor are done
    for one in ids.values():
        move_back(one, timedelta(minutes=8), alone.database)
    sql(f"UPDATE outbox SET next_attempt_at = '2026-01-01T00:00:00.000Z' WHERE id = 'recording.store:{video}'",
        alone.database)
    server = alone.start()
    # The API knows three states: a start is `active` there, and one which failed is `ended`. The records say more.
    state = lambda name: sql(f"SELECT status FROM sessions WHERE id = '{ids[name]}'", alone.database)[0][0]
    wait_for(100, lambda: "starting" not in (state("Found"), state("Lost")))
    states = {name: state(name) for name in ids}
    fact(states == {"Found": "active", "Lost": "failed"}, "after a stop", "the records say what became of both starts",
         "Found active, Lost failed", states)
    expect(ask("alice", "GET", f"/sessions/{ids['Found']}"), "after a stop", "the start whose browser exists gets it", 200,
           {"status": "active"})
    expect(ask("alice", "GET", f"/sessions/{ids['Found']}/connection"), "after a stop", "and it can be used", 200)
    body, key = starts[found]
    expect(ask("alice", "POST", "/sessions", body, key=key), "after a stop", "asking again gives this session", 200,
           {"id": ids["Found"]})
    fact(len(stand_in(f"/browsers?session={ids['Found']}")) == 1, "after a stop", "and it has one browser", 1,
         len(stand_in(f"/browsers?session={ids['Found']}")))
    expect(ask("alice", "GET", f"/sessions/{ids['Lost']}"), "after a stop", "the start without a browser is over", 200,
           {"status": "ended", "end_note": lambda value: bool(value)})
    again = ask("alice", "POST", "/sessions", starts[lost][0])
    expect(again, "after a stop", "and its profile is free", 200, {"status": "active"})
    wait_for(60, lambda: ask("alice", "GET", f"/sessions/{ending}").data["status"] == "ended")
    expect(ask("alice", "GET", f"/sessions/{ending}"), "after a stop", "the end is finished, with the person's note", 200,
           {"status": "ended", "end_note": "All saved"})
    expect(ask("alice", "POST", "/sessions", {**starts[found][0], "profile_id": shop}), "after a stop",
           "and its profile is free", 200, {"status": "active"})
    done = wait_for(60, lambda: ask("alice", "GET", f"/recordings/{video}").data["status"] == "available")
    writes = {key: one["writes"] for key, one in stand_in("/objects").items() if video in key}
    fact(done and set(writes.values()) == {1}, "after a stop", "the recording is there and was stored once", "1 each",
         f"available: {bool(done)}, {writes}")
    leaves(server, 60)


def stopping_with_170_seconds(alone):
    """Only for two copies at a time: a copy may then take as long as the work it has."""
    server = alone.start(SB_STOP_SECONDS="170")
    pending = new_session(name="Ended", language="de")["id"]
    next_answer("browser-use", f"PATCH /api/v3/browsers/{at_provider(pending)['id']}", delay=40)
    with concurrent.futures.ThreadPoolExecutor() as pool:
        ending = pool.submit(end, pending)
        time.sleep(2)
        took, code = leaves(server, 190)
        answer = ending.result()
    fact(answer.status == 200 and answer.data["status"] == "ended", "stopping with 170 seconds",
         "a request which runs for 40 more seconds is finished", "200, ended", answer)
    fact(30 < took < 60 and code == 0, "stopping with 170 seconds", "and then the copy leaves at once",
         "about 38 s, code 0", f"{took:.1f} s, code {code}")
    fact(stops(pending) == 1, "stopping with 170 seconds", "the browser was stopped once", 1, stops(pending))


# --- All of it -----------------------------------------------------------------------------------


def routes_in_the_source():
    """Every .route("…", get(…).post(…)) outside the tests."""
    found = set()
    for file in Path(OPTIONS.source).rglob("*.rs"):
        if "test" in file.name:
            continue
        text = file.read_text().split("#[cfg(test)]\nmod tests")[0]
        for part in re.split(r"\.route\(\s*", text)[1:]:
            route = re.match(r'"([^"]+)"\s*,', part)
            if route:
                handler = part[route.end():]
                depth, size = 1, 0
                while depth and size < len(handler):
                    depth += {"(": 1, ")": -1}.get(handler[size], 0)
                    size += 1
                for method in re.findall(r"\b(get|post|patch|put|delete)\(", handler[:size]):
                    found.add((method.upper(), route[1]))
    return found


def section(work, *values):
    print(f"\n{(work.__qualname__.split('.')[0].replace('_', ' ')).capitalize()}", flush=True)
    try:
        return work(*values)
    except Exception as error:
        where = traceback.extract_tb(error.__traceback__)
        line = next((one.lineno for one in reversed(where) if one.filename == __file__), 0)
        report(False, work.__qualname__.split(".")[0], f"runs to its end (line {line})", "no surprise", repr(error)[:600])
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--copy", action="append", required=True, help="address of a server; twice")
    parser.add_argument("--control", default="http://127.0.0.1:9100", help="control address of stand-ins.py")
    parser.add_argument("--database", required=True, help="postgres://USER@HOST:PORT/NAME, or sqlite:FILE")
    parser.add_argument("--source", required=True, help="crates/backend/src, to compare its routes")
    parser.add_argument("--website", default="https://browser.stand-in.test", help="the server's SILICON_BROWSER_URL")
    parser.add_argument("--backend", default="", help="the server's SILICON_BROWSER_BACKEND_URL")
    parser.add_argument("--program", help="the server program, to test stopping and the practice copy. Its settings "
                        "come from the environment; it needs ports 8083 and 9200 to 9206")
    parser.add_argument("--quick", dest="long_waits", action="store_false", help="leave out what takes minutes: the "
                        "archive, the practice copy and a long stop")
    parser.add_argument("--long-stop", action="store_true", help="also stop a copy which has 170 seconds for it")
    parser.parse_args(namespace=OPTIONS)
    if len(OPTIONS.copy) != 2:
        parser.error("give --copy twice")

    started = time.time()
    status, _, text = http("GET", f"{OPTIONS.copy[0]}{API}/openapi.json")
    SPEC.update(json.loads(text))
    described = {(method.upper(), route) for route, methods in SPEC["paths"].items() for method in methods}
    written = routes_in_the_source()
    for route in sorted(described | written):
        TESTED[route] = set()
    fact(described <= written, "routes", "each one in openapi.json is in the router", "none missing", described - written)

    section(health_and_documents)
    section(interfaces_on_other_sites)
    section(every_route_without_sign_in_and_with_a_broken_body)
    section(every_field_of_every_body)
    archived = section(an_archived_recording)
    section(usage_limits)
    section(signing_in)
    section(signing_in_on_the_website)
    section(the_account)
    section(profiles)
    section(browser_use_fails_at_profiles)
    ready_later = section(a_profile_that_gets_ready_later)
    session = section(sessions)
    ran_out = section(sessions_that_run_out)
    if session:
        section(connecting_and_watching, session)
        section(ending, session)
        section(usage, session)
        video = section(recordings, session)
    section(lists)
    section(browser_use_fails_at_sessions)
    section(languages)
    section(reading_the_web)
    section(a_record_which_makes_no_sense)
    section(a_character_which_postgres_cannot_keep)
    section(removed_operations)
    if ready_later:
        section(ready_later)
    stopped = section(ran_out) if ran_out else None
    if session and video:
        section(video)
    if stopped:
        section(stopped)
    section(what_a_person_cannot_see)
    section(webhooks)
    section(accounts_fails)
    if OPTIONS.program and OPTIONS.long_waits:
        section(on_its_own, a_practice_copy, stopping_in_the_middle_of_work)
    if archived:
        section(archived)
    if OPTIONS.program and OPTIONS.long_stop:
        section(on_its_own, stopping_with_170_seconds)

    print("\nWhat has a test")
    for (method, route), kinds in sorted(TESTED.items(), key=lambda one: one[0][1]):
        needs = {NORMAL}
        operation = SPEC["paths"].get(route, {}).get(method.lower())
        if operation:
            private = operation.get("security") != []
            if private:
                needs.add(NOBODY)
            if private and ("{" in route or operation.get("parameters")):
                needs.add(OTHER)
            if operation.get("requestBody") or operation.get("parameters"):
                needs.add(WRONG)
        fact(needs <= kinds, f"{method} {route}", ", ".join(sorted(kinds)) or "no test at all", sorted(needs),
             f"missing: {sorted(needs - kinds)}")
    count = sum(RESULTS["failed"].values())
    if not OPTIONS.long_waits:
        print("\nLeft out because of --quick: a video that comes back from the archive, the practice copy, stopping")
    print(f"\n{SHAPES['checked']} answers compared with openapi.json")
    print(f"{len(TESTED)} routes, {RESULTS['ok'] + count} checks, {RESULTS['ok']} passed, {count} failed, "
          f"{time.time() - started:.0f} seconds")
    for failure, times in RESULTS["failed"].items():
        print(f"  failed: {failure}{f' ({times} times)' if times > 1 else ''}")
    sys.exit(1 if count or not RESULTS["ok"] else 0)


if __name__ == "__main__":
    main()
