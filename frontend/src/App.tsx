import React, { useEffect, useRef, useState } from 'react';
import { Header } from './components/layout/Header';
import { Sidebar } from './components/layout/Sidebar';
import { TodayDashboard } from './components/today/TodayDashboard';
import { ConversationWorkspace } from './components/chat/ConversationWorkspace';
import { VoiceStudioView } from './components/voice/VoiceStudioView';
import { MessagesSummaryView } from './components/messages/MessagesSummaryView';
import { ProjectList } from './components/projects/ProjectList';
import { ProjectDiscovery } from './components/discovery/ProjectDiscovery';
import { ResearchView } from './components/research/ResearchView';
import { ActionsTimelineView } from './components/actions/ActionsTimelineView';
import { MemoryManager } from './components/memory/MemoryManager';
import { SettingsView } from './components/settings/SettingsView';
import { DynamicIsland } from './components/companion/DynamicIsland';
import { GlassIntroOverlay } from './components/intro/GlassIntroOverlay';
import {
  ActionLogEntry,
  ImportantTask,
  MeetingReminder,
  MessageSummaryItem,
  NavigationTab,
  Project,
  ResourceMetrics,
  RoutineItem,
  ScheduleBlock,
} from './types';
import { api } from './services/api';
import { jarvisService } from './services/jarvisService';

const TAB_ORDER: NavigationTab[] = [
  'today',
  'chat',
  'voice',
  'messages',
  'projects',
  'discovery',
  'research',
  'actions',
  'memory',
  'settings',
];

