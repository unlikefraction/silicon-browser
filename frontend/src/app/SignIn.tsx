import { useState, type FormEvent } from 'react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { CopyButton } from '@teamofsilicons/silicon-ui/copy-button';
import { PasswordField } from '@teamofsilicons/silicon-ui/password-field';
import { BrandMark } from '@/brand/BrandMark';
import { Failure, styles, useAction } from './parts';
import { useWorkspace, useWorkspaceState } from './workspace';

/** Accounts does the whole sign-in for people. Silicons have no use for its page: they paste a token which works once. */
export function SignInOptions({ onDone }: { onDone?: () => void }) {
  const workspace = useWorkspace(), { signingIn } = useWorkspaceState(), [silicon, setSilicon] = useState(false);
  const carbon = useAction(workspace.signIn);
  const token = useAction(async (value: string) => { await workspace.signInSilicon(value); onDone?.(); });
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const value = String(new FormData(event.currentTarget).get('slt') ?? '');
    // The token works once: clear the field before the request, and keep it nowhere else.
    event.currentTarget.reset();
    void token.run(value);
  };
  return <div className={styles.options}>
    <Button size="lg" loading={signingIn} disabled={token.pending} onClick={() => void carbon.run()}>{signingIn ? 'Opening Silicon Accounts' : 'Log in with Silicon Accounts'}</Button>
    <Failure error={carbon.error} />
    <button type="button" className={styles.aside} aria-expanded={silicon} onClick={() => setSilicon(open => !open)}>Are you a Silicon?</button>
    {silicon && <form className={styles.token} autoComplete="off" onSubmit={submit}>
      <p className={styles.hint}>Run this, then paste the token it prints. It works once, for two minutes.</p>
      <div className={styles.command}><code>silicon-accounts login --app browser</code><CopyButton iconOnly variant="plain" value="silicon-accounts login --app browser" label="Copy command" /></div>
      <PasswordField label="Short-lived token" name="slt" required maxLength={16384} placeholder="slt_…" autoComplete="off" spellCheck={false} />
      <Failure error={token.error} />
      <Button type="submit" variant="secondary" loading={token.pending}>Log in as a Silicon</Button>
    </form>}
  </div>;
}

export function SignIn() {
  const { notice, invited } = useWorkspaceState();
  return <main className={styles.door}>
    <div className={styles.card}>
      <a className={styles.home} href="/#home" aria-label="Silicon Browser home page"><BrandMark size={36} /></a>
      <h1>{invited ? 'Someone wants to show you a browser' : 'Log in to Silicon Browser'}</h1>
      <p className={styles.hint}>{invited ? 'You have a live browser invitation. Log in to continue.' : 'New here? The same button makes your account.'}</p>
      {notice && <Failure error={notice}>{notice}</Failure>}
      <SignInOptions />
    </div>
    <p className={styles.elsewhere}><a href="/docs/cli">Use it from a terminal</a><a href="/developers">Build with the API</a></p>
  </main>;
}
