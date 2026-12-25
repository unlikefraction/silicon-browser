import type { AppProps } from 'next/app';
import Head from 'next/head';
import '@teamofsilicons/silicon-ui/styles.css';
import '@/styles/global.css';

export default function BrowserApp({ Component, pageProps }: AppProps) {
  return <>
    <Head>
      <meta key="viewport" name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover" />
      <title>Silicon Browser</title>
    </Head>
    <Component {...pageProps} />
  </>;
}
