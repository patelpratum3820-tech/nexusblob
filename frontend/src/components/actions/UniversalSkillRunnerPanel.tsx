import React, { useEffect, useMemo, useState } from 'react';
import {
  BookOpen,
  CheckCircle2,
  Globe,
  Layers,
  Play,
  RefreshCw,
  Search,
  ShieldAlert,
  Type,
  XCircle,
} from 'lucide-react';
import { api } from '../../services/api';
import { emitNexusToast } from '../common/ToastStack';

type SkillId = 'search_and_select' | 'url_navigation' | 'tab_management' | 'text_entry' | 'read_and_explain' | 'ui_control';
type TabOp = 'list' | 'open' | 'switch' | 'close';

interface ProfileItem {
  id: string;
  display_name: string;
  aliases: string[];
  channel: 'uia_desktop' | 'browser_cdp';
  capabilities: SkillId[];
}

interface StepTrace {
  step_number: number;
  step: string;
  status: string;
  detail: string;
  elapsed_ms: number;
}

const SKILL_META: Array<{ id: SkillId; label: string; icon: React.ReactNode }> = [
  { id: 'search_and_select', label: 'Search & Select', icon: <Search className="w-3.5 h-3.5" /> },
  { id: 'url_navigation', label: 'URL Navigation', icon: <Globe className="w-3.5 h-3.5" /> },
  { id: 'tab_management', label: 'Tab Manager', icon: <Layers className="w-3.5 h-3.5" /> },
  { id: 'text_entry', label: 'Text Entry', icon: <Type className="w-3.5 h-3.5" /> },
  { id: 'read_and_explain', label: 'Read & Explain', icon: <BookOpen className="w-3.5 h-3.5" /> },
  { id: 'ui_control', label: 'UI Control', icon: <Play className="w-3.5 h-3.5" /> },
];

