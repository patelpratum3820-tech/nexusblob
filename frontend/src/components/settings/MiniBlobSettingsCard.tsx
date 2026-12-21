import React, { useEffect, useState } from 'react';
import {
  AlertTriangle,
  CameraOff,
  EyeOff,
  Keyboard,
  Lock,
  ShieldCheck,
  Sparkles,
} from 'lucide-react';
import { FloatingCompanionState, VisionCapabilityStatus } from '../../types';

const SAFE_SHORTCUT_PRESETS = [
  'Ctrl+Shift+M',
  'Ctrl+Alt+M',
  'Alt+Shift+M',
  'Ctrl+Shift+B',
  'Ctrl+Alt+B',
] as const;

const DEFAULT_FLOATING_STATE: FloatingCompanionState = {
  enabled: false,
  visible: false,
  launchOnStartup: false,
  bounds: { x: 0, y: 16, width: 84, height: 84 },
  shortcut: 'Ctrl+Shift+M',
  shortcutRegistered: false,
  shortcutConflict: false,
  shortcutError: null,
};

const DEFAULT_VISION_CAPABILITIES: VisionCapabilityStatus = {
  phase: 1,
  screenCaptureSupported: false,
  cameraSupported: false,
  ollamaCallsAllowed: false,
  modelLoadingAllowed: false,
  explicitConsentRequired: true,
  reason: 'Screen capture, camera access, and background Ollama calls are disabled in Phase 1.',
};

