import { contextBridge, ipcRenderer } from 'electron';

export interface BackgroundTaskPayload {
  active: boolean;
  title?: string;
  detail?: string;
  progress?: number;
  status?: 'running' | 'done' | 'error';
}

export interface PickedFileResult {
  name?: string;
  path?: string;
  kind?: 'image' | 'document' | 'text';
  mimeType?: string;
  dataUrl?: string;
  dataBase64?: string;
  sizeBytes?: number;
  content?: string;
  truncated?: boolean;
  untrusted?: boolean;
  warning?: string;
  error?: string;
}

export interface NexusIPCBridge {
  system: {
    getSessionToken: () => Promise<string | null>;
    getBackendUrl: () => Promise<string | null>;
    getHealth: () => Promise<any>;
    getMetrics: () => Promise<any>;
    exitApp: () => void;
    minimizeApp: () => void;
    toggleMaximize: () => void;
    toggleCompanion: () => void;
    enterMiniMode: () => void;
    enterMainMode: () => void;
    setGenerationBusy: (busy: boolean) => void;
    getProcessMemory: () => Promise<{ total_working_set_mb: number; renderer_mb: number; total_private_mb: number; process_count: number }>;
    readClipboardText: () => Promise<string>;
    pickFileAndRead: () => Promise<PickedFileResult | null>;
    saveTextCopy: (payload: { defaultName?: string; content: string }) => Promise<{ ok: boolean; filePath?: string; canceled?: boolean; error?: string }>;
    pickFolder: () => Promise<string | null>;
    pickExecutable: () => Promise<{ displayName?: string; executablePath?: string; error?: string } | null>;
    openModelsFolder: () => Promise<string>;
    importGgufModel: () => Promise<{ fileName?: string; destPath?: string; error?: string } | null>;
    scanGgufModels: () => Promise<{
      modelsDir: string;
      files: Array<{ fileName: string; sourcePath: string; sizeGb: number; alreadyInModels: boolean }>;
    }>;
    copyGgufModel: (sourcePath: string) => Promise<{ fileName?: string; destPath?: string; error?: string }>;
    getModelRoles: () => Promise<Record<string, string>>;
    setModelRoles: (roles: Record<string, string>) => Promise<Record<string, string>>;
  };
  overlay: {
    show: () => void;
    hide: () => void;
    update: (payload: {
      mode?: 'observing' | 'controlling' | 'stopped' | 'approval';
      text?: string;
      box?: { x: number; y: number; width: number; height: number; label?: string } | null;
      click?: { x: number; y: number };
    }) => void;
    onUpdate: (callback: (payload: any) => void) => () => void;
  };
  companion: {
    onStateChange: (callback: (state: any) => void) => () => void;
    sendAction: (action: string, payload?: any) => void;
    setExpanded: (opts: boolean | { expanded: boolean; width?: number; height?: number }) => void;
    setTheme: (theme: 'light' | 'dark') => void;
    close: () => void;
    reportBackgroundTask: (task: BackgroundTaskPayload) => void;
    getFloatingState: () => Promise<any>;
    setFloatingEnabled: (enabled: boolean) => Promise<any>;
    toggleFloating: () => Promise<any>;
    showFloating: () => Promise<any>;
    hideFloating: () => Promise<any>;
    moveTo: (pos: { x?: number; y?: number; dx?: number; dy?: number }) => Promise<{ x: number; y: number; width: number; height: number }>;
    setLaunchOnStartup: (launchOnStartup: boolean) => Promise<any>;
    setFloatingShortcut: (shortcut: string) => Promise<any>;
    getVisionCapabilities: () => Promise<any>;
    captureListSources: () => Promise<any>;
    captureScreen: (req: { mode: 'display' | 'window'; sourceId: string }) => Promise<any>;
    captureStartRegion: () => Promise<any>;
    captureConfirm: (captureId: string, retentionMode?: 'single_turn' | 'session_until_cleared' | 'ttl_5m') => Promise<any>;
    captureSetRetention: (captureId: string, retentionMode: 'single_turn' | 'session_until_cleared' | 'ttl_5m') => Promise<any>;
    captureGetMeta: () => Promise<any>;
    captureDiscard: (captureId?: string) => Promise<any>;
    visionListModels: () => Promise<any>;
    visionAsk: (req: {
      captureId: string;
      prompt: string;
      requestId: string;
      modelName?: string;
      isExplicitConfirmation?: boolean;
      retentionMode?: 'single_turn' | 'session_until_cleared' | 'ttl_5m';
      history?: Array<{ role: 'user' | 'assistant'; content: string }>;
    }) => Promise<any>;
    visionStream: (req: {
      captureId: string;
      prompt: string;
      requestId: string;
      modelName?: string;
      isExplicitConfirmation?: boolean;
      retentionMode?: 'single_turn' | 'session_until_cleared' | 'ttl_5m';
      history?: Array<{ role: 'user' | 'assistant'; content: string }>;
    }) => Promise<any>;
    onVisionStreamEvent: (callback: (evt: any) => void) => () => void;
    visionStatus: (requestId: string, captureId?: string, captureGenerationSeq?: number) => Promise<any>;
    visionCancel: (requestId: string) => Promise<any>;
    runCommand: (command: string) => Promise<{
      ok: boolean;
      handled?: boolean;
      mode?: string;
      reply?: string;
      error?: string;
    }>;
    sendContextToChat: (req?: {
      captureId?: string;
      promptSummary?: string;
      answerSummary?: string;
    }) => Promise<any>;
  };
  regionSelect?: {
    submit: (region: { displayId: string; rx: number; ry: number; rw: number; rh: number }) => Promise<any>;
    cancel: () => Promise<any>;
  };
}

