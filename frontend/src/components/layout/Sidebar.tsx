import React from 'react';
import {
  Activity,
  AudioLines,
  CalendarDays,
  ChevronLeft,
  ChevronRight,
  Database,
  FolderKanban,
  Globe,
  Lock,
  Mail,
  MessageSquare,
  Settings,
} from 'lucide-react';
import { NavigationTab } from '../../types';
import { NexusLogo } from '../brand/NexusLogo';

interface SidebarProps {
  activeTab: NavigationTab;
  onSelectTab: (tab: NavigationTab) => void;
  isCollapsed: boolean;
  onToggleCollapse: () => void;
  privateMode: boolean;
  onTogglePrivateMode: () => void;
  focusMode: boolean;
}

const NAV_ITEMS: { id: NavigationTab; label: string; icon: React.ComponentType<{ className?: string }> }[] = [
  { id: 'today', label: 'Today', icon: CalendarDays },
  { id: 'chat', label: 'Chat', icon: MessageSquare },
  { id: 'voice', label: 'Voice', icon: AudioLines },
  { id: 'messages', label: 'Messages', icon: Mail },
  { id: 'projects', label: 'Projects', icon: FolderKanban },
  { id: 'research', label: 'Research', icon: Globe },
  { id: 'actions', label: 'Actions', icon: Activity },
  { id: 'memory', label: 'Memory', icon: Database },
  { id: 'settings', label: 'Settings', icon: Settings },
];

export const Sidebar: React.FC<SidebarProps> = ({
  activeTab,
  onSelectTab,
  isCollapsed,
  onToggleCollapse,
  privateMode,
  onTogglePrivateMode,
  focusMode,
}) => {
  return (
    <aside
      style={{
        width: isCollapsed ? 74 : 232,
        opacity: focusMode ? 0.38 : 1,
      }}
      className="h-full glass-card rounded-[24px] p-3 flex flex-col justify-between shrink-0 select-none electron-no-drag overflow-hidden transition-[width,opacity] duration-300 ease-[cubic-bezier(0.22,1,0.36,1)]"
    >
      {/* Top Brand & Collapse (Logo never shrinks when collapsed) */}
      <div className="space-y-4">
        <div
          className={`flex ${
            isCollapsed
              ? 'flex-col items-center gap-2 pt-1'
              : 'items-center justify-between px-1.5 pt-0.5'
          }`}
        >
          <div className="flex items-center gap-2.5 shrink-0">
            <NexusLogo size={24} variant="obsidian" className="shrink-0" />
            {!isCollapsed && (
              <span className="text-[15px] font-bold tracking-tight text-ink whitespace-nowrap">
                Nexus<span className="text-sky-500">Blob</span>
              </span>
            )}
          </div>
          <button
            onClick={onToggleCollapse}
            title={isCollapsed ? 'Expand Sidebar' : 'Collapse Sidebar'}
            className="w-6 h-6 rounded-full hover:bg-black/5 text-ink-muted hover:text-ink flex items-center justify-center transition-colors shrink-0"
          >
            {isCollapsed ? <ChevronRight className="w-3.5 h-3.5" /> : <ChevronLeft className="w-3.5 h-3.5" />}
          </button>
        </div>

        {/* Navigation Links */}
        <nav className="space-y-1">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const isActive =
              activeTab === item.id || (item.id === 'projects' && activeTab === 'discovery');

            return (
              <button
                key={item.id}
                onClick={() => onSelectTab(item.id)}
                title={isCollapsed ? item.label : undefined}
                className={`relative w-full flex items-center ${
                  isCollapsed ? 'justify-center px-0' : 'gap-3 px-3.5'
                } py-2.5 rounded-full text-[13px] font-medium ${
                  isActive
                    ? 'bg-obsidian text-white shadow-md'
                    : 'text-ink-muted hover:text-ink hover:bg-black/[0.035]'
                }`}
              >
                <Icon className="w-4 h-4 relative z-10 shrink-0" />
                {!isCollapsed && <span className="relative z-10 truncate">{item.label}</span>}
              </button>
            );
          })}
        </nav>
      </div>

      {/* Bottom Private Mode & Profile Pill */}
      <div className="space-y-2.5 pt-3 border-t border-black/[0.06]">
        <button
          onClick={onTogglePrivateMode}
          title="Private / Just Listen Mode (pauses memory saving & screen capture)"
          className={`w-full flex items-center ${
            isCollapsed ? 'justify-center px-0' : 'justify-between px-3'
          } py-2 rounded-full transition-colors ${
            privateMode
              ? 'bg-obsidian text-white'
              : 'bg-black/[0.035] hover:bg-black/[0.06] text-ink-muted'
          }`}
        >
          <span className="flex items-center gap-2 text-xs font-medium">
            <Lock className="w-3.5 h-3.5 shrink-0" />
            {!isCollapsed && <span>Private Mode</span>}
          </span>
          {!isCollapsed && (
            <span
              className={`w-7 h-4 rounded-full p-0.5 transition-colors flex items-center ${
                privateMode ? 'bg-icy justify-end' : 'bg-black/15 justify-start'
              }`}
            >
              <span className="w-3 h-3 rounded-full bg-white shadow-sm block" />
            </span>
          )}
        </button>

        <div
          className={`flex items-center ${
            isCollapsed ? 'justify-center p-1.5' : 'justify-between px-2.5 py-2'
          } rounded-full bg-white/80 border border-white shadow-sm`}
        >
          <div className="flex items-center gap-2.5 min-w-0">
            <div className="w-7 h-7 rounded-full bg-obsidian text-white text-xs font-semibold flex items-center justify-center shrink-0">
              K
            </div>
            {!isCollapsed && (
              <div className="min-w-0">
                <div className="text-xs font-semibold text-ink truncate">Kaushal</div>
                <div className="text-[10px] text-ink-subtle truncate">Personal JARVIS</div>
              </div>
            )}
          </div>
        </div>
      </div>
    </aside>
  );
};
