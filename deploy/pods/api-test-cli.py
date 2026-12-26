#!/usr/bin/env python3
"""Uses released versions of the `browser` command against running copies of the server and stand-ins.py.

  python3 api-test-cli.py --download 3.2.0 3.1.0
  python3 api-test-cli.py --copy http://127.0.0.1:8081 --copy http://127.0.0.1:8082 3.2.0 3.1.0

The first command gets the npm package of each version and compares its checksum with the npm registry. Only this one
needs the internet. The second runs the Linux program from it with a home folder of its own and an invented account.
One line for each check, exit code 1 if one failed.
RELEASED_CLI="3.2.0 3.1.0" bash api-test.sh starts all that is needed.
"""

import argparse
import base64
import hashlib
import io
import json
import os
import platform
import socket
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request
import uuid
from pathlib import Path

OPTIONS = argparse.Namespace()
RESULTS = {"ok": 0, "failed": []}


def fact(good, what, expected="", came=""):
    if good:
        RESULTS["ok"] += 1
        print(f"ok    {what}", flush=True)
    else:
        RESULTS["failed"].append(what)
        print(f"FAIL  {what}\n      expected: {expected}\n      came:     {str(came)[:900]}", flush=True)
    return good


def stand_in(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    with urllib.request.urlopen(urllib.request.Request(OPTIONS.control + path, data), timeout=30) as answer:
        return json.loads(answer.read())


def download(version):
    folder = Path(OPTIONS.folder) / version
    with urllib.request.urlopen(f"https://registry.npmjs.org/silicon-browser/{version}", timeout=60) as answer:
        described = json.loads(answer.read())["dist"]
    with urllib.request.urlopen(described["tarball"], timeout=300) as answer:
        packed = answer.read()
    checksum = "sha512-" + base64.b64encode(hashlib.sha512(packed).digest()).decode()
    if not fact(checksum == described["integrity"], f"{version}: the package has the checksum of the npm registry",
                described["integrity"], checksum):
        return
    with tarfile.open(fileobj=io.BytesIO(packed)) as archive:
        archive.extractall(folder, filter="data")
    program_of(version).chmod(0o755)


def program_of(version):
    machine = {"aarch64": "arm64", "x86_64": "x64"}[platform.machine()]
    return Path(OPTIONS.folder) / version / "package" / "bin" / f"browser-linux-{machine}"


class Command:
    def __init__(self, version, program, server):
        self.version, self.program = version, program
        self.home = tempfile.mkdtemp()
        os.chmod(self.home, 0o700)
        self.server = server

    def __call__(self, *words, server=None, seconds=120):
        settings = {"PATH": os.environ["PATH"], "HOME": self.home, "SB_HOME": f"{self.home}/state",
                    "SB_BACKEND_URL": server or self.server}
        started = time.time()
        try:
            done = subprocess.run([self.program, *words], env=settings, capture_output=True, text=True, timeout=seconds)
            code, out, error = done.returncode, done.stdout, done.stderr
        except subprocess.TimeoutExpired as late:
            code, out, error = "no end", str(late.stdout), str(late.stderr)
        try:
            value = json.loads(out)
        except ValueError:
            value = None
        return argparse.Namespace(code=code, out=out, error=error, json=value, seconds=time.time() - started,
                                  words=" ".join(words))


def everyday(version, program, server):
    run = Command(version, program, server)

    def works(what, *words, judge=lambda value: True):
        done = run("--json", *words)
        value = done.json
        try:
            good = done.code == 0 and value is not None and judge(value)
        except Exception as error:
            good, done.error = False, f"{done.error} {error!r}"
        fact(good, f"{version}: browser {' '.join(words)[:70]}: {what}", "exit code 0 and this answer",
             f"exit code {done.code}, {done.out[:400]} {done.error[:400]}")
        return value

    def found(value, name):
        """The CLI may put a list or an item into an object of its own."""
        return name in json.dumps(value)

    fact(version in run("--version").out, f"{version}: browser --version", version, run("--version").out)
    works("names the app", "accounts", judge=lambda value: value["app_id"] == "browser")
    works("nobody is signed in", "login", "status", judge=lambda value: value["authenticated"] is False)
    out = run("--json", "profile", "ls")
    fact(out.code not in (0, "no end"), f"{version}: browser profile ls: refused without a sign-in", "another exit code",
         f"{out.code} {out.out}")
    works("signs in", "login", "--slt", f"slt_alice-{uuid.uuid4()}")
    works("Alice is signed in", "login", "status", judge=lambda value: value["authenticated"] and found(value, "c:alice"))
    dora = Command(version, program, server)
    dora("--json", "login", "--slt", f"slt_dora-{uuid.uuid4()}")
    done = dora("--json", "login", "status")
    fact(found(done.json, "c:dora.acme-c56d03"), f"{version}: browser login: with the account of an organization",
         "c:dora.acme-c56d03", f"{done.out[:400]} {done.error[:400]}")
    works("lists countries", "proxy", "ls", judge=lambda value: found(value, "Germany"))
    name = f"CLI {version}"
    profile = works("makes a profile", "profile", "new", "--name", name, "--location", "de", "--access", "si:scout",
                    judge=lambda value: value["name"] == name and value["location"]["code"] == "de")["id"]
    works("lists it", "profile", "ls", judge=lambda value: found(value, profile))
    works("shows it", "profile", "show", profile, judge=lambda value: value["id"] == profile)
    works("shares it", "profile", "set", profile, "--access", "c:bob", judge=lambda value: len(value["access"]) == 2)
    session = works("starts a browser", "session", "new", profile, "--name", name, "--description", "A test", "--ttl",
                    "30m", judge=lambda value: value["status"] == "active")["id"]
    works("lists it", "session", "ls", judge=lambda value: found(value, session))
    works("finds it", "session", "ls", "--filter", f"is:active -> name:{name}", judge=lambda value: found(value, session))
    works("shows it", "session", "show", session, judge=lambda value: value["id"] == session)
    works("makes a link", "session", "live", session, judge=lambda value: found(value, f"/sessions/{session}/live#grant="))
    works("ends it", "session", "end", session, "--note", "done", judge=lambda value: value["status"] == "ended")
    quick = works("starts one without a profile", "session", "new", "--incognito", "--name", "Quick", "--description",
                  "x", "--ttl", "15m", judge=lambda value: value["incognito"] is True)["id"]
    works("ends it", "session", "end", quick, "--note", "done", judge=lambda value: value["status"] == "ended")
    works("lists recordings", "recording", "ls", judge=lambda value: found(value, session))
    works("finds them by profile", "recording", "ls", "--filter", f"profile:{profile}",
          judge=lambda value: found(value, session) and not found(value, quick))
    works("shows one", "recording", "show", session, judge=lambda value: value["session_id"] == session)
    works("hides one", "recording", "rm", quick, judge=lambda value: value["status"] == "trashed")
    works("tells how many browsers fit", "usage", "limits", judge=lambda value: found(value, "250"))
    works("lists usage", "usage", "ls", judge=lambda value: found(value, session))
    works("shows the usage of one", "usage", "show", session, judge=lambda value: found(value, "27000"))
    works("searches", "search", "browser tests", judge=lambda value: found(value, "https://example.com/0/1"))
    works("reads pages", "fetch", "https://example.com/a,https://example.com/b",
          judge=lambda value: found(value, "https://example.com/a") and found(value, "https://example.com/b"))
    works("retires the profile", "profile", "end", profile, "--note", "done", judge=lambda value: value["status"] == "retired")
    for words in [("profile", "ls"), ("session", "ls"), ("recording", "ls"), ("usage", "ls"), ("usage", "limits"),
                  ("search", "browser tests"), ("fetch", "https://example.com/a"), ("login", "status")]:
        done = run(*words)
        fact(done.code == 0 and done.out.strip(), f"{version}: browser {' '.join(words)}: also as text", "exit code 0",
             f"exit code {done.code}, {done.out[:300]} {done.error[:300]}")
    done = run("--json", "session", "show", "01a2ab33-7c26-7fe3-826c-5df812a60a0c")
    fact(done.code not in (0, "no end") and "not found" in (done.out + done.error), f"{version}: browser session show: "
         "says that a session is not there", "not found", f"exit code {done.code}, {done.out} {done.error}")
    return run


class ImpatientProxy:
    """Passes everything on, and closes a connection which was silent for this long."""

    def __init__(self, server, silence=30):
        self.target, self.silence = server.removeprefix("http://").split(":"), silence
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.address = f"http://127.0.0.1:{self.listener.getsockname()[1]}"
        self.closed = 0
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            threading.Thread(target=self.join, args=(self.listener.accept()[0],), daemon=True).start()

    def join(self, client):
        server = socket.create_connection((self.target[0], int(self.target[1])))
        last = [time.time()]

        def pass_on(source, target):
            try:
                while data := source.recv(65536):
                    last[0] = time.time()
                    target.sendall(data)
            except OSError:
                pass
            for end in (source, target):
                try:
                    end.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass

        threads = [threading.Thread(target=pass_on, args=pair, daemon=True) for pair in ((client, server), (server, client))]
        for one in threads:
            one.start()
        while any(one.is_alive() for one in threads):
            if time.time() - last[0] > self.silence:
                self.closed += 1
                for end in (client, server):
                    end.close() if end.fileno() < 0 else end.shutdown(socket.SHUT_RDWR)
                break
            time.sleep(0.2)


def slow_pages(version, server, run):
    """30 pages in three groups: the first takes more than a minute, the second fails, the third is quick."""
    pages = [f"https://example.com/{group}/{number}" for group in ("slow", "bad", "good") for number in range(10)]
    proxy = ImpatientProxy(server)
    run("--json", "login", "--slt", f"slt_alice-{uuid.uuid4()}")  # the everyday commands may have ended with a logout
    run("--json", "login", "--slt", f"slt_alice-{uuid.uuid4()}", server=proxy.address)
    for through, address, ways in [("directly", server, ([],)),
                                   ("through a proxy which allows 30 seconds of silence", proxy.address, (["--json"],))]:
        for words in ways:
            stand_in("/reset", {})
            stand_in("/behave", {"service": "tinyfish", "match": "^POST", "about": "/slow/", "delay": 70})
            stand_in("/behave", {"service": "tinyfish", "match": "^POST", "about": "/bad/", "status": 500, "times": 5})
            done = run(*words, "fetch", ",".join(pages), server=address, seconds=300)
            shown = done.out + done.error
            name = f"{version}: browser {' '.join([*words, 'fetch'])} of 30 slow pages, {through}"
            fact(done.code != "no end" and done.seconds > 60, f"{name}: waits for all of them ({done.seconds:.0f} s)",
                 "an end after more than 60 s", f"exit code {done.code} after {done.seconds:.1f} s, {shown[:600]}")
            good = [page for page in pages if "/bad/" not in page]
            fact(all(page in done.out for page in good), f"{name}: prints the loaded pages", "20 pages",
                 f"{sum(page in done.out for page in good)} of them, {shown[:600]}")
            fact(all(page in shown for page in pages if "/bad/" in page), f"{name}: names the failed ones", "10 pages",
                 shown[-600:])
            if words:
                fact(done.json is not None, f"{name}: is JSON", "JSON", done.out[:300])
    fact(proxy.closed == 0, f"{version}: the proxy never saw 30 seconds of silence", 0, proxy.closed)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("versions", nargs="+")
    parser.add_argument("--copy", action="append", help="address of a server; each version uses the next")
    parser.add_argument("--control", default="http://127.0.0.1:9100", help="control address of stand-ins.py")
    parser.add_argument("--folder", default="/tmp/released", help="where the packages are")
    parser.add_argument("--download", action="store_true", help="only get the packages")
    parser.add_argument("--slow-pages", action="store_true", help="also read pages which take over a minute")
    parser.parse_args(namespace=OPTIONS)
    for version in OPTIONS.versions if OPTIONS.download else []:
        download(version)
    for number, version in enumerate([] if OPTIONS.download else OPTIONS.versions):
        print(f"\nThe released command {version}", flush=True)
        server = OPTIONS.copy[number % len(OPTIONS.copy)]
        stand_in("/reset", {})
        try:
            run = everyday(version, program_of(version), server)
            if OPTIONS.slow_pages:
                slow_pages(version, server, run)
        except Exception as error:
            fact(False, f"{version}: runs to its end", "no surprise", repr(error))
    count = len(RESULTS["failed"])
    print(f"\n{RESULTS['ok'] + count} checks of released commands, {RESULTS['ok']} passed, {count} failed")
    sys.exit(1 if count or not RESULTS["ok"] else 0)


if __name__ == "__main__":
    main()
