import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const __dirname = path.dirname(fileURLToPath(import.meta.url));
const desktopRoot = path.resolve(__dirname, '..');

const { ProcessManager } = require(path.join(desktopRoot, 'dist', 'processManager.js'));
const {
  clampCompanionBounds,
  CompanionShortcutController,
  CompanionStateStore,
  DEFAULT_COMPANION_HEIGHT,
  DEFAULT_COMPANION_WIDTH,
  FLOATING_COMPANION_SHORTCUT,
  validateCompanionShortcut,
} = require(path.join(desktopRoot, 'dist', 'companionWindow.js'));
const { getPhase1VisionCapabilities } = require(path.join(desktopRoot, 'dist', 'visionContract.js'));
const {
  CaptureStagingStore,
  computeCaptureThumbnailHint,
  computePhysicalCropRect,
  DEFAULT_CAPTURE_POLICY,
  encodeWithinStagingPolicy,
  normalizeCapturePolicy,
  normalizeRegionRect,
} = require(path.join(desktopRoot, 'dist', 'captureManager.js'));

test('ProcessManager isolates owned PIDs and never kills external processes', async () => {
  const pm = new ProcessManager();
  const fakeExternalOllamaPid = 99999999;

  assert.equal(pm.isOwnedProcess(fakeExternalOllamaPid), false);
  const stoppedExternal = await pm.terminateOwnedProcess(fakeExternalOllamaPid);
  assert.equal(stoppedExternal, false);

  pm.registerOwnedProcess(424242);
  assert.equal(pm.isOwnedProcess(424242), true);
  assert.deepEqual(pm.getOwnedPids(), [424242]);

  pm.unregisterOwnedProcess(424242);
  assert.equal(pm.isOwnedProcess(424242), false);
});

test('Electron main.ts enforces clean quit on window close, companion:close, and sandbox: true', () => {
  const mainSrc = fs.readFileSync(path.join(desktopRoot, 'src', 'main.ts'), 'utf8');
  const preloadSrc = fs.readFileSync(path.join(desktopRoot, 'src', 'preload.ts'), 'utf8');

  // Window close must quit cleanly instead of opening Mini Mode
  const closeIdx = mainSrc.indexOf("mainWindow.on('close'");
  assert.ok(closeIdx !== -1, 'mainWindow close handler must exist');
  const closeBlock = mainSrc.slice(closeIdx, closeIdx + 500);
  assert.equal(closeBlock.includes('enterMiniMode()'), false, 'mainWindow close must never force Mini Mode');
  assert.ok(closeBlock.includes('app.quit()'), 'mainWindow close must quit cleanly');

  // Dynamic Island explicit close & theme-sync IPC handlers must exist
  assert.ok(mainSrc.includes("ipcMain.on('companion:close'"), 'companion:close IPC handler must exist');
  assert.ok(preloadSrc.includes("ipcRenderer.send('companion:close')"), 'preload.ts must expose companion.close()');
  const themeIdx = mainSrc.indexOf("ipcMain.on('companion:set-theme'");
  assert.ok(themeIdx !== -1, 'companion:set-theme IPC handler must exist');
  assert.ok(
    mainSrc.slice(themeIdx, themeIdx + 200).includes('isTrustedRendererFrame(event)'),
    'companion:set-theme must enforce trusted frame origin'
  );
  assert.ok(preloadSrc.includes("ipcRenderer.send('companion:set-theme'"), 'preload.ts must expose companion.setTheme()');

  // Both Electron windows must keep sandbox: true and contextIsolation: true
  const sandboxMatches = mainSrc.match(/sandbox:\s*true/g) || [];
  assert.ok(sandboxMatches.length >= 2, 'Both mainWindow and companionWindow must keep sandbox: true');
  assert.ok(mainSrc.includes('isTrustedRendererFrame(event)'), 'IPC handlers must enforce trusted frame origin');

  // Single-instance guard and dynamic backend URL bridge must prevent port-8765 token mismatch
  assert.ok(mainSrc.includes('requestSingleInstanceLock()'), 'Electron must enforce single-instance lock');
  assert.ok(preloadSrc.includes("ipcRenderer.invoke('system:backend-url')"), 'preload.ts must expose getBackendUrl');
  const pmSrc = fs.readFileSync(path.join(desktopRoot, 'src', 'processManager.ts'), 'utf8');
  assert.ok(pmSrc.includes('findAvailablePort('), 'ProcessManager must fall back to free port if 8765 is occupied');
  assert.ok(pmSrc.includes("'X-NEXUS-Token': sessionToken"), 'ProcessManager must verify token before settling readiness');
});

