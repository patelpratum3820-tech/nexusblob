import React, { useEffect, useState } from 'react';
import { Map, RefreshCw, ShieldBan, ShieldCheck } from 'lucide-react';
import { api } from '../../services/api';

interface AppMapItem {
  schema_version: number;
  id: string;
  display_name: string;
  aliases: string[];
  channel: string;
  url_pattern?: string | null;
  modules: Array<{ id: string; description: string }>;
  safe_actions: Array<{ skill: string; verify: string }>;
  blocked_actions: string[];
}

export const AppMapsInspectorPanel: React.FC = () => {
  const [maps, setMaps] = useState<AppMapItem[]>([]);
  const [loading, setLoading] = useState(false);

  const loadMaps = async () => {
    setLoading(true);
    try {
      const res = await api.universalSkills.appMaps();
      setMaps(res?.app_maps || []);
    } catch (_) {
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    loadMaps();
  }, []);

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-3 nx-reveal">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
          <Map className="w-4 h-4 text-sky-600" />
          <span>App Capability &amp; UI Maps</span>
          <span className="px-2 py-0.5 rounded-full text-[10px] font-medium bg-sky-50 text-sky-700 border border-sky-200/70">
            {maps.length} Loaded · ARIA-First
          </span>
        </div>
        <button
          type="button"
          onClick={loadMaps}
          disabled={loading}
          className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-[11px] bg-white/70 border border-slate-200/80 hover:bg-white transition"
        >
          <RefreshCw className={`w-3 h-3 ${loading ? 'animate-spin' : ''}`} />
          Refresh
        </button>
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5 text-[11px]">
        {maps.map((m) => (
          <div
            key={m.id}
            className="rounded-2xl bg-white/80 border border-slate-200/80 p-3 space-y-2"
          >
            <div className="flex items-center justify-between gap-2">
              <div className="font-semibold text-slate-900">
                {m.display_name}{' '}
                <span className="font-mono text-[10px] text-slate-400">({m.id})</span>
              </div>
              <span
                className={`px-2 py-0.5 rounded-full text-[9px] font-semibold uppercase ${
                  m.channel === 'browser_cdp'
                    ? 'bg-sky-50 text-sky-700 border border-sky-200'
                    : 'bg-amber-50 text-amber-700 border border-amber-200'
                }`}
              >
                {m.channel === 'browser_cdp' ? 'CDP' : 'UIA'}
              </span>
            </div>

            {m.url_pattern && (
              <div className="font-mono text-[10px] text-slate-500 truncate">{m.url_pattern}</div>
            )}

            <div className="flex flex-wrap gap-1">
              {m.modules.map((mod) => (
                <span
                  key={mod.id}
                  title={mod.description}
                  className="px-2 py-0.5 rounded-full bg-slate-100 text-slate-700 text-[10px]"
                >
                  {mod.id}
                </span>
              ))}
            </div>

            <div className="flex flex-wrap items-center gap-1 pt-1 border-t border-slate-100">
              <ShieldCheck className="w-3 h-3 text-emerald-600 shrink-0" />
              {m.safe_actions.map((a) => (
                <span
                  key={a.skill}
                  className="px-1.5 py-0.5 rounded bg-emerald-50 text-emerald-700 font-mono text-[9px]"
                >
                  {a.skill}
                </span>
              ))}
            </div>

            <div className="flex flex-wrap items-center gap-1">
              <ShieldBan className="w-3 h-3 text-rose-600 shrink-0" />
              {m.blocked_actions.map((b) => (
                <span
                  key={b}
                  className="px-1.5 py-0.5 rounded bg-rose-50 text-rose-700 font-mono text-[9px]"
                >
                  {b}
                </span>
              ))}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
};
