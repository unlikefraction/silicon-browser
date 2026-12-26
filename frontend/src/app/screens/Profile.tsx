import { useRef, useState, type FormEvent, type MouseEvent } from 'react';
import { Lock, Play } from 'lucide-react';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { Combobox } from '@teamofsilicons/silicon-ui/combobox';
import { Input } from '@teamofsilicons/silicon-ui/input';
import { TagInput } from '@teamofsilicons/silicon-ui/tag-input';
import { useToastStack } from '@teamofsilicons/silicon-ui/toast-stack';
import { date, splitAccess } from '@/lib/format';
import { profileAccess } from '@/lib/profiles';
import type { Profile as ProfileData, ProfileAccessGrant } from '@/lib/types';
import { EndDialog, Facts, Failure, Problem, Screen, Section, styles, useAction, Waiting } from '../parts';
import * as resources from '../resources';
import { navigate, paths } from '../router';
import { useApi, useWorkspace, useWorkspaceState } from '../workspace';

const parent = { label: 'Profiles', href: paths.profiles };

/** Access as it will be sent: a pasted "a, b" splits on commas, every ID starts with @, and repeats go. */
function cleanAccess(tags: readonly string[]) {
  return [...new Set(tags.flatMap(splitAccess).map(tag => `@${tag.replace(/^@/, '')}`))];
}
function checkAccess(ids: string[]) {
  if (ids.some(id => !/^@(?:c|si):[a-z0-9_-]{3,30}(?:\.[a-z0-9_-]{3,30})?$/.test(id))) throw new Error('Enter a Carbon ID (c:handle) or Silicon ID (si:handle). An account in an organization is c:handle.organization. Handles use 3–30 lowercase letters, numbers, underscores, or hyphens.');
}
/**
 * Pressing Save keeps focus where it is. Otherwise the press blurs the access field, which commits its draft as a tag and grows
 * the field on a spring, moving the button out from under the pointer before mouseup, so the click never lands.
 */
const keepFocus = (event: MouseEvent<HTMLButtonElement>) => { event.preventDefault(); };
/** An ID still being typed: the field commits a draft only on Enter or blur, and Save takes no focus. */
const draftOf = (field: HTMLFieldSetElement | null) => field?.querySelector('input')?.value ?? '';

export function NewProfile() {
  const workspace = useWorkspace(), { toast } = useToastStack(), { data: places, error, refresh } = useApi(resources.locations());
  const [chosen, setPlace] = useState<string>(), place = chosen ?? (places?.find(item => item.code.toLowerCase() === 'us') ?? places?.[0])?.code;
  const [access, setAccess] = useState<string[]>([]), field = useRef<HTMLFieldSetElement>(null);
  const create = useAction(async (form: FormData) => {
    const ids = cleanAccess([...access, draftOf(field.current)]);
    checkAccess(ids);
    const made = await workspace.createProfile({ name: String(form.get('name')).trim(), location: place!, ...(ids.length ? { access: ids } : {}) });
    toast({ type: 'success', title: 'Profile created', description: made.name });
    navigate(paths.start(made.id), { replace: true });
  });
  return <Screen title="New profile" parent={parent}>
    {!places ? error ? <Problem error={error} retry={() => void refresh()} what="the places" /> : <Waiting rows={3} label="Loading places" />
      : <form className={styles.form} data-column onSubmit={event => { event.preventDefault(); void create.run(new FormData(event.currentTarget)); }}>
        <Input name="name" label="Name" required maxLength={100} placeholder="Supplier portal" autoFocus autoComplete="off" />
        <Combobox label="Browses from" value={place} onValueChange={setPlace} disabled={!places.length} placeholder={places.length ? 'Choose a place' : 'No places available'} emptyMessage="No such place"
          options={places.map(item => ({ value: item.code, label: item.name, keywords: [item.code] }))} />
        <p className={styles.under}>Websites see this place in every session. It can’t be changed later.</p>
        <Access field={field} value={access} onChange={setAccess} disabled={create.pending} />
        <Failure error={create.error} />
        <div className={styles.buttons}><Button type="submit" size="lg" loading={create.pending} disabled={!place} onMouseDown={keepFocus}>Create profile</Button></div>
      </form>}
  </Screen>;
}

function Access({ field, value, onChange, disabled, label = 'Share with' }: { field: React.RefObject<HTMLFieldSetElement | null>; value: string[]; onChange: (ids: string[]) => void; disabled: boolean; label?: string }) {
  // TagInput has no `disabled`; a bare fieldset switches off its field and buttons.
  return <fieldset ref={field} className={styles.bare} disabled={disabled}>
    <TagInput label={label} placeholder="c:alex or si:scout" value={value} onValueChange={next => onChange(cleanAccess(next))}
      description="Carbon or Silicon IDs. They can use every account the profile is signed in to. An ID nobody has yet stays pending." />
  </fieldset>;
}

