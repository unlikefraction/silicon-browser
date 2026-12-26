# Deployment

Vercel serves the website at `https://browser.teamofsilicons.com`. A native Rust
API runs at `https://backend.browser.teamofsilicons.com`, on an AWS server shared
with other products, where Caddy passes requests on to it. Neither goes through the
other: the pages in a visitor's browser call the API directly. Browser's part of the
AWS server is in `deploy/shared-host/`. Local CLI controllers connect directly to
remote browsers. The API host needs no Chromium or browser controller.

## Backend configuration

Build `cargo build --locked --release -p silicon-browser-backend` for the host.
Run under its service manager with the private environment shown in
[.env.example](../.env.example). Set `ACCOUNTS_APP_ID=browser` and
`ACCOUNTS_APP_SECRET` to Browser's `sa_app_` secret. The browser-provider key
is required; search is enabled by a comma-separated `TINYFISH_API_KEYS` pool.

Every address has a default, in `crates/shared/src/endpoints.rs`. To change one, use a
flag, or else a setting in the environment or in `.env`:

| Flag | Setting | Default |
| --- | --- | --- |
| `--browser-url` | `SILICON_BROWSER_URL` | `https://browser.teamofsilicons.com` |
| `--browser-backend-url` | `SILICON_BROWSER_BACKEND_URL` | `https://backend.browser.teamofsilicons.com` |
| `--accounts-backend-url` | `SILICON_ACCOUNTS_BACKEND_URL` | `https://backend.accounts.teamofsilicons.com` |

The earlier names `SB_ORIGIN`, `SB_BACKEND_URL` and `ACCOUNTS_URL` are gone. The API does
not start while one of them is set, and says which name to use: remove them from the
runtime environment before the upgrade.

To use your own Accounts, set only its backend. The API reads the issuer and the
sign-in page from `/.well-known/openid-configuration` there, when it first needs them.
The issuer is a name and is never made from the address, so moving the same Accounts to
another address keeps every sign-in. The database remembers its issuer: with another
Accounts the API refuses to sign anyone in and logs why, because account IDs and saved
sign-ins of one Accounts mean nothing to another. Start with a new `SB_DATABASE_URL` then.

Any website may call the API with an access token: it answers every origin, never
with credentials, and lets browsers remember that for two hours. Only the website's
own sign-in, `/api/v1/auth/attempts*`, is limited to
`SILICON_BROWSER_URL`. Do not add CORS
headers in Caddy.

While a session runs, the API keeps one WebSocket to its remote browser, which
makes pages open in the session's language. The host therefore needs outbound
HTTPS to the browser provider. If that connection fails, the session still works,
in the language of its location.

Deploy the API before a CLI or website which uses `--language`, pages or
`Idempotency-Key`: the previous API refuses request fields it does not know.

Retain the stable `SB_ENCRYPTION_KEY` across restarts and upgrades. Terminate HTTPS at
ingress, and let nothing in between collect answers before passing them on: a long
`fetch` keeps its connection alive with single spaces. The log is one JSON object a line.

`/healthz` says that the process runs and asks nobody. `/readyz` answers 200 while the
database answers, and 503 from the moment the server is told to stop. Test authenticated
API and provider paths separately.

AWS IAM instance roles in infrastructure templates are infrastructure access
controls and are unrelated to the retired Silicon IAM identity service.

## Database

All records are in Postgres, in the database `SB_DATABASE_URL` names. There is no
default. Use Postgres 18, like our tests.

- `silicon-browser-backend migrate` prepares the database. Run it once before each
  update. `serve`, which is also what happens without a command, changes no tables: it
  refuses to start on a database which lacks something, and says so. A database which a
  newer release has prepared is accepted, so a release can be taken back.
- To check the server's certificate, end the address with
  `?sslmode=verify-full&sslrootcert=/path/to/certificates.pem`.
