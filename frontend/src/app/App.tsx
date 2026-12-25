import { useEffect, useMemo, useRef, useState, type FocusEvent, type PointerEvent } from 'react';
import { AppWindow, BookOpen, Film, Fingerprint, Gauge, LogOut, Moon, Plus, Settings as Cog, Sun, UserRound, UserRoundPlus, type LucideIcon } from 'lucide-react';
import { AccountMenu, AccountMenuAvatar, AccountMenuItem, AccountMenuSeparator } from '@teamofsilicons/silicon-ui/account-menu';
import { AppShell, useAppShell, type AppShellPlace } from '@teamofsilicons/silicon-ui/app-shell';
import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import type { CommandItem } from '@teamofsilicons/silicon-ui/command-palette';
import { Dialog, DialogContent } from '@teamofsilicons/silicon-ui/dialog';
import { EmptyState } from '@teamofsilicons/silicon-ui/empty-state';
import { NavItem, NavList } from '@teamofsilicons/silicon-ui/nav-list';
import { ToastStack, ToastStackProvider, useToastStack } from '@teamofsilicons/silicon-ui/toast-stack';
import { BrandMark } from '@/brand/BrandMark';

import { Screen, styles, useNow } from './parts';
import * as resources from './resources';
import { followLink, linkPath, match, navigate, paths, sectionOf, startRouter, usePath, type Section } from './router';
import { runtime } from './runtime';
import { Live } from './screens/Live';
import { NewSession } from './screens/NewSession';
import { NewProfile, Profile } from './screens/Profile';
import { Profiles } from './screens/Profiles';
import { Recordings } from './screens/Recordings';
import { Session } from './screens/Session';
import { isLive, Sessions } from './screens/Sessions';
import { Settings } from './screens/Settings';
import { Usage } from './screens/Usage';
import { SignIn, SignInOptions } from './SignIn';
import { setTheme, useTheme } from './theme';
import { message, useApi, useWorkspace, useWorkspaceState, Workspace, WorkspaceProvider } from './workspace';

const sections: { key: Section; label: string; href: string; icon: LucideIcon }[] = [
  { key: 'sessions', label: 'Sessions', href: paths.sessions, icon: AppWindow },
  { key: 'profiles', label: 'Profiles', href: paths.profiles, icon: Fingerprint },
  { key: 'recordings', label: 'Recordings', href: paths.recordings, icon: Film },
  { key: 'usage', label: 'Usage', href: paths.usage, icon: Gauge },
  { key: 'settings', label: 'Settings', href: paths.settings, icon: Cog },
];
const elsewhere = [{ label: 'Docs', href: '/docs' }, { label: 'API', href: '/docs/api' }, { label: 'Home page', href: '/#home' }];

let created: Workspace | undefined;
export default function App() {
  const [workspace] = useState(() => {
    if (!created) { created = new Workspace(runtime()); if (created.getState().auth && !created.getState().invited) resources.preload(created.cache, location.pathname); }
    return created;
  });
  useEffect(startRouter, []);
  useEffect(() => workspace.start(), [workspace]);
  return <WorkspaceProvider value={workspace}><ToastStackProvider><Door /><ToastStack /></ToastStackProvider></WorkspaceProvider>;
}
function Door() {
  const { auth } = useWorkspaceState();
  useTheme();
  useEffect(() => { if (!auth) document.title = 'Sign in · Silicon Browser'; }, [auth]);
  // A new key for each account: nothing typed or open in one is there in the next.
  return auth ? <Frame key={auth.identity.id} /> : <SignIn />;
}

/** True while someone types, so number keys never leave the page they are writing in. */
const typing = (target: EventTarget | null) => target instanceof HTMLElement && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));

/** True while a dialog, menu or list is open over the page: it has the keyboard then. */
const layered = () => [...document.querySelectorAll('[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]')].some(layer => layer.getClientRects().length > 0);

