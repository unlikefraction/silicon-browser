import type { ReactNode } from 'react';
import { Page } from './parts';
import styles from './site.module.css';

const SECTIONS: [string, [string, string][]][] = [
  ['Start', [['Overview', '/docs'], ['Command line', '/docs/cli']]],
  ['Build', [['Interface API guide', '/docs/api'], ['API reference', '/docs/reference'], ['Rust client', '/docs/rust']]],
  ['Use cases', [['Watch and take over', '/docs/interfaces/watch-and-take-over'], ['Stay signed in', '/docs/interfaces/stay-signed-in'], ['Research', '/docs/interfaces/research']]],
];

function Links({ current }: { current: string }) {
  return <>{SECTIONS.map(([title, links]) => <div key={title}>
    <h2>{title}</h2>
    <ul className={styles.plain}>{links.map(([label, href]) => <li key={href}><a href={href} aria-current={href === current ? 'page' : undefined}>{label}</a></li>)}</ul>
  </div>)}</>;
}

export function DocsLayout({ current, headings = [], children }: { current: string; headings?: { id: string; text: string }[]; children: ReactNode }) {
  return <Page current="/docs">
    <div className={styles.docs}>
      <details className={styles.docsMenu}><summary>All pages</summary><nav aria-label="Documentation"><Links current={current} /></nav></details>
      <nav className={styles.docsNav} aria-label="Documentation"><Links current={current} /></nav>
      <article className={styles.prose}>{children}</article>
      <aside className={styles.toc}>{headings.length > 1 && <nav aria-label="On this page"><h2>On this page</h2><ul className={styles.plain}>{headings.map(({ id, text }) => <li key={id}><a href={`#${id}`}>{text}</a></li>)}</ul></nav>}</aside>
    </div>
  </Page>;
}
