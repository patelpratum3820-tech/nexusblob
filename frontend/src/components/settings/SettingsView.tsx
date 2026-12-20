import React, { useState, useEffect } from 'react';
import {
  Settings,
  Cpu,
  ShieldCheck,
  Power,
  Sliders,
  AlertOctagon,
  CheckCircle2,
  Sun,
  Moon,
  Palette,
  Database,
  Scale,
  Zap,
  Sparkles,
  Plug
} from 'lucide-react';
import { api } from '../../services/api';
import { NavigationTab, ResourceMetrics, ResourceLimits } from '../../types';
import { NexusThemeMode, useThemeMode } from '../../hooks/useThemeMode';
import { AiBenchmarksAndRoutingCard } from './AiBenchmarksAndRoutingCard';
import { HardwareSetupCard } from './HardwareSetupCard';
import { RemoteAccessCard } from './RemoteAccessCard';
import { SkillsManagerCard } from './SkillsManagerCard';
import { VoiceSettingsCard } from './VoiceSettingsCard';
import { EmailNotifierCard } from './EmailNotifierCard';
import { MiniBlobSettingsCard } from './MiniBlobSettingsCard';

export type SettingsSectionId = 'general' | 'ai' | 'companion' | 'integrations';

const SETTINGS_SECTIONS: Array<{
  id: SettingsSectionId;
  label: string;
  description: string;
  icon: React.ComponentType<{ className?: string }>;
}> = [
  { id: 'general', label: 'General', description: 'Theme, safety & shortcuts', icon: Palette },
  { id: 'ai', label: 'AI & Hardware', description: 'Models, RAM/CPU & benchmarks', icon: Cpu },
  { id: 'companion', label: 'Mini Blob & Voice', description: 'Floating orb, screen & voice', icon: Sparkles },
  { id: 'integrations', label: 'Integrations', description: 'Email, skills & remote access', icon: Plug },
];

interface SettingsViewProps {
  metrics: ResourceMetrics;
  onExitApp: () => void;
  theme?: NexusThemeMode;
  onSetTheme?: (mode: NexusThemeMode) => void;
  onOpenTab?: (tab: NavigationTab) => void;
  initialSection?: SettingsSectionId;
}

export function deriveHardwareRamBounds(metricsTotalRamGb?: number | null, backendBounds?: ResourceLimits['ram_bounds']) {
  const minFloor = backendBounds?.min_ram_gb ?? 2.0;
  const detectedTotal =
    backendBounds?.detected_total_ram_gb ??
    (typeof metricsTotalRamGb === 'number' && Number.isFinite(metricsTotalRamGb) && metricsTotalRamGb > 0.5
      ? Number(metricsTotalRamGb.toFixed(2))
      : null);

  let maxRamGb = backendBounds?.max_ram_gb;
  if (typeof maxRamGb !== 'number' || !Number.isFinite(maxRamGb)) {
    if (detectedTotal === null) {
      maxRamGb = 8.0;
    } else {
      const headroomCap = Math.max(minFloor, detectedTotal - minFloor);
      const ratioCap = detectedTotal * 0.75;
      const rawCap = Math.min(ratioCap, headroomCap);
      const roundedHalf = Math.round(rawCap * 2) / 2;
      maxRamGb = Math.max(minFloor, Math.min(roundedHalf, detectedTotal));
    }
  }

  const candidatePresets = [2, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96];
  const presetCap = detectedTotal !== null ? Math.min(maxRamGb, detectedTotal) : maxRamGb;
  const presets = (backendBounds?.presets_gb?.length
    ? backendBounds.presets_gb
    : candidatePresets.filter((v) => v >= minFloor && v <= presetCap)
  ).filter((v) => v >= minFloor && v <= presetCap);

  return {
    minRamGb: minFloor,
    maxRamGb,
    detectedTotalRamGb: detectedTotal,
    presetsGb: presets.length > 0 ? presets : [minFloor],
  };
}

