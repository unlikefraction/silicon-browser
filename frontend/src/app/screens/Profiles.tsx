import { useState } from 'react';
import { Fingerprint, Play, Plus } from 'lucide-react';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { EmptyState } from '@teamofsilicons/silicon-ui/empty-state';
import { SearchField } from '@teamofsilicons/silicon-ui/search-field';
import { profileAccess } from '@/lib/profiles';
import type { Profile } from '@/lib/types';
import { Problem, Screen, Section, styles, Waiting } from '../parts';
import * as resources from '../resources';
import { paths } from '../router';
import { useApi, useWorkspaceState } from '../workspace';

export function Profiles() {
  const { data, error, refresh } = useApi(resources.profiles());
  const [search, setSearch] = useState(''), query = search.trim().toLowerCase();
  const found = data?.items.filter(item => !query || `${item.name} ${item.location.name}`.toLowerCase().includes(query));
  const active = found?.filter(item => item.status === 'active') ?? [], retired = found?.filter(item => item.status !== 'active') ?? [];
  return <Screen title="Profiles" actions={<ButtonLink href={paths.newProfile} size="sm"><Plus size={16} aria-hidden="true" />New profile</ButtonLink>}>
    <div className={styles.toolbar}>
      <p className={styles.hint}>A profile keeps cookies and sign-ins from one session to the next.</p>
      {(data?.items.length ?? 0) > 5 && <SearchField label="Find a profile" hideLabel placeholder="Find a profile" value={search} onValueChange={setSearch} />}
    </div>
    {active.length ? <ul className={styles.list} aria-label="Profiles">{active.map(item => <ProfileRow key={item.id} item={item} />)}</ul>
      : error && !data ? <Problem error={error} retry={() => void refresh()} what="your profiles" />
      : !data ? <Waiting label="Loading profiles" />
      : query ? <EmptyState title="No match" description={`No profile is called “${search.trim()}”.`} />
      : <EmptyState icon={<Fingerprint size={20} />} title="No profiles yet" description="Create one, sign in to a website in it once, and every later session starts signed in."
        action={<ButtonLink href={paths.newProfile}>Create a profile</ButtonLink>} />}
    {!!retired.length && <Section title="Retired"><ul className={styles.list} aria-label="Retired profiles">{retired.map(item => <ProfileRow key={item.id} item={item} />)}</ul></Section>}
  </Screen>;
}

/** Who can use a profile, in a few words. */
function shared(item: Profile, me: string | undefined): string {
  const others = profileAccess(item).filter(grant => grant.selector.toLowerCase() !== `@${item.owner_id.toLowerCase()}`);
  if (item.owner_id !== me) return `Shared by ${profileAccess(item).find(grant => grant.selector.toLowerCase() === `@${item.owner_id.toLowerCase()}`)?.id?.replace(/^@/, '') ?? 'its owner'}`;
  if (!others.length) return 'Only you';
  const [first, second, ...rest] = others.map(grant => `${(grant.id ?? grant.selector).replace(/^@/, '')}${grant.pending ? ' (pending)' : ''}`);
  return `Shared with ${first}${second ? rest.length ? `, ${second} and ${rest.length} more` : ` and ${second}` : ''}`;
}

function ProfileRow({ item }: { item: Profile }) {
  const { auth } = useWorkspaceState(), active = item.status === 'active';
  return <li className={styles.withAction}>
    <a className={styles.row} href={paths.profile(item.id)}>
      <span className={styles.tile}><Fingerprint size={18} aria-hidden="true" /></span>
      <span className={styles.what}><strong>{item.name}</strong><span>{shared(item, auth?.identity.id)}</span></span>
      <span className={styles.who}>{item.location.name}</span>
      <span className={styles.when}><span>{item.sessions_run === 1 ? '1 session' : `${item.sessions_run} sessions`}</span></span>
    </a>
    {active && <ButtonLink className={styles.start} href={paths.start(item.id)} variant="secondary" size="sm" aria-label={`Start a session with ${item.name}`}><Play size={14} aria-hidden="true" />Start</ButtonLink>}
  </li>;
}
