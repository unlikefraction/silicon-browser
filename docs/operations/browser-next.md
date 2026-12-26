# The next Browser release

Not released yet. This file collects what changes; it gets a version and a date with the release.

## For people who use the API

- A `fetch` which takes longer than 15 seconds keeps its connection alive: it answers with status 200, sends a
  space every 15 seconds, and the JSON at the end. A group of pages which fails no longer costs the others.
  [The API guide](../API.md#reading-the-web) has an example.
- A page can now have the errors `not_loaded` (ask again) and `answer_full` (ask for it in a request of its own).
- New errors with status 503: `busy` and `session_stopping`. Wait for `Retry-After`, then try again.
- A start or an end of a session which was cut off is finished by the server itself.
- A session which a person ended is always `ended` with their note, also when its time ran out meanwhile.
- The same answer for everything a person cannot see.
- A text which contains the character NUL is refused with status 400.

## For people who run the server

- All records are in Postgres, and any number of copies can run. See [the deployment guide](../DEPLOYMENT.md#database).
- `SB_DATABASE_URL` has no default any more. Run `silicon-browser-backend migrate` before each update.
- `/readyz` says whether a copy can answer. After SIGTERM a copy finishes its requests within `SB_STOP_SECONDS`.
- The log is one JSON object a line. An error with status 500 names its cause and its request ID there.
- `SB_PRACTICE_COPY=true` is for a trial run on a copy of the records.
- The command `--migrate-account-uuids` is gone.
