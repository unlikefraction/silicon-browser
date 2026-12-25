import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { runInNewContext } from 'node:vm';
import { backendOrigin } from '../backend-origin.mjs';

const CSP = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; connect-src https://backend.browser.teamofsilicons.com http://127.0.0.1:8091; img-src 'self' data:; frame-src https:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";
type HeaderBlock = { source: string; headers: { key: string; value: string }[] };
type Rewrite = { source: string; destination: string };
const readJson = async (relative: string) => JSON.parse(await readFile(new URL(relative, import.meta.url), 'utf8'));

test('build backend configuration rejects visitor-controlled or credential-bearing URLs', () => {
  assert.equal(backendOrigin(), 'https://backend.browser.teamofsilicons.com'); assert.equal(backendOrigin('http://127.0.0.1:8091/'), 'http://127.0.0.1:8091');
  for (const value of ['https://evil.example', 'https://a:b@backend.browser.teamofsilicons.com', 'http://backend.browser.teamofsilicons.com', 'https://backend.browser.teamofsilicons.com/api', 'https://backend.browser.teamofsilicons.com?backend=x', 'https://backend.browser.teamofsilicons.com#x']) assert.throws(() => backendOrigin(value));
});

test('Next.js builds a static export with no server routes, headers, or source maps', async () => {
  const { default: config } = await import('../next.config.mjs');
  assert.equal(config.output, 'export');
  assert.equal(config.trailingSlash, false);
  assert.equal(config.reactStrictMode, true);
  assert.equal(config.productionBrowserSourceMaps, false);
  assert.equal(config.poweredByHeader, false);
  assert.deepEqual(config.images, { unoptimized: true });
  for (const hook of ['rewrites', 'headers', 'redirects', 'middleware', 'basePath', 'assetPrefix']) assert.equal((config as Record<string, unknown>)[hook], undefined, hook);
  assert.equal(config.env?.SB_BACKEND_ORIGIN, backendOrigin(process.env.SB_PUBLIC_BACKEND_URL));
  const pkg = await readJson('../package.json');
  assert.match(pkg.scripts.build, /tsc --noEmit && .*next build --webpack && node publish-docs\.mjs && node scripts\/check-export\.mjs$/);
  assert.match(pkg.scripts.build, /NEXT_TELEMETRY_DISABLED=1/);
  for (const [name, version] of Object.entries({ ...pkg.dependencies, ...pkg.devDependencies })) assert.match(String(version), /^\d+\.\d+\.\d+$/, `${name} must be pinned exactly`);
  assert.equal(pkg.dependencies.next, '16.3.6');
});

test('vercel.json routes the dashboard and callback statically, never proxies APIs, and sends the strict policy', async () => {
  const config = await readJson('../vercel.json');
  const { packageManager } = await readJson('../package.json');
  // Vercel previews serve the exported folder as it is, like nginx.
  assert.equal(config.framework, null); assert.equal(config.outputDirectory, 'out');
  assert.equal(config.outputDirectory, undefined);
  assert.equal(config.buildCommand, `npx --yes ${packageManager} run build`);
  assert.equal(config.installCommand, `npx --yes ${packageManager} install --frozen-lockfile`);
  assert.deepEqual(config.rewrites.map((route: Rewrite) => [route.source, route.destination]).sort(), [
    ['/auth/callback', '/callback.html'], ...['/profiles', '/profiles/:path*', '/recordings', '/sessions', '/sessions/:path*', '/settings', '/usage'].map(source => [source, '/app.html']),
  ]);
  assert(!config.rewrites.some((route: Rewrite) => route.source.includes('/auth/obo/') || route.source.includes('api') || route.destination.includes('api')));
  assert.deepEqual(config.redirects, [{ source: '/docs/', destination: '/docs', permanent: true }], 'the released CLI links to /docs/');
  const block = (source: string) => Object.fromEntries((config.headers as HeaderBlock[]).find(item => item.source === source)!.headers.map(header => [header.key, header.value]));
  const headers = block('/(.*)');
  assert.equal(headers['Content-Security-Policy'], CSP);
  const directives = Object.fromEntries(CSP.split('; ').map(directive => { const [name, ...values] = directive.split(' '); return [name, values]; }));
  assert.deepEqual(directives['script-src'], ["'self'"]);
  assert.deepEqual(directives['style-src'], ["'self'", "'unsafe-inline'"]);
  assert(!headers['Content-Security-Policy'].includes('unsafe-eval'));
  assert.equal(headers['Cache-Control'], 'no-cache', 'pages are checked on every visit, so a release shows at once');
  for (const secret of ['/auth/(.*)', '/sessions/(.*)']) assert.deepEqual(block(secret), { 'Cache-Control': 'no-store' }, 'addresses that can carry one-use secrets are never kept');
  assert.equal(headers['X-Content-Type-Options'], 'nosniff');
  assert.equal(headers['Referrer-Policy'], 'no-referrer');
  assert.equal(headers['Cross-Origin-Opener-Policy'], undefined, 'COOP would cut window.opener and break popup sign-in');
  for (const versioned of ['/_next/static/(.*)', '/fonts/(.*)', '/art/(.*)']) assert.deepEqual(block(versioned), { 'Cache-Control': 'public, max-age=31536000, immutable' });
});

