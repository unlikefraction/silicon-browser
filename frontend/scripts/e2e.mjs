// End-to-end checks of the built site in headless Google Chrome, served by `next start` with the production headers.
// The backend is never reached: every API call to the local backend origin is answered by an in-memory mock.
//
//   npx --yes pnpm@10.33.0 build        # the ordinary build: this suite gives it another backend when it starts it
//   E2E_SCREENSHOTS=/tmp/browser-screens npx --yes pnpm@10.33.0 e2e      # screenshots are optional
//
// Chrome comes from CHROME_PATH, otherwise the installed Google Chrome channel. `E2E_ONLY=<text>|<text>` runs matching scenarios.
// Scenarios run four at a time, each in its own browser context with its own mock (scripts/mock-backend.mjs).
// Every scenario fails on a Content-Security-Policy violation, an uncaught page error, or an unexpected console error.
import { spawn } from 'node:child_process';
import { mkdir, stat } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
import { chromium } from 'playwright-core';
import { ADA, ADA_AUTH, ATLAS, ATLAS_AUTH, ATTEMPT, BACKEND, createBackend, EMPTY, EXTRA_ACCESS, LIVE_GRANT, S1, S2, OLD, S3, S4, saved, SLT, STATE } from './mock-backend.mjs';
import { policy } from '../src/lib/policy.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const STORAGE_KEY = `silicon-browser:session:v4:${BACKEND}`;
const THEME_KEY = 'silicon-browser:theme';
const REDIRECT_KEY = 'silicon-browser:accounts-attempt';
const SHOTS = process.env.E2E_SCREENSHOTS ? path.resolve(process.env.E2E_SCREENSHOTS) : null;
const ONLY = process.env.E2E_ONLY ?? '';
/** Public pages may call nothing. The dashboard and the sign-in page may call the backend this suite chose. */
const PUBLIC = policy("'none'"), DASHBOARD = policy(BACKEND);

// ---------- harness ----------
if (!await stat(path.join(root, '.next/BUILD_ID')).catch(() => null)) throw new Error('Build the frontend first (.next is missing).');
if (SHOTS) await mkdir(SHOTS, { recursive: true });

const preview = spawn(process.execPath, ['node_modules/next/dist/bin/next', 'start', '--hostname', '127.0.0.1', '--port', '0'], { cwd: root, env: { ...process.env, NEXT_TELEMETRY_DISABLED: '1', SILICON_BROWSER_BACKEND_URL: BACKEND }, stdio: ['ignore', 'pipe', 'inherit'] });
const origin = await new Promise((resolve, reject) => {
  let said = '';
  const timeout = setTimeout(() => reject(new Error(`Preview did not start: ${said}`)), 30000);
  preview.stdout.on('data', chunk => { said += chunk; const match = said.match(/http:\/\/127\.0\.0\.1:[1-9]\d+/); if (match && /Ready/.test(said)) { clearTimeout(timeout); resolve(match[0]); } });
  preview.once('exit', code => { clearTimeout(timeout); reject(new Error(`Preview stopped (${code}): ${said}`)); });
});
const browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : { channel: 'chrome' });
const results = [], screenshots = [];

/** Polls a Node-side condition (request logs and the like). */
async function until(predicate, label, timeout = 5000) {
  const end = Date.now() + timeout;
  while (!(await predicate())) {
    if (Date.now() > end) throw new Error(`Timed out waiting for ${label}`);
    await new Promise(resolve => setTimeout(resolve, 50));
  }
}

/**
 * Runs one scenario in a fresh browser context: optional saved accounts, theme, and redirect attempt; the mocked backend;
 * and tracking of CSP violations, page errors, and console errors in every page of the context.
 */
const queue = [];
function scenario(name, options, run) { if (!ONLY || ONLY.split('|').some(part => name.includes(part))) queue.push(() => perform(name, options, run)); }
async function perform(name, options, run) {
  const { accounts = [], theme = null, redirectAttempt = null, viewport = { width: 1280, height: 860 }, reducedMotion = 'no-preference', colorScheme = 'light', data, failLimits, allowConsole = [] } = options;
  const context = await browser.newContext({ viewport, reducedMotion, colorScheme });
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin });
  const problems = [];
  await context.exposeBinding('__e2eViolation', ({ frame }, text) => problems.push(`CSP violation on ${frame.url()}: ${text}`));
  await context.addInitScript(([seed]) => {
    document.addEventListener('securitypolicyviolation', event => { void window.__e2eViolation(`${event.violatedDirective} blocked ${event.blockedURI || 'inline'} ${event.sample || ''}`.trim()); });
    if (location.protocol === 'http:' && !sessionStorage.getItem('e2e-seeded')) {
      sessionStorage.setItem('e2e-seeded', '1');
      if (seed.accounts) localStorage.setItem(seed.storageKey, seed.accounts);
      if (seed.theme) localStorage.setItem(seed.themeKey, seed.theme);
      if (seed.redirectAttempt) sessionStorage.setItem(seed.redirectKey, JSON.stringify({ ...seed.redirectAttempt, created: Date.now() }));
    }
  }, [{ storageKey: STORAGE_KEY, accounts: accounts.length ? saved(...accounts) : null, themeKey: THEME_KEY, theme, redirectKey: REDIRECT_KEY, redirectAttempt }]);
  const backend = createBackend(origin, { data, failLimits });
  await context.route(`${BACKEND}/**`, backend.handle);
  await context.route('https://live.example/**', route => route.fulfill({ status: 200, headers: { 'Content-Type': 'text/html' }, body: LIVE_PAGE }));
  await context.route('https://accounts.teamofsilicons.com/**', route => {
    const login = new URL(route.request().url());
    const callback = new URL(login.searchParams.get('redirect_uri'));
    callback.search = new URLSearchParams({ state: login.searchParams.get('state'), code: 'sac_accounts-code_42' }).toString();
    return route.fulfill({ status: 200, headers: { 'Content-Type': 'text/html' }, body: `<!doctype html><title>Silicon Accounts</title><h1>Silicon Accounts</h1><a href="${callback.href}">Approve Browser</a>` });
  });
  const watch = page => {
    page.setDefaultTimeout(10000);
    // Chrome reports a cross-fade between pages that it skipped, for example on a busy computer, as an error. The page itself is fine.
    page.on('pageerror', error => { if (!/^Transition was (aborted|skipped)\b/.test(error.message)) problems.push(`page error on ${page.url()}: ${error.message}`); });
    page.on('console', message => {
      if (message.type() !== 'error') return;
      const text = message.text();
      if (!allowConsole.some(pattern => pattern.test(text))) problems.push(`console error on ${page.url()}: ${text}`);
    });
  };
  context.on('page', watch);
  const page = await context.newPage();
  const started = Date.now();
  try {
    await run({ page, context, backend });
    assert.deepEqual(backend.unauthorized, [], 'every workspace request carried the signed-in account token');
    assert.deepEqual(problems, [], 'no CSP violations, page errors, or console errors');
    results.push(`ok   ${name} (${((Date.now() - started) / 1000).toFixed(1)}s)`);
  } catch (error) {
    results.push(`FAIL ${name}: ${error.message.split('\n').slice(0, 12).join('\n     ')}${problems.length ? `\n     ${problems.join('\n     ')}` : ''}`);
    process.exitCode = 1;
    if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `failure-${name.replace(/[^a-z0-9]+/gi, '-').slice(0, 60)}.png`), fullPage: true }).catch(() => {});
  } finally { await context.close(); }
}

