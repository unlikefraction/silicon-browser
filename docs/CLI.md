# Browser CLI

`browser` uses Silicon Accounts and is distributed through Silicon Apps. Install
on supported Linux targets with `silicon-apps install browser`. macOS and Linux
can also use `npm install -g silicon-browser@3.2.0`. Apps owns
updates; Browser does not run a second updater.

## Discovery and sign-in

```sh
browser --help
browser --help remote-browser
browser --help search-and-fetch
browser accounts --json
browser login status --json
silicon-accounts login --app browser
browser login --slt TOKEN
browser setup
browser logout
```

The first three commands describe the app and its actions. `accounts --json`
always returns `app_id: browser`, even offline. Signed-out login status returns
`authenticated: false` without contacting a backend. Signed-in status includes
the account identity and verifies it with the API.

A Silicon passes an Accounts `slt_` token once. A Carbon uses the hosted Accounts
sign-in on the Browser website. The CLI accepts a positional SLT for compatibility
with scripts. `--json` may be placed before or after ordinary commands; flags
inside `browser run` belong to the browser action.

Credentials are private and partitioned by normalized backend URL under
`${SILICON_HOME:-$HOME}/.silicon-browser`. `SB_HOME` selects an isolated state
root. The saved login survives subsequent
commands and restarts. `browser logout` removes that backend's saved login and
selected session on this machine; it does not end remote browser sessions.
An explicit `SB_AUTHTOKEN` remains a separate invocation override after logout.
`SB_AUTHTOKEN` can override the access
JWT for one invocation, or supply an SLT to `browser setup`. Environment access
tokens never replace a saved login. Tokens from the retired identity service
are ignored and require a fresh Accounts sign-in.

### Use another backend

Browser calls `https://backend.browser.teamofsilicons.com`. A company which runs its
own Browser changes that in any of these ways. The first one that is set wins:

1. the flag `--browser-backend-url URL`, for one command;
2. the environment variable `SILICON_BROWSER_BACKEND_URL`;
3. a saved setting, for every later command:

```sh
browser config set browser-backend-url https://backend.browser.example
browser config                             # the address in use, and what chose it
browser config unset browser-backend-url
```

The address must use HTTPS, or HTTP on your own machine. Each backend has its own
sign-in: after a change, sign in again. A login is never sent to another backend, and
it is still there when you change back. The CLI does not call Accounts itself, so there
is no Accounts address to set here: the backend knows its Accounts.

Versions up to 3.2.0 only have the environment variable, and call it `SB_BACKEND_URL`.

Refresh is serialized locally. Browser consumes a saved refresh token before
sending it, then saves the rotated pair atomically. An interrupted or rejected
refresh needs a new sign-in; resubmitting an old `sar_` token could revoke the
entire Accounts session. Browser actions themselves are never automatically
repeated.

## Profiles and sessions

```sh
browser proxy ls
browser profile new --name Research --location US --access 'c:alice,si:assistant'
browser profile ls
browser profile show PROFILE_ID
browser profile set PROFILE_ID --access '[c:alice,@si:assistant,si:future]'
browser profile end PROFILE_ID --note done
browser session new PROFILE_ID --name Research --description "Read vendor docs" --ttl 30m
browser session new --incognito --name Quick --description "One task" --ttl 15m
browser session ls
browser session show SESSION_ID
browser session live SESSION_ID
browser session end SESSION_ID --note done
```

Share with lowercase Carbon IDs (`c:alice`) or Silicon IDs (`si:assistant`).
The `@` prefix and list brackets are optional. Handles contain 3–30 lowercase
letters, digits, `_` or `-`. The account that somebody has in an organization
is `c:alice.acme`. Existing canonical Accounts UUIDs remain accepted
for compatibility; retired short IDs and membership tags grant no access.

Browser resolves an existing Accounts ID to its permanent UUID even when that
account has never used Browser. If an ID genuinely does not exist yet, Browser
keeps it as pending. It grants no access until the account currently owning that
ID authenticates in Browser and its current Accounts identity is verified.
Lookup outages or rejected accounts are not treated as unknown IDs.