export function Profile({ id }: { id: string }) {
  const known = useWorkspace().cache.get<{ items: ProfileData[] }>(resources.profiles().key).data?.items.find(item => item.id === id);
  const { data = known, error, refresh } = useApi(resources.profile(id));
  const { auth } = useWorkspaceState();
  if (!data) return <Screen title="Profile" parent={parent}>{error ? <Problem error={error} retry={() => void refresh()} what="this profile" /> : <Waiting rows={3} label="Loading profile" />}</Screen>;
  const active = data.status === 'active', mine = data.owner_id === auth?.identity.id;
  return <Screen title={data.name} parent={parent} actions={active && <ButtonLink size="sm" href={paths.start(id)}><Play size={14} aria-hidden="true" />Start session</ButtonLink>}>
    <Facts items={[
      ['Browses from', <span className={styles.locked}><Lock size={14} aria-hidden="true" />{data.location.name}</span>],
      ['Sessions run', data.sessions_run],
      data.created_at && ['Created', date(data.created_at)],
      !active && ['Retired', data.ended_at ? date(data.ended_at) : 'Yes'],
      data.end_note && ['Reason', data.end_note],
    ]} />
    {/* A new form when the profile changes on the server, and never while someone is typing in it. */}
    {active && mine ? <Edit key={id} profile={data} /> : <Section title="Who can use it"><Grants profile={data} grants={profileAccess(data)} /></Section>}
    {active && mine && <Retire profile={data} />}
  </Screen>;
}

function Grants({ profile, grants, onRemove, disabled }: { profile: ProfileData; grants: ProfileAccessGrant[]; onRemove?: (selector: string) => void; disabled?: boolean }) {
  return <ul className={styles.list} aria-label="Current access">{grants.map(grant => {
    const owner = grant.selector.toLowerCase() === `@${profile.owner_id.toLowerCase()}`, label = (grant.id ?? grant.selector).replace(/^@/, '');
    return <li key={grant.selector} className={styles.grant}>
      <span className={styles.id}>{label}</span>
      <span className={styles.hint}>{owner ? 'Owner' : grant.pending ? 'Pending: no access yet' : 'Can use this profile'}</span>
      {!owner && onRemove && <Button type="button" variant="ghost" size="sm" disabled={disabled} aria-label={`Remove ${label}`} onClick={() => onRemove(grant.selector)}>Remove</Button>}
    </li>;
  })}</ul>;
}

function Edit({ profile }: { profile: ProfileData }) {
  const workspace = useWorkspace(), { toast } = useToastStack();
  const [removed, setRemoved] = useState<string[]>([]), [added, setAdded] = useState<string[]>([]), [saves, setSaves] = useState(0);
  const field = useRef<HTMLFieldSetElement>(null);
  const grants = profileAccess(profile).filter(grant => !removed.includes(grant.selector));
  const save = useAction(async (name: string) => {
    const additions = cleanAccess([...added, draftOf(field.current)]);
    checkAccess(additions);
    // Selectors that stay are sent back exactly as stored: an ID can change hands, the account behind it doesn't.
    const next = [...new Set([...grants.map(grant => grant.selector), ...additions])];
    const changed = next.length !== profile.access.length || next.some((selector, index) => selector !== profile.access[index]);
    await workspace.saveProfile(profile.id, { name, ...(changed ? { access: next } : {}) });
    // The field keeps its own draft, which would be sent again by the next save and give back access just removed. A new field starts empty.
    setRemoved([]); setAdded([]); setSaves(count => count + 1);
    toast({ type: 'success', title: 'Profile saved', description: name });
  });
  const submit = (event: FormEvent<HTMLFormElement>) => { event.preventDefault(); void save.run(String(new FormData(event.currentTarget).get('name')).trim()); };
  return <Section title="Name and access">
    <form className={styles.form} data-column onSubmit={submit}>
      <Input name="name" label="Name" required maxLength={100} defaultValue={profile.name} autoComplete="off" />
      <Grants profile={profile} grants={grants} disabled={save.pending} onRemove={selector => setRemoved(current => [...current, selector])} />
      <Access key={saves} field={field} label="Add people or Silicons" value={added} onChange={setAdded} disabled={save.pending} />
      <Failure error={save.error} />
      <div className={styles.buttons}><Button type="submit" loading={save.pending} onMouseDown={keepFocus}>Save changes</Button></div>
    </form>
  </Section>;
}

function Retire({ profile }: { profile: ProfileData }) {
  const workspace = useWorkspace(), { toast } = useToastStack(), [open, setOpen] = useState(false);
  return <Section title="Retire">
    <div className={styles.split}><p className={styles.hint}>A retired profile can’t start sessions any more. Its sessions and recordings stay.</p><Button variant="secondary" size="sm" onClick={() => setOpen(true)}>Retire profile</Button></div>
    <EndDialog open={open} onOpenChange={setOpen} title={`Retire ${profile.name}?`} description="Nobody can start a session with it again. This can’t be undone." label="Reason" placeholder="Why is it no longer needed?" button="Retire profile"
      task={async note => { await workspace.retireProfile(profile.id, note); toast({ type: 'success', title: 'Profile retired', description: profile.name }); navigate(paths.profiles); }} />
  </Section>;
}