test('boot.js removes one-use secrets, keeps plain anchors, applies the theme, and sends a signed-in visitor to their sessions', async () => {
  const source = await readFile(new URL('../public/boot.js', import.meta.url), 'utf8');
  const run = (href: string, stored: string | null, prefersDark = false, storageThrows = false, saved: Record<string, string> = {}) => {
    const url = new URL(href);
    const calls: unknown[][] = [], replaced: string[] = [], keys = Object.keys(saved);
    const window: Record<string, unknown> = { matchMedia: () => ({ matches: prefersDark }) };
    const root = { attributes: {} as Record<string, string>, style: {}, setAttribute(name: string, value: string) { this.attributes[name] = value; } };
    const context = {
      window, location: { href: url.href, search: url.search, hash: url.hash, pathname: url.pathname, replace: (to: string) => replaced.push(to) }, history: { replaceState: (...args: unknown[]) => calls.push(args) },
      localStorage: { getItem: (key: string) => { if (storageThrows) throw new Error('blocked'); return key === 'silicon-browser:theme' ? stored : saved[key] ?? null; }, key: (index: number) => keys[index], length: keys.length },
      document: { documentElement: root }, Object,
    };
    runInNewContext(source, context);
    return { calls, window, replaced, theme: root.attributes['data-theme'], signedIn: 'data-signed-in' in root.attributes };
  };
  const callback = run('https://browser.teamofsilicons.com/auth/callback?state=s&code=sac_secret', 'dark');
  assert.deepEqual(callback.calls, [[null, '', '/auth/callback']]);
  assert.equal(callback.window.__sbEntry, 'https://browser.teamofsilicons.com/auth/callback?state=s&code=sac_secret');
  assert(!Object.keys(callback.window).includes('__sbEntry'), 'the captured entry URL is not enumerable');
  assert.equal(callback.theme, 'dark');
  const live = run('https://browser.teamofsilicons.com/sessions/s1/live#grant=secret', 'light', true);
  assert.deepEqual(live.calls, [[null, '', '/sessions/s1/live']]);
  assert.equal(live.theme, 'light');
  const plain = run('https://browser.teamofsilicons.com/', null, true);
  assert.deepEqual(plain.calls, []);
  assert.equal(plain.theme, 'dark');
  assert.equal(run('https://browser.teamofsilicons.com/', 'purple').theme, 'light');
  assert.equal(run('https://browser.teamofsilicons.com/', null, true, true).theme, 'dark');

  const site = 'https://browser.teamofsilicons.com';
  assert.deepEqual(run(`${site}/docs/api#errors-and-retries`, null).calls, [], 'an ordinary anchor stays');
  for (const address of ['/docs/api?code=sac_secret', '/#state=s&code=sac_secret', '/sessions/s1/live#secret', '/auth/callback#secret']) assert.deepEqual(run(site + address, null).calls, [[null, '', new URL(site + address).pathname]], address);
  const key = 'silicon-browser:session:v4:https://backend.browser.teamofsilicons.com', active = { [key]: JSON.stringify({ active: 'a/browser', sessions: [] }) };
  assert.deepEqual(run(`${site}/`, null, false, false, active).replaced, ['/sessions']);
  for (const address of ['/#home', '/developers', '/sessions']) { const page = run(site + address, null, false, false, active); assert.deepEqual(page.replaced, [], address); assert(page.signedIn); }
  for (const damaged of [{}, { [key]: 'not json' }, { [key]: JSON.stringify({ active: null, sessions: [] }) }]) { const page = run(`${site}/`, null, false, false, damaged as Record<string, string>); assert.deepEqual(page.replaced, []); assert(!page.signedIn); }
});

