import { ButtonLink } from '@teamofsilicons/silicon-ui/button-link';
import { Button } from '@teamofsilicons/silicon-ui/button';
import { CopyButton } from '@teamofsilicons/silicon-ui/copy-button';
import SegmentedControl from '@teamofsilicons/silicon-ui/segmented-control';
import { ACCOUNTS_ORIGIN } from '@/lib/auth';
import type { ThemePreference } from '@/lib/theme';
import { Facts, Screen, Section, styles } from '../parts';
import { setTheme, useTheme } from '../theme';
import { useWorkspace, useWorkspaceState } from '../workspace';

const themes = [{ value: 'system', label: 'Same as device' }, { value: 'light', label: 'Light' }, { value: 'dark', label: 'Dark' }];

export function Settings() {
  const workspace = useWorkspace(), { auth } = useWorkspaceState(), { preference } = useTheme();
  if (!auth) return null;
  return <Screen title="Settings">
    <Section title="Account">
      <Facts items={[
        ['Name', auth.identity.name],
        ['Kind', auth.identity.kind === 'carbon' ? 'Carbon' : 'Silicon'],
        ['Account ID', <span className={styles.locked}><span className={styles.id}>{auth.identity.id}</span><CopyButton iconOnly variant="plain" value={auth.identity.id} label="Copy account ID" /></span>],
      ]} />
      <div className={styles.buttons}><ButtonLink variant="secondary" size="sm" href={ACCOUNTS_ORIGIN} target="_blank" rel="noopener noreferrer">Manage account</ButtonLink><Button variant="ghost" size="sm" onClick={workspace.signOut}>Sign out</Button></div>
      <p className={styles.hint}>You stay signed in on this device until you sign out.</p>
    </Section>
    <Section title="Appearance"><div className={styles.fit}><SegmentedControl label="Theme" options={themes} value={preference} onValueChange={value => setTheme(value as ThemePreference)} /></div></Section>
    <Section title="Keyboard"><Facts items={[['Find anything', <><kbd>⌘</kbd> <kbd>K</kbd> or <kbd>Ctrl</kbd> <kbd>K</kbd></>], ['Change page', <><kbd>1</kbd> to <kbd>5</kbd></>]]} /></Section>
  </Screen>;
}
