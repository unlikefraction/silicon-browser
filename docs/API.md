# Browser interface API

Start real browsers, let people watch and take over, keep their recordings, and
read the web, from your own interface, app or script.

- **Base URL:** `https://backend.browser.teamofsilicons.com`
- **Version:** `v1`, in every path
- **App ID in Silicon Accounts:** `browser`
- **Every field and error:** [`/api/v1/openapi.json`](https://backend.browser.teamofsilicons.com/api/v1/openapi.json) (OpenAPI 3.1)
- **From Rust:** the [`silicon-browser` client](../crates/client/README.md) covers all of it
- **License:** free for any use, see [License](#license)

## Start a browser in three requests

```sh
API=https://backend.browser.teamofsilicons.com/api/v1

# 1. Start an empty browser for 15 minutes.
curl "$API/sessions" -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" -H "Idempotency-Key: $(uuidgen)" \
  -d '{"incognito":true,"name":"Check prices","description":"Compare three shops","ttl":"15m"}'

# 2. Make a link for someone to watch it.
curl -X POST "$API/sessions/$SESSION_ID/live" -H "Authorization: Bearer $TOKEN"

# 3. End it.
curl "$API/sessions/$SESSION_ID/end" -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" -d '{"note":"Prices saved"}'
```

The first request answers when the browser is running, usually after a second or two:

```json
{
  "data": {
    "id": "01a2ab44-059a-7620-9d6a-ca93830eec87",
    "incognito": true,
    "language": "en-US",
    "name": "Check prices",
    "description": "Compare three shops",
    "status": "active",
    "initiator_id": "550e8400-e29b-41d4-a716-446655440000",
    "participant_ids": ["550e8400-e29b-41d4-a716-446655440000"],
    "ttl": "15m",
    "started_at": "2026-12-25T09:00:00Z",
    "expires_at": "2026-12-25T09:15:00Z",
    "usage": { "sessions": 1, "browser_seconds": 0 }
  }
}
```

`usage` is shortened here. Answers can gain fields, so ignore the ones you don't know.

## Signing in

Every request carries a Silicon Accounts access token which was issued for the
app `browser`:

```http
Authorization: Bearer ACCESS_TOKEN
```

### From an interface

1. In Silicon Developer, add `browser` to your interface's **App IDs**.
2. Sign the person in with your interface as usual.
3. Take `apps["browser"].access_token` from the sign-in response and send it as above.

```js
const API = 'https://backend.browser.teamofsilicons.com/api/v1';
const token = session.apps['browser'].access_token;

const answer = await fetch(`${API}/profiles?limit=20`, {
  headers: { Authorization: `Bearer ${token}` },
});
const { data, next_cursor } = await answer.json();
```

Never send Browser an interface secret, a refresh token or another app's token.
They are refused.

You can call the API from a web page on any origin. There are no cookies, so use
`credentials: 'omit'` or leave it out. Keep the token in memory and out of URLs.

### From your own program

A Silicon or a script signs in as itself:

```sh
silicon-accounts login --app browser     # prints an slt_… token which works once
curl "$API/auth/exchange" -H "Content-Type: application/json" \
  -d '{"short_lived_token":"slt_…","contract_version":2}'
```

The answer holds `access_token`, `refresh_token`, `expires_at`, `identity` and
`services`. Renew before `expires_at`:

```sh
curl "$API/auth/refresh" -H "Content-Type: application/json" \
  -d '{"refresh_token":"sar_…","contract_version":2}'
```

Access tokens expire after at most 30 minutes. Refresh tokens rotate once and their
family expires at most 900 days after initial login; rotation does not extend
that deadline. An app sign-in derived from a CI sign-in ends with that shorter
upstream sign-in. Serialize refresh and atomically save the new pair before use.
Do not resubmit an SLT, authorization code or refresh token after an uncertain
response. Browser claims submitted credentials before contacting Accounts,
and repeated submission requires fresh sign-in. Accounts refresh-token reuse
can revoke the entire family.

### When access ends

An expired, revoked or wrong token answers `401 unauthenticated`. Renew the token
once and repeat the request. If that fails too, ask the person to sign in again.

- Access removed in Silicon Accounts stops working here at once in most cases, and
  within 15 seconds at the latest.
- The header `x-sb-auth-rejected: 1` means that the request was refused before it
  did anything, so it is safe to repeat, even a `POST`.
- A browser which is already running keeps running until it ends or expires. End
  sessions you no longer need before signing someone out.

## Who may do what

There are no scopes to ask for. Being signed in is enough to create things; what
an account may do with existing ones depends on its part in them.

| Operation | Who |
| --- | --- |
| Create a profile, start an incognito session, search, fetch | Anyone signed in |
| See a profile, start a session with it | Its owner and everyone in its `access` list |
| Rename, share or retire a profile | Its owner |
| See, watch, control or end a session; see its recording and usage | Whoever started or joined it, and everyone who may use its profile |
| Join a session with a live link | Anyone signed in who has the link |
| Trash a recording | Whoever started the session |

Joining lasts: someone who opened a live link can still see that session, its
recording and its usage later. A Silicon's custodian gets no access of their own.

Something you may not see answers `404 not_found`, exactly like something that
doesn't exist. Something you may see but not change answers `403 forbidden`.

## Operations

| | |
| --- | --- |
| **Account** | |
| `GET /api/v1/me` | The account this token belongs to |
| `GET /api/v1/services` | What this server offers now, such as `["profile","session","search"]` |
| **Profiles**: browsers that stay signed in | |
| `GET /api/v1/proxy-locations` | Countries a profile can browse from |
| `GET /api/v1/profiles` | List |
| `POST /api/v1/profiles` | Create |
| `GET /api/v1/profiles/{id}` | Read |
| `PATCH /api/v1/profiles/{id}` | Rename or share |
| `POST /api/v1/profiles/{id}/end` | Retire |
| **Sessions**: running browsers | |
| `GET /api/v1/sessions` | List |
| `POST /api/v1/sessions` | Start |
| `GET /api/v1/sessions/{id}` | Read |
| `POST /api/v1/sessions/{id}/end` | End |
| `GET /api/v1/sessions/{id}/connection` | Address for controlling it |
| `POST /api/v1/sessions/{id}/live` | Link for watching it |
| `POST /api/v1/sessions/{id}/live/redeem` | Address for showing it in your page |
| **Recordings** | |
| `GET /api/v1/recordings` | List |
| `GET /api/v1/recordings/{session_id}` | Read, with the link to the video |
| `POST /api/v1/recordings/{session_id}/request` | Ask for an archived video |
| `POST /api/v1/recordings/{session_id}/trash` | Trash |
| **Usage** | |
| `GET /api/v1/usage` | List by session |
| `GET /api/v1/usage/{session_id}` | One session |
| `GET /api/v1/usage/limits` | How many browsers can run at once |
| **Reading the web** | |
| `POST /api/v1/search` | Search |
| `POST /api/v1/fetch` | Read pages as Markdown, HTML or JSON |

The [OpenAPI document](https://backend.browser.teamofsilicons.com/api/v1/openapi.json)
has the fields, limits, errors and a full example for each one. It is generated
from the server's own types.

## Profiles

A profile remembers sign-ins, cookies and its location between sessions.

```sh
curl "$API/profiles" -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" -H "Idempotency-Key: $(uuidgen)" \
  -d '{"name":"Finance inbox","location":"de","access":["si:scout"]}'
```

- `location` is a code from `GET /proxy-locations` and never changes.
- One profile runs one session at a time. A second one answers `409 profile_busy`,
  with `session_id`, `actor_id` and `expires_at` in `details`.
- Changes are saved when the session ends.

### Sharing

Send lowercase Carbon or Silicon IDs in `access`, for example
`["c:alice","si:assistant","@si:future"]`. The `@` prefix is optional on input;
handles contain 3–30 lowercase letters, digits, `_` or `-`. The account that
somebody has in an organization is `c:alice.acme`. Canonical Accounts
UUIDs remain accepted for existing clients. Membership tags have no authority.

An existing Accounts ID resolves globally to its permanent UUID, even if that
account has never signed into Browser. A genuine `account_not_found` lookup
leaves a pending grant for that ID. Pending grants give no access. When the
account currently owning the ID authenticates in Browser, Browser verifies its
current Accounts identity and binds matching pending grants to its UUID.
Deleted or inactive accounts and lookup failures are not treated as unknown
accounts. Once bound, a grant stays with that UUID across ID changes and reuse.
The profile owner always remains in the access list.

Responses retain the canonical `access` array: active entries are `@UUID`,
and unresolved entries are `@c:handle` or `@si:handle`. The additional
`access_grants` array describes each exact selector, including the owner:

```json
{
  "access": [
    "@550e8400-e29b-41d4-a716-446655440000",
    "@550e8400-e29b-41d4-a716-446655440001",
    "@si:future"
  ],
  "access_grants": [
    {"selector":"@550e8400-e29b-41d4-a716-446655440000","id":"c:alice","pending":false},
    {"selector":"@550e8400-e29b-41d4-a716-446655440001","id":"si:assistant","pending":false},
    {"selector":"@si:future","id":"si:future","pending":true}
  ]
}
```

`id` is display metadata and may be `null` when no friendly ID is known. It
never changes the authority of `selector`. Older servers may omit
`access_grants`; the Rust model defaults it to an empty array. Preserve a saved
active selector when editing unchanged grants, rather than resolving an old
display label again: that label may now belong to a different account.

## Sessions

Send either a `profile_id` or `"incognito": true`:

```json
{
  "profile_id": "01a2ab33-7c26-7fe3-826c-5df812a60a0c",
  "name": "Download invoices",
  "description": "Collect the December invoices from the supplier portal",
  "ttl": "30m",
  "language": "en-US"
}
```

- `ttl` is `15m`, `30m`, `45m`, `60m`, `120m` or `240m`. The browser then ends by
  itself. It can't be extended, and ending early costs less.
- `status` is `active`, `ended`, or `expired` when its time ran out first.

### Language

Websites are asked for in English, wherever the browser is. Send another language
tag, such as `"language": "de"`, or `"location"` for the language of the place. This
changes only the language: the time zone and the address stay those of the location.

A website can still ignore it, for example when it goes by the visitor's address.
The very first request of a new pop-up window can also still carry the language of
the place.

### Control it from your code

`GET /sessions/{id}/connection` returns a Chrome DevTools Protocol address. It works
with Playwright and other clients, and your commands go straight to the browser:

```js
import { chromium } from 'playwright';

const answer = await fetch(`${API}/sessions/${id}/connection`, {
  headers: { Authorization: `Bearer ${token}` },
});
const { data } = await answer.json();

const browser = await chromium.connectOverCDP(data.cdp_url);
const page = browser.contexts()[0].pages()[0]; // use the open context: it has the sign-ins
await page.goto('https://example.com');
console.log(await page.title());
```

**Treat `cdp_url` as a password.** Whoever has it controls the browser until it ends.
Ask for it on your server, never in a web page, and don't log or store it.

End the session with `POST /sessions/{id}/end`. Disconnecting does not end it.

### Show it in your page

1. `POST /sessions/{id}/live` returns `url`, which ends in `#grant=…`. You can send
   this link to a person as it is: it opens the Browser website.
2. To show the browser in your own page, send what follows `#grant=` to
   `POST /sessions/{id}/live/redeem`, and put the `url` you get back in an iframe:

```js
const post = (path, body) => fetch(`${API}${path}`, {
  method: 'POST',
  headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
  body: body && JSON.stringify(body),
}).then((answer) => answer.json());

const link = await post(`/sessions/${id}/live`);
const grant = link.data.url.split('#grant=')[1];
const live = await post(`/sessions/${id}/live/redeem`, { grant });

frame.referrerPolicy = 'no-referrer';
frame.sandbox = 'allow-scripts allow-same-origin allow-forms allow-popups';
frame.allow = 'clipboard-read; clipboard-write; fullscreen';
frame.src = live.data.url;
```

The person in front of the iframe can click and type, so show it only to someone who
should. If your page has a Content Security Policy, allow `https:` in `frame-src`.
The host of this address can change.

### Know when it ends

Browser sends no webhooks or events to interfaces. Read `GET /sessions/{id}` every
10 to 15 seconds while someone is looking, and compare `expires_at` with the clock.

## Recordings

Every session is recorded, incognito ones too. Tell the people who use your interface.

After a session ends, its recording is `pending` for a while. Read
`GET /recordings/{session_id}` every 15 seconds or so until `status` is `available`,
then open `briefcase_link`. The link gives access to the video, so don't publish it.
It works for an hour: read the recording again for a new one.
The other states are `failed` and `trashed`.

A video can be watched for one day. Then it moves to an archive, where it stays until
`purge_at`, 180 days after it was stored. `storage` says where it is:

| `storage` | Meaning | What to do |
| --- | --- | --- |
| `ready` | It can be watched until `ready_until` | Open `briefcase_link` |
| `archived` | It is in the archive, and there is no link | `POST /recordings/{session_id}/request` |
| `requested` | It is on its way. That takes up to 48 hours. | Read it again every hour or so |

A requested video is `ready` for a week, and can be requested again after that. For example:

```sh
curl -X POST "$API/recordings/$SESSION/request" -H "Authorization: Bearer $TOKEN"
```

Videos are AV1 in an MP4 file, which makes them small: a busy hour takes about 5 MB, and
pauses take almost nothing. Current Chrome, Edge and Firefox play them. Safari needs a newer
Apple device, such as a Mac with an M3 chip or an iPhone 15 Pro. Recordings without `storage`
were made before this and are H.264.

Trashing hides a recording from everyone in Browser. Its video is deleted at `purge_at`.

## Reading the web

If you only need to read, these two are faster and cheaper than a browser session.

```sh
curl "$API/search" -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
  -d '{"query":"browser automation benchmarks","language":"en"}'

curl "$API/fetch" -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
  -d '{"urls":["https://example.com"],"format":"markdown"}'
```

`fetch` answers one item for each URL, in your order. One can fail while the others
succeed, so check `status` on each. Ten pages are read at a time, so set a long
timeout for long lists.

When the answer is not ready after 15 seconds, status 200 and the headers are sent, then
a space every 15 seconds and the JSON at the end. This keeps the connection alive. JSON
allows spaces in front, so `response.json()` reads it as ever; only read it to the end.
From then on a failure no longer ends the request. The pages it concerns carry the
error, and all others are kept:

```json
{
  "data": {
    "items": [
      { "url": "https://example.com", "status": "ok", "content": "# Example Domain…", "cached": false },
      {
        "url": "https://example.org", "status": "error", "cached": false,
        "error": {
          "code": "not_loaded", "retry_after_ms": 1000,
          "message": "the server is restarting, so this page was not loaded; try again"
        }
      }
    ],
    "queued_ms": 0
  }
}
```

Besides the codes [below](#errors-and-retries), a page can have `answer_full`: the whole
answer has no room left for it, so ask for it in a request of its own.

A few options in the OpenAPI document are marked as not supported yet. They answer
`501 provider_unsupported`; leave them out.

## Lists

`GET /profiles`, `/sessions`, `/recordings` and `/usage` return the newest first.

**Pages.** Send `limit` (1 to 200). While there is more, the answer has a
`next_cursor`; send it back as `cursor` with the same `filter`:

```js
async function* sessions(filter) {
  let cursor;
  do {
    const query = new URLSearchParams({ filter, limit: '50', ...(cursor && { cursor }) });
    const answer = await fetch(`${API}/sessions?${query}`, { headers });
    const { data, next_cursor } = await answer.json();
    yield* data;
    cursor = next_cursor;
  } while (cursor);
}
```

Something created while you read never shifts a page. Without `limit` you get the
whole list in one answer.

**Filters.** Join steps with `->`. Everything has to match. Encode the value in the URL.

| List | Steps |
| --- | --- |
| Sessions | `is:active`, `is:ended`, `is:expired`, `is:incognito`, `is:mine`, `for:c:alice`, `name:…`, `description:…` |
| Recordings | `is:mine`, `is:shared`, `is:incognito`, `profile:PROFILE_ID`, `for:c:alice`, `name:…`, `description:…`, `contains:…` |
| Usage | `between:01-12-2026=31-12-2026` (day-month-year), `for:c:alice` |

For example `is:active -> name:invoice*`. Names ignore capitals and match as a whole;
`*` stands for anything.

## Creating things exactly once

A lost answer must not leave you with two browsers. Send an `Idempotency-Key` with
`POST /profiles` and `POST /sessions`: a new random value, such as a UUID, for each
thing you want.

- Repeat the request with the same key and the same body, and you get the profile or
  session which the first one created, in its present state.
- `409 request_in_progress`: the first one is still running. Wait for `Retry-After`
  and repeat.
- `409 idempotency_key_reused`: the key was used with another body. Use a new key.
- If creating fails for good, the key is free again.

A key belongs to one account and is remembered for 24 hours.

## Errors and retries

Every error looks like this:

```json
{
  "error": {
    "code": "profile_busy",
    "message": "profile already has a live session",
    "details": { "session_id": "01a2ab44-059a-7620-9d6a-ca93830eec87" },
    "request_id": "01a2ab55-8472-79d3-b5e2-2ada7e29ade2"
  }
}
```

Decide by `code`. `message` is for people and can change. `fields` names the fields
at fault, `retry_after_ms` says how long to wait.

| Status | Codes | What to do |
| --- | --- | --- |
| 400 | `invalid_request`, `invalid_json`, `invalid_query`, `invalid_filter`, `invalid_provider_request`, `invalid_live_grant` | Correct the request. Unknown fields are refused. |
| 401 | `unauthenticated`, `accounts_rejected` | Renew the token once, then ask to sign in |
| 403 | `forbidden` | Only the owner may do this |
| 404 | `not_found` | Gone, never there, or not yours |
| 409 | `profile_busy`, `profile_retired`, `session_not_active`, `invalid_state`, `request_in_progress`, `idempotency_key_reused` | Read it again, then decide |
| 429 | `provider_rate_limited`, `accounts_unavailable` | Wait for `Retry-After`, then repeat |
| 501 | `provider_unsupported` | Leave the option out |
| 502, 503 | `provider_failure`, `provider_unavailable`, `accounts_unavailable`, `provider_queue_full` | Wait, then repeat as below |
| 503 | `busy` | Our records could not be reached in time. Wait, then repeat as below. |
| 503 | `session_stopping` | Another request is stopping this session. Wait for `Retry-After`, then read it again. |
| 503 | `archive_unavailable` | The archive did not take the request. Repeat it in a few minutes. |
| 503 | `search_unavailable` | Search and fetch are switched off here |

What is safe to repeat:

- `GET`, always.
- `POST /profiles` and `POST /sessions` with an `Idempotency-Key`.
- `POST /sessions/{id}/end`. If it already ended you get `409 invalid_state`.
- `PATCH /profiles/{id}` with the same body.
- `search` and `fetch`: safe, but each one costs again.
- **Never** `auth/exchange` or `auth/refresh`: their tokens work once.

Wait one second, then two, then four, and stop after a few times. Give creating and
ending a session a timeout of 180 seconds.

## Limits

Browser sets no fixed number of requests for each account. It passes on the limits
of the services behind it as `429` or `503`, so always respect `Retry-After`.

| | |
| --- | --- |
| Browsers at once | Shared by everyone: `GET /usage/limits` |
| Request body | 2 MiB |
| Entries on a page | 200 |
| Session name, description | 120 and 2,000 characters |
| Profile name | 100 characters |
| End note | 4,000 characters |
| Accounts in `access` | 256 |
| Search query, pages | 16,384 characters, page 0 to 10 |
| URLs in one `fetch` | 1,000 |
| Filter | 16,384 characters, 64 steps |

Money is exact: `{"currency":"USD","micros":1250000}`
is 1.25 USD.

## Versions

New fields, operations and error codes can appear in `v1`. Nothing is removed from it
or changes its meaning without a new version. `/sessions/{id}/commands` and
`/sessions/{id}/logs` were removed for privacy and answer `410 command_history_removed`:
Browser does not see or keep what you do in a browser.

## Ideas for interfaces

- [Watch a Silicon work, and take over](interfaces/watch-and-take-over.md)
- [Stay signed in with a shared profile](interfaces/stay-signed-in.md)
- [Research without opening a browser](interfaces/research.md)

## License

Anyone may use this API to build, distribute and run interfaces, also commercially.
There is nothing to pay for that permission, and you don't have to credit Browser or
ask us first.

This is about the API. Browser's source code has its own
[MIT license](https://github.com/unlikefraction/silicon-browser/blob/main/LICENSE).

## Something doesn't work?

[Open an issue](https://github.com/unlikefraction/silicon-browser/issues) with the
`x-request-id` of the answer, the time and the `code`. Leave out tokens, `cdp_url`,
live links and recording links.

## For the Browser website only

`POST /api/v1/auth/attempts` and `POST /api/v1/auth/attempts/{attempt_id}/exchange`
belong to the sign-in on the Browser website, and browsers on other origins can't call
them. The website starts with `{"identity_kind":"carbon"}` and gets `attempt_id`,
`state` and `authorize_url`; Browser owns the PKCE verifier. After the registered
`/auth/callback` redirect it sends `state`, `code` and `contract_version: 2` once.

Browser checks Accounts issuer, audience/client ID, account kind, permanent
UUIDv4 and app membership. Short legacy IDs are retired. Public `c:` and `si:`
handles never act as bearer subjects or implicit ownership aliases. New clients
send no organization header or request field. Requests that omit the contract
marker receive the 1.1 response's fixed Browser partition for compatibility
with already installed clients.

Accounts webhook registration is documented in [deployment](DEPLOYMENT.md). Current
identity and token rules are documented in
[Accounts IDs](https://developers.teamofsilicons.com/docs/accounts/learn/ids-and-uuids)
and [tokens and sessions](https://developers.teamofsilicons.com/docs/accounts/learn/tokens-and-sessions).
