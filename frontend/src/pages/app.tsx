import { useEffect, useState, type ComponentType } from 'react';
import Head from 'next/head';
import App from '@/app/App';
import { Waiting } from '@/app/parts';
import styles from '@/app/app.module.css';

/** Drawn into the exported page, so a signed-in visitor sees the frame before any script has loaded. */
function Before() {
  return <div className={styles.before} aria-hidden="true"><div /><main><div className={styles.bar} /><div className={styles.column}><Waiting rows={5} /></div></main></div>;
}
/** Every dashboard address is this one page. Who is signed in is only known in the browser, so the app starts after mounting. */
export default function AppPage() {
  const [Ready, start] = useState<ComponentType | null>(null);
  useEffect(() => { start(() => App); }, []);
  return <>
    <Head>
      <meta key="robots" name="robots" content="noindex" />
      <link rel="preconnect" href={process.env.SB_BACKEND_ORIGIN} crossOrigin="anonymous" />
    </Head>
    {Ready ? <Ready /> : <Before />}
  </>;
}
