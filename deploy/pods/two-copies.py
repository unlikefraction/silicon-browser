#!/usr/bin/env python3
"""The checks of two-copies.sh. It starts this inside the network of the copies, one part at a time.

With ONE_COPY=1 the same copy plays both parts, so the same checks show that one copy works alone.
"""

import json
import os
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

ONE = os.environ.get("ONE_COPY") == "1"
COPIES = {1: "http://127.0.0.1:8081", 2: "http://127.0.0.1:8081" if ONE else "http://127.0.0.1:8082"}
CONTROL = "http://127.0.0.1:9100"
NOTES = "/tmp/notes.json"
ENOUGH = "/tmp/enough"
ALICE = "test.alice.token"
BOB = "test.bob.token"


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_):
        return None


OPENER = urllib.request.build_opener(NoRedirect)


def ask(method, url, body=None, token=None, headers=None, timeout=40):
    """Status, answer and headers. Only a connection that breaks raises an error."""
    headers = {"content-type": "application/json", **(headers or {})}
    if token:
        headers["authorization"] = f"Bearer {token}"
    data = None if body is None else json.dumps(body).encode()
    try:
        answer = OPENER.open(urllib.request.Request(url, data, headers, method=method), timeout=timeout)
    except urllib.error.HTTPError as error:
        answer = error
    with answer:
        text = answer.read()
        try:
            value = json.loads(text) if text else None
        except ValueError:
            value = text.decode(errors="replace")
        return answer.status, value, answer.headers


def on(copy, method, path, body=None, token=ALICE, expect=(200, 201), **more):
    status, answer, _ = ask(method, COPIES[copy] + path, body, token, **more)
    need(status in expect, f"{method} {path} on copy {copy} answered {status}: {answer}")
    return answer.get("data") if isinstance(answer, dict) else answer


def control(method, path, body=None):
    status, answer, _ = ask(method, CONTROL + path, body)
    need(status == 200, f"the stand-ins answered {status} for {path}")
    return answer


def need(true, why):
    if not true:
        print(f"FAILED {sys.argv[1]}: {why}")
        sys.exit(1)


def wait_for(what, seconds, why):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if found := what():
            return found
        time.sleep(0.5)
    need(False, f"{why}, after {seconds} seconds")


def notes(**new):
    try:
        with open(NOTES) as file:
            known = json.load(file)
    except FileNotFoundError:
        known = {}
    if new:
        known.update(new)
        with open(NOTES, "w") as file:
            json.dump(known, file)
    return known


def is_ready(copy):
    try:
        return ask("GET", COPIES[copy] + "/readyz", timeout=2)[0] == 200
    except OSError:
        return False


def ready():
    for copy in [1] if ONE else COPIES:
        wait_for(lambda: is_ready(copy), 60, f"copy {copy} is not ready")


def shared():
    odd = "Größe 👩🏽‍💻 שלום"
    profile = on(1, "POST", "/api/v1/profiles", {"name": odd, "location": "DE"})
    need(on(2, "GET", f"/api/v1/profiles/{profile['id']}")["name"] == odd, "copy 2 does not know the profile")
    on(2, "PATCH", f"/api/v1/profiles/{profile['id']}", {"name": "changed on copy 2"})
    seen = on(1, "GET", f"/api/v1/profiles/{profile['id']}")["name"]
    need(seen == "changed on copy 2", "copy 1 does not see the change of copy 2")

    wish = {"profile_id": profile["id"], "name": "kept", "description": "for the last check", "ttl": "60m"}
    session = on(1, "POST", "/api/v1/sessions", wish)
    need(on(2, "GET", f"/api/v1/sessions/{session['id']}")["status"] == "active", "copy 2 does not know the session")
    # A profile runs one browser at a time, also when the second wish arrives at the other copy.
    status, *_ = ask("POST", COPIES[2] + "/api/v1/sessions", {**wish, "name": "second"}, ALICE)
    need(status == 409, f"a second session with the same profile answered {status} on copy 2")

    # The same create request, sent to both copies at the same moment, makes one session.
    key, made = {"idempotency-key": str(uuid.uuid4())}, []
    same = {"incognito": True, "name": "once", "description": "sent twice", "ttl": "60m"}
    both = [threading.Thread(target=lambda copy=copy: made.append(
        ask("POST", COPIES[copy] + "/api/v1/sessions", same, ALICE, key))) for copy in COPIES]
    [one.start() for one in both]
    [one.join() for one in both]
    made.append(ask("POST", COPIES[1] + "/api/v1/sessions", same, ALICE, key))
    ids = {answer["data"]["id"] for status, answer, _ in made if status in (200, 201)}
    need(len(ids) == 1 and made[-1][0] in (200, 201), f"the same request made {len(ids)} sessions")

    # The website's sign-in: begun on copy 1, finished on copy 2, and used up for both.
    attempt = on(1, "POST", "/api/v1/auth/attempts", {"identity_kind": "carbon"}, None)
    status, _, headers = ask("GET", attempt["authorize_url"] + "&person=alice")
    need(status == 302, f"the stand-in's sign-in page answered {status}")
    back = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(headers["location"]).query))
    path = f"/api/v1/auth/attempts/{attempt['attempt_id']}/exchange"
    finish = {"state": back["state"], "code": back["code"], "contract_version": 2}
    signed_in = on(2, "POST", path, finish, None)
    need(on(1, "GET", "/api/v1/me", token=signed_in["access_token"]), "copy 1 does not know the new sign-in")
    on(1, "POST", path, finish, None, expect=(401,))
    notes(profile=profile["id"], session=session["id"], token=signed_in["access_token"])
    print("ok 1. " + ("Saved, changed and read again. The same request twice makes one session, and sign-in works" if ONE
                      else "Saved on copy 1, read and changed on copy 2. A sign-in begun on copy 1 is finished on copy 2"))


