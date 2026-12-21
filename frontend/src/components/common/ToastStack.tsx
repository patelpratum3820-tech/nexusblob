import React, { useCallback, useEffect, useRef, useState } from 'react';
import { AlertTriangle, CheckCircle2, Info, X } from 'lucide-react';

export type NexusToastTone = 'success' | 'info' | 'warning' | 'error';

export interface NexusToastInput {
  title: string;
  detail?: string;
  tone?: NexusToastTone;
  durationMs?: number;
}

interface ToastEntry extends NexusToastInput {
  id: string;
  tone: NexusToastTone;
  leaving: boolean;
}

const TOAST_EVENT = 'nexus:toast';
const DEFAULT_STAY_MS = 3000;
const EXIT_ANIM_MS = 240;

export function emitNexusToast(payload: NexusToastInput): void {
  if (typeof window === 'undefined' || typeof CustomEvent === 'undefined') return;
  window.dispatchEvent(new CustomEvent<NexusToastInput>(TOAST_EVENT, { detail: payload }));
}

interface ToastStackProps {
  isWindowVisible?: boolean;
}

export const ToastStack: React.FC<ToastStackProps> = ({ isWindowVisible = true }) => {
  const [toasts, setToasts] = useState<ToastEntry[]>([]);
  const timersRef = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());

  const clearTimersFor = useCallback((id: string) => {
    const t = timersRef.current.get(id);
    if (t) {
      clearTimeout(t);
      timersRef.current.delete(id);
    }
  }, []);

  const dismissToast = useCallback(
    (id: string) => {
      clearTimersFor(id);
      setToasts((prev) => prev.map((item) => (item.id === id ? { ...item, leaving: true } : item)));
      const removeTimer = setTimeout(() => {
        timersRef.current.delete(`${id}:rm`);
        setToasts((prev) => prev.filter((item) => item.id !== id));
      }, EXIT_ANIM_MS);
      timersRef.current.set(`${id}:rm`, removeTimer);
    },
    [clearTimersFor]
  );

  useEffect(() => {
    if (typeof window === 'undefined') return;
    const handleToast = (ev: Event) => {
      const detail = (ev as CustomEvent<NexusToastInput>).detail;
      if (!detail?.title) return;
      const id = `toast_${Date.now()}_${Math.random().toString(16).slice(2, 7)}`;
      const entry: ToastEntry = {
        id,
        title: detail.title,
        detail: detail.detail,
        tone: detail.tone || 'info',
        durationMs: Math.min(4000, Math.max(1800, detail.durationMs ?? DEFAULT_STAY_MS)),
        leaving: false,
      };
      setToasts((prev) => [...prev.slice(-2), entry]);
    };

    window.addEventListener(TOAST_EVENT, handleToast);
    return () => {
      window.removeEventListener(TOAST_EVENT, handleToast);
      for (const t of timersRef.current.values()) clearTimeout(t);
      timersRef.current.clear();
    };
  }, []);

  // Schedule auto-dismiss (~3s) only while window is active/visible; zero background timers when hidden
  useEffect(() => {
    if (!isWindowVisible) {
      for (const id of Array.from(timersRef.current.keys())) {
        if (!id.endsWith(':rm')) clearTimersFor(id);
      }
      return;
    }

    for (const t of toasts) {
      if (!t.leaving && !timersRef.current.has(t.id)) {
        const timer = setTimeout(() => {
          dismissToast(t.id);
        }, t.durationMs ?? DEFAULT_STAY_MS);
        timersRef.current.set(t.id, timer);
      }
    }
  }, [toasts, isWindowVisible, clearTimersFor, dismissToast]);

  if (toasts.length === 0) return null;

  return (
    <div
      aria-live="polite"
      className="fixed bottom-4 right-4 z-50 flex flex-col gap-2 max-w-sm w-[calc(100vw-2rem)] pointer-events-none"
    >
      {toasts.map((t) => {
        const toneColor =
          t.tone === 'success'
            ? 'text-spatial-green'
            : t.tone === 'warning'
            ? 'text-spatial-amber'
            : t.tone === 'error'
            ? 'text-spatial-red'
            : 'text-spatial-teal';
        const Icon = t.tone === 'success' ? CheckCircle2 : t.tone === 'info' ? Info : AlertTriangle;
        return (
          <div
            key={t.id}
            role="status"
            className={`pointer-events-auto vision-pill rounded-2xl px-3.5 py-2.5 flex items-start gap-2.5 shadow-lg ${
              t.leaving ? 'nx-toast-exit' : 'nx-toast-enter'
            }`}
          >
            <Icon className={`w-4 h-4 shrink-0 mt-0.5 ${toneColor}`} />
            <div className="min-w-0 flex-1 text-xs">
              <div className="font-semibold text-spatial-ink truncate">{t.title}</div>
              {t.detail && <div className="text-[11px] text-spatial-muted line-clamp-2 mt-0.5">{t.detail}</div>}
            </div>
            <button
              type="button"
              onClick={() => dismissToast(t.id)}
              className="p-0.5 rounded-full text-spatial-muted hover:text-spatial-ink shrink-0"
              aria-label="Dismiss notification"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
};