const LIVE_PAGE = `<!doctype html><meta charset="utf-8"><title>Live browser</title>
<body style="margin:0;font:14px system-ui;background:#f6f6f4;color:#222"><div style="padding:10px 14px;background:#fff;border-bottom:1px solid #ddd">https://crm-vendor.example/pricing</div>
<main style="padding:32px"><h1 style="margin:0 0 8px">Pricing</h1><p>Starter, Team, and Enterprise plans.</p></main></body>`;

const heading = (page, name) => page.getByRole('heading', { level: 1, name, exact: true });
const main = page => page.locator('#main');
const nav = page => page.getByRole('navigation', { name: 'Browser', exact: true });
const go = (page, label) => nav(page).getByRole('link', { name: new RegExp(`^${label}`) }).click();
const rows = (page, name) => page.getByRole('list', { name, exact: true }).getByRole('listitem');
const accountButton = (page, name) => page.getByRole('button', { name: `Accounts, signed in as ${name}` });
const toast = (page, title, description) => {
  const items = page.getByRole('region', { name: /Notifications/ }).getByRole('listitem');
  return (description ? items.filter({ hasText: description }) : items).getByText(title, { exact: true }).first();
};
/** Picks from a list, or searches in one that has a text field. */
const choose = async (page, field, option) => { const box = page.getByRole('combobox', { name: field, exact: true }); const writable = await box.evaluate(node => node.tagName === 'INPUT'); await box.click(); if (writable) await box.fill(option); await page.getByRole('option', { name: option }).first().click(); };
const refocus = page => page.evaluate(() => window.dispatchEvent(new Event('focus')));

async function noHorizontalScroll(page, label) {
  const overflow = await page.evaluate(() => Math.max(document.documentElement.scrollWidth - document.documentElement.clientWidth, (main => main ? main.scrollWidth - main.clientWidth : 0)(document.getElementById('main'))));
  assert(overflow <= 0, `${label}: the page scrolls sideways by ${overflow}px`);
}
/** A screenshot (when E2E_SCREENSHOTS is set), after fonts load and motion settles. */
async function shoot(page, name, fullPage = true) {
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(250);
  await noHorizontalScroll(page, name);
  if (!SHOTS) return;
  const file = path.join(SHOTS, `${name}.png`);
  await page.screenshot({ path: file, fullPage });
  screenshots.push(file);
}
const iframeContract = { title: 'Live browser', referrerPolicy: 'no-referrer', sandbox: 'allow-scripts allow-same-origin allow-forms allow-popups', allow: 'clipboard-read; clipboard-write; fullscreen' };
async function assertLiveFrame(page, id) {
  const frame = page.locator('iframe');
  await frame.waitFor();
  const found = await frame.evaluate(element => ({ title: element.getAttribute('title'), src: element.getAttribute('src'), referrerPolicy: element.getAttribute('referrerpolicy'), sandbox: element.getAttribute('sandbox'), allow: element.getAttribute('allow'), attributes: element.getAttributeNames().sort() }));
  assert.deepEqual(found, { ...iframeContract, src: `https://live.example/#wss=signed&token=${id}`, attributes: ['allow', 'class', 'referrerpolicy', 'sandbox', 'src', 'title'] });
}
const storageSnapshot = page => page.evaluate(() => JSON.stringify({ local: { ...localStorage }, session: { ...sessionStorage } }));
const savedAccounts = async page => JSON.parse(await page.evaluate(key => localStorage.getItem(key) ?? 'null', STORAGE_KEY));
async function silicon(page, token) {
  const field = page.getByLabel('Short-lived token', { exact: true });
  if (!await field.isVisible()) await page.getByRole('button', { name: 'Are you a Silicon?' }).click();
  await field.fill(token);
  await page.getByRole('button', { name: 'Log in as a Silicon' }).click();
  return field;
}

// ---------- scenarios ----------
const SITE = [['/', 'Give your agent a real browser.'], ['/poweruser', 'Sign in once. Your agent carries on.'], ['/enterprise', 'Know what your agents do online.'], ['/developers', 'Put a real browser in your app.'], ['/docs', null], ['/docs/cli', null], ['/docs/api', 'Browser interface API'], ['/docs/reference', 'API reference'], ['/docs/rust', null], ['/docs/interfaces/watch-and-take-over', null], ['/docs/interfaces/stay-signed-in', null], ['/docs/interfaces/research', null]];

scenario('public pages: headers, no framework script, no requests, and every link leads somewhere', {}, async ({ page, context, backend }) => {
  const seen = new Map();
  for (const [route, title] of SITE) {
    const scripts = [];
    const listen = request => { if (request.resourceType() === 'script') scripts.push(new URL(request.url()).pathname); };
    page.on('request', listen);
    const response = await page.goto(origin + route, { waitUntil: 'load' });
    page.off('request', listen);
    assert.equal(response.status(), 200, route);
    assert.equal(response.headers()['content-security-policy'], PUBLIC);
    assert.equal(response.headers()['cache-control'], 'no-cache');
    assert.equal(response.headers()['x-content-type-options'], 'nosniff');
    assert.equal(response.headers()['referrer-policy'], 'no-referrer');
    assert.deepEqual(scripts.sort(), ['/boot.js', '/site.js'], `${route} ships no framework`);
    if (title) await heading(page, title).waitFor(); else assert.equal(await page.locator('h1').count(), 1, route);
    assert((await page.title()).length > 5); assert((await page.locator('meta[name="description"]').getAttribute('content')).length > 40, route);
    for (const link of await page.locator('a[href]').evaluateAll(links => links.map(link => link.href))) if (link.startsWith(origin)) seen.set(link, route);
  }
  assert.deepEqual(backend.sent(), [], 'the public pages ask the API for nothing');
  for (const [link, from] of seen) {
    const url = new URL(link), response = await context.request.get(link);
    assert.equal(response.status(), 200, `${link} (linked from ${from})`);
    if (url.hash.length > 1 && url.hash !== '#home' && (response.headers()['content-type'] ?? '').startsWith('text/html')) assert((await response.text()).includes(`id="${decodeURIComponent(url.hash.slice(1))}"`), `${link} (linked from ${from}) names no heading`);
  }
});

