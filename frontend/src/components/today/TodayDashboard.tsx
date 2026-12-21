import React, { useState } from 'react';
import {
  ArrowUp,
  Calendar,
  Check,
  Clock,
  GripVertical,
  Mail,
  MessageSquare,
  Mic,
  MoreHorizontal,
  Paperclip,
  Plus,
  RefreshCw,
  Square,
} from 'lucide-react';
import {
  ImportantTask,
  MeetingReminder,
  MessageSummaryItem,
  ScheduleBlock,
} from '../../types';
import { LiquidAcousticRibbon } from '../voice/LiquidAcousticRibbon';
import { useDraggableOffset } from '../../hooks/useDraggableOffset';
import { OdometerNumber, SegmentedMeter } from '../ui/MotionPrimitives';

interface TodayDashboardProps {
  briefingTitle: string;
  briefingBody: string;
  schedule: ScheduleBlock[];
  onRefreshSchedule: () => void;
  meetings: MeetingReminder[];
  tasks: ImportantTask[];
  onToggleTask: (id: string) => void;
  onAddTask: (title: string) => void;
  messagesSummary: MessageSummaryItem[];
  onOpenMessages: () => void;
  onOpenVoiceStudio: () => void;
  onOpenFullChat: (initialPrompt?: string) => void;
  focusMode: boolean;
  searchQuery: string;
  revealed?: boolean;
  theme?: 'light' | 'dark';
}

