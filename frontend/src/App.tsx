import React, { useCallback, useEffect, useRef, useState } from 'react';
import { Header } from './components/layout/Header';
import { Sidebar } from './components/layout/Sidebar';
import { InfoPanel } from './components/layout/InfoPanel';
import { ConversationWorkspace } from './components/chat/ConversationWorkspace';
import { TodayDashboard } from './components/today/TodayDashboard';
import { VoiceStudioView } from './components/voice/VoiceStudioView';
import { GlassIntroOverlay } from './components/intro/GlassIntroOverlay';
import { ProjectDiscovery } from './components/discovery/ProjectDiscovery';
import { ProjectList } from './components/projects/ProjectList';
import { ResearchView } from './components/research/ResearchView';
import { ActionLogView } from './components/actions/ActionLogView';
import { SettingsView } from './components/settings/SettingsView';
import { AlertTriangle, ShieldAlert, X } from 'lucide-react';
import {
  AIModelCatalogItem,
  AIModelCatalogResponse,
  AIProviderStatus,
  ConversationSummary,
  NavigationTab,
  Project,
  ResourceMetrics,
  ScreenContextHandoff,
} from './types';
import { api } from './services/api';
import { readModelSlots, saveModelSlots } from './utils/modelRoles';
import { useThemeMode } from './hooks/useThemeMode';
import { useWindowActive } from './hooks/useWindowActive';
import { ToastStack, emitNexusToast } from './components/common/ToastStack';

const FALLBACK_CHAT_MODELS: AIModelCatalogItem[] = [
  {
    name: 'gemma3:1b',
    display_name: 'Gemma 3:1B',
    role: 'default_assistant',
    role_label: 'General Assistant (Default)',
    is_chat_allowed: true,
    requires_confirmation: false,
    min_ram_gb: 2.0,
    is_experimental: false,
    is_installed: false,
    is_resident: false,
    is_loaded: false,
    ownership: null,
    is_selected: true,
    provider: 'embedded',
    is_mock: false,
  },
  {
    name: 'qwen2.5-coder:1.5b',
    display_name: 'Qwen 2.5 Coder 1.5B',
    role: 'coding_assistant',
    role_label: 'Coding Assistant',
    is_chat_allowed: true,
    requires_confirmation: false,
    min_ram_gb: 2.0,
    is_experimental: false,
    is_installed: false,
    is_resident: false,
    is_loaded: false,
    ownership: null,
    is_selected: false,
    provider: 'embedded',
    is_mock: false,
  },
  {
    name: 'phi4-mini:latest',
    display_name: 'Phi-4 Mini',
    role: 'restricted_reasoning',
    role_label: 'Advanced Reasoning (Restricted)',
    is_chat_allowed: true,
    requires_confirmation: true,
    min_ram_gb: 4.0,
    is_experimental: false,
    warning_message:
      'Phi-4 Mini (~4.8 GB RAM peak) is restricted and requires at least 4.0 GB available RAM.',
    is_installed: false,
    is_resident: false,
    is_loaded: false,
    ownership: null,
    is_selected: false,
    provider: 'embedded',
    is_mock: false,
  },
];