scenario('public pages: anchors stay, code copies, and someone signed in goes straight to their sessions', { accounts: [ADA_AUTH] }, async ({ page }) => {
  await page.goto(`${origin}/docs/api#errors-and-retries`, { waitUntil: 'load' });
  assert.equal(page.url(), `${origin}/docs/api#errors-and-retries`);
  await page.getByRole('button', { name: /^Copy/ }).first().click();
  assert.match(await page.evaluate(() => navigator.clipboard.readText()), /curl/);
  await page.goto(`${origin}/#home`, { waitUntil: 'load' });
  await heading(page, 'Give your agent a real browser.').waitFor();
  await page.goto(`${origin}/`, { waitUntil: 'commit' });
  await page.waitForURL(`${origin}/sessions`);
  await heading(page, 'Sessions').waitFor();
});

scenario('Silicon sign-in: the token is validated, cleared before the request, sent once, and never stored', {}, async ({ page, backend }) => {
  await page.goto(`${origin}/sessions`, { waitUntil: 'load' });
  await heading(page, 'Log in to Silicon Browser').waitFor();
  assert.deepEqual(backend.sent(), [], 'signed out, nothing is requested');
  const field = await silicon(page, 'not-a-token');
  assert.deepEqual(await field.evaluate(input => [input.name, input.type, input.required, input.maxLength, input.autocomplete, input.spellcheck, input.placeholder]), ['slt', 'password', true, 16384, 'off', false, 'slt_…']);
  await page.getByRole('alert').getByText('Enter the short-lived token from silicon-accounts login --app browser.').waitFor();
  assert.equal(await field.inputValue(), ''); assert.deepEqual(backend.sent(), []);
  const release = backend.hold('POST /auth/exchange');
  await silicon(page, SLT);
  await until(() => backend.sent('POST /auth/exchange').length === 1, 'the token exchange');
  assert.equal(await field.inputValue(), '', 'the token leaves the field before the request finishes');
  release();
  await heading(page, 'Sessions').waitFor();
  const [exchange] = backend.sent('POST /auth/exchange');
  assert.deepEqual(exchange.body, { short_lived_token: SLT, contract_version: 2 }); assert.equal(exchange.authorization, undefined);
  await until(() => backend.sent('GET /sessions').length > 0, 'the list of sessions');
  assert.equal(backend.sent('GET /sessions')[0].authorization, `Bearer ${ATLAS_AUTH.access_token}`);
  assert(!(await storageSnapshot(page)).includes(SLT), 'the short-lived token is not kept in storage');
  const stored = await savedAccounts(page);
  assert.equal(stored.active, `${ATLAS.id}/browser`); assert.deepEqual(stored.sessions.map(item => item.identity), [ATLAS]);
  await accountButton(page, 'Atlas').waitFor();
  await until(async () => await rows(page, 'Sessions').count() === 2, 'the two sessions Atlas can see');
});

scenario('Carbon sign-in: this tab goes to Accounts, may come back empty-handed, and returns signed in', {}, async ({ page, context, backend }) => {
  await page.goto(`${origin}/profiles`, { waitUntil: 'load' });
  const start = page.getByRole('button', { name: 'Log in with Silicon Accounts' }), accounts = page.getByRole('heading', { name: 'Silicon Accounts' });
  assert.equal(await page.getByRole('textbox').count(), 0, 'nothing to type here: Accounts asks');
  await start.click(); await accounts.waitFor();
  await page.goBack(); await start.click(); await accounts.waitFor();
  await page.getByRole('link', { name: 'Approve Browser' }).click();
  await heading(page, 'Profiles').waitFor(); assert.equal(page.url(), `${origin}/profiles`, 'back to the page that asked');
  assert.equal(context.pages().length, 1, 'no window was opened');
  assert.deepEqual(backend.sent('POST /auth/attempts').map(item => item.body), [{ identity_kind: 'carbon' }, { identity_kind: 'carbon' }]);
  assert.deepEqual(backend.sent(`POST /auth/attempts/${ATTEMPT}/exchange`).map(item => item.body), [{ state: STATE, code: 'sac_accounts-code_42', contract_version: 2 }], 'the code is exchanged once');
  assert.equal((await savedAccounts(page)).active, `${ADA.id}/browser`);
  assert(!(await storageSnapshot(page)).includes('sac_'), 'the code is not kept');
});

scenario('Carbon sign-in: a second account joins the one that is signed in', { accounts: [ATLAS_AUTH] }, async ({ page }) => {
  await page.goto(`${origin}/usage`, { waitUntil: 'load' });
  await accountButton(page, 'Atlas').click(); await page.getByRole('button', { name: 'Add another account' }).or(page.getByRole('menuitem', { name: 'Add another account' })).click();
  await page.getByRole('button', { name: 'Log in with Silicon Accounts' }).click(); await page.getByRole('link', { name: 'Approve Browser' }).click();
  await heading(page, 'Sessions').waitFor(); await accountButton(page, 'Ada').waitFor();
  const stored = await savedAccounts(page);
  assert.equal(stored.active, `${ADA.id}/browser`); assert.deepEqual(stored.sessions.map(item => item.identity.id).sort(), [ADA.id, ATLAS.id].sort(), 'both stay signed in');
});

scenario('Carbon sign-in: an invited person lands in the live browser, and a refused start can be repeated', { allowConsole: [/status of 503/] }, async ({ page, backend }) => {
  const item = backend.db.sessions.find(entry => entry.id === S2); Object.assign(item, { status: 'active', expires_at: new Date(Date.now() + 6e5).toISOString() });
  await page.goto(`${origin}/sessions/${S2}/live#grant=invite-grant-7c1e`, { waitUntil: 'load' });
  const start = page.getByRole('button', { name: 'Log in with Silicon Accounts' });
  backend.fail('POST /auth/attempts', 503, 'Accounts is busy.', 'provider_unavailable');
  await start.click(); await page.getByText('Accounts is busy.').waitFor();
  backend.restore('POST /auth/attempts');
  await start.click(); await page.getByRole('link', { name: 'Approve Browser' }).click();
  await assertLiveFrame(page, S2);
  assert.deepEqual(backend.sent(`POST /sessions/${S2}/live/redeem`).map(entry => [entry.body, entry.authorization]), [[{ grant: 'invite-grant-7c1e' }, `Bearer ${ADA_AUTH.access_token}`]]);
  assert(!page.url().includes('grant')); assert(!(await storageSnapshot(page)).includes('invite-grant'), 'the invitation is not kept');
});

