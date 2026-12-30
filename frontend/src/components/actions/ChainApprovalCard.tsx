import React from 'react';
import { CheckCircle2, Play, ShieldAlert, X, XCircle } from 'lucide-react';
import { api } from '../../services/api';

export interface ChainProposalPayload {
  ok?: boolean;
  refused?: boolean;
  reason_code?: string | null;
  normalized_goal?: string | null;
  model?: string;
  latency_ms?: number;
  chain?: {
    steps?: Array<{
      app_id: string;
      skill_id: string;
      display_summary?: string;
      args?: Record<string, any>;
    }>;
    display_summary?: string;
    refused?: boolean;
    reason_code?: string | null;
  };
}

/**
 * Shared B1 recipe-first chain proposal flow:
 * 1. Tries fast `POST /api/planner/propose-recipe` (alias cleanup + 0ms refusal guard + JSON schema enum).
 * 2. Falls back to free-form `POST /api/planner/propose-chain` ONLY when `reason_code === 'no_matching_recipe'`.
 */
export async function proposeChainRecipeFirst(
  goal: string,
  preferredModel?: string,
  slot?: 'router' | 'miniblob' | 'normal' | 'vision',
): Promise<ChainProposalPayload> {
  const rec = await api.universalSkills.proposeRecipe(goal, preferredModel, slot);
  if (rec?.refused && rec?.reason_code === 'no_matching_recipe') {
    return api.universalSkills.proposeChain(goal, preferredModel, slot);
  }
  return rec;
}

/**
 * Hard safety check: block closing/quitting/terminating apps from voice & chains
 * (distinct from closing a single browser tab).
 */
export function isCloseAppCommand(raw: string): boolean {
  const t = raw.trim().toLowerCase();
  if (!t) return false;
  if (/\b(close_app|exit_app|kill_process|taskkill|kill process|force kill)\b/i.test(t)) {
    return true;
  }
  if (/\bclose\b.*\b(tab|teb)\b/i.test(t) && !/\b(kill|taskkill)\b/i.test(t)) return false;
  const hasCloseVerb = /\b(close|clse|quit|exit|kill|terminate)\b/i.test(t);
  const hasAppTarget = /\b(chrome|whatsapp|watsapp|whatsap|spotify|youtube|gmail|notepad|edge|explorer|vscode|vs code|settings|browser|app|window)\b|\.exe\b/i.test(t);
  return hasCloseVerb && hasAppTarget;
}

/**
 * Lightweight detector for app/voice action prompts that should route through
 * `proposeChainRecipeFirst()` before falling back to legacy single-shot orchestrator/chat.
 * When `hasActiveAppContext` is true (follow-up turn inside an active Voice session),
 * bare action verbs like "search for whatsapp" or "search mom and send message hi"
 * stay routed to the action planner instead of falling through to a plain LLM refusal.
 */
export function looksLikeChainCommand(raw: string, hasActiveAppContext: boolean = false): boolean {
  const t = raw.trim().toLowerCase();
  if (!t || t.length > 220) return false;
  if (isCloseAppCommand(t)) return true;
  const hasAppOrTypo = /\b(gmail|gamin|gamil|gmal|mail|email|youtube|youtub|yotube|spotify|spotfy|spotifi|notepad|nodepad|notpad|calendar|calender|calndr|gcal|whatsapp|watsapp|whatsap|settings|setings|vscode|vs code|explorer|chrome|edge|browser)\b/i.test(t);
  const hasActionVerb = /\b(open|opan|opn|close|clse|find|search|srch|play|paly|pause|paus|mute|mut|next|nex|skip|skp|previous|prev|type|tipe|write|wrt|explain|expain|summarize|sumarize|check|chekc|delete|delet|send|snd|save|go to|navigate|click|scroll|focus|switch)\b/i.test(t);
  return hasActionVerb && (hasAppOrTypo || hasActiveAppContext);
}

interface ChainApprovalCardProps {
  chainRes: ChainProposalPayload | null;
  execResult?: any | null;
  executing?: boolean;
  onApprove: () => void;
  onDismiss: () => void;
}

