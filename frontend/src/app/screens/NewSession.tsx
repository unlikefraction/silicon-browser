import { useEffect, useState, type FormEvent } from 'react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { Combobox } from '@teamofsilicons/silicon-ui/combobox';
import { Input } from '@teamofsilicons/silicon-ui/input';
import { Select } from '@teamofsilicons/silicon-ui/select';
import { Textarea } from '@teamofsilicons/silicon-ui/textarea';
import { ApiError } from '@/lib/api';
import { clock } from '@/lib/format';
import { LANGUAGES } from '../languages';
import { Failure, Screen, styles, useAction } from '../parts';
import * as resources from '../resources';
import { navigate, paths } from '../router';
import { message, useApi, useWorkspace } from '../workspace';

const lengths = [['15m', '15 minutes'], ['30m', '30 minutes'], ['45m', '45 minutes'], ['60m', '1 hour'], ['120m', '2 hours'], ['240m', '4 hours']].map(([value, label]) => ({ value: value!, label: label! }));
const languages = [
  { value: 'en-US', label: 'English', keywords: ['default'] }, { value: 'location', label: 'Language of the place', keywords: ['local', 'country', 'location'] },
  ...LANGUAGES.map(([value, label]) => ({ value, label })),
];
const FRESH = 'fresh';

export function NewSession({ profileId }: { profileId?: string }) {
  const workspace = useWorkspace(), { data, waiting } = useApi(resources.profiles());
  const [browser, setBrowser] = useState(profileId ?? FRESH), [language, setLanguage] = useState('en-US'), [ttl, setTtl] = useState('15m');
  const active = (data?.items ?? []).filter(item => item.status === 'active');
  const chosen = active.find(item => item.id === browser);
  useEffect(() => { setBrowser(profileId ?? FRESH); }, [profileId]);
  const start = useAction(async (form: FormData) => {
    const made = await workspace.createSession({
      name: String(form.get('name')).trim(), description: String(form.get('description')).trim(), ttl, language,
      ...(browser === FRESH ? {} : { profile_id: browser }),
    });
    navigate(paths.live(made.id), { replace: true });
  });
  const submit = (event: FormEvent<HTMLFormElement>) => { event.preventDefault(); void start.run(new FormData(event.currentTarget)); };
  return <Screen title={chosen && profileId ? `Start ${chosen.name}` : 'New session'} parent={{ label: 'Sessions', href: paths.sessions }}>
    <form className={styles.form} data-column onSubmit={submit}>
      <Input name="name" label="Name" required maxLength={120} placeholder="Download invoices" autoFocus autoComplete="off" />
      <Textarea name="description" label="What is it for?" required maxLength={2000} rows={3} placeholder="Save the December invoices from the supplier portal." />
      <Select label="Browser" value={browser} onValueChange={setBrowser} disabled={waiting && !!profileId}
        options={[{ value: FRESH, label: 'Fresh, nothing kept' }, ...active.map(item => ({ value: item.id, label: `${item.name} (${item.location.name})` }))]} />
      <p className={styles.under}>{chosen ? `Starts signed in to whatever the profile is signed in to. Browses from ${chosen.location.name}.` : 'Cookies and sign-ins are gone when it ends. Choose a profile to keep them.'}</p>
      <div className={styles.pair}>
        <Select label="Closes after" options={lengths} value={ttl} onValueChange={setTtl} />
        <Combobox label="Language of websites" options={languages} value={language} onValueChange={setLanguage} emptyMessage="Use the command line for other languages" />
      </div>
      <Busy error={start.error} />
      <div className={styles.buttons}><Button type="submit" size="lg" loading={start.pending}>{start.pending ? 'Starting browser' : 'Start browser'}</Button></div>
      <p className={styles.under}>The screen is recorded, and usage counts from now until the session ends.</p>
    </form>
  </Screen>;
}
/** Why it did not start. A profile in use comes with a way to the session that has it. */
function Busy({ error }: { error: unknown }) {
  if (!(error instanceof ApiError) || error.code !== 'profile_busy') return <Failure error={error} />;
  const { session_id: session, expires_at: until } = error.details as { session_id?: string; expires_at?: string };
  return <Failure error={error}>This profile is in use{until ? ` until ${clock(until)} at the latest` : ''}. {session ? <a href={paths.session(session)}>Open that session</a> : message(error)}</Failure>;
}
