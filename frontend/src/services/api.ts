import {
  Project,
  ProjectAdvisorResponse,
  DiscoverySession,
  DiscoveryQuestion,
  FileUndoBatch,
  EnabledFolderItem,
  FileSearchResponse,
  OrganizePreviewResponse,
  HardwareSetupStatusResponse,
  RoutinesResponse,
  SavedRoutineItem,
  RoutineStepItem,
  SkillManifest,
  InstalledSkillItem,
  SkillsListResponse,
  RemoteAccessStatusResponse,
  EmailNotifierStatusResponse,
  ProjectSpecification,
  MemoryItem,
  MemorySearchResponse,
  MemoryCandidateSuggestion,
  ResourceMetrics,
  ResourceLimits,
  ConversationSummary,
  ConversationDetail,
  ConversationSearchHit,
  NoteItem,
  WorkspaceTreeResponse,
  WorkspaceFileReadResponse,
  WorkspaceIntelligenceResponse,
  WorkspaceSymbolItem,
  ClipboardExplainResponse,
  ResearchRequestItem,
  Level2RouteResponse,
  Level2ActionLog,
  ActivityTimelineItem,
  CustomAllowlistApp,
  DesktopInspectResponse,
  DesktopWindowInfo,
  AIRouteDecision,
  ApprovalScope,
  FreeToolsCatalogResponse,
  ModelBenchmarkEntry,
  SelfQueryResponse,
  TaskAssignmentsResponse,
  VoiceSettings,
  VoiceSpeakResponse,
  VoiceStatus,
  VoiceTranscribeResponse
} from '../types';

const API_BASE = 'http://127.0.0.1:8765/api';

// In-memory session token & backend base fetched from Electron preload bridge (never persisted or bundled).
let cachedSessionToken: string | null = null;
let sessionTokenPromise: Promise<string | null> | null = null;
let cachedApiBase: string | null = null;
let apiBasePromise: Promise<string> | null = null;

async function resolveApiBase(): Promise<string> {
  if (cachedApiBase) return cachedApiBase;
  const getter = window.nexusAPI?.system?.getBackendUrl;
  if (!getter) return API_BASE;

  if (!apiBasePromise) {
    apiBasePromise = getter()
      .then((base) => {
        const cleaned = (base || '').trim().replace(/\/+$/, '');
        if (cleaned.startsWith('http://127.0.0.1:') || cleaned.startsWith('http://localhost:')) {
          cachedApiBase = `${cleaned}/api`;
          return cachedApiBase;
        }
        return API_BASE;
      })
      .catch(() => {
        apiBasePromise = null;
        return API_BASE;
      });
  }
  return apiBasePromise;
}

async function nexusFetch(url: string, options?: RequestInit): Promise<Response> {
  let targetUrl = url;
  if (url.startsWith(API_BASE)) {
    const dynamicBase = await resolveApiBase();
    targetUrl = `${dynamicBase}${url.slice(API_BASE.length)}`;
  }
  return fetch(targetUrl, options);
}

async function resolveSessionToken(): Promise<string | null> {
  if (cachedSessionToken) return cachedSessionToken;
  const getter = window.nexusAPI?.system?.getSessionToken;
  if (!getter) return null;

  if (!sessionTokenPromise) {
    sessionTokenPromise = getter()
      .then((token) => {
        if (token) cachedSessionToken = token;
        return token || null;
      })
      .catch(() => {
        sessionTokenPromise = null;
        return null;
      });
  }
  return sessionTokenPromise;
}

async function buildAuthHeaders(baseHeaders?: HeadersInit, extra?: Record<string, string>): Promise<Headers> {
  const headers = new Headers(baseHeaders);
  const token = await resolveSessionToken();
  if (token) {
    headers.set('X-NEXUS-Token', token);
  }
  if (extra) {
    for (const [k, v] of Object.entries(extra)) {
      headers.set(k, v);
    }
  }
  return headers;
}

async function safeFetch<T>(url: string, options?: RequestInit, fallback?: T): Promise<T> {
  try {
    const headers = await buildAuthHeaders(options?.headers);
    const res = await nexusFetch(url, { ...options, headers });
    if (!res.ok) {
      const data = await res.json().catch(() => ({}));
      const msg =
        typeof data?.detail === 'string'
          ? data.detail
          : typeof data?.error === 'string'
          ? data.error
          : '';
      throw new Error(msg ? `HTTP ${res.status}: ${msg}` : `HTTP ${res.status}`);
    }
    return await res.json();
  } catch (err) {
    if (fallback !== undefined) return fallback;
    throw err;
  }
}