test('Mini Mode closes mainWindow cleanly, guards mid-generation, uses standalone companion.html, and supports idle unload', () => {
  const mainSrc = fs.readFileSync(path.join(desktopRoot, 'src', 'main.ts'), 'utf8');
  const companionHtmlPath = path.join(desktopRoot, 'companion.html');
  assert.ok(fs.existsSync(companionHtmlPath), 'Standalone desktop/companion.html must exist');

  // enterMiniMode must check isGenerationBusy, close mainWindow, and schedule idle unload
  const miniIdx = mainSrc.indexOf('async function enterMiniMode()');
  assert.ok(miniIdx !== -1);
  const miniBlock = mainSrc.slice(miniIdx, miniIdx + 800);
  assert.ok(miniBlock.includes('isGenerationBusy'), 'Mini mode must refuse closing mid-generation');
  assert.ok(miniBlock.includes('mainWindow.close()'), 'Mini mode must close mainWindow instead of hiding it');
  assert.ok(miniBlock.includes('scheduleMiniIdleUnload()'), 'Mini mode must schedule idle model unload');

  assert.ok(mainSrc.includes('COMPANION_HTML_PATH'), 'companionWindow must load standalone companion.html');
  assert.ok(mainSrc.includes('/api/ai/unload-idle'), 'Idle timer must call /api/ai/unload-idle');
  assert.ok(mainSrc.includes("ipcMain.handle('system:process-memory'"), 'Process memory inspection IPC must exist');

  const compRendererSrc = fs.readFileSync(path.join(desktopRoot, 'companionRenderer.js'), 'utf8');
  const compHtmlSrc = fs.readFileSync(path.join(desktopRoot, 'companion.html'), 'utf8');
  assert.ok(compRendererSrc.includes("'dblclick'") && compRendererSrc.includes("'open_main'"), 'Double-clicking Mini Blob must open/focus NEXUS chat');
  assert.ok(compRendererSrc.includes('/api/ai/chat'), 'MINI BLOB must support conversational AI chat replies');
  assert.equal(compRendererSrc.includes('desktopCapturer'), false, 'Phase 1 companion must not capture screens');
  assert.ok(compRendererSrc.includes('voice_ptt_trigger'), 'MINI BLOB must handle Alt+V Push-to-Talk trigger');
  assert.equal(compRendererSrc.includes('video:'), false, 'MINI BLOB must never request camera video');
  assert.equal(compRendererSrc.includes('getDisplayMedia'), false, 'Phase 1 companion must not capture display');
  assert.ok(compRendererSrc.includes('DRAG_THRESHOLD_PX') && compRendererSrc.includes('startWinX + totalDx'), 'Drag must use threshold + absolute anchor position');
  assert.ok(compRendererSrc.includes('CLICK_DISAMBIGUATION_MS') && compRendererSrc.includes('visibilitychange'), 'Must disambiguate clicks and pause on hidden');
  assert.ok(compHtmlSrc.includes('orb-btn') && compHtmlSrc.includes('menu-card') && compHtmlSrc.includes('prefers-reduced-motion'), 'Dark glass companion HTML must keep orb, menu, and reduced-motion rules');
});

