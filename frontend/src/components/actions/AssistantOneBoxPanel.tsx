import React, { useState } from 'react';
import { CheckCircle2, Play, ShieldAlert, Sparkles, X, XCircle } from 'lucide-react';
import { api } from '../../services/api';
import { emitNexusToast } from '../common/ToastStack';

interface ProposalResponse {
  ok: boolean;
  refused: boolean;
  reason_code?: string | null;
  model: string;
  latency_ms: number;
  rag_provenance: {
    target_app?: string | null;
    example_count: number;
    context_chars: number;
    cannot_authorize_permissions: boolean;
  };
  proposal: {
    skill_id: string;
    app_id: string;
    args: {
      query?: string;
      url?: string;
      action?: 'list' | 'open' | 'switch' | 'close';
      text?: string;
      question?: string;
      control_id?: string;
      new_tab?: boolean;
      clear_first?: boolean;
    };
    display_summary: string;
    refused: boolean;
    reason_code?: string | null;
  };
}

export const AssistantOneBoxPanel: React.FC = () => {
  const [goal, setGoal] = useState('');
  const [planning, setPlanning] = useState(false);
  const [executing, setExecuting] = useState(false);
  const [proposalRes, setProposalRes] = useState<ProposalResponse | null>(null);
  const [chainRes, setChainRes] = useState<any | null>(null);
  const [execResult, setExecResult] = useState<any | null>(null);
  const [error, setError] = useState<string | null>(null);

  const handlePropose = async (e?: React.FormEvent) => {
    e?.preventDefault();
    const clean = goal.trim();
    if (!clean) return;
    setPlanning(true);
    setError(null);
    setExecResult(null);
    setProposalRes(null);
    setChainRes(null);
    try {
      const res = await api.universalSkills.propose(clean);
      setProposalRes(res);
    } catch (err: any) {
      setError(err?.message || 'Could not propose a skill.');
    } finally {
      setPlanning(false);
    }
  };

  const handleProposeChain = async () => {
    const clean = goal.trim();
    if (!clean) return;
    setPlanning(true);
    setError(null);
    setExecResult(null);
    setProposalRes(null);
    setChainRes(null);
    try {
      // B1 Recipe Slot-Fill first (3x faster, 0 parse errors, 0ms fuzzy refusal guard);
      // falls back to free-form proposeChain only when no fixed recipe matches.
      const rec = await api.universalSkills.proposeRecipe(clean);
      if (rec?.refused && rec?.reason_code === 'no_matching_recipe') {
        const res = await api.universalSkills.proposeChain(clean);
        setChainRes(res);
      } else {
        setChainRes(rec);
      }
    } catch (err: any) {
      setError(err?.message || 'Could not propose a skill chain.');
    } finally {
      setPlanning(false);
    }
  };

  const handleApproveChain = async () => {
    if (!chainRes || chainRes.refused || !Array.isArray(chainRes.chain?.steps)) return;
    setExecuting(true);
    setError(null);
    setExecResult(null);
    try {
      const res = await api.universalSkills.runChain(chainRes.chain.steps);
      setExecResult(res);
      emitNexusToast({
        title: res?.verified ? 'Chain verified' : 'Chain halted',
        detail: res?.detail || 'Check step status below.',
        tone: res?.verified ? 'success' : res?.blocked ? 'warning' : 'error',
      });
    } catch (err: any) {
      setError(err?.message || 'Chain execution failed.');
    } finally {
      setExecuting(false);
    }
  };

  const handleApproveAndRun = async () => {
    if (!proposalRes || proposalRes.refused || proposalRes.proposal.refused) return;
    const p = proposalRes.proposal;
    setExecuting(true);
    setError(null);
    setExecResult(null);
    try {
      let res: any;
      if (p.skill_id === 'search_and_select') {
        res = await api.universalSkills.searchAndSelect({
          app_id: p.app_id,
          query: p.args.query || '',
        });
      } else if (p.skill_id === 'url_navigation') {
        res = await api.universalSkills.urlNavigation({
          app_id: p.app_id,
          url: p.args.url || '',
          new_tab: p.args.new_tab ?? true,
        });
      } else if (p.skill_id === 'tab_management') {
        res = await api.universalSkills.tabManagement({
          app_id: p.app_id,
          action: p.args.action || 'list',
          url: p.args.url,
          query: p.args.query,
        });
      } else if (p.skill_id === 'text_entry') {
        res = await api.universalSkills.textEntry({
          app_id: p.app_id,
          text: p.args.text || '',
          clear_first: p.args.clear_first ?? false,
        });
      } else if (p.skill_id === 'read_and_explain') {
        res = await api.universalSkills.readAndExplain({
          app_id: p.app_id,
          question: p.args.question || goal,
        });
      } else if (p.skill_id === 'ui_control') {
        res = await api.universalSkills.uiControl({
          app_id: p.app_id,
          control_id: p.args.control_id || '',
        });
      } else {
        throw new Error(`Unsupported proposed skill: ${p.skill_id}`);
      }
      setExecResult(res);
      emitNexusToast({
        title: res?.verified ? 'One-Box skill verified' : 'One-Box skill finished',
        detail: res?.detail || res?.verification_detail || 'Check step status below.',
        tone: res?.verified ? 'success' : res?.blocked ? 'warning' : 'error',
      });
    } catch (err: any) {
      setError(err?.message || 'Skill execution failed.');
    } finally {
      setExecuting(false);
    }
  };

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-3 nx-reveal">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
          <Sparkles className="w-4 h-4 text-violet-600" />
          <span>Assistant One-Box</span>
          <span className="px-2 py-0.5 rounded-full text-[10px] font-medium bg-violet-50 text-violet-700 border border-violet-200/70">
            Propose → Approve → Verify
          </span>
        </div>
        <span className="text-[10px] text-slate-500">Never auto-executes · ESC stops</span>
      </div>

      <form onSubmit={handlePropose} className="flex flex-wrap gap-2">
        <input
          type="text"
          value={goal}
          onChange={(e) => setGoal(e.target.value)}
          placeholder="Ask NexusBlob (e.g. open https://example.com in chrome, search Display in settings)…"
          className="flex-1 min-w-[240px] px-3 py-2 rounded-xl text-xs bg-white/90 border border-slate-200 focus:outline-none focus:ring-2 focus:ring-violet-300"
        />
        <button
          type="submit"
          disabled={planning || !goal.trim()}
          className="inline-flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-semibold bg-violet-600 text-white hover:bg-violet-700 disabled:opacity-50 transition"
        >
          <Sparkles className="w-3.5 h-3.5" />
          {planning ? 'Planning…' : 'Propose Skill'}
        </button>
        <button
          type="button"
          disabled={planning || !goal.trim()}
          onClick={handleProposeChain}
          className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-slate-900 text-white hover:bg-slate-800 disabled:opacity-50 transition"
        >
          Propose Chain
        </button>
      </form>

      {chainRes && chainRes.refused && (
        <div className="rounded-2xl bg-amber-50 border border-amber-200 p-3 flex items-start justify-between gap-3 text-[11px] text-amber-900">
          <div className="flex items-start gap-2">
            <ShieldAlert className="w-4 h-4 text-amber-600 shrink-0 mt-0.5" />
            <div>
              <div className="font-semibold">Chain Refused ({chainRes.reason_code || 'unsupported'})</div>
              <div className="text-amber-800">{String(chainRes.chain?.display_summary || '')}</div>
            </div>
          </div>
          <button type="button" onClick={() => setChainRes(null)} className="p-1 rounded-lg hover:bg-amber-100">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {chainRes && !chainRes.refused && Array.isArray(chainRes.chain?.steps) && (
        <div className="rounded-2xl bg-white/85 border border-slate-300 p-3 space-y-2 text-[11px]">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="font-semibold text-slate-900">
              Proposed Chain ({chainRes.chain.steps.length} steps) · {chainRes.model} · {chainRes.latency_ms}ms
            </span>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => setChainRes(null)}
                className="px-2.5 py-1 rounded-lg bg-slate-100 text-slate-700 hover:bg-slate-200"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={executing}
                onClick={handleApproveChain}
                className="inline-flex items-center gap-1 px-3 py-1 rounded-lg bg-emerald-600 text-white font-semibold hover:bg-emerald-700 disabled:opacity-50"
              >
                <Play className="w-3 h-3" />
                {executing ? 'Running…' : 'Approve & Run Chain'}
              </button>
            </div>
          </div>
          <div className="space-y-1">
            {chainRes.chain.steps.map((s: any, idx: number) => (
              <div key={idx} className="flex items-center gap-2 px-2.5 py-1 rounded-lg bg-slate-50 border border-slate-100">
                <span className="font-semibold text-slate-500">{idx + 1}.</span>
                <span className="px-1.5 py-0.5 rounded bg-slate-900 text-white text-[9px] font-semibold">{String(s.app_id)}</span>
                <span className="font-mono text-[10px] text-emerald-700">{String(s.skill_id)}</span>
                <span className="text-slate-600 truncate">{String(s.display_summary || '')}</span>
              </div>
            ))}
          </div>
        </div>
      )}

      {error && (
        <div className="text-[11px] text-red-700 bg-red-50 border border-red-200 rounded-xl px-3 py-2">
          {error}
        </div>
      )}

      {proposalRes && proposalRes.refused && (
        <div className="rounded-2xl bg-amber-50 border border-amber-200 p-3 flex items-start justify-between gap-3 text-[11px] text-amber-900">
          <div className="flex items-start gap-2">
            <ShieldAlert className="w-4 h-4 text-amber-600 shrink-0 mt-0.5" />
            <div className="space-y-0.5">
              <div className="font-semibold">
                Refused ({proposalRes.reason_code || 'unsupported'})
              </div>
              <div className="text-amber-800">{proposalRes.proposal.display_summary}</div>
            </div>
          </div>
          <button
            type="button"
            onClick={() => setProposalRes(null)}
            className="p-1 rounded-lg hover:bg-amber-100"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {proposalRes && !proposalRes.refused && (
        <div className="rounded-2xl bg-white/85 border border-violet-200 p-3 space-y-2 text-[11px]">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="px-2 py-0.5 rounded-full bg-slate-900 text-white font-semibold text-[10px]">
                {proposalRes.proposal.app_id}
              </span>
              <span className="px-2 py-0.5 rounded-full bg-emerald-50 text-emerald-700 border border-emerald-200 font-mono text-[10px]">
                {proposalRes.proposal.skill_id}
              </span>
              <span className="text-[10px] text-slate-500">
                {proposalRes.model} · {proposalRes.latency_ms}ms · RAG {proposalRes.rag_provenance.example_count} ex
              </span>
            </div>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => setProposalRes(null)}
                className="px-2.5 py-1 rounded-lg bg-slate-100 text-slate-700 hover:bg-slate-200 transition"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={executing}
                onClick={handleApproveAndRun}
                className="inline-flex items-center gap-1 px-3 py-1 rounded-lg bg-emerald-600 text-white font-semibold hover:bg-emerald-700 disabled:opacity-50 transition"
              >
                <Play className="w-3 h-3" />
                {executing ? 'Running…' : 'Approve & Run'}
              </button>
            </div>
          </div>
          <div className="text-slate-700">{proposalRes.proposal.display_summary}</div>
        </div>
      )}

      {execResult && (
        <div className="rounded-2xl bg-white/80 border border-slate-200 p-3 space-y-2 text-[11px]">
          <div className="flex flex-wrap items-center gap-2">
            {execResult.verified ? (
              <CheckCircle2 className="w-4 h-4 text-emerald-600 shrink-0" />
            ) : (
              <XCircle className="w-4 h-4 text-rose-600 shrink-0" />
            )}
            <span className="font-semibold">
              {execResult.verified ? 'Verified' : execResult.blocked ? 'Blocked' : 'Not Verified'}:
            </span>
            <span className="text-slate-600">
              {execResult.detail || execResult.verification_detail || execResult.error || ''}
            </span>
            {execResult.untrusted_ui_data && (
              <span className="px-2 py-0.5 rounded-full bg-amber-50 text-amber-800 border border-amber-200 text-[9px] font-medium">
                Untrusted Content · Not Saved · {execResult.redaction_count ?? 0} redacted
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
                <div key={r.step_number} className="flex flex-wrap items-center justify-between gap-2 px-2.5 py-1 rounded-lg bg-slate-50 border border-slate-100 text-[10px]">
                  <span className="font-mono text-slate-700">{r.step_number}. {String(r.app_id)} · {String(r.skill_id)}</span>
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
