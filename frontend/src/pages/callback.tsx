import { useEffect, useState } from 'react';
import Head from 'next/head';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { BrandMark } from '@/brand/BrandMark';
import { runtime } from '@/app/runtime';
import styles from '@/app/app.module.css';
import { acceptAuth, publicError, segment } from '@/lib/api';
import { takeAttempt } from '@/lib/auth';
import type { AuthSession } from '@/lib/types';

type Outcome = { message: string; failed: boolean };
/** The one-use code is exchanged once per page, even when React runs effects twice in development. */
let started = false;

/** Finishes sign-in in the tab that started it: exchanges the code, then opens the page that was waiting. */
async function complete(): Promise<Outcome | null> {
  const { entry, api } = runtime();
  if (entry.error) return { message: entry.error, failed: true };
  if (!entry.callback) { location.replace('/sessions'); return null; }
  const pending = takeAttempt(entry.callback);
  if (!pending) return { message: 'This sign-in was started somewhere else, or it took too long. Start again.', failed: true };
  try {
    api.setSession(acceptAuth(await api.request<AuthSession>(`/auth/attempts/${segment(pending.attempt_id)}/exchange`, 'POST', { state: pending.state, code: entry.callback.code, contract_version: 2 }, null), undefined, 'carbon'));
    location.replace(location.origin + pending.next);
    return null;
  } catch (error) { return { message: `${publicError(error)} Start again.`, failed: true }; }
}

export default function Callback() {
  const [outcome, setOutcome] = useState<Outcome>({ message: 'Returning to Browser…', failed: false });
  useEffect(() => { if (started) return; started = true; void complete().then(result => { if (result) setOutcome(result); }); }, []);
  return <>
    <Head><title>Sign in · Silicon Browser</title><meta key="robots" name="robots" content="noindex" /></Head>
    <main className={styles.door}><div className={styles.card}>
      <span className={styles.home}><BrandMark size={36} /></span>
      <h1>{outcome.failed ? 'Sign-in did not finish' : 'Signing you in'}</h1>
      <p className={styles.hint} role={outcome.failed ? 'alert' : 'status'}>{outcome.message}</p>
      {outcome.failed && <ButtonLink size="lg" href="/sessions">Try again</ButtonLink>}
    </div></main>
  </>;
}