def message():
    """Each copy remembers for 15 seconds who somebody is. A message from Accounts must end that on both."""
    began = time.monotonic()
    on(2, "GET", "/api/v1/me", token=BOB)
    control("POST", "/people", {"name": "bob", "tokens": False})
    on(2, "GET", "/api/v1/me", token=BOB)  # still remembered, or this check would prove nothing
    sent = control("POST", "/webhook", {"to": COPIES[1] + "/webhooks/accounts", "name": "bob"})
    need(sent["status"] == 200, f"copy 1 answered {sent['status']} to the message from Accounts")
    told = time.monotonic()
    wait_for(lambda: ask("GET", COPIES[2] + "/api/v1/me", token=BOB)[0] == 401, 8, "copy 2 still lets Bob in")
    took, all_in_all = time.monotonic() - told, time.monotonic() - began
    need(all_in_all < 12, f"it took {all_in_all:.0f} seconds, so copy 2 may only have forgotten by itself")
    control("POST", "/people", {"name": "bob", "tokens": True})
    where = "" if ONE else " to copy 1"
    print(f"ok 2. A message from Accounts{where} ended a remembered sign-in{where and ' on copy 2'} after {took:.1f} s")


def timed_start():
    made = [on(1 + number % 2, "POST", "/api/v1/sessions", {
        "incognito": True, "name": f"timed {number}", "description": "ends by itself", "ttl": "15m"})["id"]
        for number in range(6)]
    notes(timed=made)


def timed():
    made = notes()["timed"]
    wait_for(lambda: all(on(2, "GET", f"/api/v1/sessions/{one}")["status"] == "expired" for one in made), 60,
             "the sessions whose time is over did not end")
    wait_for(lambda: all(on(1, "GET", f"/api/v1/recordings/{one}").get("storage") for one in made), 120,
             "their recordings were not stored")
    time.sleep(35)  # both copies look every 15 seconds, so each had two more chances to do it again
    for one in made:
        stops = [browser["stops"] for browser in control("GET", f"/browsers?session={one}")]
        need(stops == [1], f"a browser was stopped {stops} times")
    stored = control("GET", "/objects")
    for one in made:
        writes = stored[f"recordings/archive/{one}.mp4"]["writes"]
        need(writes == 1, f"a recording was stored {writes} times")
    print(f"ok 3. {len(made)} sessions whose time was over: each browser stopped once and each recording stored once")