export const TodayDashboard: React.FC<TodayDashboardProps> = ({
  briefingTitle,
  briefingBody,
  schedule,
  onRefreshSchedule,
  meetings,
  tasks,
  onToggleTask,
  onAddTask,
  messagesSummary,
  onOpenMessages,
  onOpenVoiceStudio,
  onOpenFullChat,
  focusMode,
  searchQuery,
  revealed = true,
  theme = 'light',
}) => {
  const [isVoiceListening, setIsVoiceListening] = useState(false);
  const [newTaskText, setNewTaskText] = useState('');
  const [addingTask, setAddingTask] = useState(false);
  const [chatInput, setChatInput] = useState('');
  const {
    elementRef: chatDockRef,
    offset: chatDockOffset,
    isDragging: isChatDockDragging,
    handlePointerDown: handleChatDockPointerDown,
  } = useDraggableOffset();

  const q = searchQuery.trim().toLowerCase();
  const filteredSchedule = q
    ? schedule.filter((s) => s.title.toLowerCase().includes(q))
    : schedule;
  const filteredTasks = q
    ? tasks.filter((t) => t.title.toLowerCase().includes(q))
    : tasks;
  const filteredMessages = q
    ? messagesSummary.filter(
        (m) =>
          m.sender.toLowerCase().includes(q) ||
          m.topic.toLowerCase().includes(q) ||
          m.summary.toLowerCase().includes(q)
      )
    : messagesSummary;

  const pendingTaskCount = tasks.filter((t) => !t.completed).length;
  const completedTaskCount = tasks.filter((t) => t.completed).length;
  const taskCompletionPercent = tasks.length > 0 ? Math.round((completedTaskCount / tasks.length) * 100) : 0;

  const handleTaskSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!newTaskText.trim()) return;
    onAddTask(newTaskText.trim());
    setNewTaskText('');
    setAddingTask(false);
  };

  const handleBottomChatSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const text = chatInput.trim();
    if (!text) {
      onOpenFullChat();
      return;
    }
    setChatInput('');
    onOpenFullChat(text);
  };

  return (
    <div className="h-full flex flex-col justify-between gap-3.5 overflow-hidden">
      {/* Scrollable Bento Workspace */}
      <div className="flex-1 overflow-y-auto pr-1 space-y-3.5 pb-1">
        {/* Morning / Evening Briefing Banner + Video-2 Orb Insight Indicator */}
        <div
          style={{ '--reveal-delay': '60ms' } as React.CSSProperties}
          className={`warm-briefing-card rounded-[22px] px-5 py-3.5 ${
            revealed ? 'reveal-card' : ''
          } ${focusMode ? 'opacity-45' : 'opacity-100'}`}
        >
          <div className="flex items-center justify-between gap-4">
            <div className="flex items-center gap-3 min-w-0">
              <div className="relative w-8 h-8 rounded-full flex items-center justify-center shrink-0">
                <span
                  className={`intro-orb-halo absolute inset-0 rounded-full ${
                    theme === 'dark'
                      ? 'bg-[#e2b76b]/15 border border-[#e2b76b]/30'
                      : 'bg-sky-400/20 border border-sky-400/35'
                  }`}
                />
                <span
                  className="w-3.5 h-3.5 rounded-full"
                  style={{
                    background:
                      theme === 'dark'
                        ? 'radial-gradient(circle at 35% 30%, #F5E6CC 0%, #E2B76B 55%, #9C7432 100%)'
                        : 'radial-gradient(circle at 35% 30%, #E0F2FE 0%, #38BDF8 50%, #0071A4 100%)',
                    boxShadow:
                      theme === 'dark'
                        ? '0 0 12px rgba(226,183,107,0.45)'
                        : '0 0 12px rgba(56,189,248,0.55)',
                  }}
                />
              </div>
              <div className="space-y-0.5 min-w-0">
                <h2 className="text-[15px] font-semibold text-ink">{briefingTitle}</h2>
                <p className="text-xs text-ink-muted">{briefingBody}</p>
              </div>
            </div>
            <span className="hidden sm:inline-flex items-center gap-1.5 px-3 py-1 rounded-full bg-white/75 border border-white text-[11px] font-medium text-ink shrink-0">
              <Clock className="w-3 h-3 text-amber-700" />
              Auto-built from Mails &amp; Messages
            </span>
          </div>
        </div>

        {/* 3-Column Bento Grid */}
        <div className="grid grid-cols-1 md:grid-cols-12 gap-3 items-stretch">
          {/* LEFT COLUMN: Full-Day Work Schedule + Messages Summary */}
          <div className="md:col-span-4 flex flex-col gap-3">
            {/* Full-Day Work Schedule */}
            <section
              style={{ '--reveal-delay': '120ms', '--stagger-i': 1 } as React.CSSProperties}
              className={`glass-card glint-card rounded-[22px] p-4 space-y-3 ${
                revealed ? 'reveal-card' : ''
              } ${focusMode ? 'opacity-65' : 'opacity-100'}`}
            >
              <div className="flex items-center justify-between">
                <h3 className="text-[14px] font-semibold text-ink">Full-Day Work Schedule</h3>
                <button
                  onClick={onRefreshSchedule}
                  title="Rebuild schedule from latest emails & messages"
                  className="p-1 rounded-full hover:bg-black/5 text-ink-muted hover:text-ink"
                >
                  <RefreshCw className="w-3.5 h-3.5" />
                </button>
              </div>

              <div className="space-y-2">
                {filteredSchedule.map((block) => (
                  <div key={block.id} className="flex items-center gap-2.5 min-w-0">
                    <span className="text-[11px] font-mono text-ink-muted w-10 shrink-0">
                      {block.time}
                    </span>
                    <div
                      className={`flex-1 min-w-0 rounded-xl px-3 py-2 text-xs font-medium flex items-center justify-between border ${
                        block.status === 'current'
                          ? 'bg-white/95 border-obsidian/15 text-ink shadow-sm'
                          : block.status === 'done'
                          ? 'bg-white/45 border-white/60 text-ink-subtle line-through'
                          : 'bg-white/75 border-white text-ink'
                      }`}
                    >
                      <span className="truncate">{block.title}</span>
                      <span className="text-[10px] font-mono text-ink-subtle ml-2 shrink-0">
                        {block.duration}
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            </section>

            {/* Messages Summary */}
            <section
              style={{ '--reveal-delay': '230ms', '--stagger-i': 3 } as React.CSSProperties}
              onClick={onOpenMessages}
              className={`glass-card glint-card rounded-[22px] p-4 space-y-2.5 cursor-pointer ${
                revealed ? 'reveal-card' : ''
              } ${focusMode ? 'opacity-40' : 'opacity-100'}`}
            >
              <div className="flex items-center justify-between">
                <h3 className="text-[14px] font-semibold text-ink">Messages Summary</h3>
                <span className="text-[11px] text-ink-muted hover:text-ink flex items-center gap-1">
                  View all <MoreHorizontal className="w-3.5 h-3.5" />
                </span>
              </div>

              <div className="space-y-2">
                {filteredMessages.slice(0, 3).map((msg) => (
                  <div
                    key={msg.id}
                    className="flex items-center justify-between gap-2.5 rounded-xl bg-white/65 hover:bg-white/90 border border-white px-2.5 py-2"
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      <div className="w-7 h-7 rounded-full bg-obsidian text-white text-[11px] font-semibold flex items-center justify-center shrink-0">
                        {msg.sender.charAt(0)}
                      </div>
                      <div className="min-w-0">
                        <div className="text-xs font-semibold text-ink truncate">{msg.sender}</div>
                        <div className="text-[11px] text-ink-muted truncate">{msg.topic}</div>
                      </div>
                    </div>
                    {msg.unreadCount > 0 && (
                      <span className="w-5 h-5 rounded-full bg-obsidian text-white text-[10px] font-semibold flex items-center justify-center shrink-0">
                        {msg.unreadCount}
                      </span>
                    )}
                  </div>
                ))}
              </div>
            </section>
          </div>

          {/* CENTER COLUMN: Meeting Reminders + Important Tasks */}
          <div className="md:col-span-4 flex flex-col gap-3">
            {/* Meeting Reminders */}
            <section
              style={{ '--reveal-delay': '170ms', '--stagger-i': 2 } as React.CSSProperties}
              className={`glass-card glint-card rounded-[22px] p-4 space-y-3 ${
                revealed ? 'reveal-card' : ''
              } ${focusMode ? 'opacity-50' : 'opacity-100'}`}
            >
              <div className="flex items-center justify-between">
                <h3 className="text-[14px] font-semibold text-ink flex items-center gap-2">
                  <Calendar className="w-4 h-4 text-ink-muted" />
                  Meeting Reminders
                </h3>
                <MoreHorizontal className="w-4 h-4 text-ink-subtle" />
              </div>

              <div className="divide-y divide-black/[0.06]">
                {meetings.map((mtg) => (
                  <div
                    key={mtg.id}
                    className="py-2.5 first:pt-0 last:pb-0 space-y-1.5"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div>
                        <div className="text-xs font-bold font-mono text-ink">{mtg.time}</div>
                        <div className="text-xs text-ink-muted mt-0.5">
                          <span className="font-medium text-ink">{mtg.title}</span> ·{' '}
                          <span className={mtg.isUrgent ? 'text-amber-700 font-semibold' : ''}>
                            {mtg.startsIn}
                          </span>
                        </div>
                      </div>
                      <span className="text-[10px] px-2.5 py-1 rounded-full bg-white/80 border border-white text-ink-muted shrink-0">
                        {mtg.participants}
                      </span>
                    </div>
                    {mtg.isUrgent && (
                      <div className="h-1 w-full rounded-full bg-black/[0.06] overflow-hidden">
                        <div className="h-full w-3/4 rounded-full bg-gradient-to-r from-amber-500 to-orange-400" />
                      </div>
                    )}
                  </div>
                ))}
              </div>
            </section>

            {/* Important Tasks */}
            <section
              style={{ '--reveal-delay': '280ms' } as React.CSSProperties}
              className={`glass-card rounded-[22px] overflow-hidden flex-1 flex flex-col ${
                revealed ? 'reveal-card' : ''
              }`}
            >
              <div className="obsidian-card rounded-t-[22px] px-4 py-3 space-y-2">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 whitespace-nowrap">
                    <span className="text-[13px] font-semibold text-white">Important Tasks</span>
                    <span className="text-xs font-mono text-white/65 inline-flex items-center gap-1">
                      · <OdometerNumber value={pendingTaskCount} />
                    </span>
                  </div>
                  <span className="text-[10px] font-mono text-sky-300 whitespace-nowrap shrink-0">
                    <OdometerNumber value={taskCompletionPercent} suffix="% done" />
                  </span>
                </div>
                <SegmentedMeter percent={taskCompletionPercent} segments={14} tone="emerald" />
              </div>

              <div className="p-4 flex-1 flex flex-col justify-between gap-3">
                <div className="grid grid-cols-1 sm:grid-cols-12 gap-3 items-stretch">
                  <div className="sm:col-span-8 space-y-2">
                    {filteredTasks.map((task) => (
                      <button
                        key={task.id}
                        type="button"
                        onClick={() => onToggleTask(task.id)}
                        className="w-full flex items-center gap-2.5 text-left px-2.5 py-1.5 rounded-xl hover:bg-white/75 group"
                      >
                        <span
                          className={`w-4 h-4 rounded-full border flex items-center justify-center shrink-0 ${
                            task.completed
                              ? 'bg-obsidian border-obsidian text-white'
                              : 'border-black/25 group-hover:border-obsidian'
                          }`}
                        >
                          {task.completed && <Check className="w-2.5 h-2.5" />}
                        </span>
                        <span
                          className={`text-xs truncate ${
                            task.completed ? 'line-through text-ink-subtle' : 'text-ink font-medium'
                          }`}
                        >
                          {task.title}
                        </span>
                      </button>
                    ))}
                  </div>

                  {/* Dashed Squircle + Add Task */}
                  <div className="sm:col-span-4 flex">
                    {!addingTask ? (
                      <button
                        type="button"
                        onClick={() => setAddingTask(true)}
                        className="w-full min-h-[82px] rounded-2xl border border-dashed border-black/20 hover:border-obsidian/50 hover:bg-white/55 flex flex-col items-center justify-center gap-1 text-ink-muted hover:text-ink p-2"
                      >
                        <Plus className="w-4 h-4" />
                        <span className="text-[11px] font-medium">Add Task</span>
                      </button>
                    ) : (
                      <form onSubmit={handleTaskSubmit} className="w-full flex flex-col justify-between gap-1.5">
                        <input
                          type="text"
                          autoFocus
                          value={newTaskText}
                          onChange={(e) => setNewTaskText(e.target.value)}
                          placeholder="Task name..."
                          className="w-full rounded-xl bg-white/90 border border-black/15 px-2.5 py-1.5 text-xs text-ink focus:outline-none focus:border-obsidian"
                        />
                        <div className="flex items-center gap-1">
                          <button
                            type="submit"
                            className="flex-1 py-1 rounded-full bg-obsidian text-white text-[10px] font-semibold"
                          >
                            Add
                          </button>
                          <button
                            type="button"
                            onClick={() => setAddingTask(false)}
                            className="px-2 py-1 rounded-full bg-black/5 text-ink-muted text-[10px]"
                          >
                            Cancel
                          </button>
                        </div>
                      </form>
                    )}
                  </div>
                </div>
              </div>
            </section>
          </div>

          {/* RIGHT COLUMN: Voice Access (Light Frosted Glass in Light Mode / Warm Obsidian in Dark Mode) + Quick Context */}
          <div className="md:col-span-4 flex flex-col gap-3">
            <section
              style={{ '--reveal-delay': '210ms' } as React.CSSProperties}
              className={`glass-card glint-card rounded-[22px] p-4 flex flex-col justify-between min-h-[194px] overflow-hidden ${
                revealed ? 'reveal-card' : ''
              } ${focusMode ? 'opacity-50' : 'opacity-100'}`}
            >
              <div className="flex items-center justify-between">
                <span className="text-[14px] font-semibold text-ink">Voice Access</span>
                <button
                  onClick={onOpenVoiceStudio}
                  title="Open Full Voice Studio"
                  className="text-[11px] text-ink-muted hover:text-ink flex items-center gap-1"
                >
                  Studio <MoreHorizontal className="w-3.5 h-3.5" />
                </button>
              </div>

              <div className="flex flex-col items-center justify-center py-2">
                <LiquidAcousticRibbon
                  size="studio"
                  variant={theme === 'dark' ? 'warm-night' : 'light'}
                  active={isVoiceListening}
                  intensity={isVoiceListening ? 0.85 : 0.25}
                />
                <p className="text-xs mt-1 text-center font-medium text-ink-muted">
                  {isVoiceListening
                    ? 'Listening... summarize morning mails'
                    : 'Voice paused · Tap mic to speak'}
                </p>
              </div>

              <div className="flex items-center justify-center gap-3 pt-1">
                <button
                  onClick={() => setIsVoiceListening((p) => !p)}
                  className={`w-9 h-9 rounded-full flex items-center justify-center border transition-colors ${
                    isVoiceListening
                      ? 'bg-sky-600 border-sky-500 text-white shadow-sm'
                      : 'bg-obsidian border-transparent text-white hover:bg-obsidian/90'
                  }`}
                  title={isVoiceListening ? 'Listening Active' : 'Start Voice'}
                >
                  <Mic className="w-4 h-4" />
                </button>
                <button
                  onClick={() => setIsVoiceListening(false)}
                  className="w-9 h-9 rounded-full bg-white hover:bg-black/[0.04] border border-black/10 text-ink flex items-center justify-center"
                  title="Stop Voice Capture"
                >
                  <Square className="w-3.5 h-3.5 fill-current" />
                </button>
              </div>
            </section>

            {/* Quick Context Outlined Pill Card */}
            <section
              style={{ '--reveal-delay': '320ms', '--stagger-i': 5 } as React.CSSProperties}
              className={`glass-card glint-card rounded-[22px] p-4 space-y-3 ${
                revealed ? 'reveal-card' : ''
              } ${focusMode ? 'opacity-40' : 'opacity-100'}`}
            >
              <div className="flex items-center justify-between">
                <h3 className="text-[14px] font-semibold text-ink">Quick Context</h3>
                <span className="text-[10px] font-mono text-ink-subtle">Local-First</span>
              </div>

              <div className="flex flex-wrap gap-2">
                {[
                  { label: 'Mail Sync', icon: Mail, onClick: onOpenMessages },
                  { label: 'Calendar', icon: Calendar, onClick: onRefreshSchedule },
                  {
                    label: 'Local Docs',
                    icon: MessageSquare,
                    onClick: () => onOpenFullChat('Check my local documents'),
                  },
                ].map((chip) => {
                  const Icon = chip.icon;
                  return (
                    <button
                      key={chip.label}
                      onClick={chip.onClick}
                      className="px-3.5 py-1.5 rounded-full bg-white/80 hover:bg-white border border-black/10 text-xs font-medium text-ink flex items-center gap-1.5"
                    >
                      <Icon className="w-3 h-3 text-ink-muted" />
                      {chip.label}
                    </button>
                  );
                })}
              </div>
            </section>
          </div>
        </div>
      </div>

      {/* BOTTOM CENTERED MOVABLE CHAT COMPOSER DOCK */}
      <div
        style={{ '--reveal-delay': '360ms' } as React.CSSProperties}
        className={`pt-1 pb-0.5 flex justify-center shrink-0 relative z-30 ${
          revealed ? 'reveal-card' : ''
        }`}
      >
        <form
          ref={chatDockRef as React.RefObject<HTMLFormElement>}
          onPointerDown={handleChatDockPointerDown}
          onSubmit={handleBottomChatSubmit}
          style={{
            transform: `translate3d(${chatDockOffset.x}px, ${chatDockOffset.y}px, 0)`,
            willChange: isChatDockDragging ? 'transform' : undefined,
          }}
          className={`smoked-composer w-full max-w-2xl rounded-full px-3.5 py-2 flex items-center gap-2 touch-none select-none ${
            isChatDockDragging ? 'cursor-grabbing' : 'cursor-grab'
          }`}
          title="Drag bar to move anywhere on screen"
        >
          <span
            className="text-white/40 hover:text-white/75 flex items-center justify-center shrink-0 pl-0.5"
            aria-hidden="true"
          >
            <GripVertical className="w-4 h-4" />
          </span>

          <input
            type="text"
            value={chatInput}
            onChange={(e) => setChatInput(e.target.value)}
            placeholder="Ask NexusBlob anything..."
            className="flex-1 bg-transparent text-xs text-white placeholder-white/55 focus:outline-none px-1"
          />

          <button
            type="button"
            onClick={() => onOpenFullChat(chatInput.trim() || undefined)}
            className="px-3 py-1 rounded-full bg-white/12 hover:bg-white/20 border border-white/15 text-[11px] font-medium text-white/90 shrink-0"
          >
            Open Full Chat
          </button>

          <button
            type="button"
            onClick={() => onOpenFullChat()}
            title="Attach file or context"
            className="w-7 h-7 rounded-full hover:bg-white/10 text-white/70 hover:text-white flex items-center justify-center shrink-0"
          >
            <Paperclip className="w-3.5 h-3.5" />
          </button>

          <button
            type="submit"
            title="Send to NexusBlob Chat"
            className="w-8 h-8 rounded-full bg-white text-obsidian flex items-center justify-center hover:bg-white/90 shrink-0"
          >
            <ArrowUp className="w-4 h-4" />
          </button>
        </form>
      </div>
    </div>
  );
};
