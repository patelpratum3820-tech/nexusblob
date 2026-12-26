import React, { useEffect, useState } from 'react';
import { CheckCircle2, Clock, Eye, FolderOpen, Globe, Monitor, Play, Plus, RefreshCw, RotateCcw, ShieldCheck, Sparkles, Terminal, Trash2, Zap } from 'lucide-react';
import { api } from '../../services/api';
import { emitNexusToast } from '../common/ToastStack';
import { AppMapsInspectorPanel } from './AppMapsInspectorPanel';
import { AssistantOneBoxPanel } from './AssistantOneBoxPanel';
import { ComputerControlCard } from './ComputerControlCard';
import { ExperienceLearningPanel } from './ExperienceLearningPanel';
import { LearningLabPanel } from './LearningLabPanel';
import { RecoveryCenterCard } from './RecoveryCenterCard';
import { UniversalSkillRunnerPanel } from './UniversalSkillRunnerPanel';
import { WorkflowsCard } from './WorkflowsCard';
import {
  ActivityTimelineItem,
  CustomAllowlistApp,
  DesktopInspectResponse,
  DesktopWindowInfo,
  FileUndoBatch,
  Level2ActionLog,
  RoutineSuggestionItem,
  SavedRoutineItem,
} from '../../types';

export const ActionLogView: React.FC = () => {
  const [timeline, setTimeline] = useState<ActivityTimelineItem[]>([]);
  const [logs, setLogs] = useState<Level2ActionLog[]>([]);
  const [undoBatches, setUndoBatches] = useState<FileUndoBatch[]>([]);
  const [desktopWindows, setDesktopWindows] = useState<DesktopWindowInfo[]>([]);
  const [inspectedWindow, setInspectedWindow] = useState<DesktopInspectResponse | null>(null);
  const [allowlist, setAllowlist] = useState<{
    apps: { id: string; display: string }[];
    custom_apps?: CustomAllowlistApp[];
    folders: string[];
    trusted_hosts?: { session: string[]; always: string[] };
  }>({
    apps: [],
    custom_apps: [],
    folders: [],
    trusted_hosts: { session: [], always: [] },
  });
  const [loading, setLoading] = useState(false);
  const [customNotice, setCustomNotice] = useState<string | null>(null);
  const [undoingId, setUndoingId] = useState<number | null>(null);
  const [routines, setRoutines] = useState<SavedRoutineItem[]>([]);
  const [routineSuggestions, setRoutineSuggestions] = useState<RoutineSuggestionItem[]>([]);
  const [runningRoutineId, setRunningRoutineId] = useState<string | null>(null);

  const refreshAll = async () => {
    setLoading(true);
    try {
      const [tl, l, a, u, w, rt] = await Promise.all([
        api.actions.timeline(100),
        api.actions.logs(100),
        api.actions.allowlist(),
        api.actions.undoBatches(20),
        api.actions.desktopWindows(25),
        api.actions.routines(),
      ]);
      setTimeline(tl);
      setLogs(l);
      setAllowlist(a);
      setUndoBatches(u);
      setDesktopWindows(w);
      setRoutines(rt?.routines || []);
      setRoutineSuggestions(rt?.suggestions || []);
    } finally {
      setLoading(false);
    }
  };

  const handleApproveSuggestion = async (s: RoutineSuggestionItem) => {
    setCustomNotice(null);
    try {
      await api.actions.approveRoutine({
        name: s.name,
        steps: s.steps,
        time_bucket: s.time_bucket,
        pattern_key: s.pattern_key,
      });
      setCustomNotice(`Approved routine "${s.name}".`);
      emitNexusToast({ title: 'Routine approved', detail: s.name, tone: 'success' });
      await refreshAll();
    } catch (err: any) {
      const msg = err?.message || 'Could not approve routine.';
      setCustomNotice(msg);
      emitNexusToast({ title: 'Routine approval failed', detail: msg, tone: 'error' });
    }
  };

  const handleDismissSuggestion = async (s: RoutineSuggestionItem) => {
    try {
      await api.actions.dismissRoutine(s.pattern_key, s.name, s.time_bucket);
      await refreshAll();
    } catch (_) {}
  };

  const handleRunRoutine = async (r: SavedRoutineItem) => {
    setCustomNotice(null);
    setRunningRoutineId(r.id);
    try {
      const res = await api.actions.runRoutine(r.id);
      setCustomNotice(res.reply);
      emitNexusToast({ title: `Routine ran: ${r.name}`, detail: res.reply, tone: 'success' });
      await refreshAll();
    } catch (err: any) {
      const msg = err?.message || 'Could not run routine.';
      setCustomNotice(msg);
      emitNexusToast({ title: 'Routine failed', detail: msg, tone: 'error' });
    } finally {
      setRunningRoutineId(null);
    }
  };

  const handleDeleteRoutine = async (id: string) => {
    try {
      await api.actions.deleteRoutine(id);
      await refreshAll();
    } catch (_) {}
  };

  const handleUndoTimeline = async (eventId: number) => {
    setCustomNotice(null);
    setUndoingId(eventId);
    try {
      const res = await api.actions.undoTimelineEvent(eventId);
      setCustomNotice(res.reply);
      emitNexusToast({ title: 'Action undone', detail: res.reply, tone: 'info' });
      await refreshAll();
    } catch (err: any) {
      const msg = err?.message || 'Could not undo this action.';
      setCustomNotice(msg);
      emitNexusToast({ title: 'Undo unavailable', detail: msg, tone: 'warning' });
    } finally {
      setUndoingId(null);
    }
  };

  const handleInspectDesktopWindow = async (hwnd: number) => {
    setCustomNotice(null);
    try {
      const res = await api.actions.desktopInspect(hwnd);
      setInspectedWindow(res);
    } catch (err: any) {
      setCustomNotice(err?.message || 'Could not inspect desktop window.');
    }
  };

  const handleUndoBatch = async (batchId: string) => {
    setCustomNotice(null);
    try {
      const res = await api.actions.undoBatch(batchId);
      setCustomNotice(res.reply);
      emitNexusToast({ title: 'File batch restored', detail: res.reply, tone: 'info' });
      await refreshAll();
    } catch (err: any) {
      const msg = err?.message || 'Could not undo batch.';
      setCustomNotice(msg);
      emitNexusToast({ title: 'Batch undo failed', detail: msg, tone: 'error' });
    }
  };

  const handleAddCustomApp = async () => {
    setCustomNotice(null);
    if (!window.nexusAPI?.system?.pickExecutable) {
      setCustomNotice('Native .exe picker requires NEXUS desktop shell.');
      return;
    }
    const picked = await window.nexusAPI.system.pickExecutable();
    if (!picked) return;
    if (picked.error || !picked.executablePath) {
      setCustomNotice(picked.error || 'Could not select executable.');
      return;
    }
    try {
      const saved = await api.actions.addCustomApp(picked.displayName || 'Custom App', picked.executablePath);
      setCustomNotice(`Added "${saved.display_name}" to allowlist.`);
      emitNexusToast({ title: 'App added to allowlist', detail: saved.display_name, tone: 'success' });
      await refreshAll();
    } catch (err: any) {
      setCustomNotice(err.message || 'Could not add custom application.');
    }
  };

  const handleDeleteCustomApp = async (id: string) => {
    try {
      await api.actions.removeCustomApp(id);
      await refreshAll();
    } catch (_) {}
  };

  const handleRevokeHost = async (host: string) => {
    try {
      await api.actions.revokeTrustedHost(host);
      await refreshAll();
    } catch (_) {}
  };

  useEffect(() => {
    void refreshAll();
  }, []);

  return (
    <div className="h-full overflow-y-auto px-5 py-5 sm:px-7 sm:py-6 select-none">
      <div className="max-w-5xl mx-auto space-y-5">
        {/* Header */}
        <div className="pb-4 border-b border-black/10 dark:border-white/10 flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2.5 text-spatial-ink">
              <div className="w-8 h-8 rounded-2xl bg-black/[0.06] dark:bg-white/[0.08] flex items-center justify-center text-spatial-teal">
                <Zap className="w-4 h-4" />
              </div>
              <h1 className="text-[19px] font-semibold tracking-tight">Level 2 Action Log & Allowlist</h1>
            </div>
            <p className="text-[12.5px] text-spatial-muted mt-1">
              Visible audit trail of allowlisted apps, folders, and web actions triggered directly from your messages.
            </p>
          </div>

          <button
            type="button"
            onClick={() => void refreshAll()}
            disabled={loading}
            className="flex items-center gap-1.5 px-3.5 py-2 rounded-full vision-field hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-xs font-medium text-spatial-ink transition-colors"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            <span>Refresh</span>
          </button>
        </div>

        {/* Live Win32 Mouse & Keyboard Control (Rust SendInput) */}
        <ComputerControlCard />

        {/* One-Box Natural Language -> Skill Proposal -> Explicit Approval */}
        <AssistantOneBoxPanel />

        {/* Universal Skill Runner & Local Learning Lab */}
        <UniversalSkillRunnerPanel />
        <AppMapsInspectorPanel />
        <LearningLabPanel />

        {/* Persistent Experience-Based Learning & Explainable Task Timeline */}
        <ExperienceLearningPanel />

        {/* Recovery Center & Saved Adaptive Workflows */}
        <RecoveryCenterCard />
        <WorkflowsCard />

        {/* Batch 8: Timeline-Mined One-Click Routines */}
        <div className="vision-pill rounded-3xl p-5 space-y-3 nx-reveal" style={{ '--nx-delay': '40ms' } as React.CSSProperties}>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
              <Sparkles className="w-4 h-4 text-spatial-teal" />
              <span>One-Click Routines (From Activity Timeline Only)</span>
            </div>
            <span className="text-[11px] text-spatial-muted">
              Suggested from repeated NEXUS actions · Never runs without your click
            </span>
          </div>

          {routineSuggestions.length > 0 && (
            <div className="space-y-2">
              <span className="text-[10.5px] font-semibold uppercase tracking-wider text-spatial-amber block">
                Suggested Patterns ({routineSuggestions.length})
              </span>
              {routineSuggestions.map((s) => (
                <div
                  key={s.pattern_key}
                  className="rounded-2xl bg-amber-500/10 border border-amber-500/25 p-3 flex flex-wrap items-center justify-between gap-3 text-xs"
                >
                  <div className="min-w-0">
                    <div className="font-semibold text-spatial-ink">{s.name}</div>
                    <div className="text-[11px] text-spatial-muted">
                      Seen {s.days_observed} days ({s.time_bucket}) · Steps: {s.steps.map((st) => st.display).join(' -> ')}
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    <button
                      type="button"
                      onClick={() => void handleDismissSuggestion(s)}
                      className="px-3 py-1 rounded-full vision-field text-[11px] text-spatial-muted hover:text-spatial-ink"
                    >
                      Dismiss
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleApproveSuggestion(s)}
                      className="inline-flex items-center gap-1 px-3 py-1 rounded-full bg-emerald-500/15 hover:bg-emerald-500/25 border border-emerald-500/30 text-spatial-green text-[11px] font-semibold"
                    >
                      <CheckCircle2 className="w-3 h-3" />
                      <span>Approve Routine</span>
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}

          {routines.length === 0 ? (
            <div className="text-xs text-spatial-muted">
              No saved routines yet. When you repeat apps or folders across days, NEXUS suggests an allowlisted one-click routine here.
            </div>
          ) : (
            <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
              {routines.map((r) => (
                <div key={r.id} className="vision-field rounded-2xl p-3 flex items-center justify-between gap-2.5 text-xs">
                  <div className="min-w-0">
                    <div className="font-semibold text-spatial-ink truncate">{r.name}</div>
                    <div className="text-[10.5px] text-spatial-muted truncate">
                      {r.steps.map((st) => st.display).join(' + ')} · Runs: {r.run_count}
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5 shrink-0">
                    <button
                      type="button"
                      disabled={runningRoutineId === r.id}
                      onClick={() => void handleRunRoutine(r)}
                      className="inline-flex items-center gap-1 px-3 py-1 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold hover:opacity-90 disabled:opacity-50"
                    >
                      <Play className="w-3 h-3" />
                      <span>{runningRoutineId === r.id ? 'Running...' : 'Run'}</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleDeleteRoutine(r.id)}
                      className="p-1 text-spatial-muted hover:text-spatial-red"
                      title="Delete routine"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Unified Activity Timeline (Undoable / Can't undo) */}
        <div className="vision-pill rounded-3xl overflow-hidden nx-reveal" style={{ '--nx-delay': '90ms' } as React.CSSProperties}>
          <div className="px-5 py-3 border-b border-black/10 dark:border-white/10 flex flex-wrap items-center justify-between gap-2 text-xs text-spatial-muted">
            <span className="font-semibold text-spatial-ink flex items-center gap-1.5">
              <Clock className="w-4 h-4 text-spatial-teal" />
              Activity Timeline ({timeline.length})
            </span>
            <span className="text-[11px] font-medium text-spatial-green">
              Undoable / Can&apos;t undo per action · Bounded retention
            </span>
          </div>

          {timeline.length === 0 ? (
            <div className="p-6 text-center text-xs text-spatial-muted">
              No timeline events recorded yet. Actions you trigger in Chat, Memory, Projects, or Research appear here.
            </div>
          ) : (
            <div className="divide-y divide-black/10 dark:divide-white/10 max-h-80 overflow-y-auto">
              {timeline.map((item, idx) => (
                <div
                  key={item.id}
                  className="px-5 py-2.5 flex flex-wrap items-center justify-between gap-3 text-xs nx-reveal"
                  style={{ '--nx-delay': `${Math.min(idx, 5) * 60}ms` } as React.CSSProperties}
                >
                  <div className="flex items-center gap-2.5 min-w-0 flex-1">
                    <span
                      className={`text-[10px] font-mono uppercase px-2.5 py-0.5 rounded-full border shrink-0 font-semibold ${
                        item.action === 'rejected'
                          ? 'bg-red-500/10 text-spatial-red border-red-500/25'
                          : 'bg-sky-500/10 text-spatial-teal border-sky-500/25'
                      }`}
                    >
                      {item.action}
                    </span>
                    <div className="min-w-0">
                      <div className="font-mono text-spatial-ink truncate">{item.target}</div>
                      <div className="text-[11px] text-spatial-muted truncate">{item.result}</div>
                    </div>
                  </div>

                  <div className="flex items-center gap-2.5 shrink-0 text-[11px]">
                    <span className="font-mono text-spatial-muted hidden sm:inline">{item.created_at}</span>
                    {item.undoable ? (
                      <button
                        type="button"
                        disabled={undoingId === item.id}
                        onClick={() => void handleUndoTimeline(item.id)}
                        className="inline-flex items-center gap-1 px-3 py-1 rounded-full bg-amber-500/15 hover:bg-amber-500/25 border border-amber-500/30 text-spatial-amber font-semibold disabled:opacity-50"
                      >
                        <RotateCcw className="w-3 h-3" />
                        <span>{undoingId === item.id ? 'Undoing...' : 'Undoable · Undo'}</span>
                      </button>
                    ) : (
                      <span
                        className={`px-2.5 py-0.5 rounded-full font-medium border ${
                          item.undo_label === 'Undone'
                            ? 'bg-emerald-500/10 border-emerald-500/25 text-spatial-green'
                            : 'vision-field text-spatial-muted'
                        }`}
                      >
                        {item.undo_label}
                      </span>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Code-defined Allowlist Summary */}
        <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
          <div className="vision-pill rounded-3xl p-5 space-y-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
                <Terminal className="w-4 h-4 text-spatial-green" />
                <span>Allowed Apps (Built-in & Custom)</span>
              </div>
              <button
                type="button"
                onClick={() => void handleAddCustomApp()}
                className="flex items-center gap-1 px-3 py-1 rounded-full bg-emerald-500/10 hover:bg-emerald-500/20 border border-emerald-500/25 text-[11px] font-semibold text-spatial-green transition-colors"
              >
                <Plus className="w-3 h-3" />
                <span>Add .exe</span>
              </button>
            </div>
            {customNotice && <p className="text-[11px] text-spatial-teal font-medium">{customNotice}</p>}
            <div className="flex flex-wrap gap-1.5">
              {allowlist.apps.map((app) => (
                <span
                  key={app.id}
                  className="text-[11px] px-2.5 py-1 rounded-full vision-field text-spatial-ink font-medium"
                >
                  {app.display}
                </span>
              ))}
              {(allowlist.custom_apps || []).map((capp) => (
                <span
                  key={capp.id}
                  className="flex items-center gap-1.5 text-[11px] px-2.5 py-1 rounded-full bg-sky-500/10 border border-sky-500/25 text-spatial-teal font-medium"
                  title={capp.executable_path}
                >
                  <span>{capp.display_name}</span>
                  <button
                    type="button"
                    onClick={() => void handleDeleteCustomApp(capp.id)}
                    className="opacity-70 hover:text-spatial-red"
                    title="Remove custom app"
                  >
                    <Trash2 className="w-3 h-3" />
                  </button>
                </span>
              ))}
            </div>
          </div>

          <div className="vision-pill rounded-3xl p-5 space-y-3">
            <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
              <FolderOpen className="w-4 h-4 text-spatial-teal" />
              <span>Allowed Folders & Web Rule</span>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {allowlist.folders.map((folder) => (
                <span
                  key={folder}
                  className="text-[11px] px-2.5 py-1 rounded-full vision-field text-spatial-ink font-medium"
                >
                  {folder}
                </span>
              ))}
              <span className="flex items-center gap-1 text-[11px] px-2.5 py-1 rounded-full bg-emerald-500/10 border border-emerald-500/25 text-spatial-green font-medium">
                <Globe className="w-3 h-3" /> HTTPS Approval Plans
              </span>
              {(allowlist.trusted_hosts?.session || []).map((host) => (
                <span
                  key={`sess_${host}`}
                  className="flex items-center gap-1.5 text-[11px] px-2.5 py-1 rounded-full bg-sky-500/10 border border-sky-500/25 text-spatial-teal font-medium"
                  title="Trusted for current session"
                >
                  <span>{host} (session)</span>
                  <button
                    type="button"
                    onClick={() => void handleRevokeHost(host)}
                    className="opacity-70 hover:text-spatial-red"
                    title="Revoke trusted host"
                  >
                    <Trash2 className="w-3 h-3" />
                  </button>
                </span>
              ))}
              {(allowlist.trusted_hosts?.always || []).map((host) => (
                <span
                  key={`always_${host}`}
                  className="flex items-center gap-1.5 text-[11px] px-2.5 py-1 rounded-full bg-spatial-blue/10 border border-spatial-blue/25 text-spatial-blue font-medium"
                  title="Always trusted HTTPS host"
                >
                  <span>{host} (always)</span>
                  <button
                    type="button"
                    onClick={() => void handleRevokeHost(host)}
                    className="opacity-70 hover:text-spatial-red"
                    title="Revoke trusted host"
                  >
                    <Trash2 className="w-3 h-3" />
                  </button>
                </span>
              ))}
            </div>
          </div>
        </div>

        {/* Safe Windows UI Automation (Phase 4B) */}
        <div className="vision-pill rounded-3xl overflow-hidden">
          <div className="px-5 py-3 border-b border-black/10 dark:border-white/10 flex flex-wrap items-center justify-between gap-2 text-xs text-spatial-muted">
            <span className="font-semibold text-spatial-ink flex items-center gap-1.5">
              <Monitor className="w-4 h-4 text-spatial-teal" />
              Scoped Desktop Windows (IUIAutomation · Bound HWND+PID)
            </span>
            <span className="text-[11px] font-medium text-spatial-green">Allowlisted Non-System Apps Only</span>
          </div>

          {desktopWindows.length === 0 ? (
            <div className="p-6 text-center text-xs text-spatial-muted">
              No visible allowlisted desktop windows detected (e.g. Notepad, Chrome, VS Code, Explorer).
            </div>
          ) : (
            <div className="divide-y divide-black/10 dark:divide-white/10 max-h-48 overflow-y-auto">
              {desktopWindows.map((win) => (
                <div key={win.hwnd} className="px-5 py-2.5 flex items-center justify-between gap-3 text-xs">
                  <div className="min-w-0">
                    <div className="text-spatial-ink font-medium truncate">{win.title}</div>
                    <div className="text-[11px] text-spatial-muted font-mono">
                      {win.exe_name} · HWND {win.hwnd} · PID {win.pid}
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => void handleInspectDesktopWindow(win.hwnd)}
                    className="flex items-center gap-1 px-3 py-1 rounded-full vision-field hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-spatial-teal text-[11px] font-medium shrink-0"
                  >
                    <Eye className="w-3 h-3" />
                    <span>Inspect UI</span>
                  </button>
                </div>
              ))}
            </div>
          )}

          {inspectedWindow && (
            <div className="border-t border-black/10 dark:border-white/10 bg-black/[0.03] dark:bg-white/[0.03] p-4 space-y-2">
              <div className="flex flex-wrap items-center justify-between text-[11px] gap-2">
                <span className="text-spatial-ink font-semibold">
                  {inspectedWindow.window.exe_name} Controls ({inspectedWindow.controls_count})
                </span>
                <span className="font-mono text-spatial-amber">
                  input_source=&quot;{inspectedWindow.input_source}&quot; (quarantined data)
                </span>
              </div>
              <div className="max-h-32 overflow-y-auto flex flex-wrap gap-1.5">
                {inspectedWindow.controls.map((c, idx) => (
                  <span
                    key={idx}
                    className="text-[10.5px] px-2.5 py-0.5 rounded-full vision-field text-spatial-ink font-mono"
                  >
                    {c.control_type}: {c.name}
                  </span>
                ))}
              </div>
            </div>
          )}
        </div>

        {/* File Organization 24h Undo History */}
        <div className="vision-pill rounded-3xl overflow-hidden">
          <div className="px-5 py-3 border-b border-black/10 dark:border-white/10 flex flex-wrap items-center justify-between gap-2 text-xs text-spatial-muted">
            <span className="font-semibold text-spatial-ink flex items-center gap-1.5">
              <RotateCcw className="w-4 h-4 text-spatial-teal" />
              File Organization Batches (24h Verified Undo)
            </span>
            <span className="text-[11px] text-spatial-muted">Try &ldquo;organize downloads&rdquo; or &ldquo;sort game files in downloads&rdquo; in Chat</span>
          </div>

          {undoBatches.length === 0 ? (
            <div className="p-6 text-center text-xs text-spatial-muted">
              No file organization batches executed yet. Every approved move is reversible here for 24 hours.
            </div>
          ) : (
            <div className="divide-y divide-black/10 dark:divide-white/10 max-h-56 overflow-y-auto">
              {undoBatches.map((b, idx) => (
                <div
                  key={b.batch_id}
                  className="px-5 py-2.5 flex items-center justify-between gap-4 text-xs nx-reveal"
                  style={{ '--nx-delay': `${Math.min(idx, 4) * 60}ms` } as React.CSSProperties}
                >
                  <div className="min-w-0">
                    <div className="text-spatial-ink font-medium truncate">{b.batch_label}</div>
                    <div className="text-[11px] text-spatial-muted font-mono">
                      {b.folder_key} · {b.active_files}/{b.total_files} active · expires {b.expires_at}
                    </div>
                  </div>
                  <div className="shrink-0">
                    {b.can_undo ? (
                      <button
                        type="button"
                        onClick={() => void handleUndoBatch(b.batch_id)}
                        className="flex items-center gap-1 px-3 py-1 rounded-full bg-amber-500/15 hover:bg-amber-500/25 border border-amber-500/30 text-spatial-amber text-[11px] font-semibold"
                      >
                        <RotateCcw className="w-3 h-3" />
                        <span>Undo</span>
                      </button>
                    ) : (
                      <span className="text-[11px] text-spatial-muted font-mono">
                        {b.undone_files > 0 ? 'Undone' : 'Expired'}
                      </span>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Bounded Action Audit Table */}
        <div className="vision-pill rounded-3xl overflow-hidden">
          <div className="px-5 py-3 border-b border-black/10 dark:border-white/10 flex items-center justify-between text-xs text-spatial-muted">
            <span className="font-semibold text-spatial-ink">Recent Action Events ({logs.length})</span>
            <span className="flex items-center gap-1 text-[11px] font-medium text-spatial-green">
              <ShieldCheck className="w-3.5 h-3.5" /> Prompt-Injection Guarded
            </span>
          </div>

          {logs.length === 0 ? (
            <div className="p-8 text-center text-xs text-spatial-muted">
              No Level 2 actions recorded yet. Try typing &ldquo;open chrome&rdquo; or &ldquo;open downloads folder&rdquo; in Chat.
            </div>
          ) : (
            <div className="divide-y divide-black/10 dark:divide-white/10 max-h-96 overflow-y-auto">
              {logs.map((row, idx) => (
                <div
                  key={row.id}
                  className="px-5 py-2.5 flex items-center justify-between gap-4 text-xs nx-reveal"
                  style={{ '--nx-delay': `${Math.min(idx, 5) * 60}ms` } as React.CSSProperties}
                >
                  <div className="flex items-center gap-2.5 min-w-0">
                    <span
                      className={`text-[10px] font-mono uppercase px-2.5 py-0.5 rounded-full border shrink-0 font-semibold ${
                        row.action === 'rejected'
                          ? 'bg-red-500/10 text-spatial-red border-red-500/25'
                          : 'bg-sky-500/10 text-spatial-teal border-sky-500/25'
                      }`}
                    >
                      {row.action}
                    </span>
                    <span className="font-mono text-spatial-ink truncate">{row.target}</span>
                  </div>

                  <div className="flex items-center gap-3 shrink-0 text-[11px]">
                    <span
                      className={
                        row.result === 'success'
                          ? 'text-spatial-green font-medium'
                          : row.action === 'rejected'
                          ? 'text-spatial-amber font-medium'
                          : 'text-spatial-red font-medium'
                      }
                    >
                      {row.result}
                    </span>
                    <span className="font-mono text-spatial-muted">{row.created_at}</span>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