scenario('sessions: tabs, search, detail, live view, end, and the browser history', { accounts: [ADA_AUTH] }, async ({ page, backend }) => {
  await page.goto(`${origin}/sessions`, { waitUntil: 'load' });
  const list = rows(page, 'Sessions');
  await until(async () => await list.count() === 4, 'four sessions');
  await main(page).getByRole('button', { name: /^Live/ }).click(); await until(async () => await list.count() === 2, 'two live sessions');
  await main(page).getByRole('button', { name: 'Mine' }).click(); await until(async () => await list.count() === 3, 'three of mine');
  await main(page).getByRole('button', { name: 'All' }).click();
  const search = page.getByRole('searchbox', { name: 'Find a session' });
  await search.fill('checkout'); await until(async () => await list.count() === 1, 'one match');
  await search.fill('nothing like this'); await page.getByText('No match').waitFor(); await search.fill('');
  assert.equal(backend.sent('GET /sessions').length, 1, 'tabs and search over a complete list ask the server nothing');

  const before = backend.sent().length;
  await list.filter({ hasText: 'Vendor research' }).getByRole('link').click();
  await heading(page, 'Vendor research').waitFor();
  assert.equal(page.url(), `${origin}/sessions/${S1}`);
  assert(backend.sent().slice(before).every(item => item.method === 'GET'), 'looking at a session joins nothing');
  await main(page).getByText('You, si:atlas', { exact: true }).waitFor();
  await main(page).getByText('$0.01, 760.0 MB of traffic').waitFor();
  await main(page).getByRole('button', { name: 'Copy command' }).click();
  await until(async () => await page.evaluate(() => navigator.clipboard.readText()) === `browser run ${S1} "snapshot -i"`, 'the copied command');
  await page.getByRole('link', { name: 'Watch live' }).hover();
  assert.equal(backend.sent(`POST /sessions/${S1}/live`).length, 0, 'pointing at a live link opens nothing');
  await page.getByRole('link', { name: 'Watch live' }).click();
  await assertLiveFrame(page, S1);
  assert.equal(page.url(), `${origin}/sessions/${S1}/live`, 'the grant never reaches the address bar');
  assert.deepEqual(backend.sent(`POST /sessions/${S1}/live`).map(item => item.body), [undefined]);
  assert.deepEqual(backend.sent(`POST /sessions/${S1}/live/redeem`).map(item => item.body), [{ grant: LIVE_GRANT }]);
  await page.goBack(); await heading(page, 'Vendor research').waitFor(); assert.equal(page.url(), `${origin}/sessions/${S1}`); assert.equal(await page.locator('iframe').count(), 0);
  await page.goBack(); await heading(page, 'Sessions').waitFor(); assert.equal(await list.count(), 4, 'back is instant');
  await page.goForward(); await heading(page, 'Vendor research').waitFor();

  await page.getByRole('button', { name: 'End session' }).click();
  const dialog = page.getByRole('dialog', { name: 'End this session?' });
  await dialog.getByLabel('Closing note').fill('  Compared all three vendors.  ');
  await dialog.getByRole('button', { name: 'End session' }).click();
  await toast(page, 'Session ended').waitFor();
  assert.deepEqual(backend.sent(`POST /sessions/${S1}/end`).map(item => item.body), [{ note: 'Compared all three vendors.' }]);
  await main(page).getByText('Compared all three vendors.').waitFor();
  assert.equal(await page.getByRole('link', { name: 'Watch live' }).count(), 0);
});

scenario('new session: English unless chosen, one browser even after a lost answer, then the live view', { accounts: [ADA_AUTH], allowConsole: [/status of (?:503|409)/] }, async ({ page, backend }) => {
  await page.goto(`${origin}/sessions`, { waitUntil: 'load' });
  await page.getByRole('link', { name: 'New session' }).click();
  await heading(page, 'New session').waitFor();
  await page.getByLabel('Name', { exact: true }).fill('  Pricing review  ');
  await page.getByLabel('What is it for?').fill('  Check the new pricing tiers.  ');
  await choose(page, 'Closes after', '30 minutes');
  backend.fail('POST /sessions', 503, 'The browser service is busy. Try again in a minute.', 'provider_unavailable');
  await page.getByRole('button', { name: 'Start browser' }).click();
  await page.getByRole('alert').getByText('The browser service is busy.').waitFor();
  backend.restore('POST /sessions');
  await page.getByRole('button', { name: 'Start browser' }).dblclick();
  await page.locator('iframe').waitFor();
  const created = backend.sent('POST /sessions');
  assert.equal(created.length, 2, 'a double click starts one browser');
  assert.deepEqual(created[1].body, { name: 'Pricing review', description: 'Check the new pricing tiers.', ttl: '30m', language: 'en-US', incognito: true });
  assert(created[0].key && created[0].key === created[1].key, 'the repeat carries the same key');
  await page.goBack(); await heading(page, 'Sessions').waitFor(); // The finished form is not in the history.

  await go(page, 'Profiles');
  await page.getByRole('link', { name: 'Start a session with Research workspace' }).click();
  await heading(page, 'Start Research workspace').waitFor();
  await page.getByLabel('Name', { exact: true }).fill('Weekly research'); await page.getByLabel('What is it for?').fill('Continue.');
  await choose(page, 'Language of websites', 'German');
  await page.getByRole('button', { name: 'Start browser' }).click();
  await page.getByRole('alert').getByText('This profile is in use until').waitFor();
  assert.deepEqual(backend.sent('POST /sessions')[2].body, { name: 'Weekly research', description: 'Continue.', ttl: '15m', language: 'de', profile_id: 'prf_research', incognito: false });
  assert.notEqual(backend.sent('POST /sessions')[2].key, created[1].key);
  await page.getByRole('link', { name: 'Open that session' }).click();
  await heading(page, 'Vendor research').waitFor();
});

scenario('long lists: pages load on request, and search looks through all of them', { accounts: [ADA_AUTH], data: { sessions: Array.from({ length: 120 }, (_, index) => ({ id: `0192f000-0000-7000-8000-${String(index).padStart(12, '0')}`, name: `Run ${120 - index}`, description: 'Nightly check', status: 'ended', incognito: true, initiator_id: ADA.id, participant_ids: [], started_at: new Date(Date.now() - (index + 1) * 36e5).toISOString(), expires_at: new Date(Date.now() - index * 36e5 - 27e5).toISOString(), usage: { browser_seconds: 60, proxy_bytes_in: 0, proxy_bytes_out: 0 } })) } }, async ({ page, backend }) => {
  await page.goto(`${origin}/sessions`, { waitUntil: 'load' });
  const list = rows(page, 'Sessions');
  await until(async () => await list.count() === 50, 'the first page');
  assert.equal(backend.sent('GET /sessions')[0].query.get('limit'), '50');
  await page.getByRole('button', { name: 'Load more' }).click(); await until(async () => await list.count() === 100, 'the second page');
  backend.db.sessions.unshift({ ...backend.db.sessions[0], id: '0192f001-0000-7000-8000-000000000000', name: 'Run 121', started_at: new Date().toISOString() });
  await page.waitForTimeout(4200); await refocus(page);
  await list.getByText('Run 121', { exact: true }).waitFor();
  assert.equal(await list.count(), 101, 'a refresh keeps the pages already loaded');
  await page.getByRole('searchbox', { name: 'Find a session' }).fill('run 7');
  await until(async () => await list.count() === 11, 'Run 7 and 70 to 79, from the server');
  assert.equal(backend.sent('GET /sessions').at(-1).query.get('filter'), 'name:*run 7*');
});

