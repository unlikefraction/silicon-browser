import Head from 'next/head';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { Page } from '@/site/parts';
import styles from '@/site/site.module.css';

export const config = { unstable_runtimeJS: false };

export default function NotFound() {
  return <Page>
    <Head><title>Page not found · Silicon Browser</title><meta key="robots" name="robots" content="noindex" /></Head>
    <section className={styles.hero} aria-labelledby="headline" style={{ minHeight: '68dvh' }}>
      <div className={styles.copy}>
        <p className={styles.tag}>404</p>
        <h1 id="headline">Nothing at this address.</h1>
        <p className={styles.lede}>Check the link, or go back to the start.</p>
        <div className={styles.buttons}><ButtonLink href="/sessions" size="lg">Open Browser</ButtonLink><ButtonLink href="/#home" size="lg" variant="secondary">Home page</ButtonLink></div>
      </div>
    </section>
  </Page>;
}
