import React, { useEffect, useState } from 'react';
import { RefreshCw, RotateCcw, ShieldAlert } from 'lucide-react';
import { api } from '../../services/api';

interface RecoveryEntry {
  id: number;
  operation: string;
  original_path: string;
  dest_path?: string;
  recovery_method: string;
  status: string;
  detail?: string;
}

export const RecoveryCenterCard: React.FC = () => {
  const [entries, setEntries] = useState<RecoveryEntry[]>([]);
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = () => {
    api.recovery
      .list(20)
      .then((res: any) => {
        const list = Array.isArray(res?.entries) ? res.entries : Array.isArray(res) ? res : [];
        setEntries(list);
      })
      .catch(() => {});
  };

  useEffect(() => {
    refresh();
  }, []);

  const handleUndo = async (id: number) => {
    try {
      const res: any = await api.recovery.undo(id);
      setNotice(res?.message || res?.status || 'Undo processed.');
      refresh();
    } catch (err) {
      setNotice(err instanceof Error ? err.message : 'Undo refused or failed.');
    }
    setTimeout(() => setNotice(null), 3000);
  };

  return (
    <div className="glass-card rounded-[24px] p-5 space-y-3">
      <div className="flex items-center justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <RotateCcw className="w-4 h-4 text-spatial-teal" />
            <span>Recovery Center</span>
          </h3>
          <p className="text-xs text-spatial-muted mt-0.5">
            Crash-safe file operation journal with conflict-aware undo. Existing files are never overwritten.
          </p>
        </div>
        <button
          type="button"
          onClick={refresh}
          className="p-1.5 rounded-full vision-pill text-spatial-ink hover:opacity-80"
          title="Refresh recovery journal"
        >
          <RefreshCw className="w-3.5 h-3.5" />
        </button>
      </div>

      {notice && (
        <div className="text-xs px-3 py-1.5 rounded-xl vision-field text-spatial-ink">{notice}</div>
      )}

      {entries.length === 0 ? (
        <div className="vision-field rounded-xl p-3 text-xs text-spatial-muted">
          No journaled file operations yet.
        </div>
      ) : (
        <div className="space-y-1.5 max-h-60 overflow-y-auto">
          {entries.map((e) => {
            const irreversible = e.status === 'NOT_RECOVERABLE';
            const canUndo = e.status === 'COMPLETED' && !irreversible;
            return (
              <div
                key={e.id}
                className="vision-field rounded-xl px-3 py-2 flex items-center justify-between gap-2 text-xs"
              >
                <div className="min-w-0">
                  <div className="font-medium text-spatial-ink truncate">
                    {e.operation} · {e.original_path}
                  </div>
                  <div className="text-[10.5px] font-mono text-spatial-muted truncate">
                    {e.status} · {e.recovery_method}
                    {e.dest_path ? ` → ${e.dest_path}` : ''}
                  </div>
                </div>
                {irreversible ? (
                  <span className="text-[10.5px] text-spatial-amber flex items-center gap-1 shrink-0">
                    <ShieldAlert className="w-3.5 h-3.5" /> Irreversible
                  </span>
                ) : (
                  <button
                    type="button"
                    disabled={!canUndo}
                    onClick={() => void handleUndo(e.id)}
                    className="px-2.5 py-1 rounded-full vision-pill text-[11px] font-medium text-spatial-ink disabled:opacity-40 shrink-0"
                  >
                    Undo
                  </button>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
