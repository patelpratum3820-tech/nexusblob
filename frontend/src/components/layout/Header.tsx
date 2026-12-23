import React, { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  FolderOpen,
  History,
  Lock,
  Minus,
  Moon,
  PanelRight,
  PictureInPicture2,
  Plus,
  RefreshCw,
  Sun,
  X,
  Zap
} from 'lucide-react';
import { AIModelCatalogItem, AIProviderStatus, NavigationTab, ResourceMetrics } from '../../types';
import { NexusLogo } from '../common/NexusLogo';
import { NexusThemeMode } from '../../hooks/useThemeMode';

interface HeaderProps {
  onMinimize: () => void;
  onExit: () => void;
  onEnterMiniMode: () => void;
  isInfoPanelOpen: boolean;
  onToggleInfoPanel: () => void;
  providerStatus: AIProviderStatus | null;
  catalog: AIModelCatalogItem[];
  selectedModel: string;
  activeRoutedModel?: string | null;
  autoRouting: boolean;
  onToggleAutoRouting: () => void;
  isBusy: boolean;
  confirmedRestrictedModels: Record<string, boolean>;
  onSelectModel: (model: AIModelCatalogItem) => void;
  onRefreshModels?: () => void;
  activeTab?: NavigationTab;
  onSelectTab?: (tab: NavigationTab) => void;
  metrics?: ResourceMetrics;
  theme?: NexusThemeMode;
  onToggleTheme?: () => void;
}

const NAV_ITEMS: { id: NavigationTab; label: string }[] = [
  { id: 'today', label: 'Today' },
  { id: 'chat', label: 'Chat' },
  { id: 'voice', label: 'Voice' },
  { id: 'projects', label: 'Projects' },
  { id: 'settings', label: 'Settings' },
];

