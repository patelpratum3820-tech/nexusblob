import {
  app,
  BrowserWindow,
  clipboard,
  dialog,
  globalShortcut,
  ipcMain,
  Menu,
  nativeImage,
  screen,
  shell,
  Tray,
} from 'electron';
import crypto from 'crypto';
import path from 'path';
import fs from 'fs';
import zlib from 'zlib';
import { pathToFileURL } from 'url';
import { ProcessManager } from './processManager';

delete process.env.ELECTRON_RUN_AS_NODE;

let mainWindow: BrowserWindow | null = null;
let companionWindow: BrowserWindow | null = null;
let tray: Tray | null = null;
let isExplicitQuitting = false;
let latestBackgroundTask: Record<string, any> = {
  active: false,
  title: 'NEXUS Ready',
  detail: 'Background companion standby',
  progress: 0,
  status: 'idle',
};

const processMgr = new ProcessManager();
const SESSION_TOKEN = crypto.randomBytes(32).toString('hex');

const ROOT_DIR = path.resolve(__dirname, '..', '..');
const DIST_INDEX_PATH = path.join(ROOT_DIR, 'frontend', 'dist', 'index.html');
const ICON_PNG_PATH = path.join(ROOT_DIR, 'desktop', 'assets', 'nexus.png');
const ICON_ICO_PATH = path.join(ROOT_DIR, 'desktop', 'assets', 'nexus.ico');
const DIST_INDEX_URL = pathToFileURL(DIST_INDEX_PATH).href;
const hasDist = fs.existsSync(DIST_INDEX_PATH);
const isDev = process.env.NODE_ENV === 'development' || (!app.isPackaged && !hasDist);

function isTrustedUrl(url: string): boolean {
  const baseUrl = (url || '').split('#')[0];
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

function installNavigationGuards(win: BrowserWindow): void {
  win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  win.webContents.on('will-navigate', (event, url) => {
    if (!isTrustedUrl(url)) {
      event.preventDefault();
    }
  });
}

const ALLOWED_COMPANION_ACTIONS = new Set(['voice_toggle', 'quick_prompt', 'open_main', 'stop_task']);

function pushCompanionState(extra?: Record<string, any>): void {
  const payload = {
    type: 'background_task',
    ...latestBackgroundTask,
    ...(extra || {}),
  };
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.webContents.send('companion:state-update', payload);
  }
}

/**
 * Mutual Visibility Rule:
 * NEVER show both Main App window and floating Grok Blob Mini Island at the same time.
 * Mini Island is strictly for Mini Mode / background PC tasks when the Main App is hidden.
 */
async function enterMiniMode(): Promise<void> {
  if (!companionWindow || companionWindow.isDestroyed()) {
    await createCompanionWindow();
  }
  if (mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible()) {
    mainWindow.hide();
  }
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.showInactive();
    pushCompanionState();
  }
}

async function enterMainMode(): Promise<void> {
  if (companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()) {
    companionWindow.hide();
  }
  if (mainWindow && !mainWindow.isDestroyed()) {
    if (mainWindow.isMinimized()) {
      mainWindow.restore();
    }
    if (!mainWindow.isVisible()) {
      mainWindow.show();
    }
    mainWindow.focus();
  } else {
    await createMainWindow();
  }
}