export const App: React.FC = () => {
  const isWindowVisible = useWindowActive();
  const { theme, setTheme, toggleTheme } = useThemeMode();

  const [activeTab, setActiveTab] = useState<NavigationTab>('today');
  const activeTabRef = useRef<NavigationTab>('today');
  activeTabRef.current = activeTab;
  const [showIntro, setShowIntro] = useState<boolean>(() => {
    try {
      if (typeof window !== 'undefined' && window.location?.search?.includes('skipIntro=1')) return false;
      if (typeof sessionStorage !== 'undefined' && sessionStorage.getItem('nexusblob_intro_seen') === '1') {
        return false;
      }
      return true;
    } catch {
      return true;
    }
  });
  const [isSidebarCollapsed, setIsSidebarCollapsed] = useState(false);
  const [isInfoPanelOpen, setIsInfoPanelOpen] = useState(false);
  const [activeProject, setActiveProject] = useState<Project | null>(null);
  const [activeTask, setActiveTask] = useState<string | null>(null);

  const [conversations, setConversations] = useState<ConversationSummary[]>([]);
  const [activeConversationId, setActiveConversationId] = useState<string | null>(null);

  const [providerStatus, setProviderStatus] = useState<AIProviderStatus | null>(null);
  const [catalog, setCatalog] = useState<AIModelCatalogItem[]>(FALLBACK_CHAT_MODELS);
  const [selectedModel, setSelectedModel] = useState<string>(() => readModelSlots().normal.model);
  const [activeRoutedModel, setActiveRoutedModel] = useState<string | null>(null);
  const [autoRouting, setAutoRouting] = useState<boolean>(false);
  const [confirmedRestrictedModels, setConfirmedRestrictedModels] = useState<Record<string, boolean>>({});
  const [pendingConfirmModel, setPendingConfirmModel] = useState<AIModelCatalogItem | null>(null);
  const [switchError, setSwitchError] = useState<string | null>(null);
  const [isBusy, setIsBusy] = useState(false);
  const [pendingExternalPrompt, setPendingExternalPrompt] = useState<string | null>(null);
  const [autoSendExternalPrompt, setAutoSendExternalPrompt] = useState<boolean>(false);
  const [autoStartVoicePtt, setAutoStartVoicePtt] = useState<boolean>(false);
  const [attachedScreenContext, setAttachedScreenContext] = useState<ScreenContextHandoff | null>(null);

  const [metrics, setMetrics] = useState<ResourceMetrics>({
    cpu_percent: 12.0,
    ram_used_gb: 5.6,
    ram_total_gb: 15.7,
    ram_available_gb: 10.1,
    ram_load_percent: 36,
    status: 'normal',
    active_tasks_count: 0,
    can_start_heavy_task: true,
    timestamp: Date.now() / 1000,
  });

  const refreshConversations = useCallback(async () => {
    try {
      const list = await api.conversations.list(50);
      setConversations(list);
    } catch (_) {}
  }, []);

  const refreshMetadata = useCallback(
    async (allowModelSync: boolean = true): Promise<AIModelCatalogResponse | null> => {
      try {
        const [status, cat] = await Promise.all([
          api.ai.getStatus().catch(() => null),
          api.ai.getCatalog().catch(() => null) as Promise<AIModelCatalogResponse | null>,
        ]);
        if (status) {
          setProviderStatus(status);
        }
        if (cat && Array.isArray(cat.models) && cat.models.length > 0) {
          setCatalog(cat.models);
          if (allowModelSync && !isBusy) {
            const slotNormal = readModelSlots().normal.model;
            const slotMatch = cat.models.find((m) => m.name === slotNormal && m.is_chat_allowed);
            if (slotMatch) {
              setSelectedModel(slotMatch.name);
            } else if (cat.selected_model) {
              const validMatch = cat.models.find((m) => m.name === cat.selected_model && m.is_chat_allowed);
              if (validMatch) {
                setSelectedModel(validMatch.name);
              }
            }
          }
        }
        return cat;
      } catch (_) {
        return null;
      }
    },
    [isBusy]
  );

  useEffect(() => {
    const onSlotsChanged = (ev: Event) => {
      const detail = (ev as CustomEvent)?.detail;
      const nextNormal = detail?.normal?.model || readModelSlots().normal.model;
      if (nextNormal) {
        setSelectedModel(nextNormal);
      }
    };
    window.addEventListener('nexus-model-slots-changed', onSlotsChanged);
    return () => window.removeEventListener('nexus-model-slots-changed', onSlotsChanged);
  }, []);

  useEffect(() => {
    if (!isWindowVisible) return;
    let isMounted = true;
    const fetchMetrics = async () => {
      try {
        const m = await api.resources.getMetrics();
        if (isMounted) setMetrics(m);
      } catch (_) {}
    };
    void fetchMetrics();
    const interval = setInterval(fetchMetrics, 5000);
    return () => {
      isMounted = false;
      clearInterval(interval);
    };
  }, [isWindowVisible]);

  useEffect(() => {
    void refreshConversations();
    void refreshMetadata(true);
    try {
      if (typeof localStorage !== 'undefined' && localStorage.getItem('nexus_computer_control_enabled') === '1') {
        void api.computer
          .status()
          .then((s) => {
            if (s && !s.enabled && !s.emergency_stopped) {
              return api.computer.setEnabled(true);
            }
            return null;
          })
          .catch(() => {});
      }
    } catch {}
  }, [refreshConversations, refreshMetadata]);

  useEffect(() => {
    window.nexusAPI?.system?.setGenerationBusy?.(isBusy);
  }, [isBusy]);

  useEffect(() => {
    const off = window.nexusAPI?.companion?.onStateChange?.((payload) => {
      if (payload?.type === 'mini_mode_blocked') {
        setSwitchError(String(payload.reason || 'Finish active generation before entering Mini Mode.'));
      } else if (payload?.type === 'screen_context_handoff' && payload?.context) {
        setAttachedScreenContext(payload.context as ScreenContextHandoff);
        setActiveTab('chat');
      } else if (payload?.type === 'voice_ptt_trigger') {
        if (activeTabRef.current !== 'chat' && activeTabRef.current !== 'voice') {
          setAutoStartVoicePtt(true);
          setActiveTab('voice');
        }
      }
    });
    return () => {
      if (off) off();
    };
  }, []);

  const executeModelSwitch = async (model: AIModelCatalogItem, explicitConfirm: boolean) => {
    setSwitchError(null);
    try {
      await api.ai.switchModel(model.name, explicitConfirm);
      setSelectedModel(model.name);
      // Keep the Normal Slot and /api/models/slots in sync with the top header selector.
      const currentSlots = readModelSlots();
      const nextSlots = saveModelSlots({
        ...currentSlots,
        normal: { ...currentSlots.normal, model: model.name },
      });
      try {
        window.dispatchEvent(new CustomEvent('nexus-model-slots-changed', { detail: nextSlots }));
      } catch {}
      void api.models.saveSlots(nextSlots).catch(() => {});
      if (explicitConfirm) {
        setConfirmedRestrictedModels((prev) => ({ ...prev, [model.name]: true }));
      }
      await refreshMetadata(true);
    } catch (err: any) {
      setSwitchError(err.message || `Could not switch to ${model.display_name}`);
    }
  };

  const handleSelectModel = async (model: AIModelCatalogItem) => {
    if (isBusy || !model.is_chat_allowed) return;
    setSwitchError(null);

    if (model.name === selectedModel) return;

    if (model.requires_confirmation && !confirmedRestrictedModels[model.name]) {
      setPendingConfirmModel(model);
      return;
    }

    await executeModelSwitch(model, Boolean(confirmedRestrictedModels[model.name]));
  };

  // Sync saved mouse & keyboard control preference on startup so users don't have
  // to visit Actions & Routines every restart just to arm Win32 input.
  useEffect(() => {
    let saved = false;
    try {
      saved = localStorage.getItem('nexus_computer_control_enabled') === '1';
    } catch {
      saved = false;
    }
    if (!saved) return;
    void api.computer
      .status()
      .then((s) => {
        if (!s.enabled && !s.emergency_stopped) {
          return api.computer.setEnabled(true);
        }
        return s;
      })
      .catch(() => {});
  }, []);

  const handleConfirmRestricted = async () => {
    if (!pendingConfirmModel) return;
    const model = pendingConfirmModel;
    setPendingConfirmModel(null);
    await executeModelSwitch(model, true);
    emitNexusToast({
      title: `Model ready: ${model.display_name}`,
      detail: 'Single-model residence switched cleanly.',
      tone: 'success',
    });
  };

  const handleExit = async () => {
    if (window.nexusAPI?.system?.exitApp) {
      window.nexusAPI.system.exitApp();
    } else {
      await api.system.shutdown();
      window.close();
    }
  };

  const handleMinimize = () => {
    window.nexusAPI?.system?.minimizeApp?.();
  };

  const handleEnterMiniMode = () => {
    if (isBusy) {
      setSwitchError('Finish or stop active generation before entering Mini Mode.');
      return;
    }
    if (window.nexusAPI?.system?.enterMiniMode) {
      window.nexusAPI.system.enterMiniMode();
    } else {
      window.nexusAPI?.system?.toggleCompanion?.();
    }
  };

  const handleDeleteConversation = async (id: string) => {
    try {
      await api.conversations.delete(id);
      if (activeConversationId === id) {
        setActiveConversationId(null);
      }
      await refreshConversations();
    } catch (_) {}
  };

  return (
    <div className="w-screen h-screen pearl-silk-canvas p-3.5 sm:p-4 flex flex-col gap-3.5 text-spatial-ink overflow-hidden">
      {showIntro && (
        <GlassIntroOverlay
          onComplete={() => {
            setShowIntro(false);
            try {
              if (typeof sessionStorage !== 'undefined') sessionStorage.setItem('nexusblob_intro_seen', '1');
            } catch {}
          }}
        />
      )}
      {/* Detached Floating 3-Pill Spatial Header */}
      <Header
        onMinimize={handleMinimize}
        onExit={handleExit}
        onEnterMiniMode={handleEnterMiniMode}
        isInfoPanelOpen={isInfoPanelOpen}
        onToggleInfoPanel={() => setIsInfoPanelOpen((prev) => !prev)}
        providerStatus={providerStatus}
        catalog={catalog}
        selectedModel={selectedModel}
        activeRoutedModel={activeRoutedModel}
        autoRouting={autoRouting}
        onToggleAutoRouting={() => setAutoRouting((prev) => !prev)}
        isBusy={isBusy}
        confirmedRestrictedModels={confirmedRestrictedModels}
        onSelectModel={(m) => {
          setAutoRouting(false);
          void handleSelectModel(m);
        }}
        onRefreshModels={() => void refreshMetadata(true)}
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        metrics={metrics}
        theme={theme}
        onToggleTheme={toggleTheme}
      />

      {/* Global Alerts */}
      {switchError && (
        <div className="max-w-7xl w-full mx-auto px-4 py-2 rounded-full vision-pill flex items-center justify-between gap-2 text-xs text-spatial-red shrink-0">
          <span className="flex items-center gap-2">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
            {switchError}
          </span>
          <button type="button" onClick={() => setSwitchError(null)} className="hover:opacity-75">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* Main Spatial Workspace: Floating Sidebar + Active Glass Container + Optional Drawer */}
      <div className="max-w-7xl w-full mx-auto flex-1 flex items-stretch gap-4 min-h-0 overflow-hidden">
        <Sidebar
          activeTab={activeTab}
          onSelectTab={setActiveTab}
          isCollapsed={isSidebarCollapsed}
          onToggleCollapse={() => setIsSidebarCollapsed((prev) => !prev)}
          onNewChat={() => {
            setActiveConversationId(null);
            setActiveTab('chat');
          }}
          conversations={conversations}
          activeConversationId={activeConversationId}
          onSelectConversation={(id) => {
            setActiveConversationId(id);
            setActiveTab('chat');
          }}
          onDeleteConversation={(id) => void handleDeleteConversation(id)}
        />

        <main className="flex-1 h-full min-w-0 spatial-shell rounded-3xl overflow-hidden flex flex-col">
          <div key={activeTab} className="flex-1 min-h-0 flex flex-col nx-tab-enter">
            {activeTab === 'today' && (
              <TodayDashboard
                metrics={metrics}
                selectedModel={selectedModel}
                providerStatus={providerStatus}
                conversations={conversations}
                onSelectConversation={(id) => {
                  setActiveConversationId(id);
                  setActiveTab('chat');
                }}
                onOpenChat={(prompt) => {
                  if (prompt) {
                    setPendingExternalPrompt(prompt);
                    setAutoSendExternalPrompt(true);
                  }
                  setActiveTab('chat');
                }}
                onOpenVoiceAutoStart={() => {
                  setAutoStartVoicePtt(true);
                  setActiveTab('voice');
                }}
                onOpenTab={setActiveTab}
              />
            )}

            {activeTab === 'voice' && (
              <VoiceStudioView
                autoStartRecording={autoStartVoicePtt}
                onAutoStartConsumed={() => setAutoStartVoicePtt(false)}
                onSendToChat={(text) => {
                  setPendingExternalPrompt(text);
                  setAutoSendExternalPrompt(false);
                  setActiveTab('chat');
                }}
                onOpenSettings={() => setActiveTab('settings')}
              />
            )}

            {activeTab === 'chat' && (
            <ConversationWorkspace
              onStartDiscovery={() => setActiveTab('discovery')}
              activeProject={activeProject}
              activeConversationId={activeConversationId}
              onConversationCreated={(id) => setActiveConversationId(id)}
              onConversationUpdated={() => void refreshConversations()}
              providerStatus={providerStatus}
              catalog={catalog}
              selectedModel={selectedModel}
              autoRouting={autoRouting}
              confirmedRestrictedModels={confirmedRestrictedModels}
              pendingConfirmModel={null}
              switchError={null}
              onDismissSwitchError={() => setSwitchError(null)}
              onCancelConfirmModel={() => setPendingConfirmModel(null)}
              onConfirmRestrictedModel={() => void handleConfirmRestricted()}
              isBusy={isBusy}
              onBusyChange={setIsBusy}
              onRefreshMetadata={refreshMetadata}
              onUpdateModelSync={(m) => setSelectedModel(m)}
              onActiveRoutedModelChange={setActiveRoutedModel}
              externalPrompt={pendingExternalPrompt}
              autoSendExternalPrompt={autoSendExternalPrompt}
              onClearExternalPrompt={() => {
                setPendingExternalPrompt(null);
                setAutoSendExternalPrompt(false);
              }}
              attachedScreenContext={attachedScreenContext}
              onAttachScreenContext={setAttachedScreenContext}
              onClearScreenContext={() => setAttachedScreenContext(null)}
            />
          )}

          {activeTab === 'discovery' && <ProjectDiscovery />}

          {activeTab === 'projects' && (
            <ProjectList
              onSelectProject={(p) => {
                setActiveProject(p);
                setActiveTab('chat');
              }}
              onStartDiscovery={() => setActiveTab('discovery')}
              selectedModel={selectedModel}
              onAskCodeQuestion={(prompt) => {
                setPendingExternalPrompt(prompt);
                setAutoSendExternalPrompt(false);
                setActiveTab('chat');
              }}
            />
          )}

          {activeTab === 'research' && <ResearchView />}

          {activeTab === 'actions' && <ActionLogView />}

          {activeTab === 'settings' && (
            <SettingsView
              metrics={metrics}
              onExitApp={handleExit}
              theme={theme}
              onSetTheme={setTheme}
              onOpenTab={setActiveTab}
            />
          )}
          </div>
        </main>

        <InfoPanel
          isOpen={isInfoPanelOpen}
          onToggle={() => setIsInfoPanelOpen((prev) => !prev)}
          activeProject={activeProject}
          metrics={metrics}
          activeTask={activeTask}
          providerStatus={providerStatus}
        />
      </div>

      {/* Global Restricted Model Confirmation Modal */}
      {pendingConfirmModel && (
        <div className="fixed inset-0 bg-black/55 backdrop-blur-md z-50 flex items-center justify-center p-4">
          <div className="max-w-md w-full rounded-3xl vision-pill p-6 space-y-4">
            <div className="flex items-start gap-3">
              <div className="w-9 h-9 rounded-2xl bg-amber-500/15 border border-amber-500/35 flex items-center justify-center text-spatial-amber shrink-0">
                <ShieldAlert className="w-5 h-5" />
              </div>
              <div className="space-y-1">
                <h3 className="text-sm font-semibold text-spatial-ink">
                  Confirm Restricted Model: {pendingConfirmModel.display_name}
                </h3>
                <p className="text-xs text-spatial-muted leading-relaxed">
                  {pendingConfirmModel.warning_message ||
                    'This model consumes substantial RAM and runs slower on integrated graphics.'}
                </p>
              </div>
            </div>

            <div className="rounded-2xl vision-field p-3 text-xs text-spatial-muted space-y-1">
              <div>• Minimum Available RAM: <span className="text-spatial-amber font-mono">{pendingConfirmModel.min_ram_gb.toFixed(1)} GB</span></div>
              <div>• Single-Model Residence: Active local model will swap cleanly.</div>
            </div>

            <div className="flex items-center justify-end gap-2">
              <button
                type="button"
                onClick={() => setPendingConfirmModel(null)}
                className="px-4 py-1.5 rounded-full vision-field text-xs font-medium hover:opacity-80"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={() => void handleConfirmRestricted()}
                className="px-4 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold hover:opacity-90"
              >
                Enable {pendingConfirmModel.display_name}
              </button>
            </div>
          </div>
        </div>
      )}

      <ToastStack isWindowVisible={isWindowVisible} />
    </div>
  );
};