export const Header: React.FC<HeaderProps> = ({
  onMinimize,
  onExit,
  onEnterMiniMode,
  isInfoPanelOpen,
  onToggleInfoPanel,
  providerStatus,
  catalog,
  selectedModel,
  activeRoutedModel = null,
  autoRouting,
  onToggleAutoRouting,
  isBusy,
  confirmedRestrictedModels,
  onSelectModel,
  onRefreshModels,
  activeTab = 'chat',
  onSelectTab,
  metrics,
  theme = 'light',
  onToggleTheme,
}) => {
  const [showExitConfirm, setShowExitConfirm] = useState(false);
  const [dropdownOpen, setDropdownOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const navRef = useRef<HTMLElement | null>(null);
  const tabBtnRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const [pillTransform, setPillTransform] = useState<{ x: number; scaleX: number } | null>(null);

  const normalizedNavTab = activeTab === 'discovery' ? 'projects' : activeTab;

  useEffect(() => {
    const updatePill = () => {
      const btn = tabBtnRefs.current[normalizedNavTab];
      const nav = navRef.current;
      if (!btn || !nav || !btn.offsetWidth) {
        setPillTransform(null);
        return;
      }
      const x = btn.offsetLeft - 4;
      const scaleX = btn.offsetWidth / 100;
      setPillTransform({ x, scaleX });
    };
    updatePill();
    window.addEventListener('resize', updatePill);
    return () => window.removeEventListener('resize', updatePill);
  }, [normalizedNavTab]);

  useEffect(() => {
    const handleOutside = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setDropdownOpen(false);
      }
    };
    document.addEventListener('mousedown', handleOutside);
    return () => document.removeEventListener('mousedown', handleOutside);
  }, []);

  const effectiveHeaderTag = autoRouting && activeRoutedModel ? activeRoutedModel : selectedModel;
  const activeSpec =
    catalog.find((m) => m.name === effectiveHeaderTag) ||
    catalog.find((m) => m.name === selectedModel) ||
    catalog.find((m) => m.is_chat_allowed) || {
      name: effectiveHeaderTag,
      display_name: effectiveHeaderTag || 'Gemma 3:1B',
      role_label: 'General Assistant',
      is_chat_allowed: true,
      requires_confirmation: false,
    };

  const providerLabel =
    providerStatus?.active_provider_id === 'ollama'
      ? 'Ollama Local'
      : providerStatus?.active_provider_id === 'embedded'
      ? 'Embedded Local'
      : providerStatus?.is_mock_fallback
      ? 'Mock Preview'
      : 'Embedded Local';

  const statusDotClass =
    providerStatus?.active_provider_id === 'mock' || providerStatus?.is_mock_fallback
      ? 'bg-spatial-amber'
      : 'bg-spatial-green';

  const isMockMode =
    providerStatus?.active_provider_id === 'mock' || providerStatus?.is_mock_fallback;
  const chatSelectableModels = catalog.filter(
    (m) => m.is_chat_allowed && (isMockMode || m.is_installed)
  );
  const healthLabel =
    metrics?.status === 'critical' ? 'Critical' : metrics?.status === 'constrained' ? 'Busy' : 'Normal';
  const healthColor =
    metrics?.status === 'critical'
      ? 'text-spatial-red'
      : metrics?.status === 'constrained'
      ? 'text-spatial-amber'
      : 'text-spatial-green';

  return (
    <>
      <header className="max-w-7xl w-full mx-auto flex flex-wrap items-center justify-between gap-3 relative z-30 select-none shrink-0">
        {/* Left Detached Spatial Pill: Logo + Brand + Model Switcher + Auto */}
        <div className="flex items-center gap-2">
          <div className="relative" ref={menuRef}>
            <div className="vision-pill rounded-full px-3.5 py-1.5 flex items-center gap-2.5">
              <div className="flex items-center gap-2">
                <NexusLogo size={20} variant="crystal" />
                <span className="font-semibold text-sm tracking-tight text-spatial-ink">NexusBlob</span>
              </div>
              <span className="w-px h-4 bg-current opacity-15" />
              <button
                type="button"
                disabled={isBusy}
                onClick={() => {
                  if (isBusy) return;
                  const next = !dropdownOpen;
                  setDropdownOpen(next);
                  if (next) {
                    onRefreshModels?.();
                  }
                }}
                className={`inline-flex items-center gap-1.5 text-xs font-mono text-spatial-ink hover:opacity-80 transition-opacity ${
                  isBusy ? 'opacity-60 cursor-not-allowed' : 'cursor-pointer'
                }`}
                title={isBusy ? 'Model locked during active response' : 'Switch local AI model'}
              >
                <span className={`w-2 h-2 rounded-full ${statusDotClass}`} />
                <span className="max-w-[140px] truncate">
                  {autoRouting && activeRoutedModel && activeRoutedModel !== selectedModel
                    ? `Auto → ${activeSpec.display_name}`
                    : activeSpec.display_name}
                </span>
                <ChevronDown className="w-3.5 h-3.5 text-spatial-muted" />
              </button>
              <button
                type="button"
                onClick={onToggleAutoRouting}
                className={`inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full text-[11px] font-sans font-medium transition-colors ${
                  autoRouting
                    ? 'bg-spatial-ink text-spatial-inv'
                    : 'vision-field text-spatial-muted hover:text-spatial-ink'
                }`}
                title="Auto-route between Fast Chat, Coding, and Reasoning within RAM/CPU limits"
              >
                <Zap className="w-3 h-3" />
                <span>{autoRouting ? 'Auto' : 'Manual'}</span>
              </button>
            </div>

            {/* Frosted Spatial Model Dropdown */}
            {dropdownOpen && !isBusy && (
              <div className="absolute left-0 top-full mt-2 w-80 p-2 rounded-2xl vision-pill flex flex-col gap-1 z-50 max-h-96 overflow-y-auto">
                <div className="px-2.5 py-1 text-[10px] uppercase tracking-wider text-spatial-muted font-semibold flex items-center justify-between">
                  <span>Local Models (Single-Residence)</span>
                  <span>{providerLabel}</span>
                </div>
                {(providerStatus?.active_provider_id === 'mock' || providerStatus?.is_mock_fallback) && (
                  <div className="mx-1.5 mb-1 px-2.5 py-1.5 rounded-xl bg-amber-500/15 border border-amber-500/30 text-[10.5px] text-spatial-amber leading-snug">
                    No live Ollama runtime detected. Add <code className="font-mono">.gguf</code> into{' '}
                    <code className="font-mono">backend/models</code> and click Refresh.
                  </div>
                )}
                {chatSelectableModels.length === 0 && (
                  <div className="mx-1.5 my-1 px-2.5 py-2 rounded-xl vision-field text-[11px] text-spatial-muted leading-snug">
                    No downloaded models found yet. Open <strong>Settings &rarr; AI &amp; Hardware</strong> to download one or click <strong>Find .gguf on PC</strong>.
                  </div>
                )}
                {chatSelectableModels.map((m) => {
                  const isActive = m.name === selectedModel;
                  const needsConfirm = m.requires_confirmation && !confirmedRestrictedModels[m.name];
                  const isMock = providerStatus?.active_provider_id === 'mock' || providerStatus?.is_mock_fallback;
                  const canSwitch = isMock || m.is_installed;
                  const badgeText = !canSwitch
                    ? 'Not installed'
                    : m.name.startsWith('gguf:')
                    ? `GGUF${m.size_gb ? ` · ${m.size_gb}GB` : ''}`
                    : m.is_installed && !isMock
                    ? `${m.size_gb ? `${m.size_gb} GB` : 'Installed'}`
                    : null;
                  return (
                    <button
                      key={m.name}
                      type="button"
                      disabled={!canSwitch}
                      onClick={() => {
                        if (!canSwitch) return;
                        setDropdownOpen(false);
                        onSelectModel(m);
                      }}
                      className={`w-full text-left px-3 py-2 rounded-xl flex items-center justify-between gap-2 transition-colors ${
                        !canSwitch
                          ? 'opacity-45 cursor-not-allowed text-spatial-muted'
                          : isActive
                          ? 'bg-[var(--spatial-soft-hover)] text-spatial-ink font-medium'
                          : 'text-spatial-ink hover:bg-[var(--spatial-soft)]'
                      }`}
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5">
                          <span className="text-xs font-mono truncate">{m.display_name}</span>
                          {needsConfirm && <Lock className="w-3 h-3 text-spatial-amber shrink-0" />}
                        </div>
                        <p className="text-[11px] text-spatial-muted truncate">{m.role_label}</p>
                      </div>
                      <div className="flex items-center gap-1.5 shrink-0 text-[11px]">
                        {badgeText && (
                          <span className={isActive ? 'text-spatial-teal font-medium' : 'text-spatial-muted font-mono'}>
                            {isActive ? 'Active' : badgeText}
                          </span>
                        )}
                        {isActive && <CheckCircle2 className="w-3.5 h-3.5 text-spatial-green" />}
                      </div>
                    </button>
                  );
                })}

                <div className="pt-1.5 mt-1 border-t border-[var(--spatial-border)] flex items-center gap-1.5 px-1">
                  {window.nexusAPI?.system?.importGgufModel && (
                    <button
                      type="button"
                      onClick={async () => {
                        const res = await window.nexusAPI?.system?.importGgufModel?.();
                        if (res && !res.error) onRefreshModels?.();
                      }}
                      className="flex-1 flex items-center justify-center gap-1 px-2.5 py-1.5 rounded-xl bg-spatial-ink text-spatial-inv text-[11px] font-medium hover:opacity-90"
                    >
                      <Plus className="w-3 h-3" />
                      <span>Add .gguf</span>
                    </button>
                  )}
                  {window.nexusAPI?.system?.openModelsFolder && (
                    <button
                      type="button"
                      onClick={() => void window.nexusAPI?.system?.openModelsFolder?.()}
                      className="flex items-center justify-center gap-1 px-2.5 py-1.5 rounded-xl vision-field text-[11px] hover:opacity-80"
                    >
                      <FolderOpen className="w-3 h-3 text-spatial-teal" />
                      <span>Folder</span>
                    </button>
                  )}
                  {onRefreshModels && (
                    <button
                      type="button"
                      onClick={() => void onRefreshModels()}
                      className="flex items-center justify-center p-1.5 rounded-xl vision-field hover:opacity-80"
                      title="Re-scan Ollama and backend/models/*.gguf"
                    >
                      <RefreshCw className="w-3.5 h-3.5 text-spatial-ink" />
                    </button>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>

        {/* Center Floating Segmented Navigation Capsule (GPU translateX+scaleX active pill) */}
        <nav
          ref={navRef}
          aria-label="Workspace views"
          className="relative vision-pill rounded-full p-1 flex items-center gap-0.5 text-xs font-medium"
        >
          {pillTransform && (
            <span
              aria-hidden="true"
              className="nx-tab-indicator pointer-events-none absolute top-1 bottom-1 left-1 w-[100px] rounded-full bg-spatial-ink shadow-sm origin-left"
              style={{
                transform: `translateX(${pillTransform.x}px) scaleX(${pillTransform.scaleX})`,
              }}
            />
          )}
          {NAV_ITEMS.map((item) => {
            const isActive =
              activeTab === item.id || (item.id === 'projects' && activeTab === 'discovery');
            return (
              <button
                key={item.id}
                ref={(el) => {
                  tabBtnRefs.current[item.id] = el;
                }}
                type="button"
                onClick={() => onSelectTab?.(item.id)}
                className={`relative z-10 px-3.5 py-1.5 rounded-full transition-opacity duration-200 ${
                  isActive
                    ? pillTransform
                      ? 'text-spatial-inv font-semibold'
                      : 'bg-spatial-ink text-spatial-inv font-semibold shadow-sm'
                    : 'text-spatial-muted hover:text-spatial-ink'
                }`}
              >
                {item.label}
              </button>
            );
          })}
        </nav>

        {/* Right Floating Hardware Status + Companion + Window Pill */}
        <div className="vision-pill rounded-full px-3.5 py-1.5 flex items-center gap-2.5 text-xs font-mono tabular-nums">
          {metrics && (
            <>
              <span className={`${healthColor} font-sans font-semibold`}>{healthLabel}</span>
              <span className="text-spatial-muted hidden sm:inline">CPU {metrics.cpu_percent}%</span>
              <span className="text-spatial-ink hidden md:inline">{metrics.ram_available_gb} GB free</span>
              <span className="w-px h-4 bg-current opacity-15 hidden sm:inline" />
            </>
          )}

          {onSelectTab && (
            <button
              type="button"
              onClick={() => onSelectTab('actions')}
              className={`p-1 rounded-full transition-colors ${
                activeTab === 'actions'
                  ? 'bg-spatial-ink text-spatial-inv'
                  : 'text-spatial-muted hover:text-spatial-ink hover:bg-[var(--spatial-soft)]'
              }`}
              title="Activity Timeline & Undo"
            >
              <History className="w-3.5 h-3.5" />
            </button>
          )}

          {onToggleTheme && (
            <button
              type="button"
              onClick={onToggleTheme}
              className="p-1 rounded-full text-spatial-muted hover:text-spatial-ink hover:bg-[var(--spatial-soft)] transition-colors"
              title={theme === 'dark' ? 'Switch to Light Spatial Glass' : 'Switch to Dark Spatial Glass'}
            >
              {theme === 'dark' ? <Sun className="w-3.5 h-3.5" /> : <Moon className="w-3.5 h-3.5" />}
            </button>
          )}

          <button
            type="button"
            onClick={onEnterMiniMode}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-[var(--spatial-soft)] hover:bg-[var(--spatial-soft-hover)] font-sans text-[11.5px] font-medium text-spatial-ink transition-colors"
            title="Switch to floating Mini Blob (Alt+Space)"
          >
            <PictureInPicture2 className="w-3.5 h-3.5 text-spatial-teal" />
            <span className="hidden lg:inline">Mini</span>
          </button>

          <button
            type="button"
            onClick={onToggleInfoPanel}
            className={`p-1 rounded-full transition-colors ${
              isInfoPanelOpen
                ? 'bg-spatial-ink text-spatial-inv'
                : 'text-spatial-muted hover:text-spatial-ink hover:bg-[var(--spatial-soft)]'
            }`}
            title={isInfoPanelOpen ? 'Hide workspace context' : 'Show workspace context'}
          >
            <PanelRight className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            onClick={onMinimize}
            className="p-1 text-spatial-muted hover:text-spatial-ink rounded-full hover:bg-[var(--spatial-soft)] transition-colors"
            title="Minimize window"
          >
            <Minus className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            onClick={() => setShowExitConfirm(true)}
            className="p-1 text-spatial-muted hover:text-spatial-red rounded-full hover:bg-[var(--spatial-soft)] transition-colors"
            title="Exit NexusBlob cleanly"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      </header>

      {/* Clean Exit Confirmation Modal */}
      {showExitConfirm && (
        <div className="fixed inset-0 z-50 bg-black/50 backdrop-blur-md flex items-center justify-center p-4">
          <div className="vision-pill rounded-3xl max-w-md w-full p-6 space-y-4">
            <div className="flex items-center gap-3 text-spatial-amber">
              <AlertTriangle className="w-5 h-5" />
              <h2 className="text-sm font-semibold text-spatial-ink">Fully Exit NexusBlob?</h2>
            </div>
            <p className="text-xs text-spatial-muted leading-relaxed">
              This will cleanly shut down the local AI server, close SQLite connections, and dismiss the background Mini Blob.
            </p>
            <div className="flex items-center justify-end gap-2.5 pt-1">
              <button
                type="button"
                onClick={() => setShowExitConfirm(false)}
                className="px-4 py-1.5 rounded-full text-xs font-medium vision-field hover:opacity-80"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={() => {
                  setShowExitConfirm(false);
                  onExit();
                }}
                className="px-4 py-1.5 rounded-full text-xs font-semibold bg-spatial-red-fill text-white hover:opacity-90"
              >
                Terminate &amp; Exit
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
};
