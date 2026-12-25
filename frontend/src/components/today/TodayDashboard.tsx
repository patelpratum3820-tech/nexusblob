import React, { useEffect, useState } from 'react';
import {
  ArrowUp,
  Cpu,
  MessageSquare,
  Mic,
  Play,
  RefreshCw,
  ShieldCheck,
  Zap,
} from 'lucide-react';
import { api } from '../../services/api';
import {
  AIProviderStatus,
  ConversationSummary,
  NavigationTab,
  ResourceMetrics,
  SavedRoutineItem,
} from '../../types';
import { LiquidAcousticRibbon } from '../voice/LiquidAcousticRibbon';

interface TodayDashboardProps {
  metrics: ResourceMetrics;
  selectedModel: string;
  providerStatus: AIProviderStatus | null;
  conversations: ConversationSummary[];
  onSelectConversation: (conversationId: string) => void;
  onOpenChat: (initialPrompt?: string) => void;
  onOpenVoiceAutoStart?: () => void;
  onOpenTab: (tab: NavigationTab) => void;
}

function getTimeGreeting(): { heading: string; title: string } {
  const hour = new Date().getHours();
  if (hour < 12) return { heading: 'Good morning', title: 'Morning Workspace Overview' };
  if (hour < 17) return { heading: 'Good afternoon', title: 'Afternoon Workspace Overview' };
  return { heading: 'Good evening', title: 'Evening Workspace Overview' };
}