export const api = {
  system: {
    getHealth: () =>
      safeFetch<{ status: string; service: string; version: string }>(
        `${API_BASE}/system/health`,
        undefined,
        { status: 'healthy', service: 'NEXUS Simulation', version: '1.0.0-phase1' }
      ),
    shutdown: async () => {
      const headers = await buildAuthHeaders(undefined, { 'X-NEXUS-Confirm': 'shutdown' });
      const res = await nexusFetch(`${API_BASE}/system/shutdown`, { method: 'POST', headers });
      if (!res.ok) throw new Error(`HTTP ${res.status}: Shutdown failed`);
      return await res.json();
    },
    selfQuery: async (message: string, inputSource: string = 'user_typed'): Promise<SelfQueryResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/system/self-query`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ message, input_source: inputSource })
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return await res.json();
    },
  },

  resources: {
    getMetrics: (): Promise<ResourceMetrics> =>
      safeFetch<ResourceMetrics>(
        `${API_BASE}/resources/metrics`,
        undefined,
        {
          cpu_percent: 12.4,
          ram_used_gb: 5.6,
          ram_total_gb: 15.7,
          ram_available_gb: 10.1,
          ram_load_percent: 36,
          status: 'normal',
          active_tasks_count: 0,
          can_start_heavy_task: true,
          timestamp: Date.now() / 1000
        }
      ),
    getLimits: (): Promise<ResourceLimits> =>
      safeFetch<ResourceLimits>(
        `${API_BASE}/resources/limits`,
        undefined,
        {
          max_cpu_percent: 80,
          min_ram_gb: 2.0,
          max_concurrent_tasks: 2,
          mute_resource_notifications: false,
          active_workers: []
        }
      ),
    updateLimits: async (limits: Partial<ResourceLimits>) => {
      const payload: Record<string, unknown> = {};
      if (limits.max_cpu_percent !== undefined) payload.max_cpu_percent = limits.max_cpu_percent;
      if (limits.min_ram_gb !== undefined) payload.min_ram_gb = limits.min_ram_gb;
      if (limits.max_concurrent_tasks !== undefined) payload.max_concurrent_tasks = limits.max_concurrent_tasks;
      if (limits.mute_resource_notifications !== undefined) {
        payload.mute_resource_notifications = limits.mute_resource_notifications;
      }
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/resources/limits`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload)
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(typeof data?.detail === 'string' ? data.detail : `HTTP ${res.status}`);
      }
      return data;
    }
  },

  discovery: {
    start: (title: string, initialPrompt: string, projectId?: string): Promise<DiscoverySession> =>
      safeFetch<DiscoverySession>(`${API_BASE}/discovery/start`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ title, initial_prompt: initialPrompt, project_id: projectId })
      }),
    submitAnswer: (
      sessionId: string,
      questionId: string,
      questionText: string,
      answerType: string,
      answerValue: any,
      isConfirmed: boolean = true
    ) =>
      safeFetch<any>(`${API_BASE}/discovery/answer`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          session_id: sessionId,
          question_id: questionId,
          question_text: questionText,
          answer_type: answerType,
          answer_value: answerValue,
          is_confirmed: isConfirmed
        })
      }),
    getSpec: (sessionId: string): Promise<ProjectSpecification> =>
      safeFetch<ProjectSpecification>(`${API_BASE}/discovery/spec/${sessionId}`)
  },

  memory: {
    list: (category?: string, projectId?: string, query?: string): Promise<MemoryItem[]> => {
      const params = new URLSearchParams();
      if (category) params.append('category', category);
      if (projectId) params.append('project_id', projectId);
      if (query) params.append('query', query);
      return safeFetch<MemoryItem[]>(`${API_BASE}/memory/list?${params.toString()}`, undefined, []);
    },
    add: async (item: { category: string; key: string; content: string; project_id?: string; source?: string }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/memory/add`, {
        method: 'POST',
        headers,
        body: JSON.stringify(item)
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    update: async (id: string, content: string, confidence: number = 1.0) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/memory/${encodeURIComponent(id)}`, {
        method: 'PUT',
        headers,
        body: JSON.stringify({ content, confidence })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    searchHybrid: async (
      query: string,
      category?: string,
      projectId?: string,
      useSemantic: boolean = true
    ): Promise<MemorySearchResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/memory/search`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          query,
          category: category || null,
          project_id: projectId || null,
          use_semantic: useSemantic,
          limit: 30
        })
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return await res.json();
    },
    indexActive: async (): Promise<{ total: number; indexed: number; skipped: number }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/memory/index-active`, { method: 'POST', headers });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return await res.json();
    },
    suggestExtract: async (text: string): Promise<{ candidates: MemoryCandidateSuggestion[] }> =>
      safeFetch<{ candidates: MemoryCandidateSuggestion[] }>(
        `${API_BASE}/memory/suggest-extract`,
        {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ text })
        },
        { candidates: [] }
      ),
    delete: (id: string) =>
      safeFetch<any>(`${API_BASE}/memory/${id}`, { method: 'DELETE' })
  },

  projects: {
    list: (): Promise<Project[]> => safeFetch<Project[]>(`${API_BASE}/projects/list`, undefined, []),
    create: (name: string, description: string, initialSpec?: any): Promise<Project> =>
      safeFetch<Project>(`${API_BASE}/projects/create`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name, description, initial_spec: initialSpec })
      }),
    approve: (id: string) =>
      safeFetch<any>(`${API_BASE}/projects/${id}/approve`, { method: 'POST' }),
    advise: async (payload: {
      idea: string;
      answers?: Record<string, string>;
      follow_up_question?: string;
      constraints?: string;
      model_name?: string;
      use_ai?: boolean;
    }): Promise<ProjectAdvisorResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/projects/advise`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
  },

  ai: {
    getStatus: () => safeFetch<any>(`${API_BASE}/ai/status`),
    getCatalog: () => safeFetch<any>(`${API_BASE}/ai/catalog`),
    routeDecision: async (payload: {
      prompt: string;
      current_model: string;
      auto_routing: boolean;
      active_tab?: string;
      has_code_context?: boolean;
    }): Promise<AIRouteDecision> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/route-decision`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload)
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return await res.json();
    },
    getBenchmarks: () =>
      safeFetch<{ benchmarks: Record<string, ModelBenchmarkEntry>; models: any[]; task_definitions: any[] }>(
        `${API_BASE}/ai/benchmarks`,
        undefined,
        { benchmarks: {}, models: [], task_definitions: [] }
      ),
    runBenchmarks: async (modelNames?: string[]) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/benchmarks/run`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ model_names: modelNames || null })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    getTaskAssignments: (): Promise<TaskAssignmentsResponse> =>
      safeFetch<TaskAssignmentsResponse>(`${API_BASE}/ai/task-assignments`, undefined, {
        saved: { mode: 'auto', assignments: {}, reasons: {}, updated_at: null },
        recommended_auto: { mode: 'auto', assignments: {}, reasons: {} },
        task_definitions: [],
        models: []
      }),
    saveTaskAssignments: async (
      mode: 'auto' | 'manual',
      assignments?: Record<string, string>
    ): Promise<TaskAssignmentsResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/task-assignments`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ mode, assignments: assignments || {} })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    getSetupStatus: async (): Promise<HardwareSetupStatusResponse> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/ai/setup/status`, { headers });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    dismissSetup: async (dismissed: boolean = true): Promise<{ setup_dismissed: boolean }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/setup/dismiss`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ dismissed })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    confirmSetupIntent: async (
      action: 'pull' | 'update' | 'remove',
      modelTag: string
    ): Promise<any> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/setup/confirm-intent`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ action, model_tag: modelTag })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    pullSetupModel: async (
      modelTag: string,
      confirmLicense: boolean,
      runBenchmark: boolean = true,
      confirmationToken?: string
    ): Promise<any> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/setup/pull`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          model_tag: modelTag,
          confirm_license: confirmLicense,
          confirmation_token: confirmationToken,
          run_benchmark: runBenchmark
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    updateSetupModel: async (
      modelTag: string,
      confirmOverwrite: boolean,
      confirmationToken: string
    ): Promise<any> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/setup/update`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          model_tag: modelTag,
          confirm_overwrite: confirmOverwrite,
          confirmation_token: confirmationToken
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    removeSetupModel: async (
      modelTag: string,
      confirmTag: string,
      confirmDelete: boolean,
      confirmationToken: string
    ): Promise<any> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/setup/remove`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          model_tag: modelTag,
          confirm_tag: confirmTag,
          confirm_delete: confirmDelete,
          confirmation_token: confirmationToken
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    getQuarantineStatus: async (recheck: boolean = false): Promise<any> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/ai/quarantine?recheck=${recheck ? 'true' : 'false'}`, { headers });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    switchModel: async (modelName: string, isExplicitConfirmation: boolean = false) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/switch`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          model_name: modelName,
          is_explicit_confirmation: isExplicitConfirmation
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(data.detail || `HTTP ${res.status}: Switch failed`);
      }
      return data;
    },
    askVisionImage: async (payload: {
      dataUrl: string;
      prompt: string;
      modelName: string;
      requestId: string;
    }): Promise<any> => {
      const blob = await fetch(payload.dataUrl).then((r) => r.blob());
      const form = new FormData();
      form.append('image', blob, 'attachment.png');
      form.append('prompt', payload.prompt);
      form.append('model_name', payload.modelName);
      form.append('request_id', payload.requestId);
      form.append('capture_mode', 'attachment');
      form.append('is_explicit_confirmation', 'true');
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/ai/vision/ask`, {
        method: 'POST',
        headers,
        body: form,
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(data?.detail || data?.error || `HTTP ${res.status}: Vision request failed`);
      }
      return data;
    },
    unloadModel: async (modelName: string, confirmExternalUnload: boolean = false) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/unload`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          model_name: modelName,
          confirm_external_unload: confirmExternalUnload
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(data.detail || `HTTP ${res.status}: Unload failed`);
      }
      return data;
    },
    setProviderMode: async (mode: 'auto' | 'embedded' | 'ollama' | 'mock') => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/ai/mode`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ mode }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(data?.detail || `HTTP ${res.status}: Mode switch failed`);
      }
      return data;
    },
    chat: (
      messages: { role: string; content: string }[],
      modelName?: string,
      isExplicitConfirmation: boolean = false
    ) =>
      safeFetch<any>(`${API_BASE}/ai/chat`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          messages,
          model_name: modelName,
          is_explicit_confirmation: isExplicitConfirmation
        })
      }),
    streamChat: async (
      messages: { role: string; content: string }[],
      onChunk: (chunk: {
        token: string;
        done: boolean;
        model?: string;
        role?: string;
        provider?: string;
        is_mock?: boolean;
        error?: string;
        tokens_per_second?: number;
        eval_count?: number;
        truncated?: boolean;
      }) => void,
      modelName: string = 'gemma3:1b',
      signal?: AbortSignal,
      isExplicitConfirmation: boolean = false
    ): Promise<void> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const response = await nexusFetch(`${API_BASE}/ai/stream`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          messages,
          model_name: modelName,
          is_explicit_confirmation: isExplicitConfirmation
        }),
        signal
      });

      if (!response.ok) {
        throw new Error(`HTTP ${response.status}: Streaming error`);
      }

      const reader = response.body?.getReader();
      if (!reader) throw new Error('Response stream unavailable');

      const decoder = new TextDecoder('utf-8');
      let buffer = '';

      while (true) {
        const { value, done } = await reader.read();
        if (done) break;

        buffer += decoder.decode(value, { stream: true });
        const lines = buffer.split('\n');
        buffer = lines.pop() || '';

        for (const line of lines) {
          const trimmed = line.trim();
          if (trimmed.startsWith('data:')) {
            const dataStr = trimmed.slice(5).trim();
            if (dataStr) {
              try {
                const parsed = JSON.parse(dataStr);
                onChunk(parsed);
              } catch (_) {}
            }
          }
        }
      }
    },
    getHardware: () => safeFetch<any>(`${API_BASE}/ai/hardware`),
    getModels: () => safeFetch<any[]>(`${API_BASE}/ai/models`, undefined, [])
  },

  conversations: {
    list: (limit: number = 50): Promise<ConversationSummary[]> =>
      safeFetch<ConversationSummary[]>(`${API_BASE}/conversations?limit=${limit}`, undefined, []),
    search: (query: string, limit: number = 25): Promise<ConversationSearchHit[]> => {
      const params = new URLSearchParams({ q: query, limit: String(limit) });
      return safeFetch<ConversationSearchHit[]>(`${API_BASE}/conversations/search?${params.toString()}`, undefined, []);
    },
    get: (id: string, branchId?: string): Promise<ConversationDetail> => {
      const qs = branchId ? `?branch_id=${encodeURIComponent(branchId)}` : '';
      return safeFetch<ConversationDetail>(`${API_BASE}/conversations/${encodeURIComponent(id)}${qs}`);
    },
    create: (title: string = 'New Chat', modelName?: string, projectId?: string): Promise<ConversationSummary> =>
      safeFetch<ConversationSummary>(`${API_BASE}/conversations`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ title, model_name: modelName, project_id: projectId })
      }),
    appendMessage: (
      conversationId: string,
      payload: {
        role: 'user' | 'assistant' | 'system';
        content: string;
        model_name?: string;
        provider?: string;
        tokens_per_second?: number;
        eval_count?: number;
        branch_id?: string;
        parent_message_id?: number;
        status?: string;
        context_meta?: Record<string, any>;
      }
    ) =>
      safeFetch<any>(`${API_BASE}/conversations/${encodeURIComponent(conversationId)}/messages`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload)
      }),
    editMessage: (conversationId: string, messageId: number | string, content: string) =>
      safeFetch<{
        conversation: ConversationDetail;
        new_branch_id: string;
        edited_message_id: number;
        superseded_count: number;
      }>(
        `${API_BASE}/conversations/${encodeURIComponent(conversationId)}/messages/${encodeURIComponent(String(messageId))}/edit`,
        {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ content })
        }
      ),
    regenerateMessage: (conversationId: string, messageId: number | string) =>
      safeFetch<{ conversation: ConversationDetail; active_branch_id: string }>(
        `${API_BASE}/conversations/${encodeURIComponent(conversationId)}/messages/${encodeURIComponent(String(messageId))}/regenerate`,
        { method: 'POST' }
      ),
    deleteMessage: (conversationId: string, messageId: number | string) =>
      safeFetch<{ status: string; message_id: number; conversation: ConversationDetail }>(
        `${API_BASE}/conversations/${encodeURIComponent(conversationId)}/messages/${encodeURIComponent(String(messageId))}`,
        { method: 'DELETE' }
      ),
    selectBranch: (conversationId: string, branchId: string) =>
      safeFetch<ConversationDetail>(
        `${API_BASE}/conversations/${encodeURIComponent(conversationId)}/branches/${encodeURIComponent(branchId)}/select`,
        { method: 'POST' }
      ),
    update: (conversationId: string, payload: { title?: string; archived?: boolean }) =>
      safeFetch<ConversationSummary>(`${API_BASE}/conversations/${encodeURIComponent(conversationId)}`, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload)
      }),
    delete: (conversationId: string) =>
      safeFetch<any>(`${API_BASE}/conversations/${encodeURIComponent(conversationId)}`, {
        method: 'DELETE'
      })
  },

  notes: {
    list: (kind?: string, includeDone: boolean = true): Promise<NoteItem[]> => {
      const params = new URLSearchParams();
      if (kind) params.append('kind', kind);
      params.append('include_done', String(includeDone));
      return safeFetch<NoteItem[]>(`${API_BASE}/notes?${params.toString()}`, undefined, []);
    },
    getDue: (nowIso?: string): Promise<NoteItem[]> => {
      const params = new URLSearchParams();
      if (nowIso) params.append('now_iso', nowIso);
      return safeFetch<NoteItem[]>(`${API_BASE}/notes/due?${params.toString()}`, undefined, []);
    },
    create: (payload: { kind: 'note' | 'todo' | 'reminder'; title: string; content?: string; remind_at?: string }) =>
      safeFetch<NoteItem>(`${API_BASE}/notes`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload)
      }),
    update: (id: string, payload: { title?: string; content?: string; is_done?: boolean; remind_at?: string }) =>
      safeFetch<NoteItem>(`${API_BASE}/notes/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload)
      }),
    delete: (id: string) =>
      safeFetch<any>(`${API_BASE}/notes/${encodeURIComponent(id)}`, { method: 'DELETE' })
  },

  workspace: {
    tree: async (rootPath: string): Promise<WorkspaceTreeResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/workspace/tree`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ root_path: rootPath })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    read: async (rootPath: string, relativePath: string): Promise<WorkspaceFileReadResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/workspace/read`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ root_path: rootPath, relative_path: relativePath })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    intelligence: async (rootPath: string, query: string = ''): Promise<WorkspaceIntelligenceResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/workspace/intelligence`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ root_path: rootPath, query, max_matches: 10 })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    symbols: async (
      rootPath: string,
      query: string = '',
      limit: number = 80
    ): Promise<{ symbols: WorkspaceSymbolItem[]; matching_files: string[]; scanned_files: number }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/workspace/symbols`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ root_path: rootPath, query, limit })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    explainClipboard: async (
      text: string,
      rootPath?: string,
      useAi: boolean = false
    ): Promise<ClipboardExplainResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/workspace/explain-clipboard`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          text,
          root_path: rootPath || null,
          use_ai: useAi,
          input_source: 'user_typed'
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    }
  },

  research: {
    list: (): Promise<ResearchRequestItem[]> =>
      safeFetch<ResearchRequestItem[]>(`${API_BASE}/research`, undefined, []),
    stageRequest: async (topic: string, targetUrl: string, mode: 'legal_research' | 'tech_research') => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/research/request`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ topic, target_url: targetUrl, mode })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data as ResearchRequestItem;
    },
    approve: async (id: string, useAiSummary: boolean = true) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/research/${encodeURIComponent(id)}/approve`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ approved: true, use_ai_summary: useAiSummary })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data as ResearchRequestItem;
    },
    deny: (id: string) =>
      safeFetch<ResearchRequestItem>(`${API_BASE}/research/${encodeURIComponent(id)}/deny`, {
        method: 'POST'
      }),
    delete: (id: string) =>
      safeFetch<any>(`${API_BASE}/research/${encodeURIComponent(id)}`, { method: 'DELETE' })
  },

  actions: {
    route: async (message: string, inputSource: string = 'user_typed'): Promise<Level2RouteResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/route`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ message, input_source: inputSource })
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return await res.json();
    },
    executePlan: async (
      planId: string,
      approved: boolean,
      editedQuery?: string,
      scope: ApprovalScope = 'once'
    ): Promise<Level2RouteResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/execute-plan`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ plan_id: planId, approved, edited_query: editedQuery, scope })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    confirmSuggestion: async (action: string, target: string): Promise<Level2RouteResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/confirm-suggestion`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ action, target })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    logs: (limit: number = 50): Promise<Level2ActionLog[]> =>
      safeFetch<Level2ActionLog[]>(`${API_BASE}/actions/logs?limit=${limit}`, undefined, []),
    timeline: (limit: number = 100): Promise<ActivityTimelineItem[]> =>
      safeFetch<ActivityTimelineItem[]>(`${API_BASE}/actions/timeline?limit=${limit}`, undefined, []),
    undoTimelineEvent: async (
      eventId: number
    ): Promise<{ undone: boolean; event_id: number; undo_kind?: string; reply: string }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/actions/timeline/${eventId}/undo`, {
        method: 'POST',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    allowlist: (): Promise<{
      apps: { id: string; display: string; custom?: boolean }[];
      custom_apps?: CustomAllowlistApp[];
      folders: string[];
      trusted_hosts?: { session: string[]; always: string[] };
    }> =>
      safeFetch(`${API_BASE}/actions/allowlist`, undefined, {
        apps: [],
        custom_apps: [],
        folders: [],
        trusted_hosts: { session: [], always: [] }
      }),
    revokeTrustedHost: async (host: string) => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/actions/trusted-hosts/${encodeURIComponent(host)}`, {
        method: 'DELETE',
        headers
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return await res.json();
    },
    addCustomApp: async (displayName: string, executablePath: string, aliases?: string[]): Promise<CustomAllowlistApp> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/allowlist/add`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          display_name: displayName,
          executable_path: executablePath,
          aliases: aliases || []
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    removeCustomApp: async (appId: string) => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/actions/allowlist/${encodeURIComponent(appId)}`, {
        method: 'DELETE',
        headers
      });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return await res.json();
    },
    undoBatches: (limit: number = 20): Promise<FileUndoBatch[]> =>
      safeFetch<FileUndoBatch[]>(`${API_BASE}/actions/undo/batches?limit=${limit}`, undefined, []),
    undoBatch: async (batchId: string): Promise<{ undone: boolean; restored_count: number; reply: string }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/actions/undo/${encodeURIComponent(batchId)}`, {
        method: 'POST',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    desktopWindows: (limit: number = 25): Promise<DesktopWindowInfo[]> =>
      safeFetch<DesktopWindowInfo[]>(`${API_BASE}/actions/desktop/windows?limit=${limit}`, undefined, []),
    desktopInspect: async (hwnd: number): Promise<DesktopInspectResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/desktop/inspect`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ hwnd })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    desktopStage: async (payload: {
      hwnd: number;
      action: 'focus_window' | 'invoke_control' | 'set_control_text';
      control_name?: string;
      text?: string;
    }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/desktop/stage`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },

    organizePreview: async (payload: {
      folder_key: string;
      group_by?: 'type' | 'date';
      filter_keyword?: string;
      target_subfolder?: string;
    }): Promise<OrganizePreviewResponse> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/actions/organize/preview`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },

    organizeExecute: async (planId: string, approved = true) => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/actions/organize/execute`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ plan_id: planId, approved })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    benchmark: async (): Promise<any> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/voice/benchmark`, {
        method: 'POST',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },

    routines: (): Promise<RoutinesResponse> =>
      safeFetch<RoutinesResponse>(`${API_BASE}/actions/routines`, undefined, { routines: [], suggestions: [] }),

    approveRoutine: async (payload: {
      name: string;
      steps: RoutineStepItem[];
      time_bucket?: string;
      pattern_key?: string;
    }): Promise<SavedRoutineItem> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/routines/approve`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },

    dismissRoutine: async (patternKey: string, name?: string, timeBucket?: string) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/routines/dismiss`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          pattern_key: patternKey,
          name: name || 'Dismissed Routine',
          time_bucket: timeBucket || 'anytime'
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },

    runRoutine: async (routineId: string): Promise<{ executed: boolean; reply: string }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/actions/routines/${encodeURIComponent(routineId)}/run`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ approved: true, input_source: 'user_typed' })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },

    deleteRoutine: async (routineId: string): Promise<{ removed: boolean }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/actions/routines/${encodeURIComponent(routineId)}`, {
        method: 'DELETE',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    }
  },

  freeTools: {
    catalog: (): Promise<FreeToolsCatalogResponse> =>
      safeFetch<FreeToolsCatalogResponse>(`${API_BASE}/free-tools/catalog`, undefined, { tools: [], key_slots: [] }),
    saveKey: async (slot: string, apiKey: string) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/free-tools/keys`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ slot, api_key: apiKey })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    query: async (toolId: string, query: string): Promise<{ tool: string; title: string; summary: string; source_url: string }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/free-tools/query`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ tool_id: toolId, query })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    }
  },

  voice: {
    getProfiles: async (): Promise<{ profiles: Array<{ id: string; label: string }>; cloning_allowed?: boolean }> =>
      safeFetch(`${API_BASE}/voice/profiles`, undefined, { profiles: [], cloning_allowed: false }),
    status: (): Promise<VoiceStatus> =>
      safeFetch<VoiceStatus>(`${API_BASE}/voice/status`, undefined, {
        mode: 'push_to_talk_only',
        passive_listening: false,
        voice_enabled: false,
        voice_cloning_enabled: false,
        is_speaking: false,
        is_transcribing: false,
        last_stt_ms: null,
        last_tts_ms: null,
        last_stt_engine: null,
        last_tts_engine: null,
        limits: { max_audio_bytes: 10 * 1024 * 1024, max_text_chars: 1500 },
        engines: {
          stt: { ready: false, active_engine: null, installed_engines: [] },
          tts: { ready: false, active_engine: null, installed_engines: [] }
        },
        profiles: [],
        settings: {
          voice_enabled: false,
          tts_enabled: false,
          speak_main_chat: false,
          stt_model: 'base',
          tts_rate: 185,
          preferred_tts: 'auto',
          voice_profile: 'female_nova',
          voice_cloning_enabled: false
        }
      }),
    updateSettings: async (settings: Partial<VoiceSettings>) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/voice/settings`, {
        method: 'POST',
        headers,
        body: JSON.stringify(settings)
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data as { status: string; settings: VoiceSettings; voice: VoiceStatus };
    },
    transcribe: async (audioBlob: Blob, filename: string = 'recording.wav', language?: string): Promise<VoiceTranscribeResponse> => {
      const form = new FormData();
      form.append('file', audioBlob, filename);
      form.append('input_source', 'voice_user');
      if (language) form.append('language', language);
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/voice/transcribe`, {
        method: 'POST',
        headers,
        body: form
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    speak: async (text: string, source: 'voice' | 'main_chat' = 'voice', force: boolean = false): Promise<VoiceSpeakResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/voice/speak`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ text, source, force })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    stop: async (): Promise<{ stopped: boolean }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/voice/stop`, {
        method: 'POST',
        headers
      });
      const data = await res.json().catch(() => ({ stopped: false }));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    },
    benchmark: async (): Promise<any> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/voice/benchmark`, {
        method: 'POST',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data.detail || `HTTP ${res.status}`);
      return data;
    }
  },

  skills: {
    list: (): Promise<SkillsListResponse> =>
      safeFetch<SkillsListResponse>(`${API_BASE}/skills`, undefined, {
        skills: [],
        templates: [],
        schema_version: 1,
        arbitrary_code_plugins_allowed: false,
        sandbox_notice: 'Declarative allowlisted skills only.'
      }),
    install: async (manifest: SkillManifest, approved: boolean = true): Promise<InstalledSkillItem> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/install`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ manifest, approved, input_source: 'user_typed' })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    toggle: async (skillId: string, enabled: boolean): Promise<InstalledSkillItem> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/${encodeURIComponent(skillId)}/toggle`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ enabled })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    runAction: async (skillId: string, actionId: string): Promise<{ executed: boolean; reply: string }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/${encodeURIComponent(skillId)}/run`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ action_id: actionId, approved: true, input_source: 'user_typed' })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    uninstall: async (skillId: string): Promise<{ uninstalled: boolean }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/skills/${encodeURIComponent(skillId)}`, {
        method: 'DELETE',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    }
  },

  remote: {
    status: (): Promise<RemoteAccessStatusResponse> =>
      safeFetch<RemoteAccessStatusResponse>(`${API_BASE}/remote/status`, undefined, {
        enabled: false,
        warning: 'Remote access is OFF by default.',
        tailscale_ip: '',
        detected_tailscale_ips: [],
        browser_profile_path: '',
        browser_profile_note: '',
        session_unlocked: true,
        sqlcipher: { sqlcipher_driver_installed: false, encrypted_backup_available: true, note: '' },
        devices: [],
        approvals: [],
        audit_logs: []
      }),
    setConfig: async (payload: {
      enabled: boolean;
      tailscale_ip?: string;
      browser_profile_path?: string;
      confirm_risk: boolean;
    }): Promise<RemoteAccessStatusResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/remote/config`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload)
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    disableNow: async () => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/remote/disable-now`, { method: 'POST', headers });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    createQr: async (port: number = 8765): Promise<{ pair_id: string; pairing_code: string; pairing_url: string; qr_svg: string; expires_in_sec: number }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/remote/pair/qr`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ port })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    revokeDevice: async (deviceId: string) => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/remote/devices/${encodeURIComponent(deviceId)}/revoke`, {
        method: 'POST',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    encryptBackup: async (passphrase: string): Promise<{ exported: boolean; backup_name: string }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/remote/db/encrypt-backup`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ passphrase })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    }
  },

  files: {
    extractText: async (payload: {
      filename: string;
      dataBase64: string;
      maxChars?: number;
    }): Promise<{
      ok: boolean;
      filename?: string;
      kind?: string;
      text?: string;
      char_count?: number;
      returned_chars?: number;
      page_count?: number | null;
      truncated?: boolean;
      scanned_or_empty?: boolean;
      error?: string;
    }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/files/extract-text`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          filename: payload.filename,
          data_base64: payload.dataBase64,
          max_chars: payload.maxChars ?? 40000,
        }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        return { ok: false, error: data?.detail || data?.error || `HTTP ${res.status}` };
      }
      return data;
    },
    listFolders: async (): Promise<EnabledFolderItem[]> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/files/folders`, { headers });
      const data = await res.json().catch(() => []);
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return Array.isArray(data) ? data : [];
    },

    toggleFolder: async (
      folderKey: string,
      enabled: boolean,
      contentIndexEnabled?: boolean
    ): Promise<EnabledFolderItem> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/files/folders/toggle`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          folder_key: folderKey,
          enabled,
          ...(contentIndexEnabled !== undefined ? { content_index_enabled: contentIndexEnabled } : {})
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },

    addFolder: async (folderPath: string, displayName?: string): Promise<EnabledFolderItem> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/files/folders/add`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          folder_path: folderPath,
          ...(displayName ? { display_name: displayName } : {})
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },

    setContentIndex: async (folderId: string, contentIndexEnabled: boolean): Promise<EnabledFolderItem> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/files/folders/${encodeURIComponent(folderId)}/content-index`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ content_index_enabled: contentIndexEnabled })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },

    removeFolder: async (folderId: string): Promise<{ removed: boolean }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/files/folders/${encodeURIComponent(folderId)}`, {
        method: 'DELETE',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },

    indexFolder: async (
      folderId: string
    ): Promise<{ indexed_files: number; skipped_secrets: number; display_name: string }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/files/index/${encodeURIComponent(folderId)}`, {
        method: 'POST',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },

    search: async (payload: {
      query?: string;
      file_type?: string;
      folder_id?: string;
      min_size_kb?: number;
      max_size_kb?: number;
      modified_after?: string;
      modified_before?: string;
      use_content_index?: boolean;
      limit?: number;
    }): Promise<FileSearchResponse> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/files/search`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload)
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    }
  },

  email: {
    status: (): Promise<EmailNotifierStatusResponse> =>
      safeFetch<EmailNotifierStatusResponse>(`${API_BASE}/email/status`, undefined, {
        enabled: false,
        provider_preset: 'gmail_app_password',
        imap_host: 'imap.gmail.com',
        imap_port: 993,
        username: '',
        webmail_base_url: 'https://mail.google.com/mail/u/0/#search/',
        company_domains: [],
        payment_keywords: [],
        last_sync_at: null,
        last_error: '',
        has_app_password: false,
        vault_available: true,
        read_only: true,
        stores_body: false,
        google_policy_note: '',
        unread_count: 0,
        notifications: []
      }),
    saveConfig: async (payload: {
      enabled: boolean;
      provider_preset?: string;
      imap_host?: string;
      imap_port?: number;
      username: string;
      app_password?: string;
      webmail_base_url?: string;
      company_domains?: string[];
      payment_keywords?: string[];
      confirm_risk: boolean;
    }): Promise<EmailNotifierStatusResponse> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/email/config`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    syncNow: async (
      maxMessages: number = 25
    ): Promise<{ checked: number; scan_mode?: string; new_count: number; status: EmailNotifierStatusResponse }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/email/sync`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ max_messages: maxMessages, input_source: 'user_typed' })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    markSeen: async (notificationId: string): Promise<{ marked_seen: boolean; id: string }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/email/notifications/${encodeURIComponent(notificationId)}/seen`, {
        method: 'POST',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    },
    clearCredentials: async (): Promise<{ removed: boolean; status: EmailNotifierStatusResponse }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/email/credentials?input_source=user_typed`, {
        method: 'DELETE',
        headers
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || `HTTP ${res.status}`);
      return data;
    }
  },
  computer: {
    status: async (): Promise<{
      enabled: boolean;
      emergency_stopped: boolean;
      screen_width: number;
      screen_height: number;
      foreground_window: { hwnd: number; pid: number; title: string; exe_name: string; blocked: boolean } | null;
      backend: string;
    }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/computer/status`, { headers });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    setEnabled: async (enabled: boolean) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/computer/enable`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ enabled }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    emergencyStop: async () => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/computer/emergency-stop`, { method: 'POST', headers });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    resetStop: async () => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/computer/reset-stop`, { method: 'POST', headers });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    act: async (
      command:
        | { MouseMove: { x: number; y: number } }
        | { MouseClick: { x: number; y: number; button: 'Left' | 'Right' | 'Middle' } }
        | { MouseDoubleClick: { x: number; y: number } }
        | { MouseScroll: { delta_y: number } }
        | { TypeText: { text: string } }
        | { Hotkey: { keys: string[] } },
      opts?: { explicitConfirm?: boolean; allowUnfamiliarApp?: boolean; idempotencyKey?: string }
    ): Promise<{ ok: boolean; target_window?: string; target_exe?: string; error?: string }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/computer/act`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          command,
          input_source: 'UserTyped',
          explicit_confirm: Boolean(opts?.explicitConfirm),
          allow_unfamiliar_app: opts?.allowUnfamiliarApp ?? true,
          idempotency_key: opts?.idempotencyKey ?? '',
        }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.error || data?.detail || `HTTP ${res.status}`);
      return data;
    },
  },
  orchestrator: {
    run: async (
      message: string,
      opts?: { inputSource?: 'user_typed'; startUrl?: string; maxBrowserSteps?: number }
    ): Promise<{
      handled: boolean;
      layer: 'gateway_blocked' | 'desktop_input' | 'browser_cdp' | 'fast_router' | 'chat';
      ok: boolean;
      mode?: string;
      reply: string;
      plan_id?: string;
      needs_confirmation: boolean;
      computer_command?: any;
      final_url?: string;
      final_title?: string;
      steps: Array<{ layer: string; action: string; target: string; verified: boolean; detail: string }>;
      raw?: Level2RouteResponse;
    }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/orchestrator/run`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          message,
          input_source: opts?.inputSource ?? 'user_typed',
          start_url: opts?.startUrl ?? null,
          max_browser_steps: opts?.maxBrowserSteps ?? 6,
        }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
  },
  learning: {
    list: async (): Promise<{
      corrections: Array<{
        id: number;
        kind: 'phrase_fix' | 'query_alias' | 'instruction';
        wrong_text: string;
        right_text: string;
        service: string;
        use_count: number;
      }>;
    }> => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/learning/corrections`, { headers });
      const data = await res.json().catch(() => ({ corrections: [] }));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    save: async (payload: {
      kind?: 'phrase_fix' | 'query_alias' | 'instruction';
      wrong_text?: string;
      right_text: string;
      service?: string;
    }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/learning/corrections`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    remove: async (id: number) => {
      const headers = await buildAuthHeaders();
      const res = await nexusFetch(`${API_BASE}/learning/corrections/${id}`, {
        method: 'DELETE',
        headers,
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
  },
  experience: {
    listTasks: async (limit = 20) =>
      safeFetch<{ stats: any; tasks: any[] }>(`${API_BASE}/experience/tasks?limit=${limit}`),
    listRules: async () =>
      safeFetch<{ rules: any[] }>(`${API_BASE}/experience/rules`),
    submitFeedback: async (taskId: string, message: string) =>
      safeFetch<any>(`${API_BASE}/experience/feedback`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ task_id: taskId, message }),
      }),
    toggleRule: async (id: number, enabled: boolean) =>
      safeFetch<any>(`${API_BASE}/experience/rules/${id}`, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ enabled }),
      }),
    deleteRule: async (id: number) =>
      safeFetch<any>(`${API_BASE}/experience/rules/${id}`, { method: 'DELETE' }),
    deleteTask: async (taskId: string) =>
      safeFetch<any>(`${API_BASE}/experience/tasks/${encodeURIComponent(taskId)}`, { method: 'DELETE' }),
  },
  recovery: {
    list: async (limit = 20) =>
      safeFetch<any>(`${API_BASE}/recovery?limit=${limit}`),
    undo: async (id: number) =>
      safeFetch<any>(`${API_BASE}/recovery/${id}/undo`, { method: 'POST' }),
  },
  workflows: {
    list: async () => safeFetch<any>(`${API_BASE}/workflows`),
    save: async (payload: {
      name: string;
      app_name: string;
      intent: string;
      steps: Array<{
        action: string;
        target: string;
        preferred_method?: string;
        fallback_method?: string;
        requires_fresh_approval?: boolean;
      }>;
    }) =>
      safeFetch<any>(`${API_BASE}/workflows`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      }),
    replay: async (
      id: number,
      params: Record<string, string> = {},
      idempotencyKey?: string
    ) =>
      safeFetch<any>(`${API_BASE}/workflows/${id}/replay`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          params,
          ...(idempotencyKey ? { idempotency_key: idempotencyKey } : {}),
        }),
      }),
    approveRun: async (runId: number, approvalToken: string) =>
      safeFetch<any>(`${API_BASE}/workflows/runs/${runId}/approve`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          approval_token: approvalToken,
        }),
      }),
    runs: async (id: number, limit: number = 10) =>
      safeFetch<any>(`${API_BASE}/workflows/${id}/runs?limit=${limit}`),
    recordFromTask: async (taskId: string, name: string, userConfirmed: boolean = true) =>
      safeFetch<any>(`${API_BASE}/workflows/record-from-task`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          task_id: taskId,
          name,
          user_confirmed: userConfirmed,
        }),
      }),
    remove: async (id: number) =>
      safeFetch<any>(`${API_BASE}/workflows/${id}`, {
        method: 'DELETE',
      }),
  },
  rustAi: {
    enhancePrompt: async (
      prompt: string,
      preferredModel?: string,
      useSmallModel: boolean = false
    ): Promise<{
      original_prompt: string;
      enhanced_prompt: string;
      steps: string[];
      is_action_prompt: boolean;
      model_selection: {
        is_action_prompt: boolean;
        enhancer_model: string | null;
        executor_model: string | null;
        executor_param_billions: number | null;
        meets_3b_minimum: boolean;
        auto_switched: boolean;
        reason: string;
      };
      used_small_model: boolean;
      advisory_only: boolean;
      engine: string;
    }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/rust/ai/enhance-prompt`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          prompt,
          preferred_model: preferredModel ?? null,
          use_small_model: useSmallModel,
        }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
  },
  universalSkills: {
    profiles: async (): Promise<{
      profiles: Array<{
        id: string;
        display_name: string;
        aliases: string[];
        channel: 'uia_desktop' | 'browser_cdp';
        capabilities: Array<'search_and_select' | 'tab_management' | 'url_navigation' | 'text_entry' | 'read_and_explain' | 'ui_control'>;
      }>;
    }> =>
      safeFetch(`${API_BASE}/skills/profiles`, undefined, { profiles: [] }),
    appMaps: async (): Promise<{
      app_maps: Array<{
        schema_version: number;
        id: string;
        display_name: string;
        aliases: string[];
        channel: string;
        url_pattern?: string | null;
        modules: Array<{ id: string; description: string }>;
        safe_actions: Array<{ skill: string; verify: string }>;
        blocked_actions: string[];
      }>;
    }> =>
      safeFetch(`${API_BASE}/skills/app-maps`, undefined, { app_maps: [] }),
    readAndExplain: async (payload: { app_id: string; question?: string; cdp_port?: number }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/read-and-explain`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok && data?.blocked === undefined) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    uiControl: async (payload: { app_id: string; control_id: string; cdp_port?: number }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/ui-control`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok && data?.blocked === undefined) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    searchAndSelect: async (payload: { app_id: string; query: string; cdp_port?: number }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/search-and-select`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok && !data?.steps) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    urlNavigation: async (payload: { app_id: string; url: string; new_tab?: boolean; target_id?: string; cdp_port?: number }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/url-navigation`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok && data?.blocked === undefined) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    tabManagement: async (payload: {
      app_id: string;
      action: 'list' | 'open' | 'switch' | 'close';
      url?: string;
      target_id?: string;
      query?: string;
      cdp_port?: number;
    }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/tab-management`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok && data?.blocked === undefined) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    textEntry: async (payload: { app_id: string; text: string; clear_first?: boolean }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/text-entry`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ ...payload, input_source: 'user_typed' }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok && !data?.steps) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    propose: async (goal: string, preferredModel?: string, slot?: 'router' | 'miniblob' | 'normal' | 'vision') => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/planner/propose-skill`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ goal, preferred_model: preferredModel ?? null, slot: slot ?? null }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    proposeRecipe: async (goal: string, preferredModel?: string, slot?: 'router' | 'miniblob' | 'normal' | 'vision') => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/planner/propose-recipe`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ goal, preferred_model: preferredModel ?? null, slot: slot ?? null }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    proposeChain: async (goal: string, preferredModel?: string, slot?: 'router' | 'miniblob' | 'normal' | 'vision') => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/planner/propose-chain`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ goal, preferred_model: preferredModel ?? null, slot: slot ?? null }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
    runChain: async (steps: any[], cdpPort?: number) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/skills/run-chain`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          steps,
          input_source: 'user_typed',
          ...(cdpPort ? { cdp_port: cdpPort } : {}),
        }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok && data?.blocked === undefined) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
  },
  models: {
    getSlots: async (): Promise<{ ok: boolean; config: any; telemetry: any[] }> =>
      safeFetch(`${API_BASE}/models/slots`, undefined, { ok: false, config: null, telemetry: [] }),
    saveSlots: async (config: any): Promise<{ ok: boolean; config?: any; error?: string }> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/models/slots`, {
        method: 'POST',
        headers,
        body: JSON.stringify(config),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.error || `HTTP ${res.status}`);
      return data;
    },
    resolveSlot: async (payload: {
      task_type: string;
      goal?: string;
      requested_slot?: 'router' | 'miniblob' | 'normal' | 'vision' | null;
      explicit_model_override?: string | null;
      has_image_attachment?: boolean;
      has_document_attachment?: boolean;
    }): Promise<any> => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/models/slots/resolve`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.error || `HTTP ${res.status}`);
      return data;
    },
  },
  learningLab: {
    report: async (): Promise<{
      total_input_records: number;
      buckets: {
        verified_success: number;
        verified_failure: number;
        unverified: number;
        rejected_unsafe: number;
      };
      redaction_count: number;
      deduplicated_count: number;
      sft_exportable_count: number;
      preference_pairs_count: number;
      readiness_summary: string;
    }> =>
      safeFetch(`${API_BASE}/learning-lab/report`, undefined, {
        total_input_records: 0,
        buckets: { verified_success: 0, verified_failure: 0, unverified: 0, rejected_unsafe: 0 },
        redaction_count: 0,
        deduplicated_count: 0,
        sft_exportable_count: 0,
        preference_pairs_count: 0,
        readiness_summary: 'No data loaded.',
      }),
    exportDataset: async (userConsent: boolean) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/learning-lab/export`, {
        method: 'POST',
        headers,
        body: JSON.stringify({ user_consent: userConsent }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(data?.detail || data?.error || `HTTP ${res.status}`);
      return data;
    },
  },
  session: {
    getState: async () => safeFetch<Record<string, any> | null>(`${API_BASE}/session/state`, undefined, null),
    update: async (payload: {
      surface?: 'chat' | 'voice' | 'miniblob' | 'orchestrator';
      role?: 'user' | 'assistant';
      text?: string;
      active_app?: string;
      window_title?: string;
      last_search_query?: string;
      active_chain_id?: string | null;
      status?: string;
      status_detail?: string | null;
    }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/session/update`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload),
      }).catch(() => null);
      if (!res || !res.ok) return null;
      return res.json().catch(() => null);
    },
    setGrounding: async (payload: {
      active_app?: string;
      window_title?: string;
      ui_summary: string;
      has_ephemeral_capture?: boolean;
    }) => {
      const headers = await buildAuthHeaders({ 'Content-Type': 'application/json' });
      const res = await nexusFetch(`${API_BASE}/session/grounding`, {
        method: 'POST',
        headers,
        body: JSON.stringify(payload),
      }).catch(() => null);
      if (!res || !res.ok) return null;
      return res.json().catch(() => null);
    },
  },
};
