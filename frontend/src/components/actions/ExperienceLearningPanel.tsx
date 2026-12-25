import React, { useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  RefreshCw,
  Sparkles,
  Trash2,
} from 'lucide-react';
import { api } from '../../services/api';

interface TaskStep {
  id: number;
  step_number: number;
  action: string;
  target: string;
  method: string;
  status: string;
  detail: string;
  verification_result: string;
  duration_ms: number;
}

interface TaskExperience {
  task_id: string;
  user_request: string;
  interpreted_intent: string;
  app_name: string;
  selected_method: string;
  why_app: string;
  why_method: string;
  identified_element: string;
  verification_detail: string;
  influenced_by_experience_id?: string | null;
  final_outcome: string;
  verified: boolean;
  failure_category?: string | null;
  duration_ms: number;
  created_at: string;
  steps?: TaskStep[];
}

interface LearningRule {
  id: number;
  task_category: string;
  app_context: string;
  previous_failure: string;
  corrected_method: string;
  verification_evidence: string;
  confidence: number;
  success_count: number;
  failure_count: number;
  enabled: boolean;
}

export const ExperienceLearningPanel: React.FC = () => {
  const [tasks, setTasks] = useState<TaskExperience[]>([]);
  const [rules, setRules] = useState<LearningRule[]>([]);
  const [stats, setStats] = useState<Record<string, any>>({});
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [feedbackDraft, setFeedbackDraft] = useState<Record<string, string>>({});
  const [workflowNameDraft, setWorkflowNameDraft] = useState<Record<string, string>>({});
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = () => {
    api.experience
      .listTasks(15)
      .then((res) => {
        setTasks(Array.isArray(res?.tasks) ? res.tasks : []);
        setStats(res?.stats || {});
      })
      .catch(() => {});
    api.experience
      .listRules()
      .then((res) => {
        setRules(Array.isArray(res?.rules) ? res.rules : []);
      })
      .catch(() => {});
  };

  useEffect(() => {
    refresh();
  }, []);

  const handleReportMistake = async (taskId: string) => {
    const msg = (feedbackDraft[taskId] || '').trim();
    if (!msg) return;
    try {
      await api.experience.submitFeedback(taskId, msg);
      setFeedbackDraft((prev) => ({ ...prev, [taskId]: '' }));
      setNotice('Feedback recorded in experience memory.');
      setTimeout(() => setNotice(null), 2600);
      refresh();
    } catch (err) {
      setNotice(err instanceof Error ? err.message : 'Could not save feedback.');
    }
  };

  const handleSaveAsWorkflow = async (taskId: string, fallbackName: string) => {
    const name = (workflowNameDraft[taskId] || fallbackName).trim();
    if (!name) return;
    try {
      await api.workflows.recordFromTask(taskId, name, true);
      setWorkflowNameDraft((prev) => ({ ...prev, [taskId]: '' }));
      setNotice(`Saved verified task as workflow "${name}".`);
      setTimeout(() => setNotice(null), 3000);
    } catch (err) {
      setNotice(err instanceof Error ? err.message : 'Could not record workflow.');
    }
  };

  return (
    <div className="glass-card rounded-[24px] p-5 space-y-4">
      <div className="flex items-center justify-between gap-2 flex-wrap">
        <div>
          <h3 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-spatial-blue" />
            <span>Task Activity Timeline &amp; Experience Learning</span>
          </h3>
          <p className="text-xs text-spatial-muted mt-0.5">
            Expand any task to see why NexusBlob chose that app, method, element, and past experience.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <span className="text-[11px] font-mono px-2.5 py-0.5 rounded-full vision-pill text-spatial-ink">
            {stats.total_tasks ?? 0} tasks · {stats.success_rate_percent ?? 0}% verified · {stats.active_rules ?? 0} rules
          </span>
          <button
            type="button"
            onClick={refresh}
            className="p-1.5 rounded-full vision-pill text-spatial-ink hover:opacity-80"
            title="Refresh timeline"
          >
            <RefreshCw className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {notice && (
        <div className="text-xs px-3 py-1.5 rounded-xl vision-field text-spatial-green">{notice}</div>
      )}

      {/* Learned Rules */}
      {rules.length > 0 && (
        <div className="space-y-2">
          <div className="text-[11px] font-semibold uppercase tracking-wide text-spatial-muted">
            Verified Learning Rules ({rules.length})
          </div>
          <div className="space-y-1.5">
            {rules.map((r) => (
              <div
                key={r.id}
                className="vision-field rounded-xl px-3 py-2 flex items-center justify-between gap-2 text-xs"
              >
                <div className="min-w-0">
                  <div className="font-medium text-spatial-ink truncate">
                    [{r.app_context}] {r.previous_failure || 'fallback'} → {r.corrected_method}
                  </div>
                  <div className="text-[10.5px] text-spatial-muted truncate">
                    Confidence {Math.round(r.confidence * 100)}% · {r.success_count} verified · {r.verification_evidence}
                  </div>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  <button
                    type="button"
                    onClick={() => void api.experience.toggleRule(r.id, !r.enabled).then(refresh)}
                    className={`px-2 py-0.5 rounded-full text-[10.5px] font-medium vision-pill ${
                      r.enabled ? 'text-spatial-green' : 'text-spatial-muted'
                    }`}
                  >
                    {r.enabled ? 'On' : 'Off'}
                  </button>
                  <button
                    type="button"
                    onClick={() => void api.experience.deleteRule(r.id).then(refresh)}
                    className="text-spatial-muted hover:text-spatial-red"
                    title="Delete rule"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Recent Tasks */}
      <div className="space-y-2">
        <div className="text-[11px] font-semibold uppercase tracking-wide text-spatial-muted">
          Recent Task Experiences ({tasks.length})
        </div>
        {tasks.length === 0 ? (
          <div className="vision-field rounded-xl p-3 text-xs text-spatial-muted">
            No recorded tasks yet. Run a command (open/close an app, tab, or search) to see its full timeline here.
          </div>
        ) : (
          <div className="space-y-2 max-h-80 overflow-y-auto">
            {tasks.map((t) => {
              const isOpen = expandedId === t.task_id;
              return (
                <div key={t.task_id} className="vision-field rounded-2xl p-3 space-y-2">
                  <div className="flex items-center justify-between gap-2">
                    <button
                      type="button"
                      onClick={() => setExpandedId(isOpen ? null : t.task_id)}
                      className="flex items-center gap-2 text-left min-w-0 flex-1"
                    >
                      {isOpen ? (
                        <ChevronDown className="w-3.5 h-3.5 text-spatial-muted shrink-0" />
                      ) : (
                        <ChevronRight className="w-3.5 h-3.5 text-spatial-muted shrink-0" />
                      )}
                      {t.verified ? (
                        <CheckCircle2 className="w-3.5 h-3.5 text-spatial-green shrink-0" />
                      ) : (
                        <AlertTriangle className="w-3.5 h-3.5 text-spatial-amber shrink-0" />
                      )}
                      <span className="text-xs font-medium text-spatial-ink truncate">{t.user_request}</span>
                    </button>
                    <div className="flex items-center gap-1.5 shrink-0">
                      <span className="text-[10.5px] font-mono px-2 py-0.5 rounded-full vision-pill text-spatial-muted">
                        {t.verified ? 'Verified' : t.final_outcome}
                      </span>
                      <button
                        type="button"
                        onClick={() => void api.experience.deleteTask(t.task_id).then(refresh)}
                        className="text-spatial-muted hover:text-spatial-red"
                        title="Delete experience"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>

                  {isOpen && (
                    <div className="pl-6 space-y-2 text-[11.5px] text-spatial-ink border-t border-white/10 pt-2">
                      <div><strong>Why this app:</strong> {t.why_app || '—'}</div>
                      <div><strong>Why this method:</strong> {t.why_method || t.selected_method}</div>
                      <div><strong>Identified element:</strong> {t.identified_element || '—'}</div>
                      <div><strong>Verification:</strong> {t.verification_detail || '—'}</div>
                      {t.influenced_by_experience_id && (
                        <div><strong>Influenced by past task:</strong> <span className="font-mono">{t.influenced_by_experience_id}</span></div>
                      )}
                      {t.failure_category && (
                        <div className="text-spatial-amber"><strong>Failure category:</strong> {t.failure_category}</div>
                      )}
                      {Array.isArray(t.steps) && t.steps.length > 0 && (
                        <div className="space-y-1 pt-1">
                          {t.steps.map((s) => (
                            <div key={s.id} className="font-mono text-[10.5px] text-spatial-muted">
                              {s.step_number}. [{s.status}] {s.action} → {s.target} ({s.verification_result})
                            </div>
                          ))}
                        </div>
                      )}
                      {t.verified && (
                        <div className="flex items-center gap-2 pt-1">
                          <input
                            type="text"
                            value={workflowNameDraft[t.task_id] || ''}
                            onChange={(e) =>
                              setWorkflowNameDraft((prev) => ({ ...prev, [t.task_id]: e.target.value }))
                            }
                            placeholder="Workflow name (explicit save)"
                            className="flex-1 rounded-xl vision-pill px-2.5 py-1 text-[11px] text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
                          />
                          <button
                            type="button"
                            onClick={() => void handleSaveAsWorkflow(t.task_id, t.user_request)}
                            className="px-3 py-1 rounded-full bg-spatial-blue/15 text-spatial-blue hover:bg-spatial-blue/25 text-[11px] font-semibold"
                          >
                            Save as Workflow
                          </button>
                        </div>
                      )}
                      <div className="flex items-center gap-2 pt-1">
                        <input
                          type="text"
                          value={feedbackDraft[t.task_id] || ''}
                          onChange={(e) =>
                            setFeedbackDraft((prev) => ({ ...prev, [t.task_id]: e.target.value }))
                          }
                          placeholder="Report a mistake (e.g. You didn't open it)"
                          className="flex-1 rounded-xl vision-pill px-2.5 py-1 text-[11px] text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
                        />
                        <button
                          type="button"
                          onClick={() => void handleReportMistake(t.task_id)}
                          className="px-3 py-1 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold"
                        >
                          Report
                        </button>
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
};
