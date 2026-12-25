import { useEffect, useState } from 'react';
import Head from 'next/head';
import { BrandMark } from '@/brand/BrandMark';
import { runtime } from '@/app/runtime';
import styles from '@/app/app.module.css';
import { acceptAuth, publicError, segment } from '@/lib/api';
import { clearRedirectAttempt, completeCallback, matchingRedirect } from '@/lib/auth';
import type { AuthSession } from '@/lib/types';

type Outcome = { message: string; failed: boolean };
/** The one-use code is exchanged once per page, even when React runs effects twice in development. */
let started = false;

/** Finishes sign-in: hands the code to the window that asked for it, or exchanges it here when windows were blocked. */
async function complete(): Promise<Outcome | null> {
  const { entry, api } = runtime();
  if (entry.error) return { message: entry.error, failed: true };
  if (!entry.callback) { location.replace('/sessions'); return null; }
  if (completeCallback(entry.callback)) return { message: 'Return to your Browser window to complete sign-in.', failed: false };
  if (!matchingRedirect(entry.callback) || !entry.callback.code || !entry.callback.attempt) return { message: 'This sign-in link is missing its original attempt. Start sign-in again from Browser.', failed: true };
  clearRedirectAttempt();
  try {
    api.setSession(acceptAuth(await api.request<AuthSession>(`/auth/attempts/${segment(entry.callback.attempt)}/exchange`, 'POST', { state: entry.callback.nonce, code: entry.callback.code, contract_version: 2 }, null), undefined, 'carbon'));
    location.replace('/sessions');
    return null;
  } catch (error) { return { message: `${publicError(error)} Start sign-in again from Browser.`, failed: true }; }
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
      <p className={styles.elsewhere}><a href="/sessions">Open Browser</a></p>
    </div></main>
  </>;
}
