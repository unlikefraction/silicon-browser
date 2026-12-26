// Public pages are made while building. The dashboard and the sign-in page are made when asked for, because they carry
// addresses which are settings (src/lib/serve.ts). No address is read here: this file is part of the build.
import { policy } from './src/lib/policy.mjs';

const dashboard = ['/sessions', '/sessions/:path*', '/profiles', '/profiles/:path*', '/recordings', '/usage', '/settings'];
/** Every other address: public pages, their files, and addresses which do not exist. The dashboard sends its own headers. */
const elsewhere = '(?!(?:auth/callback|sessions(?:/.*)?|profiles(?:/.*)?|recordings|usage|settings)$)';
const immutable = [{ key: 'Cache-Control', value: 'public, max-age=31536000, immutable' }];

/** @type {import('next').NextConfig} */
const nextConfig = {
  trailingSlash: false,
  reactStrictMode: true,
  productionBrowserSourceMaps: false,
  poweredByHeader: false,
  images: { unoptimized: true },
  // Silicon UI ships CSS modules next to its JavaScript.
  transpilePackages: ['@teamofsilicons/silicon-ui'],
  // `next dev` would otherwise write AGENTS.md and CLAUDE.md into this folder.
  agentRules: false,
  /** /app and /callback are only reached through these. */
  rewrites: async () => [{ source: '/auth/callback', destination: '/callback' }, ...dashboard.map(source => ({ source, destination: '/app' }))],
  redirects: async () => ['/app', '/callback'].map(source => ({ source, destination: '/sessions', permanent: false })),
  headers: async () => [
    { source: '/:path*', headers: [{ key: 'X-Content-Type-Options', value: 'nosniff' }, { key: 'Referrer-Policy', value: 'no-referrer' }] },
    // Pages are checked on every visit, so a release shows at once. Next.js looks after its own files.
    { source: `/(${elsewhere}(?!_next/|fonts/|art/).*)`, headers: [{ key: 'Cache-Control', value: 'no-cache' }] },
    { source: `/(${elsewhere}.*)`, headers: [{ key: 'Content-Security-Policy', value: policy("'none'") }] },
    // These files carry a version in their name.
    { source: '/fonts/:path*', headers: immutable },
    { source: '/art/:path*', headers: immutable },
  ],
};

export default nextConfig;