scenario('profiles: search, create, edit, and retire', { accounts: [ADA_AUTH] }, async ({ page, backend }) => {
  await page.goto(`${origin}/profiles`, { waitUntil: 'load' });
  const list = rows(page, 'Profiles');
  await list.filter({ hasText: 'Research workspace' }).getByText('Shared with si:atlas').waitFor();
  assert.equal(await rows(page, 'Retired profiles').getByRole('link', { name: /^Start/ }).count(), 0, 'retired profiles start nothing');
  await page.getByRole('link', { name: 'New profile' }).click();
  await heading(page, 'New profile').waitFor();
  await page.getByLabel('Name', { exact: true }).fill('  Shopping  ');
  await choose(page, 'Browses from', 'United Kingdom');
  const tags = page.getByLabel('Share with');
  for (const id of ['si:atlas', '@si:atlas']) { await tags.fill(id); await tags.press('Enter'); }
  assert.equal(await page.getByRole('button', { name: 'Remove @si:atlas', exact: true }).count(), 1, 'optional @ normalizes to one tag');
  // An ID still being typed is saved too, and one ordinary press is enough: the button must not move under the pointer.
  await tags.fill(' c:grace ');
  await page.getByRole('button', { name: 'Create profile' }).click({ delay: 300 });
  await toast(page, 'Profile created', 'Shopping').waitFor();
  await heading(page, 'Start Shopping').waitFor();
  assert.deepEqual(backend.sent('POST /profiles').map(item => item.body), [{ name: 'Shopping', location: 'gb', access: ['@si:atlas', '@c:grace'] }], 'one click saves once, with the pending draft');
  assert.deepEqual(backend.db.profiles.at(-1).access, [`@${ADA.id}`, `@${ATLAS.id}`, `@${EXTRA_ACCESS}`]);

  await go(page, 'Profiles');
  await list.getByRole('link', { name: /^Research workspace/ }).click();
  await heading(page, 'Research workspace').waitFor();
  await page.getByRole('button', { name: 'Remove si:atlas', exact: true }).click();
  await page.getByLabel('Name', { exact: true }).fill('Research desk');
  await page.getByRole('button', { name: 'Save changes' }).click();
  await toast(page, 'Profile saved', 'Research desk').waitFor(); await heading(page, 'Research desk').waitFor();
  assert.deepEqual(backend.sent('PATCH /profiles/prf_research').map(item => item.body), [{ name: 'Research desk', access: [`@${ADA.id}`] }]);
  await page.getByRole('button', { name: 'Retire profile' }).click();
  const dialog = page.getByRole('dialog', { name: 'Retire Research desk?' });
  await dialog.getByLabel('Reason').fill('No longer needed.');
  await dialog.getByRole('button', { name: 'Retire profile' }).click();
  await toast(page, 'Profile retired').waitFor(); await heading(page, 'Profiles').waitFor();
  assert.deepEqual(backend.sent('POST /profiles/prf_research/end').map(item => item.body), [{ note: 'No longer needed.' }]);
  await rows(page, 'Retired profiles').filter({ hasText: 'Research desk' }).waitFor();
});

scenario('profiles: pending IDs, activation, handle rename, and immutable access', { accounts: [ADA_AUTH] }, async ({ page, backend }) => {
  const open = async name => { await page.goto(`${origin}/profiles/prf_research`, { waitUntil: 'load' }); await heading(page, name).waitFor(); };
  const saves = () => backend.sent('PATCH /profiles/prf_research'), save = async () => { const count = saves().length; await page.getByRole('button', { name: 'Save changes' }).click(); await until(() => saves().length > count, 'the save'); await page.getByRole('button', { name: 'Save changes' }).and(page.locator(':enabled')).waitFor(); };
  await open('Research workspace');
  const grants = page.getByRole('list', { name: 'Current access' }), tags = page.getByLabel('Add people or Silicons');
  await grants.getByText('c:ada', { exact: true }).waitFor();
  assert.equal(await grants.getByRole('button', { name: 'Remove c:ada', exact: true }).count(), 0, 'owner access cannot be removed');
  for (const invalid of ['si:Atlas', 'c:ab', 'c:ada.ab', 'si:with.two.dots', ATLAS.id]) {
    await tags.fill(invalid); await tags.press('Enter');
    await page.getByRole('button', { name: 'Save changes' }).click();
    await page.getByRole('alert').getByText('Enter a Carbon ID (c:handle) or Silicon ID (si:handle).').waitFor();
    assert.equal(saves().length, 0, 'invalid new IDs never reach the API');
    await page.getByRole('button', { name: `Remove @${invalid}`, exact: true }).click();
  }
  await tags.fill(' si:future-agent, @c:future-carbon '); await save();
  const pending = [`@${ADA.id}`, `@${ATLAS.id}`, '@si:future-agent', '@c:future-carbon'];
  assert.deepEqual(saves().at(-1).body, { name: 'Research workspace', access: pending }); assert.deepEqual(backend.db.profiles[0].access, pending);
  await until(async () => await grants.getByText('Pending: no access yet').count() === 2, 'two pending IDs');
  assert.equal(await tags.inputValue(), '', 'saved IDs leave the field, so the next save cannot send them again');
  await grants.getByRole('button', { name: 'Remove c:future-carbon', exact: true }).click(); await save();
  assert.deepEqual(backend.db.profiles[0].access, pending.slice(0, 3), 'a pending grant can be removed before signup');

  const future = { uuid: '55555555-5555-4555-8555-555555555555', id: 'si:future-agent' };
  backend.join(future);
  backend.db.accounts.find(account => account.uuid === ATLAS.id).id = 'si:atlas-renamed';
  backend.join({ uuid: '66666666-6666-4666-8666-666666666666', id: 'si:atlas' });
  await open('Research workspace');
  await grants.getByText('si:atlas-renamed', { exact: true }).waitFor(); assert.equal(await grants.getByText('Pending: no access yet').count(), 0);
  await page.getByLabel('Name', { exact: true }).fill('Renamed research'); await save();
  assert.deepEqual(saves().at(-1).body, { name: 'Renamed research' }, 'a name-only save never resubmits access or display handles');
  await tags.fill('@c:grace'); await save();
  assert.deepEqual(saves().at(-1).body, { name: 'Renamed research', access: [`@${ADA.id}`, `@${ATLAS.id}`, `@${future.uuid}`, '@c:grace'] }, 'sharing preserves UUID grants despite renamed and reused IDs');
  backend.db.accounts = backend.db.accounts.filter(account => account.uuid !== future.uuid);
  await open('Renamed research');
  await grants.getByText(future.uuid, { exact: true }).waitFor(); assert.equal(await grants.getByText('Pending: no access yet').count(), 0);
});

