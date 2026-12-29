import {
  app,
  BrowserWindow,
  clipboard,
  desktopCapturer,
  dialog,
  globalShortcut,
  ipcMain,
  Menu,
  nativeImage,
  screen,
  session,
  shell,
  Tray,
} from 'electron';
import crypto from 'crypto';
import os from 'os';
import path from 'path';
import fs from 'fs';
import zlib from 'zlib';
import { pathToFileURL } from 'url';
import { ProcessManager } from './processManager';
import {
  clampCompanionBounds,
  CompanionBounds,
  CompanionFloatingState,
  CompanionShortcutController,
  CompanionStateStore,
  DEFAULT_COMPANION_HEIGHT,
  DEFAULT_COMPANION_WIDTH,
  DisplayWorkArea,
  MAX_COMPANION_HEIGHT,
  MAX_COMPANION_WIDTH,
  MIN_COMPANION_HEIGHT,
  MIN_COMPANION_WIDTH,
  validateCompanionShortcut,
} from './companionWindow';
import { getPhase1VisionCapabilities } from './visionContract';
import {
  CapturePreviewPayload,
  CaptureRetentionMode,
  CaptureStagingStore,
  computeCaptureThumbnailHint,
  computePhysicalCropRect,
  DisplayCaptureTarget,
  encodeWithinStagingPolicy,
  NormalizedRegionRect,
  normalizeRegionRect,
  normalizeRetentionMode,
  WindowCaptureTarget,
} from './captureManager';

delete process.env.ELECTRON_RUN_AS_NODE;

let mainWindow: BrowserWindow | null = null;
let companionWindow: BrowserWindow | null = null;
let overlayWindow: BrowserWindow | null = null;

function createOverlayWindow(): BrowserWindow {
  if (overlayWindow && !overlayWindow.isDestroyed()) {
    return overlayWindow;
  }
  const bounds = screen.getPrimaryDisplay().bounds;
  overlayWindow = new BrowserWindow({
    x: bounds.x,
    y: bounds.y,
    width: bounds.width,
    height: bounds.height,
    transparent: true,
    frame: false,
    resizable: false,
    movable: false,
    focusable: false,
    skipTaskbar: true,
    alwaysOnTop: true,
    hasShadow: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
    },
  });
  // Strictly click-through: never intercepts mouse clicks or steals focus.
  overlayWindow.setIgnoreMouseEvents(true, { forward: true });
  overlayWindow.setAlwaysOnTop(true, 'screen-saver');
  const overlayPath = path.join(__dirname, '..', 'overlay.html');
  void overlayWindow.loadFile(overlayPath);
  overlayWindow.on('closed', () => {
    overlayWindow = null;
  });
  return overlayWindow;
}

function destroyOverlayWindow(): void {
  if (overlayWindow && !overlayWindow.isDestroyed()) {
    overlayWindow.hide();
    overlayWindow.destroy();
    overlayWindow = null;
  }
}

ipcMain.on('overlay:show', (event) => {
  if (!isTrustedRendererFrame(event)) return;
  const win = createOverlayWindow();
  const bounds = screen.getPrimaryDisplay().bounds;
  win.setBounds(bounds);
  win.setIgnoreMouseEvents(true, { forward: true });
  win.showInactive();
});

ipcMain.on('overlay:hide', (event) => {
  if (!isTrustedRendererFrame(event)) return;
  if (overlayWindow && !overlayWindow.isDestroyed()) {
    overlayWindow.hide();
  }
});

ipcMain.on('overlay:update', (event, payload: any) => {
  if (!isTrustedRendererFrame(event)) return;
  const win = createOverlayWindow();
  if (!win.isVisible()) {
    win.setBounds(screen.getPrimaryDisplay().bounds);
    win.setIgnoreMouseEvents(true, { forward: true });
    win.showInactive();
  }
  win.webContents.send('overlay:state-update', payload);
});
let tray: Tray | null = null;
let isExplicitQuitting = false;
let isEnteringMiniMode = false;
let isGenerationBusy = false;
let miniIdleTimer: NodeJS.Timeout | null = null;
const MINI_IDLE_UNLOAD_MS = 120_000;
let currentAppTheme: 'light' | 'dark' = 'light';
let latestBackgroundTask: Record<string, any> = {
  active: false,
  title: 'NexusBlob Ready',
  detail: 'Background companion standby',
  progress: 0,
  status: 'idle',
};

const processMgr = new ProcessManager();
const SESSION_TOKEN = crypto.randomBytes(32).toString('hex');
let companionStateStore: CompanionStateStore | null = null;
const companionShortcuts = new CompanionShortcutController();
const captureStaging = new CaptureStagingStore();
const regionOverlayWindows = new Set<BrowserWindow>();
let pendingRegionCapture: {
  resolve: (res: { ok: boolean; cancelled?: boolean; capture?: CapturePreviewPayload; error?: string }) => void;
  restoreCompanion: boolean;
} | null = null;

const ROOT_DIR = path.resolve(__dirname, '..', '..');
const DIST_INDEX_PATH = path.join(ROOT_DIR, 'frontend', 'dist', 'index.html');
const COMPANION_HTML_PATH = path.join(ROOT_DIR, 'desktop', 'companion.html');
const REGION_SELECTOR_HTML_PATH = path.join(ROOT_DIR, 'desktop', 'regionSelector.html');
const ICON_PNG_PATH = path.join(ROOT_DIR, 'desktop', 'assets', 'nexus.png');
const ICON_ICO_PATH = path.join(ROOT_DIR, 'desktop', 'assets', 'nexus.ico');
const DIST_INDEX_URL = pathToFileURL(DIST_INDEX_PATH).href;
const COMPANION_HTML_URL = pathToFileURL(COMPANION_HTML_PATH).href;
const REGION_SELECTOR_URL = pathToFileURL(REGION_SELECTOR_HTML_PATH).href;
const hasDist = fs.existsSync(DIST_INDEX_PATH);
const isDev = process.env.NODE_ENV === 'development' || (!app.isPackaged && !hasDist);

function stripUrlQueryAndHash(url: string): string {
  return (url || '').split('#')[0].split('?')[0];
}

function isRegionSelectorUrl(url: string): boolean {
  const baseUrl = stripUrlQueryAndHash(url);
  if (process.platform === 'win32') {
    return baseUrl.toLowerCase() === REGION_SELECTOR_URL.toLowerCase();
  }
  return baseUrl === REGION_SELECTOR_URL;
}

function isTrustedUrl(url: string): boolean {
  const baseUrl = stripUrlQueryAndHash(url);
  if (process.platform === 'win32') {
    if (baseUrl.toLowerCase() === COMPANION_HTML_URL.toLowerCase()) {
      return true;
    }
  } else if (baseUrl === COMPANION_HTML_URL) {
    return true;
  }
  if (isDev) {
    return (
      baseUrl.startsWith('http://localhost:5173/') ||
      baseUrl === 'http://localhost:5173' ||
      baseUrl.startsWith('http://127.0.0.1:5173/') ||
      baseUrl === 'http://127.0.0.1:5173'
    );
  }
  if (process.platform === 'win32') {
    return baseUrl.toLowerCase() === DIST_INDEX_URL.toLowerCase();
  }
  return baseUrl === DIST_INDEX_URL;
}

function isTrustedRegionSelectorFrame(event: Electron.IpcMainEvent | Electron.IpcMainInvokeEvent): boolean {
  const frame = event.senderFrame;
  if (!frame) return false;
  for (const win of regionOverlayWindows) {
    if (!win.isDestroyed() && event.sender === win.webContents && frame === win.webContents.mainFrame) {
      return isRegionSelectorUrl(frame.url || '');
    }
  }
  return false;
}

function isTrustedRendererFrame(event: Electron.IpcMainEvent | Electron.IpcMainInvokeEvent): boolean {
  const frame = event.senderFrame;
  if (!frame) return false;

  const fromMain =
    mainWindow !== null &&
    !mainWindow.isDestroyed() &&
    event.sender === mainWindow.webContents &&
    frame === mainWindow.webContents.mainFrame;

  const fromCompanion =
    companionWindow !== null &&
    !companionWindow.isDestroyed() &&
    event.sender === companionWindow.webContents &&
    frame === companionWindow.webContents.mainFrame;

  if (!fromMain && !fromCompanion) return false;
  return isTrustedUrl(frame.url || '');
}

function installNavigationGuards(win: BrowserWindow, allowRegionUrl: boolean = false): void {
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (typeof url === 'string' && url.startsWith('https://')) {
      void shell.openExternal(url);
    }
    return { action: 'deny' };
  });
  win.webContents.on('will-navigate', (event, url) => {
    const trusted = isTrustedUrl(url) || (allowRegionUrl && isRegionSelectorUrl(url));
    if (!trusted) {
      event.preventDefault();
    }
  });
}