test('Phase 1 MINI BLOB clamps multi-monitor bounds, persists state, and preserves OFF shortcut & conflict safety', () => {
  assert.equal(DEFAULT_COMPANION_WIDTH, 336);
  assert.equal(DEFAULT_COMPANION_HEIGHT, 60);
  const mainSrc = fs.readFileSync(path.join(desktopRoot, 'src', 'main.ts'), 'utf8');
  assert.equal(mainSrc.includes('Math.max(272'), false, 'companion:resize must not hardcode 272px min width');
  const primary = { x: 0, y: 0, width: 1920, height: 1040 };
  const secondary = { x: 1920, y: 0, width: 1280, height: 720 };

  // Clamps out-of-range coordinates inside primary display
  const clampedLow = clampCompanionBounds({ x: -200, y: -50, width: 84, height: 84 }, [primary], primary);
  assert.deepEqual(clampedLow, { x: 0, y: 0, width: 84, height: 84 });

  const clampedHigh = clampCompanionBounds({ x: 5000, y: 4000, width: 84, height: 84 }, [primary], primary);
  assert.deepEqual(clampedHigh, { x: 1836, y: 956, width: 84, height: 84 });

  // Preserves valid coordinates on secondary monitor
  const onSecond = clampCompanionBounds({ x: 2200, y: 120, width: 84, height: 84 }, [primary, secondary], primary);
  assert.deepEqual(onSecond, { x: 2200, y: 120, width: 84, height: 84 });

  // Falls back cleanly inside primary workArea if secondary monitor is disconnected
  const afterDisconnect = clampCompanionBounds(onSecond, [primary], primary);
  assert.equal(afterDisconnect.x, 1836);
  assert.equal(afterDisconnect.y, 120);

  // Persisted state defaults to OFF and survives corrupt JSON + legacy v1 JSON safely
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nexus-blob-state-'));
  try {
    const store1 = new CompanionStateStore(tmpDir);
    assert.deepEqual(store1.getState(), {
      enabled: false,
      launchOnStartup: false,
      shortcut: FLOATING_COMPANION_SHORTCUT,
      x: null,
      y: null,
    });

    store1.setEnabled(true);
    store1.setPosition(340, 88);
    store1.setLaunchOnStartup(true);
    store1.setShortcut('Ctrl+Alt+M');
    const store2 = new CompanionStateStore(tmpDir);
    assert.deepEqual(store2.getState(), {
      enabled: true,
      launchOnStartup: true,
      shortcut: 'Ctrl+Alt+M',
      x: 340,
      y: 88,
    });

    // Legacy Batch 1/2 JSON without launchOnStartup or shortcut preserves enabled + position
    fs.writeFileSync(
      path.join(tmpDir, 'mini-blob-state.json'),
      JSON.stringify({ enabled: true, x: 412, y: 64 }),
      'utf8'
    );
    const storeLegacy = new CompanionStateStore(tmpDir);
    assert.deepEqual(storeLegacy.getState(), {
      enabled: true,
      launchOnStartup: false,
      shortcut: FLOATING_COMPANION_SHORTCUT,
      x: 412,
      y: 64,
    });

    fs.writeFileSync(path.join(tmpDir, 'mini-blob-state.json'), '{bad json', 'utf8');
    const storeCorrupt = new CompanionStateStore(tmpDir);
    assert.deepEqual(storeCorrupt.getState(), {
      enabled: false,
      launchOnStartup: false,
      shortcut: FLOATING_COMPANION_SHORTCUT,
      x: null,
      y: null,
    });
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }

  // Safe shortcut validation rejects bare keys, Win keys, and NEXUS-reserved hotkeys
  assert.deepEqual(validateCompanionShortcut('control+shift+b'), {
    valid: true,
    accelerator: 'Ctrl+Shift+B',
  });
  assert.equal(validateCompanionShortcut('M').valid, false);
  assert.equal(validateCompanionShortcut('Space').valid, false);
  assert.equal(validateCompanionShortcut('Win+M').valid, false);
  assert.equal(validateCompanionShortcut('Alt+Space').valid, false);
  assert.equal(validateCompanionShortcut('Alt+Shift+V').valid, false);

  // Shortcut controller: stays OFF until enabled, detects conflicts, and preserves working hotkeys
  const ctrl = new CompanionShortcutController(FLOATING_COMPANION_SHORTCUT);
  let registeredMap = new Set();
  const registerCalls = [];
  let rejectAccelerator = null;
  let throwOnAccelerator = null;
  const registrar = {
    isRegistered: (acc) => registeredMap.has(acc),
    register: (acc) => {
      registerCalls.push(acc);
      if (throwOnAccelerator === acc) {
        throw new Error(`OS rejected ${acc}`);
      }
      if (rejectAccelerator === acc) {
        return false;
      }
      registeredMap.add(acc);
      return true;
    },
    unregister: (acc) => {
      registeredMap.delete(acc);
    },
  };

  assert.equal(ctrl.sync(false, registrar, () => {}).shortcutRegistered, false);
  assert.equal(registeredMap.size, 0);

  // Conflict scenario on initial sync: another app holds Ctrl+Shift+M
  registeredMap.add(FLOATING_COMPANION_SHORTCUT);
  const conflictRes = ctrl.sync(true, registrar, () => {});
  assert.equal(conflictRes.shortcutRegistered, false);
  assert.equal(conflictRes.shortcutConflict, true);
  assert.ok(conflictRes.shortcutError);

  // Clean registration + no duplicate registrations when calling sync/setAccelerator for active shortcut
  registeredMap.delete(FLOATING_COMPANION_SHORTCUT);
  const okRes = ctrl.sync(true, registrar, () => {});
  assert.equal(okRes.shortcutRegistered, true);
  assert.equal(okRes.shortcutConflict, false);
  const regCountAfterInitial = registerCalls.length;
  const dupSync = ctrl.sync(true, registrar, () => {});
  const dupSet = ctrl.setAccelerator(FLOATING_COMPANION_SHORTCUT, true, registrar, () => {});
  assert.equal(dupSync.shortcutRegistered, true);
  assert.equal(dupSet.ok, true);
  assert.equal(registerCalls.length, regCountAfterInitial, 'Must not register active shortcut twice');

  // 1. Successful shortcut replacement unregisters old shortcut and switches to new one
  const switchedRes = ctrl.setAccelerator('Ctrl+Alt+M', true, registrar, () => {});
  assert.equal(switchedRes.ok, true);
  assert.equal(switchedRes.shortcut, 'Ctrl+Alt+M');
  assert.equal(switchedRes.shortcutRegistered, true);
  assert.equal(switchedRes.shortcutConflict, false);
  assert.equal(registeredMap.has(FLOATING_COMPANION_SHORTCUT), false);
  assert.equal(registeredMap.has('Ctrl+Alt+M'), true);

  // 2. Failed replacement (already taken, register() returns false, or throws) preserves previous Ctrl+Alt+M
  registeredMap.add('Ctrl+Alt+B');
  const failedConflict = ctrl.setAccelerator('Ctrl+Alt+B', true, registrar, () => {});
  assert.equal(failedConflict.ok, false);
  assert.ok(failedConflict.error);
  assert.equal(failedConflict.shortcut, 'Ctrl+Alt+M');
  assert.equal(failedConflict.shortcutRegistered, true);
  assert.equal(registeredMap.has('Ctrl+Alt+M'), true, 'Previous working shortcut must stay registered');
  registeredMap.delete('Ctrl+Alt+B');

  rejectAccelerator = 'Alt+Shift+M';
  const failedFalse = ctrl.setAccelerator('Alt+Shift+M', true, registrar, () => {});
  assert.equal(failedFalse.ok, false);
  assert.ok(failedFalse.error);
  assert.equal(failedFalse.shortcut, 'Ctrl+Alt+M');
  assert.equal(registeredMap.has('Ctrl+Alt+M'), true);
  rejectAccelerator = null;

  throwOnAccelerator = 'Ctrl+Shift+B';
  const failedThrow = ctrl.setAccelerator('Ctrl+Shift+B', true, registrar, () => {});
  assert.equal(failedThrow.ok, false);
  assert.ok(failedThrow.error && failedThrow.error.includes('OS rejected'));
  assert.equal(failedThrow.shortcut, 'Ctrl+Alt+M');
  assert.equal(registeredMap.has('Ctrl+Alt+M'), true);
  throwOnAccelerator = null;

  // 3. Invalid shortcut (reserved or bare key) preserves previous Ctrl+Alt+M
  const invalidReserved = ctrl.setAccelerator('Alt+Space', true, registrar, () => {});
  assert.equal(invalidReserved.ok, false);
  assert.ok(invalidReserved.error);
  assert.equal(invalidReserved.shortcut, 'Ctrl+Alt+M');
  assert.equal(registeredMap.has('Ctrl+Alt+M'), true);

  const invalidBare = ctrl.setAccelerator('M', true, registrar, () => {});
  assert.equal(invalidBare.ok, false);
  assert.equal(invalidBare.shortcut, 'Ctrl+Alt+M');
  assert.equal(registeredMap.has('Ctrl+Alt+M'), true);

  // Unregister on disable, then:
  const offRes = ctrl.sync(false, registrar, () => {});
  assert.equal(offRes.shortcutRegistered, false);
  assert.equal(registeredMap.has('Ctrl+Alt+M'), false);

  // 4. Disabled companion saves new shortcut preference without registering a global shortcut
  const regCountBeforeDisabled = registerCalls.length;
  const disabledSet = ctrl.setAccelerator('Alt+Shift+M', false, registrar, () => {});
  assert.equal(disabledSet.ok, true);
  assert.equal(disabledSet.shortcut, 'Alt+Shift+M');
  assert.equal(disabledSet.shortcutRegistered, false);
  assert.equal(registeredMap.size, 0);
  assert.equal(registerCalls.length, regCountBeforeDisabled);

  // Also confirm main.ts only calls store.setShortcut after result.ok
  const mainSrcForShortcut = fs.readFileSync(path.join(desktopRoot, 'src', 'main.ts'), 'utf8');
  const scFnIdx = mainSrcForShortcut.indexOf('function setFloatingCompanionShortcut');
  const scFnEnd = mainSrcForShortcut.indexOf('function clearMiniIdleTimer', scFnIdx);
  const scFnBlock = mainSrcForShortcut.slice(scFnIdx, scFnEnd > scFnIdx ? scFnEnd : scFnIdx + 1400);
  const okCheckIdx = scFnBlock.indexOf('if (!result.ok)');
  const storeSetIdx = scFnBlock.indexOf('store.setShortcut(');
  assert.ok(okCheckIdx !== -1 && storeSetIdx > okCheckIdx, 'main.ts must persist shortcut only after registration succeeds');
});

