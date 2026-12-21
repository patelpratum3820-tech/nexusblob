import { useEffect, useState } from 'react';

/**
 * Tracks browser/Electron document visibility (`document.visibilityState === 'visible'`).
 * Adds `window-hidden` class to `<html>` while hidden or minimized so CSS animations
 * pause immediately and components can suspend background timers.
 */
export function useWindowActive(): boolean {
  const [isVisible, setIsVisible] = useState<boolean>(() => {
    if (typeof document === 'undefined') return true;
    return document.visibilityState !== 'hidden';
  });

  useEffect(() => {
    if (typeof document === 'undefined') return;

    const syncVisibility = () => {
      const visible = document.visibilityState !== 'hidden';
      setIsVisible(visible);
      document.documentElement.classList.toggle('window-hidden', !visible);
    };

    syncVisibility();
    document.addEventListener('visibilitychange', syncVisibility);
    return () => {
      document.removeEventListener('visibilitychange', syncVisibility);
    };
  }, []);

  return isVisible;
}
