// Fails the build if a page made while building could break the production CSP (`script-src 'self'`), or published files are missing.
// Executable inline scripts, inline event handlers, and source maps are all rejected; only __NEXT_DATA__ (application/json) may be inline.
import { readFile, readdir, stat } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..'), pages = path.join(root, '.next/server/pages');
const failures = [], { BACKEND } = await import('../src/lib/endpoints.ts');

async function walk(directory) {
  const files = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) files.push(...await walk(full));
    else files.push(full);
  }
  return files;
}

// The dashboard and the sign-in page have no file: they carry settings, so they are made when asked for.
const published = ['boot.js', 'docs/CLI.md', 'docs/openapi.json', 'llms.txt', 'sitemap.xml', 'robots.txt', 'og.png', 'licenses/silicon-ui.txt'].map(name => `public/${name}`);
for (const required of ['index.html', '404.html', 'docs.html', 'docs/api.html'].map(name => `.next/server/pages/${name}`).concat(published)) {
  if (!(await stat(path.join(root, required)).catch(() => null))?.isFile()) failures.push(`missing ${required}`);
}
for (const live of ['app.html', 'callback.html']) if (await stat(path.join(pages, live)).catch(() => null)) failures.push(`${live} was made while building, so its addresses are built in`);

const attribute = (attributes, name) => attributes.match(new RegExp(`(?:^|\\s)${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i'))?.slice(1).find(value => value !== undefined);
const files = (await Promise.all([pages, path.join(root, '.next/static'), path.join(root, 'public')].map(directory => walk(directory).catch(() => [])))).flat().filter(file => !file.startsWith(pages) || file.endsWith('.html'));
// The files the dashboard and the sign-in page load.
const { pages: loads } = JSON.parse(await readFile(path.join(root, '.next/build-manifest.json'), 'utf8').catch(() => '{"pages":{}}'));
const dashboard = new Set(['/_app', '/app', '/callback'].flatMap(page => loads[page] ?? []).map(file => path.basename(file)));
if (!dashboard.size) failures.push('the build does not say which files the dashboard loads');
for (const file of files) {
  const relative = path.relative(root, file);
  if (file.endsWith('.map')) failures.push(`${relative}: source map`);
  if (file.endsWith('.js')) {
    const code = await readFile(file, 'utf8');
    if (/\/\/[#@]\s*sourceMappingURL=/.test(code)) failures.push(`${relative}: sourceMappingURL comment`);
    if (dashboard.has(path.basename(file)) && code.includes(BACKEND)) failures.push(`${relative}: the backend's address is built into the dashboard`);
  }
  if (!file.endsWith('.html')) continue;
  const html = await readFile(file, 'utf8');
  for (const [, attributes = '', body = ''] of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi)) {
    const src = attribute(attributes, 'src'), type = attribute(attributes, 'type');
    if (src !== undefined) { if (body.trim()) failures.push(`${relative}: <script src> with an inline body`); continue; }
    if (type?.toLowerCase() !== 'application/json') failures.push(`${relative}: executable inline <script${attributes}>`);
  }
  for (const [tag] of html.matchAll(/<[a-z][a-z0-9-]*\b(?:[^>"']|"[^"]*"|'[^']*')*>/gi)) {
    if (/\son[a-z]+\s*=/i.test(tag)) failures.push(`${relative}: inline event handler in ${tag.slice(0, 80)}`);
    if (/\s(?:href|src|action|formaction)\s*=\s*["']?\s*javascript:/i.test(tag)) failures.push(`${relative}: javascript: URL in ${tag.slice(0, 80)}`);
  }
}

// One-use secrets must leave the URL before Next.js starts: boot.js has to be the first script, synchronous and classic.
const index = await readFile(path.join(pages, 'index.html'), 'utf8').catch(() => '');
const first = index.match(/<script\b([^>]*)>/i)?.[1] ?? '';
if (attribute(first, 'src') !== '/boot.js' || /\s(?:defer|async)\b/i.test(first) || attribute(first, 'type') !== undefined) failures.push('index.html: /boot.js must be the first script in the document, without defer, async, or type');

const sent = await readFile(path.join(root, '.next/routes-manifest.json'), 'utf8').catch(() => '');
if (!sent.includes("script-src 'self';") || sent.includes('unsafe-eval')) failures.push('the security policy is not the production one; was NODE_ENV set?');

if (failures.length) {
  console.error(`Build check failed:\n  ${failures.join('\n  ')}`);
  process.exit(1);
}
console.log(`Build check passed (${files.filter(file => file.endsWith('.html')).length} HTML files, no executable inline scripts).`);