def stop():
    """Ask like a load balancer: only copies that say they are ready. two-copies.sh stops copy 1 meanwhile."""
    seconds, slow = 24, 4
    control("POST", "/behave", {"service": "tinyfish", "match": "^GET", "delay": slow, "times": 100000})
    ready_now, done, wrong, lock = {1: True, 2: True}, {1: 0, 2: 0}, [], threading.Lock()
    end, stopped = time.monotonic() + seconds, []

    def look():
        while time.monotonic() < end:
            for copy in COPIES:
                ready_now[copy] = is_ready(copy)
                if not ready_now[copy] and copy not in stopped:
                    stopped.append(copy)
            time.sleep(0.5)

    def work(number):
        turn = number
        while time.monotonic() < end - slow:
            turn += 1
            copies = [copy for copy in COPIES if ready_now[copy]]
            if not copies:
                wrong.append("no copy was ready")
                return
            copy = copies[turn % len(copies)]
            try:
                if number < 4:
                    status, answer, _ = ask("POST", COPIES[copy] + "/api/v1/search", {"query": f"q {turn}"}, ALICE)
                elif number < 6:
                    wish = {"name": f"n {number} {turn}", "location": "US"}
                    status, answer, _ = ask("POST", COPIES[copy] + "/api/v1/profiles", wish, ALICE)
                    time.sleep(0.2)
                else:
                    status, answer, _ = ask("GET", COPIES[copy] + "/api/v1/profiles", None, ALICE)
                    time.sleep(0.05)
            except OSError as error:
                status, answer = 0, repr(error)
            with lock:
                if status in (200, 201):
                    done[copy] += 1
                else:
                    wrong.append(f"copy {copy} answered {status}: {answer}")

    threads = [threading.Thread(target=look)] + [threading.Thread(target=work, args=[one]) for one in range(10)]
    [one.start() for one in threads]
    [one.join() for one in threads]
    need(not wrong, f"{len(wrong)} requests failed, the first: {wrong[:1]}")
    need(stopped == [1], f"copies which stopped being ready: {stopped}")
    need(min(done.values()) > 10, f"too few requests to prove anything: {done}")
    print(f"      {done[1]} requests on copy 1 and {done[2]} on copy 2")


def restarts():
    """Save profiles without a pause while two-copies.sh ends the only copy twice. What was answered must be there."""
    answered, asked, lock = [], [], threading.Lock()

    def work(number):
        turn = 0
        while not os.path.exists(ENOUGH):
            turn += 1
            name = f"restart {number} {turn}"
            with lock:
                asked.append(name)
            try:
                status, answer, _ = ask("POST", COPIES[1] + "/api/v1/profiles", {"name": name, "location": "US"}, ALICE)
            except OSError:
                status, answer = 0, None  # nobody is there for a moment, or the answer was cut off
            if status in (200, 201):
                with lock:
                    answered.append((answer["data"]["id"], name))
            time.sleep(0.1 if status else 0.5)

    threads = [threading.Thread(target=work, args=[one]) for one in range(6)]
    [one.start() for one in threads]
    [one.join() for one in threads]
    need(len(answered) > 30, f"only {len(answered)} profiles were saved, too few to prove anything")
    need(len(asked) > len(answered), "no request met a restart, so this proves nothing")
    there = on(1, "GET", "/api/v1/profiles")
    names = [one["name"] for one in there if one["name"].startswith("restart ")]
    need(len(names) == len(set(names)), "a profile is there twice")
    missing = [name for id, name in answered if not any(one["id"] == id and one["name"] == name for one in there)]
    need(not missing, f"{len(missing)} of {len(answered)} saved profiles are gone")
    print(f"ok 4. The copy was stopped and then killed during work, and a new one started with nothing kept: "
          f"all {len(answered)} saved profiles are there, each once")


def kept():
    known = notes()
    for copy in COPIES:
        name = on(copy, "GET", f"/api/v1/profiles/{known['profile']}")["name"]
        need(name == "changed on copy 2", "the profile changed")
        need(on(copy, "GET", f"/api/v1/sessions/{known['session']}")["status"] == "active", "the session is gone")
        on(copy, "GET", "/api/v1/me", token=known["token"])
        for one in known["timed"]:
            need(on(copy, "GET", f"/api/v1/recordings/{one}").get("storage"), "a recording is gone")
    # The new copies can still read what the old ones encrypted, and end a browser that they did not start.
    on(2, "GET", f"/api/v1/sessions/{known['session']}/connection")
    on(1, "POST", f"/api/v1/sessions/{known['session']}/end", {"note": "done"})
    need(on(2, "GET", f"/api/v1/sessions/{known['session']}")["status"] == "ended", "copy 2 does not see the end")
    print(f"ok 5. {'A new copy' if ONE else 'Two new copies'}: profile, session, sign-in and recordings are still there")


if __name__ == "__main__":
    {"ready": ready, "shared": shared, "message": message, "timed-start": timed_start, "timed": timed, "stop": stop,
     "restarts": restarts, "kept": kept}[sys.argv[1]]()
