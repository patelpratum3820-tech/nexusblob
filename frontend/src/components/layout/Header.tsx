import React, { useState } from 'react';
import { Bell, Maximize2, Minimize2, Minus, Moon, Search, Square, Sun, Target, X } from 'lucide-react';
import { ResourceMetrics } from '../../types';
import { OdometerNumber } from '../ui/MotionPrimitives';

interface HeaderProps {
  greeting: string;
  searchQuery: string;
  onSearchChange: (val: string) => void;
  metrics: ResourceMetrics;
  activeModel: string;
  focusMode: boolean;
  onToggleFocusMode: () => void;
  theme?: 'light' | 'dark';
  onToggleTheme?: () => void;
  onMinimizeToIsland: () => void;
  onMinimizeWindow: () => void;
  onExitRequest: () => void;
  unreadNotificationsCount: number;
}

export const Header: React.FC<HeaderProps> = ({
  greeting,
  searchQuery,
  onSearchChange,
  metrics,
  activeModel,
  focusMode,
  onToggleFocusMode,
  theme = 'light',
  onToggleTheme,
  onMinimizeToIsland,
  onMinimizeWindow,
  onExitRequest,
  unreadNotificationsCount,
}) => {
  const [showNotifs, setShowNotifs] = useState(false);
  const [isMaximized, setIsMaximized] = useState(false);

  const shortModel = activeModel.includes('gemma3') ? 'Gemma 3' : activeModel;

  return (
    <header className="min-h-[48px] flex items-center justify-between gap-2 px-1 shrink-0 select-none electron-drag">
      {/* Left Greeting (2xl+ so 1280px expanded sidebar never clips window controls) */}
      <div className="min-w-0 hidden 2xl:flex items-center gap-2 electron-no-drag shrink-0">
        <h1 className="text-[20px] font-semibold tracking-tight text-ink whitespace-nowrap">
          {greeting}
        </h1>
      </div>

      {/* Center Search Capsule */}
      <div className="flex-1 min-w-[110px] max-w-xs sm:max-w-sm electron-no-drag">
        <div className="glass-pill-light rounded-full p-1 pr-2.5 flex items-center gap-2 focus-within:ring-2 focus-within:ring-obsidian/15 transition-all">
          <div className="w-6 h-6 rounded-full bg-obsidian text-white flex items-center justify-center shrink-0">
            <Search className="w-3 h-3" />
          </div>
          <input
            type="text"
            value={searchQuery}
            onChange={(e) => onSearchChange(e.target.value)}
            placeholder="Search mails, tasks..."
            className="flex-1 min-w-0 bg-transparent text-xs text-ink placeholder-ink-subtle focus:outline-none"
          />
          {searchQuery ? (
            <button
              onClick={() => onSearchChange('')}
              className="text-[10px] text-ink-muted hover:text-ink px-1 shrink-0"
            >
              Clear
            </button>
          ) : (
            <span className="text-[10px] font-mono text-ink-subtle hidden md:inline shrink-0">
              Ctrl+K
            </span>
          )}
        </div>
      </div>

      {/* Right Single Telemetry Pill + Focus + Notifications + Window Controls */}
      <div className="flex items-center gap-1.5 shrink-0 electron-no-drag">
        {/* Single Clean Telemetry Pill (Zero Duplication Across Screen) */}
        <div
          className="glass-pill-light rounded-full px-2.5 py-1 flex items-center gap-1.5 text-[11px] font-mono text-ink shrink-0"
          title={`RAM Used: ${metrics.ram_used_gb} / ${metrics.ram_total_gb} GB`}
        >
          <span
            className={`w-1.5 h-1.5 rounded-full shrink-0 ${
              metrics.status === 'critical'
                ? 'bg-red-500'
                : metrics.status === 'constrained'
                ? 'bg-amber-500'
                : 'bg-emerald-600'
            }`}
          />
          <span className="font-medium hidden sm:inline">{shortModel}</span>
          <span className="text-ink-subtle hidden sm:inline">·</span>
          <OdometerNumber value={Math.round(metrics.cpu_percent)} suffix="%" />
          <span className="text-ink-subtle">·</span>
          <OdometerNumber value={Math.round(metrics.ram_available_gb)} suffix="GB" />
        </div>

        {/* Theme Switch (Light Pearl vs Smoked Midnight Dark) */}
        {onToggleTheme && (
          <button
            onClick={onToggleTheme}
            title={theme === 'dark' ? 'Switch to Light Glass Mode' : 'Switch to Smoked Midnight Dark Mode'}
            className="w-7 h-7 rounded-full glass-pill-light text-ink-muted hover:text-ink flex items-center justify-center shrink-0 transition-colors"
          >
            {theme === 'dark' ? <Sun className="w-3.5 h-3.5 text-amber-400" /> : <Moon className="w-3.5 h-3.5" />}
          </button>
        )}

        {/* Focus Mode Toggle */}
        <button
          onClick={onToggleFocusMode}
          title={focusMode ? 'Exit Focus Mode' : 'Deep Focus Mode (dims peripheral cards)'}
          className={`w-7 h-7 rounded-full flex items-center justify-center shrink-0 ${
            focusMode
              ? 'bg-obsidian text-white shadow-md'
              : 'glass-pill-light text-ink-muted hover:text-ink'
          }`}
        >
          <Target className="w-3.5 h-3.5" />
        </button>

        {/* Notifications Bell */}
        <div className="relative shrink-0">
          <button
            onClick={() => setShowNotifs((p) => !p)}
            title="Reminders & Alerts"
            className="w-7 h-7 rounded-full glass-pill-light text-ink-muted hover:text-ink flex items-center justify-center relative"
          >
            <Bell className="w-3.5 h-3.5" />
            {unreadNotificationsCount > 0 && (
              <span className="absolute top-1.5 right-1.5 w-1.5 h-1.5 rounded-full bg-amber-500" />
            )}
          </button>

          {showNotifs && (
            <div className="absolute right-0 mt-2 w-72 glass-card rounded-2xl p-3.5 z-50 space-y-2">
              <div className="text-xs font-semibold text-ink">Gentle Reminders</div>
              <div className="text-[11px] text-ink-muted bg-white/70 rounded-xl p-2.5 border border-white">
                Design Review starts in <span className="font-semibold text-ink">25 mins</span> (10:00 AM).
              </div>
              <div className="text-[11px] text-ink-muted bg-white/70 rounded-xl p-2.5 border border-white">
                Elena sent updated API v2 endpoints for your 11:00 block.
              </div>
            </div>
          )}
        </div>

        {/* Mini (Collapse to Always-On Dynamic Island) */}
        <button
          onClick={onMinimizeToIsland}
          title="Collapse Main Window & Keep Always-On Dynamic Island"
          className="px-2.5 py-1 rounded-full glass-pill-light text-[11px] font-medium text-ink hover:bg-white flex items-center gap-1 shrink-0"
        >
          <Minimize2 className="w-3 h-3" />
          <span>Mini</span>
        </button>

        {/* Window Controls (- □ X) */}
        <div className="flex items-center gap-0.5 pl-0.5 shrink-0">
          <button
            onClick={onMinimizeWindow}
            title="Minimize"
            className="w-6 h-6 rounded-full hover:bg-black/[0.06] text-ink-muted hover:text-ink flex items-center justify-center transition-colors"
          >
            <Minus className="w-3 h-3" />
          </button>
          <button
            onClick={() => {
              const nexusAPI = (window as any).nexusAPI;
              if (nexusAPI?.system?.toggleMaximize) {
                nexusAPI.system.toggleMaximize();
              }
              setIsMaximized((p) => !p);
            }}
            title={isMaximized ? 'Restore' : 'Maximize'}
            className="w-6 h-6 rounded-full hover:bg-black/[0.06] text-ink-muted hover:text-ink flex items-center justify-center transition-colors"
          >
            {isMaximized ? <Maximize2 className="w-2.5 h-2.5" /> : <Square className="w-2.5 h-2.5" />}
          </button>
          <button
            onClick={onExitRequest}
            title="Exit NexusBlob"
            className="w-6 h-6 rounded-full hover:bg-red-500/15 text-ink-muted hover:text-red-600 flex items-center justify-center transition-colors"
          >
            <X className="w-3 h-3" />
          </button>
        </div>
      </div>
    </header>
  );
};