test('static preview serves pages, dashboard addresses, immutable assets, docs and licence, and nothing else', async t => {
  const { mkdtemp, mkdir, copyFile, writeFile, rm } = await import('node:fs/promises');
  const { tmpdir } = await import('node:os'); const path = await import('node:path'); const { spawn } = await import('node:child_process');
  const dir = await mkdtemp(path.join(tmpdir(), 'sb-next-preview-'));
  await copyFile(new URL('../dev.mjs', import.meta.url), path.join(dir, 'dev.mjs')); await copyFile(new URL('../vercel.json', import.meta.url), path.join(dir, 'vercel.json'));
  const files: Record<string, string> = {
    'out/index.html': '<main>Home</main>', 'out/app.html': '<main>Dashboard</main>', 'out/callback.html': '<main>Callback</main>', 'out/developers.html': '<main>Developers</main>', 'out/art/horizon-day-v1.webp': 'art', 'out/404.html': '<main>Missing</main>', 'out/boot.js': '// boot', 'out/mark.svg': '<svg/>',
    'out/_next/static/chunks/main-123.js': 'export {}', 'out/_next/static/css/app-123.css': 'body{}', 'out/_next/static/media/inter-latin.woff2': 'font',
    'out/docs.html': '<main>Documentation</main>', 'out/docs/api.html': '<main>API</main>', 'out/docs/CLI.md': '# CLI guide', 'out/docs/openapi.json': '{}', 'out/docs/operations/release.md': '# Release',
    'out/licenses/silicon-ui.txt': 'MIT', 'out/.env': 'SECRET=1', 'out/notes.map': '{}',
  };
  for (const [file, content] of Object.entries(files)) { await mkdir(path.dirname(path.join(dir, file)), { recursive: true }); await writeFile(path.join(dir, file), content); }
  const child = spawn(process.execPath, ['dev.mjs'], { cwd: dir, env: { ...process.env, SB_FRONTEND_PORT: '0' }, stdio: ['ignore', 'pipe', 'pipe'] });
  t.after(async () => { if (child.exitCode === null) { const closed = new Promise<void>(resolve => child.once('close', () => resolve())); child.kill(); await closed; } await rm(dir, { recursive: true, force: true }); });
  const origin = await new Promise<string>((resolve, reject) => { const timeout = setTimeout(() => reject(new Error('Preview did not start')), 5000); child.once('error', error => { clearTimeout(timeout); reject(error); }); child.stdout.once('data', chunk => { clearTimeout(timeout); const match = String(chunk).match(/http:\/\/127\.0\.0\.1:\d+/); match ? resolve(match[0]) : reject(new Error('Missing preview URL')); }); });
  const expectSecurityHeaders = (response: Response) => {
    assert.equal(response.headers.get('content-security-policy'), CSP);
    assert.equal(response.headers.get('referrer-policy'), 'no-referrer');
    assert.equal(response.headers.get('x-content-type-options'), 'nosniff');
  };
  for (const [route, body, cache] of [
    ['/', 'Home', 'no-cache'], ['/developers', 'Developers', 'no-cache'], ['/docs', 'Documentation', 'no-cache'], ['/docs/api', 'API', 'no-cache'],
    ['/auth/callback?state=n&code=sac_test', 'Callback', 'no-store'], ['/sessions/s1/live', 'Dashboard', 'no-store'], ['/sessions/any%20id/live#grant=x', 'Dashboard', 'no-store'], ['/sessions/new/p1', 'Dashboard', 'no-store'],
    ...['/sessions', '/profiles', '/profiles/p1', '/recordings', '/usage', '/settings'].map(route => [route, 'Dashboard', 'no-cache']),
  ]) {
    const response = await fetch(origin + route);
    assert.equal(response.status, 200, route); assert.equal(await response.text(), `<main>${body}</main>`, route);
    assert.equal(response.headers.get('content-type'), 'text/html; charset=utf-8'); assert.equal(response.headers.get('cache-control'), cache, route); expectSecurityHeaders(response);
  }
  for (const [route, type] of [['/_next/static/chunks/main-123.js', 'text/javascript; charset=utf-8'], ['/_next/static/css/app-123.css', 'text/css; charset=utf-8'], ['/_next/static/media/inter-latin.woff2', 'font/woff2'], ['/art/horizon-day-v1.webp', 'image/webp']] as const) {
    const response = await fetch(origin + route);
    assert.equal(response.status, 200, route); assert.equal(response.headers.get('cache-control'), 'public, max-age=31536000, immutable'); assert.equal(response.headers.get('content-type'), type); expectSecurityHeaders(response);
  }
  const moved = await fetch(origin + '/docs/', { redirect: 'manual' }); assert.equal(moved.status, 308); assert.equal(moved.headers.get('location'), '/docs'); expectSecurityHeaders(moved);
  const openapi = await fetch(origin + '/docs/openapi.json'); assert.equal(openapi.status, 200); assert.equal(openapi.headers.get('content-type'), 'application/json');
  for (const [route, body] of [['/docs/CLI.md', '# CLI guide'], ['/docs/operations/release.md', '# Release']]) {
    const guide = await fetch(origin + route); assert.equal(guide.status, 200); assert.equal(guide.headers.get('content-type'), 'text/markdown; charset=utf-8'); assert.equal(await guide.text(), body);
  }
  const licence = await fetch(origin + '/licenses/silicon-ui.txt'); assert.equal(licence.status, 200); assert.equal(licence.headers.get('content-type'), 'text/plain; charset=utf-8'); assert.equal(await licence.text(), 'MIT');
  const boot = await fetch(origin + '/boot.js'); assert.equal(boot.status, 200); assert.equal(boot.headers.get('cache-control'), 'no-cache');
  for (const route of ['/api/v1/me', '/auth/obo/callback', '/auth/callback/', '/sessions/s1/live/', '/app', '/callback', '/404', '/index', '/app.html', '/docs/api.html', '/art/missing.webp', '/.env', '/notes.map', '/art/%2e%2e/.env', '/docs/.env', '/docs/%2e%2e/.env', '/_next/static/%2e%2e/%2e%2e/.env', '/_next/static/.hidden', '/index.html', '/out/index.html']) {
    const response = await fetch(origin + route);
    assert.equal(response.status, 404, route); assert.equal(response.headers.get('cache-control'), 'no-store'); expectSecurityHeaders(response);
  }
  assert.equal((await fetch(origin + '/', { method: 'POST' })).status, 404);
});