function waitMs(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function closeAllRegionOverlays(): void {
  for (const win of Array.from(regionOverlayWindows)) {
    regionOverlayWindows.delete(win);
    if (!win.isDestroyed()) {
      try {
        win.hide();
        win.destroy();
      } catch {
        // Ignore teardown errors
      }
    }
  }
}

function cancelPendingRegionCapture(reason?: string): void {
  closeAllRegionOverlays();
  if (!pendingRegionCapture) return;
  const pending = pendingRegionCapture;
  pendingRegionCapture = null;
  if (pending.restoreCompanion && companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.showInactive();
  }
  pending.resolve(reason ? { ok: false, error: reason } : { ok: false, cancelled: true });
}

async function listUserSelectableCaptureSources(): Promise<{
  displays: DisplayCaptureTarget[];
  windows: WindowCaptureTarget[];
}> {
  const allDisplays = screen.getAllDisplays();
  const primaryId = screen.getPrimaryDisplay().id;
  const rawSources = await desktopCapturer.getSources({
    types: ['screen', 'window'],
    thumbnailSize: { width: 320, height: 180 },
    fetchWindowIcons: false,
  });

  const screenSources = rawSources.filter((s) => s.id.startsWith('screen:'));
  const displays: DisplayCaptureTarget[] = allDisplays.map((d, idx) => {
    const sf = Number.isFinite(d.scaleFactor) && d.scaleFactor > 0 ? d.scaleFactor : 1;
    const matched =
      screenSources.find((s) => String(s.display_id || '') === String(d.id)) ||
      (allDisplays.length === 1 ? screenSources[0] : screenSources[idx]);
    const thumb = matched?.thumbnail && !matched.thumbnail.isEmpty()
      ? matched.thumbnail.toDataURL()
      : undefined;
    return {
      id: String(d.id),
      sourceId: matched ? matched.id : `screen:${d.id}:0`,
      label: `${d.id === primaryId ? 'Primary Display' : `Display ${idx + 1}`} (${d.bounds.width}×${d.bounds.height} @ ${Math.round(sf * 100)}%)`,
      bounds: { ...d.bounds },
      scaleFactor: sf,
      physicalSize: {
        width: Math.round(d.size.width * sf),
        height: Math.round(d.size.height * sf),
      },
      primary: d.id === primaryId,
      thumbnailDataUrl: thumb,
    };
  });

  const windows: WindowCaptureTarget[] = rawSources
    .filter((s) => {
      if (!s.id.startsWith('window:')) return false;
      const name = (s.name || '').trim();
      if (!name) return false;
      if (name === 'NexusBlob MINI BLOB' || name === 'NexusBlob Region Capture' || name === 'NEXUS MINI BLOB' || name === 'NEXUS Region Capture') return false;
      return true;
    })
    .slice(0, 24)
    .map((s) => ({
      id: s.id,
      name: s.name.slice(0, 100),
      thumbnailDataUrl: s.thumbnail && !s.thumbnail.isEmpty() ? s.thumbnail.toDataURL() : undefined,
    }));

  return { displays, windows };
}

async function captureOnceIntoStaging(params: {
  mode: 'display' | 'window' | 'region';
  sourceId?: string;
  regionRect?: NormalizedRegionRect;
}): Promise<{ ok: boolean; capture?: CapturePreviewPayload; error?: string }> {
  const caps = getPhase1VisionCapabilities();
  if (!caps.screenCaptureSupported) {
    return { ok: false, error: 'Screen capture is disabled by capability policy.' };
  }

  const allDisplays = screen.getAllDisplays();
  const primaryDisplay = screen.getPrimaryDisplay();
  const policy = captureStaging.getPolicy();
  const thumbnailSize = computeCaptureThumbnailHint(allDisplays, policy);

  const wasCompanionVisible = Boolean(
    companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()
  );

  try {
    if (wasCompanionVisible && companionWindow && !companionWindow.isDestroyed()) {
      companionWindow.hide();
      await waitMs(65);
    }

    const sourceTypes: Array<'screen' | 'window'> =
      params.mode === 'window' ? ['window'] : ['screen'];
    const sources = await desktopCapturer.getSources({
      types: sourceTypes,
      thumbnailSize,
      fetchWindowIcons: false,
    });

    let matchedSource = params.sourceId
      ? sources.find((s) => s.id === params.sourceId)
      : undefined;

    if (!matchedSource && params.mode === 'region' && params.regionRect) {
      matchedSource =
        sources.find((s) => String(s.display_id || '') === params.regionRect!.displayId) ||
        (allDisplays.length === 1 ? sources[0] : undefined);
    }

    if (!matchedSource) {
      return { ok: false, error: 'Selected screen or window is no longer available.' };
    }

    const thumbnail = matchedSource.thumbnail;
    if (!thumbnail || thumbnail.isEmpty()) {
      return {
        ok: false,
        error: 'Capture returned an empty frame (window may be minimized, protected by DRM, or elevated).',
      };
    }

    const authoritativeSize = thumbnail.getSize();
    let workingImage: Electron.NativeImage = thumbnail;
    let scaleFactor = 1;
    let sourceLabel = matchedSource.name || 'Screen Capture';

    if (params.mode === 'window') {
      const targetWinDisplay = primaryDisplay;
      scaleFactor = targetWinDisplay.scaleFactor || 1;
    } else {
      const targetDisplayId =
        params.mode === 'region' && params.regionRect
          ? params.regionRect.displayId
          : String(matchedSource.display_id || primaryDisplay.id);
      const disp =
        allDisplays.find((d) => String(d.id) === targetDisplayId) || primaryDisplay;
      scaleFactor = disp.scaleFactor || 1;
      const dispIdx = allDisplays.findIndex((d) => d.id === disp.id);
      const dispName =
        disp.id === primaryDisplay.id
          ? 'Primary Display'
          : `Display ${dispIdx >= 0 ? dispIdx + 1 : 1}`;
      sourceLabel = params.mode === 'region' ? `${dispName} Region` : dispName;

      if (params.mode === 'region' && params.regionRect) {
        const cropResult = computePhysicalCropRect(params.regionRect, authoritativeSize);
        if (!cropResult.ok || !cropResult.rect) {
          return { ok: false, error: cropResult.error || 'Invalid crop bounds.' };
        }
        workingImage = thumbnail.crop(cropResult.rect);
      }
    }

    const encoded = encodeWithinStagingPolicy(workingImage, policy);
    const capture = captureStaging.stage({
      mode: params.mode,
      sourceLabel,
      buffer: encoded.buffer,
      width: encoded.width,
      height: encoded.height,
      scaleFactor,
      previewDataUrl: encoded.previewDataUrl,
    });

    return { ok: true, capture };
  } catch (err) {
    return {
      ok: false,
      error: err instanceof Error ? err.message : 'Screen capture failed unexpectedly.',
    };
  } finally {
    if (wasCompanionVisible && companionWindow && !companionWindow.isDestroyed()) {
      companionWindow.showInactive();
      pushCompanionState();
    }
  }
}

async function startRegionCaptureSession(): Promise<{
  ok: boolean;
  cancelled?: boolean;
  capture?: CapturePreviewPayload;
  error?: string;
}> {
  if (pendingRegionCapture) {
    cancelPendingRegionCapture('Previous region selection cancelled.');
  }

  const allDisplays = screen.getAllDisplays();
  if (allDisplays.length === 0) {
    return { ok: false, error: 'No active displays detected for region capture.' };
  }

  const primaryId = screen.getPrimaryDisplay().id;
  const restoreCompanion = Boolean(
    companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()
  );
  if (restoreCompanion && companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.hide();
  }

  return new Promise((resolve) => {
    pendingRegionCapture = { resolve, restoreCompanion };

    for (let idx = 0; idx < allDisplays.length; idx++) {
      const display = allDisplays[idx];
      const label =
        display.id === primaryId
          ? `Primary (${display.bounds.width}×${display.bounds.height})`
          : `Display ${idx + 1} (${display.bounds.width}×${display.bounds.height})`;

      const overlay = new BrowserWindow({
        x: display.bounds.x,
        y: display.bounds.y,
        width: display.bounds.width,
        height: display.bounds.height,
        frame: false,
        transparent: true,
        alwaysOnTop: true,
        resizable: false,
        movable: false,
        skipTaskbar: true,
        hasShadow: false,
        focusable: true,
        title: 'NexusBlob Region Capture',
        webPreferences: {
          preload: path.join(__dirname, 'preload.js'),
          contextIsolation: true,
          nodeIntegration: false,
          sandbox: true,
        },
        show: false,
      });

      installNavigationGuards(overlay, true);
      regionOverlayWindows.add(overlay);

      overlay.on('closed', () => {
        regionOverlayWindows.delete(overlay);
        if (pendingRegionCapture && regionOverlayWindows.size === 0) {
          cancelPendingRegionCapture();
        }
      });

      void overlay
        .loadFile(REGION_SELECTOR_HTML_PATH, {
          search: `?displayId=${encodeURIComponent(String(display.id))}&label=${encodeURIComponent(label)}`,
        })
        .then(() => {
          if (overlay.isDestroyed() || !pendingRegionCapture) return;
          overlay.setBounds(display.bounds);
          overlay.setAlwaysOnTop(true, 'screen-saver');
          overlay.show();
          if (display.id === primaryId) {
            overlay.focus();
          }
        })
        .catch(() => {
          cancelPendingRegionCapture('Failed to open region selection overlay.');
        });
    }
  });
}

const ALLOWED_COMPANION_ACTIONS = new Set(['voice_toggle', 'quick_prompt', 'open_main', 'stop_task']);

function pushCompanionState(extra?: Record<string, any>): void {
  const payload = {
    type: 'background_task',
    theme: currentAppTheme,
    ...latestBackgroundTask,
    ...(extra || {}),
  };
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.webContents.send('companion:state-update', payload);
  }
}

function getCompanionStore(): CompanionStateStore {
  if (!companionStateStore) {
    companionStateStore = new CompanionStateStore(app.getPath('userData'));
  }
  return companionStateStore;
}

function getAllDisplayWorkAreas(): { areas: DisplayWorkArea[]; primary: DisplayWorkArea } {
  const displays = screen.getAllDisplays();
  const primaryDisplay = screen.getPrimaryDisplay();
  const areas = displays.map((d) => ({ ...d.workArea }));
  const primary = { ...primaryDisplay.workArea };
  return { areas, primary };
}

function getClampedCompanionBounds(
  targetWidth?: number,
  targetHeight?: number,
  overrideX?: number | null,
  overrideY?: number | null
): CompanionBounds {
  const storeState = getCompanionStore().getState();
  const current =
    companionWindow && !companionWindow.isDestroyed() ? companionWindow.getBounds() : null;
  const { areas, primary } = getAllDisplayWorkAreas();
  // Prefer persisted dragged coordinates when available so expand/collapse near screen edges never drifts
  const anchorX = overrideX !== undefined ? overrideX : storeState.x !== null ? storeState.x : current ? current.x : null;
  const anchorY = overrideY !== undefined ? overrideY : storeState.y !== null ? storeState.y : current ? current.y : null;
  return clampCompanionBounds(
    {
      x: anchorX,
      y: anchorY,
      width: targetWidth ?? current?.width ?? DEFAULT_COMPANION_WIDTH,
      height: targetHeight ?? current?.height ?? DEFAULT_COMPANION_HEIGHT,
    },
    areas,
    primary
  );
}

function getFloatingCompanionState(): CompanionFloatingState {
  const store = getCompanionStore().getState();
  const visible = Boolean(
    companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()
  );
  const bounds = getClampedCompanionBounds();
  const shortcutStatus = companionShortcuts.getStatus();
  return {
    enabled: store.enabled,
    visible,
    launchOnStartup: store.launchOnStartup,
    bounds,
    shortcut: store.shortcut || shortcutStatus.shortcut,
    shortcutRegistered: shortcutStatus.shortcutRegistered,
    shortcutConflict: shortcutStatus.shortcutConflict,
    shortcutError: shortcutStatus.shortcutError ?? null,
  };
}

function pushFloatingStateToMain(): void {
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('companion:state-update', {
      type: 'floating_state',
      state: getFloatingCompanionState(),
    });
  }
}

function reclampFloatingCompanionIfOpen(): void {
  if (!companionWindow || companionWindow.isDestroyed()) return;
  const cur = companionWindow.getBounds();
  const clamped = getClampedCompanionBounds(cur.width, cur.height, cur.x, cur.y);
  companionWindow.setBounds(clamped);
  getCompanionStore().setPosition(clamped.x, clamped.y);
  pushFloatingStateToMain();
}