- One copy opens up to `SB_DATABASE_CONNECTIONS` connections, 5 by default and 2 at
  least. One of them only listens for messages from other copies. It needs a real
  connection, so a pooler between Browser and Postgres must be in session mode.
- When no connection is free for 10 seconds, or another change takes too long, a request
  answers `503 busy`.
- Back up the database with your Postgres service's own backups, and keep
  `SB_ENCRYPTION_KEY` apart from them. Without that key, saved links and running browsers
  cannot be read.

Records from the time before Postgres are in a SQLite file. An address which starts with
`sqlite:` is refused. [Browser as pods](../deploy/pods/README.md#move-the-old-records)
describes how to copy them, once, with `move-data`. The move needs a file from Browser
3.2.0 with permanent account IDs. The command `--migrate-account-uuids` for older files is
no longer part of the server; use release 3.2.0 for it, as in
[the account cutover](ACCOUNT_UUID_CUTOVER.md). Never point Browser at the earlier IAM
database: ownership is never guessed from a `c:` or `si:` name.

### Several copies

Any number of identical copies can use one database. They share everything that matters:
who stops a session, who keeps the language of its pages, the limits of the search keys,
and which work on a timer is whose. What a copy claims ends by itself when the copy dies:
after 12 seconds for page languages, about 2 minutes for the end of a session, 7 minutes for
a start, and 20 minutes for a video which is being stored. Then another copy goes on.

After SIGTERM a copy says so in `/readyz`, starts no new work, still answers for 3 seconds,
finishes the requests which are running, and gives back its claims. A long `fetch` answers with
the pages it has 6 seconds before the end. A start or an end of a session which is cut off is
finished by another copy, or by the next one. `SB_STOP_SECONDS` is the most it may take, 170 by
default and 10 to 170 allowed. A copy with nothing to do leaves after about 3 seconds. Give the process a few seconds more before it is killed.

### A practice copy

`SB_PRACTICE_COPY=true` is for a trial run on a copy of the records. The server then calls
no provider, connects to no browser, runs no timer and reads no stored secret. What needs
one of them answers `503 practice_copy`. It still asks Accounts who is signed in, so set
`SILICON_ACCOUNTS_BACKEND_URL` to a practice copy of Accounts.

`BROWSER_USE_API_KEY`, `TINYFISH_API_KEYS` and `SB_RECORDINGS_COMPRESSOR` must be empty or
the word `practice`, so that no real key can get there by mistake. `SB_RECORDINGS_BUCKET` is
ignored. A real server refuses to start with that word as a key.

### What the server does by itself

- Every 15 seconds: ends sessions whose time is over, and finishes ends which were cut off or
  which the provider refused.
- Every 15 seconds: finishes profiles the provider has not confirmed yet.
- Every 15 seconds: looks for recordings which are ready, and stores up to 3 at a time.
- Every 15 seconds: makes sure that every browser which needs it has its page language.
- Every minute: finishes or fails starts which were cut off more than 7 minutes ago.
- Every 5 minutes: looks at recordings which come back from the archive, and marks those
  whose video has been deleted.
- Every hour: forgets sign-in tokens which were sent to Accounts more than 901 days ago.
- Every 4 seconds, while it keeps page languages: renews its claims on them.
- Always: listens for messages from other copies, and keeps one connection to each browser
  whose pages need a language.
- With every sign-in attempt it deletes attempts which are over, and with every new profile
  or session the keys of create requests older than 24 hours.

## Register sign-in

Configure Browser's Silicon Accounts redirect URI as
`https://browser.teamofsilicons.com/auth/callback` and allow the frontend origin.
Carbon login uses server-owned PKCE, state and a one-use callback claim. Silicon
login uses an application-bound `slt_` token. The server introspects Accounts
JWTs live, checks issuer, `browser` audience/client ID and application membership,
and uses the permanent canonical lowercase, hyphenated UUIDv4
for ownership. Accounts has no organizations or tags; Browser maintains one
application and explicit sharing. No login payload or client configuration
needs an organization selector.

Configure the Accounts webhook at
`https://backend.browser.teamofsilicons.com/webhooks/accounts` and set
`ACCOUNTS_WEBHOOK_SECRET`. Verification uses `X-Accounts-Timestamp`,
`X-Accounts-Signature` and the exact raw body. Verified events invalidate the
bounded authorization cache. The cache can delay a revocation by at most its
configured short lifetime. Already issued provider CDP/live capabilities remain
valid until the provider ends the session.

Refresh tokens rotate once. OAuth exchanges and refreshes claim a hashed
credential before contacting Accounts. A duplicate or uncertain submission
requires fresh sign-in; the API never retries it against Accounts. Run local
tests for wrong audiences, invalid signatures and callback replay, then verify
real redirect and webhook registration before deployment.

## Frontend

The website is a Next.js site (Pages Router) on Vercel. The public pages and the
documentation are made while building. The dashboard and the sign-in page are made when
somebody asks for them, because they carry addresses which are settings. Use Node 24 or
later and the locked frontend dependencies:

```sh
npx --yes pnpm@10.33.0 --dir frontend install --frozen-lockfile
npx --yes pnpm@10.33.0 --dir frontend test
npx --yes pnpm@10.33.0 --dir frontend build
```

`build` runs `tsc`, `publish-docs.mjs`, `next build --webpack` and
`scripts/check-build.mjs`. The last step fails the build on any executable inline
script, inline event handler or source map, because the production policy keeps
`script-src 'self'`, and on a backend address built into the dashboard.

`frontend/src/lib/endpoints.ts` holds every address. The settings are read on the server
when a page is asked for, so one build works for any company;
[frontend setup](../frontend/README.md) lists them. No service secret belongs in
frontend configuration.

On Vercel the project's Root Directory is `frontend`, with files outside it included in
the build, because the documentation comes from `docs/`. `frontend/vercel.json` sets the
framework and the commands. Routes and headers are in `frontend/next.config.mjs`. Our own
addresses need no settings there.

| Address | What answers | `Cache-Control` |
| --- | --- | --- |
| `/`, `/poweruser`, `/enterprise`, `/developers`, `/docs`, `/docs/…` | the page, made while building | `no-cache` |
| `/sessions`, `/profiles`, `/recordings`, `/usage`, `/settings`, and below the first two | the dashboard, with the addresses | `no-store` |
| `/auth/callback` | the sign-in page, with the addresses | `no-store` |
| `/_next/static/`, `/fonts/`, `/art/` | the file | one year, `immutable` |
| `/docs/` | redirect to `/docs`; the released CLI links to it | |
| `/app`, `/callback` | redirect to `/sessions` | |
| anything else | the 404 page with status 404 | |

`no-cache` lets a browser keep a page but makes it ask first, so a release shows
at once and an unchanged page costs one small 304 answer. `no-store` is for
the addresses that can carry a sign-in code or a live invitation. Files under
`/fonts/` and `/art/` carry a version in their name: change the name when you
change the file.

After a deployment, verify the table above, and that `/api/v1/me` returns 404. The
dashboard's `Content-Security-Policy` must name the backend in `connect-src`, and the
public pages' must say `connect-src 'none'`. To roll back, promote the previous
deployment in Vercel. A page loads all its files when it opens, so a tab opened on an
earlier release keeps working.

### The AWS server

Browser's part of `/etc/caddy/Caddyfile` is
[deploy/shared-host/Caddyfile](../deploy/shared-host/Caddyfile): the backend, and no pages.
The other products on the server have their own parts of that file: change only
Browser's. Caddy gets and renews the certificates itself. The service's memory limit
there is `deploy/shared-host/90-shared-host.conf`, installed in
`/etc/systemd/system/silicon-browser.service.d/`. It replaces the limit in
`deploy/silicon-browser.service`. Run `caddy validate --config <file> --adapter caddyfile`
on the candidate before replacing the live file, then `systemctl reload caddy`.

### In the browser

Requests omit cookies and refuse redirects. Sign-ins are saved in
origin-scoped localStorage shared across tabs, so they survive reloads and
browser restarts until sign-out, expiry or revocation. Callback codes and live
invitation secrets are removed from URLs by `boot.js` before any framework code
runs.

For local checks:

```sh
PORT=8091 cargo run -p silicon-browser-backend -- --browser-url http://127.0.0.1:8092
npx --yes pnpm@10.33.0 --dir frontend build
SILICON_BROWSER_BACKEND_URL=http://127.0.0.1:8091 npx --yes pnpm@10.33.0 --dir frontend preview
```

The preview (`next start`) serves the build on `http://127.0.0.1:8092` with the
production routes and headers. With the same build,
`npx --yes pnpm@10.33.0 --dir frontend e2e` runs the end-to-end suite in
headless Google Chrome against an in-memory API mock, so no backend is needed;
set `CHROME_PATH` if Chrome is not installed in the default location.

Register the corresponding local Accounts callback URI if exercising hosted
sign-in. [Frontend setup](../frontend/README.md) describes the UI and tests.

## Recordings

The provider deletes a recording after 8 to 10 days. The API therefore stores each one soon after its
session ends. It asks a function (AWS Lambda) to fetch the video, compress it and write it twice
to a private bucket:

| Object | Storage | Deleted after |
| --- | --- | --- |
| `recordings/ready/{session_id}.mp4` | Standard, to watch at once for a day | 2 days |
| `recordings/archive/{session_id}.mp4` | Glacier Deep Archive, back within 48 hours on request | 180 days |

180 days is the shortest time Amazon charges for in that archive, so deleting earlier saves
nothing. The bucket's own lifecycle rules delete both copies. A test compares them with the times
in `crates/backend/src/recordings.rs`.

Everything is in its own stack, `deploy/recordings.json`, apart from the API's. To set it up or
change it:

```sh
docker build --platform linux/arm64 --output target/recording-compressor deploy/recording-compressor
python3 deploy/release-recordings.py            # the bucket and the function
python3 deploy/release-recordings.py --enable   # also tells the API's machine to use them
```

`--enable` writes `/etc/silicon-browser/recordings.env` there, which the API reads when it next
starts. It sets `SB_RECORDINGS_BUCKET`, `SB_RECORDINGS_COMPRESSOR` and `SB_RECORDINGS_REGION`.
Without them the API hands out the provider's own links, as before. To go back, remove the file
and restart the API.

The API needs no AWS keys of its own. It uses, in this order: keys in the environment, the pod's web
identity, the pod's credentials address, and the role of the machine. A pod's setting which does not
work never leads to the role of the machine.

When the provider, the bucket or the function cannot be reached or refuses us, a recording waits and
the API logs `recordings cannot be stored at the moment` each time. Only what is wrong with the
recording itself counts as a try. After 10 tries over a day and a half it is marked `failed` and the
API logs `gave up storing a recording`. The function logs one line for each video, with its size
before and after, in `/aws/lambda/silicon-browser-production-recording-compressor`.

## Release

Silicon Apps hosts CLI packages and updates, not the API/frontend. Follow
[Apps distribution](APPS.md) to build native packages and publish Browser 3.2.0.
Do not release a CLI against an API still running the old auth contract.
Keep secrets, backups and operational data outside packages. Run an actual
restore check and a provider session smoke test before production cutover.
Automatic Briefcase OBO delivery is retired; see [recording status](BRIEFCASE_INTEGRATION.md).

For the coordinated existing-Accounts UUID upgrade, use [the offline cutover runbook](ACCOUNT_UUID_CUTOVER.md). It does not adopt the preserved IAM database.
