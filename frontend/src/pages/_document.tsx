import { Head, Html, Main, NextScript } from 'next/document';

// No inline scripts: the production CSP is `script-src 'self'`. boot.js must stay the first, synchronous script in <head>.
export default function Document() {
  return <Html lang="en" data-corners="squircle">
    <Head>
      {/* eslint-disable-next-line @next/next/no-sync-scripts */}
      <script src="/boot.js" />
      <link rel="preload" href="/fonts/allo-latin-v1.woff2" as="font" type="font/woff2" crossOrigin="anonymous" />
      <meta name="referrer" content="no-referrer" />
      <meta name="color-scheme" content="light dark" />
      <link rel="icon" type="image/svg+xml" href="/mark.svg" />
      <script src="/site.js" defer />
    </Head>
    <body>
      <Main />
      <NextScript />
    </body>
  </Html>;
}