async function showFloatingCompanion(): Promise<CompanionFloatingState> {
  const store = getCompanionStore();
  if (!store.getState().enabled) {
    return getFloatingCompanionState();
  }
  if (!companionWindow || companionWindow.isDestroyed()) {
    await createCompanionWindow();
  }
  if (companionWindow && !companionWindow.isDestroyed()) {
    const cur = companionWindow.getBounds();
    const clamped = getClampedCompanionBounds(cur.width, cur.height);
    companionWindow.setBounds(clamped);
    companionWindow.showInactive();
    pushCompanionState();
  }
  pushFloatingStateToMain();
  return getFloatingCompanionState();
}

function hideFloatingCompanion(): CompanionFloatingState {
  if (companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()) {
    companionWindow.hide();
  }
  pushFloatingStateToMain();
  return getFloatingCompanionState();
}

async function toggleFloatingCompanion(): Promise<CompanionFloatingState> {
  if (!getCompanionStore().getState().enabled) {
    return getFloatingCompanionState();
  }
  if (companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()) {
    return hideFloatingCompanion();
  }
  return showFloatingCompanion();
}

function syncFloatingShortcut(): void {
  const storeState = getCompanionStore().getState();
  const current = companionShortcuts.getStatus();
  if (storeState.shortcut && storeState.shortcut !== current.shortcut) {
    companionShortcuts.setAccelerator(storeState.shortcut, storeState.enabled, globalShortcut, () => {
      void toggleFloatingCompanion();
    });
    return;
  }
  companionShortcuts.sync(storeState.enabled, globalShortcut, () => {
    void toggleFloatingCompanion();
  });
}

async function setFloatingCompanionEnabled(enabled: boolean): Promise<CompanionFloatingState> {
  const store = getCompanionStore();
  store.setEnabled(Boolean(enabled));
  syncFloatingShortcut();
  if (enabled) {
    await showFloatingCompanion();
  } else {
    hideFloatingCompanion();
  }
  return getFloatingCompanionState();
}

function setFloatingCompanionLaunchOnStartup(launchOnStartup: boolean): CompanionFloatingState {
  getCompanionStore().setLaunchOnStartup(Boolean(launchOnStartup));
  pushFloatingStateToMain();
  return getFloatingCompanionState();
}

function setFloatingCompanionShortcut(rawShortcut: string): {
  ok: boolean;
  error?: string;
  state: CompanionFloatingState;
} {
  const validated = validateCompanionShortcut(rawShortcut);
  if (!validated.valid || !validated.accelerator) {
    return {
      ok: false,
      error: validated.error || 'Invalid shortcut combination.',
      state: getFloatingCompanionState(),
    };
  }

  const store = getCompanionStore();
  const storeState = store.getState();
  const result = companionShortcuts.setAccelerator(
    validated.accelerator,
    storeState.enabled,
    globalShortcut,
    () => {
      void toggleFloatingCompanion();
    }
  );

  if (!result.ok) {
    pushFloatingStateToMain();
    return {
      ok: false,
      error: result.error || `${validated.accelerator} conflicts with another application.`,
      state: getFloatingCompanionState(),
    };
  }

  store.setShortcut(result.shortcut);
  refreshTrayMenu();
  pushFloatingStateToMain();
  return { ok: true, state: getFloatingCompanionState() };
}

function clearMiniIdleTimer(): void {
  if (miniIdleTimer) {
    clearTimeout(miniIdleTimer);
    miniIdleTimer = null;
  }
}

function scheduleMiniIdleUnload(): void {
  clearMiniIdleTimer();
  miniIdleTimer = setTimeout(async () => {
    const inMini = !mainWindow || mainWindow.isDestroyed();
    if (!inMini || isGenerationBusy || isExplicitQuitting) return;
    try {
      await fetch(`${processMgr.getBackendBaseUrl()}/api/ai/unload-idle`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'X-NEXUS-Token': SESSION_TOKEN,
        },
        body: JSON.stringify({
          idle_seconds: Math.round(MINI_IDLE_UNLOAD_MS / 1000),
          reason: 'mini_mode_idle',
        }),
      });
    } catch (_) {}
  }, MINI_IDLE_UNLOAD_MS);
}

/**
 * Mutual Visibility & RAM-Saver Rule:
 * NEVER show both Main App window and floating Mini Blob at the same time.
 * Entering Mini Mode CLOSES the main window (refusing mid-generation) so its Chromium
 * renderer memory is freed cleanly, keeping only the minimal companion shell.
 */
async function enterMiniMode(): Promise<void> {
  if (isGenerationBusy) {
    if (mainWindow && !mainWindow.isDestroyed()) {
      mainWindow.webContents.send('companion:state-update', {
        type: 'mini_mode_blocked',
        reason: 'Finish or stop active generation before entering Mini Mode.',
      });
    }
    return;
  }
  if (!companionWindow || companionWindow.isDestroyed()) {
    await createCompanionWindow();
  }
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.showInactive();
    pushCompanionState();
  }
  if (mainWindow && !mainWindow.isDestroyed()) {
    isEnteringMiniMode = true;
    mainWindow.close();
  }
  scheduleMiniIdleUnload();
}

async function enterMainMode(): Promise<void> {
  clearMiniIdleTimer();
  isEnteringMiniMode = false;
  if (
    !getCompanionStore().getState().enabled &&
    companionWindow &&
    !companionWindow.isDestroyed() &&
    companionWindow.isVisible()
  ) {
    companionWindow.hide();
  }
  if (mainWindow && !mainWindow.isDestroyed()) {
    if (mainWindow.isMinimized()) {
      mainWindow.restore();
    }
    if (!mainWindow.isVisible()) {
      mainWindow.show();
    }
    // Windows 11 blocks background windows from stealing focus with .focus() alone.
    // Briefly raise always-on-top + app.focus({ steal: true }) so global shortcuts always bring NexusBlob to front.
    try {
      app.focus({ steal: true });
    } catch {
      // Ignore on unsupported platforms
    }
    mainWindow.setAlwaysOnTop(true);
    mainWindow.moveTop();
    mainWindow.focus();
    mainWindow.setAlwaysOnTop(false);
  } else {
    await createMainWindow();
  }
}

async function createMainWindow(): Promise<void> {
  mainWindow = new BrowserWindow({
    width: 1280,
    height: 820,
    minWidth: 960,
    minHeight: 620,
    backgroundColor: '#E6E8EC',
    frame: true,
    titleBarStyle: 'default',
    autoHideMenuBar: true,
    icon: fs.existsSync(ICON_ICO_PATH) ? ICON_ICO_PATH : ICON_PNG_PATH,
    title: 'NexusBlob — Personal AI Workspace',
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
    show: false,
  });

  mainWindow.setMenuBarVisibility(false);
  installNavigationGuards(mainWindow);

  if (isDev) {
    await mainWindow.loadURL('http://localhost:5173');
  } else {
    await mainWindow.loadFile(DIST_INDEX_PATH);
  }

  mainWindow.once('ready-to-show', () => {
    // Keep companion hidden only when floating MINI BLOB is not explicitly enabled
    if (
      !getCompanionStore().getState().enabled &&
      companionWindow &&
      !companionWindow.isDestroyed() &&
      companionWindow.isVisible()
    ) {
      companionWindow.hide();
    }
    mainWindow?.show();
  });

  mainWindow.on('minimize', () => {
    // Show Grok Mini Island only if a background task is actively running while minimized
    if (latestBackgroundTask.active && companionWindow && !companionWindow.isDestroyed()) {
      companionWindow.showInactive();
      pushCompanionState();
    }
  });

  mainWindow.on('restore', () => {
    if (
      !getCompanionStore().getState().enabled &&
      companionWindow &&
      !companionWindow.isDestroyed() &&
      companionWindow.isVisible()
    ) {
      companionWindow.hide();
    }
  });

  mainWindow.on('close', (event) => {
    if (isEnteringMiniMode) {
      isEnteringMiniMode = false;
      return;
    }
    if (isExplicitQuitting) return;
    event.preventDefault();
    isExplicitQuitting = true;
    clearMiniIdleTimer();
    destroyOverlayWindow();
    if (companionWindow && !companionWindow.isDestroyed()) {
      companionWindow.hide();
      companionWindow.destroy();
      companionWindow = null;
    }
    void processMgr.stopAll().finally(() => app.quit());
  });

  mainWindow.on('closed', () => {
    mainWindow = null;
  });
}

async function createCompanionWindow(): Promise<void> {
  const initialBounds = getClampedCompanionBounds(
    DEFAULT_COMPANION_WIDTH,
    DEFAULT_COMPANION_HEIGHT
  );

  companionWindow = new BrowserWindow({
    width: initialBounds.width,
    height: initialBounds.height,
    x: initialBounds.x,
    y: initialBounds.y,
    frame: false,
    transparent: true,
    alwaysOnTop: true,
    resizable: false,
    skipTaskbar: true,
    hasShadow: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
    },
    show: false, // Hidden by default until explicitly enabled or toggled!
  });

  installNavigationGuards(companionWindow);
  await companionWindow.loadFile(COMPANION_HTML_PATH);
  pushCompanionState({ type: 'theme', theme: currentAppTheme });

  companionWindow.on('closed', () => {
    companionWindow = null;
  });
}