async function createMainWindow(): Promise<void> {
  mainWindow = new BrowserWindow({
    width: 1320,
    height: 840,
    minWidth: 960,
    minHeight: 640,
    backgroundColor: '#00000000',
    frame: false,
    transparent: true,
    autoHideMenuBar: true,
    icon: fs.existsSync(ICON_ICO_PATH) ? ICON_ICO_PATH : ICON_PNG_PATH,
    title: 'NEXUS — Personal AI OS',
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
    // Keep companion hidden whenever main app opens
    if (companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()) {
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
    if (companionWindow && !companionWindow.isDestroyed() && companionWindow.isVisible()) {
      companionWindow.hide();
    }
  });

  mainWindow.on('close', (event) => {
    if (isExplicitQuitting) {
      return;
    }
    // Closing the main window exits NEXUS cleanly (never leave Mini Dynamic Island orphaned).
    event.preventDefault();
    isExplicitQuitting = true;
    if (companionWindow && !companionWindow.isDestroyed()) {
      companionWindow.hide();
      companionWindow.destroy();
      companionWindow = null;
    }
    void processMgr.stopAll().finally(() => {
      app.quit();
    });
  });

  mainWindow.on('closed', () => {
    mainWindow = null;
  });
}

async function createCompanionWindow(): Promise<void> {
  const primaryDisplay = screen.getPrimaryDisplay();
  const { width } = primaryDisplay.workAreaSize;
  const startWidth = 272;
  const startHeight = 60;

  companionWindow = new BrowserWindow({
    width: startWidth,
    height: startHeight,
    x: Math.round((width - startWidth) / 2),
    y: 16,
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
    show: false, // Hidden by default so Main App never overlaps with Blob!
  });

  installNavigationGuards(companionWindow);

  if (isDev) {
    await companionWindow.loadURL('http://localhost:5173/#companion');
  } else {
    await companionWindow.loadFile(DIST_INDEX_PATH, { hash: 'companion' });
  }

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
  tray.setToolTip('NEXUS Personal AI OS (Alt+Space to toggle Mini Blob)');

  const menu = Menu.buildFromTemplate([
    {
      label: 'Open NEXUS Workspace',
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
    { type: 'separator' },
    {
      label: 'Quit NEXUS Cleanly',
      click: async () => {
        isExplicitQuitting = true;
        await processMgr.stopAll();
        app.quit();
      },
    },
  ]);

  tray.setContextMenu(menu);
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
  const raw = fs.readFileSync(chosen);
  const maxBytes = 65536;
  const slice = raw.subarray(0, maxBytes);
  if (slice.includes(0)) {
    return { error: 'Binary files are not supported. Choose a text or code file.' };
  }
  return {
    name: path.basename(chosen),
    path: chosen,
    content: slice.toString('utf8'),
    truncated: raw.length > maxBytes,
  };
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

ipcMain.on('app:exit', async (event) => {
  if (!isTrustedRendererFrame(event)) return;
  if (isExplicitQuitting) return;
  isExplicitQuitting = true;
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

ipcMain.on('companion:resize', (event, rawArg: unknown) => {
  if (!isTrustedRendererFrame(event)) return;
  if (!companionWindow || companionWindow.isDestroyed()) return;

  let expanded = false;
  let reqWidth = 272;
  let reqHeight = 60;
  if (typeof rawArg === 'boolean') {
    expanded = rawArg;
    reqWidth = expanded ? 380 : 272;
    reqHeight = expanded ? 176 : 60;
  } else if (rawArg && typeof rawArg === 'object') {
    const obj = rawArg as { expanded?: unknown; width?: unknown; height?: unknown };
    expanded = Boolean(obj.expanded);
    reqWidth =
      typeof obj.width === 'number' && Number.isFinite(obj.width)
        ? Math.max(272, Math.min(440, Math.round(obj.width)))
        : expanded
        ? 380
        : 272;
    reqHeight =
      typeof obj.height === 'number' && Number.isFinite(obj.height)
        ? Math.max(60, Math.min(380, Math.round(obj.height)))
        : expanded
        ? 176
        : 60;
  } else {
    return;
  }

  const targetWidth = expanded ? reqWidth : 284;
  const targetHeight = expanded ? reqHeight : 56;
  const bounds = companionWindow.getBounds();
  const centerX = bounds.x + Math.round(bounds.width / 2);
  const x = Math.max(0, centerX - Math.round(targetWidth / 2));

  companionWindow.setResizable(true);
  companionWindow.setBounds({ x, y: bounds.y, width: targetWidth, height: targetHeight });
  companionWindow.setResizable(false);
});

ipcMain.on('companion:move-by', (event, rawDelta: unknown) => {
  if (!isTrustedRendererFrame(event)) return;
  if (!companionWindow || companionWindow.isDestroyed()) return;
  if (!rawDelta || typeof rawDelta !== 'object') return;
  const { dx, dy } = rawDelta as { dx?: unknown; dy?: unknown };
  if (typeof dx !== 'number' || typeof dy !== 'number' || !Number.isFinite(dx) || !Number.isFinite(dy)) return;
  const [x, y] = companionWindow.getPosition();
  companionWindow.setPosition(Math.round(x + dx), Math.round(y + dy));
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
function resolveBackendPython(): string {
  const candidates = [
    path.join(ROOT_DIR, 'backend', '.venv', 'Scripts', 'python.exe'),
    path.join(ROOT_DIR, '.venv', 'Scripts', 'python.exe'),
    path.join(ROOT_DIR, 'backend', '.venv', 'bin', 'python'),
  ];
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  return 'python';
}

app.whenReady().then(async () => {
  if (!gotSingleInstanceLock) return;
  Menu.setApplicationMenu(null);
  await processMgr.startBackend(ROOT_DIR, SESSION_TOKEN, resolveBackendPython());
  await createMainWindow();
  await createCompanionWindow();
  createTray();

  // Global hotkey Alt+Space toggles cleanly between Mini Dynamic Island & Main Window
  try {
    globalShortcut.register('Alt+Space', () => {
      if (mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible() && !mainWindow.isMinimized()) {
        void enterMiniMode();
      } else {
        void enterMainMode();
      }
    });
  } catch (err) {
    console.warn('[Main] Could not register Alt+Space shortcut:', err);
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
  if (companionWindow && !companionWindow.isDestroyed()) {
    companionWindow.hide();
    companionWindow.destroy();
    companionWindow = null;
  }
  await processMgr.stopAll();
});

app.on('window-all-closed', async () => {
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
