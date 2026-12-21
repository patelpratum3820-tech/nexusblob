import React, { useEffect, useState } from 'react';
import { Check, ExternalLink, KeyRound, Mail, RefreshCw, ShieldAlert, Trash2 } from 'lucide-react';
import { api } from '../../services/api';
import { EmailNotifierStatusResponse } from '../../types';

export const EmailNotifierCard: React.FC = () => {
  const [status, setStatus] = useState<EmailNotifierStatusResponse>({
    enabled: false,
    provider_preset: 'gmail_app_password',
    imap_host: 'imap.gmail.com',
    imap_port: 993,
    username: '',
    webmail_base_url: 'https://mail.google.com/mail/u/0/#search/',
    company_domains: [],
    payment_keywords: [],
    last_sync_at: null,
    last_error: '',
    has_app_password: false,
    vault_available: true,
    read_only: true,
    stores_body: false,
    google_policy_note:
      'Restricted Gmail API scopes require OAuth Verification + annual CASA audit; NEXUS uses read-only IMAP + Windows Credential Manager or BYO local credentials.',
    unread_count: 0,
    notifications: [],
  });

  const [preset, setPreset] = useState('gmail_app_password');
  const [imapHost, setImapHost] = useState('imap.gmail.com');
  const [imapPort, setImapPort] = useState(993);
  const [username, setUsername] = useState('');
  const [appPassword, setAppPassword] = useState('');
  const [companyDomainsText, setCompanyDomainsText] = useState('');
  const [confirmRisk, setConfirmRisk] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [notice, setNotice] = useState<{ text: string; isError?: boolean } | null>(null);

  const loadStatus = async () => {
    try {
      const data = await api.email.status();
      setStatus(data);
      setPreset(data.provider_preset || 'gmail_app_password');
      setImapHost(data.imap_host || 'imap.gmail.com');
      setImapPort(data.imap_port || 993);
      setUsername(data.username || '');
      setCompanyDomainsText((data.company_domains || []).join(', '));
    } catch (_) {}
  };

  useEffect(() => {
    void loadStatus();
  }, []);

  const handlePresetChange = (nextPreset: string) => {
    setPreset(nextPreset);
    const entry = status.provider_presets?.[nextPreset];
    if (entry) {
      if (entry.imap_host) setImapHost(entry.imap_host);
      if (entry.imap_port) setImapPort(entry.imap_port);
    }
  };

  const handleSave = async (enable: boolean) => {
    setNotice(null);
    const parsedDomains = companyDomainsText
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    try {
      const updated = await api.email.saveConfig({
        enabled: enable,
        provider_preset: preset,
        imap_host: imapHost.trim(),
        imap_port: Number(imapPort) || 993,
        username: username.trim(),
        app_password: appPassword.trim() || undefined,
        company_domains: parsedDomains,
        confirm_risk: enable ? confirmRisk : true,
      });
      setStatus(updated);
      setAppPassword('');
      setNotice({
        text: enable
          ? 'Read-only Email Notifier enabled (App Password kept in Windows Credential Manager).'
          : 'Email Notifier disabled.',
      });
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not save Email Notifier settings.', isError: true });
    }
  };

  const handleSyncNow = async () => {
    setNotice(null);
    if (appPassword.trim()) {
      setNotice({
        text: 'You typed a new App Password — click "Save & Enable Read-Only" first so Check Now uses the updated password.',
        isError: true,
      });
      return;
    }
    setSyncing(true);
    try {
      const res = await api.email.syncNow(25);
      setStatus(res.status);
      const modeLabel = res.scan_mode === 'recent' ? 'recent inbox' : 'unseen';
      setNotice({ text: `Checked ${res.checked} ${modeLabel} mail(s); found ${res.new_count} new payment/company alert(s).` });
    } catch (err: any) {
      setNotice({ text: err?.message || 'IMAP sync failed.', isError: true });
    } finally {
      setSyncing(false);
    }
  };

  const handleClearVault = async () => {
    setNotice(null);
    try {
      const res = await api.email.clearCredentials();
      setStatus(res.status);
      setAppPassword('');
      setNotice({ text: 'App Password deleted from Windows Credential Manager and notifier turned OFF.' });
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not remove stored credential.', isError: true });
    }
  };

  const handleMarkSeen = async (id: string) => {
    try {
      await api.email.markSeen(id);
      await loadStatus();
    } catch (_) {}
  };

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Mail className="w-4 h-4 text-spatial-teal" />
            <span>Read-Only Email Notifier</span>
          </h2>
          <p className="text-[11.5px] text-spatial-muted mt-0.5">
            OFF by default. Processes mail locally, stores only sender, subject &amp; category (no body), and never runs actions from emails.
          </p>
        </div>
        <span
          className={`text-[10.5px] font-mono px-2.5 py-0.5 rounded-full font-medium shrink-0 ${
            status.enabled
              ? 'bg-emerald-500/15 text-spatial-green border border-emerald-500/25'
              : 'bg-black/[0.06] dark:bg-white/[0.08] text-spatial-muted'
          }`}
        >
          {status.enabled ? `READ-ONLY · ${status.unread_count} UNREAD` : 'OFF'}
        </span>
      </div>

      <div className="rounded-2xl bg-amber-500/10 border border-amber-500/25 p-3 text-[11.5px] text-spatial-ink flex items-start gap-2">
        <ShieldAlert className="w-4 h-4 text-amber-500 shrink-0 mt-0.5" />
        <div className="space-y-1">
          <p>{status.google_policy_note}</p>
          <p className="text-[10.5px] text-spatial-muted">
            Untrusted-email guard active: subjects and text are strictly passive metadata (`email_untrusted`) and never execute actions.
          </p>
        </div>
      </div>

      <details className="vision-field rounded-2xl px-3.5 py-2.5 text-[11px] text-spatial-muted">
        <summary className="cursor-pointer font-semibold text-spatial-ink select-none">
          How Email Notifier Works &amp; 3-Step Setup
        </summary>
        <ol className="list-decimal pl-4 mt-2 space-y-1 leading-relaxed">
          <li>
            <strong className="text-spatial-ink">Gmail App Password:</strong> In your Google Account → Security → enable 2-Step Verification → App Passwords → create a 16-character password (IMAP port 993 TLS).
          </li>
          <li>
            <strong className="text-spatial-ink">Save &amp; Enable:</strong> Enter your email + 16-character App Password (stored in Windows Credential Manager, never in SQLite), optionally add work domains (e.g. <code>company.com</code>), check confirmation, and click <em>Save &amp; Enable Read-Only</em>.
          </li>
          <li>
            <strong className="text-spatial-ink">Check Now:</strong> NEXUS checks unread inbox headers locally in RAM, alerts only on Payment &amp; Company emails with an Open link, and discards message bodies.
          </li>
        </ol>
      </details>

      {notice && (
        <div
          className={`rounded-2xl px-3 py-2 text-[11.5px] border ${
            notice.isError
              ? 'bg-red-500/10 border-red-500/25 text-spatial-red'
              : 'bg-emerald-500/10 border-emerald-500/25 text-spatial-green'
          }`}
        >
          {notice.text}
        </div>
      )}

      <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
        <label className="min-w-0 text-[11px] text-spatial-muted block">
          Provider / Credential Mode
          <select
            value={preset}
            onChange={(e) => handlePresetChange(e.target.value)}
            className="mt-1 w-full vision-field rounded-xl px-3 py-2 text-xs text-spatial-ink focus:outline-none"
          >
            <option value="gmail_app_password">Gmail (App Password · Vault)</option>
            <option value="outlook_imap">Outlook / Microsoft 365 (IMAP)</option>
            <option value="byo_custom_imap">Bring-Your-Own IMAP Host</option>
          </select>
        </label>

        <label className="min-w-0 text-[11px] text-spatial-muted block">
          Email Username
          <input
            type="email"
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            placeholder="you@gmail.com"
            className="mt-1 w-full min-w-0 vision-field rounded-xl px-3 py-2 text-xs text-spatial-ink"
          />
        </label>

        <div className="min-w-0 text-[11px] text-spatial-muted block">
          <span>IMAP Host &amp; Port (TLS)</span>
          <div className="mt-1 grid grid-cols-[minmax(0,1fr)_4.75rem] gap-2">
            <input
              type="text"
              aria-label="IMAP Host"
              value={imapHost}
              onChange={(e) => setImapHost(e.target.value)}
              placeholder="imap.gmail.com"
              className="min-w-0 w-full vision-field rounded-xl px-3 py-2 text-xs font-mono text-spatial-ink"
            />
            <input
              type="number"
              aria-label="IMAP Port"
              value={imapPort}
              onChange={(e) => setImapPort(Number(e.target.value))}
              className="min-w-0 w-full vision-field rounded-xl px-2 py-2 text-xs font-mono text-center text-spatial-ink"
            />
          </div>
        </div>

        <label className="min-w-0 text-[11px] text-spatial-muted block">
          <span className="flex items-center justify-between gap-2">
            <span className="truncate">App Password (Windows Vault)</span>
            <span className="text-[10px] font-mono text-spatial-teal shrink-0">
              {status.has_app_password ? 'Vault saved' : 'Not set'}
            </span>
          </span>
          <input
            type="password"
            value={appPassword}
            onChange={(e) => setAppPassword(e.target.value)}
            placeholder={status.has_app_password ? 'Saved in Windows Credential Manager' : '16-char App Password'}
            className="mt-1 w-full min-w-0 vision-field rounded-xl px-3 py-2 text-xs text-spatial-ink"
          />
        </label>
      </div>

      <label className="text-[11px] text-spatial-muted block">
        Company Domains (comma-separated, optional)
        <input
          type="text"
          value={companyDomainsText}
          onChange={(e) => setCompanyDomainsText(e.target.value)}
          placeholder="acmecorp.com, stripe.com"
          className="mt-1 w-full vision-field rounded-xl px-3 py-2 text-xs text-spatial-ink"
        />
      </label>

      <label className="flex items-start gap-2 text-[11px] text-spatial-ink cursor-pointer">
        <input
          type="checkbox"
          checked={confirmRisk}
          onChange={(e) => setConfirmRisk(e.target.checked)}
          className="mt-0.5 accent-spatial-teal"
        />
        <span>
          I confirm NEXUS will only perform read-only IMAP checks on demand, keep my password in Windows Credential Manager, and store only sender/subject/category/link locally.
        </span>
      </label>

      <div className="flex flex-wrap items-center gap-2">
        <button
          type="button"
          onClick={() => handleSave(true)}
          className="px-4 py-2 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold hover:opacity-90"
        >
          Save &amp; Enable Read-Only
        </button>

        {status.enabled && (
          <button
            type="button"
            disabled={syncing}
            onClick={handleSyncNow}
            className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-full vision-field text-xs font-medium text-spatial-ink hover:bg-black/[0.06] disabled:opacity-50"
          >
            <RefreshCw className={`w-3.5 h-3.5 text-spatial-teal ${syncing ? 'animate-spin' : ''}`} />
            <span>{syncing ? 'Checking…' : 'Check Now'}</span>
          </button>
        )}

        {status.enabled && (
          <button
            type="button"
            onClick={() => handleSave(false)}
            className="px-3.5 py-2 rounded-full vision-field text-xs text-spatial-muted hover:text-spatial-ink"
          >
            Turn OFF
          </button>
        )}

        {status.has_app_password && (
          <button
            type="button"
            onClick={handleClearVault}
            className="inline-flex items-center gap-1 px-3 py-2 rounded-full bg-red-500/10 text-spatial-red border border-red-500/20 text-[11px] font-medium hover:bg-red-500/20"
          >
            <KeyRound className="w-3 h-3" />
            <Trash2 className="w-3 h-3" />
            <span>Delete Vault Password</span>
          </button>
        )}
      </div>

      {status.notifications.length > 0 && (
        <div className="pt-2 border-t border-black/10 dark:border-white/10 space-y-2">
          <div className="text-[11px] font-semibold text-spatial-ink">
            Payment &amp; Company Alerts ({status.notifications.length})
          </div>
          <div className="space-y-1.5 max-h-48 overflow-y-auto pr-1">
            {status.notifications.map((item) => (
              <div
                key={item.id}
                className="vision-field rounded-2xl px-3 py-2 flex items-center justify-between gap-2 text-xs"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5">
                    <span
                      className={`text-[10px] font-mono uppercase px-1.5 py-0.5 rounded-md ${
                        item.category === 'payment'
                          ? 'bg-emerald-500/15 text-spatial-green'
                          : 'bg-sky-500/15 text-spatial-teal'
                      }`}
                    >
                      {item.category}
                    </span>
                    <span className={`truncate font-medium ${item.seen ? 'text-spatial-muted' : 'text-spatial-ink'}`}>
                      {item.subject}
                    </span>
                  </div>
                  <div className="text-[10.5px] text-spatial-muted truncate mt-0.5">{item.sender}</div>
                </div>

                <div className="flex items-center gap-1.5 shrink-0">
                  {item.message_link.startsWith('https://') && (
                    <a
                      href={item.message_link}
                      target="_blank"
                      rel="noreferrer"
                      className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-spatial-blue/15 text-spatial-blue text-[10.5px] font-medium hover:bg-spatial-blue/25"
                    >
                      <span>Open</span>
                      <ExternalLink className="w-3 h-3" />
                    </a>
                  )}
                  {!item.seen && (
                    <button
                      type="button"
                      onClick={() => handleMarkSeen(item.id)}
                      title="Mark alert seen"
                      className="p-1.5 rounded-full vision-field text-spatial-green hover:bg-emerald-500/15"
                    >
                      <Check className="w-3 h-3" />
                    </button>
                  )}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
};