function buildCosmicTrayPng(size: number = 16): Buffer {
  const width = size;
  const height = size;
  const raw = Buffer.alloc(height * (1 + width * 4));
  const cx = (width - 1) / 2;
  const cy = (height - 1) / 2;
  const radius = size * 0.44;

  for (let y = 0; y < height; y++) {
    const rowStart = y * (1 + width * 4);
    raw[rowStart] = 0;
    for (let x = 0; x < width; x++) {
      const px = rowStart + 1 + x * 4;
      const dx = x - cx;
      const dy = y - cy;
      const dist = Math.hypot(dx, dy);
      if (dist > radius) {
        raw[px] = 0;
        raw[px + 1] = 0;
        raw[px + 2] = 0;
        raw[px + 3] = 0;
        continue;
      }

      // Crisp iridescent rim and cosmic obsidian core
      const rim = dist > radius - 1.5;
      const leftEye = Math.hypot(x - (cx - 2.6), y - cy) < 1.35;
      const rightEye = Math.hypot(x - (cx + 2.6), y - cy) < 1.35;
      if (leftEye || rightEye) {
        raw[px] = 240;
        raw[px + 1] = 244;
        raw[px + 2] = 255;
        raw[px + 3] = 255;
      } else if (rim) {
        raw[px] = 139;
        raw[px + 1] = 92;
        raw[px + 2] = 246;
        raw[px + 3] = 255;
      } else {
        raw[px] = 20;
        raw[px + 1] = 22;
        raw[px + 2] = 36;
        raw[px + 3] = 255;
      }
    }
  }

  const crc32 = (buf: Buffer): number => {
    let crc = 0xffffffff;
    for (let i = 0; i < buf.length; i++) {
      crc ^= buf[i];
      for (let j = 0; j < 8; j++) {
        crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
      }
    }
    return (crc ^ 0xffffffff) >>> 0;
  };

  const chunk = (type: string, data: Buffer): Buffer => {
    const len = Buffer.alloc(4);
    len.writeUInt32BE(data.length, 0);
    const typeBuf = Buffer.from(type, 'ascii');
    const crcBuf = Buffer.alloc(4);
    crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
    return Buffer.concat([len, typeBuf, data, crcBuf]);
  };

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const idat = zlib.deflateSync(raw);
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', ihdr),
    chunk('IDAT', idat),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

function buildTrayMenu(): Menu {
  const configuredShortcut = getCompanionStore().getState().shortcut || 'Ctrl+Shift+M';
  return Menu.buildFromTemplate([
    {
      label: 'Open NexusBlob Workspace',
      click: () => {
        void enterMainMode();
      },
    },
    {
      label: 'Mini Dynamic Island (Background)',
      click: () => {
        void enterMiniMode();
      },
    },
    {
      label: `Toggle Floating MINI BLOB (${configuredShortcut})`,
      click: () => {
        const cur = getCompanionStore().getState();
        if (!cur.enabled) {
          void setFloatingCompanionEnabled(true);
        } else {
          void toggleFloatingCompanion();
        }
      },
    },
    { type: 'separator' },
    {
      label: 'Quit NexusBlob Cleanly',
      click: async () => {
        isExplicitQuitting = true;
        await processMgr.stopAll();
        app.quit();
      },
    },
  ]);
}

function refreshTrayMenu(): void {
  if (!tray) return;
  tray.setContextMenu(buildTrayMenu());
}

function createTray(): void {
  if (tray) return;
  let icon = fs.existsSync(ICON_ICO_PATH)
    ? nativeImage.createFromPath(ICON_ICO_PATH)
    : nativeImage.createFromPath(ICON_PNG_PATH);
  if (icon.isEmpty()) {
    icon = nativeImage.createFromBuffer(buildCosmicTrayPng(16));
  }
  try {
    tray = new Tray(icon.resize({ width: 16, height: 16 }));
  } catch (err) {
    console.warn('[Main] System tray unavailable in current session:', err);
    return;
  }
  tray.setToolTip('NexusBlob AI (Alt+N to Open, Alt+V for Voice)');
  tray.setContextMenu(buildTrayMenu());
  tray.on('double-click', () => {
    void enterMainMode();
  });
}

// IPC Handlers
ipcMain.handle('system:session-token', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC token request');
  }
  return SESSION_TOKEN;
});

ipcMain.handle('system:backend-url', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC backend URL request');
  }
  return processMgr.getBackendBaseUrl();
});

ipcMain.handle('system:health', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC request');
  }
  try {
    const res = await fetch(`${processMgr.getBackendBaseUrl()}/api/system/health`);
    return await res.json();
  } catch (err: any) {
    return { status: 'offline', error: err.message };
  }
});

ipcMain.handle('system:metrics', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC request');
  }
  try {
    const res = await fetch(`${processMgr.getBackendBaseUrl()}/api/resources/metrics`, {
      headers: { 'X-NEXUS-Token': SESSION_TOKEN },
    });
    return await res.json();
  } catch (err: any) {
    return { status: 'offline', error: err.message };
  }
});

ipcMain.handle('system:process-memory', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC request');
  }
  const metrics = app.getAppMetrics();
  let totalWorkingSetKb = 0;
  let rendererWorkingSetKb = 0;
  for (const proc of metrics) {
    const ws = proc.memory?.workingSetSize || 0;
    totalWorkingSetKb += ws;
    if (proc.type === 'Tab') {
      rendererWorkingSetKb += ws;
    }
  }
  return {
    total_working_set_mb: Number((totalWorkingSetKb / 1024).toFixed(1)),
    renderer_mb: Number((rendererWorkingSetKb / 1024).toFixed(1)),
    total_private_mb: Number((rendererWorkingSetKb / 1024).toFixed(1)),
    process_count: metrics.length,
  };
});

ipcMain.on('app:set-busy', (event, rawBusy: unknown) => {
  if (!isTrustedRendererFrame(event)) return;
  isGenerationBusy = Boolean(rawBusy);
});

// Explicit user-triggered Clipboard & File/Folder Read-Only Helpers (never runs passively)
ipcMain.handle('system:read-clipboard', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC clipboard request');
  }
  return (clipboard.readText() || '').slice(0, 32768);
});

ipcMain.handle('dialog:pick-file', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC file request');
  }
  const owner = BrowserWindow.fromWebContents(event.sender) || mainWindow || undefined;
  const result = owner
    ? await dialog.showOpenDialog(owner, {
        title: 'Choose a file to explain (Read-Only)',
        properties: ['openFile'],
      })
    : await dialog.showOpenDialog({
        title: 'Choose a file to explain (Read-Only)',
        properties: ['openFile'],
      });

  if (result.canceled || result.filePaths.length === 0) {
    return null;
  }

  const chosen = result.filePaths[0];
  const ext = path.extname(chosen).toLowerCase();
  const baseName = path.basename(chosen);
  const raw = fs.readFileSync(chosen);

  const imageMimeMap: Record<string, string> = {
    '.png': 'image/png',
    '.jpg': 'image/jpeg',
    '.jpeg': 'image/jpeg',
    '.webp': 'image/webp',
  };
  if (imageMimeMap[ext]) {
    const maxImageBytes = 8 * 1024 * 1024;
    if (raw.length > maxImageBytes) {
      return {
        name: baseName,
        kind: 'image',
        warning: `Image is too large (${(raw.length / (1024 * 1024)).toFixed(1)} MB). Max 8 MB for local Vision.`,
      };
    }
    return {
      name: baseName,
      path: chosen,
      kind: 'image',
      mimeType: imageMimeMap[ext],
      dataUrl: `data:${imageMimeMap[ext]};base64,${raw.toString('base64')}`,
      sizeBytes: raw.length,
      untrusted: true,
    };
  }

  const isDocExt = ext === '.pdf' || ext === '.docx';
  if (isDocExt) {
    const maxDocBytes = 12 * 1024 * 1024;
    if (raw.length > maxDocBytes) {
      return {
        name: baseName,
        kind: 'document',
        warning: `Document exceeds the 12 MB safe in-memory limit (${(raw.length / (1024 * 1024)).toFixed(1)} MB).`,
      };
    }
    return {
      name: baseName,
      path: chosen,
      kind: 'document',
      sizeBytes: raw.length,
      dataBase64: raw.toString('base64'),
    };
  }

  const maxBytes = 65536;
  const slice = raw.subarray(0, maxBytes);
  if (slice.includes(0)) {
    return {
      name: baseName,
      path: chosen,
      warning: `Could not read "${baseName}" as text locally. Choose an image (.png/.jpg/.webp), .pdf, .docx, .txt, .md, or code file.`,
    };
  }
  return {
    name: baseName,
    path: chosen,
    kind: 'text',
    sizeBytes: raw.length,
    content: slice.toString('utf8'),
    truncated: raw.length > maxBytes,
  };
});

ipcMain.handle('dialog:save-text-copy', async (event, payload: { defaultName?: string; content?: string }) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC save request');
  }
  const content = typeof payload?.content === 'string' ? payload.content : '';
  if (!content.trim()) {
    return { ok: false, error: 'Nothing to save.' };
  }
  const rawName = typeof payload?.defaultName === 'string' ? path.basename(payload.defaultName) : 'nexusblob-draft.md';
  const safeName = rawName.replace(/[<>:"/\\|?*]/g, '_') || 'nexusblob-draft.md';
  const owner = BrowserWindow.fromWebContents(event.sender) || mainWindow || undefined;
  const res = owner
    ? await dialog.showSaveDialog(owner, {
        title: 'Save Copy (Never overwrites original)',
        defaultPath: safeName,
        filters: [
          { name: 'Markdown', extensions: ['md'] },
          { name: 'Plain Text', extensions: ['txt'] },
        ],
      })
    : await dialog.showSaveDialog({
        title: 'Save Copy (Never overwrites original)',
        defaultPath: safeName,
        filters: [
          { name: 'Markdown', extensions: ['md'] },
          { name: 'Plain Text', extensions: ['txt'] },
        ],
      });
  if (res.canceled || !res.filePath) {
    return { ok: false, canceled: true };
  }
  fs.writeFileSync(res.filePath, content, 'utf8');
  return { ok: true, filePath: res.filePath };
});

ipcMain.handle('dialog:pick-folder', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC folder request');
  }
  const owner = BrowserWindow.fromWebContents(event.sender) || mainWindow || undefined;
  const result = owner
    ? await dialog.showOpenDialog(owner, {
        title: 'Select a local folder (Read-Only Project Helper)',
        properties: ['openDirectory'],
      })
    : await dialog.showOpenDialog({
        title: 'Select a local folder (Read-Only Project Helper)',
        properties: ['openDirectory'],
      });

  if (result.canceled || result.filePaths.length === 0) {
    return null;
  }
  return result.filePaths[0];
});

ipcMain.handle('dialog:pick-executable', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC executable picker request');
  }
  const owner = BrowserWindow.fromWebContents(event.sender) || mainWindow || undefined;
  const opts: Electron.OpenDialogOptions = {
    title: 'Select Application (.exe or Shortcut) for NEXUS Allowlist',
    properties: ['openFile'],
    filters: [{ name: 'Windows Applications', extensions: ['exe', 'lnk'] }],
  };
  const result = owner
    ? await dialog.showOpenDialog(owner, opts)
    : await dialog.showOpenDialog(opts);

  if (result.canceled || result.filePaths.length === 0) {
    return null;
  }
  const chosen = result.filePaths[0];
  let exePath = chosen;
  if (chosen.toLowerCase().endsWith('.lnk')) {
    try {
      const linkInfo = shell.readShortcutLink(chosen);
      if (linkInfo?.target) {
        exePath = linkInfo.target;
      }
    } catch (_) {}
  }
  if (!exePath.toLowerCase().endsWith('.exe')) {
    return { error: 'Please select a local .exe executable or shortcut pointing to an .exe.' };
  }
  const baseName = path.basename(chosen, path.extname(chosen));
  return {
    displayName: baseName,
    executablePath: exePath,
  };
});