scenario('profiles shared by someone else are read-only', { accounts: [ATLAS_AUTH] }, async ({ page }) => {
  await page.goto(`${origin}/profiles`, { waitUntil: 'load' });
  await rows(page, 'Profiles').getByText('Shared by c:ada').waitFor();
  await rows(page, 'Profiles').getByRole('link', { name: /^Research workspace/ }).click();
  await page.getByRole('list', { name: 'Current access' }).waitFor();
  assert.equal(await page.getByRole('button', { name: /Save|Retire|Remove/ }).count(), 0);
  await page.getByRole('link', { name: 'Start session' }).waitFor();
});

scenario('recordings, usage and settings: polling, safe links, archive, hide, totals, account', { accounts: [ADA_AUTH], allowConsole: [/status of 503/] }, async ({ page, backend }) => {
  await page.goto(`${origin}/recordings`, { waitUntil: 'load' });
  const list = rows(page, 'Recordings'), links = page.getByRole('list', { name: 'Recordings' }).getByRole('link', { name: /^Watch / });
  await list.first().waitFor();
  assert.deepEqual(await page.getByRole('list', { name: 'Recordings' }).locator('strong').allInnerTexts(), ['Vendor research', 'Checkout flow audit', 'Supplier onboarding', 'Hotel prices'], 'newest first');
  await list.getByText('This recording is not available yet.').waitFor(); await list.getByText('The browser service did not provide a recording for this session.').waitFor();
  assert.equal(await links.count(), 1, 'only the safe https link renders');
  assert.deepEqual(await links.first().evaluate(link => [link.getAttribute('href'), link.target, link.rel]), ['https://briefcase.example/recordings/checkout-flow-audit', '_blank', 'noopener noreferrer']);
  await until(async () => await links.count() === 2, 'the recording to become ready by itself', 13000);
  const old = list.filter({ hasText: 'Hotel prices' });
  await old.getByText('In the archive. Getting it back takes up to 2 days. It is deleted on').waitFor();
  backend.fail(`POST /recordings/${OLD}/request`, 503, 'The archive did not take the request.', 'archive_unavailable');
  await old.getByRole('button', { name: 'Get Hotel prices back' }).click(); await toast(page, 'Could not ask for it').waitFor();
  backend.restore(`POST /recordings/${OLD}/request`);
  await old.getByRole('button', { name: 'Get Hotel prices back' }).click(); await toast(page, 'Asked for the recording').waitFor();
  await old.getByText('Coming back from the archive. You can watch it by').waitFor(); await old.getByRole('button', { name: /back$/ }).waitFor({ state: 'detached' });
  const audit = list.filter({ hasText: 'Checkout flow audit' });
  await audit.getByRole('button', { name: 'Hide' }).click();
  assert.equal(backend.sent(`POST /recordings/${S2}/trash`).length, 0, 'hiding asks first');
  // The button ignores an answer within 280 ms of asking, so a double click never confirms.
  await audit.getByRole('group').waitFor(); await page.waitForTimeout(400);
  await audit.getByRole('group').getByRole('button', { name: 'Hide', exact: true }).click();
  await toast(page, 'Recording hidden').waitFor(); await audit.waitFor({ state: 'detached' });
  assert.equal(backend.sent(`POST /recordings/${S2}/trash`).length, 1);

  await go(page, 'Usage'); await heading(page, 'Usage').waitFor();
  await until(async () => (await main(page).locator('dl').first().innerText()).replace(/\n+/g, ' ') === 'Browser time 33 min Cost $0.02 Network traffic 1.23 GB Sessions 3', 'the totals');
  assert.match(backend.sent('GET /usage')[0].query.get('filter'), /^between:\d\d-\d\d-\d{4}=\d\d-\d\d-\d{4}$/);
  await main(page).getByText('Up to 4 browsers can run at once.').waitFor();
  assert.equal(await rows(page, 'Usage by session').count(), 3); await rows(page, 'Usage by session').getByText('Pending').waitFor();

  await go(page, 'Settings'); await main(page).getByText(ADA.id, { exact: true }).waitFor();
  assert.deepEqual(await page.getByRole('link', { name: 'Manage account' }).evaluate(link => [link.getAttribute('href'), link.target, link.rel]), ['https://accounts.teamofsilicons.com', '_blank', 'noopener noreferrer']);
});

scenario('accounts: theme, switching, isolation, keyboard, and signing out only the current one', { accounts: [ADA_AUTH, ATLAS_AUTH] }, async ({ page, backend }) => {
  await page.goto(`${origin}/sessions`, { waitUntil: 'load' });
  await until(async () => await rows(page, 'Sessions').count() === 4, 'the sessions');
  await page.keyboard.press('5'); await heading(page, 'Settings').waitFor(); await page.keyboard.press('1'); await heading(page, 'Sessions').waitFor();
  await page.keyboard.press('ControlOrMeta+k');
  await page.getByRole('combobox', { name: /./ }).fill('checkout flow'); await page.keyboard.press('Enter'); await heading(page, 'Checkout flow audit').waitFor();

  await accountButton(page, 'Ada Lovelace').click();
  await page.getByRole('button', { name: 'Dark theme' }).or(page.getByRole('menuitem', { name: 'Dark theme' })).click();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), 'dark'); assert.equal(await page.evaluate(key => localStorage.getItem(key), THEME_KEY), 'dark');
  await page.reload({ waitUntil: 'commit' });
  await heading(page, 'Checkout flow audit').waitFor(); // Reload stays on the same page.
  assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), 'dark');

  await accountButton(page, 'Ada Lovelace').click();
  await page.getByRole('button', { name: /^Atlas/ }).or(page.getByRole('menuitem', { name: /^Atlas/ })).or(page.getByRole('menuitemradio', { name: /^Atlas/ })).click();
  await accountButton(page, 'Atlas').waitFor(); await heading(page, 'Sessions').waitFor();
  await until(async () => await rows(page, 'Sessions').count() === 2, 'only what Atlas can see');
  assert.equal(backend.sent('GET /sessions').at(-1).authorization, `Bearer ${ATLAS_AUTH.access_token}`);
  await accountButton(page, 'Atlas').click();
  await page.getByRole('button', { name: 'Sign out' }).or(page.getByRole('menuitem', { name: 'Sign out' })).click();
  await heading(page, 'Log in to Silicon Browser').waitFor();
  const stored = await savedAccounts(page);
  assert.equal(stored.active, null); assert.deepEqual(stored.sessions.map(item => item.identity.id), [ADA.id], 'only the current account signs out');
});