export const ChainApprovalCard: React.FC<ChainApprovalCardProps> = ({
  chainRes,
  execResult,
  executing = false,
  onApprove,
  onDismiss,
}) => {
  if (!chainRes && !execResult) return null;

  const steps = Array.isArray(chainRes?.chain?.steps) ? chainRes!.chain!.steps! : [];
  const hasUntrustedRead =
    Boolean(execResult?.contains_untrusted_read) ||
    Boolean(execResult?.untrusted_ui_data) ||
    steps.some((s) => s.skill_id === 'read_and_explain');

  return (
    <div className="space-y-2 text-[11px]">
      {chainRes && chainRes.refused && (
        <div className="rounded-2xl bg-amber-50 border border-amber-200 p-3 flex items-start justify-between gap-3 text-amber-900">
          <div className="flex items-start gap-2">
            <ShieldAlert className="w-4 h-4 text-amber-600 shrink-0 mt-0.5" />
            <div>
              <div className="font-semibold">
                Chain Refused ({chainRes.reason_code || 'unsupported'}) · ESC stops
              </div>
              <div className="text-amber-800">{String(chainRes.chain?.display_summary || '')}</div>
            </div>
          </div>
          <button
            type="button"
            onClick={onDismiss}
            className="p-1 rounded-lg hover:bg-amber-100"
            aria-label="Dismiss refused chain"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {chainRes && !chainRes.refused && steps.length > 0 && (
        <div className="rounded-2xl bg-white/90 border border-slate-300 p-3 space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="font-semibold text-slate-900">
                Proposed Chain ({steps.length} {steps.length === 1 ? 'step' : 'steps'})
                {chainRes.model ? ` · ${chainRes.model}` : ''}
                {typeof chainRes.latency_ms === 'number' ? ` · ${chainRes.latency_ms}ms` : ''}
              </span>
              <span className="px-1.5 py-0.5 rounded-full bg-slate-100 text-slate-600 border border-slate-200 text-[9px] font-medium">
                ESC stops
              </span>
              {hasUntrustedRead && (
                <span className="px-2 py-0.5 rounded-full bg-amber-50 text-amber-800 border border-amber-200 text-[9px] font-medium">
                  Untrusted Content · Not Saved
                </span>
              )}
            </div>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={onDismiss}
                className="px-2.5 py-1 rounded-lg bg-slate-100 text-slate-700 hover:bg-slate-200"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={executing}
                onClick={onApprove}
                className="inline-flex items-center gap-1 px-3 py-1 rounded-lg bg-emerald-600 text-white font-semibold hover:bg-emerald-700 disabled:opacity-50"
              >
                <Play className="w-3 h-3" />
                {executing ? 'Running…' : 'Approve & Run Chain'}
              </button>
            </div>
          </div>
          <div className="space-y-1">
            {steps.map((s, idx) => (
              <div
                key={idx}
                className="flex items-center gap-2 px-2.5 py-1 rounded-lg bg-slate-50 border border-slate-100"
              >
                <span className="font-semibold text-slate-500">{idx + 1}.</span>
                <span className="px-1.5 py-0.5 rounded bg-slate-900 text-white text-[9px] font-semibold">
                  {String(s.app_id)}
                </span>
                <span className="font-mono text-[10px] text-emerald-700">{String(s.skill_id)}</span>
                <span className="text-slate-600 truncate">{String(s.display_summary || '')}</span>
              </div>
            ))}
          </div>
        </div>
      )}

      {execResult && (
        <div className="rounded-2xl bg-white/85 border border-slate-200 p-3 space-y-2">
          <div className="flex flex-wrap items-center gap-2">
            {execResult.verified ? (
              <CheckCircle2 className="w-4 h-4 text-emerald-600 shrink-0" />
            ) : (
              <XCircle className="w-4 h-4 text-rose-600 shrink-0" />
            )}
            <span className="font-semibold text-slate-900">
              {execResult.verified ? 'Verified' : execResult.blocked ? 'Blocked' : 'Not Verified'}:
            </span>
            <span className="text-slate-600">
              {execResult.detail || execResult.verification_detail || execResult.error || ''}
            </span>
            <span className="px-1.5 py-0.5 rounded-full bg-slate-100 text-slate-600 border border-slate-200 text-[9px] font-medium">
              ESC stops
            </span>
            {hasUntrustedRead && (
              <span className="px-2 py-0.5 rounded-full bg-amber-50 text-amber-800 border border-amber-200 text-[9px] font-medium">
                Untrusted Content · Not Saved
                {typeof execResult.redaction_count === 'number' ? ` · ${execResult.redaction_count} redacted` : ''}
              </span>
            )}
          </div>
          {execResult.before_state !== undefined && execResult.after_state !== undefined && (
            <div className="text-[10px] font-mono text-slate-600 bg-slate-50 border border-slate-200 rounded-lg px-2.5 py-1.5">
              {String(execResult.before_state)} → {String(execResult.after_state)}
            </div>
          )}
          {Array.isArray(execResult.results) && execResult.results.length > 0 && (
            <div className="space-y-1">
              {execResult.results.map((r: any) => (
                <div
                  key={r.step_number}
                  className="flex flex-wrap items-center justify-between gap-2 px-2.5 py-1 rounded-lg bg-slate-50 border border-slate-100 text-[10px]"
                >
                  <span className="font-mono text-slate-700">
                    {r.step_number}. {String(r.app_id)} · {String(r.skill_id)}
                  </span>
                  <span className={r.verified ? 'text-emerald-700 font-semibold' : 'text-rose-700 font-semibold'}>
                    {r.verified ? 'VERIFIED' : r.blocked ? 'BLOCKED' : 'FAILED'}
                  </span>
                  <span className="w-full text-slate-500">{String(r.detail || '')}</span>
                </div>
              ))}
            </div>
          )}
          {(execResult.summary || execResult.final_summary) && (
            <div className="rounded-xl bg-slate-50 border border-slate-200 p-2.5 text-slate-800 whitespace-pre-wrap">
              {String(execResult.final_summary || execResult.summary)}
            </div>
          )}
          {(execResult.summary_error || execResult.final_summary_error) && (
            <div className="text-[10px] text-amber-700 bg-amber-50 border border-amber-200 rounded-lg px-2.5 py-1.5">
              Summary unavailable: {String(execResult.final_summary_error || execResult.summary_error)}
            </div>
          )}
        </div>
      )}
    </div>
  );
};