ipcMain.handle('system:open-models-folder', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC models folder request');
  }
  const modelsDir = path.join(ROOT_DIR, 'backend', 'models');
  fs.mkdirSync(modelsDir, { recursive: true });
  await shell.openPath(modelsDir);
  return modelsDir;
});

ipcMain.handle('dialog:import-gguf', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC GGUF import request');
  }
  const owner = BrowserWindow.fromWebContents(event.sender) || mainWindow || undefined;
  const opts: Electron.OpenDialogOptions = {
    title: 'Select Downloaded .gguf AI Model',
    properties: ['openFile'],
    filters: [{ name: 'GGUF AI Models', extensions: ['gguf'] }],
  };
  const result = owner
    ? await dialog.showOpenDialog(owner, opts)
    : await dialog.showOpenDialog(opts);

  if (result.canceled || result.filePaths.length === 0) {
    return null;
  }

  const srcPath = result.filePaths[0];
  const fd = fs.openSync(srcPath, 'r');
  try {
    const hdr = Buffer.alloc(4);
    const bytesRead = fs.readSync(fd, hdr, 0, 4, 0);
    if (bytesRead < 4 || hdr.toString('ascii') !== 'GGUF') {
      return { error: 'Selected file is not a valid GGUF model (missing GGUF header).' };
    }
  } finally {
    fs.closeSync(fd);
  }

  const modelsDir = path.join(ROOT_DIR, 'backend', 'models');
  fs.mkdirSync(modelsDir, { recursive: true });
  const destPath = path.join(modelsDir, path.basename(srcPath));
  if (path.resolve(srcPath).toLowerCase() !== path.resolve(destPath).toLowerCase()) {
    fs.copyFileSync(srcPath, destPath);
  }
  return {
    fileName: path.basename(destPath),
    destPath,
  };
});

ipcMain.handle('system:scan-gguf-models', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC GGUF scan request');
  }
  const home = os.homedir();
  const modelsDir = path.join(ROOT_DIR, 'backend', 'models');
  const modelsDirResolved = path.resolve(modelsDir).toLowerCase();
  const searchRoots = [
    path.join(home, 'Downloads'),
    path.join(home, 'Desktop'),
    path.join(home, 'Documents'),
    path.join(home, 'Models'),
    path.join(home, '.lmstudio', 'models'),
    path.join(home, '.cache', 'lm-studio'),
    path.join(home, '.cache', 'huggingface'),
    modelsDir,
  ];
  const skipDirs = new Set(['node_modules', '.git', '.venv', 'venv', '__pycache__', 'dist', 'build']);
  const results: Array<{ fileName: string; sourcePath: string; sizeGb: number; alreadyInModels: boolean }> = [];
  const seen = new Set<string>();

  const walk = (dir: string, depth: number) => {
    if (depth > 4 || results.length >= 50) return;
    let entries: fs.Dirent[];
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      if (results.length >= 50) break;
      const fullPath = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        if (!skipDirs.has(entry.name.toLowerCase())) {
          walk(fullPath, depth + 1);
        }
        continue;
      }
      if (!entry.isFile() || !entry.name.toLowerCase().endsWith('.gguf')) continue;
      const key = path.resolve(fullPath).toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);

      try {
        const fd = fs.openSync(fullPath, 'r');
        const hdr = Buffer.alloc(4);
        const bytesRead = fs.readSync(fd, hdr, 0, 4, 0);
        fs.closeSync(fd);
        if (bytesRead < 4 || hdr.toString('ascii') !== 'GGUF') continue;
        const stat = fs.statSync(fullPath);
        const destCandidate = path.resolve(path.join(modelsDir, entry.name)).toLowerCase();
        results.push({
          fileName: entry.name,
          sourcePath: fullPath,
          sizeGb: Number((stat.size / (1024 ** 3)).toFixed(2)),
          alreadyInModels: key.startsWith(modelsDirResolved) || fs.existsSync(destCandidate),
        });
      } catch {
        // Skip unreadable or locked files
      }
    }
  };

  for (const root of searchRoots) {
    if (fs.existsSync(root)) walk(root, 0);
  }
  return { modelsDir, files: results };
});

const MODEL_ROLES_KEYS = ['chat', 'miniblob', 'voice', 'planning', 'fast'] as const;
const DEFAULT_MODEL_ROLES: Record<string, string> = {
  chat: 'qwen2.5:3b',
  miniblob: 'qwen2.5:3b',
  voice: 'qwen2.5:3b',
  planning: 'qwen3:4b',
  fast: 'gemma3:1b',
};

function getModelRolesFile(): string {
  return path.join(app.getPath('userData'), 'model-roles.json');
}

function readPersistedModelRoles(): Record<string, string> {
  try {
    const file = getModelRolesFile();
    if (fs.existsSync(file)) {
      const parsed = JSON.parse(fs.readFileSync(file, 'utf8'));
      if (parsed && typeof parsed === 'object') {
        const out: Record<string, string> = { ...DEFAULT_MODEL_ROLES };
        for (const k of MODEL_ROLES_KEYS) {
          const val = parsed[k];
          if (typeof val === 'string' && val.trim() && val.trim().length <= 80) {
            out[k] = val.trim();
          }
        }
        return out;
      }
    }
  } catch {
    // Fallback cleanly to defaults
  }
  return { ...DEFAULT_MODEL_ROLES };
}

ipcMain.handle('system:get-model-roles', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC get-model-roles request');
  }
  return readPersistedModelRoles();
});

ipcMain.handle('system:set-model-roles', (event, rawRoles: Record<string, unknown>) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC set-model-roles request');
  }
  const current = readPersistedModelRoles();
  if (rawRoles && typeof rawRoles === 'object') {
    for (const k of MODEL_ROLES_KEYS) {
      const val = rawRoles[k];
      if (typeof val === 'string' && val.trim() && val.trim().length <= 80) {
        current[k] = val.trim();
      }
    }
  }
  try {
    fs.writeFileSync(getModelRolesFile(), JSON.stringify(current, null, 2), 'utf8');
  } catch {
    // Non-fatal persistence failure
  }
  return current;
});

ipcMain.handle('system:copy-gguf-model', async (event, sourcePath: string) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC GGUF copy request');
  }
  if (typeof sourcePath !== 'string' || !sourcePath.toLowerCase().endsWith('.gguf')) {
    return { error: 'Invalid .gguf file path.' };
  }
  if (!fs.existsSync(sourcePath)) {
    return { error: 'Source .gguf file no longer exists.' };
  }
  const fd = fs.openSync(sourcePath, 'r');
  try {
    const hdr = Buffer.alloc(4);
    const bytesRead = fs.readSync(fd, hdr, 0, 4, 0);
    if (bytesRead < 4 || hdr.toString('ascii') !== 'GGUF') {
      return { error: 'File is not a valid GGUF model (missing GGUF magic header).' };
    }
  } finally {
    fs.closeSync(fd);
  }
  const modelsDir = path.join(ROOT_DIR, 'backend', 'models');
  fs.mkdirSync(modelsDir, { recursive: true });
  const destPath = path.join(modelsDir, path.basename(sourcePath));
  if (path.resolve(sourcePath).toLowerCase() !== path.resolve(destPath).toLowerCase()) {
    fs.copyFileSync(sourcePath, destPath);
  }
  return { fileName: path.basename(destPath), destPath };
});

ipcMain.on('app:exit', async (event) => {
  if (!isTrustedRendererFrame(event)) return;
  if (isExplicitQuitting) return;
  isExplicitQuitting = true;
  cancelPendingRegionCapture();
  captureStaging.clear();
  destroyOverlayWindow();
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.hide();
    companionWindow.destroy();
    companionWindow = null;
  }
  await processMgr.stopAll();
  app.quit();
});

ipcMain.on('app:minimize', (event) => {
  if (!isTrustedRendererFrame(event)) return;
  mainWindow?.minimize();
});

ipcMain.on('app:toggle-maximize', (event) => {
  if (!isTrustedRendererFrame(event)) return;
  if (!mainWindow || mainWindow.isDestroyed()) return;
  if (mainWindow.isMaximized()) {
    mainWindow.unmaximize();
  } else {
    mainWindow.maximize();
  }
});

ipcMain.on('app:enter-mini-mode', (event) => {
  if (!isTrustedRendererFrame(event)) return;
  void enterMiniMode();
});

ipcMain.on('app:enter-main-mode', (event) => {
  if (!isTrustedRendererFrame(event)) return;
  void enterMainMode();
});

ipcMain.on('companion:close', (event) => {
  if (!isTrustedRendererFrame(event)) return;
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.hide();
    pushFloatingStateToMain();
  }
});

ipcMain.on('companion:toggle', (event) => {
  if (!isTrustedRendererFrame(event)) return;
  if (companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()) {
    void enterMainMode();
  } else {
    void enterMiniMode();
  }
});

ipcMain.on('companion:set-theme', (event, rawTheme: unknown) => {
  if (!isTrustedRendererFrame(event)) return;
  if (rawTheme !== 'light' && rawTheme !== 'dark') return;
  currentAppTheme = rawTheme;
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.webContents.send('companion:state-update', {
      type: 'theme',
      theme: currentAppTheme,
    });
  }
});

ipcMain.on('companion:resize', (event, rawArg: unknown) => {
  if (!isTrustedRendererFrame(event)) return;
  if (!companionWindow || companionWindow.isDestroyed()) return;

  let expanded = false;
  let reqWidth = DEFAULT_COMPANION_WIDTH;
  let reqHeight = DEFAULT_COMPANION_HEIGHT;
  if (typeof rawArg === 'boolean') {
    expanded = rawArg;
    reqWidth = expanded ? 236 : DEFAULT_COMPANION_WIDTH;
    reqHeight = expanded ? 224 : DEFAULT_COMPANION_HEIGHT;
  } else if (rawArg && typeof rawArg === 'object') {
    const obj = rawArg as { expanded?: unknown; width?: unknown; height?: unknown };
    expanded = Boolean(obj.expanded);
    const defaultW = expanded ? 236 : DEFAULT_COMPANION_WIDTH;
    const defaultH = expanded ? 224 : DEFAULT_COMPANION_HEIGHT;
    reqWidth =
      typeof obj.width === 'number' && Number.isFinite(obj.width)
        ? Math.max(MIN_COMPANION_WIDTH, Math.min(MAX_COMPANION_WIDTH, Math.round(obj.width)))
        : defaultW;
    reqHeight =
      typeof obj.height === 'number' && Number.isFinite(obj.height)
        ? Math.max(MIN_COMPANION_HEIGHT, Math.min(MAX_COMPANION_HEIGHT, Math.round(obj.height)))
        : defaultH;
  } else {
    return;
  }

  const clamped = getClampedCompanionBounds(reqWidth, reqHeight);

  companionWindow.setResizable(true);
  companionWindow.setBounds(clamped);
  companionWindow.setResizable(false);
});