test('Batch 4+5 captureManager enforces native quality, DPI-safe cropping, peekConfirmed retry retention, and trusted IPC', async () => {
  const caps = getPhase1VisionCapabilities();
  assert.equal(caps.phase, 3);
  assert.equal(caps.screenCaptureSupported, true);
  assert.equal(caps.continuousCaptureAllowed, false);
  assert.equal(caps.permanentStorageByDefault, false);
  assert.equal(caps.cameraSupported, false);
  assert.equal(caps.ollamaCallsAllowed, true);
  assert.equal(caps.modelLoadingAllowed, true);
  assert.equal(caps.explicitConsentRequired, true);

  // Dynamic thumbnail hint across multi-monitor high-DPI displays without hardcoded laptop ceiling
  const hint4k = computeCaptureThumbnailHint([
    { size: { width: 1536, height: 864 }, scaleFactor: 1.25 },
    { size: { width: 3840, height: 2160 }, scaleFactor: 1.0 },
  ]);
  assert.deepEqual(hint4k, { width: 3840, height: 2160 });

  // Normalized region & authoritative NativeImage.getSize() DPI-safe cropping
  const norm = normalizeRegionRect({ displayId: '2528732444', rx: 0.25, ry: 0.5, rw: 0.5, rh: 0.25 });
  assert.equal(norm.ok, true);
  if (norm.ok) {
    const crop = computePhysicalCropRect(norm.rect, { width: 2560, height: 1440 });
    assert.deepEqual(crop, { ok: true, rect: { x: 640, y: 720, width: 1280, height: 360 } });
  }
  const tinyNorm = normalizeRegionRect({ displayId: '1', rx: 0.1, ry: 0.1, rw: 0.001, rh: 0.001 });
  assert.equal(tinyNorm.ok, true);
  if (tinyNorm.ok) {
    assert.equal(computePhysicalCropRect(tinyNorm.rect, { width: 1920, height: 1080 }).ok, false);
  }

  // Native preservation by default + configurable maxStagingBytes enforcement
  const makeMockImage = (w, h, bytesPerPixelFactor = 4) => ({
    isEmpty: () => w <= 0 || h <= 0,
    getSize: () => ({ width: w, height: h }),
    resize: ({ width, height }) => makeMockImage(width || w, height || h, bytesPerPixelFactor),
    toPNG: () => Buffer.alloc(Math.max(64, Math.round(w * h * bytesPerPixelFactor)), 0xab),
  });

  const nativeEncoded = encodeWithinStagingPolicy(makeMockImage(3840, 2160, 0.2), DEFAULT_CAPTURE_POLICY);
  assert.equal(nativeEncoded.width, 3840);
  assert.equal(nativeEncoded.height, 2160);
  assert.ok(nativeEncoded.previewDataUrl.startsWith('data:image/png;base64,'));

  // Configurable maxStagingBytes triggers proportional resize instead of unlimited RAM
  const strictPolicy = normalizeCapturePolicy(DEFAULT_CAPTURE_POLICY, { maxStagingBytes: 120 * 1024 });
  const constrained = encodeWithinStagingPolicy(makeMockImage(3840, 2160, 1.0), strictPolicy);
  assert.ok(constrained.width < 3840);
  assert.ok(constrained.buffer.length <= strictPolicy.maxStagingBytes);

  // Incompressible buffer exceeding maxStagingBytes rejects cleanly rather than overflowing RAM
  const incompressibleImg = {
    isEmpty: () => false,
    getSize: () => ({ width: 512, height: 512 }),
    resize: () => incompressibleImg,
    toPNG: () => Buffer.alloc(64 * 1024, 0xcd),
  };
  assert.throws(
    () => encodeWithinStagingPolicy(incompressibleImg, { maxStagingBytes: 16 * 1024 }),
    /staging limit/i
  );

  // CaptureStagingStore: single-slot replacement zeroes previous buffer; discard zeroes immediately; unconfirmed blocked
  const staging = new CaptureStagingStore({ stagingTtlMs: null });
  const firstBuf = Buffer.from([1, 2, 3, 4, 5, 6, 7, 8]);
  const staged1 = staging.stage({
    mode: 'region',
    sourceLabel: 'Primary Region',
    buffer: firstBuf,
    width: 100,
    height: 50,
    scaleFactor: 1.25,
    previewDataUrl: 'data:image/png;base64,AA==',
  });
  assert.equal(staged1.confirmed, false);
  assert.equal(staging.consumeConfirmed(staged1.captureId), null, 'Unconfirmed capture must not be consumed');

  const secondBuf = Buffer.from([9, 10, 11, 12]);
  const staged2 = staging.stage({
    mode: 'display',
    sourceLabel: 'Display 2',
    buffer: secondBuf,
    width: 200,
    height: 100,
    scaleFactor: 1.0,
    previewDataUrl: 'data:image/png;base64,AA==',
  });
  assert.equal(firstBuf.every((b) => b === 0), true, 'Overwritten buffer must be zeroed in RAM');

  const confirmed = staging.confirm(staged2.captureId);
  assert.equal(confirmed.ok, true);
  const peeked = staging.peekConfirmed(staged2.captureId);
  assert.ok(peeked && peeked.buffer.length === 4, 'peekConfirmed must return copy without discarding capture');
  assert.ok(staging.getMeta(), 'Confirmed capture stays staged across retryable failure until explicit discard');
  assert.equal(staging.discard(staged2.captureId), true);
  assert.equal(secondBuf.every((b) => b === 0), true, 'Discarded buffer must be zeroed in RAM');
  assert.equal(staging.getMeta(), null);

  // Batch 6A: retention modes ('single_turn', 'session_until_cleared', 'ttl_5m') + stale metadata
  const singleBuf = Buffer.from([10, 20, 30, 40]);
  const sSingle = staging.stage({
    mode: 'display',
    sourceLabel: 'Primary',
    buffer: singleBuf,
    width: 100,
    height: 100,
    scaleFactor: 1.0,
    previewDataUrl: 'data:image/png;base64,AA==',
    retentionMode: 'single_turn',
  });
  staging.confirm(sSingle.captureId);
  assert.ok(staging.peekConfirmed(sSingle.captureId), 'single_turn preserves capture prior to completion');
  const finSingle = staging.completeSuccessfulAsk(sSingle.captureId);
  assert.equal(finSingle.retained, false);
  assert.equal(singleBuf.every((b) => b === 0), true, 'single_turn zeroes buffer after completed ask');
  assert.equal(staging.getMeta(), null);

  const sessionBuf = Buffer.from([11, 22, 33, 44]);
  const sSession = staging.stage({
    mode: 'window',
    sourceLabel: 'VS Code',
    buffer: sessionBuf,
    width: 800,
    height: 600,
    scaleFactor: 1.25,
    previewDataUrl: 'data:image/png;base64,AA==',
  });
  const confSession = staging.confirm(sSession.captureId, 'session_until_cleared');
  assert.equal(confSession.ok, true);
  assert.equal(confSession.retentionMode, 'session_until_cleared');
  assert.equal(confSession.expiresAt, null);
  const fin1 = staging.completeSuccessfulAsk(sSession.captureId);
  assert.equal(fin1.retained, true, 'session_until_cleared retains capture after answer 1');
  assert.equal(fin1.meta.turnCount, 1);
  const fin2 = staging.completeSuccessfulAsk(sSession.captureId);
  assert.equal(fin2.retained, true, 'session_until_cleared retains capture across follow-up answers');
  assert.equal(fin2.meta.turnCount, 2);
  const staleCheckFresh = staging.getStaleInfo(sSession.createdAt + 10_000);
  assert.equal(staleCheckFresh.stale, false);
  const staleCheckOld = staging.getStaleInfo(sSession.createdAt + 200_000);
  assert.equal(staleCheckOld.stale, true);
  assert.ok(staleCheckOld.warningText && staleCheckOld.warningText.includes('consider retaking', '') || staleCheckOld.warningText.toLowerCase().includes('retaking'));
  assert.equal(staging.discard(sSession.captureId), true);
  assert.equal(sessionBuf.every((b) => b === 0), true, 'Explicit discard zeroes session_until_cleared buffer');

  const ttlStaging = new CaptureStagingStore({ stagingTtlMs: 5000, staleThresholdMs: 5000 });
  const ttlBuf = Buffer.from([55, 66, 77, 88]);
  const sTtl = ttlStaging.stage({
    mode: 'region',
    sourceLabel: 'Region',
    buffer: ttlBuf,
    width: 200,
    height: 150,
    scaleFactor: 1.0,
    previewDataUrl: 'data:image/png;base64,AA==',
    retentionMode: 'ttl_5m',
  });
  ttlStaging.confirm(sTtl.captureId, 'ttl_5m');
  const finTtl = ttlStaging.completeSuccessfulAsk(sTtl.captureId);
  assert.equal(finTtl.retained, true);
  assert.ok(finTtl.meta.expiresAt !== null, 'ttl_5m sets expiration timestamp');
  ttlStaging.clear();
  assert.equal(ttlBuf.every((b) => b === 0), true);

  // Batch 6B: capture-generation identity prevents stale completion/discard/confirm from clearing newer captures
  const genStaging = new CaptureStagingStore({ stagingTtlMs: null });
  const genBuf1 = Buffer.from([1, 2, 3]);
  const g1 = genStaging.stage({
    mode: 'display',
    sourceLabel: 'First',
    buffer: genBuf1,
    width: 100,
    height: 100,
    scaleFactor: 1.0,
    previewDataUrl: 'data:image/png;base64,AA==',
    retentionMode: 'single_turn',
  });
  genStaging.confirm(g1.captureId, 'single_turn', g1.generationSeq);

  // User clicks Retake -> stages generation 2 before late ask from generation 1 completes
  const genBuf2 = Buffer.from([4, 5, 6]);
  const g2 = genStaging.stage({
    mode: 'window',
    sourceLabel: 'Second Retake',
    buffer: genBuf2,
    width: 200,
    height: 150,
    scaleFactor: 1.0,
    previewDataUrl: 'data:image/png;base64,AA==',
    retentionMode: 'session_until_cleared',
  });
  assert.ok(g2.generationSeq > g1.generationSeq, 'generationSeq must advance monotonically on retake');
  genStaging.confirm(g2.captureId, 'session_until_cleared', g2.generationSeq);

  const staleComplete = genStaging.completeSuccessfulAsk(g1.captureId, g1.generationSeq);
  assert.equal(staleComplete.staleMismatch, true, 'Stale captureId+generationSeq must report mismatch');
  assert.equal(genStaging.getMeta()?.captureId, g2.captureId, 'Stale completion must never clear newer capture');
  assert.equal(genStaging.discard(g2.captureId, g1.generationSeq), false, 'Wrong generationSeq discard must be rejected');
  assert.equal(genStaging.setRetentionMode(g2.captureId, 'single_turn', g1.generationSeq).ok, false, 'Wrong generationSeq setRetentionMode must fail');
  assert.equal(genStaging.getMeta()?.retentionMode, 'session_until_cleared');
  assert.equal(genStaging.discard(g2.captureId, g2.generationSeq), true, 'Matching generationSeq discard succeeds cleanly');
  assert.equal(genBuf2.every((b) => b === 0), true);

  // Security & trusted IPC enforcement checks
  const mainSrc = fs.readFileSync(path.join(desktopRoot, 'src', 'main.ts'), 'utf8');
  const preloadSrc = fs.readFileSync(path.join(desktopRoot, 'src', 'preload.ts'), 'utf8');
  const captureMgrSrc = fs.readFileSync(path.join(desktopRoot, 'src', 'captureManager.ts'), 'utf8');

  assert.equal(preloadSrc.includes('desktopCapturer'), false, 'Preload must never expose desktopCapturer');
  assert.equal(captureMgrSrc.includes('/api/ai'), false, 'Batch 4 captureManager must make zero AI calls');
  assert.equal(captureMgrSrc.includes('ollama'), false, 'Batch 4 captureManager must make zero Ollama calls');
  assert.equal(mainSrc.includes('setLoginItemSettings'), false, 'Windows OS login startup must remain disabled');
  assert.ok(
    mainSrc.includes('initialCompanionState.enabled && initialCompanionState.launchOnStartup'),
    'Floating MINI BLOB startup launch must require explicit enabled && launchOnStartup'
  );
  assert.ok(preloadSrc.includes('captureStartRegion') && preloadSrc.includes('captureDiscard'));
  assert.ok(preloadSrc.includes('visionStream') && preloadSrc.includes('onVisionStreamEvent'));
  assert.ok(preloadSrc.includes('captureSetRetention') && preloadSrc.includes('captureGetMeta'));
  assert.ok(preloadSrc.includes('sendContextToChat'));
  assert.ok(fs.existsSync(path.join(desktopRoot, 'regionSelector.html')));
  assert.ok(fs.existsSync(path.join(desktopRoot, 'regionSelector.js')));

  for (const ch of [
    'companion:get-state',
    'companion:set-enabled',
    'companion:toggle-floating',
    'companion:show-floating',
    'companion:hide-floating',
    'companion:move',
    'companion:set-launch-on-startup',
    'companion:set-shortcut',
    'companion:vision-status',
    'companion:vision-request-status',
    'companion:vision-models',
    'companion:vision-ask',
    'companion:vision-stream',
    'companion:vision-cancel',
    'companion:send-context-to-chat',
    'companion:capture-sources',
    'companion:capture-execute',
    'companion:capture-start-region',
    'companion:capture-confirm',
    'companion:capture-set-retention',
    'companion:capture-get-meta',
    'companion:capture-discard',
  ]) {
    const idx = mainSrc.indexOf(ch);
    assert.ok(idx !== -1, `IPC handler ${ch} must exist`);
    assert.ok(
      mainSrc.slice(idx, idx + 260).includes('isTrustedRendererFrame(event)'),
      `IPC handler ${ch} must enforce isTrustedRendererFrame(event)`
    );
  }

  // Ensure every ipcMain.handle(...) channel name is unique (no startup duplicate throws)
  const handleChannels = Array.from(mainSrc.matchAll(/ipcMain\.handle\(\s*['"]([^'"]+)['"]/g)).map((m) => m[1]);
  assert.equal(
    new Set(handleChannels).size,
    handleChannels.length,
    `Duplicate ipcMain.handle channel detected: ${handleChannels.join(', ')}`
  );

  for (const ch of ['region-select:submit', 'region-select:cancel']) {
    const idx = mainSrc.indexOf(ch);
    assert.ok(idx !== -1, `Region IPC handler ${ch} must exist`);
    assert.ok(
      mainSrc.slice(idx, idx + 260).includes('isTrustedRegionSelectorFrame(event)'),
      `Region IPC handler ${ch} must enforce isTrustedRegionSelectorFrame(event)`
    );
  }
});
