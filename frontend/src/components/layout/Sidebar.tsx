import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  AudioLines,
  Bookmark,
  FileText,
  History,
  LayoutDashboard,
  MessageSquare,
  PanelLeftClose,
  PanelLeftOpen,
  Plus,
  Search,
  Settings,
  Trash2,
  X
} from 'lucide-react';
import {
  ConversationSearchHit,
  ConversationSummary,
  NavigationTab
} from '../../types';
import { api } from '../../services/api';

interface SidebarProps {
  activeTab: NavigationTab;
  onSelectTab: (tab: NavigationTab) => void;
  isCollapsed: boolean;
  onToggleCollapse: () => void;
  onNewChat: () => void;
  conversations: ConversationSummary[];
  activeConversationId: string | null;
  onSelectConversation: (conversationId: string) => void;
  onDeleteConversation: (conversationId: string) => void;
}

function isVoiceConversation(conv: ConversationSummary): boolean {
  return conv.title.trim().toLowerCase() === 'voice studio';
}

function classifyDateBucket(isoOrSqliteDate: string): 'Today' | 'Previous 7 Days' | 'Older' {
  if (!isoOrSqliteDate) return 'Today';
  const normalized = isoOrSqliteDate.includes('T')
    ? isoOrSqliteDate
    : isoOrSqliteDate.replace(' ', 'T') + 'Z';
  const parsed = new Date(normalized);
  if (Number.isNaN(parsed.getTime())) return 'Today';

  const now = new Date();
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const diffDays = (startOfToday - parsed.getTime()) / (1000 * 60 * 60 * 24);
  if (diffDays <= 0) return 'Today';
  if (diffDays <= 7) return 'Previous 7 Days';
  return 'Older';
}

