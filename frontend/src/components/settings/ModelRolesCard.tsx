import React, { useEffect, useState } from 'react';
import { Sparkles } from 'lucide-react';
import { api } from '../../services/api';
import {
  MODEL_ROLE_META,
  ModelRole,
  ModelRoleMap,
  readModelRoles,
  saveModelRoles,
} from '../../utils/modelRoles';

const FALLBACK_MODELS = [
  'gemma3:1b',
  'qwen2.5:0.5b',
  'qwen2.5:3b',
  'qwen2.5-coder:1.5b',
  'qwen2.5-coder:7b',
  'qwen3:1.7b',
  'qwen3:4b',
  'phi4-mini:latest',
];

export const ModelRolesCard: React.FC = () => {
  const [roles, setRoles] = useState<ModelRoleMap>(() => readModelRoles());
  const [models, setModels] = useState<string[]>(FALLBACK_MODELS);
  const [savedNote, setSavedNote] = useState<string | null>(null);

  useEffect(() => {
    let mounted = true;
    // Sync persisted Electron roles if available
    const getter = (window.nexusAPI?.system as any)?.getModelRoles;
    if (typeof getter === 'function') {
      void getter()
        .then((res: any) => {
          if (mounted && res && typeof res === 'object') {
            const merged: ModelRoleMap = {
              chat: String(res.chat || roles.chat),
              miniblob: String(res.miniblob || roles.miniblob),
              voice: String(res.voice || roles.voice),
              planning: String(res.planning || roles.planning),
              fast: String(res.fast || roles.fast),
            };
            setRoles(merged);
            saveModelRoles(merged);
          }
        })
        .catch(() => {});
    }
    api.ai
      .getCatalog()
      .then((cat: any) => {
        if (!mounted) return;
        const list: string[] = [];
        const items = Array.isArray(cat?.models) ? cat.models : [];
        for (const m of items) {
          if (m?.installed && typeof m?.name === 'string' && !m.is_vision_only) {
            list.push(m.name);
          }
        }
        if (list.length > 0) {
          const merged = Array.from(new Set([...list, ...FALLBACK_MODELS]));
          setModels(merged);
        }
      })
      .catch(() => {});
    return () => {
      mounted = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const handleChange = (role: ModelRole, value: string) => {
    const next = { ...roles, [role]: value };
    setRoles(next);
    saveModelRoles(next);
    setSavedNote(`Saved ${role} → ${value}`);
    setTimeout(() => setSavedNote(null), 2200);
  };

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex items-center justify-between flex-wrap gap-2">
        <div>
          <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-spatial-blue" />
            <span>Model Selection by Task</span>
          </h2>
          <p className="text-xs text-spatial-muted mt-0.5">
            Choose exactly which AI model each part of NexusBlob uses (syncs directly to MINI BLOB &amp; Voice).
          </p>
        </div>
        {savedNote && (
          <span className="text-[11px] font-mono px-2.5 py-0.5 rounded-full bg-emerald-500/10 border border-emerald-500/25 text-spatial-green">
            {savedNote}
          </span>
        )}
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
        {MODEL_ROLE_META.map((item) => (
          <label
            key={item.role}
            className="vision-field rounded-2xl p-3 flex flex-col gap-1.5"
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold text-spatial-ink">{item.label}</span>
              <span className="text-[10px] font-mono text-spatial-muted">{item.role}</span>
            </div>
            <span className="text-[11px] text-spatial-muted">{item.description}</span>
            <select
              value={roles[item.role]}
              onChange={(e) => handleChange(item.role, e.target.value)}
              className="mt-1 rounded-xl vision-pill px-2.5 py-1.5 text-xs font-mono text-spatial-ink focus:outline-none bg-transparent"
            >
              {models.map((m) => (
                <option key={m} value={m} className="bg-slate-900 text-white">
                  {m}
                </option>
              ))}
            </select>
          </label>
        ))}
      </div>
    </div>
  );
};
