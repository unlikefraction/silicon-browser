import { useEffect, useState, type ComponentType } from 'react';
import Head from 'next/head';
import App from '@/app/App';
import { Waiting } from '@/app/parts';
import { start } from '@/app/runtime';
import styles from '@/app/app.module.css';
import type { Endpoints } from '@/lib/endpoints';

export { withEndpoints as getServerSideProps } from '@/lib/serve';

/** Drawn into the page on the server, so a signed-in visitor sees the frame before any script has loaded. */
function Before() {
  return <div className={styles.before} aria-hidden="true"><div /><main><div className={styles.bar} /><div className={styles.column}><Waiting rows={5} /></div></main></div>;
}
/** Every dashboard address is this one page. Who is signed in is only known in the browser, so the app starts after mounting. */
export default function AppPage({ endpoints }: { endpoints: Endpoints }) {
  const [Ready, show] = useState<ComponentType | null>(null);
  useEffect(() => { start(endpoints); show(() => App); }, [endpoints]);
  return <>
    <Head>
      <meta key="robots" name="robots" content="noindex" />
    </Head>
    {Ready ? <Ready /> : <Before />}
  </>;
}