export const TodayDashboard: React.FC<TodayDashboardProps> = ({
  metrics,
  selectedModel,
  providerStatus,
  conversations,
  onSelectConversation,
  onOpenChat,
  onOpenVoiceAutoStart,
  onOpenTab,
}) => {
  const greeting = getTimeGreeting();
  const [routines, setRoutines] = useState<SavedRoutineItem[]>([]);
  const [chatInput, setChatInput] = useState('');
  const [loading, setLoading] = useState(false);

  const loadRealDashboardData = async () => {
    setLoading(true);
    try {
      const routineData = await api.actions.routines().catch(() => ({ routines: [], suggestions: [] }));
      setRoutines((routineData?.routines || []).filter((r: SavedRoutineItem) => r.status === 'approved'));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void loadRealDashboardData();
  }, []);

  const handleBottomChatSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const text = chatInput.trim();
    setChatInput('');
    onOpenChat(text || undefined);
  };

  return (
    <div className="h-full flex flex-col justify-between gap-3.5 p-5 overflow-hidden">
      <div className="flex-1 overflow-y-auto pr-1 space-y-3.5 pb-1">
        {/* Luminous Live Status Banner */}
        <div className="warm-briefing-card rounded-[22px] px-5 py-3.5 nx-reveal">
          <div className="flex items-center justify-between gap-4 flex-wrap">
            <div className="space-y-0.5">
              <div className="text-[11px] font-semibold uppercase tracking-wider text-spatial-teal">
                {greeting.title}
              </div>
              <h2 className="text-lg font-semibold text-spatial-ink">{greeting.heading}</h2>
              <p className="text-xs text-spatial-muted">
                Active engine:{' '}
                <span className="font-mono text-spatial-ink">
                  {providerStatus?.active_display_name || 'Local'} ({selectedModel})
                </span>{' '}
                · {routines.length} approved routines · {conversations.length} chats
              </p>
            </div>
            <div className="flex items-center gap-2">
              <span className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full glass-pill-light text-[11px] font-medium text-spatial-ink">
                <Cpu className="w-3 h-3 text-spatial-teal" />
                <span>
                  CPU {Math.round(metrics.cpu_percent)}% · {metrics.ram_available_gb.toFixed(1)} GB free
                </span>
              </span>
              <button
                type="button"
                onClick={() => void loadRealDashboardData()}
                title="Refresh real workspace data"
                className="p-2 rounded-full glass-pill-light text-spatial-muted hover:text-spatial-ink"
              >
                <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
              </button>
            </div>
          </div>
        </div>

        {/* 2-Column Bento Grid backed strictly by real local APIs */}
        <div className="grid grid-cols-1 md:grid-cols-12 gap-3 items-stretch">
          {/* Column 1: Obsidian Featured Workspace & Voice Ribbon */}
          <section className="md:col-span-6 obsidian-card rounded-[22px] p-4 flex flex-col justify-between gap-3">
            <div className="space-y-1">
              <div className="inline-flex items-center gap-1.5 text-[11px] text-sky-300 font-medium">
                <ShieldCheck className="w-3.5 h-3.5" />
                <span>NexusBlob Privacy Core</span>
              </div>
              <h3 className="text-sm font-semibold text-white">Local Voice &amp; Quick Assist</h3>
              <p className="text-xs text-white/70">
                All chats, captures, routines, and voice run strictly on this PC unless you approve an action.
              </p>
            </div>

            <div className="flex flex-col items-center py-2">
              <LiquidAcousticRibbon size="compact" variant="dark" active={false} />
            </div>

            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => (onOpenVoiceAutoStart ? onOpenVoiceAutoStart() : onOpenTab('voice'))}
                className="flex-1 py-2 px-3 rounded-full bg-white/15 hover:bg-white/25 text-white text-xs font-medium inline-flex items-center justify-center gap-1.5"
              >
                <Mic className="w-3.5 h-3.5 text-sky-300" />
                <span>Open Voice Studio</span>
              </button>
              <button
                type="button"
                onClick={() => onOpenChat()}
                className="py-2 px-3.5 rounded-full bg-white text-[#141518] hover:opacity-90 text-xs font-semibold inline-flex items-center gap-1.5"
              >
                <MessageSquare className="w-3.5 h-3.5" />
                <span>Chat</span>
              </button>
            </div>
          </section>

          {/* Column 2: Real Approved Routines */}
          <section className="md:col-span-6 glass-card rounded-[22px] p-4 flex flex-col justify-between gap-3">
            <div className="space-y-3">
              <div className="flex items-center justify-between">
                <h3 className="text-sm font-semibold text-spatial-ink inline-flex items-center gap-1.5">
                  <Zap className="w-4 h-4 text-spatial-teal" />
                  <span>Approved Routines</span>
                </h3>
                <button
                  type="button"
                  onClick={() => onOpenTab('actions')}
                  className="text-[11px] font-medium text-spatial-teal hover:underline"
                >
                  Timeline
                </button>
              </div>

              {routines.length === 0 ? (
                <div className="text-xs text-spatial-muted">
                  No approved routines yet. Visit Actions to review timeline suggestions.
                </div>
              ) : (
                <div className="space-y-1.5">
                  {routines.slice(0, 3).map((r) => (
                    <div
                      key={r.id}
                      className="px-3 py-1.5 rounded-xl vision-field flex items-center justify-between gap-2 text-xs"
                    >
                      <span className="truncate font-medium text-spatial-ink">{r.name}</span>
                      <button
                        type="button"
                        onClick={() => void api.actions.runRoutine(r.id).catch(() => {})}
                        className="px-2 py-0.5 rounded-full bg-spatial-ink text-spatial-inv text-[11px] inline-flex items-center gap-1 shrink-0"
                      >
                        <Play className="w-2.5 h-2.5" />
                        <span>Run</span>
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {conversations.length > 0 && (
              <div className="pt-2 border-t border-[var(--spatial-border)] flex items-center justify-between gap-2">
                <span className="text-[11px] text-spatial-muted truncate">
                  Recent: {conversations[0].title}
                </span>
                <button
                  type="button"
                  onClick={() => onSelectConversation(conversations[0].id)}
                  className="text-[11px] font-medium text-spatial-teal hover:underline shrink-0"
                >
                  Resume &rarr;
                </button>
              </div>
            )}
          </section>
        </div>
      </div>

      {/* Bottom Smoked Composer Launchpad */}
      <form
        onSubmit={handleBottomChatSubmit}
        className="max-w-3xl w-full mx-auto smoked-composer rounded-full px-4 py-2 flex items-center gap-2.5 shrink-0"
      >
        <input
          type="text"
          value={chatInput}
          onChange={(e) => setChatInput(e.target.value)}
          placeholder="Ask NexusBlob anything or jump into full Chat..."
          className="flex-1 bg-transparent text-sm text-code-ink placeholder:text-code-muted focus:outline-none py-1"
        />
        <button
          type="submit"
          className="w-8 h-8 rounded-full bg-white text-[#141518] flex items-center justify-center hover:opacity-90 shrink-0"
          title="Open Chat with prompt"
        >
          <ArrowUp className="w-4 h-4 stroke-[2.4]" />
        </button>
      </form>
    </div>
  );
};