contextBridge.exposeInMainWorld('nexusAPI', {
  system: {
    getSessionToken: () => ipcRenderer.invoke('system:session-token'),
    getBackendUrl: () => ipcRenderer.invoke('system:backend-url'),
    getHealth: () => ipcRenderer.invoke('system:health'),
    getMetrics: () => ipcRenderer.invoke('system:metrics'),
    exitApp: () => ipcRenderer.send('app:exit'),
    minimizeApp: () => ipcRenderer.send('app:minimize'),
    toggleMaximize: () => ipcRenderer.send('app:toggle-maximize'),
    toggleCompanion: () => ipcRenderer.send('companion:toggle'),
    enterMiniMode: () => ipcRenderer.send('app:enter-mini-mode'),
    enterMainMode: () => ipcRenderer.send('app:enter-main-mode'),
    setGenerationBusy: (busy: boolean) => ipcRenderer.send('app:set-busy', Boolean(busy)),
    getProcessMemory: () => ipcRenderer.invoke('system:process-memory'),
    readClipboardText: () => ipcRenderer.invoke('system:read-clipboard'),
    pickFileAndRead: () => ipcRenderer.invoke('dialog:pick-file'),
    saveTextCopy: (payload: { defaultName?: string; content: string }) =>
      ipcRenderer.invoke('dialog:save-text-copy', payload),
    pickFolder: () => ipcRenderer.invoke('dialog:pick-folder'),
    pickExecutable: () => ipcRenderer.invoke('dialog:pick-executable'),
    openModelsFolder: () => ipcRenderer.invoke('system:open-models-folder'),
    importGgufModel: () => ipcRenderer.invoke('dialog:import-gguf'),
    scanGgufModels: () => ipcRenderer.invoke('system:scan-gguf-models'),
    copyGgufModel: (sourcePath: string) => ipcRenderer.invoke('system:copy-gguf-model', sourcePath),
    getModelRoles: () => ipcRenderer.invoke('system:get-model-roles'),
    setModelRoles: (roles: Record<string, string>) => ipcRenderer.invoke('system:set-model-roles', roles),
  },
  overlay: {
    show: () => ipcRenderer.send('overlay:show'),
    hide: () => ipcRenderer.send('overlay:hide'),
    update: (payload: any) => ipcRenderer.send('overlay:update', payload),
    onUpdate: (callback: (payload: any) => void) => {
      const listener = (_event: Electron.IpcRendererEvent, data: any) => callback(data);
      ipcRenderer.on('overlay:state-update', listener);
      return () => {
        ipcRenderer.removeListener('overlay:state-update', listener);
      };
    },
  },
  companion: {
    onStateChange: (callback: (state: any) => void) => {
      const listener = (_event: Electron.IpcRendererEvent, state: any) => callback(state);
      ipcRenderer.on('companion:state-update', listener);
      return () => {
        ipcRenderer.removeListener('companion:state-update', listener);
      };
    },
    sendAction: (action: string, payload?: any) => {
      ipcRenderer.send('companion:action', { action, payload });
    },
    setExpanded: (opts: boolean | { expanded: boolean; width?: number; height?: number }) => {
      if (typeof opts === 'boolean') {
        ipcRenderer.send('companion:resize', Boolean(opts));
      } else {
        ipcRenderer.send('companion:resize', {
          expanded: Boolean(opts?.expanded),
          width: opts?.width,
          height: opts?.height,
        });
      }
    },
    setTheme: (theme: 'light' | 'dark') => {
      if (theme === 'light' || theme === 'dark') {
        ipcRenderer.send('companion:set-theme', theme);
      }
    },
    close: () => {
      ipcRenderer.send('companion:close');
    },
    reportBackgroundTask: (task: BackgroundTaskPayload) => {
      ipcRenderer.send('companion:background-task', task);
    },
    getFloatingState: () => ipcRenderer.invoke('companion:get-state'),
    setFloatingEnabled: (enabled: boolean) => ipcRenderer.invoke('companion:set-enabled', Boolean(enabled)),
    toggleFloating: () => ipcRenderer.invoke('companion:toggle-floating'),
    showFloating: () => ipcRenderer.invoke('companion:show-floating'),
    hideFloating: () => ipcRenderer.invoke('companion:hide-floating'),
    moveTo: (pos: { x?: number; y?: number; dx?: number; dy?: number }) => ipcRenderer.invoke('companion:move', pos),
    setLaunchOnStartup: (launchOnStartup: boolean) =>
      ipcRenderer.invoke('companion:set-launch-on-startup', Boolean(launchOnStartup)),
    setFloatingShortcut: (shortcut: string) =>
      ipcRenderer.invoke('companion:set-shortcut', String(shortcut ?? '')),
    getVisionCapabilities: () => ipcRenderer.invoke('companion:vision-status'),
    captureListSources: () => ipcRenderer.invoke('companion:capture-sources'),
    captureScreen: (req: { mode: 'display' | 'window'; sourceId: string }) =>
      ipcRenderer.invoke('companion:capture-execute', req),
    captureStartRegion: () => ipcRenderer.invoke('companion:capture-start-region'),
    captureConfirm: (captureId: string, retentionMode?: 'single_turn' | 'session_until_cleared' | 'ttl_5m') =>
      ipcRenderer.invoke('companion:capture-confirm', { captureId, retentionMode }),
    captureSetRetention: (captureId: string, retentionMode: 'single_turn' | 'session_until_cleared' | 'ttl_5m') =>
      ipcRenderer.invoke('companion:capture-set-retention', { captureId, retentionMode }),
    captureGetMeta: () => ipcRenderer.invoke('companion:capture-get-meta'),
    captureDiscard: (captureId?: string) =>
      ipcRenderer.invoke('companion:capture-discard', { captureId }),
    visionListModels: () => ipcRenderer.invoke('companion:vision-models'),
    visionAsk: (req: {
      captureId: string;
      prompt: string;
      requestId: string;
      modelName?: string;
      isExplicitConfirmation?: boolean;
      retentionMode?: 'single_turn' | 'session_until_cleared' | 'ttl_5m';
      history?: Array<{ role: 'user' | 'assistant'; content: string }>;
    }) => ipcRenderer.invoke('companion:vision-ask', req),
    visionStream: (req: {
      captureId: string;
      prompt: string;
      requestId: string;
      modelName?: string;
      isExplicitConfirmation?: boolean;
      retentionMode?: 'single_turn' | 'session_until_cleared' | 'ttl_5m';
      history?: Array<{ role: 'user' | 'assistant'; content: string }>;
    }) => ipcRenderer.invoke('companion:vision-stream', req),
    onVisionStreamEvent: (callback: (evt: any) => void) => {
      const listener = (_event: Electron.IpcRendererEvent, evt: any) => callback(evt);
      ipcRenderer.on('companion:vision-stream-event', listener);
      return () => {
        ipcRenderer.removeListener('companion:vision-stream-event', listener);
      };
    },
    visionStatus: (requestId: string, captureId?: string, captureGenerationSeq?: number) =>
      ipcRenderer.invoke('companion:vision-request-status', { requestId, captureId, captureGenerationSeq }),
    visionCancel: (requestId: string) =>
      ipcRenderer.invoke('companion:vision-cancel', { requestId }),
    runCommand: (command: string) =>
      ipcRenderer.invoke('companion:run-command', String(command ?? '')),
    sendContextToChat: (req?: { captureId?: string; promptSummary?: string; answerSummary?: string }) =>
      ipcRenderer.invoke('companion:send-context-to-chat', req || {}),
  },
  regionSelect: {
    submit: (region: { displayId: string; rx: number; ry: number; rw: number; rh: number }) =>
      ipcRenderer.invoke('region-select:submit', region),
    cancel: () => ipcRenderer.invoke('region-select:cancel'),
  }
});
