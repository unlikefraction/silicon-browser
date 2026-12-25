# Deployment

The frontend runs at `https://browser.teamofsilicons.com`; a native Rust API runs
at `https://backend.browser.teamofsilicons.com`. Both are served from the existing
AWS host, with nginx serving the built website. Local CLI controllers connect
directly to remote browsers. The API host needs no Chromium or browser controller.

## Backend configuration

Build `cargo build --locked --release -p silicon-browser-backend` for the host.
Run under its service manager with the private environment shown in
[.env.example](../.env.example). Set `SB_ORIGIN` to the exact frontend origin,
`ACCOUNTS_APP_ID=browser`, `ACCOUNTS_APP_SECRET` to Browser's `sa_app_` secret,
and `ACCOUNTS_URL=https://accounts.teamofsilicons.com`. The browser-provider key
is required; search is enabled by a comma-separated `TINYFISH_API_KEYS` pool.

Any website may call the API with an access token: it answers every origin, never
with credentials, and lets browsers remember that for two hours. Only the website's
own sign-in, `/api/v1/auth/attempts*`, is limited to `SB_ORIGIN`. Do not add CORS
headers in nginx.

While a session runs, the API keeps one WebSocket to its remote browser, which
makes pages open in the session's language. The host therefore needs outbound
HTTPS to the browser provider. If that connection fails, the session still works,
in the language of its location.

Migrations 0016 to 0018 run at the first start: labels of shared accounts, the
session language, and the keys of create requests with two indexes. The
previous release refuses to start on a database which has them, so take a backup
first: rolling back means restoring it.

Deploy the API before a CLI or website which uses `--language`, pages or
`Idempotency-Key`: the previous API refuses request fields it does not know.

Keep SQLite WAL data on private persistent local storage. Retain the stable
`SB_ENCRYPTION_KEY` across restarts and upgrades. Terminate HTTPS at ingress.
`/healthz` verifies process availability; test authenticated API/provider paths
separately. Existing systemd and AWS infrastructure templates can host the
binary, but their stored runtime secret must be updated to Accounts variables.
AWS IAM instance roles in infrastructure templates are infrastructure access
controls and are unrelated to the retired Silicon IAM identity service.

The Accounts release defaults to `silicon-browser-accounts.db` and checks its
authorization schema before serving. Do not point it at the previous IAM
resource database. Preserve that database, encryption key and delivery receipts;
importing ownership requires an authenticated mapping to permanent Accounts
UUIDv4s. Never infer continuity from a reused c:/si: handle. The existing
Accounts database's coordinated UUIDv4 cutover is recorded in
[the migration runbook and evidence](ACCOUNT_UUID_CUTOVER.md); it is separate
from the preserved IAM database. Historical SQL
migrations remain unchanged so backups retain their original checksums.

The backup service reads the API's runtime environment and working directory,
so it snapshots the file selected by `SB_DATABASE_URL`. Confirm that setting
points to the new Accounts database; retain the previous database separately.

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

The website is a Next.js static export (Pages Router, `output: 'export'`): a
folder of plain files, with no Node server in production. Use Node 24 or later
and the locked frontend dependencies:

```sh
npx --yes pnpm@10.33.0 --dir frontend install --frozen-lockfile
npx --yes pnpm@10.33.0 --dir frontend test
npx --yes pnpm@10.33.0 --dir frontend build
```

`build` runs `tsc`, `next build --webpack`, `publish-docs.mjs` and
`scripts/check-export.mjs`, and writes `frontend/out` (there is no `dist`). The
last step fails the build on any executable inline script, inline event handler
or source map, because the production policy keeps `script-src 'self'`.

`SB_PUBLIC_BACKEND_URL` is read once at build time and pinned into the bundle.
It defaults to `https://backend.browser.teamofsilicons.com`; the only other
accepted value is `http://127.0.0.1:8091` for local testing, and visitor URLs
cannot change it. No service secret belongs in frontend configuration. Make the
production build last, without the override, so an end-to-end build pinned to
the local API is never deployed: `frontend/out` must contain
`https://backend.browser.teamofsilicons.com` and not `http://127.0.0.1:8091`.

Stage `frontend/out` in a new release-named directory under
`/opt/silicon-browser/web-releases/`. Copy the previous release's
`_next/static/` files into it without overwriting anything, so tabs
opened on an earlier release can still load their hashed files; a same-named
file with different bytes is an error. Retain the previous directory for
rollback.

The vhost `/etc/nginx/conf.d/browser-frontend.conf` mirrors `frontend/vercel.json`:

| Address | File | `Cache-Control` |
| --- | --- | --- |
| `/`, `/poweruser`, `/enterprise`, `/developers`, `/docs`, `/docs/…` | the page of that name, such as `/developers.html` | `no-cache` |
| `/sessions`, `/profiles`, `/profiles/…`, `/recordings`, `/usage`, `/settings` | `/app.html` | `no-cache` |
| `/sessions/…` | `/app.html` | `no-store` |
| `/auth/callback` | `/callback.html` | `no-store` |
| `/_next/static/`, `/fonts/`, `/art/` | the file | one year, `immutable` |
| `/docs/` | redirect to `/docs`; the released CLI links to it | |
| anything else | `/404.html` with status 404 | `no-store` |

