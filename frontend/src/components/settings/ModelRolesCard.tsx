import React, { useEffect, useState } from 'react';
import { Lock, Sparkles, Unlock } from 'lucide-react';
import { api } from '../../services/api';
import {
  DEFAULT_KEEP_ALIVE,
  MODEL_SLOT_META,
  ModelSlotName,
  ModelSlotsConfig,
  readModelSlots,
  saveModelSlots,
} from '../../utils/modelRoles';

const FALLBACK_MODELS = [
  'gemma3:1b',
  'qwen2.5:0.5b',
  'qwen2.5:3b',
  'qwen2.5-coder:1.5b',
  'qwen2.5-coder:7b',
  'qwen3:1.7b',
  'qwen3:4b',
  'qwen3-vl:2b',
  'phi4-mini:latest',
];

export const ModelRolesCard: React.FC = () => {
  const [slots, setSlots] = useState<ModelSlotsConfig>(() => readModelSlots());
  const [models, setModels] = useState<string[]>(FALLBACK_MODELS);
  const [savedNote, setSavedNote] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);

  useEffect(() => {
    let mounted = true;
    api.models
      .getSlots()
      .then((res) => {
        if (!mounted || !res?.ok || !res.config) return;
        const merged = saveModelSlots(res.config as ModelSlotsConfig);
        setSlots(merged);
      })
      .catch(() => {});

    api.ai
      .getCatalog()
      .then((cat: any) => {
        if (!mounted) return;
        const list: string[] = [];
        const items = Array.isArray(cat?.models) ? cat.models : [];
        for (const m of items) {
          if (m?.installed && typeof m?.name === 'string') {
            list.push(m.name);
          }
        }
        if (list.length > 0) {
          setModels(Array.from(new Set([...list, ...FALLBACK_MODELS])));
        }
      })
      .catch(() => {});
    return () => {
      mounted = false;
    };
  }, []);

  const persist = async (next: ModelSlotsConfig, label: string) => {
    setSaveError(null);
    const saved = saveModelSlots(next);
    setSlots(saved);
    try {
      window.dispatchEvent(new CustomEvent('nexus-model-slots-changed', { detail: saved }));
    } catch {}
    try {
      await api.models.saveSlots(saved);
      if (saved.normal.model !== slots.normal.model) {
        void api.ai.switchModel(saved.normal.model).catch(() => {});
      }
      setSavedNote(`Saved ${label}`);
    } catch (err: any) {
      setSaveError(err?.message || 'Could not sync slots to backend.');
      setSavedNote(`Saved locally: ${label}`);
    }
    setTimeout(() => setSavedNote(null), 2200);
  };

  const updateSlot = (
    slot: ModelSlotName,
    patch: Partial<ModelSlotsConfig[ModelSlotName]>,
    label: string,
  ) => {
    const next: ModelSlotsConfig = {
      ...slots,
      [slot]: { ...slots[slot], ...patch },
    };
    void persist(next, label);
  };

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex items-center justify-between flex-wrap gap-2">
        <div>
          <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-spatial-blue" />
            <span>Explicit Model Slots</span>
          </h2>
          <p className="text-xs text-spatial-muted mt-0.5">
            No silent Auto switching. Configure exact local models, keep_alive, and locks per slot.
          </p>
        </div>
        {savedNote && (
          <span className="text-[11px] font-mono px-2.5 py-0.5 rounded-full bg-emerald-500/10 border border-emerald-500/25 text-spatial-green">
            {savedNote}
          </span>
        )}
      </div>

      {saveError && (
        <div className="text-[11px] text-spatial-amber px-3 py-1.5 rounded-xl bg-amber-500/10 border border-amber-500/25">
          {saveError}
        </div>
      )}

      <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
        {MODEL_SLOT_META.map((item) => {
          const cfg = slots[item.slot];
          return (
            <div key={item.slot} className="vision-field rounded-2xl p-3 flex flex-col gap-2">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-semibold text-spatial-ink">{item.label}</span>
                <button
                  type="button"
                  onClick={() =>
                    updateSlot(item.slot, { locked: !cfg.locked }, `${item.slot} ${!cfg.locked ? 'locked' : 'unlocked'}`)
                  }
                  className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-mono border transition-colors ${
                    cfg.locked
                      ? 'bg-emerald-500/15 border-emerald-500/35 text-spatial-green'
                      : 'border-white/15 text-spatial-muted hover:text-spatial-ink'
                  }`}
                  title="Lock slot so nothing can override this model"
                >
                  {cfg.locked ? <Lock className="w-3 h-3" /> : <Unlock className="w-3 h-3" />}
                  <span>{cfg.locked ? 'Locked' : 'Unlocked'}</span>
                </button>
              </div>
              <span className="text-[11px] text-spatial-muted">{item.description}</span>
              <div className="flex items-center gap-2 mt-0.5">
                <select
                  value={cfg.model}
                  onChange={(e) => updateSlot(item.slot, { model: e.target.value }, `${item.slot} → ${e.target.value}`)}
                  className="flex-1 min-w-0 rounded-xl vision-pill px-2.5 py-1.5 text-xs font-mono text-spatial-ink focus:outline-none bg-transparent"
                >
                  {models.map((m) => (
                    <option key={m} value={m} className="bg-slate-900 text-white">
                      {m}
                    </option>
                  ))}
                </select>
                <input
                  type="text"
                  value={cfg.keep_alive}
                  onChange={(e) =>
                    setSlots((prev) => ({
                      ...prev,
                      [item.slot]: { ...prev[item.slot], keep_alive: e.target.value },
                    }))
                  }
                  onBlur={(e) => {
                    const val = e.target.value.trim() || DEFAULT_KEEP_ALIVE;
                    updateSlot(item.slot, { keep_alive: val }, `${item.slot} keep_alive=${val}`);
                  }}
                  className="w-16 rounded-xl vision-pill px-2 py-1.5 text-xs font-mono text-spatial-ink text-center bg-transparent focus:outline-none"
                  title="Ollama keep_alive (default 5m)"
                  aria-label={`${item.slot} keep_alive`}
                />
              </div>
            </div>
          );
        })}
      </div>

      <div className="flex flex-wrap items-center gap-3 pt-1">
        <label className="inline-flex items-center gap-2 text-xs text-spatial-ink cursor-pointer">
          <input
            type="checkbox"
            checked={slots.allow_model_swap}
            onChange={(e) =>
              void persist(
                { ...slots, allow_model_swap: e.target.checked },
                `allow_model_swap=${e.target.checked}`,
              )
            }
            className="rounded border-white/25"
          />
          <span>Allow model swap fallback (off recommended for 16 GB RAM)</span>
        </label>
        <label className="inline-flex items-center gap-2 text-xs text-spatial-ink cursor-pointer">
          <input
            type="checkbox"
            checked={slots.router_enabled}
            onChange={(e) =>
              void persist(
                { ...slots, router_enabled: e.target.checked },
                `router_enabled=${e.target.checked}`,
              )
            }
            className="rounded border-white/25"
          />
          <span>Enable Router slot (requires swap)</span>
        </label>
      </div>
    </div>
  );
};