export const Sidebar: React.FC<SidebarProps> = ({
  activeTab,
  onSelectTab,
  isCollapsed,
  onToggleCollapse,
  onNewChat,
  conversations,
  activeConversationId,
  onSelectConversation,
  onDeleteConversation,
}) => {
  const [searchQuery, setSearchQuery] = useState('');
  const [searchHits, setSearchHits] = useState<ConversationSearchHit[] | null>(null);
  const [isSearching, setIsSearching] = useState(false);
  const [showAllHistory, setShowAllHistory] = useState(false);
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (isCollapsed) onToggleCollapse();
        setTimeout(() => searchInputRef.current?.focus(), 40);
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isCollapsed, onToggleCollapse]);

  useEffect(() => {
    const trimmed = searchQuery.trim();
    if (!trimmed) {
      setSearchHits(null);
      setIsSearching(false);
      return;
    }

    let cancelled = false;
    setIsSearching(true);
    const timer = setTimeout(async () => {
      try {
        const hits = await api.conversations.search(trimmed, 25);
        if (!cancelled) setSearchHits(hits);
      } catch (_) {
        if (!cancelled) setSearchHits([]);
      } finally {
        if (!cancelled) setIsSearching(false);
      }
    }, 160);

    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [searchQuery]);

  // Separate Chat history from Voice Studio history cleanly.
  const isVoiceView = activeTab === 'voice';
  const filteredByMode = useMemo(
    () =>
      conversations.filter((c) =>
        isVoiceView ? isVoiceConversation(c) : !isVoiceConversation(c)
      ),
    [conversations, isVoiceView]
  );

  const savedThreads = useMemo(() => filteredByMode.slice(0, 3), [filteredByMode]);

  const groupedConversations = useMemo(() => {
    const buckets: Record<'Today' | 'Previous 7 Days' | 'Older', ConversationSummary[]> = {
      Today: [],
      'Previous 7 Days': [],
      Older: [],
    };
    for (const c of filteredByMode) {
      buckets[classifyDateBucket(c.updated_at)].push(c);
    }
    return buckets;
  }, [filteredByMode]);

  return (
    <aside
      aria-label="Workspace Navigation and Saved Conversations"
      className={`h-full shrink-0 vision-glass rounded-3xl p-3.5 flex flex-col gap-3 transition-all duration-200 select-none ${
        isCollapsed ? 'w-[60px]' : 'w-64'
      }`}
    >
      {/* Top Row: New Chat Pill + Collapse */}
      <div className="flex items-center gap-1.5 shrink-0">
        {!isCollapsed && (
          <button
            type="button"
            onClick={onNewChat}
            className="flex-1 py-2 px-3 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold flex items-center justify-center gap-1.5 hover:opacity-90 transition-opacity shadow-sm"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>New Chat</span>
          </button>
        )}

        <button
          type="button"
          onClick={onToggleCollapse}
          className={`p-2 rounded-full text-spatial-muted hover:text-spatial-ink hover:bg-[var(--spatial-soft)] transition-colors ${
            isCollapsed ? 'mx-auto' : ''
          }`}
          title={isCollapsed ? 'Expand sidebar' : 'Collapse sidebar'}
        >
          {isCollapsed ? <PanelLeftOpen className="w-4 h-4" /> : <PanelLeftClose className="w-4 h-4" />}
        </button>
      </div>

      {isCollapsed && (
        <button
          type="button"
          onClick={onNewChat}
          className="mx-auto w-9 h-9 rounded-full bg-spatial-ink text-spatial-inv flex items-center justify-center hover:opacity-90"
          title="New Chat"
        >
          <Plus className="w-4 h-4" />
        </button>
      )}

      {/* Primary Navigation Moved to Top (Projects & Research removed) */}
      <div className="pb-2.5 border-b border-[var(--spatial-border)] flex flex-col gap-1 shrink-0">
        {([
          { id: 'today', label: 'Today Overview', icon: LayoutDashboard },
          { id: 'chat', label: 'Chat & Revisions', icon: MessageSquare },
          { id: 'voice', label: 'Voice Studio', icon: AudioLines },
          { id: 'actions', label: 'Actions & Routines', icon: History },
          { id: 'settings', label: 'Settings', icon: Settings },
        ] as const).map((item) => {
          const Icon = item.icon;
          const active = activeTab === item.id;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelectTab(item.id)}
              title={item.label}
              className={`w-full px-2.5 py-1.5 rounded-xl text-xs flex items-center gap-2 transition-colors ${
                isCollapsed ? 'justify-center px-0' : ''
              } ${
                active
                  ? 'bg-spatial-ink text-spatial-inv font-medium'
                  : 'text-spatial-muted hover:bg-[var(--spatial-soft)] hover:text-spatial-ink'
              }`}
            >
              <Icon className="w-3.5 h-3.5 shrink-0" />
              {!isCollapsed && <span className="truncate">{item.label}</span>}
            </button>
          );
        })}
      </div>

      {/* Search Chats Input (SQLite FTS5) */}
      {!isCollapsed && (
        <div className="relative flex items-center shrink-0">
          <Search className="w-3.5 h-3.5 text-spatial-muted absolute left-3 pointer-events-none" />
          <input
            ref={searchInputRef}
            type="search"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder={isVoiceView ? 'Search voice history...' : 'Search chats...'}
            aria-label="Search chats"
            className="w-full pl-8 pr-7 py-1.5 rounded-full vision-field text-xs placeholder:text-spatial-muted focus:ring-1 focus:ring-spatial-teal focus:outline-none"
          />
          {searchQuery && (
            <button
              type="button"
              onClick={() => setSearchQuery('')}
              className="absolute right-2.5 text-spatial-muted hover:text-spatial-ink"
              title="Clear search"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          )}
        </div>
      )}

      {/* Separated Saved Conversations Under Navigation */}
      {!isCollapsed && (
        <div className="flex-1 flex flex-col gap-3 overflow-y-auto pr-0.5 min-h-0">
          {searchHits !== null ? (
            <div className="space-y-1">
              <div className="px-2 text-[11px] font-semibold text-spatial-muted uppercase tracking-wider">
                {isSearching ? 'Searching...' : `Search Results (${searchHits.length})`}
              </div>
              {searchHits.length === 0 && !isSearching && (
                <p className="px-2 py-3 text-xs text-spatial-muted">
                  No saved messages match “{searchQuery}”.
                </p>
              )}
              {searchHits.map((hit) => {
                const isActive = activeConversationId === hit.conversation_id && activeTab === 'chat';
                return (
                  <button
                    key={hit.conversation_id}
                    type="button"
                    onClick={() => {
                      onSelectTab('chat');
                      onSelectConversation(hit.conversation_id);
                    }}
                    className={`w-full text-left px-3 py-2 rounded-xl transition-all ${
                      isActive
                        ? 'vision-pill font-medium text-spatial-ink'
                        : 'text-spatial-muted hover:bg-[var(--spatial-soft)] hover:text-spatial-ink'
                    }`}
                  >
                    <div className="flex items-center gap-2">
                      <FileText className="w-3.5 h-3.5 shrink-0 text-spatial-teal" />
                      <span className="text-xs truncate">{hit.title}</span>
                    </div>
                    <p className="text-[11px] text-spatial-muted line-clamp-1 pl-5 mt-0.5">
                      {hit.snippet}
                    </p>
                  </button>
                );
              })}
            </div>
          ) : (
            <>
              <div className="flex items-center justify-between px-2">
                <span className="text-[11px] font-semibold text-spatial-muted uppercase tracking-wider">
                  {isVoiceView ? 'Saved Voice' : 'Saved Chats'}
                </span>
                {filteredByMode.length > savedThreads.length && (
                  <button
                    type="button"
                    onClick={() => setShowAllHistory((v) => !v)}
                    className="text-[10px] font-medium text-spatial-teal hover:underline"
                  >
                    {showAllHistory ? 'Saved Only' : `All (${filteredByMode.length})`}
                  </button>
                )}
              </div>

              {savedThreads.length > 0 && !showAllHistory && (
                <nav aria-label="Saved Conversations" className="flex flex-col gap-1">
                  {savedThreads.map((conv) => {
                    const isActive = activeConversationId === conv.id && activeTab === 'chat';
                    return (
                      <div
                        key={`saved_${conv.id}`}
                        onClick={() => {
                          onSelectTab('chat');
                          onSelectConversation(conv.id);
                        }}
                        className={`group w-full px-3 py-2 rounded-xl text-left text-xs flex items-center justify-between gap-2 cursor-pointer transition-all ${
                          isActive
                            ? 'vision-pill font-medium text-spatial-ink'
                            : 'text-spatial-muted hover:bg-[var(--spatial-soft)] hover:text-spatial-ink'
                        }`}
                      >
                        <div className="flex items-center gap-2 min-w-0 flex-1">
                          <Bookmark className="w-3.5 h-3.5 text-spatial-teal shrink-0" />
                          <span className="truncate">{conv.title}</span>
                        </div>
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            onDeleteConversation(conv.id);
                          }}
                          className="opacity-0 group-hover:opacity-100 p-0.5 text-spatial-muted hover:text-spatial-red transition-opacity"
                          title="Delete conversation"
                        >
                          <Trash2 className="w-3 h-3" />
                        </button>
                      </div>
                    );
                  })}
                </nav>
              )}

              {showAllHistory &&
                (['Today', 'Previous 7 Days', 'Older'] as const).map((bucket) => {
                  const items = groupedConversations[bucket];
                  if (items.length === 0) return null;
                  return (
                    <div key={bucket} className="flex flex-col gap-1">
                      <span className="px-2 text-[10px] font-semibold text-spatial-muted uppercase tracking-wider">
                        {bucket}
                      </span>
                      {items.map((conv) => {
                        const isActive = activeConversationId === conv.id && activeTab === 'chat';
                        return (
                          <div
                            key={conv.id}
                            onClick={() => {
                              onSelectTab('chat');
                              onSelectConversation(conv.id);
                            }}
                            className={`group flex items-center justify-between px-3 py-2 rounded-xl text-xs cursor-pointer transition-all ${
                              isActive
                                ? 'vision-pill font-medium text-spatial-ink'
                                : 'text-spatial-muted hover:bg-[var(--spatial-soft)] hover:text-spatial-ink'
                            }`}
                          >
                            <span className="truncate flex-1">{conv.title}</span>
                            <button
                              type="button"
                              onClick={(e) => {
                                e.stopPropagation();
                                onDeleteConversation(conv.id);
                              }}
                              className="opacity-0 group-hover:opacity-100 p-0.5 text-spatial-muted hover:text-spatial-red transition-opacity ml-1"
                              title="Delete conversation"
                            >
                              <Trash2 className="w-3 h-3" />
                            </button>
                          </div>
                        );
                      })}
                    </div>
                  );
                })}

              {filteredByMode.length === 0 && (
                <div className="px-2.5 py-3 text-xs text-spatial-muted leading-relaxed">
                  {isVoiceView
                    ? 'No saved Voice Studio sessions yet.'
                    : 'No saved chats yet. They index locally with SQLite FTS5.'}
                </div>
              )}
            </>
          )}
        </div>
      )}
    </aside>
  );
};