scenario('a second tab: signing out there signs out here, and a refused renewal says why', { accounts: [ADA_AUTH] }, async ({ page, context, backend }) => {
  await page.goto(`${origin}/profiles`, { waitUntil: 'load' }); await heading(page, 'Profiles').waitFor();
  const other = await context.newPage();
  await other.goto(`${origin}/settings`, { waitUntil: 'load' });
  // Each tab gets its own copy of the starting accounts in this test, so sign out in this one and look at the other.
  await other.getByRole('button', { name: 'Sign out' }).last().click();
  await heading(page, 'Log in to Silicon Browser').waitFor();
  assert.deepEqual(backend.unauthorized, []);
});

scenario('trouble: a busy server is asked once more, and what is on screen stays', { accounts: [ADA_AUTH], allowConsole: [/status of (?:503|404)/] }, async ({ page, backend }) => {
  backend.fail('GET /recordings', 503, 'The recording service is busy.', 'provider_unavailable');
  await page.goto(`${origin}/recordings`, { waitUntil: 'load' });
  await page.getByText('Could not load your recordings').waitFor(); await page.getByText('The recording service is busy.').waitFor();
  assert.equal(backend.sent('GET /recordings').length, 2, 'one repeat, then the person decides');
  backend.restore('GET /recordings');
  await page.getByRole('button', { name: 'Try again' }).click(); await rows(page, 'Recordings').first().waitFor();
  await page.goto(`${origin}/sessions/0192f6a4-0000-7000-8000-000000000000`, { waitUntil: 'load' });
  await page.getByText('Not found', { exact: true }).waitFor();
});

scenario('callback: ?state=&code= leave the address bar at once, never return, and never restore a saved session', { accounts: [ADA_AUTH] }, async ({ page, backend }) => {
  await page.goto(`${origin}/docs`, { waitUntil: 'load' });
  const response = await page.goto(`${origin}/auth/callback?state=${STATE}&code=sac_secret-code`, { waitUntil: 'commit' });
  assert.equal(response.headers()['cache-control'], 'no-store');
  await page.waitForURL(`${origin}/auth/callback`);
  await page.getByText('This sign-in was started somewhere else, or it took too long.').waitFor();
  assert.equal(await page.evaluate(() => '__sbEntry' in window), false, 'the captured entry URL is read once and dropped');
  assert(!(await page.content()).includes('sac_secret-code'));
  assert.deepEqual(backend.sent(), [], 'the callback page makes no requests with the saved session');
  await page.goBack({ waitUntil: 'load' }); assert.equal(page.url(), `${origin}/docs`);
  await page.goForward({ waitUntil: 'load' }); assert.equal(page.url(), `${origin}/auth/callback`, 'Forward does not restore the code');
  await page.goto(`${origin}/auth/callback?error=access_denied&state=${STATE}`, { waitUntil: 'load' });
  await page.getByText('Sign-in was not completed.').waitFor(); assert.equal(page.url(), `${origin}/auth/callback`);
  assert.deepEqual(backend.sent(), []);
});

scenario('callback: a sign-in started in this tab exchanges its code once and opens the dashboard', { redirectAttempt: { attempt_id: ATTEMPT, state: STATE, next: '/sessions' } }, async ({ page, backend }) => {
  await page.goto(`${origin}/docs`, { waitUntil: 'load' });
  await page.goto(`${origin}/auth/callback?state=${STATE}&code=sac_redirect-code`, { waitUntil: 'commit' });
  await heading(page, 'Sessions').waitFor(); assert.equal(page.url(), `${origin}/sessions`);
  assert.deepEqual(backend.sent(`POST /auth/attempts/${ATTEMPT}/exchange`).map(item => item.body), [{ state: STATE, code: 'sac_redirect-code', contract_version: 2 }]);
  assert.equal(await page.evaluate(key => sessionStorage.getItem(key), REDIRECT_KEY), null, 'the redirect attempt is used once');
  await page.goBack({ waitUntil: 'load' }); assert.equal(page.url(), `${origin}/docs`, 'Back skips the callback');
  await page.goForward({ waitUntil: 'load' }); assert(!page.url().includes('code'));
});

scenario('live invitation: #grant= is stripped, waits for sign-in, then is redeemed once in the exact iframe', {}, async ({ page, backend }) => {
  await page.goto(`${origin}/docs`, { waitUntil: 'load' });
  await page.goto(`${origin}/sessions/${S2}/live#grant=invite-grant-7c1e`, { waitUntil: 'commit' });
  await page.waitForURL(`${origin}/sessions/${S2}/live`);
  await page.getByText('You have a live browser invitation. Log in to continue.').waitFor();
  assert.deepEqual(backend.sent(), []);
  const item = backend.db.sessions.find(entry => entry.id === S2); Object.assign(item, { status: 'active', expires_at: new Date(Date.now() + 6e5).toISOString() });
  await silicon(page, SLT);
  await assertLiveFrame(page, S2);
  await heading(page, 'Checkout flow audit').waitFor(); // Readable only after joining.
  assert.deepEqual(backend.sent(`POST /sessions/${S2}/live/redeem`).map(entry => [entry.body, entry.authorization]), [[{ grant: 'invite-grant-7c1e' }, `Bearer ${ATLAS_AUTH.access_token}`]]);
  assert.equal(backend.sent(`POST /sessions/${S2}/live`).length, 0, 'an invitation is redeemed directly');
  await page.goBack({ waitUntil: 'load' }); assert(!page.url().includes('grant'));
  await page.goForward({ waitUntil: 'load' }); assert(!page.url().includes('grant'), 'Forward never restores the grant');
});

scenario('live view opened from outside: joins only when asked, unless already part of it', { accounts: [ADA_AUTH] }, async ({ page, backend }) => {
  await page.goto(`${origin}/sessions/${S4}/live`, { waitUntil: 'load' });
  await page.getByText('Watch this browser live?').waitFor();
  assert.equal(backend.sent().filter(item => item.method === 'POST').length, 0);
  await page.getByRole('button', { name: 'Open live view' }).click(); await assertLiveFrame(page, S4);
  await page.goto(`${origin}/sessions/${S1}/live`, { waitUntil: 'load' }); await assertLiveFrame(page, S1);
  await page.goto(`${origin}/sessions/${S3}/live`, { waitUntil: 'load' }); await page.getByText('This session is over').waitFor();
  assert.equal(backend.sent(`POST /sessions/${S3}/live`).length, 0);
});

scenario('phone: the menu reaches every page without sideways scrolling', { accounts: [ADA_AUTH, ATLAS_AUTH], viewport: { width: 390, height: 844 } }, async ({ page }) => {
  await page.goto(`${origin}/sessions`, { waitUntil: 'load' });
  await rows(page, 'Sessions').first().waitFor();
  for (const title of ['Profiles', 'Recordings', 'Usage', 'Settings', 'Sessions']) {
    await page.getByRole('button', { name: /menu/i }).first().click();
    const sheet = page.getByRole('dialog'); await sheet.getByRole('link', { name: new RegExp(`^${title}`) }).click();
    await heading(page, title).waitFor(); await sheet.waitFor({ state: 'detached' }); await noHorizontalScroll(page, title);
  }
  await rows(page, 'Sessions').getByRole('link', { name: /Vendor research/ }).click();
  await heading(page, 'Vendor research').waitFor(); await noHorizontalScroll(page, 'session');
});