`profile show` and `profile set` display friendly IDs when the server supplies
them, and mark unresolved entries such as `@si:future (Pending)`. Older servers
and grants without a known display ID retain UUID text. JSON output keeps the
canonical `access` array and includes the server's `access_grants` display
metadata; see the [interface API guide](API.md#sharing).

Once a grant is bound to a UUID it stays with that account if its ID changes or
someone later reuses its old ID. The owner is always retained. Accounts
provides no tag or organization authority. Login, setup and ordinary commands
need no organization flag or selection.

Each profile has at most one active session. Profile sessions accept 15m, 30m,
45m, 60m, 120m or 240m; incognito defaults to 15m.

`ls` can also be written `list`. If the answer to `session new` or `profile new`
is lost on the way, the CLI asks again and gets the same one instead of a second.

### Language

Browsers ask websites for English pages, wherever their location is. Choose
another language for one session, or the language of the place:

```sh
browser session new PROFILE_ID --name Research --description "Prices" --language de
browser session new PROFILE_ID --name Research --description "Prices" --language location
```

The location's address and time zone stay the same, so a website which goes only
by the address can still answer in its own language. The first page of a new
pop-up window, and of `tab new URL`, can also still use the language of the place;
`tab new` followed by `open URL` avoids that.

## Local actions

```sh
browser run SESSION_ID "open https://example.com"
browser run SESSION_ID "snapshot -i"
browser run SESSION_ID "click @e1"
browser run SESSION_ID "fill @e2 'hello world'"
browser run SESSION_ID "screenshot ./page.png"
browser run SESSION_ID "upload input[type=file] ./document.pdf"
```

The first action of a session connects to its browser, and the connection then
stays open on your machine, so the actions after it take about as long as the
website does. `session new` already connects in the background. The connection
closes by itself when the session ends, or after 30 minutes without an action.

`open` waits until the page has loaded completely. `snapshot -i` lists only what
can be clicked or filled, which is faster than a full `snapshot`.

`browser run --help` prints the pinned controller's supported commands. Setup
uses the bundled native controller when available and checks its version and
integrity. No Node runtime or local Chromium is required by the installed CLI.

Screenshots, PDFs and local recordings write to your machine. Uploads send
actual local bytes directly to the remote browser. Downloads support
same-origin HTTP links and blob/data links; script/button/POST downloads,
cross-origin frames and `wait --download` fail explicitly. End sessions with
`browser session end`.

Commands and output stay local to the controller connection. Browser does not
collect, queue or send command telemetry. Legacy queued reports are never
uploaded. The `session logs` and `session sync` commands have been removed.

## Recordings, usage and discovery

```sh
browser recording ls --filter 'profile:PROFILE_ID -> name:^research'
browser recording show SESSION_ID
browser recording request SESSION_ID
browser recording rm SESSION_ID
browser usage limits
browser usage ls
browser usage show SESSION_ID
browser search "query"
browser fetch https://example.com,https://example.org
```

Recording and usage filters support AND-separated pipelines; inspect each
command's help for the accepted fields. `recording rm` hides a Browser record.

A recording can be watched for a day. Then its video moves to an archive for 180 days.
`recording request` asks for it back. That takes up to 48 hours, and it can then be
watched for a week. `recording show` prints where the video is and until when.
`recording request` needs CLI 3.2.0 or newer.

Automatic Briefcase delivery is retired with the old OBO protocol; see
[recording status](BRIEFCASE_INTEGRATION.md). Native local recording commands
continue writing files on the caller's machine.

Search and fetch require sign-in but no profile/session. The API schedules the
configured provider key pool. Browser capacity limits reflect the shared
provider account rather than a per-user quota.

## Development and releases

The workspace uses Rust 1.98 or later. Run the workspace tests and frontend
checks documented in [README](../README.md). [Apps distribution](APPS.md)
describes the package manifest, native build receipts, supported targets and
publication process. Accounts has no IAM testing worlds; integration tests use
local fake HTTP services or a separately registered Accounts application.
