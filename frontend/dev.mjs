// Preview the static export (out/) with the routes and headers in vercel.json, which production nginx mirrors. No API proxy.
// Only GET and HEAD. Anything that is not a page, an app route or a published file is a 404.
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { brotliCompressSync, constants } from 'node:zlib';
import path from 'node:path';

const root = path.dirname(fileURLToPath(import.meta.url));
const out = path.join(root, 'out');
const config = JSON.parse(await readFile(path.join(root, 'vercel.json'), 'utf8'));
/** Later blocks win, as on Vercel. */
const headersFor = pathname => Object.fromEntries(config.headers.filter(block => new RegExp(`^${block.source}$`).test(pathname)).flatMap(block => block.headers.map(header => [header.key, header.value])));
const rewrites = config.rewrites.map(({ source, destination }) => ({ match: new RegExp(`^${source.replace('/:path*', '(?:/[^/]+)+')}$`), file: destination.slice(1) }));
const types = {
  '.html': 'text/html; charset=utf-8', '.css': 'text/css; charset=utf-8', '.md': 'text/markdown; charset=utf-8', '.txt': 'text/plain; charset=utf-8', '.xml': 'application/xml',
  '.js': 'text/javascript; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml', '.woff2': 'font/woff2', '.png': 'image/png', '.webp': 'image/webp',
};
const compressible = new Set(['.html', '.css', '.md', '.txt', '.xml', '.js', '.json', '.svg']);
const safe = '[A-Za-z0-9_-][A-Za-z0-9_.-]*';
const file = new RegExp(`^/(?:${safe}/)*${safe}\\.(?:css|md|txt|xml|js|json|svg|woff2|png|webp)$`);
const page = new RegExp(`^/(?:[a-z0-9-]+/)*[a-z0-9-]+$`);

/** Which file of out/ answers a path. /app and /callback are only reached through their rewrites. */
function locate(pathname) {
  if (pathname.split('/').some(part => part === '..' || part.startsWith('.'))) return null;
  if (pathname === '/') return 'index.html';
  const rewrite = rewrites.find(({ match }) => match.test(pathname));
  if (rewrite) return rewrite.file;
  if (file.test(pathname)) return pathname.slice(1);
  if (page.test(pathname) && !['/app', '/callback', '/404', '/index'].includes(pathname)) return `${pathname.slice(1)}.html`;
  return null;
}

const server = createServer(async (request, response) => {
  let pathname;
  try { pathname = new URL(request.url, 'http://localhost').pathname; } catch { pathname = ''; }
  const redirect = config.redirects.find(({ source }) => source === pathname);
  if (redirect && ['GET', 'HEAD'].includes(request.method)) { response.writeHead(308, { ...headersFor(pathname), Location: redirect.destination }); response.end(); return; }
  const target = ['GET', 'HEAD'].includes(request.method) ? locate(pathname) : null;
  let status = 200, name = target, body = target && await readFile(path.join(out, target)).catch(() => null);
  if (!body) { status = 404; name = '404.html'; body = await readFile(path.join(out, name)).catch(() => Buffer.from('Build the frontend first.')); }
  const headers = { ...headersFor(pathname), 'Content-Type': types[path.extname(name)] };
  if (status === 404) headers['Cache-Control'] = 'no-store';
  if (compressible.has(path.extname(name)) && /\bbr\b/.test(request.headers['accept-encoding'] ?? '')) {
    body = brotliCompressSync(body, { params: { [constants.BROTLI_PARAM_QUALITY]: 5 } });
    headers['Content-Encoding'] = 'br'; headers.Vary = 'Accept-Encoding';
  }
  response.writeHead(status, { ...headers, 'Content-Length': body.length });
  response.end(request.method === 'HEAD' ? undefined : body);
});
server.listen(Number(process.env.SB_FRONTEND_PORT || 8092), '127.0.0.1', () => console.log(`Frontend preview: http://127.0.0.1:${server.address().port}`));
