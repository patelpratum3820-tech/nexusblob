import React, { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowUp,
  Camera,
  Check,
  CheckCircle2,
  Clipboard,
  Copy,
  Edit3,
  FileText,
  GitBranch,
  Mic,
  MicOff,
  Paperclip,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  Sparkles,
  Square,
  Trash2,
  Volume2,
  VolumeX,
  X,
  Zap
} from 'lucide-react';
import { api } from '../../services/api';
import { getSlotConfig, readModelSlots } from '../../utils/modelRoles';
import { parseComputerCommand } from '../../utils/computerCommands';
import {
  ChainApprovalCard,
  ChainProposalPayload,
  looksLikeChainCommand,
  proposeChainRecipeFirst,
} from '../actions/ChainApprovalCard';
import { usePushToTalk } from '../../hooks/usePushToTalk';
import { NexusLogo } from '../common/NexusLogo';
import {
  AIModelCatalogItem,
  AIProviderStatus,
  ConversationBranch,
  ConversationDetail,
  ConversationMessage,
  Level2PlanStep,
  Level2Suggestion,
  MemoryCandidateSuggestion,
  Project,
  ScreenContextHandoff,
  ScreenContextMetadata,
} from '../../types';

interface Message {
  id: string;
  role: 'user' | 'assistant' | 'system';
  content: string;
  timestamp: string;
  model?: string;
  provider?: string;
  isMock?: boolean;
  tps?: number;
  wasCancelled?: boolean;
  branchId?: string;
  revisionNumber?: number;
  supersededByBranchId?: string | null;
  status?: 'completed' | 'failed' | 'cancelled' | 'generating' | 'outdated' | 'superseded' | 'deleted';
  contextMeta?: ScreenContextMetadata | null;
  /** In-memory preview thumbnail for the current session only (never persisted to SQLite/localStorage). */
  localPreviewUrl?: string | null;
  localPreviewLabel?: string | null;
  /** Lightweight document metadata (never raw text or bytes). */
  localDocMeta?: {
    name: string;
    kind: string;
    pageCount?: number | null;
    charCount?: number;
  } | null;
  planCard?: {
    planId: string;
    steps: Level2PlanStep[];
    status: 'pending' | 'executed' | 'denied' | 'failed';
    editableQuery: string;
    isEditing: boolean;
  };
  suggestionCard?: {
    suggestion: Level2Suggestion;
    status: 'pending' | 'executed' | 'dismissed';
  };
  memoryCandidates?: (MemoryCandidateSuggestion & { saved?: boolean })[];
  decisionReason?: string;
  unsupportedAppName?: string;
  addedCustomApp?: boolean;
}

interface ConversationWorkspaceProps {
  onStartDiscovery: () => void;
  activeProject: Project | null;
  activeConversationId: string | null;
  onConversationCreated: (conversationId: string) => void;
  onConversationUpdated: () => void;
  providerStatus: AIProviderStatus | null;
  catalog: AIModelCatalogItem[];
  selectedModel: string;
  autoRouting?: boolean;
  confirmedRestrictedModels: Record<string, boolean>;
  pendingConfirmModel: AIModelCatalogItem | null;
  switchError: string | null;
  onDismissSwitchError: () => void;
  onCancelConfirmModel: () => void;
  onConfirmRestrictedModel: () => void;
  isBusy: boolean;
  onBusyChange: (busy: boolean) => void;
  onRefreshMetadata: (allowModelSync?: boolean) => Promise<any>;
  onUpdateModelSync: (modelName: string) => void;
  onActiveRoutedModelChange?: (modelName: string | null) => void;
  externalPrompt?: string | null;
  autoSendExternalPrompt?: boolean;
  onClearExternalPrompt?: () => void;
  attachedScreenContext?: ScreenContextHandoff | null;
  onAttachScreenContext?: (ctx: ScreenContextHandoff | null) => void;
  onClearScreenContext?: () => void;
}

interface ContentSegment {
  type: 'text' | 'code';
  lang?: string;
  body: string;
}

function splitMarkdownSegments(raw: string): ContentSegment[] {
  const segments: ContentSegment[] = [];
  const regex = /```([a-zA-Z0-9_-]*)\n([\s\S]*?)```/g;
  let lastIdx = 0;
  let match: RegExpExecArray | null;

  while ((match = regex.exec(raw)) !== null) {
    if (match.index > lastIdx) {
      segments.push({ type: 'text', body: raw.slice(lastIdx, match.index) });
    }
    segments.push({
      type: 'code',
      lang: (match[1] || 'CODE').toUpperCase(),
      body: match[2].replace(/\n$/, ''),
    });
    lastIdx = regex.lastIndex;
  }

  if (lastIdx < raw.length) {
    segments.push({ type: 'text', body: raw.slice(lastIdx) });
  }
  return segments;
}