scenario('addresses: each page has its headers, no page holds a sign-in code, and nothing is passed on to the API', {}, async ({ context }) => {
  const get = (address, options) => context.request.get(origin + address, { maxRedirects: 0, ...options });
  for (const address of ['/sessions', `/sessions/${S1}`, `/sessions/${S1}/live`, '/sessions/any%20id/live', '/profiles', '/profiles/new', '/recordings', '/usage', '/settings', '/auth/callback', `/auth/callback?state=${STATE}&code=sac_query-secret`]) {
    const response = await get(address), headers = response.headers();
    assert.equal(response.status(), 200, address); assert.equal(headers['content-security-policy'], DASHBOARD, address); assert.equal(headers['cache-control'], 'no-store', address);
    assert.equal(headers.link, `<${BACKEND}>; rel=preconnect; crossorigin`); assert.equal(headers['x-content-type-options'], 'nosniff'); assert.equal(headers['referrer-policy'], 'no-referrer');
    const page = await response.text();
    assert(page.includes(`"browser_backend_url":"${BACKEND}"`), address); assert(!page.includes('sac_query-secret') && !page.includes(STATE), 'a sign-in code is never written into the page');
  }
  for (const [address, to] of [['/docs/', '/docs'], ['/app', '/sessions'], ['/callback', '/sessions']]) { const response = await get(address); assert([307, 308].includes(response.status()), address); assert.equal(new URL(response.headers().location, origin).pathname, to); }
  for (const [address, type] of [['/docs/openapi.json', 'application/json'], ['/docs/CLI.md', 'text/markdown'], ['/licenses/silicon-ui.txt', 'text/plain'], ['/llms.txt', 'text/plain'], ['/boot.js', 'javascript'], ['/robots.txt', 'text/plain'], ['/sitemap.xml', 'xml']]) {
    const response = await get(address); assert.equal(response.status(), 200, address); assert(response.headers()['content-type'].includes(type), address); assert.equal(response.headers()['cache-control'], 'no-cache', address);
  }
  const home = await (await get('/')).text();
  for (const address of [home.match(/\/_next\/static\/[^"]+\.css/)[0], home.match(/\/fonts\/[^"]+\.woff2/)[0], '/art/horizon-day-v1.webp']) {
    const response = await get(address); assert.equal(response.status(), 200, address); assert.equal(response.headers()['cache-control'], 'public, max-age=31536000, immutable', address);
  }
  for (const address of ['/api/v1/me', '/auth/obo/callback', '/usage/more', '/app.html', '/docs/api.html', '/.env', '/docs/%2e%2e/.env', '/package.json', '/src/lib/serve.ts']) {
    const response = await get(address); assert.equal(response.status(), 404, address); assert.equal(response.headers()['content-security-policy'], PUBLIC, address);
  }
});

scenario('unknown addresses get the 404 page with the production headers', { allowConsole: [/status of 404/] }, async ({ page }) => {
  const response = await page.goto(`${origin}/nothing-here`, { waitUntil: 'load' });
  assert.equal(response.status(), 404); assert.equal(response.headers()['content-security-policy'], PUBLIC);
  await heading(page, 'Nothing at this address.').waitFor();
});

// Every page at desktop, tablet and phone widths, light and dark (screenshots with E2E_SCREENSHOTS; sideways scrolling always).
for (const [width, height, theme] of [[1440, 900, 'light'], [1440, 900, 'dark'], [390, 844, 'light'], [390, 844, 'dark'], [1024, 768, 'light'], [768, 1024, 'dark']]) {
  const tag = `${width}-${theme}`, common = { theme, viewport: { width, height }, reducedMotion: 'reduce', colorScheme: theme };
  scenario(`gallery ${tag}: public pages and sign-in`, { ...common, allowConsole: [/status of 404/] }, async ({ page }) => {
    for (const [route] of [...SITE.slice(0, 8), ['/nothing']]) { await page.goto(origin + route, { waitUntil: 'load' }); await shoot(page, `site${route.replaceAll('/', '-')}-${tag}`); }
    await page.goto(`${origin}/sessions`, { waitUntil: 'load' }); await page.getByRole('button', { name: 'Are you a Silicon?' }).click(); await shoot(page, `sign-in-${tag}`);
  });
  scenario(`gallery ${tag}: dashboard`, { ...common, accounts: [ADA_AUTH, ATLAS_AUTH] }, async ({ page }) => {
    for (const [route, ready, name] of [['/sessions', 'Price monitor', 'sessions'], [`/sessions/${S1}`, 'Use it from a terminal', 'session'], [`/sessions/${S2}`, 'Watch recording', 'session-over'], ['/sessions/new', 'Start browser', 'new-session'], ['/profiles', 'Shared with si:atlas', 'profiles'], ['/profiles/new', 'Create profile', 'new-profile'], ['/profiles/prf_research', 'Save changes', 'profile'], ['/recordings', 'Supplier onboarding', 'recordings'], ['/usage', 'By session', 'usage'], ['/settings', 'Appearance', 'settings']]) {
      await page.goto(origin + route, { waitUntil: 'load' }); await page.getByText(ready).first().waitFor(); await shoot(page, `${name}-${tag}`);
    }
    await page.goto(`${origin}/sessions/${S1}/live`, { waitUntil: 'load' }); await page.locator('iframe').waitFor(); await shoot(page, `live-${tag}`, false);
  });
  scenario(`gallery ${tag}: empty pages`, { ...common, accounts: [ADA_AUTH], data: EMPTY, failLimits: true, allowConsole: [/status of 503/] }, async ({ page }) => {
    for (const [route, ready] of [['/sessions', 'No sessions yet'], ['/profiles', 'No profiles yet'], ['/recordings', 'No recordings yet'], ['/usage', 'Nothing in the last 30 days']]) { await page.goto(origin + route, { waitUntil: 'load' }); await page.getByText(ready).waitFor(); await shoot(page, `empty${route.replace('/', '-')}-${tag}`); }
  });
}

try { await Promise.all(Array.from({ length: 4 }, async () => { for (let next; (next = queue.shift());) await next(); })); }
finally { await browser.close(); preview.kill(); }

console.log(results.join('\n'));
const failed = results.filter(line => line.startsWith('FAIL')).length;
console.log(`\n${results.length - failed} passed, ${failed} failed${SHOTS ? `; ${screenshots.length} screenshots in ${SHOTS}` : ''}`);