export const UniversalSkillRunnerPanel: React.FC = () => {
  const [profiles, setProfiles] = useState<ProfileItem[]>([]);
  const [selectedSkill, setSelectedSkill] = useState<SkillId>('search_and_select');
  const [appId, setAppId] = useState('youtube');
  const [query, setQuery] = useState('');
  const [url, setUrl] = useState('https://example.com');
  const [newTab, setNewTab] = useState(true);
  const [tabAction, setTabAction] = useState<TabOp>('list');
  const [tabQuery, setTabQuery] = useState('');
  const [text, setText] = useState('');
  const [clearFirst, setClearFirst] = useState(false);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<any | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadProfiles = async () => {
    try {
      const res = await api.universalSkills.profiles();
      const list = res?.profiles || [];
      setProfiles(list);
      if (list.length > 0 && !list.some((p) => p.id === appId)) {
        setAppId(list[0].id);
      }
    } catch (_) {}
  };

  useEffect(() => {
    loadProfiles();
  }, []);

  const activeProfile = useMemo(
    () => profiles.find((p) => p.id === appId) || null,
    [profiles, appId]
  );

  const handleRun = async () => {
    setRunning(true);
    setError(null);
    setResult(null);
    try {
      let res: any;
      if (selectedSkill === 'search_and_select') {
        res = await api.universalSkills.searchAndSelect({ app_id: appId, query });
      } else if (selectedSkill === 'url_navigation') {
        res = await api.universalSkills.urlNavigation({ app_id: appId, url, new_tab: newTab });
      } else if (selectedSkill === 'tab_management') {
        res = await api.universalSkills.tabManagement({
          app_id: appId,
          action: tabAction,
          url: tabAction === 'open' ? url : undefined,
          query: tabAction === 'switch' || tabAction === 'close' ? tabQuery : undefined,
        });
      } else if (selectedSkill === 'text_entry') {
        res = await api.universalSkills.textEntry({ app_id: appId, text, clear_first: clearFirst });
      } else if (selectedSkill === 'read_and_explain') {
        res = await api.universalSkills.readAndExplain({ app_id: appId, question: query || 'Summarize the visible content concisely.' });
      } else {
        res = await api.universalSkills.uiControl({ app_id: appId, control_id: query || 'play_pause' });
      }
      setResult(res);
      emitNexusToast({
        title: res?.verified ? `Skill verified: ${selectedSkill}` : `Skill result: ${selectedSkill}`,
        detail: res?.detail || res?.verification_detail || res?.error || 'Completed.',
        tone: res?.verified ? 'success' : res?.blocked ? 'warning' : 'error',
      });
    } catch (err: any) {
      const msg = err?.message || 'Skill execution failed.';
      setError(msg);
      emitNexusToast({ title: 'Skill runner error', detail: msg, tone: 'error' });
    } finally {
      setRunning(false);
    }
  };

  const steps: StepTrace[] = Array.isArray(result?.steps) ? result.steps : [];

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4 nx-reveal">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
          <Play className="w-4 h-4 text-emerald-600" />
          <span>Universal Skill Runner</span>
          <span className="px-2 py-0.5 rounded-full text-[10px] font-medium bg-emerald-50 text-emerald-700 border border-emerald-200/70">
            Safety-Gated · ESC Stops
          </span>
        </div>
        <button
          type="button"
          onClick={loadProfiles}
          className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-[11px] bg-white/70 border border-slate-200/80 hover:bg-white transition"
        >
          <RefreshCw className="w-3 h-3" />
          Profiles ({profiles.length})
        </button>
      </div>

      {/* AppProfile Badges */}
      <div className="flex flex-wrap gap-1.5">
        {profiles.map((p) => {
          const isSelected = p.id === appId;
          const supportsCurrent = p.capabilities.includes(selectedSkill);
          return (
            <button
              key={p.id}
              type="button"
              onClick={() => setAppId(p.id)}
              className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[11px] border transition ${
                isSelected
                  ? 'bg-slate-900 text-white border-slate-900'
                  : supportsCurrent
                    ? 'bg-white/80 text-slate-800 border-slate-200 hover:bg-white'
                    : 'bg-slate-100/70 text-slate-400 border-slate-200/60'
              }`}
            >
              <span>{p.display_name}</span>
              <span
                className={`text-[9px] uppercase px-1.5 py-0.5 rounded-full ${
                  isSelected
                    ? 'bg-white/20 text-white'
                    : p.channel === 'browser_cdp'
                      ? 'bg-sky-50 text-sky-700'
                      : 'bg-amber-50 text-amber-700'
                }`}
              >
                {p.channel === 'browser_cdp' ? 'CDP' : 'UIA'}
              </span>
            </button>
          );
        })}
      </div>

      {/* Skill Selector */}
      <div className="flex flex-wrap gap-1.5">
        {SKILL_META.map((s) => (
          <button
            key={s.id}
            type="button"
            onClick={() => setSelectedSkill(s.id)}
            className={`inline-flex items-center gap-1.5 px-3 py-1.5 rounded-xl text-[11px] font-medium border transition ${
              selectedSkill === s.id
                ? 'bg-emerald-600 text-white border-emerald-600'
                : 'bg-white/75 text-slate-700 border-slate-200 hover:bg-white'
            }`}
          >
            {s.icon}
            <span>{s.label}</span>
          </button>
        ))}
      </div>

      {activeProfile && !activeProfile.capabilities.includes(selectedSkill) && (
        <div className="text-[11px] text-amber-700 bg-amber-50 border border-amber-200 rounded-xl px-3 py-2 flex items-center gap-2">
          <ShieldAlert className="w-3.5 h-3.5 shrink-0" />
          <span>
            {activeProfile.display_name} does not advertise <code>{selectedSkill}</code>. Running it will fail honestly.
          </span>
        </div>
      )}

      {/* Dynamic Skill Inputs */}
      <div className="flex flex-wrap items-center gap-2">
        {selectedSkill === 'search_and_select' && (
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Search query (e.g. Display or rust async)"
            className="flex-1 min-w-[200px] px-3 py-1.5 rounded-xl text-xs bg-white/90 border border-slate-200 focus:outline-none focus:ring-2 focus:ring-emerald-300"
          />
        )}

        {selectedSkill === 'url_navigation' && (
          <>
            <input
              type="text"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="https://example.com"
              className="flex-1 min-w-[220px] px-3 py-1.5 rounded-xl text-xs bg-white/90 border border-slate-200 focus:outline-none focus:ring-2 focus:ring-emerald-300"
            />
            <label className="inline-flex items-center gap-1.5 text-[11px] text-slate-700">
              <input type="checkbox" checked={newTab} onChange={(e) => setNewTab(e.target.checked)} />
              New tab
            </label>
          </>
        )}

        {selectedSkill === 'tab_management' && (
          <>
            <select
              value={tabAction}
              onChange={(e) => setTabAction(e.target.value as TabOp)}
              className="px-2.5 py-1.5 rounded-xl text-xs bg-white/90 border border-slate-200"
            >
              <option value="list">List tabs</option>
              <option value="open">Open tab</option>
              <option value="switch">Switch tab</option>
              <option value="close">Close tab</option>
            </select>
            {tabAction === 'open' && (
              <input
                type="text"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                placeholder="https://example.org"
                className="flex-1 min-w-[180px] px-3 py-1.5 rounded-xl text-xs bg-white/90 border border-slate-200"
              />
            )}
            {(tabAction === 'switch' || tabAction === 'close') && (
              <input
                type="text"
                value={tabQuery}
                onChange={(e) => setTabQuery(e.target.value)}
                placeholder="Tab index (1, 2...) or title substring"
                className="flex-1 min-w-[180px] px-3 py-1.5 rounded-xl text-xs bg-white/90 border border-slate-200"
              />
            )}
          </>
        )}

        {selectedSkill === 'text_entry' && (
          <>
            <input
              type="text"
              value={text}
              onChange={(e) => setText(e.target.value)}
              placeholder="Text to type into active buffer (max 500 chars, no secrets)"
              className="flex-1 min-w-[220px] px-3 py-1.5 rounded-xl text-xs bg-white/90 border border-slate-200"
            />
            <label className="inline-flex items-center gap-1.5 text-[11px] text-slate-700">
              <input type="checkbox" checked={clearFirst} onChange={(e) => setClearFirst(e.target.checked)} />
              Clear first
            </label>
          </>
        )}

        {selectedSkill === 'read_and_explain' && (
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Question (e.g. summarize this mail, find Alex birthday) — read-only, not saved"
            className="flex-1 min-w-[220px] px-3 py-1.5 rounded-xl text-xs bg-white/90 border border-slate-200"
          />
        )}

        {selectedSkill === 'ui_control' && (
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Mapped control_id (e.g. play_pause, mute, next, fullscreen, today_button)"
            className="flex-1 min-w-[220px] px-3 py-1.5 rounded-xl text-xs bg-white/90 border border-slate-200"
          />
        )}

        <button
          type="button"
          disabled={running}
          onClick={handleRun}
          className="inline-flex items-center gap-1.5 px-4 py-1.5 rounded-xl text-xs font-semibold bg-slate-900 text-white hover:bg-slate-800 disabled:opacity-50 transition"
        >
          <Play className="w-3.5 h-3.5" />
          {running ? 'Running…' : 'Run Skill'}
        </button>
      </div>

      {error && (
        <div className="text-[11px] text-red-700 bg-red-50 border border-red-200 rounded-xl px-3 py-2">
          {error}
        </div>
      )}

      {result && (
        <div className="rounded-2xl bg-white/80 border border-slate-200/80 p-3 space-y-2 text-[11px]">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="inline-flex items-center gap-1.5 font-semibold">
              {result.verified ? (
                <CheckCircle2 className="w-3.5 h-3.5 text-emerald-600" />
              ) : (
                <XCircle className="w-3.5 h-3.5 text-rose-600" />
              )}
              <span>
                {result.verified ? 'Verified' : result.blocked ? 'Blocked' : 'Not Verified'}
              </span>
            </div>
            <span className="text-slate-500">
              {result.detail || result.verification_detail || result.error || ''}
            </span>
          </div>

          {steps.length > 0 && (
            <div className="space-y-1">
              {steps.map((s) => (
                <div
                  key={`${s.step_number}-${s.step}`}
                  className="flex flex-wrap items-center justify-between gap-2 px-2.5 py-1 rounded-lg bg-slate-50 border border-slate-100"
                >
                  <span className="font-mono text-[10px] text-slate-700">
                    {s.step_number}. {s.step}
                  </span>
                  <span
                    className={`text-[10px] font-semibold uppercase ${
                      s.status === 'succeeded'
                        ? 'text-emerald-700'
                        : s.status === 'blocked' || s.status === 'stopped'
                          ? 'text-amber-700'
                          : 'text-rose-700'
                    }`}
                  >
                    {s.status} · {s.elapsed_ms}ms
                  </span>
                  <span className="w-full text-[10px] text-slate-500">{s.detail}</span>
                </div>
              ))}
            </div>
          )}

          {result.before_state !== undefined && result.after_state !== undefined && (
            <div className="text-[10px] font-mono text-slate-600 bg-slate-50 border border-slate-200 rounded-lg px-2.5 py-1.5">
              {String(result.before_state)} → {String(result.after_state)}
            </div>
          )}

          {result.summary && (
            <div className="rounded-xl bg-slate-50 border border-slate-200 p-2.5 text-slate-800 whitespace-pre-wrap">
              {String(result.summary)}
            </div>
          )}
          {result.summary_error && (
            <div className="text-[10px] text-amber-700 bg-amber-50 border border-amber-200 rounded-lg px-2.5 py-1.5">
              Summary unavailable: {String(result.summary_error)}
            </div>
          )}

          {Array.isArray(result.tabs) && result.tabs.length > 0 && (
            <div className="space-y-1 pt-1 border-t border-slate-100">
              {result.tabs.map((t: any, idx: number) => (
                <div key={t.id || idx} className="flex items-center justify-between gap-2 text-[10px] text-slate-600">
                  <span className="font-medium truncate max-w-[220px]">
                    {idx + 1}. {t.title || '(untitled)'}
                  </span>
                  <span className="font-mono truncate max-w-[300px] text-slate-400">{t.url}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
