import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Play,
  RefreshCw,
  ShieldAlert,
  Trash2,
  Workflow,
  XCircle,
} from 'lucide-react';
import { api } from '../../services/api';

interface WorkflowStep {
  action: string;
  target: string;
  preferred_method?: string;
  requires_fresh_approval?: boolean;
}

interface SavedWorkflow {
  id: number;
  name: string;
  app_name: string;
  intent: string;
  version: number;
  confidence: number;
  verified_count: number;
  failure_count: number;
  steps: WorkflowStep[];
}

interface StepResult {
  step_number: number;
  action: string;
  target: string;
  status: string;
  verified: boolean;
  detail: string;
  elapsed_ms: number;
}

interface ApprovalChallenge {
  token: string;
  run_id: number;
  step_number: number;
  action: string;
  target: string;
  expires_at_epoch: number;
}

interface ReplayResult {
  status: string;
  workflow_id: number;
  run_id?: number;
  step_results?: StepResult[];
  requires_fresh_approval?: boolean;
  approval_challenge?: ApprovalChallenge;
  error?: string;
}

function extractPlaceholders(steps: WorkflowStep[]): string[] {
  const found = new Set<string>();
  const re = /\{([a-zA-Z0-9_]+)\}/g;
  for (const s of steps) {
    let m: RegExpExecArray | null;
    while ((m = re.exec(s.target)) !== null) {
      found.add(m[1]);
    }
  }
  return Array.from(found);
}

