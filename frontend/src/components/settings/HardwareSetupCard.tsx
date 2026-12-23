import React, { useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Cpu,
  Download,
  Eye,
  HardDrive,
  RefreshCw,
  Scale,
  ShieldCheck,
  Sparkles,
  Trash2,
} from 'lucide-react';
import { api } from '../../services/api';
import { HardwareSetupStatusResponse, SetupCatalogModelItem } from '../../types';

type PendingLifecycleIntent = {
  action: 'pull' | 'update' | 'remove';
  tag: string;
  token: string;
  warningSummary: string;
};

export const HardwareSetupCard: React.FC = () => {
  const [setupStatus, setSetupStatus] = useState<HardwareSetupStatusResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [busyTag, setBusyTag] = useState<string | null>(null);
  const [acceptedLicenses, setAcceptedLicenses] = useState<Record<string, boolean>>({});
  const [pendingIntent, setPendingIntent] = useState<PendingLifecycleIntent | null>(null);
  const [confirmOverwriteChecked, setConfirmOverwriteChecked] = useState(false);
  const [removeTagInput, setRemoveTagInput] = useState('');
  const [removeChecked, setRemoveChecked] = useState(false);
  const [notice, setNotice] = useState<{ text: string; isError?: boolean } | null>(null);
  const [scanningGguf, setScanningGguf] = useState(false);
  const [copyingGgufPath, setCopyingGgufPath] = useState<string | null>(null);
  const [foundGgufFiles, setFoundGgufFiles] = useState<
    Array<{ fileName: string; sourcePath: string; sizeGb: number; alreadyInModels: boolean }>
  >([]);

  const handleScanGguf = async (silent: boolean = false) => {
    const fn = window.nexusAPI?.system?.scanGgufModels;
    if (!fn) {
      if (!silent) {
        setNotice({ text: 'GGUF PC scan requires the NexusBlob desktop app.', isError: true });
      }
      return;
    }
    setScanningGguf(true);
    if (!silent) setNotice(null);
    try {
      const res = await fn();
      setFoundGgufFiles(res.files || []);
      if (!silent) {
        setNotice({
          text:
            res.files.length > 0
              ? `Found ${res.files.length} valid .gguf model(s) on your PC.`
              : 'No .gguf files found in Downloads, Desktop, Documents, or common model folders.',
        });
      }
    } catch (err: any) {
      if (!silent) {
        setNotice({ text: err?.message || 'Could not scan PC for .gguf files.', isError: true });
      }
    } finally {
      setScanningGguf(false);
    }
  };

  const handleCopyAllGguf = async () => {
    const fn = window.nexusAPI?.system?.copyGgufModel;
    if (!fn) return;
    const pending = foundGgufFiles.filter((f) => !f.alreadyInModels);
    if (pending.length === 0) return;
    setCopyingGgufPath('__all__');
    setNotice(null);
    let copied = 0;
    try {
      for (const f of pending) {
        const res = await fn(f.sourcePath);
        if (!res?.error) {
          copied++;
          setFoundGgufFiles((prev) =>
            prev.map((item) =>
              item.sourcePath === f.sourcePath ? { ...item, alreadyInModels: true } : item
            )
          );
        }
      }
      setNotice({ text: `Copied ${copied} of ${pending.length} .gguf model(s) into backend/models/.` });
    } catch (err: any) {
      setNotice({ text: err?.message || 'Failed to copy .gguf models.', isError: true });
    } finally {
      setCopyingGgufPath(null);
    }
  };

  const handleCopyGguf = async (sourcePath: string) => {
    const fn = window.nexusAPI?.system?.copyGgufModel;
    if (!fn) return;
    setCopyingGgufPath(sourcePath);
    setNotice(null);
    try {
      const res = await fn(sourcePath);
      if (res?.error) {
        setNotice({ text: res.error, isError: true });
      } else {
        setNotice({ text: `Copied ${res.fileName} into backend/models/. Refresh model selector to use it.` });
        setFoundGgufFiles((prev) =>
          prev.map((f) => (f.sourcePath === sourcePath ? { ...f, alreadyInModels: true } : f))
        );
      }
    } catch (err: any) {
      setNotice({ text: err?.message || 'Failed to copy .gguf file.', isError: true });
    } finally {
      setCopyingGgufPath(null);
    }
  };

  const handleImportGgufDialog = async () => {
    const fn = window.nexusAPI?.system?.importGgufModel;
    if (!fn) return;
    setNotice(null);
    try {
      const res = await fn();
      if (!res) return;
      if (res.error) setNotice({ text: res.error, isError: true });
      else setNotice({ text: `Imported ${res.fileName} into backend/models/.` });
    } catch (err: any) {
      setNotice({ text: err?.message || 'GGUF import failed.', isError: true });
    }
  };

  const loadSetup = async () => {
    setLoading(true);
    try {
      const data = await api.ai.getSetupStatus();
      setSetupStatus(data);
    } catch (_) {
      // Initial offline/startup grace
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void loadSetup();
    if (window.nexusAPI?.system?.scanGgufModels) {
      void handleScanGguf(true);
    }
  }, []);

  const handlePrepareLifecycle = async (action: 'pull' | 'update' | 'remove', model: SetupCatalogModelItem) => {
    setNotice(null);
    if (action === 'pull' && !acceptedLicenses[model.tag]) {
      setNotice({
        text: `Confirm the "${model.license}" license checkbox for ${model.display_name} first.`,
        isError: true,
      });
      return;
    }
    setBusyTag(model.tag);
    try {
      const intent = await api.ai.confirmSetupIntent(action, model.tag);
      setPendingIntent({
        action,
        tag: model.tag,
        token: intent.confirmation_token,
        warningSummary: intent.warning_summary || `${action} ${model.tag}`,
      });
      setConfirmOverwriteChecked(false);
      setRemoveTagInput('');
      setRemoveChecked(false);
    } catch (err: any) {
      setNotice({ text: err?.message || `Failed to prepare ${action} for ${model.tag}.`, isError: true });
    } finally {
      setBusyTag(null);
    }
  };

  const handleExecuteIntent = async (model: SetupCatalogModelItem) => {
    if (!pendingIntent || pendingIntent.tag !== model.tag) return;
    setNotice(null);
    setBusyTag(model.tag);
    try {
      if (pendingIntent.action === 'pull') {
        const res = await api.ai.pullSetupModel(
          model.tag,
          true,
          Boolean(model.is_chat_allowed && !model.supports_vision),
          pendingIntent.token
        );
        const bmarkItem = res?.benchmark?.results?.[0];
        const speedText =
          bmarkItem && bmarkItem.status === 'ok'
            ? ` Benchmark: ${bmarkItem.tokens_per_second} tok/s.`
            : '';
        setNotice({
          text: `Pulled ${model.display_name} (${model.license}) via local Ollama.${speedText}`,
        });
      } else if (pendingIntent.action === 'update') {
        await api.ai.updateSetupModel(model.tag, confirmOverwriteChecked, pendingIntent.token);
        setNotice({ text: `Updated local weights for ${model.tag}.` });
      } else if (pendingIntent.action === 'remove') {
        await api.ai.removeSetupModel(model.tag, removeTagInput, removeChecked, pendingIntent.token);
        setNotice({ text: `Removed ${model.tag} cleanly from local Ollama.` });
      }
      setPendingIntent(null);
      await loadSetup();
    } catch (err: any) {
      setNotice({ text: err?.message || `Lifecycle operation failed for ${model.tag}.`, isError: true });
    } finally {
      setBusyTag(null);
    }
  };

  const handleDismissToggle = async () => {
    if (!setupStatus) return;
    try {
      await api.ai.dismissSetup(!setupStatus.setup_dismissed);
      await loadSetup();
    } catch (_) {}
  };

  const fitPillClass = (fit: SetupCatalogModelItem['fit_status']) => {
    if (fit === 'compatible' || fit === 'recommended')
      return 'bg-emerald-500/15 text-spatial-green border-emerald-500/30';
    if (fit === 'limited' || fit === 'optional' || fit === 'heavy_restricted')
      return 'bg-amber-500/15 text-spatial-amber border-amber-500/30';
    return 'bg-rose-500/15 text-spatial-red border-rose-500/30';
  };

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-spatial-teal" />
            <span>Hardware-Aware Model Setup &amp; Shipped Catalog</span>
          </h2>
          <p className="text-[11.5px] text-spatial-muted mt-0.5">
            Recommendations come from the bundled catalog JSON (no remote library scraping) matched to your PC&apos;s RAM &amp; disk.
          </p>
        </div>

        <div className="flex items-center gap-2">
          {setupStatus && (
            <button
              type="button"
              onClick={() => void handleDismissToggle()}
              className="px-3 py-1.5 rounded-full vision-field text-[11px] font-medium text-spatial-muted hover:text-spatial-ink"
            >
              {setupStatus.setup_dismissed ? 'Show First-Run Prompt' : 'Mark Setup Done'}
            </button>
          )}
          <button
            type="button"
            onClick={() => void loadSetup()}
            disabled={loading}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full vision-field text-xs font-medium text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08] disabled:opacity-50"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
            <span>Check PC</span>
          </button>
        </div>
      </div>

      {setupStatus && (
        <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5 text-[11.5px]">
          <div className="vision-field rounded-2xl p-3">
            <div className="flex items-center gap-1.5 text-spatial-muted text-[10.5px]">
              <Cpu className="w-3.5 h-3.5 text-spatial-teal" />
              <span>Detected Hardware</span>
            </div>
            <div className="font-semibold text-spatial-ink mt-1 truncate" title={setupStatus.host.cpu_name}>
              {setupStatus.host.cpu_name}
            </div>
            <div className="text-[10.5px] text-spatial-muted">
              {setupStatus.host.hardware_tier_label} · {setupStatus.host.cpu_threads} threads
            </div>
          </div>

          <div className="vision-field rounded-2xl p-3">
            <div className="flex items-center gap-1.5 text-spatial-muted text-[10.5px]">
              <HardDrive className="w-3.5 h-3.5 text-spatial-teal" />
              <span>RAM &amp; Storage</span>
            </div>
            <div className="font-semibold text-spatial-ink mt-1">
              {setupStatus.host.ram_total_gb} GB RAM ({setupStatus.host.ram_available_gb} GB free)
            </div>
            <div className="text-[10.5px] text-spatial-muted">
              {setupStatus.host.disk_free_gb ?? '—'} GB free on {setupStatus.host.disk_drive}
            </div>
          </div>

          <div className="vision-field rounded-2xl p-3">
            <div className="flex items-center gap-1.5 text-spatial-muted text-[10.5px]">
              <ShieldCheck className="w-3.5 h-3.5 text-spatial-green" />
              <span>Local Ollama Status</span>
            </div>
            <div className="font-semibold text-spatial-ink mt-1">
              {setupStatus.ollama_available
                ? `Ollama ${setupStatus.ollama_version ? `v${setupStatus.ollama_version}` : 'Ready'} (127.0.0.1)`
                : 'Ollama Offline'}
            </div>
            <div className="text-[10.5px] text-spatial-muted truncate" title={setupStatus.host.gpu_name}>
              {setupStatus.host.gpu_name} ·{' '}
              {setupStatus.host.vram_dedicated_gb != null
                ? `${setupStatus.host.vram_dedicated_gb} GB VRAM`
                : setupStatus.host.shared_gpu_memory_gb != null
                ? `${setupStatus.host.shared_gpu_memory_gb} GB Shared`
                : 'VRAM unverified'}
            </div>
          </div>
        </div>
      )}

      {notice && (
        <div
          className={`px-3.5 py-2.5 rounded-2xl border text-xs ${
            notice.isError
              ? 'bg-rose-500/10 border-rose-500/25 text-spatial-red'
              : 'bg-emerald-500/10 border-emerald-500/25 text-spatial-green'
          }`}
        >
          {notice.text}
        </div>
      )}

      {/* One-Click Local GGUF Model Finder & Copier */}
      <div className="vision-field rounded-2xl p-3.5 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="text-xs font-semibold text-spatial-ink">
              Find &amp; Import Local <code className="font-mono">.gguf</code> Models
            </div>
            <p className="text-[10.5px] text-spatial-muted">
              Scans Downloads, Desktop, Documents &amp; model folders and copies valid GGUF files into <code className="font-mono">backend/models/</code> (originals stay untouched).
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              disabled={scanningGguf}
              onClick={() => void handleScanGguf(false)}
              className="px-3 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold disabled:opacity-40"
            >
              {scanningGguf ? 'Scanning...' : 'Rescan PC'}
            </button>
            {foundGgufFiles.some((f) => !f.alreadyInModels) && (
              <button
                type="button"
                disabled={copyingGgufPath !== null}
                onClick={() => void handleCopyAllGguf()}
                className="px-3 py-1.5 rounded-full bg-emerald-500/15 border border-emerald-500/30 text-spatial-green text-[11px] font-semibold disabled:opacity-40"
              >
                {copyingGgufPath === '__all__' ? 'Copying All...' : 'Copy All'}
              </button>
            )}
            <button
              type="button"
              onClick={() => void handleImportGgufDialog()}
              className="px-3 py-1.5 rounded-full vision-field text-[11px] font-medium text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]"
            >
              Browse File
            </button>
            <button
              type="button"
              onClick={() => void window.nexusAPI?.system?.openModelsFolder?.()}
              className="px-3 py-1.5 rounded-full vision-field text-[11px] font-medium text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]"
            >
              Open Folder
            </button>
          </div>
        </div>
        {foundGgufFiles.length > 0 && (
          <div className="space-y-1.5 max-h-40 overflow-y-auto pr-1">
            {foundGgufFiles.map((f) => (
              <div
                key={f.sourcePath}
                className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-xl bg-black/[0.04] dark:bg-white/[0.05] text-[11px]"
              >
                <div className="min-w-0 flex-1">
                  <div className="font-mono font-medium text-spatial-ink truncate">{f.fileName}</div>
                  <div className="text-[10px] text-spatial-muted truncate" title={f.sourcePath}>
                    {f.sizeGb} GB · {f.sourcePath}
                  </div>
                </div>
                {f.alreadyInModels ? (
                  <span className="px-2.5 py-0.5 rounded-full bg-emerald-500/15 text-spatial-green font-semibold shrink-0">
                    Ready in App
                  </span>
                ) : (
                  <button
                    type="button"
                    disabled={copyingGgufPath !== null}
                    onClick={() => void handleCopyGguf(f.sourcePath)}
                    className="px-2.5 py-1 rounded-full bg-spatial-ink text-spatial-inv font-semibold disabled:opacity-40 shrink-0"
                  >
                    {copyingGgufPath === f.sourcePath ? 'Copying...' : 'Copy to App'}
                  </button>
                )}
              </div>
            ))}
          </div>
        )}
      </div>

      {setupStatus?.models && (
        <div className="space-y-2.5 max-h-[380px] overflow-y-auto pr-1">
          {setupStatus.models.map((m) => (
            <div key={m.tag} className="vision-field rounded-2xl p-3.5 space-y-2">
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-xs font-semibold text-spatial-ink">{m.display_name}</span>
                    <span className="text-[10px] font-mono text-spatial-muted">{m.tag}</span>
                    <span className={`px-2 py-0.5 rounded-full border text-[10px] font-medium ${fitPillClass(m.fit_status)}`}>
                      {m.fit_label}
                    </span>
                    {m.supports_vision && (
                      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-violet-500/15 border border-violet-500/30 text-violet-400 text-[10px] font-semibold">
                        <Eye className="w-3 h-3" />
                        <span>Vision</span>
                      </span>
                    )}
                    {m.license_provenance_status === 'unresolved' && (
                      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-amber-500/15 border border-amber-500/30 text-spatial-amber text-[10px] font-semibold">
                        <AlertTriangle className="w-3 h-3" />
                        <span>License Unresolved</span>
                      </span>
                    )}
                    {m.is_installed && (
                      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-emerald-500/15 text-spatial-green text-[10px] font-semibold">
                        <CheckCircle2 className="w-3 h-3" />
                        <span>Installed</span>
                      </span>
                    )}
                  </div>
                  <p className="text-[11px] text-spatial-muted mt-0.5">
                    {m.role_label} · {m.size_gb} GB
                    {m.quantization ? ` (${m.quantization})` : ''} · Min Free {m.min_ram_gb} GB
                    {m.estimated_runtime_gb ? ` · ~${m.estimated_runtime_gb} GB runtime` : ''}
                    {m.language_support && m.language_support !== 'Multilingual' ? ` · ${m.language_support}` : ''}
                    {m.measured_tokens_per_second ? ` · Measured ${m.measured_tokens_per_second} tok/s` : ''}
                  </p>
                  <p className="text-[10.5px] text-spatial-muted mt-0.5">{m.fit_reason}</p>
                </div>

                {!m.is_installed ? (
                  <button
                    type="button"
                    disabled={busyTag !== null || !setupStatus.ollama_available || !acceptedLicenses[m.tag]}
                    onClick={() => void handlePrepareLifecycle('pull', m)}
                    className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold hover:opacity-90 disabled:opacity-40 shrink-0"
                  >
                    <Download className="w-3.5 h-3.5" />
                    <span>{busyTag === m.tag ? 'Working...' : 'Download'}</span>
                  </button>
                ) : (
                  <div className="flex items-center gap-1.5 shrink-0">
                    <button
                      type="button"
                      disabled={busyTag !== null || !setupStatus.ollama_available}
                      onClick={() => void handlePrepareLifecycle('update', m)}
                      className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full vision-field text-[11px] font-medium text-spatial-ink hover:bg-black/[0.08] dark:hover:bg-white/[0.1] disabled:opacity-40"
                    >
                      <RefreshCw className="w-3 h-3" />
                      <span>Update</span>
                    </button>
                    <button
                      type="button"
                      disabled={busyTag !== null || !setupStatus.ollama_available}
                      onClick={() => void handlePrepareLifecycle('remove', m)}
                      className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-rose-500/10 border border-rose-500/25 text-spatial-red text-[11px] font-medium hover:bg-rose-500/20 disabled:opacity-40"
                    >
                      <Trash2 className="w-3 h-3" />
                      <span>Remove</span>
                    </button>
                  </div>
                )}
              </div>

              {pendingIntent && pendingIntent.tag === m.tag && (
                <div className="rounded-xl bg-black/[0.04] dark:bg-white/[0.05] border border-black/10 dark:border-white/15 p-3 space-y-2 text-[11px]">
                  <p className="text-spatial-ink font-medium">{pendingIntent.warningSummary}</p>
                  {pendingIntent.action === 'update' && (
                    <label className="flex items-center gap-1.5 text-spatial-ink cursor-pointer">
                      <input
                        type="checkbox"
                        checked={confirmOverwriteChecked}
                        onChange={(e) => setConfirmOverwriteChecked(e.target.checked)}
                      />
                      <span>I understand updating may replace weights for tag {m.tag}.</span>
                    </label>
                  )}
                  {pendingIntent.action === 'remove' && (
                    <div className="space-y-1.5">
                      <input
                        type="text"
                        value={removeTagInput}
                        onChange={(e) => setRemoveTagInput(e.target.value)}
                        placeholder={`Type ${m.tag} to confirm`}
                        className="w-full px-2.5 py-1 rounded-lg bg-white/80 dark:bg-black/40 border border-black/15 dark:border-white/15 text-xs font-mono text-spatial-ink"
                      />
                      <label className="flex items-center gap-1.5 text-spatial-red cursor-pointer">
                        <input
                          type="checkbox"
                          checked={removeChecked}
                          onChange={(e) => setRemoveChecked(e.target.checked)}
                        />
                        <span>Confirm permanent local deletion (blocked if active in Ollama).</span>
                      </label>
                    </div>
                  )}
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      disabled={
                        busyTag === m.tag ||
                        (pendingIntent.action === 'update' && !confirmOverwriteChecked) ||
                        (pendingIntent.action === 'remove' && (!removeChecked || removeTagInput.trim() !== m.tag))
                      }
                      onClick={() => void handleExecuteIntent(m)}
                      className="px-3 py-1 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold disabled:opacity-40"
                    >
                      Confirm {pendingIntent.action}
                    </button>
                    <button
                      type="button"
                      onClick={() => setPendingIntent(null)}
                      className="px-3 py-1 rounded-full vision-field text-[11px] text-spatial-muted"
                    >
                      Cancel
                    </button>
                  </div>
                </div>
              )}

              <div className="flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-black/[0.06] dark:border-white/[0.08] text-[10.5px]">
                <span className="inline-flex items-center gap-1 text-spatial-muted">
                  <Scale className="w-3 h-3 text-spatial-teal" />
                  <strong>{m.license}:</strong> {m.license_summary}
                </span>

                {!m.is_installed && (
                  <label className="inline-flex items-center gap-1.5 cursor-pointer text-spatial-ink shrink-0">
                    <input
                      type="checkbox"
                      checked={Boolean(acceptedLicenses[m.tag])}
                      onChange={(e) =>
                        setAcceptedLicenses((prev) => ({ ...prev, [m.tag]: e.target.checked }))
                      }
                      className="rounded border-black/20"
                    />
                    <span>I accept {m.license}</span>
                  </label>
                )}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};
