import React, { useEffect, useState } from 'react';
import { Blocks, Play, Plus, ShieldAlert, ShieldCheck, Trash2 } from 'lucide-react';
import { api } from '../../services/api';
import { SkillManifest, SkillsListResponse } from '../../types';

export const SkillsManagerCard: React.FC = () => {
  const [data, setData] = useState<SkillsListResponse>({
    skills: [],
    templates: [],
    schema_version: 1,
    arbitrary_code_plugins_allowed: false,
    sandbox_notice:
      'Declarative allowlisted skills only (v1 schema). Arbitrary code plugins remain disabled until a sandbox is approved.',
  });
  const [manifestJson, setManifestJson] = useState('');
  const [notice, setNotice] = useState<{ text: string; isError?: boolean } | null>(null);
  const [busy, setBusy] = useState(false);

  const loadSkills = async () => {
    try {
      const res = await api.skills.list();
      setData(res);
    } catch (_) {}
  };

  useEffect(() => {
    void loadSkills();
  }, []);

  const handleInstallManifest = async (manifest: SkillManifest) => {
    setNotice(null);
    setBusy(true);
    try {
      const saved = await api.skills.install(manifest, true);
      setNotice({ text: `Installed "${saved.display_name}" (v${saved.version}).` });
      await loadSkills();
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not install skill manifest.', isError: true });
    } finally {
      setBusy(false);
    }
  };

  const handleInstallCustomJson = async (e: React.FormEvent) => {
    e.preventDefault();
    setNotice(null);
    try {
      const parsed = JSON.parse(manifestJson);
      await handleInstallManifest(parsed);
      setManifestJson('');
    } catch (err: any) {
      setNotice({ text: err?.message || 'Invalid JSON skill manifest.', isError: true });
    }
  };

  const handleToggle = async (id: string, nextEnabled: boolean) => {
    setNotice(null);
    try {
      await api.skills.toggle(id, nextEnabled);
      await loadSkills();
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not update skill status.', isError: true });
    }
  };

  const handleRunAction = async (skillId: string, actionId: string) => {
    setNotice(null);
    try {
      const res = await api.skills.runAction(skillId, actionId);
      setNotice({ text: res.reply, isError: !res.executed });
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not run skill action.', isError: true });
    }
  };

  const handleUninstall = async (id: string) => {
    setNotice(null);
    try {
      await api.skills.uninstall(id);
      setNotice({ text: 'Skill uninstalled cleanly.' });
      await loadSkills();
    } catch (err: any) {
      setNotice({ text: err?.message || 'Could not uninstall skill.', isError: true });
    }
  };

  const installedNames = new Set(data.skills.map((s) => s.skill_name));

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Blocks className="w-4 h-4 text-spatial-teal" />
            <span>Declarative Skills &amp; Versioned Manifests</span>
          </h2>
          <p className="text-[11.5px] text-spatial-muted mt-0.5">
            Schema v{data.schema_version} · Explicit permissions &amp; allowlisted actions only.
          </p>
        </div>

        <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-amber-500/10 border border-amber-500/25 text-[10.5px] font-medium text-spatial-amber">
          <ShieldAlert className="w-3.5 h-3.5" />
          Arbitrary Code Plugins Locked
        </span>
      </div>

      <div className="rounded-2xl vision-field px-3.5 py-2.5 text-[11px] text-spatial-muted flex items-center gap-2">
        <ShieldCheck className="w-3.5 h-3.5 text-spatial-green shrink-0" />
        <span>{data.sandbox_notice}</span>
      </div>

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

      {/* Starter Declarative Packs */}
      {data.templates.length > 0 && (
        <div className="space-y-2">
          <span className="text-[10.5px] font-semibold uppercase tracking-wider text-spatial-muted block">
            Starter Declarative Skills
          </span>
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
            {data.templates.map((tpl) => {
              const isInstalled = installedNames.has(tpl.name);
              return (
                <div key={tpl.name} className="vision-field rounded-2xl p-3 space-y-2 text-xs">
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-semibold text-spatial-ink">{tpl.display_name}</span>
                    <span className="text-[10px] font-mono text-spatial-muted">v{tpl.version}</span>
                  </div>
                  <p className="text-[11px] text-spatial-muted">{tpl.description}</p>
                  <div className="flex flex-wrap gap-1">
                    {tpl.permissions.map((p) => (
                      <span key={p} className="text-[9.5px] font-mono px-2 py-0.5 rounded-full bg-black/[0.05] dark:bg-white/[0.08] text-spatial-teal">
                        {p}
                      </span>
                    ))}
                  </div>
                  <button
                    type="button"
                    disabled={busy || isInstalled}
                    onClick={() => void handleInstallManifest(tpl)}
                    className="inline-flex items-center gap-1 px-3 py-1 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold hover:opacity-90 disabled:opacity-40"
                  >
                    <Plus className="w-3 h-3" />
                    <span>{isInstalled ? 'Installed' : 'Approve & Install'}</span>
                  </button>
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* Installed Skills */}
      {data.skills.length > 0 && (
        <div className="space-y-2">
          <span className="text-[10.5px] font-semibold uppercase tracking-wider text-spatial-muted block">
            Installed Skills ({data.skills.length})
          </span>
          <div className="space-y-2">
            {data.skills.map((sk) => (
              <div key={sk.id} className="vision-field rounded-2xl p-3 space-y-2 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <span className="font-semibold text-spatial-ink">{sk.display_name}</span>{' '}
                    <span className="text-[10px] font-mono text-spatial-muted">
                      {sk.skill_name} · v{sk.version} (schema v{sk.schema_version})
                    </span>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      onClick={() => void handleToggle(sk.id, !sk.enabled)}
                      className={`px-2.5 py-1 rounded-full border text-[10.5px] font-semibold ${
                        sk.enabled
                          ? 'bg-emerald-500/15 border-emerald-500/30 text-spatial-green'
                          : 'vision-field text-spatial-muted'
                      }`}
                    >
                      {sk.enabled ? 'Enabled' : 'Disabled'}
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleUninstall(sk.id)}
                      className="p-1 text-spatial-muted hover:text-spatial-red"
                      title="Uninstall skill"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>

                <div className="flex flex-wrap gap-1.5">
                  {sk.actions.map((act) => (
                    <button
                      key={act.id}
                      type="button"
                      disabled={!sk.enabled}
                      onClick={() => void handleRunAction(sk.id, act.id)}
                      className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-black/[0.06] dark:bg-white/[0.08] hover:bg-black/[0.1] dark:hover:bg-white/[0.12] text-[10.5px] text-spatial-ink disabled:opacity-40"
                    >
                      <Play className="w-2.5 h-2.5 text-spatial-teal" />
                      <span>{act.label}</span>
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Custom JSON Manifest Importer */}
      <details className="pt-1 border-t border-black/[0.06] dark:border-white/[0.08]">
        <summary className="cursor-pointer text-[11px] font-medium text-spatial-muted hover:text-spatial-ink">
          Install Custom Declarative Skill Manifest (JSON)
        </summary>
        <form onSubmit={handleInstallCustomJson} className="mt-2 space-y-2">
          <textarea
            rows={4}
            value={manifestJson}
            onChange={(e) => setManifestJson(e.target.value)}
            placeholder='{"schema_version": 1, "name": "my-skill", "display_name": "My Skill", "version": "1.0.0", "permissions": ["level2_open_app"], "actions": [{"id": "open_calc", "label": "Open Calculator", "action": "open_app", "target": "calculator"}]}'
            className="w-full rounded-2xl vision-field p-2.5 font-mono text-[11px] text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
          />
          <button
            type="submit"
            disabled={!manifestJson.trim() || busy}
            className="px-4 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold hover:opacity-90 disabled:opacity-40"
          >
            Validate &amp; Install Skill
          </button>
        </form>
      </details>
    </div>
  );
};