export const WorkflowsCard: React.FC = () => {
  const [workflows, setWorkflows] = useState<SavedWorkflow[]>([]);
  const [expandedId, setExpandedId] = useState<number | null>(null);
  const [paramValues, setParamValues] = useState<Record<number, Record<string, string>>>({});
  const [runningId, setRunningId] = useState<number | null>(null);
  const [results, setResults] = useState<Record<number, ReplayResult>>({});
  const [runs, setRuns] = useState<Record<number, any[]>>({});

  const refresh = () => {
    api.workflows
      ?.list?.()
      .then((res: any) => {
        const list = Array.isArray(res?.workflows) ? res.workflows : Array.isArray(res) ? res : [];
        setWorkflows(list);
      })
      .catch(() => {});
  };

  useEffect(() => {
    refresh();
  }, []);

  const loadRuns = async (id: number) => {
    try {
      const res = await api.workflows.runs(id, 5);
      const list = Array.isArray(res?.runs) ? res.runs : [];
      setRuns((prev) => ({ ...prev, [id]: list }));
    } catch {
      // ignore
    }
  };

  const toggleExpand = (id: number) => {
    const next = expandedId === id ? null : id;
    setExpandedId(next);
    if (next !== null) {
      loadRuns(next);
    }
  };

  const handleReplay = async (wf: SavedWorkflow) => {
    setRunningId(wf.id);
    setExpandedId(wf.id);
    try {
      const res = await api.workflows.replay(wf.id, paramValues[wf.id] || {});
      setResults((prev) => ({ ...prev, [wf.id]: res }));
      refresh();
      loadRuns(wf.id);
    } catch (e: any) {
      setResults((prev) => ({
        ...prev,
        [wf.id]: {
          status: 'failed',
          workflow_id: wf.id,
          error: e?.message || 'Replay request failed',
        },
      }));
    } finally {
      setRunningId(null);
    }
  };

  const handleApproveStep = async (wf: SavedWorkflow, challenge: ApprovalChallenge) => {
    setRunningId(wf.id);
    try {
      const res = await api.workflows.approveRun(challenge.run_id, challenge.token);
      setResults((prev) => ({ ...prev, [wf.id]: res }));
      refresh();
      loadRuns(wf.id);
    } catch (e: any) {
      setResults((prev) => ({
        ...prev,
        [wf.id]: {
          status: 'failed',
          workflow_id: wf.id,
          error: e?.message || 'Approval failed',
        },
      }));
    } finally {
      setRunningId(null);
    }
  };

  const handleDelete = async (id: number) => {
    try {
      await api.workflows.remove(id);
      if (expandedId === id) setExpandedId(null);
      refresh();
    } catch {
      // ignore
    }
  };

  return (
    <div className="glass-card rounded-[24px] p-5 space-y-3">
      <div className="flex items-center justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Workflow className="w-4 h-4 text-spatial-blue" />
            <span>Saved Adaptive Workflows</span>
          </h3>
          <p className="text-xs text-spatial-muted mt-0.5">
            Verified reusable task sequences with live replay. Sensitive steps always require fresh approval.
          </p>
        </div>
        <button
          type="button"
          onClick={refresh}
          className="p-1.5 rounded-full vision-pill text-spatial-ink hover:opacity-80"
          title="Refresh workflows"
        >
          <RefreshCw className="w-3.5 h-3.5" />
        </button>
      </div>

      {workflows.length === 0 ? (
        <div className="vision-field rounded-xl p-3 text-xs text-spatial-muted">
          No saved workflows yet. Verified multi-step tasks appear here automatically.
        </div>
      ) : (
        <div className="space-y-2 max-h-[28rem] overflow-y-auto">
          {workflows.map((wf) => {
            const isExpanded = expandedId === wf.id;
            const placeholders = extractPlaceholders(wf.steps);
            const result = results[wf.id];
            const wfRuns = runs[wf.id] || [];
            const isRunning = runningId === wf.id;

            return (
              <div key={wf.id} className="vision-field rounded-xl px-3 py-2.5 text-xs space-y-2">
                <div className="flex items-center justify-between gap-2">
                  <button
                    type="button"
                    onClick={() => toggleExpand(wf.id)}
                    className="flex items-center gap-1.5 min-w-0 text-left flex-1"
                  >
                    {isExpanded ? (
                      <ChevronDown className="w-3.5 h-3.5 text-spatial-muted shrink-0" />
                    ) : (
                      <ChevronRight className="w-3.5 h-3.5 text-spatial-muted shrink-0" />
                    )}
                    <div className="min-w-0">
                      <div className="font-medium text-spatial-ink truncate">
                        {wf.name}{' '}
                        <span className="text-spatial-muted font-mono">v{wf.version}</span>
                      </div>
                      <div className="text-[10.5px] text-spatial-muted truncate">
                        {wf.app_name} · {wf.steps.length} step{wf.steps.length === 1 ? '' : 's'} ·{' '}
                        {Math.round(wf.confidence * 100)}% ({wf.verified_count} ok / {wf.failure_count} fail)
                      </div>
                    </div>
                  </button>
                  <div className="flex items-center gap-1.5 shrink-0">
                    <button
                      type="button"
                      disabled={isRunning}
                      onClick={() => handleReplay(wf)}
                      className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-spatial-blue/15 text-spatial-blue hover:bg-spatial-blue/25 disabled:opacity-50 font-medium text-[11px]"
                      title="Replay workflow"
                    >
                      <Play className="w-3 h-3" />
                      <span>{isRunning ? 'Running…' : 'Run'}</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => handleDelete(wf.id)}
                      className="p-1 rounded-full text-spatial-muted hover:text-red-500"
                      title="Delete workflow"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>

                {isExpanded && (
                  <div className="pt-2 border-t border-black/5 dark:border-white/10 space-y-2.5">
                    {placeholders.length > 0 && (
                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-1.5">
                        {placeholders.map((key) => (
                          <input
                            key={key}
                            type="text"
                            placeholder={`{${key}}`}
                            value={paramValues[wf.id]?.[key] || ''}
                            onChange={(e) =>
                              setParamValues((prev) => ({
                                ...prev,
                                [wf.id]: {
                                  ...(prev[wf.id] || {}),
                                  [key]: e.target.value,
                                },
                              }))
                            }
                            className="px-2.5 py-1.5 rounded-lg bg-black/5 dark:bg-white/5 text-spatial-ink placeholder:text-spatial-muted text-[11px] outline-none"
                          />
                        ))}
                      </div>
                    )}

                    <div className="space-y-1">
                      {wf.steps.map((s, i) => (
                        <div
                          key={i}
                          className="flex items-center justify-between gap-2 text-[11px] text-spatial-muted"
                        >
                          <span className="truncate">
                            <span className="font-mono text-spatial-ink mr-1">{i + 1}.</span>
                            <span className="font-medium text-spatial-ink">{s.action}</span>{' '}
                            <span>→ {s.target}</span>
                          </span>
                          {s.requires_fresh_approval && (
                            <span className="text-[10px] px-1.5 py-0.5 rounded bg-amber-500/15 text-amber-600 dark:text-amber-400 shrink-0">
                              approval required
                            </span>
                          )}
                        </div>
                      ))}
                    </div>

                    {result && result.status === 'awaiting_approval' && result.approval_challenge && (
                      <div className="rounded-lg bg-amber-500/10 border border-amber-500/25 p-2.5 space-y-2">
                        <div className="flex items-center gap-1.5 text-amber-700 dark:text-amber-300 font-medium text-[11px]">
                          <ShieldAlert className="w-3.5 h-3.5 shrink-0" />
                          <span>
                            One-time approval for step {result.approval_challenge.step_number}:{' '}
                            <span className="font-mono">{result.approval_challenge.action}</span> →{' '}
                            <span className="font-mono">{result.approval_challenge.target}</span>
                          </span>
                        </div>
                        <button
                          type="button"
                          disabled={isRunning}
                          onClick={() => handleApproveStep(wf, result.approval_challenge!)}
                          className="px-2.5 py-1 rounded-full bg-amber-500 text-white text-[11px] font-medium hover:opacity-90 disabled:opacity-50"
                        >
                          Approve &amp; Resume Step {result.approval_challenge.step_number}
                        </button>
                      </div>
                    )}

                    {result && result.status !== 'awaiting_approval' && (
                      <div className="space-y-1">
                        {result.error && (
                          <div className="text-[11px] text-red-500">{result.error}</div>
                        )}
                        {(result.step_results || []).map((sr) => (
                          <div
                            key={sr.step_number}
                            className="flex items-start gap-1.5 text-[11px]"
                          >
                            {sr.verified ? (
                              <CheckCircle2 className="w-3.5 h-3.5 text-emerald-500 shrink-0 mt-0.5" />
                            ) : (
                              <XCircle className="w-3.5 h-3.5 text-red-500 shrink-0 mt-0.5" />
                            )}
                            <span className="text-spatial-ink">
                              <span className="font-mono">{sr.step_number}.</span> {sr.action}:{' '}
                              <span className="text-spatial-muted">{sr.detail}</span>{' '}
                              <span className="font-mono text-[10px] text-spatial-muted">
                                ({sr.elapsed_ms}ms)
                              </span>
                            </span>
                          </div>
                        ))}
                      </div>
                    )}

                    {wfRuns.length > 0 && (
                      <div className="pt-1.5 border-t border-black/5 dark:border-white/10 space-y-1">
                        <div className="text-[10px] font-medium uppercase tracking-wide text-spatial-muted">
                          Recent Runs
                        </div>
                        {wfRuns.map((r) => (
                          <div
                            key={r.id}
                            className="flex items-center justify-between text-[10.5px] text-spatial-muted"
                          >
                            <span className="font-mono">
                              #{r.id} · {r.status}
                            </span>
                            <span>{r.step_results?.length || 0} step(s)</span>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
