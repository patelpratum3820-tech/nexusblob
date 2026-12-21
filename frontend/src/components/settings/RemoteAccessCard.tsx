import React, { useEffect, useState } from 'react';
import { Lock, QrCode, ShieldAlert, Smartphone, Trash2, WifiOff } from 'lucide-react';
import { api } from '../../services/api';
import { RemoteAccessStatusResponse } from '../../types';

export const RemoteAccessCard: React.FC = () => {
  const [remote, setRemote] = useState<RemoteAccessStatusResponse>({
    enabled: false,
    warning: 'Remote access is OFF by default. Enable only over your private Tailscale CGNAT network (100.64.0.0/10).',
    tailscale_ip: '',
    detected_tailscale_ips: [],
    browser_profile_path: '',
    browser_profile_note: 'Use a separate secondary browser profile logged into a dedicated account. AI never reads or types passwords.',
    session_unlocked: true,
    sqlcipher: { sqlcipher_driver_installed: false, encrypted_backup_available: true, note: '' },
    devices: [],
    approvals: [],
    audit_logs: [],
  });
  const [tailscaleIp, setTailscaleIp] = useState('');
  const [browserProfile, setBrowserProfile] = useState('');
  const [confirmRisk, setConfirmRisk] = useState(false);
  const [qrData, setQrData] = useState<{ pairing_url: string; qr_svg: string; expires_in_sec: number } | null>(null);
  const [passphrase, setPassphrase] = useState('');
  const [notice, setNotice] = useState<{ text: string; isError?: boolean } | null>(null);

  const loadRemote = async () => {
    try {
      const st = await api.remote.status();
      setRemote(st);
      if (st.tailscale_ip) setTailscaleIp(st.tailscale_ip);
      else if (st.detected_tailscale_ips?.length) setTailscaleIp(st.detected_tailscale_ips[0]);
      if (st.browser_profile_path) setBrowserProfile(st.browser_profile_path);
    } catch (_) {}
  };

  useEffect(() => {
    void loadRemote();
  }, []);

  const handleEnable = async () => {
    setNotice(null);
    try {
      const updated = await api.remote.setConfig({
        enabled: true,
        tailscale_ip: tailscaleIp.trim(),
        browser_profile_path: browserProfile.trim(),
        confirm_risk: confirmRisk,
      });
      setRemote(updated);
      setNotice({ text: `Tailscale remote access enabled strictly on ${updated.tailscale_ip}.` });
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not enable remote access.', isError: true });
    }
  };

  const handleDisableNow = async () => {
    setNotice(null);
    setQrData(null);
    try {
      await api.remote.disableNow();
      await loadRemote();
      setNotice({ text: 'Remote access disabled immediately and pending pairing codes revoked.' });
    } catch (err: any) {
      setNotice({ text: err?.message || 'Failed to disable remote access.', isError: true });
    }
  };

  const handleGenerateQr = async () => {
    setNotice(null);
    try {
      const res = await api.remote.createQr(8765);
      setQrData(res);
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not generate pairing QR.', isError: true });
    }
  };

  const handleRevokeDevice = async (devId: string) => {
    try {
      await api.remote.revokeDevice(devId);
      await loadRemote();
    } catch (_) {}
  };

  const handleEncryptBackup = async (e: React.FormEvent) => {
    e.preventDefault();
    setNotice(null);
    try {
      const res = await api.remote.encryptBackup(passphrase);
      setPassphrase('');
      setNotice({ text: `Exported encrypted backup: ${res.backup_name}` });
      await loadRemote();
    } catch (err: any) {
      setNotice({ text: err?.message || 'Encrypted backup failed.', isError: true });
    }
  };

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Smartphone className="w-4 h-4 text-spatial-teal" />
            <span>Optional Remote Access (Tailscale Only · OFF by Default)</span>
          </h2>
          <p className="text-[11.5px] text-spatial-muted mt-0.5">
            {remote.warning}
          </p>
        </div>

        <button
          type="button"
          onClick={() => void handleDisableNow()}
          className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full bg-rose-500/15 hover:bg-rose-500/25 border border-rose-500/35 text-spatial-red text-xs font-semibold shrink-0"
        >
          <WifiOff className="w-3.5 h-3.5" />
          <span>Disable Remote Access Now</span>
        </button>
      </div>

      {!remote.session_unlocked && remote.session_lock_warning && (
        <div className="rounded-2xl bg-amber-500/10 border border-amber-500/25 px-3.5 py-2 text-xs text-spatial-amber flex items-center gap-2">
          <ShieldAlert className="w-4 h-4 shrink-0" />
          <span>{remote.session_lock_warning}</span>
        </div>
      )}

      {notice && (
        <div
          className={`px-3.5 py-2 rounded-2xl border text-xs ${
            notice.isError
              ? 'bg-rose-500/10 border-rose-500/25 text-spatial-red'
              : 'bg-emerald-500/10 border-emerald-500/25 text-spatial-green'
          }`}
        >
          {notice.text}
        </div>
      )}

      <div className="vision-field rounded-2xl p-3.5 space-y-2.5 text-xs">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
          <div>
            <label className="text-[11px] text-spatial-muted block mb-1">Tailscale IPv4 (100.64.0.0/10)</label>
            <input
              type="text"
              value={tailscaleIp}
              onChange={(e) => setTailscaleIp(e.target.value)}
              placeholder="e.g. 100.84.12.9"
              className="w-full h-8 px-3 rounded-full vision-field text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
            />
          </div>
          <div>
            <label className="text-[11px] text-spatial-muted block mb-1">Dedicated Browser Profile (Secondary Account)</label>
            <input
              type="text"
              value={browserProfile}
              onChange={(e) => setBrowserProfile(e.target.value)}
              placeholder="Optional isolated browser profile folder"
              className="w-full h-8 px-3 rounded-full vision-field text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
            />
          </div>
        </div>
        <p className="text-[10.5px] text-spatial-muted">{remote.browser_profile_note}</p>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <label className="inline-flex items-center gap-2 cursor-pointer text-[11px] text-spatial-ink">
            <input
              type="checkbox"
              checked={confirmRisk}
              onChange={(e) => setConfirmRisk(e.target.checked)}
              className="rounded border-black/20"
            />
            <span>I understand remote status/approval access runs strictly over Tailscale</span>
          </label>

          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={!confirmRisk || !tailscaleIp.trim()}
              onClick={() => void handleEnable()}
              className="px-3.5 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold hover:opacity-90 disabled:opacity-40"
            >
              {remote.enabled ? 'Update Tailscale Config' : 'Enable Tailscale Remote'}
            </button>
            <button
              type="button"
              disabled={!remote.enabled}
              onClick={() => void handleGenerateQr()}
              className="inline-flex items-center gap-1 px-3 py-1.5 rounded-full vision-field text-[11px] font-semibold text-spatial-ink disabled:opacity-40"
            >
              <QrCode className="w-3.5 h-3.5 text-spatial-teal" />
              <span>QR Pair</span>
            </button>
          </div>
        </div>
      </div>

      {qrData && (
        <div className="vision-field rounded-2xl p-3.5 flex flex-wrap items-center gap-4 text-xs">
          {qrData.qr_svg && (
            <img
              src={`data:image/svg+xml;utf8,${encodeURIComponent(qrData.qr_svg)}`}
              alt="Tailscale Pairing QR"
              className="w-28 h-28 rounded-xl bg-white p-1.5 shrink-0"
            />
          )}
          <div className="min-w-0 flex-1 space-y-1">
            <div className="font-semibold text-spatial-ink">One-Time QR Pairing (Expires in {qrData.expires_in_sec}s)</div>
            <div className="font-mono text-[10.5px] text-spatial-teal break-all">{qrData.pairing_url}</div>
          </div>
        </div>
      )}

      {remote.devices.length > 0 && (
        <div className="space-y-1.5">
          <span className="text-[10.5px] font-semibold uppercase tracking-wider text-spatial-muted block">
            Paired Devices ({remote.devices.length})
          </span>
          {remote.devices.map((d) => (
            <div key={d.id} className="vision-field rounded-2xl px-3 py-2 flex items-center justify-between gap-2 text-xs">
              <div>
                <span className="font-semibold text-spatial-ink">{d.device_name}</span>{' '}
                <span className="font-mono text-[10.5px] text-spatial-muted">({d.token_prefix}…)</span>
              </div>
              {d.revoked ? (
                <span className="text-[10.5px] text-spatial-red font-mono">Revoked</span>
              ) : (
                <button
                  type="button"
                  onClick={() => void handleRevokeDevice(d.id)}
                  className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-rose-500/15 text-spatial-red text-[10.5px] font-semibold"
                >
                  <Trash2 className="w-3 h-3" />
                  <span>Revoke</span>
                </button>
              )}
            </div>
          ))}
        </div>
      )}

      <details className="pt-1 border-t border-black/[0.06] dark:border-white/[0.08] text-[11px]">
        <summary className="cursor-pointer font-medium text-spatial-muted hover:text-spatial-ink inline-flex items-center gap-1.5">
          <Lock className="w-3.5 h-3.5 text-spatial-teal" />
          <span>Optional Database Encryption &amp; Audit ({remote.audit_logs.length} events)</span>
        </summary>
        <div className="mt-2.5 space-y-2.5">
          <p className="text-spatial-muted">{remote.sqlcipher.note}</p>
          <form onSubmit={handleEncryptBackup} className="flex items-center gap-2">
            <input
              type="password"
              value={passphrase}
              onChange={(e) => setPassphrase(e.target.value)}
              placeholder="Passphrase (min 10 chars) for encrypted DB backup..."
              className="flex-1 h-8 px-3 rounded-full vision-field text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
            />
            <button
              type="submit"
              disabled={passphrase.length < 10}
              className="px-3.5 h-8 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold disabled:opacity-40"
            >
              Export Encrypted Copy
            </button>
          </form>
        </div>
      </details>
    </div>
  );
};