ipcMain.handle('companion:get-state', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:get-state request');
  }
  return getFloatingCompanionState();
});

ipcMain.handle('companion:set-enabled', async (event, rawEnabled: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:set-enabled request');
  }
  if (typeof rawEnabled !== 'boolean') {
    throw new Error('Invalid companion:set-enabled payload');
  }
  return setFloatingCompanionEnabled(rawEnabled);
});

ipcMain.handle('companion:toggle-floating', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:toggle-floating request');
  }
  return toggleFloatingCompanion();
});

ipcMain.handle('companion:show-floating', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:show-floating request');
  }
  return showFloatingCompanion();
});

ipcMain.handle('companion:hide-floating', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:hide-floating request');
  }
  return hideFloatingCompanion();
});

ipcMain.handle('companion:move', async (event, rawPos: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:move request');
  }
  if (!rawPos || typeof rawPos !== 'object') {
    throw new Error('Invalid companion:move payload');
  }
  const pos = rawPos as { x?: unknown; y?: unknown; dx?: unknown; dy?: unknown };
  if (!companionWindow || companionWindow.isDestroyed()) {
    await createCompanionWindow();
  }
  const cur = companionWindow!.getBounds();
  let nextX = cur.x;
  let nextY = cur.y;
  if (typeof pos.x === 'number' && Number.isFinite(pos.x) && typeof pos.y === 'number' && Number.isFinite(pos.y)) {
    nextX = pos.x;
    nextY = pos.y;
  } else if (typeof pos.dx === 'number' && Number.isFinite(pos.dx) && typeof pos.dy === 'number' && Number.isFinite(pos.dy)) {
    nextX = cur.x + pos.dx;
    nextY = cur.y + pos.dy;
  } else {
    throw new Error('companion:move requires finite x/y or dx/dy coordinates');
  }
  const clamped = getClampedCompanionBounds(cur.width, cur.height, nextX, nextY);
  companionWindow!.setPosition(clamped.x, clamped.y);
  getCompanionStore().setPosition(clamped.x, clamped.y);
  pushFloatingStateToMain();
  return clamped;
});

ipcMain.handle('companion:set-launch-on-startup', (event, rawLaunchOnStartup: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:set-launch-on-startup request');
  }
  if (typeof rawLaunchOnStartup !== 'boolean') {
    throw new Error('Invalid companion:set-launch-on-startup payload');
  }
  return setFloatingCompanionLaunchOnStartup(rawLaunchOnStartup);
});

ipcMain.handle('companion:set-shortcut', (event, rawShortcut: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:set-shortcut request');
  }
  if (typeof rawShortcut !== 'string') {
    throw new Error('Invalid companion:set-shortcut payload');
  }
  return setFloatingCompanionShortcut(rawShortcut);
});

ipcMain.handle('companion:vision-status', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:vision-status request');
  }
  return getPhase1VisionCapabilities();
});

ipcMain.handle('companion:capture-sources', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:capture-sources request');
  }
  return listUserSelectableCaptureSources();
});

ipcMain.handle('companion:capture-execute', async (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:capture-execute request');
  }
  if (!rawReq || typeof rawReq !== 'object') {
    return { ok: false, error: 'Invalid capture request.' };
  }
  const req = rawReq as { mode?: unknown; sourceId?: unknown };
  if (req.mode !== 'display' && req.mode !== 'window') {
    return { ok: false, error: 'Unsupported capture mode.' };
  }
  if (typeof req.sourceId !== 'string' || !req.sourceId.trim()) {
    return { ok: false, error: 'Missing target source ID.' };
  }
  return captureOnceIntoStaging({
    mode: req.mode,
    sourceId: req.sourceId.trim(),
  });
});

ipcMain.handle('companion:capture-start-region', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:capture-start-region request');
  }
  return startRegionCaptureSession();
});

ipcMain.handle('companion:capture-confirm', (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:capture-confirm request');
  }
  if (!rawReq || typeof rawReq !== 'object') {
    return { ok: false, error: 'Invalid confirm payload.' };
  }
  const reqObj = rawReq as { captureId?: unknown; retentionMode?: unknown };
  const captureId = reqObj.captureId;
  if (typeof captureId !== 'string' || !captureId.trim()) {
    return { ok: false, error: 'captureId is required.' };
  }
  const retentionMode =
    reqObj.retentionMode !== undefined ? normalizeRetentionMode(reqObj.retentionMode) : undefined;
  return captureStaging.confirm(captureId.trim(), retentionMode);
});

ipcMain.handle('companion:capture-set-retention', (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:capture-set-retention request');
  }
  if (!rawReq || typeof rawReq !== 'object') {
    return { ok: false, error: 'Invalid retention payload.' };
  }
  const reqObj = rawReq as { captureId?: unknown; retentionMode?: unknown };
  const captureId = typeof reqObj.captureId === 'string' ? reqObj.captureId.trim() : '';
  if (!captureId) {
    return { ok: false, error: 'captureId is required.' };
  }
  const mode: CaptureRetentionMode = normalizeRetentionMode(reqObj.retentionMode);
  return captureStaging.setRetentionMode(captureId, mode);
});

ipcMain.handle('companion:capture-get-meta', (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:capture-get-meta request');
  }
  return {
    ok: true,
    meta: captureStaging.getMeta(),
  };
});

ipcMain.handle('companion:capture-discard', (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:capture-discard request');
  }
  const captureId =
    rawReq && typeof rawReq === 'object' && typeof (rawReq as { captureId?: unknown }).captureId === 'string'
      ? String((rawReq as { captureId: string }).captureId).trim()
      : undefined;
  return { ok: captureStaging.discard(captureId) };
});

ipcMain.handle('companion:vision-models', async (event) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:vision-models request');
  }
  try {
    const res = await fetch(`${processMgr.getBackendBaseUrl()}/api/ai/catalog`, {
      method: 'GET',
      headers: { 'X-NEXUS-Token': SESSION_TOKEN },
      signal: AbortSignal.timeout(5000),
    });
    const data: any = await res.json().catch(() => ({}));
    if (!res.ok) {
      return { ok: false, models: [], error: data?.detail || `HTTP ${res.status}` };
    }
    const visionModels = Array.isArray(data?.models)
      ? data.models.filter((m: any) => m?.is_installed && m?.supports_vision)
      : [];
    return {
      ok: true,
      ollamaAvailable: Boolean(data?.ollama_available),
      models: visionModels,
    };
  } catch (err: any) {
    return { ok: false, models: [], error: err?.message || 'Backend unavailable' };
  }
});

function buildVisionMultipartForm(
  staged: { buffer: Buffer; mode: string },
  params: {
    prompt: string;
    requestId: string;
    modelName?: string;
    isExplicitConfirmation?: boolean;
    history?: unknown;
  }
): FormData {
  const form = new FormData();
  form.append('image', new Blob([new Uint8Array(staged.buffer)], { type: 'image/png' }), 'capture.png');
  form.append('prompt', params.prompt);
  form.append('request_id', params.requestId);
  form.append('capture_mode', staged.mode);
  if (params.modelName) {
    form.append('model_name', params.modelName);
  }
  if (params.isExplicitConfirmation) {
    form.append('is_explicit_confirmation', 'true');
  }
  if (Array.isArray(params.history) && params.history.length > 0) {
    form.append('history', JSON.stringify(params.history.slice(-12)));
  }
  return form;
}

ipcMain.handle('companion:vision-ask', async (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:vision-ask request');
  }
  if (!rawReq || typeof rawReq !== 'object') {
    return { ok: false, retryable: false, error: 'Invalid vision request payload.' };
  }
  const req = rawReq as {
    captureId?: unknown;
    prompt?: unknown;
    requestId?: unknown;
    modelName?: unknown;
    isExplicitConfirmation?: unknown;
    retentionMode?: unknown;
    history?: unknown;
  };
  const captureId = typeof req.captureId === 'string' ? req.captureId.trim() : '';
  const prompt = typeof req.prompt === 'string' ? req.prompt.trim() : '';
  const requestId = typeof req.requestId === 'string' ? req.requestId.trim() : '';
  const modelName = typeof req.modelName === 'string' ? req.modelName.trim() : '';
  const isExplicitConfirmation = Boolean(req.isExplicitConfirmation);

  if (!captureId || !prompt || !requestId) {
    return {
      ok: false,
      retryable: true,
      error: 'captureId, prompt, and requestId are required.',
    };
  }

  if (req.retentionMode !== undefined) {
    captureStaging.setRetentionMode(captureId, normalizeRetentionMode(req.retentionMode));
  }

  // Peek without discarding so retryable failures preserve the user's confirmed capture
  const staged = captureStaging.peekConfirmed(captureId);
  if (!staged) {
    return {
      ok: false,
      retryable: false,
      error: 'Screenshot must be confirmed first or its RAM staging expired.',
    };
  }
  const capturedGenSeq = staged.generationSeq;

  try {
    await processMgr.ensureLocalOllamaRunning(ROOT_DIR);
    const form = buildVisionMultipartForm(staged, {
      prompt,
      requestId,
      modelName,
      isExplicitConfirmation,
      history: req.history,
    });

    const res = await fetch(`${processMgr.getBackendBaseUrl()}/api/ai/vision/ask`, {
      method: 'POST',
      headers: { 'X-NEXUS-Token': SESSION_TOKEN },
      body: form,
      signal: AbortSignal.timeout(135_000),
    });
    const data: any = await res.json().catch(() => ({}));
    if (res.ok && data?.status === 'completed') {
      const comp = captureStaging.completeSuccessfulAsk(captureId, capturedGenSeq);
      return {
        ok: true,
        ...data,
        captureGenerationSeq: capturedGenSeq,
        captureRetained: comp.retained,
        retentionMode: comp.retentionMode,
        captureMeta: comp.meta,
      };
    }

    const errText = String(data?.detail || data?.error || `HTTP ${res.status}`);
    const isUncertain =
      res.status === 504 ||
      (res.status === 409 && errText.toLowerCase().includes('uncertain'));
    return {
      ok: false,
      status: res.status,
      uncertain: isUncertain,
      retryable: !isUncertain && res.status !== 409,
      confirmationRequired: res.status === 403,
      error: errText,
    };
  } catch (err: any) {
    const msg = String(err?.message || 'Vision inference failed.');
    const timedOut =
      err?.name === 'TimeoutError' ||
      err?.name === 'AbortError' ||
      msg.toLowerCase().includes('timeout');
    return {
      ok: false,
      status: timedOut ? 504 : 503,
      uncertain: timedOut,
      retryable: !timedOut,
      error: timedOut
        ? 'Vision request timed out; upstream may still be generating. Check status before retrying.'
        : msg,
    };
  } finally {
    staged.buffer.fill(0);
  }
});