`no-cache` lets a browser keep a page but makes it ask first, so a release shows
at once and an unchanged page costs one small 304 answer. `no-store` stays on
the addresses that can carry a sign-in code or a live invitation. Files under
`/fonts/` and `/art/` carry a version in their name: change the name when you
change the file.

This replaces the location blocks and the `Cache-Control` header of the previous
vhost. The maps belong inside `http {}`, the rest in the 443 `server`:

```nginx
map $status $silicon_browser_found {
    200     1;
    206     1;
    304     1;
    308     1;
    default 0;
}
# $request_uri, because try_files changes $uri to the file it found.
map "$silicon_browser_found:$request_uri" $silicon_browser_cache {
    "~^1:/(_next/static|fonts|art)/" "public, max-age=31536000, immutable";
    "~^1:/(auth|sessions)/"          "no-store";
    "~^1:"                           "no-cache";
    default                          "no-store";
}

# 443 server
http2 on;
gzip on;
gzip_vary on;
gzip_min_length 1024;
gzip_types text/css text/markdown text/plain text/javascript application/javascript application/json application/xml image/svg+xml;

add_header Cache-Control $silicon_browser_cache always;
add_header X-Content-Type-Options "nosniff" always;
add_header Referrer-Policy "no-referrer" always;
add_header Content-Security-Policy "<the policy from vercel.json>" always;

error_page 404 /404.html;
absolute_redirect off;

location = /                { try_files /index.html =404; }
location = /docs/           { return 308 /docs; }
location = /auth/callback   { try_files /callback.html =404; }
location ~ ^/(sessions|profiles)(/[^/]+)*$   { try_files /app.html =404; }
location ~ ^/(recordings|usage|settings)$    { try_files /app.html =404; }
location ~ ^/(app|callback|index|404)$       { return 404; }
location ~ \.html$          { internal; }
location /                  { try_files $uri $uri.html =404; }
```

Keep all headers at server level: an `add_header` inside a location drops every
inherited one. Use `listen 443 ssl http2;` instead of `http2 on;` before nginx
1.25.1. Keep the port-80 redirect and the HTTP webroot `/var/www/certbot`, used
for certificate renewal, as they are.

Run `nginx -t` on the candidate before replacing the live file, then switch the
root and the configuration together in one `systemctl reload nginx`. Verify the
table above, one copy of each header, and that misses such as `/api/v1/me`,
`/auth/callback/`, `/app`, `/app.html` and a missing `/_next/static/` file return
404 with the branded page and `no-store`. To roll back, restore the previous
vhost file, which brings back the old root and rules together, and reload; tabs
opened on the new release must then be reloaded. Preserve the API vhost.
Production does not depend on Vercel: `vercel.json` drives preview builds, the
local preview and the tests.

Requests omit cookies and refuse redirects. Sign-ins are saved in
origin-scoped localStorage shared across tabs, so they survive reloads and
browser restarts until sign-out, expiry or revocation. Callback codes and live
invitation secrets are removed from URLs by `boot.js` before any framework code
runs.

For local checks:

```sh
SB_ORIGIN=http://127.0.0.1:8092 PORT=8091 cargo run -p silicon-browser-backend
SB_PUBLIC_BACKEND_URL=http://127.0.0.1:8091 npx --yes pnpm@10.33.0 --dir frontend build
npx --yes pnpm@10.33.0 --dir frontend preview
```

The preview (`dev.mjs`) serves `frontend/out` on `http://127.0.0.1:8092` with
the routes and headers from `vercel.json`, which mirror nginx, including the
branded 404. With the same local-API build,
`npx --yes pnpm@10.33.0 --dir frontend e2e` runs the end-to-end suite in
headless Google Chrome against an in-memory API mock, so no backend is needed;
set `CHROME_PATH` if Chrome is not installed in the default location. Rebuild
without the override before deploying.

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

A failed recording is tried 10 times over a day and a half. Then it is marked `failed` and the API
logs `gave up storing a recording`. The function logs one line for each video, with its size
before and after, in `/aws/lambda/silicon-browser-production-recording-compressor`.

## Release

Silicon Apps hosts CLI packages and updates, not the API/frontend. Follow
[Apps distribution](APPS.md) to build native packages and publish Browser 3.2.0.
Do not release a CLI against an API still running the old auth contract.
Keep secrets, backups and operational data outside packages. Run an actual
restore check and a provider session smoke test before production cutover.
Automatic Briefcase OBO delivery is retired; see [recording status](BRIEFCASE_INTEGRATION.md).

For the coordinated existing-Accounts UUID upgrade, use [the offline cutover runbook](ACCOUNT_UUID_CUTOVER.md). It does not adopt the preserved IAM database.
