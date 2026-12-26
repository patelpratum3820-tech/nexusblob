import React, { useEffect, useState } from 'react';
import { Database, Download, RefreshCw, ShieldCheck } from 'lucide-react';
import { api } from '../../services/api';
import { emitNexusToast } from '../common/ToastStack';

interface LearningLabReport {
  total_input_records: number;
  buckets: {
    verified_success: number;
    verified_failure: number;
    unverified: number;
    rejected_unsafe: number;
  };
  redaction_count: number;
  deduplicated_count: number;
  sft_exportable_count: number;
  preference_pairs_count: number;
  readiness_summary: string;
}

export const LearningLabPanel: React.FC = () => {
  const [report, setReport] = useState<LearningLabReport | null>(null);
  const [loading, setLoading] = useState(false);
  const [consent, setConsent] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  const loadReport = async () => {
    setLoading(true);
    try {
      const data = await api.learningLab.report();
      setReport(data);
    } catch (_) {
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    loadReport();
  }, []);

  const handleExport = async () => {
    if (!consent) {
      setNotice('Please confirm local export consent before exporting JSONL datasets.');
      return;
    }
    setExporting(true);
    setNotice(null);
    try {
      const res = await api.learningLab.exportDataset(true);
      const msg = res?.sft_path
        ? `Exported locally: ${res.sft_path}`
        : 'Local JSONL dataset export completed.';
      setNotice(msg);
      emitNexusToast({ title: 'Learning Lab export saved', detail: msg, tone: 'success' });
      await loadReport();
    } catch (err: any) {
      const msg = err?.message || 'Export failed.';
      setNotice(msg);
      emitNexusToast({ title: 'Learning Lab export failed', detail: msg, tone: 'error' });
    } finally {
      setExporting(false);
    }
  };

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-3 nx-reveal">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
          <Database className="w-4 h-4 text-indigo-600" />
          <span>Learning Lab</span>
          <span className="px-2 py-0.5 rounded-full text-[10px] font-medium bg-indigo-50 text-indigo-700 border border-indigo-200/70">
            Local-Only · Redacted
          </span>
        </div>
        <button
          type="button"
          onClick={loadReport}
          disabled={loading}
          className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-[11px] bg-white/70 border border-slate-200/80 hover:bg-white transition"
        >
          <RefreshCw className={`w-3 h-3 ${loading ? 'animate-spin' : ''}`} />
          Refresh
        </button>
      </div>

      {report && (
        <>
          <div className="grid grid-cols-2 sm:grid-cols-4 gap-2 text-[11px]">
            <div className="rounded-xl bg-emerald-50/70 border border-emerald-200/70 px-3 py-2">
              <div className="text-[10px] text-emerald-700">Verified Success</div>
              <div className="text-sm font-bold text-emerald-900">{report.buckets.verified_success}</div>
            </div>
            <div className="rounded-xl bg-amber-50/70 border border-amber-200/70 px-3 py-2">
              <div className="text-[10px] text-amber-700">Verified Failure</div>
              <div className="text-sm font-bold text-amber-900">{report.buckets.verified_failure}</div>
            </div>
            <div className="rounded-xl bg-slate-50 border border-slate-200/70 px-3 py-2">
              <div className="text-[10px] text-slate-600">Unverified</div>
              <div className="text-sm font-bold text-slate-800">{report.buckets.unverified}</div>
            </div>
            <div className="rounded-xl bg-rose-50/70 border border-rose-200/70 px-3 py-2">
              <div className="text-[10px] text-rose-700">Rejected Unsafe (never exported)</div>
              <div className="text-sm font-bold text-rose-900">{report.buckets.rejected_unsafe}</div>
            </div>
          </div>

          <div className="flex flex-wrap gap-3 text-[11px] text-slate-600">
            <span>Total traces: <strong>{report.total_input_records}</strong></span>
            <span>Redactions: <strong>{report.redaction_count}</strong></span>
            <span>Deduped: <strong>{report.deduplicated_count}</strong></span>
            <span>SFT ready: <strong>{report.sft_exportable_count}</strong></span>
            <span>DPO pairs: <strong>{report.preference_pairs_count}</strong></span>
          </div>

          <div className="text-[11px] text-slate-500">{report.readiness_summary}</div>
        </>
      )}

      <div className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-slate-200/60">
        <label className="inline-flex items-center gap-2 text-[11px] text-slate-700">
          <input
            type="checkbox"
            checked={consent}
            onChange={(e) => setConsent(e.target.checked)}
          />
          <ShieldCheck className="w-3.5 h-3.5 text-emerald-600" />
          <span>I consent to writing redacted local JSONL exports (no uploads).</span>
        </label>
        <button
          type="button"
          disabled={!consent || exporting}
          onClick={handleExport}
          className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-xl text-xs font-semibold bg-indigo-600 text-white hover:bg-indigo-700 disabled:opacity-40 transition"
        >
          <Download className="w-3.5 h-3.5" />
          {exporting ? 'Exporting…' : 'Export Local JSONL'}
        </button>
      </div>

      {notice && (
        <div className="text-[11px] text-slate-700 bg-white/80 border border-slate-200 rounded-xl px-3 py-2 break-all">
          {notice}
        </div>
      )}
    </div>
  );
};
