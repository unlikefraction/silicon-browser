import { useSyncExternalStore } from 'react';
import { applyTheme, readThemePreference, resolveTheme, saveThemePreference, watchSystemTheme, type ThemePreference } from '@/lib/theme';

const listeners = new Set<() => void>();
export function setTheme(next: ThemePreference) { saveThemePreference(next); applyTheme(next); for (const listener of listeners) listener(); }
/** The theme choice, applied again when the system or another tab changes it. */
export function useTheme() {
  const preference = useSyncExternalStore(listener => {
    const again = () => { applyTheme(readThemePreference()); listener(); };
    listeners.add(listener); const stop = watchSystemTheme(again); window.addEventListener('storage', again);
    return () => { listeners.delete(listener); stop(); window.removeEventListener('storage', again); };
  }, readThemePreference, () => 'system' as const);
  return { preference, theme: resolveTheme(preference) };
}