ipcMain.handle('companion:vision-stream', async (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:vision-stream request');
  }
  if (!rawReq || typeof rawReq !== 'object') {
    return { ok: false, retryable: false, error: 'Invalid vision stream request payload.' };
  }
  const req = rawReq as {
    captureId?: unknown;
    prompt?: unknown;
    requestId?: unknown;
    modelName?: unknown;
    isExplicitConfirmation?: unknown;
    retentionMode?: unknown;
    history?: unknown;
  };
  const captureId = typeof req.captureId === 'string' ? req.captureId.trim() : '';
  const prompt = typeof req.prompt === 'string' ? req.prompt.trim() : '';
  const requestId = typeof req.requestId === 'string' ? req.requestId.trim() : '';
  const modelName = typeof req.modelName === 'string' ? req.modelName.trim() : '';
  const isExplicitConfirmation = Boolean(req.isExplicitConfirmation);

  if (!captureId || !prompt || !requestId) {
    return {
      ok: false,
      retryable: true,
      error: 'captureId, prompt, and requestId are required.',
    };
  }

  if (req.retentionMode !== undefined) {
    captureStaging.setRetentionMode(captureId, normalizeRetentionMode(req.retentionMode));
  }

  const staged = captureStaging.peekConfirmed(captureId);
  if (!staged) {
    return {
      ok: false,
      retryable: false,
      error: 'Screenshot must be confirmed first or its RAM staging expired.',
    };
  }
  const capturedGenSeq = staged.generationSeq;

  const emitToSender = (payload: Record<string, unknown>): void => {
    try {
      if (!event.sender.isDestroyed()) {
        event.sender.send('companion:vision-stream-event', payload);
      }
    } catch {
      // Renderer closing or detached: never cancel backend-owned Ollama work
    }
  };

  const abortCtrl = new AbortController();
  let streamTimer: ReturnType<typeof setTimeout> | null = null;
  let timedOut = false;
  let sawFirstToken = false;
  const resetStreamTimer = (ms: number): void => {
    if (streamTimer) clearTimeout(streamTimer);
    streamTimer = setTimeout(() => {
      timedOut = true;
      abortCtrl.abort(new Error('Vision stream timeout'));
    }, ms);
  };

  try {
    await processMgr.ensureLocalOllamaRunning(ROOT_DIR);
    const form = buildVisionMultipartForm(staged, {
      prompt,
      requestId,
      modelName,
      isExplicitConfirmation,
      history: req.history,
    });

    // Initial cold-load/eval timeout (180s for CPU model load + image prefill).
    resetStreamTimer(180_000);
    const res = await fetch(`${processMgr.getBackendBaseUrl()}/api/ai/vision/stream`, {
      method: 'POST',
      headers: { 'X-NEXUS-Token': SESSION_TOKEN },
      body: form,
      signal: abortCtrl.signal,
    });

    if (!res.ok || !res.body) {
      const data: any = await res.json().catch(() => ({}));
      const errText = String(data?.detail || data?.error || `HTTP ${res.status}`);
      const isUncertain =
        res.status === 504 ||
        (res.status === 409 && errText.toLowerCase().includes('uncertain'));
      return {
        ok: false,
        status: res.status,
        uncertain: isUncertain,
        retryable: !isUncertain && res.status !== 409,
        confirmationRequired: res.status === 403,
        error: errText,
      };
    }

    const reader = res.body.getReader();
    const decoder = new TextDecoder('utf-8');
    let sseBuffer = '';
    let finalResult: any = null;
    let streamErr: any = null;

    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      sseBuffer += decoder.decode(value, { stream: true });
      const lines = sseBuffer.split(/\r?\n/);
      sseBuffer = lines.pop() || '';
      for (const line of lines) {
        if (!line.startsWith('data: ')) continue;
        const rawJson = line.slice(6).trim();
        if (!rawJson) continue;
        let evt: any;
        try {
          evt = JSON.parse(rawJson);
        } catch {
          continue;
        }
        if (evt?.event === 'start' || evt?.event === 'token') {
          if (evt?.event === 'token') {
            sawFirstToken = true;
          }
          // Shorter per-chunk idle timeout (45s) once tokens start flowing.
          resetStreamTimer(sawFirstToken ? 45_000 : 180_000);
          emitToSender({
            requestId,
            captureId,
            captureGenerationSeq: capturedGenSeq,
            event: evt.event,
            token: evt.token || '',
            model: evt.model,
            display_name: evt.display_name,
          });
        } else if (evt?.event === 'done' && evt?.result) {
          finalResult = evt.result;
          emitToSender({
            requestId,
            captureId,
            captureGenerationSeq: capturedGenSeq,
            event: 'done',
            model: finalResult.model,
            display_name: finalResult.display_name,
            normalized_dimensions: finalResult.normalized_dimensions,
          });
        } else if (evt?.event === 'error') {
          streamErr = evt;
          emitToSender({
            requestId,
            captureId,
            captureGenerationSeq: capturedGenSeq,
            event: 'error',
            error: evt.error || 'Vision stream error.',
            uncertain: Boolean(evt.uncertain),
            retryable: Boolean(evt.retryable),
          });
        }
      }
    }

    if (streamErr) {
      const code = Number(streamErr.status_code || 500);
      return {
        ok: false,
        status: code,
        uncertain: Boolean(streamErr.uncertain),
        retryable: Boolean(streamErr.retryable),
        confirmationRequired: code === 403,
        error: String(streamErr.error || 'Vision stream failed.'),
      };
    }

    if (finalResult && finalResult.status === 'completed') {
      const comp = captureStaging.completeSuccessfulAsk(captureId, capturedGenSeq);
      return {
        ok: true,
        ...finalResult,
        captureGenerationSeq: capturedGenSeq,
        captureRetained: comp.retained,
        retentionMode: comp.retentionMode,
        captureMeta: comp.meta,
      };
    }

    // Stream closed cleanly from network before `done` event arrived -> treat as uncertain and preserve capture!
    return {
      ok: false,
      status: 504,
      uncertain: true,
      retryable: false,
      error: 'Vision stream disconnected before completion confirmation; check request status.',
    };
  } catch (err: any) {
    const msg = String(err?.message || 'Vision stream failed.');
    const isTimeoutErr =
      timedOut ||
      err?.name === 'TimeoutError' ||
      err?.name === 'AbortError' ||
      msg.toLowerCase().includes('timeout');
    if (isTimeoutErr) {
      // Best-effort upstream cancel so Ollama stops generating and doesn't block the next retry.
      void fetch(`${processMgr.getBackendBaseUrl()}/api/ai/vision/cancel/${encodeURIComponent(requestId)}`, {
        method: 'POST',
        headers: { 'X-NEXUS-Token': SESSION_TOKEN },
        signal: AbortSignal.timeout(3_000),
      }).catch(() => {});
    }
    return {
      ok: false,
      status: isTimeoutErr ? 504 : 503,
      uncertain: isTimeoutErr,
      retryable: !isTimeoutErr,
      error: isTimeoutErr
        ? 'Vision stream timed out; upstream cancel requested. You can retry shortly.'
        : msg,
    };
  } finally {
    if (streamTimer) clearTimeout(streamTimer);
    staged.buffer.fill(0);
  }
});

ipcMain.handle('companion:vision-request-status', async (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:vision-request-status request');
  }
  const reqObj = (rawReq && typeof rawReq === 'object' ? rawReq : {}) as {
    requestId?: unknown;
    captureId?: unknown;
    captureGenerationSeq?: unknown;
  };
  const requestId = typeof reqObj.requestId === 'string' ? reqObj.requestId.trim() : '';
  const expectedGenSeq =
    typeof reqObj.captureGenerationSeq === 'number' && Number.isFinite(reqObj.captureGenerationSeq)
      ? reqObj.captureGenerationSeq
      : undefined;
  if (!requestId) {
    return { status: 'unknown', error: 'requestId is required.' };
  }
  try {
    const res = await fetch(
      `${processMgr.getBackendBaseUrl()}/api/ai/vision/status/${encodeURIComponent(requestId)}`,
      {
        method: 'GET',
        headers: { 'X-NEXUS-Token': SESSION_TOKEN },
        signal: AbortSignal.timeout(5000),
      }
    );
    const data: any = await res.json().catch(() => ({}));
    if (res.ok && data?.status === 'completed' && typeof reqObj.captureId === 'string' && reqObj.captureId) {
      const comp = captureStaging.completeSuccessfulAsk(reqObj.captureId.trim(), expectedGenSeq);
      return {
        ...data,
        captureRetained: comp.retained,
        retentionMode: comp.retentionMode,
        captureMeta: comp.meta,
      };
    }
    return data;
  } catch (err: any) {
    return { status: 'unknown', error: err?.message || 'Could not reach backend status endpoint.' };
  }
});

ipcMain.handle('companion:send-context-to-chat', async (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:send-context-to-chat request');
  }
  const reqObj = (rawReq && typeof rawReq === 'object' ? rawReq : {}) as {
    captureId?: unknown;
    promptSummary?: unknown;
    answerSummary?: unknown;
  };
  let meta = captureStaging.getMeta();
  if (meta && meta.confirmed && meta.retentionMode === 'single_turn') {
    const upgraded = captureStaging.setRetentionMode(meta.captureId, 'ttl_5m', meta.generationSeq);
    if (upgraded.ok) {
      meta = upgraded.meta;
    }
  }
  if (!meta && typeof reqObj.answerSummary !== 'string') {
    return { ok: false, error: 'No confirmed screen capture or vision summary is active to send.' };
  }

  await enterMainMode();
  const payload = {
    type: 'screen_context_handoff',
    context: {
      captureId: meta?.captureId ?? null,
      generationSeq: meta?.generationSeq ?? null,
      mode: meta?.mode ?? null,
      sourceLabel: meta?.sourceLabel ?? 'Screen Vision',
      width: meta?.width ?? null,
      height: meta?.height ?? null,
      scaleFactor: meta?.scaleFactor ?? 1,
      confirmed: Boolean(meta?.confirmed),
      capturedAt: meta?.capturedAt ?? Date.now(),
      retentionMode: meta?.retentionMode ?? null,
      expiresAt: meta?.expiresAt ?? null,
      stale: Boolean(meta?.stale),
      warningText: meta?.warningText ?? null,
      promptSummary: typeof reqObj.promptSummary === 'string' ? reqObj.promptSummary.slice(0, 500) : null,
      answerSummary: typeof reqObj.answerSummary === 'string' ? reqObj.answerSummary.slice(0, 2000) : null,
    },
  };
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('companion:state-update', payload);
  }
  return { ok: true, context: payload.context };
});

