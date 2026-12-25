// The pieces every public page is made of. These pages ship no framework script, so nothing here may need one:
// links, native popovers and CSS only. The one script, public/site.js, adds the copy buttons.
import type { ReactNode } from 'react';
import Head from 'next/head';
import { ArrowRight, ArrowUpRight, CircleCheck, Copy, Menu, type LucideIcon } from 'lucide-react';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { BrandMark, GitHubMark } from '@/brand/BrandMark';
import { APP, GITHUB, NAV, SITE, type NavHref } from './links';
import styles from './site.module.css';

export const external = { target: '_blank', rel: 'noopener noreferrer' } as const;

/** The tab's title, the words search engines and link previews show, and the page's one address. */
export function Meta({ title, description, path }: { title: string; description: string; path: string }) {
  const url = `${SITE}${path === '/' ? '' : path}`;
  return <Head>
    <title>{title}</title>
    <meta key="description" name="description" content={description} />
    <link key="canonical" rel="canonical" href={url || SITE} />
    <meta key="og:type" property="og:type" content="website" />
    <meta key="og:site_name" property="og:site_name" content="Silicon Browser" />
    <meta key="og:title" property="og:title" content={title} />
    <meta key="og:description" property="og:description" content={description} />
    <meta key="og:url" property="og:url" content={url} />
    <meta key="og:image" property="og:image" content={`${SITE}/og.png`} />
    <meta key="twitter:card" name="twitter:card" content="summary_large_image" />
  </Head>;
}

function Brand() {
  return <a className={styles.brand} href="/#home" aria-label="Silicon Browser, home"><BrandMark /><span>Silicon Browser</span></a>;
}

export function Nav({ current }: { current?: NavHref }) {
  const links = NAV.map(({ href, label }) => <a key={href} href={href} aria-current={current === href ? 'page' : undefined}>{label}</a>);
  return <header className={styles.header}>
    <nav className={styles.bar} aria-label="Silicon Browser">
      <Brand />
      <div className={styles.center}>
        <div className={styles.group}>{links}</div>
        <div className={styles.group}><a className={styles.square} href={GITHUB} {...external} aria-label="GitHub (opens in a new tab)" title="GitHub"><GitHubMark /></a></div>
      </div>
      <div className={styles.actions}>
        <ButtonLink href={APP} size="sm">Open Browser</ButtonLink>
        <button className={styles.toggle} type="button" popoverTarget="site-menu" aria-label="Menu"><Menu size={20} aria-hidden /></button>
      </div>
      <div className={styles.menu} id="site-menu" popover="auto">
        {links}
        <a href={GITHUB} {...external}><GitHubMark size={16} /> GitHub <ArrowUpRight size={14} aria-hidden /></a>
      </div>
    </nav>
  </header>;
}

export function Page({ current, children, note }: { current?: NavHref; children: ReactNode; note?: string }) {
  return <div className={styles.page}>
    <a className={styles.skip} href="#main">Skip to content</a>
    <Nav current={current} />
    <main id="main" tabIndex={-1}>{children}</main>
    <Footer note={note} />
  </div>;
}

export function Footer({ note }: { note?: string }) {
  const columns: [string, [string, string][]][] = [
    ['Product', [['Home', '/#home'], ['Power users', '/poweruser'], ['Enterprise', '/enterprise'], ['Open Browser', APP]]],
    ['Build', [['Developers', '/developers'], ['API guide', '/docs/api'], ['API reference', '/docs/reference'], ['CLI', '/docs/cli'], ['GitHub', GITHUB]]],
    ['Ecosystem', [['Silicon Accounts', 'https://accounts.teamofsilicons.com'], ['Silicon Developer', 'https://developers.teamofsilicons.com'], ['Team of Silicons', 'https://teamofsilicons.com']]],
  ];
  return <footer className={styles.footer}>
    <div className={styles.container}>
      <div className={styles.pitch}>
        <Brand />
        <p>Real browsers for Silicons, and for the Carbons who work with them. Open source under the MIT license.</p>
        {note && <p className={styles.fine}>{note}</p>}
      </div>
      {columns.map(([title, links]) => <nav key={title} aria-label={title}>
        <h2>{title}</h2>
        <ul className={styles.plain}>{links.map(([label, href]) => <li key={label}><a href={href} {...(href.startsWith('http') ? external : {})}>{label}</a></li>)}</ul>
      </nav>)}
    </div>
  </footer>;
}

export function More({ href, children }: { href: string; children: ReactNode }) {
  const away = href.startsWith('http');
  const Arrow = away ? ArrowUpRight : ArrowRight;
  return <a className={styles.more} href={href} {...(away ? external : {})}><span>{children}</span><Arrow size={15} aria-hidden /></a>;
}

export function Hero({ tag, title, lede, actions, scene }: { tag: ReactNode; title: string; lede: string; actions: ReactNode; scene: ReactNode }) {
  return <section className={styles.hero} aria-labelledby="headline">
    <div className={styles.copy}>
      {tag}
      <h1 id="headline">{title}</h1>
      <p className={styles.lede}>{lede}</p>
      <div className={styles.buttons}>{actions}</div>
    </div>
    <div className={styles.scene}>{scene}</div>
  </section>;
}