function Frame() {
  const workspace = useWorkspace(), { auth, accounts } = useWorkspaceState(), { toast } = useToastStack();
  const path = usePath(), section = sectionOf(path), { theme } = useTheme(), now = useNow();
  const [adding, setAdding] = useState(false);
  const { data: sessions } = useApi(resources.sessions(), 15_000), { data: profiles } = useApi(resources.profiles());
  const live = sessions?.items.filter(item => isLive(item, now)).length ?? 0;
  const switchTo = (next: (typeof accounts)[number]) => { try { workspace.switchTo(next); } catch (error) { toast({ type: 'error', title: 'Could not switch', description: message(error) }); } };

  useEffect(() => {
    const press = (event: KeyboardEvent) => {
      const target = sections[Number(event.key) - 1];
      if (!target || event.metaKey || event.ctrlKey || event.altKey || event.repeat || typing(event.target) || layered()) return;
      event.preventDefault(); navigate(target.href);
    };
    document.addEventListener('keydown', press);
    return () => document.removeEventListener('keydown', press);
  }, []);
  const intended = useRef('');
  /** Asks for a page while the pointer is still on its way to the click. */
  const intend = (event: PointerEvent | FocusEvent) => {
    const to = linkPath(event.target);
    if (to === intended.current) return;
    intended.current = to ?? '';
    if (to && to !== location.pathname) resources.preload(workspace.cache, to);
  };

  const commands = useMemo(() => {
    const icon = (Icon: LucideIcon) => <Icon size={16} />;
    const list: (CommandItem & { run: () => void })[] = [
      { id: 'new-session', label: 'New session', group: 'Start', icon: icon(Plus), keywords: ['browser', 'open', 'start'], run: () => navigate(paths.newSession) },
      { id: 'new-profile', label: 'New profile', group: 'Start', icon: icon(Fingerprint), keywords: ['sign-in', 'cookies', 'create'], run: () => navigate(paths.newProfile) },
      ...sections.map((item, index) => ({ id: `go-${item.key}`, label: item.label, group: 'Go to', icon: icon(item.icon), shortcut: String(index + 1), run: () => navigate(item.href) })),
      ...(sessions?.items ?? []).slice(0, 40).map(item => ({ id: `session-${item.id}`, label: item.name, description: item.description, group: 'Sessions', icon: icon(AppWindow), keywords: [item.id], run: () => navigate(paths.session(item.id)) })),
      ...(profiles?.items ?? []).slice(0, 40).map(item => ({ id: `profile-${item.id}`, label: item.name, description: item.location.name, group: 'Profiles', icon: icon(Fingerprint), keywords: [item.id], run: () => navigate(paths.profile(item.id)) })),
      { id: 'theme', label: theme === 'dark' ? 'Use the light theme' : 'Use the dark theme', group: 'More', icon: icon(theme === 'dark' ? Sun : Moon), run: () => setTheme(theme === 'dark' ? 'light' : 'dark') },
      { id: 'docs', label: 'Documentation', group: 'More', icon: icon(BookOpen), keywords: ['help', 'api', 'cli'], run: () => location.assign('/docs') },
      ...accounts.filter(item => item.identity.id !== auth?.identity.id).map(item => ({ id: `account-${item.identity.id}`, label: `Switch to ${item.identity.name}`, group: 'More', icon: icon(UserRound), run: () => switchTo(item) })),
      { id: 'sign-out', label: 'Sign out', group: 'More', icon: icon(LogOut), run: workspace.signOut },
    ];
    return list;
  }, [sessions, profiles, theme, accounts, auth, workspace]); // eslint-disable-line react-hooks/exhaustive-deps

  return <div className={styles.app} onClick={followLink} onPointerOver={intend} onFocus={intend}>
    <AppShell storageKey="silicon-browser:sidebar" rail commands={commands} commandsPlaceholder="Find a session, profile or page" onCommand={item => commands.find(entry => entry.id === item.id)?.run()}
      brand={<a className={styles.brand} href={paths.sessions}><BrandMark size={22} /><span>Silicon Browser</span></a>}
      brandMark={<a className={styles.brand} href={paths.sessions} aria-label="Silicon Browser"><BrandMark size={22} /></a>}
      nav={<NavList label="Browser">{sections.map(({ key, label, href, icon: Icon }) => <NavItem key={key} href={href} active={section === key} icon={<Icon size={16} />} trailing={key === 'sessions' && live ? <span className={styles.count} aria-label={`${live} live`}>{live}</span> : undefined}>{label}</NavItem>)}</NavList>}
      account={place => <Account place={place} onAdd={() => setAdding(true)} onSwitch={switchTo} />}
      links={elsewhere.map(link => <ButtonLink key={link.href} href={link.href} variant="soft" size="xs">{link.label}</ButtonLink>)}>
      <Page path={path} />
    </AppShell>
    <Dialog open={adding} onOpenChange={open => { if (!open) workspace.cancelSignIn(); setAdding(open); }}>
      <DialogContent title="Add another account" description="Both stay signed in, and you switch between them in the menu."><SignInOptions onDone={() => setAdding(false)} /></DialogContent>
    </Dialog>
  </div>;
}