export const App: React.FC = () => {
  const isCompanionMode = window.location.hash === '#companion';

  const [activeTab, setActiveTab] = useState<NavigationTab>('today');
  const [exitingTab, setExitingTab] = useState<NavigationTab | null>(null);
  const [tabDirection, setTabDirection] = useState<'down' | 'up'>('down');
  const [tabSwitchKey, setTabSwitchKey] = useState(0);
  const exitTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [isSidebarCollapsed, setIsSidebarCollapsed] = useState<boolean>(
    () => typeof window !== 'undefined' && window.innerWidth < 1024
  );
  const [privateMode, setPrivateMode] = useState(false);
  const [focusMode, setFocusMode] = useState(false);
  const [theme, setTheme] = useState<'light' | 'dark'>(() => {
    try {
      return typeof window !== 'undefined' && window.localStorage?.getItem('nexusblob_theme') === 'dark'
        ? 'dark'
        : 'light';
    } catch {
      return 'light';
    }
  });
  const [isMinimizedToIsland, setIsMinimizedToIsland] = useState(false);
  const [showExitModal, setShowExitModal] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [pendingChatPrompt, setPendingChatPrompt] = useState<string | null>(null);
  const [activeProject, setActiveProject] = useState<Project | null>(null);
  const [revealed, setRevealed] = useState(false);
  const [showIntro, setShowIntro] = useState(true);

  const greetingData = jarvisService.getTimeGreeting();
  const [schedule, setSchedule] = useState<ScheduleBlock[]>(() => jarvisService.getInitialSchedule());
  const [meetings] = useState<MeetingReminder[]>(() => jarvisService.getInitialMeetings());
  const [tasks, setTasks] = useState<ImportantTask[]>(() => jarvisService.getInitialTasks());
  const [messagesSummary] = useState<MessageSummaryItem[]>(() =>
    jarvisService.getInitialMessagesSummary()
  );
  const [actions, setActions] = useState<ActionLogEntry[]>(() => jarvisService.getInitialActions());
  const [routines, setRoutines] = useState<RoutineItem[]>(() => jarvisService.getInitialRoutines());

  const [metrics, setMetrics] = useState<ResourceMetrics>({
    cpu_percent: 18,
    ram_used_gb: 6.2,
    ram_total_gb: 16.0,
    ram_available_gb: 14.0,
    ram_load_percent: 38,
    status: 'normal',
    active_tasks_count: 0,
    can_start_heavy_task: true,
    timestamp: Date.now() / 1000,
  });

  // Apply light/dark theme class on <html>
  useEffect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.classList.toggle('dark', theme === 'dark');
    }
    try {
      window.localStorage?.setItem('nexusblob_theme', theme);
    } catch {}
  }, [theme]);

  // Low-frequency backend resource polling
  useEffect(() => {
    let isMounted = true;
    const fetchMetrics = async () => {
      try {
        const m = await api.resources.getMetrics();
        if (isMounted && m && typeof m.cpu_percent === 'number') {
          setMetrics(m);
        }
      } catch {}
    };
    fetchMetrics();
    const interval = setInterval(fetchMetrics, 5000);
    return () => {
      isMounted = false;
      clearInterval(interval);
    };
  }, []);

  // Keyboard shortcut Ctrl+K focuses search input
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        const searchInput = document.querySelector<HTMLInputElement>(
          'input[placeholder*="Search mails"]'
        );
        searchInput?.focus();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const handleExitConfirmed = async () => {
    setShowExitModal(false);
    const nexusAPI = (window as any).nexusAPI;
    if (nexusAPI?.system?.exitApp) {
      nexusAPI.system.exitApp();
    } else {
      try {
        await api.system.shutdown();
      } catch {}
      setIsMinimizedToIsland(true);
    }
  };

  const handleMinimizeToIsland = () => {
    const nexusAPI = (window as any).nexusAPI;
    if (nexusAPI?.system?.enterMiniMode) {
      nexusAPI.system.enterMiniMode();
    } else {
      setIsMinimizedToIsland(true);
    }
  };

  const handleMinimizeWindow = () => {
    const nexusAPI = (window as any).nexusAPI;
    if (nexusAPI?.system?.minimizeApp) {
      nexusAPI.system.minimizeApp();
    } else {
      setIsMinimizedToIsland(true);
    }
  };

  const handleTabSelect = (nextTab: NavigationTab) => {
    if (nextTab === activeTab) return;
    const prevIdx = TAB_ORDER.indexOf(activeTab);
    const nextIdx = TAB_ORDER.indexOf(nextTab);
    setTabDirection(nextIdx >= prevIdx ? 'down' : 'up');
    setExitingTab(activeTab);
    setActiveTab(nextTab);
    setTabSwitchKey((k) => k + 1);

    if (exitTimerRef.current) clearTimeout(exitTimerRef.current);
    exitTimerRef.current = setTimeout(() => {
      setExitingTab(null);
    }, 190);
  };

  const getTabEnterClass = (tab: NavigationTab, dir: 'down' | 'up'): string => {
    if (tab === 'today') return 'tab-enter-today';
    if (tab === 'chat' || tab === 'voice' || tab === 'messages') {
      return dir === 'down' ? 'tab-enter-comm-next' : 'tab-enter-comm-prev';
    }
    if (tab === 'projects' || tab === 'discovery' || tab === 'research') {
      return 'tab-enter-work';
    }
    return 'tab-enter-system';
  };

  const handleOpenFullChat = (prompt?: string) => {
    if (prompt) setPendingChatPrompt(prompt);
    handleTabSelect('chat');
  };

  const handleToggleTask = (id: string) => {
    setTasks((prev) => prev.map((t) => (t.id === id ? { ...t, completed: !t.completed } : t)));
  };

  const handleAddTask = (title: string) => {
    setTasks((prev) => [
      ...prev,
      { id: `tsk-${Date.now()}`, title, completed: false, priority: 'normal', dueLabel: 'Today' },
    ]);
  };

  const handleRefreshSchedule = () => {
    setSchedule((prev) => [...prev]);
  };

  const handleUndoAction = (id: string) => {
    setActions((prev) => prev.map((a) => (a.id === id ? { ...a, status: 'undone' } : a)));
  };

  // Standalone Electron Companion Window (#companion)
  if (isCompanionMode) {
    return (
      <div className="w-full h-screen flex items-start justify-center pt-1.5 bg-transparent overflow-hidden">
        <DynamicIsland
          isStandaloneWindow={true}
          onOpenMain={() => {
            const nexusAPI = (window as any).nexusAPI;
            if (nexusAPI?.system?.enterMainMode) {
              nexusAPI.system.enterMainMode();
            } else if (nexusAPI?.system?.toggleCompanion) {
              nexusAPI.system.toggleCompanion();
            }
          }}
        />
      </div>
    );
  }

  const renderTabContent = (tab: NavigationTab, isGhost = false) => {
    if (tab === 'today') {
      return (
        <TodayDashboard
          briefingTitle={greetingData.briefingTitle}
          briefingBody={greetingData.briefingBody}
          schedule={schedule}
          onRefreshSchedule={handleRefreshSchedule}
          meetings={meetings}
          tasks={tasks}
          onToggleTask={handleToggleTask}
          onAddTask={handleAddTask}
          messagesSummary={messagesSummary}
          onOpenMessages={() => !isGhost && handleTabSelect('messages')}
          onOpenVoiceStudio={() => !isGhost && handleTabSelect('voice')}
          onOpenFullChat={(p) => !isGhost && handleOpenFullChat(p)}
          focusMode={focusMode}
          searchQuery={searchQuery}
          revealed={!isGhost && revealed}
          theme={theme}
        />
      );
    }
    if (tab === 'chat') {
      return (
        <ConversationWorkspace
          onStartDiscovery={() => !isGhost && handleTabSelect('discovery')}
          onOpenProjects={() => !isGhost && handleTabSelect('projects')}
          activeProject={activeProject}
          pendingPrompt={isGhost ? null : pendingChatPrompt}
          onClearPendingPrompt={() => setPendingChatPrompt(null)}
          privateMode={privateMode}
        />
      );
    }
    if (tab === 'voice') {
      return <VoiceStudioView theme={theme} onSendToChat={(txt) => !isGhost && handleOpenFullChat(txt)} />;
    }
    if (tab === 'messages') {
      return (
        <MessagesSummaryView
          messages={messagesSummary}
          onSyncToSchedule={() => {
            if (isGhost) return;
            handleRefreshSchedule();
            handleTabSelect('today');
          }}
          onDraftReply={(prompt) => !isGhost && handleOpenFullChat(prompt)}
        />
      );
    }
    if (tab === 'projects') {
      return (
        <ProjectList
          onSelectProject={(p) => {
            if (isGhost) return;
            setActiveProject(p);
            handleTabSelect('chat');
          }}
          onStartDiscovery={() => !isGhost && handleTabSelect('discovery')}
        />
      );
    }
    if (tab === 'discovery') return <ProjectDiscovery />;
    if (tab === 'research') return <ResearchView />;
    if (tab === 'actions') {
      return (
        <ActionsTimelineView
          actions={actions}
          onUndoAction={handleUndoAction}
          routines={routines}
          onToggleRoutine={(id) =>
            !isGhost &&
            setRoutines((prev) =>
              prev.map((r) => (r.id === id ? { ...r, approved: !r.approved } : r))
            )
          }
          onRunRoutine={() => {}}
        />
      );
    }
    if (tab === 'memory') return <MemoryManager />;
    return (
      <SettingsView
        metrics={metrics}
        theme={theme}
        onChangeTheme={setTheme}
        onExitApp={() => !isGhost && setShowExitModal(true)}
      />
    );
  };

  return (
    <div className="w-screen h-screen pearl-silk-canvas relative overflow-hidden flex flex-col items-center justify-center p-3 sm:p-5 pt-[68px] sm:pt-[72px] select-none">
      {/* Subtle 3D Sculpted Silk Ribbons Behind Transparent Shell */}
      <svg
        className={`pointer-events-none absolute inset-0 w-full h-full transition-opacity duration-500 ${
          theme === 'dark' ? 'opacity-15' : 'opacity-75'
        }`}
        viewBox="0 0 1440 900"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        <defs>
          <linearGradient id="silk1" x1="0%" y1="0%" x2="100%" y2="100%">
            <stop offset="0%" stopColor="rgba(255,255,255,0.95)" />
            <stop offset="50%" stopColor="rgba(226,232,240,0.48)" />
            <stop offset="100%" stopColor="rgba(255,255,255,0.12)" />
          </linearGradient>
          <linearGradient id="silk2" x1="100%" y1="0%" x2="0%" y2="100%">
            <stop offset="0%" stopColor="rgba(255,255,255,0.82)" />
            <stop offset="100%" stopColor="rgba(214,220,230,0.28)" />
          </linearGradient>
        </defs>
        <path
          d="M-80 240 C260 80 540 420 900 220 C1160 75 1340 200 1520 120 L1520 420 C1220 520 940 260 600 470 C300 655 80 420 -80 520 Z"
          fill="url(#silk1)"
        />
        <path
          d="M-60 680 C280 540 620 820 1020 620 C1240 510 1380 650 1520 590 L1520 940 L-60 940 Z"
          fill="url(#silk2)"
        />
      </svg>

      {/* Top-Centered Always-On Draggable Dynamic Island */}
      <div className="fixed top-2.5 left-1/2 -translate-x-1/2 z-40 flex justify-center pointer-events-none">
        <div className={revealed ? 'reveal-island pointer-events-auto' : 'opacity-0 pointer-events-none'}>
          <DynamicIsland onOpenMain={() => setIsMinimizedToIsland(false)} />
        </div>
      </div>

      {/* Main Translucent Spatial Glass Shell */}
      {!isMinimizedToIsland && (
        <div
          className={`spatial-shell relative z-20 w-full max-w-[1320px] flex-1 min-h-0 rounded-[28px] p-3.5 sm:p-4 flex gap-3.5 overflow-hidden ${
            revealed ? 'reveal-shell' : 'opacity-0 pointer-events-none'
          }`}
        >
          {/* Left Floating Sidebar */}
          <div className={revealed ? 'reveal-sidebar h-full' : 'h-full'}>
            <Sidebar
              activeTab={activeTab}
              onSelectTab={handleTabSelect}
              isCollapsed={isSidebarCollapsed}
              onToggleCollapse={() => setIsSidebarCollapsed((p) => !p)}
              privateMode={privateMode}
              onTogglePrivateMode={() => setPrivateMode((p) => !p)}
              focusMode={focusMode}
            />
          </div>

          {/* Main Right Workspace Column */}
          <div className="flex-1 min-w-0 flex flex-col gap-3 overflow-hidden">
            <Header
              greeting={greetingData.heading}
              searchQuery={searchQuery}
              onSearchChange={setSearchQuery}
              metrics={metrics}
              activeModel="Local 8B"
              focusMode={focusMode}
              onToggleFocusMode={() => setFocusMode((prev) => !prev)}
              theme={theme}
              onToggleTheme={() => setTheme((prev) => (prev === 'dark' ? 'light' : 'dark'))}
              onMinimizeToIsland={handleMinimizeToIsland}
              onMinimizeWindow={handleMinimizeWindow}
              onExitRequest={() => setShowExitModal(true)}
              unreadNotificationsCount={messagesSummary.reduce((acc, m) => acc + m.unreadCount, 0)}
            />

            <main className="flex-1 min-h-0 overflow-hidden relative">
              {exitingTab && exitingTab !== activeTab && (
                <div
                  key={`exit-${exitingTab}-${tabSwitchKey}`}
                  className="absolute inset-0 tab-exit-ghost overflow-hidden"
                  aria-hidden="true"
                >
                  {renderTabContent(exitingTab, true)}
                </div>
              )}

              <div
                key={`enter-${activeTab}-${tabSwitchKey}`}
                className={`h-full ${tabSwitchKey > 0 ? getTabEnterClass(activeTab, tabDirection) : ''}`}
              >
                {renderTabContent(activeTab, false)}
              </div>
            </main>
          </div>
        </div>
      )}

      {/* Minimized to Always-On Dynamic Island Helper State */}
      {isMinimizedToIsland && (
        <div className="relative z-20 mt-6 glass-card rounded-full px-5 py-2.5 text-xs text-ink-muted flex items-center gap-3">
          <span>Main workspace minimized — Dynamic Island stays active on screen.</span>
          <button
            onClick={() => setIsMinimizedToIsland(false)}
            className="px-3 py-1 rounded-full bg-obsidian text-white font-semibold"
          >
            Restore Window
          </button>
        </div>
      )}

      {/* Exit Confirmation Modal */}
      {showExitModal && (
        <div className="fixed inset-0 z-50 bg-black/25 backdrop-blur-sm flex items-center justify-center p-4">
          <div className="glass-card rounded-[24px] p-6 w-full max-w-sm space-y-4 bg-white/95">
            <div className="space-y-1">
              <h3 className="text-base font-semibold text-ink">Exit NexusBlob?</h3>
              <p className="text-xs text-ink-muted">
                This will stop the local AI worker and close the Dynamic Island overlay. Use{' '}
                <span className="font-semibold text-ink">Mini</span> to keep the Dynamic Island running.
              </p>
            </div>
            <div className="flex items-center justify-end gap-2">
              <button
                onClick={() => setShowExitModal(false)}
                className="px-4 py-2 rounded-full bg-black/5 hover:bg-black/10 text-xs font-medium text-ink"
              >
                Cancel
              </button>
              <button
                onClick={handleExitConfirmed}
                className="px-4 py-2 rounded-full bg-red-600 hover:bg-red-700 text-white text-xs font-semibold"
              >
                Terminate &amp; Exit
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Restored Apple-Style Cursive Intro + Horizon Beam Reveal */}
      {showIntro && (
        <GlassIntroOverlay
          theme={theme}
          onRevealStart={() => setRevealed(true)}
          onComplete={() => {
            setRevealed(true);
            setShowIntro(false);
          }}
        />
      )}
    </div>
  );
};
