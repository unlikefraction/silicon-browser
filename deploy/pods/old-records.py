#!/usr/bin/env python3
"""Makes an old SQLite database with invented records, as the old server kept them.

two-copies.sh starts it: old-records.py SESSIONS MIGRATIONS FILE. There are about 10 rows for each session.
"""

import hashlib
import pathlib
import random
import sqlite3
import string
import sys

sessions, migrations, target = int(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3]
random.seed(1)
at = "2026-12-01T10:00:00.000Z"
people = [f"{number:08x}-0000-4000-8000-000000000000" for number in range(200)]
ids = [hashlib.md5(b"session %d" % number).hexdigest() for number in range(sessions)]


def person(number):
    return people[number % len(people)]


def secret(size):
    return "v1:" + "".join(random.choices(string.ascii_letters + string.digits, k=size))


live = sqlite3.connect("/tmp/live.db", isolation_level=None)
live.execute("PRAGMA journal_mode = wal")
live.execute(
    "CREATE TABLE _sqlx_migrations (version BIGINT PRIMARY KEY, description TEXT NOT NULL,"
    " installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP, success BOOLEAN NOT NULL,"
    " checksum BLOB NOT NULL, execution_time BIGINT NOT NULL)"
)
for file in sorted(migrations.glob("[0-9]*.sql")):
    sql = file.read_bytes()
    live.executescript(sql.decode())
    live.execute(
        "INSERT INTO _sqlx_migrations(version, description, success, checksum, execution_time) VALUES (?, ?, 1, ?, 1)",
        (int(file.name[:4]), file.stem[5:], hashlib.sha384(sql).digest()),
    )

live.execute("BEGIN")
count = 0


def put(table, rows):
    global count
    for row in rows:
        live.execute(f"INSERT INTO {table} VALUES ({', '.join('?' * len(row))})", row)
        count += 1


every = range(sessions)
put("profiles", ((f"p{n}", "browser", f"Größe 👩🏽‍💻 {n}", f"pp{n}", f"f{n}", "DE", '["c:a","si:b"]', person(n), "active", at, None, None)
                 for n in range(max(1, sessions // 20))))
put("sessions", ((ids[n], "browser", None, f"ps{n}", person(n), "carbon", f"Session {n}", "Look something up. " * 5,
                  "ended", at, at, at, "done", secret(200), secret(200), secret(300), None, None, None, None, None,
                  None, "en-US") for n in every))
put("session_participants", ((ids[n], person(n + place), role, at)
                             for n in every for place, role in enumerate(("initiator", "runner"))))
put("commands", ((ids[n], place, person(n), secret(300), at, at, 0, None) for n in every for place in range(3)))
put("recordings", ((ids[n], person(n), "available", "", None, 1000, 900000, None, None, at, None, None, None)
                   for n in every))
put("usage", ((ids[n], 60000, 1, 2, 3, "4.2", "0.006", "0.021", "USD", at) for n in every))
put("outbox", ((f"o{n}", "recording.store", '{"session":"invented"}' * 5, 1, at, at, at) for n in every))
put("discovery_log", ((f"d{n}", "browser", person(n), "search", "an invented purpose " * 4, 10, at) for n in every))
live.execute("COMMIT")

# As before a real move: a copy made with SQLite's own backup, in one file.
with sqlite3.connect(target) as copy:
    live.backup(copy)
copy.close()
print(count)