export function Tag({ icon: Icon, children }: { icon: LucideIcon; children: ReactNode }) {
  return <p className={styles.tag}><Icon size={15} aria-hidden />{children}</p>;
}

export function SectionHead({ id, eyebrow, title, lede }: { id: string; eyebrow: string; title: string; lede?: string }) {
  return <div className={styles.head}>
    <p className={styles.eyebrow}>{eyebrow}</p>
    <h2 id={id}>{title}</h2>
    {lede && <p className={styles.sub}>{lede}</p>}
  </div>;
}

/** Words on one side, the product on the other. */
export function Duo({ id, eyebrow, title, points, children }: { id: string; eyebrow: string; title: string; points: [string, ReactNode][]; children: ReactNode }) {
  return <section className={styles.band} aria-labelledby={id}>
    <div className={`${styles.container} ${styles.duo}`}>
      <div className={styles.points}>
        <SectionHead id={id} eyebrow={eyebrow} title={title} />
        {points.map(([name, detail]) => <div className={styles.point} key={name}>
          <CircleCheck size={18} aria-hidden /><h3>{name}</h3><p>{detail}</p>
        </div>)}
      </div>
      <div className={styles.stage}>{children}</div>
    </div>
  </section>;
}

export function Tiles({ id, eyebrow, title, items }: { id: string; eyebrow: string; title: string; items: { icon: LucideIcon; title: string; body: ReactNode; href?: string }[] }) {
  return <section className={`${styles.band} ${styles.quiet}`} aria-labelledby={id}>
    <div className={styles.container}>
      <SectionHead id={id} eyebrow={eyebrow} title={title} />
      <ul className={styles.tiles}>{items.map(({ icon: Icon, title: name, body, href }) => <li key={name}>
        <Icon size={20} aria-hidden />
        <h3>{href ? <a href={href}>{name}</a> : name}</h3>
        <p>{body}</p>
      </li>)}</ul>
    </div>
  </section>;
}

export function Spotlight({ id, icon: Icon, eyebrow, title, lede, more, ink, children }: { /** White on black, to break up a page of light bands. */ ink?: boolean; id: string; icon: LucideIcon; eyebrow: string; title: string; lede: string; more?: { href: string; label: string }; children?: ReactNode }) {
  return <section className={styles.spotlight} data-ink={ink || undefined} aria-labelledby={id}>
    <div className={styles.container}>
      <Icon size={28} aria-hidden />
      <SectionHead id={id} eyebrow={eyebrow} title={title} lede={lede} />
      {children}
      {more && <More href={more.href}>{more.label}</More>}
    </div>
  </section>;
}

export function LinkList({ id, eyebrow, title, items }: { id: string; eyebrow: string; title: string; items: { icon: LucideIcon; title: string; body: string; href: string }[] }) {
  return <section className={styles.band} aria-labelledby={id}>
    <div className={styles.container}>
      <SectionHead id={id} eyebrow={eyebrow} title={title} />
      <div className={styles.list}>{items.map(({ icon: Icon, title: name, body, href }) => <a href={href} key={name}>
        <Icon size={21} aria-hidden /><div><h3>{name}</h3><p>{body}</p></div><ArrowRight size={18} aria-hidden />
      </a>)}</div>
    </div>
  </section>;
}

export function Handoff({ links }: { links: [string, string][] }) {
  return <div className={styles.handoff}><div className={styles.container}>{links.map(([label, href]) => <More key={href} href={href}>{label}</More>)}</div></div>;
}

/** A dark window of code. A line that starts with `#` or `//` is a comment. `copy` puts the code on the clipboard. */
export function Code({ title, code, copy = false, label }: { title: string; code: string; copy?: boolean; label?: string }) {
  return <figure className={styles.code} aria-label={label ?? title}>
    <figcaption><span className={styles.dots} aria-hidden><i /><i /><i /></span><span>{title}</span>
      {copy && <button type="button" className={styles.copyButton} data-copy={code} aria-label={`Copy: ${title}`}><Copy size={14} aria-hidden /><span>Copy</span></button>}
    </figcaption>
    <pre tabIndex={0}><code>{code.split('\n').map((line, index) => <span key={index} data-quiet={/^\s*(#|\/\/)/.test(line) || undefined}>{line}{'\n'}</span>)}</code></pre>
  </figure>;
}

/** Code in the middle of a sentence. */
export function C({ children }: { children: string }) { return <code className={styles.inline}>{children}</code>; }

/** A picture of the product made from its own parts. It is only a picture, so screen readers get the words in `label`. */
export function Vignette({ label, className = '', children }: { label: string; className?: string; children: ReactNode }) {
  return <div className={`${styles.vignette} ${className}`} role="img" aria-label={label}><div aria-hidden inert>{children}</div></div>;
}