function Page({ path }: { path: string }) {
  const route = match(path);
  switch (route?.name) {
    case 'sessions': return <Sessions />;
    case 'session': return <Session key={route.id} id={route.id} />;
    case 'live': return <Live key={route.id} id={route.id} />;
    case 'new-session': return <NewSession key="fresh" />;
    case 'start': return <NewSession key={route.id} profileId={route.id} />;
    case 'profiles': return <Profiles />;
    case 'new-profile': return <NewProfile />;
    case 'profile': return <Profile key={route.id} id={route.id} />;
    case 'recordings': return <Recordings />;
    case 'usage': return <Usage />;
    case 'settings': return <Settings />;
    default: return <Screen title="Not found"><EmptyState title="Nothing at this address" description="Check the link, or go back to your sessions." action={<ButtonLink href={paths.sessions}>Your sessions</ButtonLink>} /></Screen>;
  }
}

function Account({ place, onAdd, onSwitch }: { place: AppShellPlace; onAdd: () => void; onSwitch: (next: ReturnType<Workspace['getState']>['accounts'][number]) => void }) {
  const workspace = useWorkspace(), { auth, accounts } = useWorkspaceState(), { closeMenu } = useAppShell(), { theme } = useTheme();
  if (!auth) return null;
  const then = (run: () => void) => () => { closeMenu(); run(); };
  return <AccountMenu name={auth.identity.name} showIdentity={false} presentation={place === 'menu' ? 'list' : 'menu'} label={`Accounts, signed in as ${auth.identity.name}`}>
    {accounts.map(item => <AccountMenuItem key={item.identity.id} icon={<AccountMenuAvatar name={item.identity.name} />} current={item.identity.id === auth.identity.id} description={item.identity.kind === 'carbon' ? 'Carbon' : 'Silicon'}
      onClick={then(() => onSwitch(item))}>{item.identity.name}</AccountMenuItem>)}
    <AccountMenuSeparator />
    <AccountMenuItem icon={<UserRoundPlus size={16} aria-hidden="true" />} onClick={then(onAdd)}>Add another account</AccountMenuItem>
    <AccountMenuItem icon={theme === 'dark' ? <Sun size={16} aria-hidden="true" /> : <Moon size={16} aria-hidden="true" />} onClick={() => setTheme(theme === 'dark' ? 'light' : 'dark')}>{theme === 'dark' ? 'Light theme' : 'Dark theme'}</AccountMenuItem>
    <AccountMenuItem icon={<LogOut size={16} aria-hidden="true" />} onClick={then(workspace.signOut)}>Sign out</AccountMenuItem>
  </AccountMenu>;
}