function renderInlineMarkdown(text: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const tokenRe = /(\*\*[^*\n]+\*\*|`[^`\n]+`)/g;
  let last = 0;
  let match: RegExpExecArray | null;
  let k = 0;
  while ((match = tokenRe.exec(text)) !== null) {
    if (match.index > last) {
      nodes.push(text.slice(last, match.index));
    }
    const tok = match[0];
    if (tok.startsWith('**') && tok.endsWith('**')) {
      nodes.push(
        <strong key={`b-${k++}`} className="font-semibold text-spatial-ink">
          {tok.slice(2, -2)}
        </strong>
      );
    } else if (tok.startsWith('`') && tok.endsWith('`')) {
      nodes.push(
        <code
          key={`c-${k++}`}
          className="px-1.5 py-0.5 rounded-md bg-black/[0.06] dark:bg-white/[0.1] font-mono text-[12px]"
        >
          {tok.slice(1, -1)}
        </code>
      );
    }
    last = tokenRe.lastIndex;
  }
  if (last < text.length) {
    nodes.push(text.slice(last));
  }
  return nodes;
}

const FormattedMarkdownSegment: React.FC<{ body: string }> = ({ body }) => {
  // Normalize redundant bold inside headings (e.g. "### **Title**" -> "### Title").
  const lines = body.replace(/^(#{1,6})\s+\*\*(.+?)\*\*\s*$/gm, '$1 $2').split('\n');
  return (
    <div className="space-y-1.5">
      {lines.map((line, i) => {
        const trimmed = line.trim();
        if (!trimmed) {
          return <div key={i} className="h-1" />;
        }
        const headingMatch = trimmed.match(/^(#{1,6})\s+(.+)$/);
        if (headingMatch) {
          const level = headingMatch[1].length;
          const cleanTitle = headingMatch[2].replace(/\*\*/g, '').trim();
          const cls =
            level <= 2
              ? 'text-sm font-semibold text-spatial-ink pt-1'
              : 'text-[13px] font-semibold text-spatial-ink pt-0.5';
          return (
            <div key={i} className={cls}>
              {cleanTitle}
            </div>
          );
        }
        const bulletMatch = line.match(/^(\s*)[-*•]\s+(.+)$/);
        if (bulletMatch) {
          return (
            <div key={i} className="flex items-start gap-2 pl-2">
              <span className="text-spatial-muted select-none">•</span>
              <span className="flex-1 min-w-0">{renderInlineMarkdown(bulletMatch[2])}</span>
            </div>
          );
        }
        const numMatch = line.match(/^(\s*)(\d+)\.\s+(.+)$/);
        if (numMatch) {
          return (
            <div key={i} className="flex items-start gap-2 pl-2">
              <span className="text-spatial-muted font-mono text-[12px] shrink-0 select-none">
                {numMatch[2]}.
              </span>
              <span className="flex-1 min-w-0">{renderInlineMarkdown(numMatch[3])}</span>
            </div>
          );
        }
        return (
          <div key={i} className="whitespace-pre-wrap">
            {renderInlineMarkdown(line)}
          </div>
        );
      })}
    </div>
  );
};

const CodeCard: React.FC<{ lang: string; body: string }> = ({ lang, body }) => {
  const [copied, setCopied] = useState(false);

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(body);
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch (_) {}
  };

  return (
    <div className="my-3 rounded-xl overflow-hidden border border-black/15 dark:border-white/10 bg-code-bg shadow-inner">
      <div className="px-4 py-2 bg-code-header border-b border-white/10 flex items-center justify-between text-xs">
        <span className="font-mono text-code-muted">{lang.toLowerCase()}</span>
        <button
          type="button"
          onClick={handleCopy}
          className="flex items-center gap-1.5 text-code-accent font-medium hover:underline transition-opacity"
          title="Copy code"
        >
          {copied ? <Check className="w-3.5 h-3.5 text-spatial-green" /> : <Copy className="w-3.5 h-3.5" />}
          <span>{copied ? 'Copied!' : 'Copy code'}</span>
        </button>
      </div>
      <pre className="p-4 text-[12.5px] leading-relaxed font-mono text-code-ink overflow-x-auto">
        <code>{body}</code>
      </pre>
    </div>
  );
};

export function getDraftStorageKey(conversationId: string | null): string {
  return `nexus_unsent_draft:${conversationId || 'new'}`;
}

export function loadSavedDraft(conversationId: string | null): string {
  try {
    if (typeof localStorage === 'undefined') return '';
    return localStorage.getItem(getDraftStorageKey(conversationId)) || '';
  } catch {
    return '';
  }
}

export function persistDraft(conversationId: string | null, value: string): void {
  try {
    if (typeof localStorage === 'undefined') return;
    const key = getDraftStorageKey(conversationId);
    if (value && value.trim()) {
      localStorage.setItem(key, value);
    } else {
      localStorage.removeItem(key);
    }
  } catch {}
}

export const ConversationWorkspace: React.FC<ConversationWorkspaceProps> = ({
  onStartDiscovery,
  activeProject,
  activeConversationId,
  onConversationCreated,
  onConversationUpdated,
  providerStatus,
  catalog,
  selectedModel,
  autoRouting = false,
  confirmedRestrictedModels,
  pendingConfirmModel,
  switchError,
  onDismissSwitchError,
  onCancelConfirmModel,
  onConfirmRestrictedModel,
  isBusy,
  onBusyChange,
  onRefreshMetadata,
  onUpdateModelSync,
  onActiveRoutedModelChange,
  externalPrompt,
  autoSendExternalPrompt = false,
  onClearExternalPrompt,
  attachedScreenContext = null,
  onAttachScreenContext,
  onClearScreenContext,
}) => {
  const [messages, setMessages] = useState<Message[]>([]);
  const [branches, setBranches] = useState<ConversationBranch[]>([]);
  const [activeBranchId, setActiveBranchId] = useState<string>('main');
  const [editingMsgId, setEditingMsgId] = useState<string | null>(null);
  const [editingDraft, setEditingDraft] = useState('');
  const [screenContextNotice, setScreenContextNotice] = useState<string | null>(null);
  const [input, setInput] = useState(() => loadSavedDraft(activeConversationId));
  const [helperMenuOpen, setHelperMenuOpen] = useState(false);
  const [isGenerating, setIsGenerating] = useState(false);
  const [isStopping, setIsStopping] = useState(false);
  const [copiedMsgId, setCopiedMsgId] = useState<string | null>(null);
  const [speakingMsgId, setSpeakingMsgId] = useState<string | null>(null);
  const [voiceNotice, setVoiceNotice] = useState<string | null>(null);
  const [chainRes, setChainRes] = useState<ChainProposalPayload | null>(null);
  const [chainExec, setChainExec] = useState<any | null>(null);
  const [chainExecuting, setChainExecuting] = useState(false);
  const [attachedImage, setAttachedImage] = useState<{
    name: string;
    mimeType: string;
    dataUrl: string;
    sizeBytes?: number;
  } | null>(null);
  const [attachmentWarning, setAttachmentWarning] = useState<string | null>(null);
  const [attachedDocument, setAttachedDocument] = useState<{
    name: string;
    kind: string;
    text: string;
    charCount: number;
    pageCount?: number | null;
    truncated?: boolean;
  } | null>(null);
  const [extractingDoc, setExtractingDoc] = useState(false);
  const [promptMakerOn, setPromptMakerOn] = useState(false);
  const [enhancingPrompt, setEnhancingPrompt] = useState(false);
  const [promptMakerNote, setPromptMakerNote] = useState<string | null>(null);
  const [screenPickerOpen, setScreenPickerOpen] = useState(false);
  const [screenPickerLoading, setScreenPickerLoading] = useState(false);
  const [screenPickerSources, setScreenPickerSources] = useState<{
    displays: Array<{ id: string; sourceId: string; label: string; thumbnailDataUrl?: string }>;
    windows: Array<{ id: string; name: string; thumbnailDataUrl?: string }>;
  }>({ displays: [], windows: [] });

  const handleApproveChatChain = async () => {
    const steps = chainRes?.chain?.steps;
    if (!chainRes || chainRes.refused || !Array.isArray(steps) || steps.length === 0) return;
    setChainExecuting(true);
    setChainExec(null);
    try {
      const res = await api.universalSkills.runChain(steps);
      setChainExec(res);
    } catch (err: any) {
      setChainExec({
        ok: false,
        verified: false,
        blocked: false,
        detail: err?.message || 'Chain execution failed.',
      });
    } finally {
      setChainExecuting(false);
    }
  };
  const [resourceAlert, setResourceAlert] = useState<{ type: string; text: string } | null>(null);

  const ptt = usePushToTalk({
    onTranscript: (text) => {
      nonActionDraftRef.current = false;
      setVoiceNotice(null);
      setInput((prev) => (prev.trim() ? `${prev.trim()} ${text}` : text));
    },
    onError: (msg) => {
      setVoiceNotice(msg);
    },
  });

  useEffect(() => {
    const off = window.nexusAPI?.companion?.onStateChange?.((payload) => {
      if (payload?.type === 'voice_ptt_trigger') {
        ptt.toggleRecording();
      }
    });
    return () => {
      if (off) off();
    };
  }, [ptt.toggleRecording]);

  const abortControllerRef = useRef<AbortController | null>(null);
  const scrollAnchorRef = useRef<HTMLDivElement | null>(null);
  const helperMenuRef = useRef<HTMLDivElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const isSendingRef = useRef(false);
  // Guardrail: attached files, clipboard text, or external prompts never trigger Level 2 actions
  const nonActionDraftRef = useRef(false);

  // Accept prompt handoffs from Today Overview (auto-send) or Read-Only Folder Helper (draft only)
  useEffect(() => {
    if (externalPrompt && externalPrompt.trim()) {
      const promptToUse = externalPrompt;
      const shouldAutoSend = autoSendExternalPrompt;
      onClearExternalPrompt?.();
      if (shouldAutoSend) {
        nonActionDraftRef.current = false;
        setInput('');
        setTimeout(() => {
          void handleSend(promptToUse, true);
        }, 0);
      } else {
        nonActionDraftRef.current = true;
        setInput(promptToUse);
      }
    }
  }, [externalPrompt, autoSendExternalPrompt, onClearExternalPrompt]);

  useEffect(() => {
    const closeOutside = (e: MouseEvent) => {
      if (helperMenuRef.current && !helperMenuRef.current.contains(e.target as Node)) {
        setHelperMenuOpen(false);
      }
    };
    document.addEventListener('mousedown', closeOutside);
    return () => document.removeEventListener('mousedown', closeOutside);
  }, []);

  const mapBackendMessages = (rawList: ConversationMessage[]): Message[] =>
    (rawList || []).map((m) => ({
      id: String(m.id),
      role: m.role,
      content: m.content,
      timestamp: m.created_at
        ? new Date(m.created_at.includes('T') ? m.created_at : m.created_at.replace(' ', 'T') + 'Z').toLocaleTimeString([], {
            hour: '2-digit',
            minute: '2-digit',
          })
        : '',
      model: m.model_name || undefined,
      provider: m.provider || undefined,
      isMock: m.provider === 'mock',
      tps: m.tokens_per_second || undefined,
      branchId: m.branch_id,
      revisionNumber: m.revision_number,
      supersededByBranchId: m.superseded_by_branch_id ?? null,
      status: m.status,
      contextMeta: m.context_meta ?? null,
      wasCancelled: m.status === 'cancelled',
    }));

  const applyConversationDetail = (detail: ConversationDetail) => {
    setBranches(detail.branches || []);
    setActiveBranchId(detail.active_branch_id || 'main');
    setMessages(mapBackendMessages(detail.messages || []));
  };

  // Load persisted messages whenever user picks a sidebar thread (or clears for New Chat)
  useEffect(() => {
    if (isSendingRef.current) return;

    if (!activeConversationId) {
      setMessages([]);
      setBranches([]);
      setActiveBranchId('main');
      setEditingMsgId(null);
      return;
    }

    let cancelled = false;
    api.conversations
      .get(activeConversationId)
      .then((detail) => {
        if (cancelled) return;
        applyConversationDetail(detail);
      })
      .catch(() => {
        if (!cancelled) {
          setMessages([]);
          setBranches([]);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [activeConversationId]);

  useEffect(() => {
    const draft = loadSavedDraft(activeConversationId);
    if (draft) {
      setInput(draft);
    }
  }, [activeConversationId]);

  useEffect(() => {
    persistDraft(activeConversationId, input);
  }, [activeConversationId, input]);

  useEffect(() => {
    scrollAnchorRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' });
  }, [messages.length, isGenerating]);

  const activeSpec =
    catalog.find((m) => m.name === selectedModel) ||
    catalog.find((m) => m.is_chat_allowed) || {
      name: selectedModel,
      display_name: 'Gemma 3:1B',
      warning_message: null,
    };

  const handleStop = () => {
    if (!isGenerating || isStopping) return;
    setIsStopping(true);
    if (abortControllerRef.current) {
      abortControllerRef.current.abort();
      abortControllerRef.current = null;
    }
  };

  const handleCopyMessage = async (id: string, content: string) => {
    try {
      await navigator.clipboard.writeText(content);
      setCopiedMsgId(id);
      setTimeout(() => setCopiedMsgId((cur) => (cur === id ? null : cur)), 1500);
    } catch (_) {}
  };

  const handleToggleReadAloud = async (id: string, content: string) => {
    setVoiceNotice(null);
    if (speakingMsgId === id) {
      await api.voice.stop().catch(() => {});
      setSpeakingMsgId(null);
      return;
    }
    try {
      setSpeakingMsgId(id);
      const res = await api.voice.speak(content, 'main_chat', true);
      if (!res.started) {
        setSpeakingMsgId(null);
      } else {
        setTimeout(() => {
          setSpeakingMsgId((cur) => (cur === id ? null : cur));
        }, 15000);
      }
    } catch (err) {
      setSpeakingMsgId(null);
      setVoiceNotice(err instanceof Error ? err.message : 'TTS playback unavailable');
    }
  };

  const handlePlanDecision = async (
    msgId: string,
    approved: boolean,
    scope: 'once' | 'session' | 'always' = 'once'
  ) => {
    const targetMsg = messages.find((m) => m.id === msgId);
    const card = targetMsg?.planCard;
    if (!card || card.status !== 'pending') return;

    try {
      const res = await api.actions.executePlan(
        card.planId,
        approved,
        approved ? card.editableQuery : undefined,
        approved ? scope : 'once'
      );
      setMessages((prev) =>
        prev.map((m) =>
          m.id === msgId && m.planCard
            ? {
                ...m,
                content: res.reply || (approved ? 'Done.' : 'Cancelled.'),
                planCard: {
                  ...m.planCard,
                  status: !approved ? 'denied' : res.executed ? 'executed' : 'failed',
                  isEditing: false,
                },
              }
            : m
        )
      );
    } catch (err: any) {
      setMessages((prev) =>
        prev.map((m) =>
          m.id === msgId && m.planCard
            ? {
                ...m,
                content: err.message || 'Could not execute plan.',
                planCard: { ...m.planCard, status: 'failed', isEditing: false },
              }
            : m
        )
      );
    }
  };

  const handleConfirmSuggestion = async (msgId: string) => {
    const targetMsg = messages.find((m) => m.id === msgId);
    const sc = targetMsg?.suggestionCard;
    if (!sc || sc.status !== 'pending') return;

    try {
      const res = await api.actions.confirmSuggestion(sc.suggestion.action, sc.suggestion.target);
      setMessages((prev) =>
        prev.map((m) =>
          m.id === msgId && m.suggestionCard
            ? {
                ...m,
                content: res.reply || 'Done.',
                suggestionCard: { ...m.suggestionCard, status: 'executed' },
              }
            : m
        )
      );
    } catch (err: any) {
      setMessages((prev) =>
        prev.map((m) => (m.id === msgId ? { ...m, content: err.message || 'Action failed.' } : m))
      );
    }
  };

  const isSyntheticOrInvalidHistory = (m: Message) => {
    if (m.status === 'outdated' || m.status === 'superseded' || m.status === 'deleted') {
      return true;
    }
    if (m.status === 'failed' || m.status === 'cancelled' || m.wasCancelled) {
      return true;
    }
    if (m.role !== 'assistant') return false;
    const txt = (m.content || '').trim();
    return txt.startsWith('[Notice:') || txt.startsWith('[Inference error:') || txt === '[Stopped]' || !txt;
  };

  const generateAssistantReplyForPrompt = async (opts: {
    convId: string | null;
    promptText: string;
    priorHistory: Message[];
    userMsg: Message;
    assistantMsgId: string;
    isDirectUserTyped: boolean;
    targetBranchId?: string;
  }) => {
    const { convId, promptText, priorHistory, userMsg, assistantMsgId, isDirectUserTyped, targetBranchId } = opts;
    const isConfirmed = Boolean(confirmedRestrictedModels[selectedModel]);

    // Contextual Screen Vision path when user explicitly attached a confirmed screen capture
    if (attachedScreenContext?.captureId && window.nexusAPI?.companion?.visionStream) {
      setScreenContextNotice(null);
      try {
        const metaCheck = await window.nexusAPI.companion.captureGetMeta?.();
        const meta = metaCheck?.meta;
        const genMatch =
          attachedScreenContext.generationSeq == null ||
          meta?.generationSeq === attachedScreenContext.generationSeq;
        if (!meta || meta.captureId !== attachedScreenContext.captureId || !genMatch || !meta.confirmed) {
          const expiredMsg =
            '[Notice: Attached screen capture expired or was cleared from RAM. Click Retake or Clear Context before sending.]';
          setScreenContextNotice('Attached screen capture is no longer active in RAM.');
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantMsgId ? { ...m, content: expiredMsg, status: 'failed' } : m
            )
          );
          if (convId) {
            try {
              const saved = await api.conversations.appendMessage(convId, {
                role: 'assistant',
                content: expiredMsg,
                status: 'failed',
                branch_id: targetBranchId,
              });
              if (saved?.id) {
                setMessages((prev) => prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m)));
              }
            } catch (_) {}
          }
          return;
        }

        const requestId =
          typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
            ? crypto.randomUUID()
            : `chatvis-${Date.now()}`;
        const visionHistory = priorHistory
          .filter((m) => !isSyntheticOrInvalidHistory(m) && (m.role === 'user' || m.role === 'assistant'))
          .filter((m) => m.contextMeta?.capture_id === attachedScreenContext.captureId)
          .slice(-10)
          .map((m) => ({ role: m.role as 'user' | 'assistant', content: m.content }));

        let streamedText = '';
        const visionSlotModel = readModelSlots().vision.model;
        let streamedModel = visionSlotModel;
        const offStream = window.nexusAPI.companion.onVisionStreamEvent?.((evt) => {
          if (!evt || evt.requestId !== requestId) return;
          if (evt.captureId && evt.captureId !== attachedScreenContext.captureId) return;
          if (
            typeof evt.captureGenerationSeq === 'number' &&
            attachedScreenContext.generationSeq != null &&
            evt.captureGenerationSeq !== attachedScreenContext.generationSeq
          ) {
            return;
          }
          if (evt.event === 'token' && typeof evt.token === 'string') {
            streamedText += evt.token;
            streamedModel = evt.model || streamedModel;
            setMessages((prev) =>
              prev.map((m) =>
                m.id === assistantMsgId
                  ? { ...m, content: streamedText, model: streamedModel, provider: 'ollama', isMock: false }
                  : m
              )
            );
          }
        });

        try {
          const vRes = await window.nexusAPI.companion.visionStream({
            captureId: attachedScreenContext.captureId,
            prompt: promptText,
            requestId,
            modelName: visionSlotModel,
            retentionMode: attachedScreenContext.retentionMode || 'ttl_5m',
            history: visionHistory,
          });
          if (vRes?.ok && String(vRes?.reply || '').trim()) {
            const replyStr = String(vRes.reply);
            const usedModel = vRes.model || streamedModel;
            const usedTps = vRes.usage?.tokens_per_second;
            const ctxMeta: ScreenContextMetadata = {
              capture_id: attachedScreenContext.captureId || undefined,
              generation_seq: attachedScreenContext.generationSeq ?? undefined,
              capture_mode: attachedScreenContext.mode || undefined,
              source_label: attachedScreenContext.sourceLabel,
              captured_at: attachedScreenContext.capturedAt,
              normalized_dimensions: vRes.normalized_dimensions,
              model: usedModel,
            };
            setMessages((prev) =>
              prev.map((m) =>
                m.id === assistantMsgId
                  ? {
                      ...m,
                      content: replyStr,
                      model: usedModel,
                      provider: vRes.provider || 'ollama',
                      isMock: Boolean(vRes.is_mock_response),
                      tps: usedTps,
                      status: 'completed',
                      contextMeta: ctxMeta,
                    }
                  : m
              )
            );
            if (convId) {
              try {
                const saved = await api.conversations.appendMessage(convId, {
                  role: 'assistant',
                  content: replyStr,
                  model_name: usedModel,
                  provider: vRes.provider || 'ollama',
                  tokens_per_second: usedTps,
                  branch_id: targetBranchId,
                  status: 'completed',
                  context_meta: ctxMeta,
                });
                if (saved?.id) {
                  setMessages((prev) =>
                    prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m))
                  );
                }
                onConversationUpdated();
              } catch (_) {}
            }
            // Always keep the composer cleared after Send (preview already moved onto the sent user bubble).
            onClearScreenContext?.();
            return;
          }

          const errContent = `[Notice: ${vRes?.error || 'Vision query failed; capture preserved for retry.'}]`;
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantMsgId ? { ...m, content: errContent, status: 'failed' } : m
            )
          );
          if (convId) {
            try {
              const saved = await api.conversations.appendMessage(convId, {
                role: 'assistant',
                content: errContent,
                status: 'failed',
                branch_id: targetBranchId,
              });
              if (saved?.id) {
                setMessages((prev) => prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m)));
              }
            } catch (_) {}
          }
          return;
        } finally {
          if (offStream) offStream();
        }
      } catch (err: any) {
        const errContent = `[Notice: ${err?.message || 'Screen vision request failed.'}]`;
        setMessages((prev) =>
          prev.map((m) =>
            m.id === assistantMsgId ? { ...m, content: errContent, status: 'failed' } : m
          )
        );
        return;
      }
    }

    // Paperclip image attachment -> send actual image bytes to Vision slot (never persist dataUrl to SQLite).
    if (attachedImage?.dataUrl) {
      const visionModel = readModelSlots().vision.model;
      const reqId = `vis-att-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
      try {
        const vRes = await api.ai.askVisionImage({
          dataUrl: attachedImage.dataUrl,
          prompt: promptText,
          modelName: visionModel,
          requestId: reqId,
        });
        const replyStr = String(vRes?.reply || '').trim();
        if (replyStr) {
          const usedModel = vRes?.model || visionModel;
          const usedTps = vRes?.usage?.tokens_per_second;
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantMsgId
                ? {
                    ...m,
                    content: replyStr,
                    model: usedModel,
                    provider: vRes?.provider || 'ollama',
                    isMock: Boolean(vRes?.is_mock_response),
                    tps: usedTps,
                    status: 'completed',
                  }
                : m
            )
          );
          if (convId) {
            try {
              const saved = await api.conversations.appendMessage(convId, {
                role: 'assistant',
                content: replyStr,
                model_name: usedModel,
                provider: vRes?.provider || 'ollama',
                tokens_per_second: usedTps,
                branch_id: targetBranchId,
                status: 'completed',
              });
              if (saved?.id) {
                setMessages((prev) =>
                  prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m))
                );
              }
              onConversationUpdated();
            } catch (_) {}
          }
          return;
        }
        setMessages((prev) =>
          prev.map((m) =>
            m.id === assistantMsgId
              ? { ...m, content: `[Notice: ${vRes?.error || 'Vision request returned no reply.'}]`, status: 'failed' }
              : m
          )
        );
        return;
      } catch (err: any) {
        setMessages((prev) =>
          prev.map((m) =>
            m.id === assistantMsgId
              ? { ...m, content: `[Notice: ${err?.message || 'Image vision request failed.'}]`, status: 'failed' }
              : m
          )
        );
        return;
      }
    }

    // Unified NexusBlob Orchestrator (Layers 1–3 + Safety Gateway, strictly user-typed only)
    let autoSwitchedModel: string | null = null;
    if (isDirectUserTyped) {
      const looksLikeAction = /\b(open|play|search|watch|listen|launch|go to|click|scroll|type|navigate)\b/i.test(promptText);
      // Fast instant model check + internal 2-AI brief (does not block Ollama for simple web/app actions).
      if (looksLikeAction) {
        try {
          const enhanced = await api.rustAi.enhancePrompt(promptText, selectedModel, false);
          const sel = enhanced.model_selection;
          if (sel.auto_switched && sel.executor_model) {
            autoSwitchedModel = sel.executor_model;
            onUpdateModelSync(sel.executor_model);
            onActiveRoutedModelChange?.(sel.executor_model);
          }
        } catch (_) {}
      }

      // B1 recipe-first chain proposal for app/compound Chat commands (matches One-Box & Voice Studio).
      // Never auto-executes; preserves contains_untrusted_read non-persistence and ESC stop.
      if (looksLikeChainCommand(promptText)) {
        try {
          const normalSlot = getSlotConfig('normal');
      const proposal = await proposeChainRecipeFirst(promptText, normalSlot.model, 'normal');
          if (proposal?.refused || (Array.isArray(proposal?.chain?.steps) && proposal.chain!.steps!.length > 0)) {
            setChainRes(proposal);
            setChainExec(null);
            const replyText = proposal.refused
              ? `Blocked (${proposal.reason_code || 'unsupported'}): ${proposal.chain?.display_summary || 'Action refused by safety guard.'}`
              : `Prepared a ${proposal.chain!.steps!.length}-step chain (${proposal.model || 'recipe-router'}). Review and click Approve & Run Chain below. ESC stops anytime.`;
            setMessages((prev) =>
              prev.map((m) =>
                m.id === assistantMsgId
                  ? {
                      ...m,
                      content: replyText,
                      model: proposal.model || 'recipe-router',
                      provider: 'orchestrator',
                      isMock: false,
                      status: proposal.refused ? 'failed' : 'completed',
                    }
                  : m
              )
            );
            return;
          }
        } catch {
          // Fall through cleanly to legacy orchestrator/chat if recipe planner is unavailable.
        }
      }

      let orchRes: Awaited<ReturnType<typeof api.orchestrator.run>> | null = null;
      let orchErrMsg: string | null = null;
      try {
        orchRes = await api.orchestrator.run(promptText, { inputSource: 'user_typed' });
      } catch (err: any) {
        orchRes = null;
        orchErrMsg = err?.message || 'Action router unreachable';
      }

      // If an action request failed to reach the Rust orchestrator, surface the real error
      // instead of silently falling through to a chat LLM that claims it has no PC control.
      if (!orchRes && orchErrMsg && looksLikeAction && /\b(spotify|spotfy|youtube|youtub|amazon|google|github|reddit|wikipedia)\b/i.test(promptText)) {
        const replyText = `[Notice: Could not run action (${orchErrMsg}). Make sure NexusBlob Rust backend is running.]`;
        setMessages((prev) =>
          prev.map((m) =>
            m.id === assistantMsgId
              ? { ...m, content: replyText, model: 'level2-actions', provider: 'orchestrator', isMock: false, status: 'failed' }
              : m
          )
        );
        return;
      }

      if (orchRes?.handled) {
        if (orchRes.layer === 'desktop_input' && orchRes.computer_command) {
          let replyText = '';
          let status: 'completed' | 'failed' = 'completed';
          try {
            const res = await api.computer.act(orchRes.computer_command);
            const targetDesc = res.target_exe ? ` on ${res.target_exe}` : '';
            replyText = `Done: ${orchRes.steps?.[0]?.target || 'Input executed'}${targetDesc}.`;
          } catch (err: any) {
            status = 'failed';
            replyText = `[Notice: ${err?.message || 'Mouse & keyboard control is disabled. Open Actions & Routines and click Enable Control first.'}]`;
          }
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantMsgId
                ? { ...m, content: replyText, model: 'win32-sendinput', provider: 'computer', isMock: false, status }
                : m
            )
          );
          if (convId) {
            try {
              const saved = await api.conversations.appendMessage(convId, {
                role: 'assistant',
                content: replyText,
                model_name: 'win32-sendinput',
                provider: 'computer',
                branch_id: targetBranchId,
                status,
              });
              if (saved?.id) {
                setMessages((prev) =>
                  prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m))
                );
              }
              onConversationUpdated();
            } catch (_) {}
          }
          return;
        }

        if (orchRes.layer === 'browser_cdp' || orchRes.layer === 'gateway_blocked') {
          const replyText = orchRes.reply || 'Done.';
          const status: 'completed' | 'failed' = orchRes.ok ? 'completed' : 'failed';
          const modelLabel = orchRes.layer === 'browser_cdp' ? 'cdp-browser-agent' : 'safety-gateway';
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantMsgId
                ? { ...m, content: replyText, model: modelLabel, provider: 'orchestrator', isMock: false, status }
                : m
            )
          );
          if (convId) {
            try {
              const saved = await api.conversations.appendMessage(convId, {
                role: 'assistant',
                content: replyText,
                model_name: modelLabel,
                provider: 'orchestrator',
                branch_id: targetBranchId,
                status,
              });
              if (saved?.id) {
                setMessages((prev) =>
                  prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m))
                );
              }
              onConversationUpdated();
            } catch (_) {}
          }
          return;
        }

        if (orchRes.layer === 'fast_router' && orchRes.raw) {
          const routeRes = orchRes.raw;
          const replyText = routeRes.reply || orchRes.reply || 'Done.';
          const webStep = routeRes.steps?.find((s) => s.action === 'open_url');
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantMsgId
                ? {
                    ...m,
                    content: replyText,
                    model: 'level2-actions',
                    provider: 'actions',
                    isMock: false,
                    status: 'completed',
                    planCard:
                      routeRes.mode === 'plan_pending' && routeRes.plan_id && routeRes.steps
                        ? {
                            planId: routeRes.plan_id,
                            steps: routeRes.steps,
                            status: 'pending',
                            editableQuery: webStep?.editable_query || webStep?.target || '',
                            isEditing: false,
                          }
                        : undefined,
                    suggestionCard:
                      routeRes.mode === 'needs_confirmation' && routeRes.suggestion
                        ? { suggestion: routeRes.suggestion, status: 'pending' }
                        : undefined,
                    unsupportedAppName:
                      routeRes.mode === 'unsupported_app' ? routeRes.target || '' : undefined,
                  }
                : m
            )
          );
          if (convId) {
            try {
              const saved = await api.conversations.appendMessage(convId, {
                role: 'assistant',
                content: replyText,
                model_name: 'level2-actions',
                provider: 'actions',
                branch_id: targetBranchId,
                status: 'completed',
              });
              if (saved?.id) {
                setMessages((prev) =>
                  prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m))
                );
              }
              onConversationUpdated();
            } catch (_) {}
          }
          return;
        }
      }

      // Direct fallback for local computer commands if sidecar orchestrator was unreachable
      const computerCmd = !orchRes ? parseComputerCommand(promptText) : null;
      if (computerCmd) {
        let replyText = '';
        let status: 'completed' | 'failed' = 'completed';
        try {
          const res = await api.computer.act(computerCmd.command);
          const targetDesc = res.target_exe ? ` on ${res.target_exe}` : '';
          replyText = `Done: ${computerCmd.label}${targetDesc}.`;
        } catch (err: any) {
          status = 'failed';
          replyText = `[Notice: ${err?.message || 'Mouse & keyboard control is disabled. Open Actions & Routines and click Enable Control first.'}]`;
        }
        setMessages((prev) =>
          prev.map((m) =>
            m.id === assistantMsgId
              ? {
                  ...m,
                  content: replyText,
                  model: 'win32-sendinput',
                  provider: 'computer',
                  isMock: false,
                  status,
                }
              : m
          )
        );
        return;
      }

      try {
        const routeRes = !orchRes ? await api.actions.route(promptText, 'user_typed') : null;
        if (routeRes?.handled) {
          const replyText = routeRes.reply || 'Done.';
          const webStep = routeRes.steps?.find((s) => s.action === 'open_url');
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantMsgId
                ? {
                    ...m,
                    content: replyText,
                    model: 'level2-actions',
                    provider: 'actions',
                    isMock: false,
                    status: 'completed',
                    planCard:
                      routeRes.mode === 'plan_pending' && routeRes.plan_id && routeRes.steps
                        ? {
                            planId: routeRes.plan_id,
                            steps: routeRes.steps,
                            status: 'pending',
                            editableQuery: webStep?.editable_query || webStep?.target || '',
                            isEditing: false,
                          }
                        : undefined,
                    suggestionCard:
                      routeRes.mode === 'needs_confirmation' && routeRes.suggestion
                        ? { suggestion: routeRes.suggestion, status: 'pending' }
                        : undefined,
                    unsupportedAppName:
                      routeRes.mode === 'unsupported_app' ? routeRes.target || '' : undefined,
                  }
                : m
            )
          );
          if (convId) {
            try {
              const saved = await api.conversations.appendMessage(convId, {
                role: 'assistant',
                content: replyText,
                model_name: 'level2-actions',
                provider: 'actions',
                branch_id: targetBranchId,
                status: 'completed',
              });
              if (saved?.id) {
                setMessages((prev) =>
                  prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m))
                );
              }
              onConversationUpdated();
            } catch (_) {}
          }
          return;
        }
      } catch (_) {}

      // Self-Knowledge Router BEFORE chat LLM
      try {
        const selfRes = await api.system.selfQuery(promptText, 'user_typed');
        if (selfRes.handled && selfRes.reply) {
          setMessages((prev) =>
            prev.map((m) =>
              m.id === assistantMsgId
                ? {
                    ...m,
                    content: selfRes.reply || '',
                    model: 'nexus-telemetry',
                    provider: 'system',
                    isMock: false,
                    status: 'completed',
                    decisionReason: `Live NEXUS state (${selfRes.stage || 'stage_a'}: ${selfRes.intent})`,
                  }
                : m
            )
          );
          if (convId) {
            try {
              const saved = await api.conversations.appendMessage(convId, {
                role: 'assistant',
                content: selfRes.reply,
                model_name: 'nexus-telemetry',
                provider: 'system',
                branch_id: targetBranchId,
                status: 'completed',
              });
              if (saved?.id) {
                setMessages((prev) =>
                  prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id) } : m))
                );
              }
              onConversationUpdated();
            } catch (_) {}
          }
          return;
        }
      } catch (_) {}
    }

    const controller = new AbortController();
    abortControllerRef.current = controller;

    const slotsCfg = readModelSlots();
    let effectiveModel = attachedImage
      ? slotsCfg.vision.model
      : (slotsCfg.allow_model_swap && autoSwitchedModel
          ? autoSwitchedModel
          : (slotsCfg.normal.model || selectedModel));
    let effectiveConfirmed = isConfirmed;
    let routeReason: string | undefined;
    try {
      if (slotsCfg.allow_model_swap && autoSwitchedModel) {
        await api.ai.switchModel(autoSwitchedModel).catch(() => {});
      }
      const decision = await api.ai.routeDecision({
        prompt: promptText,
        current_model: effectiveModel,
        auto_routing: slotsCfg.allow_model_swap && autoSwitchedModel ? false : autoRouting,
        active_tab: activeProject ? 'projects' : 'chat',
        has_code_context: !isDirectUserTyped && promptText.includes('[File:'),
      });
      if (!autoSwitchedModel && !attachedImage && slotsCfg.allow_model_swap && decision?.selected_model && (!decision.requires_confirmation || decision.is_task_override)) {
        const isVisionOnly = /\b(moondream|llava)\b/i.test(decision.selected_model);
        if (!isVisionOnly || Boolean(attachedScreenContext)) {
          effectiveModel = decision.selected_model;
          if (decision.is_task_override) {
            effectiveConfirmed = true;
          }
        }
      }
      routeReason = decision?.reason;
      if (decision?.fallback_notification && !decision?.notifications_muted) {
        setResourceAlert({
          type: decision.fallback_reason_type || 'resource',
          text: decision.fallback_notification,
        });
      } else if (!decision?.fallback_notification) {
        setResourceAlert(null);
      }
    } catch (_) {}

    onActiveRoutedModelChange?.(effectiveModel);
    setMessages((prev) =>
      prev.map((m) =>
        m.id === assistantMsgId
          ? {
              ...m,
              model: effectiveModel,
              decisionReason: routeReason,
            }
          : m
      )
    );

    let finalReplyText = '';
    let finalModel = effectiveModel;
    let finalProvider: string | undefined = providerStatus?.active_provider_id;
    let finalTps: number | undefined;
    let finalEvalCount: number | undefined;
    let finalStatus: 'completed' | 'failed' | 'cancelled' = 'completed';

    try {
      const effectiveModelPrompt = attachedDocument?.text
        ? `[Attached ${attachedDocument.kind.toUpperCase()}: "${attachedDocument.name}"${
            attachedDocument.pageCount ? `, ${attachedDocument.pageCount}p` : ''
          }, ${attachedDocument.charCount} chars${
            attachedDocument.truncated ? ', truncated' : ''
          }]\n\n${attachedDocument.text.slice(0, 24000)}\n\n[User request]\n${promptText}`
        : promptText;
      const chatHistory = [
        ...priorHistory
          .filter((m) => !isSyntheticOrInvalidHistory(m))
          .map((m) => ({ role: m.role, content: m.content })),
        { role: userMsg.role, content: effectiveModelPrompt },
      ];

      await api.ai.streamChat(
        chatHistory,
        (chunk) => {
          if (chunk.error) {
            finalStatus = 'failed';
            finalReplyText = finalReplyText ? `${finalReplyText}\n\n[Notice: ${chunk.error}]` : `[Notice: ${chunk.error}]`;
            setMessages((prev) =>
              prev.map((m) => (m.id === assistantMsgId ? { ...m, content: finalReplyText, status: 'failed' } : m))
            );
            return;
          }

          if (chunk.token) {
            finalReplyText += chunk.token;
            finalModel = chunk.model || finalModel;
            finalProvider = chunk.provider || finalProvider;
            setMessages((prev) =>
              prev.map((m) =>
                m.id === assistantMsgId
                  ? {
                      ...m,
                      content: finalReplyText,
                      model: finalModel,
                      provider: finalProvider,
                      isMock: chunk.is_mock ?? chunk.provider === 'mock',
                      decisionReason: routeReason,
                    }
                  : m
              )
            );
          }

          if (chunk.done) {
            finalModel = chunk.model || finalModel;
            finalProvider = chunk.provider || finalProvider;
            finalTps = chunk.tokens_per_second || finalTps;
            finalEvalCount = chunk.eval_count || finalEvalCount;
            if (chunk.truncated) {
              finalReplyText = `${finalReplyText}\n\n[Note: Reached max token limit — ask "continue" if you want more.]`;
            }
            if (chunk.tokens_per_second || chunk.truncated) {
              setMessages((prev) =>
                prev.map((m) =>
                  m.id === assistantMsgId
                    ? {
                        ...m,
                        content: chunk.truncated ? finalReplyText : m.content,
                        tps: chunk.tokens_per_second || m.tps,
                        model: finalModel,
                        provider: finalProvider,
                        isMock: chunk.is_mock ?? chunk.provider === 'mock',
                        decisionReason: routeReason,
                        status: 'completed',
                      }
                    : m
                )
              );
            }
          }
        },
        effectiveModel,
        controller.signal,
        effectiveConfirmed
      );
    } catch (err: any) {
      if (err.name === 'AbortError') {
        finalStatus = 'cancelled';
        finalReplyText = finalReplyText ? `${finalReplyText}\n\n[Stopped]` : '[Stopped]';
        setMessages((prev) =>
          prev.map((m) =>
            m.id === assistantMsgId
              ? { ...m, wasCancelled: true, status: 'cancelled', tps: undefined, content: finalReplyText }
              : m
          )
        );
      } else {
        finalStatus = 'failed';
        finalReplyText = finalReplyText
          ? `${finalReplyText}\n\n[Inference error: ${err.message}]`
          : `[Inference error: ${err.message}]`;
        setMessages((prev) =>
          prev.map((m) =>
            m.id === assistantMsgId
              ? { ...m, status: 'failed', tps: undefined, content: finalReplyText }
              : m
          )
        );
      }
    } finally {
      if (convId && finalReplyText.trim()) {
        try {
          const saved = await api.conversations.appendMessage(convId, {
            role: 'assistant',
            content: finalReplyText,
            model_name: finalModel,
            provider: finalProvider,
            tokens_per_second: finalTps,
            eval_count: finalEvalCount,
            branch_id: targetBranchId,
            status: finalStatus,
          });
          if (saved?.id) {
            setMessages((prev) =>
              prev.map((m) => (m.id === assistantMsgId ? { ...m, id: String(saved.id), status: finalStatus } : m))
            );
          }
          onConversationUpdated();
        } catch (_) {}
      }

      if (isDirectUserTyped && finalStatus === 'completed') {
        try {
          const sug = await api.memory.suggestExtract(promptText);
          if (sug.candidates && sug.candidates.length > 0) {
            setMessages((prev) =>
              prev.map((m) =>
                m.id === assistantMsgId ? { ...m, memoryCandidates: sug.candidates } : m
              )
            );
          }
        } catch (_) {}
      }

      let cat = await onRefreshMetadata(false);
      if (cat?.is_generating) {
        await new Promise((r) => setTimeout(r, 120));
        cat = await onRefreshMetadata(false);
      }
      if (cat?.selected_model) {
        onUpdateModelSync(cat.selected_model);
      }
      abortControllerRef.current = null;
      onActiveRoutedModelChange?.(null);
    }
  };

  const handleSend = async (overridePrompt?: string, forceUserTyped: boolean = false) => {
    const promptText = (overridePrompt ?? input).trim();
    if (!promptText || isBusy || enhancingPrompt) return;
    onDismissSwitchError();

    // Prompt Maker mode (advisory-only): enhance draft in composer via existing /api/rust/ai/enhance-prompt.
    if (promptMakerOn && overridePrompt === undefined) {
      setEnhancingPrompt(true);
      setPromptMakerNote(null);
      try {
        const normalModel = readModelSlots().normal.model;
        const res = await api.rustAi.enhancePrompt(promptText, normalModel, true);
        const improved = String(res?.enhanced_prompt || '').trim();
        if (improved) {
          setInput(improved);
          setPromptMakerOn(false);
          setPromptMakerNote('Enhanced (advisory-only) — review, copy, or press Send.');
        } else {
          setPromptMakerNote('Could not improve prompt; original kept.');
        }
      } catch (err: any) {
        setPromptMakerNote(err?.message || 'Prompt Maker unavailable.');
      } finally {
        setEnhancingPrompt(false);
      }
      return;
    }
    setPromptMakerNote(null);

    const isDirectUserTyped = (overridePrompt === undefined || forceUserTyped) && !nonActionDraftRef.current;
    nonActionDraftRef.current = false;
    persistDraft(activeConversationId, '');

    const sendPreviewUrl = attachedImage?.dataUrl || attachedScreenContext?.previewDataUrl || null;
    const sendPreviewLabel = attachedImage?.name || attachedScreenContext?.sourceLabel || null;
    const sendDocMeta = attachedDocument
      ? {
          name: attachedDocument.name,
          kind: attachedDocument.kind,
          pageCount: attachedDocument.pageCount ?? null,
          charCount: attachedDocument.charCount,
        }
      : null;
    const mergedContextMeta: ScreenContextMetadata | undefined =
      attachedScreenContext?.captureId || sendDocMeta
        ? {
            ...(attachedScreenContext?.captureId
              ? {
                  capture_id: attachedScreenContext.captureId,
                  generation_seq: attachedScreenContext.generationSeq ?? undefined,
                  capture_mode: attachedScreenContext.mode ?? undefined,
                  source_label: attachedScreenContext.sourceLabel,
                  captured_at: attachedScreenContext.capturedAt,
                }
              : {}),
            ...(sendDocMeta
              ? {
                  attachment_name: sendDocMeta.name,
                  attachment_kind: sendDocMeta.kind,
                  page_count: sendDocMeta.pageCount,
                  char_count: sendDocMeta.charCount,
                }
              : {}),
          }
        : undefined;
    const userMsg: Message = {
      id: `msg-${Date.now()}`,
      role: 'user',
      content: promptText,
      timestamp: new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
      localPreviewUrl: sendPreviewUrl,
      localPreviewLabel: sendPreviewLabel,
      localDocMeta: sendDocMeta,
      contextMeta: mergedContextMeta,
    };

    const assistantMsgId = `ai-${Date.now()}`;
    const isOfflineMock = Boolean(providerStatus?.is_mock_fallback || providerStatus?.active_provider_id === 'mock');
    const assistantPlaceholder: Message = {
      id: assistantMsgId,
      role: 'assistant',
      content: '',
      timestamp: new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
      model: selectedModel,
      provider: providerStatus?.active_provider_id,
      isMock: isOfflineMock,
      status: 'generating',
    };

    const priorHistory = messages;
    setMessages((prev) => [...prev, userMsg, assistantPlaceholder]);
    if (!overridePrompt) setInput('');
    // Clear attached image/screen/document preview from the composer box immediately so it moves up with the prompt.
    if (attachedImage) setAttachedImage(null);
    if (attachedDocument) setAttachedDocument(null);
    if (attachedScreenContext) onClearScreenContext?.();

    isSendingRef.current = true;
    setIsGenerating(true);
    onBusyChange(true);

    let convId = activeConversationId;
    try {
      if (!convId) {
        const created = await api.conversations.create('New Chat', selectedModel, activeProject?.id);
        convId = created.id;
        onConversationCreated(convId);
      }
      const savedUser = await api.conversations.appendMessage(convId, {
        role: 'user',
        content: promptText,
        model_name: selectedModel,
        branch_id: activeBranchId,
        context_meta: userMsg.contextMeta || undefined,
      });
      if (savedUser?.id) {
        userMsg.id = String(savedUser.id);
        setMessages((prev) =>
          prev.map((m) => (m === userMsg || m.content === promptText && m.role === 'user' && m.id.startsWith('msg-') ? { ...m, id: String(savedUser.id) } : m))
        );
      }
      onConversationUpdated();
    } catch (_) {}

    try {
      await generateAssistantReplyForPrompt({
        convId,
        promptText,
        priorHistory,
        userMsg,
        assistantMsgId,
        isDirectUserTyped,
        targetBranchId: activeBranchId,
      });
    } finally {
      isSendingRef.current = false;
      setIsGenerating(false);
      setIsStopping(false);
      onBusyChange(false);
    }
  };

  const handleSaveEditedMessage = async (msgId: string) => {
    const trimmed = editingDraft.trim();
    if (!trimmed || !activeConversationId || isBusy) return;
    isSendingRef.current = true;
    setIsGenerating(true);
    onBusyChange(true);
    try {
      const res = await api.conversations.editMessage(activeConversationId, msgId, trimmed);
      setEditingMsgId(null);
      setEditingDraft('');
      applyConversationDetail(res.conversation);
      onConversationUpdated();

      const updatedMsgs = mapBackendMessages(res.conversation.messages || []);
      const editedUserMsg = updatedMsgs[updatedMsgs.length - 1];
      if (!editedUserMsg || editedUserMsg.role !== 'user') return;

      const assistantMsgId = `ai-${Date.now()}`;
      setMessages((prev) => [
        ...prev,
        {
          id: assistantMsgId,
          role: 'assistant',
          content: '',
          timestamp: new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
          model: selectedModel,
          provider: providerStatus?.active_provider_id,
          status: 'generating',
        },
      ]);

      await generateAssistantReplyForPrompt({
        convId: activeConversationId,
        promptText: trimmed,
        priorHistory: updatedMsgs.slice(0, -1),
        userMsg: editedUserMsg,
        assistantMsgId,
        isDirectUserTyped: true,
        targetBranchId: res.new_branch_id,
      });
    } catch (_) {
    } finally {
      isSendingRef.current = false;
      setIsGenerating(false);
      setIsStopping(false);
      onBusyChange(false);
    }
  };

  const handleRegenerateMessage = async (msgId: string) => {
    if (!activeConversationId || isBusy) return;
    isSendingRef.current = true;
    setIsGenerating(true);
    onBusyChange(true);
    try {
      const prep = await api.conversations.regenerateMessage(activeConversationId, msgId);
      applyConversationDetail(prep.conversation);
      onConversationUpdated();

      const remaining = mapBackendMessages(prep.conversation.messages || []);
      const lastUser = [...remaining].reverse().find((m) => m.role === 'user');
      if (!lastUser) return;

      const userIdx = remaining.findIndex((m) => m.id === lastUser.id);
      const prior = userIdx >= 0 ? remaining.slice(0, userIdx) : [];
      const assistantMsgId = `ai-${Date.now()}`;
      setMessages((prev) => [
        ...prev,
        {
          id: assistantMsgId,
          role: 'assistant',
          content: '',
          timestamp: new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
          model: selectedModel,
          provider: providerStatus?.active_provider_id,
          status: 'generating',
        },
      ]);

      await generateAssistantReplyForPrompt({
        convId: activeConversationId,
        promptText: lastUser.content,
        priorHistory: prior,
        userMsg: lastUser,
        // Phase 3.1 invariant: Regenerate Response NEVER repeats completed computer actions.
        assistantMsgId,
        isDirectUserTyped: false,
        targetBranchId: prep.active_branch_id,
      });
    } catch (_) {
    } finally {
      isSendingRef.current = false;
      setIsGenerating(false);
      setIsStopping(false);
      onBusyChange(false);
    }
  };

  const handleDeleteMessage = async (msgId: string) => {
    if (!activeConversationId || isBusy) return;
    try {
      const res = await api.conversations.deleteMessage(activeConversationId, msgId);
      applyConversationDetail(res.conversation);
      onConversationUpdated();
    } catch (_) {
      setMessages((prev) => prev.filter((m) => m.id !== msgId));
    }
  };

  const handleSelectBranch = async (branchId: string) => {
    if (!activeConversationId || isBusy || branchId === activeBranchId) return;
    try {
      const detail = await api.conversations.selectBranch(activeConversationId, branchId);
      applyConversationDetail(detail);
      onConversationUpdated();
    } catch (_) {}
  };

  const handleCaptureSelectedSource = async (mode: 'display' | 'window', sourceId: string) => {
    setScreenPickerOpen(false);
    setScreenContextNotice(null);
    if (!window.nexusAPI?.companion?.captureScreen) return;
    try {
      const res = await window.nexusAPI.companion.captureScreen({ mode, sourceId });
      if (!res?.ok || !res.capture) {
        setScreenContextNotice(res?.error || 'Could not capture selected screen/window.');
        return;
      }
      const conf = await window.nexusAPI.companion.captureConfirm?.(res.capture.captureId, 'ttl_5m');
      if (!conf?.ok) {
        setScreenContextNotice(conf?.error || 'Could not confirm capture.');
        return;
      }
      onAttachScreenContext?.({
        captureId: res.capture.captureId,
        generationSeq: conf.generationSeq ?? res.capture.generationSeq ?? null,
        mode: res.capture.mode,
        sourceLabel: res.capture.sourceLabel,
        width: res.capture.width,
        height: res.capture.height,
        scaleFactor: res.capture.scaleFactor,
        confirmed: true,
        capturedAt: res.capture.createdAt,
        retentionMode: conf.retentionMode || 'ttl_5m',
        expiresAt: conf.expiresAt ?? res.capture.expiresAt ?? null,
        stale: false,
        warningText: null,
        previewDataUrl: (res.capture as any).previewDataUrl || null,
      });
    } catch (err: any) {
      setScreenContextNotice(err?.message || 'Screen capture failed.');
    }
  };

  const handleAttachScreenFromChat = async () => {
    setHelperMenuOpen(false);
    if (!window.nexusAPI?.companion?.captureListSources) return;
    setScreenContextNotice(null);
    setScreenPickerOpen(true);
    setScreenPickerLoading(true);
    try {
      const sources = await window.nexusAPI.companion.captureListSources();
      setScreenPickerSources({
        displays: Array.isArray(sources?.displays) ? sources.displays : [],
        windows: Array.isArray(sources?.windows) ? sources.windows : [],
      });
    } catch (err: any) {
      setScreenContextNotice(err?.message || 'Could not list screens and windows.');
      setScreenPickerOpen(false);
    } finally {
      setScreenPickerLoading(false);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      void handleSend();
    }
  };

  const handleExplainClipboard = async () => {
    setHelperMenuOpen(false);
    setAttachmentWarning(null);
    let text = '';
    try {
      if (window.nexusAPI?.system?.readClipboardText) {
        text = await window.nexusAPI.system.readClipboardText();
      } else if (navigator.clipboard?.readText) {
        text = await navigator.clipboard.readText();
      }
    } catch (_) {}

    const trimmed = text.trim();
    if (!trimmed) {
      setAttachmentWarning('Clipboard is empty.');
      return;
    }
    const capped = trimmed.slice(0, 24000);
    setAttachedDocument({
      name: 'Clipboard text',
      kind: 'clipboard',
      text: capped,
      charCount: trimmed.length,
      pageCount: null,
      truncated: trimmed.length > 24000,
    });
  };

  const handleExplainSelectedFile = async () => {
    setHelperMenuOpen(false);
    setAttachmentWarning(null);
    if (window.nexusAPI?.system?.pickFileAndRead) {
      const picked = await window.nexusAPI.system.pickFileAndRead();
      if (!picked) return;
      if (picked.kind === 'image' && picked.dataUrl) {
        setAttachedImage({
          name: picked.name || 'image',
          mimeType: picked.mimeType || 'image/png',
          dataUrl: picked.dataUrl,
          sizeBytes: picked.sizeBytes,
        });
        return;
      }
      if (picked.kind === 'document' && picked.dataBase64) {
        setExtractingDoc(true);
        try {
          const extRes = await api.files.extractText({
            filename: picked.name || 'document',
            dataBase64: picked.dataBase64,
          });
          if (extRes.ok && extRes.text) {
            setAttachedDocument({
              name: extRes.filename || picked.name || 'document',
              kind: extRes.kind || 'document',
              text: extRes.text,
              charCount: extRes.char_count ?? extRes.text.length,
              pageCount: extRes.page_count ?? null,
              truncated: Boolean(extRes.truncated),
            });
          } else {
            setAttachmentWarning(extRes.error || 'Could not extract text from this document.');
          }
        } catch (err: any) {
          setAttachmentWarning(err?.message || 'Document extraction failed.');
        } finally {
          setExtractingDoc(false);
        }
        return;
      }
      if (picked.warning || picked.error) {
        setAttachmentWarning(picked.warning || picked.error || 'Could not read attachment locally.');
        return;
      }
      if (picked.content !== undefined) {
        const rawText = picked.content;
        const capped = rawText.slice(0, 24000);
        setAttachedDocument({
          name: picked.name || 'file.txt',
          kind: 'text',
          text: capped,
          charCount: rawText.length,
          pageCount: null,
          truncated: rawText.length > 24000 || Boolean(picked.truncated),
        });
      }
      return;
    }
    fileInputRef.current?.click();
  };

  const handleBrowserFileChange = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = '';
    if (!file) return;
    setAttachmentWarning(null);
    const lower = file.name.toLowerCase();
    const isImage =
      file.type.startsWith('image/') ||
      /\.(png|jpe?g|webp)$/i.test(lower);
    if (isImage) {
      if (file.size > 8 * 1024 * 1024) {
        setAttachmentWarning(`Image is too large (${(file.size / (1024 * 1024)).toFixed(1)} MB). Max 8 MB for local Vision.`);
        return;
      }
      const dataUrl = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result || ''));
        reader.onerror = () => reject(new Error('Failed to read image'));
        reader.readAsDataURL(file);
      });
      setAttachedImage({
        name: file.name,
        mimeType: file.type || 'image/png',
        dataUrl,
        sizeBytes: file.size,
      });
      return;
    }
    const isBinaryDoc = /\.(pdf|docx)$/i.test(lower);
    if (isBinaryDoc) {
      if (file.size > 12 * 1024 * 1024) {
        setAttachmentWarning(`Document exceeds the 12 MB safe in-memory limit (${(file.size / (1024 * 1024)).toFixed(1)} MB).`);
        return;
      }
      setExtractingDoc(true);
      try {
        const dataUrl = await new Promise<string>((resolve, reject) => {
          const reader = new FileReader();
          reader.onload = () => resolve(String(reader.result || ''));
          reader.onerror = () => reject(new Error('Failed to read document'));
          reader.readAsDataURL(file);
        });
        const b64 = dataUrl.includes(',') ? dataUrl.split(',')[1] : dataUrl;
        const extRes = await api.files.extractText({ filename: file.name, dataBase64: b64 });
        if (extRes.ok && extRes.text) {
          setAttachedDocument({
            name: extRes.filename || file.name,
            kind: extRes.kind || (lower.endsWith('.pdf') ? 'pdf' : 'docx'),
            text: extRes.text,
            charCount: extRes.char_count ?? extRes.text.length,
            pageCount: extRes.page_count ?? null,
            truncated: Boolean(extRes.truncated),
          });
        } else {
          setAttachmentWarning(extRes.error || 'This document appears scanned, empty, or corrupted.');
        }
      } catch (err: any) {
        setAttachmentWarning(err?.message || 'Document extraction failed.');
      } finally {
        setExtractingDoc(false);
      }
      return;
    }
    const text = await file.text();
    const capped = text.slice(0, 24000);
    setAttachedDocument({
      name: file.name,
      kind: 'text',
      text: capped,
      charCount: text.length,
      pageCount: null,
      truncated: text.length > 24000,
    });
  };

  const promptPills = [
    { label: 'Explain local setup', action: () => setInput('What AI engine and local models are active right now?') },
    { label: 'Check system headroom', action: () => setInput('Check my CPU and available RAM headroom.') },
    { label: 'Start a project', action: onStartDiscovery },
  ];

  return (
    <div className="h-full flex flex-col justify-between overflow-hidden relative bg-transparent">
      {/* Subtle switch error, resource alert, or restricted warning banner */}
      {(activeSpec.warning_message || switchError || resourceAlert) && (
        <div className="px-6 pt-4 max-w-4xl mx-auto w-full space-y-2 shrink-0">
          {activeSpec.warning_message && (
            <div className="px-4 py-2 rounded-2xl vision-pill text-spatial-amber text-xs flex items-center gap-2">
              <ShieldAlert className="w-3.5 h-3.5 shrink-0" />
              <span>{activeSpec.warning_message}</span>
            </div>
          )}
          {resourceAlert && (
            <div className="px-4 py-2 rounded-2xl vision-pill text-spatial-amber text-xs flex items-center justify-between gap-2">
              <span className="flex items-center gap-1.5">
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                <span>{resourceAlert.text}</span>
              </span>
              <div className="flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  onClick={() => {
                    void api.resources.updateLimits({ mute_resource_notifications: true }).catch(() => {});
                    setResourceAlert(null);
                  }}
                  className="px-2.5 py-0.5 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-medium"
                >
                  Mute Alerts
                </button>
                <button type="button" onClick={() => setResourceAlert(null)} className="hover:opacity-75">
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>
          )}
          {switchError && (
            <div className="px-4 py-2 rounded-2xl vision-pill text-spatial-red text-xs flex items-center justify-between gap-2">
              <span className="flex items-center gap-1.5">
                <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
                {switchError}
              </span>
              <button type="button" onClick={onDismissSwitchError} className="hover:opacity-75">
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
          )}
        </div>
      )}

      {/* Center Message Canvas */}
      <div className="flex-1 overflow-y-auto px-6 py-6">
        <div className="max-w-4xl mx-auto w-full space-y-5">
          {branches.length > 1 && (
            <div className="px-4 py-2 rounded-2xl vision-pill flex items-center justify-between gap-2 text-xs">
              <span className="inline-flex items-center gap-1.5 font-medium text-spatial-ink">
                <GitBranch className="w-3.5 h-3.5 text-spatial-teal" />
                <span>Conversation Revisions</span>
              </span>
              <div className="flex items-center gap-1.5 flex-wrap">
                {branches.map((br) => (
                  <button
                    key={br.id}
                    type="button"
                    disabled={isBusy}
                    onClick={() => void handleSelectBranch(br.id)}
                    className={`px-2.5 py-0.5 rounded-full font-medium transition-colors ${
                      br.id === activeBranchId
                        ? 'bg-spatial-ink text-spatial-inv'
                        : 'vision-field text-spatial-muted hover:text-spatial-ink'
                    }`}
                  >
                    {br.label}
                  </button>
                ))}
              </div>
            </div>
          )}

          {messages.length === 0 ? (
            <div className="pt-16 pb-6 flex flex-col items-center text-center space-y-3 select-none">
              <div className="w-14 h-14 rounded-full vision-pill flex items-center justify-center shadow-md">
                <NexusLogo size={34} />
              </div>
              <h2 className="text-xl font-semibold text-spatial-ink tracking-tight">
                What would you like to work on?
              </h2>
              <p className="text-xs text-spatial-muted max-w-md leading-relaxed">
                Running privately on your machine with <span className="font-mono text-spatial-ink">{activeSpec.display_name}</span>. Chats save locally and index automatically with SQLite FTS5.
              </p>
            </div>
          ) : (
            messages.map((m) =>
              m.role === 'user' ? (
                <div key={m.id} className="flex flex-col items-end gap-1.5">
                  {editingMsgId === m.id ? (
                    <div className="max-w-xl w-full rounded-2xl vision-pill p-3.5 space-y-2.5">
                      <textarea
                        rows={3}
                        value={editingDraft}
                        onChange={(e) => setEditingDraft(e.target.value)}
                        aria-label="Edit user prompt"
                        className="w-full rounded-xl vision-field px-3 py-2 text-sm text-spatial-ink focus:outline-none resize-y"
                      />
                      <div className="flex items-center justify-end gap-2 text-xs">
                        <button
                          type="button"
                          onClick={() => {
                            setEditingMsgId(null);
                            setEditingDraft('');
                          }}
                          className="px-3 py-1 rounded-full vision-field text-spatial-muted hover:text-spatial-ink"
                        >
                          Cancel
                        </button>
                        <button
                          type="button"
                          disabled={!editingDraft.trim() || isBusy}
                          onClick={() => void handleSaveEditedMessage(m.id)}
                          className="px-3.5 py-1 rounded-full bg-spatial-ink text-spatial-inv font-medium hover:opacity-90 disabled:opacity-40"
                        >
                          Save &amp; Fork Revision
                        </button>
                      </div>
                    </div>
                  ) : (
                    <>
                      {m.localPreviewUrl && (
                        <img
                          src={m.localPreviewUrl}
                          alt={m.localPreviewLabel || 'Attached preview'}
                          className="max-w-[240px] max-h-40 rounded-2xl object-cover border border-black/15 dark:border-white/15 shadow-md bg-black/20"
                          title={`${m.localPreviewLabel || 'Image'} · Vision · untrusted · not saved`}
                        />
                      )}
                      {(m.localDocMeta || m.contextMeta?.attachment_name) && (() => {
                        const docName = m.localDocMeta?.name || m.contextMeta?.attachment_name || 'Document';
                        const pages = m.localDocMeta?.pageCount ?? m.contextMeta?.page_count;
                        const chars = m.localDocMeta?.charCount ?? m.contextMeta?.char_count;
                        return (
                          <div className="inline-flex items-center gap-2 max-w-xl px-3 py-1.5 rounded-2xl bg-[#1D1D1F]/90 dark:bg-white/10 text-white text-xs border border-white/10 shadow-sm">
                            <FileText className="w-3.5 h-3.5 text-spatial-teal shrink-0" />
                            <span className="truncate font-medium">{docName}</span>
                            {(pages || chars) && (
                              <span className="text-[10px] text-white/65 shrink-0 font-mono">
                                {pages ? `${pages}p` : ''}
                                {pages && chars ? ' · ' : ''}
                                {chars ? `${chars.toLocaleString()} chars` : ''}
                              </span>
                            )}
                          </div>
                        );
                      })()}
                      <div className="max-w-xl px-5 py-3.5 rounded-2xl bg-[#1D1D1F] dark:bg-spatial-blue text-white text-sm leading-relaxed shadow-md whitespace-pre-wrap">
                        {m.content}
                      </div>
                      <div className="flex items-center gap-1.5 text-[11px] text-spatial-muted">
                        {m.contextMeta?.source_label && (
                          <span className="px-2 py-0.5 rounded-full vision-field text-spatial-teal">
                            Screen: {m.contextMeta.source_label}
                          </span>
                        )}
                        {(m.status === 'outdated' || m.supersededByBranchId) && (
                          <span className="px-2 py-0.5 rounded-full bg-amber-500/20 text-spatial-amber font-medium">
                            Outdated (Superseded)
                          </span>
                        )}
                        <button
                          type="button"
                          onClick={() => void handleCopyMessage(m.id, m.content)}
                          className="px-2 py-0.5 rounded-full hover:bg-[var(--spatial-soft)] inline-flex items-center gap-1 text-spatial-muted hover:text-spatial-ink"
                          title="Copy prompt"
                        >
                          {copiedMsgId === m.id ? <Check className="w-3 h-3 text-spatial-green" /> : <Copy className="w-3 h-3" />}
                          <span>{copiedMsgId === m.id ? 'Copied' : 'Copy'}</span>
                        </button>
                        {activeConversationId && !String(m.id).startsWith('msg-') && (
                          <>
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => {
                                setEditingMsgId(m.id);
                                setEditingDraft(m.content);
                              }}
                              className="px-2 py-0.5 rounded-full hover:bg-[var(--spatial-soft)] inline-flex items-center gap-1 text-spatial-muted hover:text-spatial-ink disabled:opacity-40"
                              title="Edit prompt and branch revision"
                            >
                              <Edit3 className="w-3 h-3" />
                              <span>Edit</span>
                            </button>
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => void handleDeleteMessage(m.id)}
                              className="px-2 py-0.5 rounded-full hover:bg-[var(--spatial-soft)] inline-flex items-center gap-1 text-spatial-muted hover:text-spatial-red disabled:opacity-40"
                              title="Delete message"
                            >
                              <Trash2 className="w-3 h-3" />
                              <span>Delete</span>
                            </button>
                          </>
                        )}
                      </div>
                    </>
                  )}
                </div>
              ) : (
                <div key={m.id} className="vision-pill rounded-2xl p-5 sm:p-6 flex flex-col gap-3.5">
                  {/* Assistant Card Header */}
                  <div className="flex items-center justify-between gap-3 flex-wrap">
                    <div className="flex items-center gap-2 min-w-0">
                      <NexusLogo size={24} />
                      <span className="text-sm font-semibold text-spatial-ink">NexusBlob</span>
                      <span className="text-xs font-mono text-spatial-teal tabular-nums truncate">
                        {m.isMock ? 'Mock' : m.model || selectedModel}
                        {m.tps && !m.wasCancelled ? ` · ${m.tps} tok/s` : ''}
                      </span>
                      {(m.status === 'outdated' || m.supersededByBranchId) && (
                        <button
                          type="button"
                          onClick={() => m.supersededByBranchId && void handleSelectBranch(m.supersededByBranchId)}
                          className="text-[11px] px-2 py-0.5 rounded-full bg-amber-500/20 text-spatial-amber font-medium hover:opacity-80"
                          title="Superseded by a newer revision branch"
                        >
                          Outdated · View Revision
                        </button>
                      )}
                    </div>

                    {m.content && (
                      <div className="flex items-center gap-1.5 text-xs shrink-0 flex-wrap">
                        <button
                          type="button"
                          onClick={() => void handleToggleReadAloud(m.id, m.content)}
                          className="px-2.5 py-1 rounded-full bg-[var(--spatial-soft)] hover:bg-[var(--spatial-soft-hover)] text-spatial-ink font-medium inline-flex items-center gap-1 transition-colors"
                          title={speakingMsgId === m.id ? 'Stop speaking' : 'Read aloud offline'}
                        >
                          {speakingMsgId === m.id ? (
                            <>
                              <VolumeX className="w-3 h-3 text-spatial-red" />
                              <span>Stop</span>
                            </>
                          ) : (
                            <>
                              <Volume2 className="w-3 h-3 text-spatial-teal" />
                              <span>Speak</span>
                            </>
                          )}
                        </button>
                        <button
                          type="button"
                          onClick={() => handleCopyMessage(m.id, m.content)}
                          className="px-2.5 py-1 rounded-full bg-[var(--spatial-soft)] hover:bg-[var(--spatial-soft-hover)] text-spatial-ink font-medium inline-flex items-center gap-1 transition-colors"
                          title="Copy response"
                        >
                          {copiedMsgId === m.id ? (
                            <>
                              <Check className="w-3 h-3 text-spatial-green" />
                              <span className="text-spatial-green">Copied</span>
                            </>
                          ) : (
                            <>
                              <Copy className="w-3 h-3" />
                              <span>Copy</span>
                            </>
                          )}
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            const defaultName = 'nexusblob-draft.md';
                            const saver = window.nexusAPI?.system?.saveTextCopy;
                            if (typeof saver === 'function') {
                              void saver({ defaultName, content: m.content });
                              return;
                            }
                            const blob = new Blob([m.content], { type: 'text/markdown;charset=utf-8' });
                            const url = URL.createObjectURL(blob);
                            const a = document.createElement('a');
                            a.href = url;
                            a.download = defaultName;
                            a.click();
                            setTimeout(() => URL.revokeObjectURL(url), 1000);
                          }}
                          className="px-2.5 py-1 rounded-full bg-[var(--spatial-soft)] hover:bg-[var(--spatial-soft-hover)] text-spatial-ink font-medium inline-flex items-center gap-1 transition-colors"
                          title="Save a new copy (.md / .txt) — never overwrites the original file"
                        >
                          <FileText className="w-3 h-3" />
                          <span>Save copy</span>
                        </button>
                        {m.content.includes('Screen vision requires Ollama') && (
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={async () => {
                              try {
                                await api.ai.setProviderMode('ollama');
                                onRefreshMetadata?.();
                              } catch (_) {}
                              if (activeConversationId && !String(m.id).startsWith('ai-')) {
                                void handleRegenerateMessage(m.id);
                                return;
                              }
                              const idx = messages.findIndex((item) => item.id === m.id);
                              const prevUser =
                                idx > 0
                                  ? [...messages.slice(0, idx)].reverse().find((item) => item.role === 'user')
                                  : undefined;
                              if (prevUser?.content) {
                                void handleSend(prevUser.content);
                              }
                            }}
                            className="px-2.5 py-1 rounded-full bg-spatial-ink text-spatial-inv font-medium inline-flex items-center gap-1 hover:opacity-90 disabled:opacity-40"
                            title="Switch active provider to local Ollama and retry your vision question"
                          >
                            <RotateCcw className="w-3 h-3" />
                            <span>Switch to Ollama &amp; Retry</span>
                          </button>
                        )}
                        {(() => {
                          const extMatch = m.content.match(
                            /\[Notice:\s*External model '([^']+)' is already resident in Ollama/i
                          );
                          if (!extMatch) return null;
                          const residentModel = extMatch[1];
                          return (
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={async () => {
                                try {
                                  await api.ai.unloadModel(residentModel, true);
                                } catch (_) {
                                  // Fall through to retry so any real error surfaces honestly.
                                }
                                if (activeConversationId && !String(m.id).startsWith('ai-')) {
                                  void handleRegenerateMessage(m.id);
                                  return;
                                }
                                const idx = messages.findIndex((item) => item.id === m.id);
                                const prevUser =
                                  idx > 0
                                    ? [...messages.slice(0, idx)].reverse().find((item) => item.role === 'user')
                                    : undefined;
                                if (prevUser?.content) {
                                  void handleSend(prevUser.content);
                                }
                              }}
                              className="px-2.5 py-1 rounded-full bg-spatial-ink text-spatial-inv font-medium inline-flex items-center gap-1 hover:opacity-90 disabled:opacity-40"
                              title={`Explicitly unload '${residentModel}' from Ollama and retry your message`}
                            >
                              <RotateCcw className="w-3 h-3" />
                              <span>Unload {residentModel} &amp; Retry</span>
                            </button>
                          );
                        })()}
                        {(m.status === 'failed' ||
                          m.wasCancelled ||
                          m.content.startsWith('[Notice:') ||
                          m.content.startsWith('[Inference error:') ||
                          m.content === '[Stopped]') && (
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={() => {
                              if (activeConversationId && !String(m.id).startsWith('ai-')) {
                                void handleRegenerateMessage(m.id);
                                return;
                              }
                              const idx = messages.findIndex((item) => item.id === m.id);
                              const prevUser =
                                idx > 0
                                  ? [...messages.slice(0, idx)].reverse().find((item) => item.role === 'user')
                                  : undefined;
                              if (prevUser?.content) {
                                void handleSend(prevUser.content);
                              }
                            }}
                            className="px-2.5 py-1 rounded-full bg-[var(--spatial-soft)] hover:bg-[var(--spatial-soft-hover)] text-spatial-amber font-medium inline-flex items-center gap-1 disabled:opacity-40"
                            title="Retry failed, low-RAM, or interrupted response"
                          >
                            <RotateCcw className="w-3 h-3" />
                            <span>Retry</span>
                          </button>
                        )}
                        {activeConversationId && !String(m.id).startsWith('ai-') && (
                          <>
                            {!(m.status === 'failed' ||
                              m.wasCancelled ||
                              m.content.startsWith('[Notice:') ||
                              m.content.startsWith('[Inference error:') ||
                              m.content === '[Stopped]') && (
                              <button
                                type="button"
                                disabled={isBusy}
                                onClick={() => void handleRegenerateMessage(m.id)}
                                className="px-2.5 py-1 rounded-full bg-[var(--spatial-soft)] hover:bg-[var(--spatial-soft-hover)] text-spatial-ink font-medium inline-flex items-center gap-1 disabled:opacity-40"
                                title="Regenerate response cleanly"
                              >
                                <RefreshCw className="w-3 h-3 text-spatial-teal" />
                                <span>Regenerate</span>
                              </button>
                            )}
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => void handleDeleteMessage(m.id)}
                              className="px-2.5 py-1 rounded-full bg-[var(--spatial-soft)] hover:bg-[var(--spatial-soft-hover)] text-spatial-muted hover:text-spatial-red font-medium inline-flex items-center gap-1 disabled:opacity-40"
                              title="Delete response"
                            >
                              <Trash2 className="w-3 h-3" />
                              <span>Delete</span>
                            </button>
                          </>
                        )}
                      </div>
                    )}
                  </div>

                  {/* Response Body + Code Blocks */}
                  <div className="text-sm leading-relaxed text-spatial-ink">
                    {m.content ? (
                      splitMarkdownSegments(m.content).map((seg, idx) =>
                        seg.type === 'code' ? (
                          <CodeCard key={idx} lang={seg.lang || 'CODE'} body={seg.body} />
                        ) : (
                          <FormattedMarkdownSegment key={idx} body={seg.body} />
                        )
                      )
                    ) : (
                      <span className="text-spatial-muted text-xs">
                        {isStopping ? 'Stopping generation...' : `Thinking${m.model ? ` with ${m.model}` : ''}...`}
                      </span>
                    )}
                  </div>

                  {/* Action Plan Strip */}
                  {m.planCard && (
                    <div className="rounded-2xl vision-field p-4 space-y-2.5">
                      <div className="flex items-center justify-between gap-2 text-xs">
                        <span className="flex items-center gap-1.5 font-semibold text-spatial-ink">
                          <Zap className="w-3.5 h-3.5 text-spatial-teal" />
                          <span>Action Plan</span>
                        </span>
                        <span
                          className={`text-[11px] font-medium px-2.5 py-0.5 rounded-full capitalize ${
                            m.planCard.status === 'executed'
                              ? 'bg-spatial-green text-white'
                              : m.planCard.status === 'denied' || m.planCard.status === 'failed'
                              ? 'bg-spatial-red-fill text-white'
                              : 'bg-spatial-amber text-white'
                          }`}
                        >
                          {m.planCard.status}
                        </span>
                      </div>

                      <div className="space-y-1 text-xs font-mono text-spatial-muted">
                        {m.planCard.steps.map((st, idx) => (
                          <div key={idx} className="flex items-center gap-2">
                            <span>{idx + 1}.</span>
                            <span>{st.display}</span>
                          </div>
                        ))}
                      </div>

                      {m.planCard.isEditing && m.planCard.status === 'pending' && (
                        <input
                          type="text"
                          value={m.planCard.editableQuery}
                          onChange={(e) => {
                            const val = e.target.value;
                            setMessages((prev) =>
                              prev.map((row) =>
                                row.id === m.id && row.planCard
                                  ? { ...row, planCard: { ...row.planCard, editableQuery: val } }
                                  : row
                              )
                            );
                          }}
                          placeholder="Edit search query or HTTPS URL..."
                          className="w-full h-8 px-3 rounded-full vision-field text-xs focus:outline-none"
                        />
                      )}

                      {m.planCard.status === 'pending' && (
                        <div className="flex items-center gap-2 flex-wrap pt-0.5">
                          <button
                            type="button"
                            onClick={() => void handlePlanDecision(m.id, true, 'once')}
                            className="flex items-center gap-1 px-4 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold hover:opacity-90"
                          >
                            <Play className="w-3 h-3" />
                            <span>Approve</span>
                          </button>
                          <button
                            type="button"
                            onClick={() => void handlePlanDecision(m.id, true, 'session')}
                            className="px-3 py-1.5 rounded-full vision-field text-xs text-spatial-teal font-medium hover:opacity-80"
                            title="Trust this domain for this NexusBlob session"
                          >
                            Session
                          </button>
                          <button
                            type="button"
                            onClick={() => void handlePlanDecision(m.id, true, 'always')}
                            className="px-3 py-1.5 rounded-full vision-field text-xs text-spatial-ink font-medium hover:opacity-80"
                            title="Always trust this HTTPS domain (revocable in Actions)"
                          >
                            Always
                          </button>
                          <button
                            type="button"
                            onClick={() =>
                              setMessages((prev) =>
                                prev.map((row) =>
                                  row.id === m.id && row.planCard
                                    ? {
                                        ...row,
                                        planCard: { ...row.planCard, isEditing: !row.planCard.isEditing },
                                      }
                                    : row
                                )
                              )
                            }
                            className="flex items-center gap-1 px-3 py-1.5 rounded-full vision-field text-xs text-spatial-muted hover:text-spatial-ink"
                          >
                            <Edit3 className="w-3 h-3" />
                            <span>{m.planCard.isEditing ? 'Done Edit' : 'Edit'}</span>
                          </button>
                          <button
                            type="button"
                            onClick={() => void handlePlanDecision(m.id, false)}
                            className="px-4 py-1.5 rounded-full vision-field text-spatial-red text-xs font-medium hover:opacity-80"
                          >
                            Deny
                          </button>
                        </div>
                      )}

                      {m.planCard.status === 'executed' && (
                        <div className="flex items-center gap-1.5 text-[11px] text-spatial-green font-medium">
                          <CheckCircle2 className="w-3.5 h-3.5" />
                          <span>Executed &amp; logged</span>
                        </div>
                      )}
                    </div>
                  )}

                  {m.suggestionCard && m.suggestionCard.status === 'pending' && (
                    <div className="flex flex-wrap items-center gap-2 pt-1">
                      <button
                        type="button"
                        onClick={() => void handleConfirmSuggestion(m.id)}
                        className="flex items-center gap-1.5 px-3.5 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-xs font-semibold hover:opacity-90"
                      >
                        <Play className="w-3 h-3" />
                        <span>Yes, open {m.suggestionCard.suggestion.display}</span>
                      </button>
                      <button
                        type="button"
                        onClick={() =>
                          setMessages((prev) =>
                            prev.map((row) =>
                              row.id === m.id && row.suggestionCard
                                ? { ...row, suggestionCard: { ...row.suggestionCard, status: 'dismissed' } }
                                : row
                            )
                          )
                        }
                        className="px-3 py-1.5 rounded-full vision-field text-xs text-spatial-muted hover:text-spatial-ink"
                      >
                        No
                      </button>
                    </div>
                  )}

                  {m.unsupportedAppName !== undefined && window.nexusAPI?.system?.pickExecutable && (
                    <div className="pt-1">
                      <button
                        type="button"
                        disabled={Boolean(m.addedCustomApp)}
                        onClick={async () => {
                          const picked = await window.nexusAPI?.system?.pickExecutable?.();
                          if (!picked || picked.error || !picked.executablePath) return;
                          try {
                            const saved = await api.actions.addCustomApp(
                              picked.displayName || m.unsupportedAppName || 'Custom App',
                              picked.executablePath,
                              m.unsupportedAppName ? [m.unsupportedAppName] : []
                            );
                            setMessages((prev) =>
                              prev.map((row) =>
                                row.id === m.id
                                  ? {
                                      ...row,
                                      addedCustomApp: true,
                                      content: `${row.content}\nAdded "${saved.display_name}" (${saved.executable_path}) cleanly. Try "open ${saved.display_name.toLowerCase()}".`,
                                    }
                                  : row
                              )
                            );
                          } catch (_) {}
                        }}
                        className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full vision-field text-xs font-medium text-spatial-teal hover:opacity-80"
                      >
                        <Plus className="w-3.5 h-3.5" />
                        <span>{m.addedCustomApp ? 'Added to Allowlist' : '+ Add .exe App'}</span>
                      </button>
                    </div>
                  )}

                  {m.memoryCandidates && m.memoryCandidates.length > 0 && (
                    <div className="flex flex-wrap items-center gap-2 pt-1">
                      {m.memoryCandidates.map((cand, cIdx) => (
                        <button
                          key={`${cand.key}-${cIdx}`}
                          type="button"
                          disabled={Boolean(cand.saved)}
                          onClick={async () => {
                            try {
                              await api.memory.add({
                                category: cand.category,
                                key: cand.key,
                                content: cand.content,
                                source: 'chat_approved',
                              });
                              setMessages((prev) =>
                                prev.map((row) =>
                                  row.id === m.id && row.memoryCandidates
                                    ? {
                                        ...row,
                                        memoryCandidates: row.memoryCandidates.map((x, j) =>
                                          j === cIdx ? { ...x, saved: true } : x
                                        ),
                                      }
                                    : row
                                )
                              );
                            } catch (_) {}
                          }}
                          className={`inline-flex items-center gap-1.5 px-3.5 py-1 rounded-full border text-xs transition-colors ${
                            cand.saved
                              ? 'bg-spatial-green text-white border-transparent font-medium'
                              : 'vision-field hover:opacity-85 text-spatial-ink'
                          }`}
                        >
                          <Sparkles className="w-3 h-3 text-spatial-teal" />
                          <span>{cand.saved ? 'Saved to Memory' : `Save to Memory? "${cand.content}"`}</span>
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              )
            )
          )}
          <div ref={scrollAnchorRef} />
        </div>
      </div>

      {/* Bottom Detached Floating Smoked-Glass Composer Zone */}
      <div className="px-6 pb-5 pt-2 max-w-3xl mx-auto w-full space-y-2.5 shrink-0">
        {messages.length === 0 && (
          <div className="flex items-center justify-center flex-wrap gap-2">
            {promptPills.map((pill) => (
              <button
                key={pill.label}
                type="button"
                onClick={pill.action}
                className="px-4 py-1.5 rounded-full text-xs font-medium vision-pill text-spatial-ink hover:opacity-80 transition-opacity"
              >
                {pill.label}
              </button>
            ))}
          </div>
        )}

        {(ptt.isRecording || ptt.isTranscribing || voiceNotice) && (
          <div className="vision-pill rounded-2xl px-4 py-2 flex items-center justify-between gap-3 text-xs">
            <div className="flex items-center gap-2.5 min-w-0">
              <span
                className={`w-2.5 h-2.5 rounded-full shrink-0 ${
                  ptt.isRecording ? 'bg-spatial-red-fill animate-pulse' : 'bg-spatial-teal'
                }`}
              />
              <span className="font-semibold text-spatial-ink shrink-0">
                {ptt.isRecording
                  ? 'Listening (16 kHz)...'
                  : ptt.isTranscribing
                  ? 'Transcribing offline...'
                  : 'Voice Status'}
              </span>
              {voiceNotice && (
                <span className="text-spatial-amber truncate">{voiceNotice}</span>
              )}
            </div>
            {voiceNotice && (
              <button type="button" onClick={() => setVoiceNotice(null)} className="text-spatial-muted hover:text-spatial-ink">
                <X className="w-3.5 h-3.5" />
              </button>
            )}
          </div>
        )}

        {(chainRes || chainExec) && (
          <ChainApprovalCard
            chainRes={chainRes}
            execResult={chainExec}
            executing={chainExecuting}
            onApprove={() => void handleApproveChatChain()}
            onDismiss={() => {
              setChainRes(null);
              setChainExec(null);
            }}
          />
        )}

        <div className="vision-composer rounded-3xl px-4 pt-3 pb-2.5 flex flex-col gap-2 relative">
          <input
            ref={fileInputRef}
            type="file"
            className="hidden"
            onChange={(e) => void handleBrowserFileChange(e)}
          />

          {/* Top row: compact attachment previews inside the dark composer card */}
          {(attachedImage || attachedScreenContext || attachedDocument || extractingDoc || attachmentWarning) && (
            <div className="flex items-center flex-wrap gap-2 pb-1 border-b border-white/10">
              {extractingDoc && (
                <div className="flex items-center gap-2 rounded-2xl bg-white/[0.08] border border-white/12 px-3 py-1.5 text-xs text-code-ink">
                  <FileText className="w-3.5 h-3.5 text-spatial-teal animate-pulse shrink-0" />
                  <span>Extracting document text locally...</span>
                </div>
              )}

              {attachedDocument && (
                <div
                  className="flex items-center gap-2 rounded-2xl bg-white/[0.08] border border-white/12 pl-2.5 pr-2 py-1.5 text-xs text-code-ink max-w-full"
                  title={`${attachedDocument.name} · Normal slot · read in memory only`}
                >
                  <FileText className="w-4 h-4 text-spatial-teal shrink-0" />
                  <div className="min-w-0 max-w-[260px]">
                    <div className="font-medium text-xs text-code-ink truncate">
                      {attachedDocument.name}
                    </div>
                    <div className="text-[10px] text-code-muted truncate">
                      {attachedDocument.pageCount ? `${attachedDocument.pageCount}p · ` : ''}
                      {attachedDocument.charCount.toLocaleString()} chars
                      {attachedDocument.truncated ? ' (capped)' : ''} · Normal slot
                    </div>
                  </div>
                  <button
                    type="button"
                    disabled={isBusy}
                    onClick={() => setAttachedDocument(null)}
                    className="w-5 h-5 rounded-full bg-black/50 hover:bg-red-600/80 text-white/90 flex items-center justify-center disabled:opacity-40 shrink-0"
                    aria-label="Remove attached document"
                    title="Remove document"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </div>
              )}
              {attachedImage && (
                <div
                  className="relative group shrink-0"
                  title={`${attachedImage.name}${
                    attachedImage.sizeBytes ? ` (${Math.max(1, Math.round(attachedImage.sizeBytes / 1024))} KB)` : ''
                  } · Vision slot (on-demand · untrusted · not saved)`}
                >
                  <img
                    src={attachedImage.dataUrl}
                    alt={attachedImage.name}
                    className="w-16 h-16 rounded-2xl object-cover border border-white/15 bg-black/30"
                  />
                  <button
                    type="button"
                    disabled={isBusy}
                    onClick={() => setAttachedImage(null)}
                    className="absolute -top-1.5 -right-1.5 w-5 h-5 rounded-full bg-black/85 text-white border border-white/25 hover:bg-red-600 flex items-center justify-center disabled:opacity-40 transition-colors"
                    aria-label="Remove attached image"
                    title="Remove image"
                  >
                    <X className="w-3 h-3" />
                  </button>
                  <span className="absolute bottom-1 left-1 right-1 px-1.5 py-0.5 rounded-md bg-black/70 text-[9px] font-mono text-white/90 text-center truncate pointer-events-none">
                    Vision
                  </span>
                </div>
              )}

              {attachedScreenContext && (
                <div
                  className="flex items-center gap-2 rounded-2xl bg-white/[0.08] border border-white/12 pl-2.5 pr-2 py-1.5 text-xs text-code-ink max-w-full"
                  title={
                    screenContextNotice ||
                    attachedScreenContext.warningText ||
                    'Vision · untrusted · not saved (confirmed in local RAM)'
                  }
                >
                  {attachedScreenContext.previewDataUrl ? (
                    <img
                      src={attachedScreenContext.previewDataUrl}
                      alt={attachedScreenContext.sourceLabel}
                      className="w-16 h-12 rounded-xl object-cover border border-white/15 bg-black/35 shrink-0"
                    />
                  ) : (
                    <div className="w-9 h-9 rounded-xl bg-black/35 border border-white/15 flex items-center justify-center shrink-0">
                      <Camera className="w-4 h-4 text-spatial-teal" />
                    </div>
                  )}
                  <div className="min-w-0 max-w-[260px]">
                    <div className="font-medium text-xs text-code-ink truncate">
                      Screen Context: {attachedScreenContext.sourceLabel}
                      {attachedScreenContext.width && attachedScreenContext.height
                        ? ` (${attachedScreenContext.width}×${attachedScreenContext.height})`
                        : ''}
                    </div>
                    <div className="text-[10px] text-code-muted truncate">
                      Vision · untrusted · not saved
                    </div>
                  </div>
                  <div className="flex items-center gap-1 shrink-0 ml-1">
                    {window.nexusAPI?.companion?.captureScreen && (
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => void handleAttachScreenFromChat()}
                        className="px-2 py-0.5 rounded-full bg-white/10 hover:bg-white/20 text-[10px] text-code-ink font-medium disabled:opacity-40"
                        title="Retake screen capture"
                      >
                        Retake
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={isBusy}
                      onClick={() => {
                        if (attachedScreenContext.captureId) {
                          void window.nexusAPI?.companion?.captureDiscard?.(attachedScreenContext.captureId);
                        }
                        setScreenContextNotice(null);
                        onClearScreenContext?.();
                      }}
                      className="w-5 h-5 rounded-full bg-black/50 hover:bg-red-600/80 text-white/90 flex items-center justify-center disabled:opacity-40"
                      aria-label="Clear screen context"
                      title="Clear Context"
                    >
                      <X className="w-3 h-3" />
                    </button>
                  </div>
                </div>
              )}

              {attachmentWarning && (
                <div
                  className="flex items-center gap-1.5 rounded-2xl bg-amber-500/15 border border-amber-400/30 px-2.5 py-1.5 text-[11px] text-amber-200 max-w-full"
                  title={attachmentWarning}
                >
                  <FileText className="w-3.5 h-3.5 shrink-0 text-amber-300" />
                  <span className="truncate">{attachmentWarning}</span>
                  <button
                    type="button"
                    onClick={() => setAttachmentWarning(null)}
                    className="ml-0.5 text-amber-200/80 hover:text-white shrink-0"
                    aria-label="Dismiss attachment warning"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </div>
              )}
            </div>
          )}

          {/* Middle row: text input directly underneath attachment preview */}
          <textarea
            rows={1}
            value={input}
            onChange={(e) => {
              if (!e.target.value) nonActionDraftRef.current = false;
              setInput(e.target.value);
            }}
            onKeyDown={handleKeyDown}
            placeholder={
              isStopping
                ? `Stopping ${activeSpec.display_name}... (you can draft your next prompt)`
                : isGenerating
                ? `Generating with ${activeSpec.display_name}... (type your next prompt)`
                : 'Ask NexusBlob anything... (or press Alt+V for Voice)'
            }
            className="w-full bg-transparent border-none text-sm text-code-ink placeholder:text-code-muted py-1 focus:outline-none resize-none max-h-32"
          />

          {/* Bottom row: Paperclip/+ on left, Mic + Send arrow on right */}
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 relative" ref={helperMenuRef}>
              <button
                type="button"
                onClick={() => setHelperMenuOpen((o) => !o)}
                className="p-1.5 text-code-muted hover:text-code-ink rounded-full hover:bg-white/10 transition-colors shrink-0"
                title="File, Clipboard, and Discovery Helpers"
              >
                <Paperclip className="w-4 h-4" />
              </button>

              {(attachedImage || attachedScreenContext) && (
                <span className="text-[10px] font-mono text-code-muted/80 px-2 py-0.5 rounded-full bg-white/[0.06] border border-white/10">
                  Vision · untrusted · not saved
                </span>
              )}

              <button
                type="button"
                onClick={() => {
                  setPromptMakerOn((prev) => !prev);
                  setPromptMakerNote(null);
                }}
                disabled={isBusy || enhancingPrompt}
                className={`inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-[11px] font-medium border transition-colors ${
                  promptMakerOn
                    ? 'bg-emerald-500/20 border-emerald-400/40 text-emerald-200'
                    : 'bg-white/[0.06] border-white/10 text-code-muted hover:text-code-ink hover:bg-white/10'
                } disabled:opacity-40`}
                title="Prompt Maker (advisory-only): refines your draft in place using the Normal slot before sending"
              >
                <Sparkles className="w-3 h-3" />
                <span>{enhancingPrompt ? 'Enhancing...' : 'Prompt Maker'}</span>
              </button>

              {promptMakerNote && (
                <span className="inline-flex items-center gap-1.5 text-[10px] text-emerald-200/90 max-w-[260px] truncate">
                  <span className="truncate">{promptMakerNote}</span>
                  <button
                    type="button"
                    onClick={() => {
                      void navigator.clipboard?.writeText(input);
                      setPromptMakerNote('Copied.');
                    }}
                    className="underline hover:text-white shrink-0"
                  >
                    Copy
                  </button>
                  <button
                    type="button"
                    onClick={() => setPromptMakerNote(null)}
                    className="text-code-muted hover:text-white shrink-0"
                    aria-label="Dismiss Prompt Maker note"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </span>
              )}

              {helperMenuOpen && (
                <div className="absolute left-0 bottom-11 w-56 rounded-2xl vision-pill p-1.5 z-40 space-y-0.5">
                  <button
                    type="button"
                    onClick={() => void handleExplainSelectedFile()}
                    className="w-full text-left px-3 py-2 rounded-xl text-xs text-spatial-ink hover:bg-[var(--spatial-soft)] flex items-center gap-2.5"
                  >
                    <FileText className="w-3.5 h-3.5 text-spatial-teal" />
                    <span>Attach File</span>
                  </button>
                  {window.nexusAPI?.companion?.captureScreen && (
                    <button
                      type="button"
                      onClick={() => void handleAttachScreenFromChat()}
                      className="w-full text-left px-3 py-2 rounded-xl text-xs text-spatial-ink hover:bg-[var(--spatial-soft)] flex items-center gap-2.5"
                    >
                      <Camera className="w-3.5 h-3.5 text-spatial-teal" />
                      <span>Pick Window or Screen</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => void handleExplainClipboard()}
                    className="w-full text-left px-3 py-2 rounded-xl text-xs text-spatial-ink hover:bg-[var(--spatial-soft)] flex items-center gap-2.5"
                  >
                    <Clipboard className="w-3.5 h-3.5 text-spatial-teal" />
                    <span>Attach Clipboard</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setHelperMenuOpen(false);
                      onStartDiscovery();
                    }}
                    className="w-full text-left px-3 py-2 rounded-xl text-xs text-spatial-ink hover:bg-[var(--spatial-soft)] flex items-center gap-2.5"
                  >
                    <Sparkles className="w-3.5 h-3.5 text-spatial-green" />
                    <span>Start Project Discovery</span>
                  </button>
                </div>
              )}
            </div>

            <div className="flex items-center gap-2 shrink-0">
              <button
                type="button"
                onClick={ptt.toggleRecording}
                disabled={isBusy || ptt.isTranscribing}
                className={`w-9 h-9 rounded-full flex items-center justify-center shrink-0 transition-colors ${
                  ptt.isRecording
                    ? 'bg-spatial-red-fill text-white animate-pulse'
                    : ptt.isTranscribing
                    ? 'bg-amber-500/25 text-amber-300'
                    : 'bg-white/10 text-code-accent hover:bg-white/20'
                } disabled:opacity-30`}
                title={
                  ptt.isRecording
                    ? 'Stop recording & transcribe (Alt+V)'
                    : ptt.isTranscribing
                    ? 'Transcribing offline...'
                    : 'Push-to-Talk voice input (Alt+V)'
                }
              >
                {ptt.isRecording ? <MicOff className="w-4 h-4" /> : <Mic className="w-4 h-4" />}
              </button>

              {isBusy ? (
                <button
                  type="button"
                  onClick={handleStop}
                  disabled={isStopping}
                  className="w-9 h-9 rounded-full bg-spatial-red-fill text-white hover:opacity-90 flex items-center justify-center shrink-0 transition-opacity"
                  title="Stop generation"
                >
                  <Square className="w-3.5 h-3.5 fill-current" />
                </button>
              ) : (
                <button
                  type="button"
                  onClick={() => void handleSend()}
                  disabled={!input.trim()}
                  className="w-9 h-9 rounded-full bg-white text-[#1D1D1F] hover:opacity-90 disabled:opacity-25 flex items-center justify-center shrink-0 transition-opacity"
                  title="Send"
                >
                  <ArrowUp className="w-4 h-4 stroke-[2.4]" />
                </button>
              )}
            </div>
          </div>
        </div>
      </div>

      {/* Screen / Window Picker Modal (in-memory only, Vision slot) */}
      {screenPickerOpen && (
        <div className="fixed inset-0 z-50 bg-black/55 backdrop-blur-sm flex items-center justify-center p-4">
          <div className="w-full max-w-2xl max-h-[80vh] rounded-3xl vision-pill border border-white/15 p-5 flex flex-col gap-4 overflow-hidden">
            <div className="flex items-center justify-between gap-2">
              <div>
                <h3 className="text-sm font-semibold text-spatial-ink">Pick Window or Screen</h3>
                <p className="text-[11px] text-spatial-muted">
                  Captured in local RAM only · Vision slot · untrusted · never saved to SQLite
                </p>
              </div>
              <button
                type="button"
                onClick={() => setScreenPickerOpen(false)}
                className="p-1.5 rounded-full vision-field text-spatial-muted hover:text-spatial-ink"
                aria-label="Close screen picker"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            {screenPickerLoading ? (
              <div className="py-10 text-center text-xs text-spatial-muted">
                Loading screens and open windows...
              </div>
            ) : (
              <div className="overflow-y-auto space-y-4 pr-1">
                {screenPickerSources.displays.length > 0 && (
                  <div className="space-y-2">
                    <div className="text-[11px] font-semibold uppercase tracking-wider text-spatial-muted">
                      Whole Screen
                    </div>
                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      {screenPickerSources.displays.map((d) => (
                        <button
                          key={d.sourceId}
                          type="button"
                          onClick={() => void handleCaptureSelectedSource('display', d.sourceId)}
                          className="text-left rounded-2xl vision-field p-2 hover:ring-2 hover:ring-spatial-teal transition-all space-y-1.5"
                        >
                          {d.thumbnailDataUrl ? (
                            <img
                              src={d.thumbnailDataUrl}
                              alt={d.label}
                              className="w-full h-28 rounded-xl object-cover bg-black/30"
                            />
                          ) : (
                            <div className="w-full h-28 rounded-xl bg-black/25 flex items-center justify-center">
                              <Camera className="w-6 h-6 text-spatial-teal" />
                            </div>
                          )}
                          <div className="text-xs font-medium text-spatial-ink truncate px-1">{d.label}</div>
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {screenPickerSources.windows.length > 0 && (
                  <div className="space-y-2">
                    <div className="text-[11px] font-semibold uppercase tracking-wider text-spatial-muted">
                      Open Windows
                    </div>
                    <div className="grid grid-cols-2 sm:grid-cols-3 gap-2.5">
                      {screenPickerSources.windows.map((w) => (
                        <button
                          key={w.id}
                          type="button"
                          onClick={() => void handleCaptureSelectedSource('window', w.id)}
                          className="text-left rounded-2xl vision-field p-2 hover:ring-2 hover:ring-spatial-teal transition-all space-y-1.5"
                        >
                          {w.thumbnailDataUrl ? (
                            <img
                              src={w.thumbnailDataUrl}
                              alt={w.name}
                              className="w-full h-20 rounded-xl object-cover bg-black/30"
                            />
                          ) : (
                            <div className="w-full h-20 rounded-xl bg-black/25 flex items-center justify-center">
                              <Camera className="w-5 h-5 text-spatial-muted" />
                            </div>
                          )}
                          <div className="text-[11px] font-medium text-spatial-ink truncate px-0.5">{w.name}</div>
                        </button>
                      ))}
                    </div>
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