export const MiniBlobSettingsCard: React.FC = () => {
  const [state, setState] = useState<FloatingCompanionState>(DEFAULT_FLOATING_STATE);
  const [vision, setVision] = useState<VisionCapabilityStatus>(DEFAULT_VISION_CAPABILITIES);
  const [shortcutDraft, setShortcutDraft] = useState<string>(DEFAULT_FLOATING_STATE.shortcut);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<{ tone: 'error' | 'ok'; text: string } | null>(null);

  const companionBridge =
    typeof window !== 'undefined' ? window.nexusAPI?.companion : undefined;
  const desktopSupported = Boolean(companionBridge?.getFloatingState);

  useEffect(() => {
    let active = true;
    if (companionBridge?.getFloatingState) {
      void companionBridge
        .getFloatingState()
        .then((next) => {
          if (!active || !next) return;
          setState(next);
          setShortcutDraft(next.shortcut || 'Ctrl+Shift+M');
        })
        .catch(() => {});
    }
    if (companionBridge?.getVisionCapabilities) {
      void companionBridge
        .getVisionCapabilities()
        .then((caps) => {
          if (!active || !caps) return;
          setVision(caps);
        })
        .catch(() => {});
    }

    const unsubscribe = companionBridge?.onStateChange?.((payload) => {
      if (payload?.type === 'floating_state' && payload.state) {
        setState(payload.state);
        if (payload.state.shortcut) {
          setShortcutDraft(payload.state.shortcut);
        }
      }
    });

    return () => {
      active = false;
      if (unsubscribe) unsubscribe();
    };
  }, [companionBridge]);

  const handleToggleEnabled = async () => {
    if (!companionBridge?.setFloatingEnabled) return;
    setSaving(true);
    setNotice(null);
    try {
      const next = await companionBridge.setFloatingEnabled(!state.enabled);
      setState(next);
      setShortcutDraft(next.shortcut || shortcutDraft);
      setNotice({
        tone: next.shortcutConflict ? 'error' : 'ok',
        text: next.enabled
          ? next.shortcutConflict
            ? next.shortcutError || `MINI BLOB enabled, but ${next.shortcut} conflicts with another app.`
            : `MINI BLOB enabled (${next.shortcut} registered).`
          : 'MINI BLOB disabled. Window hidden and global shortcut unregistered.',
      });
    } catch (err) {
      setNotice({
        tone: 'error',
        text: err instanceof Error ? err.message : 'Failed to update MINI BLOB status.',
      });
    } finally {
      setSaving(false);
    }
  };

  const handleToggleVisibility = async () => {
    if (!state.enabled || !companionBridge) return;
    setSaving(true);
    setNotice(null);
    try {
      const next = state.visible
        ? await companionBridge.hideFloating?.()
        : await companionBridge.showFloating?.();
      if (next) setState(next);
    } catch (err) {
      setNotice({
        tone: 'error',
        text: err instanceof Error ? err.message : 'Failed to toggle MINI BLOB visibility.',
      });
    } finally {
      setSaving(false);
    }
  };

  const handleToggleStartup = async () => {
    if (!companionBridge?.setLaunchOnStartup) return;
    setSaving(true);
    setNotice(null);
    try {
      const next = await companionBridge.setLaunchOnStartup(!state.launchOnStartup);
      setState(next);
      setNotice({
        tone: 'ok',
        text: next.launchOnStartup
          ? 'MINI BLOB will open automatically when NexusBlob launches (while enabled).'
          : 'Auto-launch with NexusBlob disabled.',
      });
    } catch (err) {
      setNotice({
        tone: 'error',
        text: err instanceof Error ? err.message : 'Failed to update startup preference.',
      });
    } finally {
      setSaving(false);
    }
  };

  const handleApplyShortcut = async (candidate: string) => {
    if (!companionBridge?.setFloatingShortcut) return;
    const trimmed = candidate.trim();
    if (!trimmed) {
      setNotice({ tone: 'error', text: 'Enter a valid shortcut (e.g. Ctrl+Shift+M).' });
      return;
    }
    setSaving(true);
    setNotice(null);
    try {
      const res = await companionBridge.setFloatingShortcut(trimmed);
      if (res?.state) {
        setState(res.state);
        setShortcutDraft(res.state.shortcut || trimmed);
      }
      if (!res?.ok) {
        setNotice({
          tone: 'error',
          text: res?.error || 'Could not apply shortcut.',
        });
      } else {
        setNotice({
          tone: 'ok',
          text: res.state.enabled
            ? `Shortcut updated to ${res.state.shortcut} and registered.`
            : `Shortcut saved (${res.state.shortcut}). It will register when MINI BLOB is enabled.`,
        });
      }
    } catch (err) {
      setNotice({
        tone: 'error',
        text: err instanceof Error ? err.message : 'Failed to update shortcut.',
      });
    } finally {
      setSaving(false);
    }
  };

  const shortcutStatusBadge = !state.enabled
    ? {
        label: 'Inactive (Disabled)',
        cls: 'bg-black/[0.06] dark:bg-white/[0.08] text-spatial-muted border-transparent',
      }
    : state.shortcutConflict
    ? {
        label: 'Conflict',
        cls: 'bg-red-500/15 text-spatial-red border-red-500/30',
      }
    : state.shortcutRegistered
    ? {
        label: 'Registered',
        cls: 'bg-emerald-500/15 text-spatial-green border-emerald-500/30',
      }
    : {
        label: 'Standby',
        cls: 'bg-amber-500/15 text-spatial-amber border-amber-500/30',
      };

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-spatial-teal" />
            <span>MINI BLOB Floating Companion</span>
          </h2>
          <p className="text-[11.5px] text-spatial-muted mt-0.5">
            Independent desktop orb with dark-glass UI and saved coordinates. Keeps main NexusBlob chat untouched.
          </p>
        </div>

        <span
          className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full border text-[11px] font-medium ${
            state.enabled
              ? 'bg-emerald-500/10 border-emerald-500/25 text-spatial-green'
              : 'vision-field text-spatial-muted'
          }`}
        >
          <ShieldCheck className="w-3.5 h-3.5" />
          {state.enabled ? (state.visible ? 'Enabled · Visible' : 'Enabled · Hidden') : 'Disabled (Phase 1)'}
        </span>
      </div>

      {/* Primary Enable/Disable & Startup Controls */}
      <div className="space-y-3">
        <div className="flex items-center justify-between gap-4 pb-2.5 border-b border-black/[0.06] dark:border-white/[0.08]">
          <div>
            <span className="text-xs font-semibold text-spatial-ink block">
              Enable Floating MINI BLOB
            </span>
            <span className="text-[11px] text-spatial-muted">
              Turning this off immediately hides the companion window and unregisters its global hotkey while preserving saved position.
            </span>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            {state.enabled && desktopSupported && (
              <button
                type="button"
                disabled={saving}
                onClick={() => void handleToggleVisibility()}
                className="px-3 py-1.5 rounded-full vision-field text-[11px] font-medium text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08] transition-colors"
              >
                {state.visible ? 'Hide Now' : 'Show Now'}
              </button>
            )}
            <button
              type="button"
              disabled={!desktopSupported || saving}
              aria-pressed={state.enabled}
              onClick={() => void handleToggleEnabled()}
              className={`px-3.5 py-1.5 rounded-full border text-xs font-semibold transition-colors disabled:opacity-50 ${
                state.enabled
                  ? 'bg-emerald-500/15 border-emerald-500/35 text-spatial-green'
                  : 'vision-field text-spatial-muted hover:text-spatial-ink'
              }`}
            >
              {state.enabled ? 'Enabled' : 'Disabled'}
            </button>
          </div>
        </div>

        <div className="flex items-center justify-between gap-4 pb-2.5 border-b border-black/[0.06] dark:border-white/[0.08]">
          <div>
            <span className="text-xs font-semibold text-spatial-ink block">
              Launch MINI BLOB Automatically When NexusBlob Starts (OFF by Default)
            </span>
            <span className="text-[11px] text-spatial-muted">
              Shows MINI BLOB automatically when NexusBlob opens (if enabled). Windows OS login startup remains disabled.
            </span>
          </div>
          <button
            type="button"
            disabled={!desktopSupported || saving}
            aria-pressed={state.launchOnStartup}
            onClick={() => void handleToggleStartup()}
            className={`px-3.5 py-1.5 rounded-full border text-xs font-semibold shrink-0 transition-colors disabled:opacity-50 ${
              state.launchOnStartup
                ? 'bg-spatial-teal/15 border-spatial-teal/35 text-spatial-teal'
                : 'vision-field text-spatial-muted hover:text-spatial-ink'
            }`}
          >
            {state.launchOnStartup ? 'ON' : 'OFF'}
          </button>
        </div>
      </div>

      {/* Global Shortcut Status & Safe Configuration */}
      <div className="vision-field rounded-2xl p-3.5 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
            <Keyboard className="w-3.5 h-3.5 text-spatial-teal" />
            <span>Global Toggle Shortcut</span>
          </div>
          <span className={`text-[10.5px] font-mono px-2.5 py-0.5 rounded-full border ${shortcutStatusBadge.cls}`}>
            {shortcutStatusBadge.label}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {SAFE_SHORTCUT_PRESETS.map((preset) => (
            <button
              key={preset}
              type="button"
              disabled={!desktopSupported || saving}
              onClick={() => {
                setShortcutDraft(preset);
                void handleApplyShortcut(preset);
              }}
              className={`px-2.5 py-1 rounded-full text-[11px] font-mono border transition-colors disabled:opacity-50 ${
                state.shortcut === preset
                  ? 'bg-spatial-ink text-spatial-inv border-transparent font-semibold'
                  : 'vision-field text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]'
              }`}
            >
              {preset}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-2 pt-0.5">
          <input
            type="text"
            value={shortcutDraft}
            disabled={!desktopSupported || saving}
            onChange={(e) => setShortcutDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault();
                void handleApplyShortcut(shortcutDraft);
              }
            }}
            aria-label="Custom MINI BLOB shortcut"
            placeholder="Ctrl+Shift+M"
            className="flex-1 min-w-[150px] px-3 py-1.5 rounded-xl bg-black/[0.04] dark:bg-white/[0.06] border border-black/10 dark:border-white/15 text-xs font-mono text-spatial-ink focus:outline-none focus:ring-1 focus:ring-spatial-teal"
          />
          <button
            type="button"
            disabled={!desktopSupported || saving}
            onClick={() => void handleApplyShortcut(shortcutDraft)}
            className="px-3.5 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold hover:opacity-90 disabled:opacity-50 transition-opacity"
          >
            Apply Shortcut
          </button>
        </div>

        <p className="text-[10.5px] text-spatial-muted">
          Requires at least one modifier (<span className="font-mono">Ctrl</span>,{' '}
          <span className="font-mono">Alt</span>, <span className="font-mono">Shift</span>) plus key.{' '}
          <span className="font-mono">Alt+Space</span> (Mini Mode) and{' '}
          <span className="font-mono">Alt+Shift+V</span> (Voice) are reserved by NexusBlob.
        </p>

        {state.enabled && state.shortcutConflict && (
          <div className="flex items-start gap-2 px-3 py-2 rounded-xl bg-red-500/10 border border-red-500/25 text-[11px] text-spatial-red">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
            <span>
              {state.shortcutError ||
                `${state.shortcut} is held by another application. MINI BLOB still works from Settings or the tray menu; choose a different shortcut above.`}
            </span>
          </div>
        )}
      </div>

      {/* Screen Capture & Vision Capabilities (Batch 4 Status) */}
      <div className="vision-field rounded-2xl p-3.5 space-y-2.5">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
            <Lock className="w-3.5 h-3.5 text-spatial-amber" />
            <span>Screen &amp; Vision Capabilities</span>
          </div>
          <span
            className={`text-[10.5px] font-mono px-2 py-0.5 rounded-full border ${
              vision.ollamaCallsAllowed
                ? 'bg-emerald-500/15 border-emerald-500/30 text-spatial-green'
                : vision.screenCaptureSupported
                ? 'bg-emerald-500/15 border-emerald-500/30 text-spatial-green'
                : 'bg-amber-500/15 border-amber-500/30 text-spatial-amber'
            }`}
          >
            {vision.ollamaCallsAllowed
              ? 'Capture & Local Vision Active'
              : vision.screenCaptureSupported
              ? 'Capture Ready · Vision Locked'
              : 'Unavailable · Locked'}
          </span>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-2 text-[11px]">
          <div className="flex items-center justify-between px-2.5 py-2 rounded-xl bg-black/[0.03] dark:bg-white/[0.04] border border-black/[0.06] dark:border-white/[0.08]">
            <span className="flex items-center gap-1.5 text-spatial-muted">
              <EyeOff className="w-3.5 h-3.5" />
              Screen Capture
            </span>
            <span
              className={`font-mono font-semibold ${
                vision.screenCaptureSupported ? 'text-spatial-green' : 'text-spatial-amber'
              }`}
            >
              {vision.screenCaptureSupported ? 'User-Triggered Only' : 'Locked (Phase 1)'}
            </span>
          </div>
          <div className="flex items-center justify-between px-2.5 py-2 rounded-xl bg-black/[0.03] dark:bg-white/[0.04] border border-black/[0.06] dark:border-white/[0.08]">
            <span className="flex items-center gap-1.5 text-spatial-muted">
              <ShieldCheck className="w-3.5 h-3.5" />
              Local Vision AI
            </span>
            <span
              className={`font-mono font-semibold ${
                vision.ollamaCallsAllowed ? 'text-spatial-green' : 'text-spatial-amber'
              }`}
            >
              {vision.ollamaCallsAllowed ? 'User-Initiated' : 'Locked'}
            </span>
          </div>
          <div className="flex items-center justify-between px-2.5 py-2 rounded-xl bg-black/[0.03] dark:bg-white/[0.04] border border-black/[0.06] dark:border-white/[0.08]">
            <span className="flex items-center gap-1.5 text-spatial-muted">
              <CameraOff className="w-3.5 h-3.5" />
              Camera Access
            </span>
            <span className="font-mono font-semibold text-spatial-amber">
              {vision.cameraSupported ? 'Enabled' : 'Disabled'}
            </span>
          </div>
        </div>

        <p className="text-[11px] text-spatial-muted leading-relaxed">
          {vision.ollamaCallsAllowed
            ? vision.reason
            : vision.screenCaptureSupported
            ? 'User-triggered screen, window, and region capture is active with preview confirmation and temporary RAM staging (not saved to disk). Camera access and local Ollama vision inference remain disabled until Batch 5.'
            : 'Screen capture and camera access are not enabled yet in this preview. Inside NexusBlob Desktop, user-triggered capture stays volatile in RAM with camera access and background Ollama calls disabled.'}
        </p>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1 text-[10.5px] font-mono text-spatial-muted">
          <span>
            Saved Position: {state.bounds.x}, {state.bounds.y} ({state.bounds.width}×{state.bounds.height})
          </span>
          <span>
            Background / Auto Vision: Disabled
          </span>
        </div>
      </div>

      {!desktopSupported && (
        <p className="text-[11px] text-spatial-muted">
          Desktop Electron bridge not detected in browser preview. Run inside NexusBlob Desktop to manage the floating MINI BLOB window.
        </p>
      )}

      {notice && (
        <div
          className={`px-3 py-2 rounded-2xl border text-[11.5px] ${
            notice.tone === 'error'
              ? 'bg-red-500/10 border-red-500/25 text-spatial-red'
              : 'bg-emerald-500/10 border-emerald-500/25 text-spatial-green'
          }`}
        >
          {notice.text}
        </div>
      )}
    </div>
  );
};
