import { useCallback, useEffect, useState } from 'react';

export type NexusThemeMode = 'light' | 'dark';

const THEME_STORAGE_KEY = 'nexus-theme';
const THEME_EVENT = 'nexus-theme-change';

function readStoredTheme(): NexusThemeMode {
  try {
    if (typeof window !== 'undefined' && window.localStorage) {
      const val = window.localStorage.getItem(THEME_STORAGE_KEY);
      if (val === 'dark' || val === 'light') return val;
    }
  } catch (_) {}
  return 'light';
}

export function applyThemeClass(mode: NexusThemeMode): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  if (mode === 'dark') {
    root.classList.add('dark');
  } else {
    root.classList.remove('dark');
  }
}

/**
 * Shared visionOS Spatial Glass Light/Dark theme hook.
 * Persists in localStorage and syncs automatically between Main Window and Companion Dynamic Island.
 */
export function useThemeMode() {
  const [theme, setThemeState] = useState<NexusThemeMode>(readStoredTheme);

  useEffect(() => {
    applyThemeClass(theme);
    window.nexusAPI?.companion?.setTheme?.(theme);
  }, [theme]);

  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key === THEME_STORAGE_KEY && (e.newValue === 'light' || e.newValue === 'dark')) {
        setThemeState(e.newValue);
      }
    };
    const onCustom = (e: Event) => {
      const next = (e as CustomEvent<NexusThemeMode>).detail;
      if (next === 'light' || next === 'dark') {
        setThemeState(next);
      }
    };
    window.addEventListener('storage', onStorage);
    window.addEventListener(THEME_EVENT, onCustom);
    return () => {
      window.removeEventListener('storage', onStorage);
      window.removeEventListener(THEME_EVENT, onCustom);
    };
  }, []);

  const setTheme = useCallback((next: NexusThemeMode) => {
    setThemeState(next);
    applyThemeClass(next);
    window.nexusAPI?.companion?.setTheme?.(next);
    try {
      window.localStorage?.setItem(THEME_STORAGE_KEY, next);
      window.dispatchEvent(new CustomEvent(THEME_EVENT, { detail: next }));
    } catch (_) {}
  }, []);

  const toggleTheme = useCallback(() => {
    setTheme(theme === 'dark' ? 'light' : 'dark');
  }, [setTheme, theme]);

  return { theme, setTheme, toggleTheme };
}
