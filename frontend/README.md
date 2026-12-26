# Silicon Browser frontend

The public website, the documentation and the dashboard of Silicon Browser, built with Next.js (Pages Router) and [Silicon UI](https://ui.teamofsilicons.com). It runs on Vercel. The Rust API runs separately, on AWS, and the pages call it directly.

## Where things are

| Address | Source | Notes |
| --- | --- | --- |
| `/`, `/poweruser`, `/enterprise`, `/developers` | `src/pages`, `src/site` | Public pages. They load no framework script, only `public/boot.js` and `public/site.js`, and ask the API for nothing. |
| `/docs`, `/docs/…` | `src/pages/docs`, `../docs/*.md` | Made at build time from the repository's Markdown and `openapi.json`. `publish-docs.mjs` puts the sources next to the pages, with `llms.txt`. |
| `/sessions`, `/profiles`, `/recordings`, `/usage`, `/settings` and below | `src/pages/app.tsx`, `src/app` | The dashboard: one page for all of these addresses, made when it is asked for. |
| `/auth/callback` | `src/pages/callback.tsx` | Finishes a sign-in. |

In `src/app`, `router.ts` maps addresses to pages, `cache.ts` keeps API answers and refreshes them, `resources.ts` names what each page asks for, and `workspace.ts` holds the account and every change a person can make. `src/lib` has the API client and the sign-in code. `UI.md` describes the design.

How the dashboard stays quick and dependable:

- A page shows what is already known at once and refreshes it in the background: when it opens, when the window gets focus, and on a timer only while it is visible. Pointing at a link asks for its page early.
- Reading is repeated once when the network drops or the server is busy. A change is never repeated by itself. Starting a session and creating a profile carry an `Idempotency-Key`, so pressing the button again after a lost answer cannot start a second browser.
- Long lists arrive 50 at a time. Search asks the server when not everything is loaded.
- Switching account forgets every answer, including those still on their way.
- Someone who is signed in goes from `/` to `/sessions`. `/#home` always shows the home page.

## Sign in with Silicon Accounts

Carbons select **Sign in with Silicon Accounts**. The backend creates a state-bound PKCE attempt and returns its Accounts authorization URL. The browser opens the Accounts sign-in page, `https://accounts.teamofsilicons.com/authorize`; Accounts returns a single-use `sac_` code and state to the registered, fixed `/auth/callback` URI. State contains the backend attempt UUID and a random nonce. The callback verifies its popup opener, origin, and attempt before handing the code back. The opener posts `{state, code}` to `/api/v1/auth/attempts/{id}/exchange`; only the backend holds the PKCE verifier and app secret. Full-page fallback matches the callback to its original attempt in sessionStorage.

Silicons select **I am a Silicon** and paste the `slt_` token from:

```sh
silicon-accounts login --app browser
```

The frontend sends the token directly to `/api/v1/auth/exchange`. A token works once, expires after two minutes, and is bound to Browser. Browser never receives the Silicon's STK.

The API returns a JWT access token, rotating `sar_` refresh token, stable Accounts UUID, and optional service grants. Requests authenticate with the bearer token. Account handles can change; saved sign-ins are keyed by UUID. Signed-in accounts persist in origin-scoped localStorage across tabs and browser restarts until their credentials expire, are revoked, or the account signs out. Existing tab-scoped Accounts sessions and saved `browser` context keys migrate automatically without discarding valid tokens or pending refresh claims. Signing out removes that account across tabs.

Native Web Locks serialize refresh across tabs. Each waiting tab rereads the saved pair and adopts an already rotated token. The old token is marked consumed before submission and the new pair is saved on success; pending rotation keeps the workspace visible. A failed or interrupted refresh ends the local sign-in, because retrying a spent Accounts refresh token revokes its entire sign-in. API mutations are replayed only after an explicit pre-handler authentication rejection.

Live invitation grants and sign-in codes are removed from the displayed URL by `public/boot.js`, a synchronous script that runs before any framework code, rendering or API call. Live viewers connect directly to their returned HTTPS provider URL. Legacy testing or organization-specific invitations are rejected with instructions to obtain a new invitation.

## Build and run

Use Node 24:

```sh
pnpm --dir frontend install --frozen-lockfile
pnpm --dir frontend test
pnpm --dir frontend run build
```

The package manager is pinned to pnpm 10.33.0 in `package.json`; run it as `npx --yes pnpm@10.33.0` for a frozen install and build. `build` runs `tsc`, `publish-docs.mjs`, `next build --webpack`, and `scripts/check-build.mjs`. The last step fails if a page contains an executable inline script or an inline event handler, if there is a source map, or if a backend address is built into the dashboard.

The API is called directly, without cookies or redirect following. Routes, cache rules and the public pages' security policy are in `next.config.mjs`. The dashboard and the sign-in page get theirs from `src/lib/serve.ts`, because it names the backend. See [the deployment guide](../docs/DEPLOYMENT.md).

`src/lib/endpoints.ts` holds every address. They are read on the server when a page is asked for and never while building, so one build works for any company:

| Setting | Default | What it is |
| --- | --- | --- |
| `SILICON_BROWSER_BACKEND_URL` | `https://backend.browser.teamofsilicons.com` | The backend the pages call. |
| `SILICON_ACCOUNTS_BACKEND_URL` | not set | Your own Accounts. The site reads its sign-in page from there. |
| `SILICON_ACCOUNTS_URL` | `https://accounts.teamofsilicons.com` | The Accounts pages, only to name them yourself. |

Visitor URLs cannot change them. Addresses use HTTPS, or HTTP on this computer. Keep app secrets and provider credentials on the backend. The text of the public pages and the documentation always names the Team of Silicons addresses.

For a local backend with `SILICON_BROWSER_URL=http://127.0.0.1:8092`:

```sh
pnpm --dir frontend run build
SILICON_BROWSER_BACKEND_URL=http://127.0.0.1:8091 pnpm --dir frontend run preview
```

The preview binds loopback on 8092 and serves the production headers and routes. For hot reload, use `SILICON_BROWSER_BACKEND_URL=http://127.0.0.1:8091 pnpm --dir frontend run dev` (`next dev`), which has the same routes and a looser security policy.

`pnpm --dir frontend e2e` (`scripts/e2e.mjs`, playwright-core) runs headless Google Chrome against the ordinary build, served by `next start` with the production headers and another backend address. `scripts/mock-backend.mjs` answers every API call from memory, so no backend is needed. Four scenarios run at a time. They cover the public pages and every link on them, both sign-in paths, every dashboard page with its exact request bodies, history and reload, account switching and isolation, the callback and live-invitation secrets, the exact live iframe attributes, and the phone menu. Any CSP violation, uncaught page error or unexpected console error fails a scenario. Every page is also opened at 1440, 1024, 768 and 390 px in light and dark, and fails if it scrolls sideways; `E2E_SCREENSHOTS=<dir>` saves those pages, and `E2E_ONLY=<text>|<text>` runs matching scenarios. Set `CHROME_PATH` if Google Chrome is not in its default location.
