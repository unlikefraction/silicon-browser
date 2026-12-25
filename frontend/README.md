# Silicon Browser frontend

The public website, the documentation and the dashboard of Silicon Browser, built with Next.js (Pages Router, `output: 'export'`) and [Silicon UI](https://ui.teamofsilicons.com). The export is a folder of plain files, served by Caddy on the AWS server; the Rust API runs separately.

## Where things are

| Address | Source | Notes |
| --- | --- | --- |
| `/`, `/poweruser`, `/enterprise`, `/developers` | `src/pages`, `src/site` | Public pages. They load no framework script, only `public/boot.js` and `public/site.js`, and ask the API for nothing. |
| `/docs`, `/docs/…` | `src/pages/docs`, `../docs/*.md` | Made at build time from the repository's Markdown and `openapi.json`. The sources are published next to the pages, with `llms.txt`. |
| `/sessions`, `/profiles`, `/recordings`, `/usage`, `/settings` and below | `src/pages/app.tsx`, `src/app` | The dashboard: one exported page, `app.html`, for all of these addresses. |
| `/auth/callback` | `src/pages/callback.tsx` | Finishes a sign-in. |

In `src/app`, `router.ts` maps addresses to pages, `cache.ts` keeps API answers and refreshes them, `resources.ts` names what each page asks for, and `workspace.ts` holds the account and every change a person can make. `src/lib` has the API client and the sign-in code. `UI.md` describes the design.

How the dashboard stays quick and dependable:

- A page shows what is already known at once and refreshes it in the background: when it opens, when the window gets focus, and on a timer only while it is visible. Pointing at a link asks for its page early.
- Reading is repeated once when the network drops or the server is busy. A change is never repeated by itself. Starting a session and creating a profile carry an `Idempotency-Key`, so pressing the button again after a lost answer cannot start a second browser.
- Long lists arrive 50 at a time. Search asks the server when not everything is loaded.
- Switching account forgets every answer, including those still on their way.
- Someone who is signed in goes from `/` to `/sessions`. `/#home` always shows the home page.

## Sign in with Silicon Accounts

Carbons select **Sign in with Silicon Accounts**. The backend creates a state-bound PKCE attempt and returns its Accounts authorization URL. The browser opens `https://accounts.teamofsilicons.com/authorize`; Accounts returns a single-use `sac_` code and state to the registered, fixed `/auth/callback` URI. State contains the backend attempt UUID and a random nonce. The callback verifies its popup opener, origin, and attempt before handing the code back. The opener posts `{state, code}` to `/api/v1/auth/attempts/{id}/exchange`; only the backend holds the PKCE verifier and app secret. Full-page fallback matches the callback to its original attempt in sessionStorage.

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

The package manager is pinned to pnpm 10.33.0 in `package.json`; run it as `npx --yes pnpm@10.33.0` for a frozen install and build. `build` runs `tsc`, `next build --webpack`, `publish-docs.mjs`, and `scripts/check-export.mjs`. The last step fails if the export contains an executable inline script, an inline event handler, or a source map.

The output in `frontend/out` is static, and the API is called directly, without cookies or redirect following. Addresses, cache rules and security headers are in `vercel.json`; production Caddy mirrors them, and [the deployment guide](../docs/DEPLOYMENT.md) links to that configuration.

`SB_PUBLIC_BACKEND_URL` is the only frontend configuration. It defaults to `https://backend.browser.teamofsilicons.com` and may be set to `http://127.0.0.1:8091` for local development. Visitor URLs cannot change it. Keep app secrets and provider credentials on the backend.

For a local backend with `SB_ORIGIN=http://127.0.0.1:8092`:

```sh
SB_PUBLIC_BACKEND_URL=http://127.0.0.1:8091 pnpm --dir frontend run build
node frontend/dev.mjs
```

The static preview binds loopback on 8092 and serves the production headers and routes. For hot reload, use `SB_PUBLIC_BACKEND_URL=http://127.0.0.1:8091 pnpm --dir frontend run dev` (`next dev`, without the CSP). `next dev` does not know the rewrites: use the static preview for the dashboard, `/auth/callback` and live links.

`pnpm --dir frontend e2e` (`scripts/e2e.mjs`, playwright-core) runs headless Google Chrome against a build made with `SB_PUBLIC_BACKEND_URL=http://127.0.0.1:8091`, served by `dev.mjs` with the production headers. `scripts/mock-backend.mjs` answers every API call from memory, so no backend is needed. Four scenarios run at a time. They cover the public pages and every link on them, both sign-in paths, every dashboard page with its exact request bodies, history and reload, account switching and isolation, the callback and live-invitation secrets, the exact live iframe attributes, and the phone menu. Any CSP violation, uncaught page error or unexpected console error fails a scenario. Every page is also opened at 1440, 1024, 768 and 390 px in light and dark, and fails if it scrolls sideways; `E2E_SCREENSHOTS=<dir>` saves those pages, and `E2E_ONLY=<text>|<text>` runs matching scenarios. Set `CHROME_PATH` if Google Chrome is not in its default location. Rebuild without the override before deployment.