ipcMain.handle('companion:run-command', async (event, rawCommand: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:run-command request');
  }
  const command = typeof rawCommand === 'string' ? rawCommand.trim().slice(0, 300) : '';
  if (!command) {
    return { ok: false, handled: false, error: 'Type a command like "open youtube".' };
  }
  try {
    const res = await fetch(`${processMgr.getBackendBaseUrl()}/api/actions/route`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        'X-NEXUS-Token': SESSION_TOKEN,
      },
      body: JSON.stringify({ message: command, input_source: 'user_typed' }),
      signal: AbortSignal.timeout(12000),
    });
    const data = (await res.json().catch(() => ({}))) as Record<string, any>;
    if (!res.ok) {
      return {
        ok: false,
        handled: false,
        error: typeof data?.detail === 'string' ? data.detail : `Command failed (HTTP ${res.status}).`,
      };
    }
    return {
      ok: true,
      handled: Boolean(data?.handled),
      mode: typeof data?.mode === 'string' ? data.mode : '',
      reply: typeof data?.reply === 'string' ? data.reply : '',
    };
  } catch (err: any) {
    return { ok: false, handled: false, error: err?.message || 'Could not reach NexusBlob backend.' };
  }
});

ipcMain.handle('companion:vision-cancel', async (event, rawReq: unknown) => {
  if (!isTrustedRendererFrame(event)) {
    throw new Error('Unauthorized IPC companion:vision-cancel request');
  }
  const requestId =
    rawReq && typeof rawReq === 'object' && typeof (rawReq as { requestId?: unknown }).requestId === 'string'
      ? String((rawReq as { requestId: string }).requestId).trim()
      : '';
  if (!requestId) {
    return { cancelled_confirmed: false, error: 'requestId is required.' };
  }
  try {
    const res = await fetch(
      `${processMgr.getBackendBaseUrl()}/api/ai/vision/cancel/${encodeURIComponent(requestId)}`,
      {
        method: 'POST',
        headers: { 'X-NEXUS-Token': SESSION_TOKEN },
        signal: AbortSignal.timeout(5000),
      }
    );
    return await res.json().catch(() => ({ cancelled_confirmed: false }));
  } catch (err: any) {
    return { cancelled_confirmed: false, error: err?.message || 'Cancel request failed.' };
  }
});

ipcMain.handle('region-select:submit', async (event, rawRegion: unknown) => {
  if (!isTrustedRegionSelectorFrame(event)) {
    throw new Error('Unauthorized IPC region-select:submit request');
  }
  const norm = normalizeRegionRect(rawRegion);
  const pending = pendingRegionCapture;
  pendingRegionCapture = null;
  closeAllRegionOverlays();

  if (!pending) {
    return { ok: false };
  }
  if (!norm.ok || !norm.rect) {
    if (pending.restoreCompanion && companionWindow && !companionWindow.isDestroyed()) {
      companionWindow.showInactive();
    }
    pending.resolve({ ok: false, error: norm.error || 'Invalid region coordinates.' });
    return { ok: false, error: norm.error || 'Invalid region coordinates.' };
  }

  // Allow Windows compositor to drop overlay tint before grabbing screen pixels
  await waitMs(75);
  const result = await captureOnceIntoStaging({
    mode: 'region',
    regionRect: norm.rect,
  });

  if (pending.restoreCompanion && companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.showInactive();
    pushCompanionState();
  }
  pending.resolve(result);
  return { ok: result.ok };
});

ipcMain.handle('region-select:cancel', (event) => {
  if (!isTrustedRegionSelectorFrame(event)) {
    throw new Error('Unauthorized IPC region-select:cancel request');
  }
  cancelPendingRegionCapture();
  return { ok: true };
});

ipcMain.on('companion:background-task', (event, rawTask: unknown) => {
  if (!isTrustedRendererFrame(event)) return;
  if (!rawTask || typeof rawTask !== 'object') return;
  const t = rawTask as Record<string, unknown>;

  latestBackgroundTask = {
    active: Boolean(t.active),
    title: typeof t.title === 'string' ? t.title.slice(0, 100) : 'NEXUS Background Task',
    detail: typeof t.detail === 'string' ? t.detail.slice(0, 160) : '',
    progress: typeof t.progress === 'number' ? Math.max(0, Math.min(100, t.progress)) : 0,
    status: typeof t.status === 'string' ? t.status : Boolean(t.active) ? 'running' : 'idle',
  };

  pushCompanionState();

  // Only surface the Mini Dynamic Island automatically when main app is hidden/minimized!
  const mainHiddenOrMinimized =
    !mainWindow || mainWindow.isDestroyed() || !mainWindow.isVisible() || mainWindow.isMinimized();

  if (latestBackgroundTask.active && mainHiddenOrMinimized && companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.showInactive();
  }
});

ipcMain.on('companion:action', (event, rawData: unknown) => {
  if (!isTrustedRendererFrame(event)) return;
  if (!rawData || typeof rawData !== 'object') return;

  const candidate = rawData as { action?: unknown; payload?: unknown };
  if (typeof candidate.action !== 'string' || !ALLOWED_COMPANION_ACTIONS.has(candidate.action)) {
    return;
  }
  if (!mainWindow || mainWindow.isDestroyed()) {
    scheduleMiniIdleUnload();
  }

  if (candidate.action === 'open_main') {
    void enterMainMode();
    return;
  }

  const safePayload =
    candidate.payload === undefined ||
    typeof candidate.payload === 'string' ||
    typeof candidate.payload === 'boolean' ||
    typeof candidate.payload === 'number'
      ? candidate.payload
      : null;

  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('companion:state-update', {
      type: 'action',
      action: candidate.action,
      payload: safePayload,
    });
  }
});

// Single-instance guard so relaunching NEXUS focuses the active window instead of spawning conflicting backends
const gotSingleInstanceLock = app.requestSingleInstanceLock();
if (!gotSingleInstanceLock) {
  app.quit();
} else {
  app.on('second-instance', () => {
    void enterMainMode();
  });
}

// App Lifecycle
app.whenReady().then(async () => {
  if (!gotSingleInstanceLock) return;
  Menu.setApplicationMenu(null);
  // Explicit Push-to-Talk microphone permission policy: grant only 'media' from trusted local windows
  session.defaultSession.setPermissionRequestHandler((webContents, permission, callback) => {
    const trusted = isTrustedUrl(webContents.getURL() || '');
    callback(trusted && permission === 'media');
  });
  await processMgr.startBackend(ROOT_DIR, SESSION_TOKEN);
  await createMainWindow();
  await createCompanionWindow();
  createTray();
  syncFloatingShortcut();
  const initialCompanionState = getCompanionStore().getState();
  if (initialCompanionState.enabled && initialCompanionState.launchOnStartup) {
    await showFloatingCompanion();
  }

  screen.on('display-added', reclampFloatingCompanionIfOpen);
  screen.on('display-removed', reclampFloatingCompanionIfOpen);
  screen.on('display-metrics-changed', reclampFloatingCompanionIfOpen);

  // Global 2-key hotkey Alt+N opens/focuses NexusBlob (Alt+Space is also tried as optional alias,
  // though Windows reserves Alt+Space for the window system menu on many systems).
  const toggleOpenOrMini = () => {
    if (
      mainWindow &&
      !mainWindow.isDestroyed() &&
      mainWindow.isVisible() &&
      !mainWindow.isMinimized() &&
      mainWindow.isFocused()
    ) {
      void enterMiniMode();
    } else {
      void enterMainMode();
    }
  };

  const openShortcutsRegistered: string[] = [];
  for (const openKey of ['Alt+N', 'Alt+Space']) {
    try {
      const ok = globalShortcut.register(openKey, toggleOpenOrMini);
      if (ok) {
        openShortcutsRegistered.push(openKey);
        console.log(`[Main] Global open shortcut registered: ${openKey}`);
      } else {
        console.warn(`[Main] Global shortcut ${openKey} could not be registered (already reserved by OS/app).`);
      }
    } catch (err) {
      console.warn(`[Main] Could not register ${openKey} shortcut:`, err);
    }
  }

  // Global 2-key hotkey Alt+V (and Alt+Shift+V alias) opens MINI BLOB and toggles Push-to-Talk voice
  // right over whatever app you are using (without forcing the full main window open).
  const triggerGlobalVoiceShortcut = () => {
    void showFloatingCompanion().then(() => {
      const sendTrigger = () => {
        if (companionWindow && !companionWindow.isDestroyed()) {
          companionWindow.webContents.send('companion:state-update', { type: 'voice_ptt_trigger' });
        }
      };
      if (companionWindow && !companionWindow.isDestroyed() && companionWindow.webContents.isLoading()) {
        companionWindow.webContents.once('did-finish-load', sendTrigger);
      } else {
        setTimeout(sendTrigger, 120);
      }
    });
  };

  const voiceShortcutsRegistered: string[] = [];
  for (const voiceKey of ['Alt+V', 'Alt+Shift+V']) {
    try {
      const ok = globalShortcut.register(voiceKey, triggerGlobalVoiceShortcut);
      if (ok) {
        voiceShortcutsRegistered.push(voiceKey);
        console.log(`[Main] Global voice shortcut registered: ${voiceKey}`);
      } else {
        console.warn(`[Main] Global shortcut ${voiceKey} is already in use by another app.`);
      }
    } catch (err) {
      console.warn(`[Main] Could not register ${voiceKey} shortcut:`, err);
    }
  }
  if (tray) {
    const openLabel = openShortcutsRegistered.length > 0 ? openShortcutsRegistered.join(' / ') : 'Unavailable';
    const voiceLabel = voiceShortcutsRegistered.length > 0 ? voiceShortcutsRegistered.join(' / ') : 'Unavailable';
    tray.setToolTip(`NexusBlob AI (Open: ${openLabel} | Voice: ${voiceLabel})`);
  }

  app.on('activate', () => {
    void enterMainMode();
  });
});

app.on('will-quit', () => {
  globalShortcut.unregisterAll();
});

app.on('before-quit', async () => {
  isExplicitQuitting = true;
  cancelPendingRegionCapture();
  captureStaging.clear();
  destroyOverlayWindow();
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.hide();
    companionWindow.destroy();
    companionWindow = null;
  }
  await processMgr.stopAll();
});

app.on('window-all-closed', async () => {
  if (!isExplicitQuitting && companionWindow && !companionWindow.isDestroyed()) {
    return;
  }
  clearMiniIdleTimer();
  await processMgr.stopAll();
  app.quit();
});

process.on('SIGINT', async () => {
  await processMgr.stopAll();
  process.exit(0);
});

process.on('SIGTERM', async () => {
  await processMgr.stopAll();
  process.exit(0);
});