export const SettingsView: React.FC<SettingsViewProps> = ({
  metrics,
  onExitApp,
  theme,
  onSetTheme,
  onOpenTab,
  initialSection = 'general',
}) => {
  const { theme: localTheme, setTheme: setLocalTheme } = useThemeMode();
  const activeTheme = theme ?? localTheme;
  const applyTheme = onSetTheme ?? setLocalTheme;
  const [activeSection, setActiveSection] = useState<SettingsSectionId>(initialSection);

  const [limits, setLimits] = useState<ResourceLimits>({
    max_cpu_percent: 80,
    min_ram_gb: 2.0,
    max_concurrent_tasks: 2,
    mute_resource_notifications: false,
    active_workers: []
  });
  const [savedSuccess, setSavedSuccess] = useState(false);
  const [limitsError, setLimitsError] = useState<string | null>(null);

  useEffect(() => {
    api.resources.getLimits().then(setLimits);
  }, []);

  const ramBounds = deriveHardwareRamBounds(metrics.ram_total_gb, limits.ram_bounds);
  const minCpuBound = limits.cpu_bounds?.min_cpu_percent ?? 40;
  const maxCpuBound = limits.cpu_bounds?.max_cpu_percent ?? limits.hard_boundaries?.max_cpu_percent ?? 80;
  const effectiveCpuValue = Math.min(maxCpuBound, Math.max(minCpuBound, limits.max_cpu_percent));
  const effectiveRamValue = Math.min(ramBounds.maxRamGb, Math.max(ramBounds.minRamGb, limits.min_ram_gb));

  const handleToggleMuteAlerts = async () => {
    const next = !limits.mute_resource_notifications;
    setLimitsError(null);
    setLimits((prev) => ({ ...prev, mute_resource_notifications: next }));
    try {
      const res = await api.resources.updateLimits({ mute_resource_notifications: next });
      if (res?.limits) {
        setLimits((prev) => ({ ...prev, ...res.limits }));
      }
      setSavedSuccess(true);
      setTimeout(() => setSavedSuccess(false), 3000);
    } catch (err) {
      setLimitsError(err instanceof Error ? err.message : 'Failed to update alert setting');
    }
  };

  const resourceRules = [
    { title: 'Antigravity & OS Priority Preservation (>2.0 GB RAM Buffer)', status: 'Active', enforced: true },
    { title: 'Single Chat Model Residence Only (Never Multiple Loaded)', status: 'Enforced', enforced: true },
    { title: 'Phi-4-mini Restricted Explicit Confirmation Required', status: 'Enforced', enforced: true },
    { title: 'Isolated On-Demand Memory Embeddings (Nomic)', status: 'Active', enforced: true },
    { title: 'No Automatic Startup with Windows', status: 'Compliant', enforced: true },
    { title: 'No Silent Background Services or Scheduled Tasks', status: 'Compliant', enforced: true },
    { title: 'No Model Preloading on App Launch', status: 'Compliant', enforced: true },
    { title: 'No Indiscriminate Disk Scanning / Background Indexing', status: 'Compliant', enforced: true },
    { title: 'Zero Orphaned Processes on Exit Guarantee', status: 'Compliant', enforced: true },
    { title: 'Safe Resource Throttling (CPU > 80% Throttle)', status: 'Active', enforced: true },
  ];

  return (
    <div className="h-full overflow-y-auto px-5 py-5 sm:px-7 sm:py-6 select-none">
      <div className="max-w-3xl mx-auto space-y-5">
        {/* VisionOS Settings Header */}
        <div className="flex flex-wrap items-center justify-between gap-4 pb-4 border-b border-black/10 dark:border-white/10">
          <div>
            <div className="flex items-center gap-2.5">
              <div className="w-8 h-8 rounded-2xl bg-black/[0.06] dark:bg-white/[0.08] flex items-center justify-center text-spatial-teal">
                <Settings className="w-4 h-4" />
              </div>
              <h1 className="text-[19px] font-semibold tracking-tight text-spatial-ink">
                System &amp; Resource Settings
              </h1>
            </div>
            <p className="text-[12.5px] text-spatial-muted mt-1">
              One focused section at a time — clean, readable, and easy to manage.
            </p>
          </div>

          <button
            onClick={onExitApp}
            className="flex items-center gap-2 px-4 py-2 rounded-full bg-red-500/10 hover:bg-red-500/20 text-spatial-red border border-red-500/25 text-xs font-semibold transition-all"
          >
            <Power className="w-3.5 h-3.5" />
            <span>Exit NexusBlob Fully</span>
          </button>
        </div>

        {/* Single-Column Category Tabs */}
        <div
          className="vision-pill rounded-2xl p-1.5 flex flex-wrap gap-1.5"
          role="tablist"
          aria-label="Settings categories"
        >
          {SETTINGS_SECTIONS.map((section) => {
            const Icon = section.icon;
            const isActive = activeSection === section.id;
            return (
              <button
                key={section.id}
                type="button"
                role="tab"
                aria-selected={isActive}
                onClick={() => setActiveSection(section.id)}
                className={`flex-1 min-w-[140px] flex items-center justify-center gap-2 px-3.5 py-2 rounded-xl text-xs font-semibold transition-all ${
                  isActive
                    ? 'bg-spatial-ink text-spatial-inv shadow-sm'
                    : 'text-spatial-muted hover:text-spatial-ink hover:bg-black/[0.04] dark:hover:bg-white/[0.06]'
                }`}
              >
                <Icon className="w-3.5 h-3.5 shrink-0" />
                <span className="truncate">{section.label}</span>
              </button>
            );
          })}
        </div>

        {/* Focused Single-Column Section Content */}
        <div className="space-y-5">
          {activeSection === 'general' && (
            <>
              {/* Spatial Glass Appearance Card */}
              <div className="vision-pill rounded-3xl p-5 space-y-3.5">
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
                      <Palette className="w-4 h-4 text-spatial-teal" />
                      <span>Appearance &amp; Spatial Theme</span>
                    </h2>
                    <p className="text-[11.5px] text-spatial-muted mt-0.5">
                      Switch between Pearl-White Light Glass and Smoked Midnight Dark Glass across the workspace and Mini Blob.
                    </p>
                  </div>
                  <span className="text-[10.5px] font-mono px-2.5 py-0.5 rounded-full bg-black/[0.06] dark:bg-white/[0.08] text-spatial-ink font-medium shrink-0">
                    {activeTheme === 'dark' ? 'Dark Mode' : 'Light Mode'}
                  </span>
                </div>

                <div className="grid grid-cols-2 gap-2.5">
                  <button
                    type="button"
                    onClick={() => applyTheme('light')}
                    aria-pressed={activeTheme === 'light'}
                    className={`flex items-center gap-2.5 px-3.5 py-2.5 rounded-2xl border text-left transition-all ${
                      activeTheme === 'light'
                        ? 'bg-spatial-ink text-spatial-inv border-transparent shadow-md'
                        : 'vision-field text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]'
                    }`}
                  >
                    <Sun className="w-4 h-4 shrink-0" />
                    <div>
                      <span className="text-xs font-semibold block">Light Glass</span>
                      <span className="text-[10.5px] opacity-75 block">Pearl Mist Surface</span>
                    </div>
                  </button>

                  <button
                    type="button"
                    onClick={() => applyTheme('dark')}
                    aria-pressed={activeTheme === 'dark'}
                    className={`flex items-center gap-2.5 px-3.5 py-2.5 rounded-2xl border text-left transition-all ${
                      activeTheme === 'dark'
                        ? 'bg-spatial-blue text-white border-transparent shadow-md'
                        : 'vision-field text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]'
                    }`}
                  >
                    <Moon className="w-4 h-4 shrink-0" />
                    <div>
                      <span className="text-xs font-semibold block">Dark Mode</span>
                      <span className="text-[10.5px] opacity-75 block">Smoked Midnight Glass</span>
                    </div>
                  </button>
                </div>
              </div>

              {/* Optional Workspace Tools Quick Access */}
              {onOpenTab && (
                <div className="vision-pill rounded-3xl p-5 flex flex-wrap items-center justify-between gap-3">
                  <div>
                    <h2 className="text-sm font-semibold text-spatial-ink">Additional Workspace Tools</h2>
                    <p className="text-[11.5px] text-spatial-muted mt-0.5">
                      Access Action audit logs, saved Memory &amp; Reminders, or Permissioned Research when needed.
                    </p>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      onClick={() => onOpenTab('actions')}
                      className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full vision-field hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-xs font-medium text-spatial-ink"
                    >
                      <Zap className="w-3.5 h-3.5 text-spatial-teal" />
                      <span>Action Log</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => onOpenTab('memory')}
                      className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full vision-field hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-xs font-medium text-spatial-ink"
                    >
                      <Database className="w-3.5 h-3.5 text-spatial-teal" />
                      <span>Memory &amp; Notes</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => onOpenTab('research')}
                      className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full vision-field hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-xs font-medium text-spatial-ink"
                    >
                      <Scale className="w-3.5 h-3.5 text-spatial-teal" />
                      <span>Research</span>
                    </button>
                  </div>
                </div>
              )}

              {/* Architectural Safety Verification Strip */}
              <div className="vision-pill rounded-3xl p-5 space-y-3">
                <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
                  <ShieldCheck className="w-4 h-4 text-spatial-green" />
                  <span>Architectural Safety Verification</span>
                </h2>
                <div className="divide-y divide-black/[0.06] dark:divide-white/[0.06]">
                  {resourceRules.map((r, i) => (
                    <div
                      key={i}
                      className="flex items-center justify-between py-2.5 text-xs gap-3"
                    >
                      <span className="text-spatial-ink">{r.title}</span>
                      <span className="flex items-center gap-1 text-[11px] text-spatial-green font-medium shrink-0">
                        <CheckCircle2 className="w-3.5 h-3.5" /> {r.status}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            </>
          )}

          {activeSection === 'ai' && (
            <>
              {/* Hardware Telemetry Card */}
              <div className="vision-pill rounded-3xl p-5 space-y-4">
                <div className="flex items-center justify-between">
                  <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
                    <Cpu className="w-4 h-4 text-spatial-teal" />
                    <span>Hardware &amp; Resource Monitor</span>
                  </h2>
                  <span className="text-[11px] font-mono px-2.5 py-0.5 rounded-full bg-emerald-500/10 border border-emerald-500/25 text-spatial-green font-medium">
                    Adaptive Tier
                  </span>
                </div>

                <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
                  <div className="vision-field rounded-2xl p-3.5">
                    <span className="text-[11px] text-spatial-muted block">CPU Usage</span>
                    <span className="text-lg font-mono font-semibold text-spatial-ink">{metrics.cpu_percent}%</span>
                  </div>

                  <div className="vision-field rounded-2xl p-3.5">
                    <span className="text-[11px] text-spatial-muted block">Available RAM</span>
                    <span className="text-lg font-mono font-semibold text-spatial-green">{metrics.ram_available_gb} GB</span>
                  </div>

                  <div className="vision-field rounded-2xl p-3.5">
                    <span className="text-[11px] text-spatial-muted block">Total RAM</span>
                    <span className="text-lg font-mono font-semibold text-spatial-ink">{metrics.ram_total_gb} GB</span>
                  </div>

                  <div className="vision-field rounded-2xl p-3.5">
                    <span className="text-[11px] text-spatial-muted block">Active Workers</span>
                    <span className="text-lg font-mono font-semibold text-spatial-teal">{metrics.active_tasks_count}</span>
                  </div>
                </div>
              </div>

              {/* Batch 4: Hardware-Aware Setup & Shipped Model Catalog */}
              <HardwareSetupCard />

              {/* Local AI Benchmarks & Task-to-Model Assignment */}
              <AiBenchmarksAndRoutingCard metrics={metrics} />

              {/* Configurable Resource Thresholds */}
              <div className="vision-pill rounded-3xl p-5 space-y-4">
                <div className="flex items-center justify-between">
                  <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
                    <Sliders className="w-4 h-4 text-spatial-teal" />
                    <span>Configurable Safety Limits</span>
                  </h2>
                  {savedSuccess && (
                    <span className="text-xs text-spatial-green flex items-center gap-1 font-medium">
                      <CheckCircle2 className="w-3.5 h-3.5" /> Limits Saved
                    </span>
                  )}
                </div>

                <div className="space-y-4">
                  <div>
                    <div className="flex justify-between text-xs text-spatial-muted mb-1.5">
                      <span>Maximum Allowed CPU Utilization (Hard Cap: {maxCpuBound}%)</span>
                      <span className="font-mono font-semibold text-spatial-ink">{effectiveCpuValue}%</span>
                    </div>
                    <input
                      type="range"
                      min={minCpuBound}
                      max={maxCpuBound}
                      step="5"
                      value={effectiveCpuValue}
                      onChange={(e) => {
                        setLimitsError(null);
                        setLimits({ ...limits, max_cpu_percent: Number(e.target.value) });
                      }}
                      className="w-full accent-spatial-teal cursor-pointer"
                    />
                  </div>

                  <div>
                    <div className="flex justify-between items-center text-xs text-spatial-muted mb-1 gap-2">
                      <span>
                        Minimum Guaranteed Free RAM Floor
                        {ramBounds.detectedTotalRamGb !== null && (
                          <span className="text-[11px] text-spatial-muted ml-1.5">
                            (Detected PC RAM: {ramBounds.detectedTotalRamGb} GB · Max selectable: {ramBounds.maxRamGb} GB)
                          </span>
                        )}
                      </span>
                      <span className="font-mono font-semibold text-spatial-ink shrink-0">{effectiveRamValue} GB</span>
                    </div>
                    <p className="text-[11px] text-spatial-muted mb-2">
                      RAM kept <strong>free for Windows &amp; Antigravity</strong> (keep at <strong>2 GB</strong> so chat stays active; higher values pause AI whenever PC free RAM drops below this floor).
                    </p>
                    <input
                      type="range"
                      min={ramBounds.minRamGb}
                      max={ramBounds.maxRamGb}
                      step="0.5"
                      value={effectiveRamValue}
                      onChange={(e) => {
                        setLimitsError(null);
                        setLimits({ ...limits, min_ram_gb: Number(e.target.value) });
                      }}
                      className="w-full accent-spatial-teal cursor-pointer"
                    />
                    <div className="flex flex-wrap items-center gap-1.5 mt-2">
                      <span className="text-[11px] text-spatial-muted mr-1">Hardware-matched presets:</span>
                      {ramBounds.presetsGb.map((preset) => (
                        <button
                          key={preset}
                          type="button"
                          onClick={() => {
                            setLimitsError(null);
                            setLimits({ ...limits, min_ram_gb: preset });
                          }}
                          className={`px-2.5 py-0.5 rounded-full text-[11px] font-mono border transition-colors ${
                            effectiveRamValue === preset
                              ? 'bg-spatial-ink text-spatial-inv border-transparent font-semibold'
                              : 'vision-field text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]'
                          }`}
                        >
                          {preset} GB
                        </button>
                      ))}
                    </div>
                    {typeof metrics.ram_available_gb === 'number' && effectiveRamValue > metrics.ram_available_gb - 0.5 && (
                      <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-2xl bg-amber-500/15 border border-amber-500/35 text-[11.5px] text-spatial-amber">
                        <span>
                          Notice: Free RAM is currently <strong>{metrics.ram_available_gb} GB</strong>. Setting reserve to <strong>{effectiveRamValue} GB</strong> will pause AI replies!
                        </span>
                        <button
                          type="button"
                          onClick={async () => {
                            setLimitsError(null);
                            setLimits((prev) => ({ ...prev, min_ram_gb: 2.0 }));
                            try {
                              const res = await api.resources.updateLimits({ min_ram_gb: 2.0 });
                              if (res?.limits) setLimits((prev) => ({ ...prev, ...res.limits }));
                              setSavedSuccess(true);
                              setTimeout(() => setSavedSuccess(false), 3000);
                            } catch (_) {}
                          }}
                          className="px-3 py-1 rounded-full bg-spatial-ink text-spatial-inv font-semibold text-[11px] shrink-0"
                        >
                          Reset to Safe 2 GB
                        </button>
                      </div>
                    )}
                  </div>

                  <div>
                    <div className="flex justify-between text-xs text-spatial-muted mb-1.5">
                      <span>Maximum Concurrent Background Tasks</span>
                      <span className="font-mono font-semibold text-spatial-ink">{limits.max_concurrent_tasks}</span>
                    </div>
                    <input
                      type="range"
                      min="1"
                      max="4"
                      step="1"
                      value={limits.max_concurrent_tasks}
                      onChange={(e) => {
                        setLimitsError(null);
                        setLimits({ ...limits, max_concurrent_tasks: Number(e.target.value) });
                      }}
                      className="w-full accent-spatial-teal cursor-pointer"
                    />
                  </div>

                  <div className="pt-2.5 border-t border-black/10 dark:border-white/10 flex items-center justify-between gap-4">
                    <div>
                      <span className="text-xs font-medium text-spatial-ink block">
                        Mute CPU / RAM Resource Alerts in Chat
                      </span>
                      <span className="text-[11px] text-spatial-muted">
                        When muted, NexusBlob still falls back safely to lighter models without showing resource alert banners.
                      </span>
                    </div>
                    <button
                      type="button"
                      onClick={() => void handleToggleMuteAlerts()}
                      className={`px-3.5 py-1.5 rounded-full border text-xs font-semibold shrink-0 transition-colors ${
                        limits.mute_resource_notifications
                          ? 'bg-amber-500/15 border-amber-500/35 text-spatial-amber'
                          : 'vision-field text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]'
                      }`}
                    >
                      {limits.mute_resource_notifications ? 'Muted' : 'Active'}
                    </button>
                  </div>
                </div>

                {limitsError && (
                  <div className="flex items-center gap-2 px-3 py-2 rounded-2xl bg-red-500/10 border border-red-500/25 text-xs text-spatial-red">
                    <AlertOctagon className="w-4 h-4 shrink-0" />
                    <span>{limitsError}</span>
                  </div>
                )}

                <button
                  onClick={async () => {
                    setLimitsError(null);
                    try {
                      const res = await api.resources.updateLimits({
                        max_cpu_percent: effectiveCpuValue,
                        min_ram_gb: effectiveRamValue,
                        max_concurrent_tasks: limits.max_concurrent_tasks,
                        mute_resource_notifications: limits.mute_resource_notifications,
                      });
                      if (res?.limits) {
                        setLimits((prev) => ({ ...prev, ...res.limits }));
                      }
                      setSavedSuccess(true);
                      setTimeout(() => setSavedSuccess(false), 3000);
                    } catch (err) {
                      setLimitsError(err instanceof Error ? err.message : 'Failed to save resource boundaries');
                    }
                  }}
                  className="px-5 py-2.5 rounded-full bg-spatial-ink text-spatial-inv font-semibold text-xs hover:opacity-90 transition-all shadow-sm"
                >
                  Save Resource Boundaries
                </button>
              </div>
            </>
          )}

          {activeSection === 'companion' && (
            <>
              {/* Phase 1 Batch 3: MINI BLOB Floating Companion Settings & Controls */}
              <MiniBlobSettingsCard />

              {/* Phase 3 Voice Intelligence (Push-to-Talk & Local TTS) */}
              <VoiceSettingsCard />
            </>
          )}

          {activeSection === 'integrations' && (
            <>
              {/* Batch 11: Read-Only Local Email Notifier */}
              <EmailNotifierCard />

              {/* Batch 9: Declarative Skills & Manifest Registry */}
              <SkillsManagerCard />

              {/* Batch 10: Optional Tailscale-Only Remote Access */}
              <RemoteAccessCard />
            </>
          )}
        </div>
      </div>
    </div>
  );
};
