(() => {
  const api = window.nexusAPI;
  const shell = document.getElementById('shell');
  const orbBtn = document.getElementById('orbBtn');
  const miniOrbBtn = document.getElementById('miniOrbBtn');
  const menuHeader = document.getElementById('menuHeader');
  const eyesWrap = document.getElementById('eyesWrap');
  const miniEyesWrap = document.getElementById('miniEyesWrap');
  const statusTitle = document.getElementById('statusTitle');
  const statusSub = document.getElementById('statusSub');
  const collapseBtn = document.getElementById('collapseBtn');
  const openMainBtn = document.getElementById('openMainBtn');
  const snapBtn = document.getElementById('snapBtn');
  const snapLabel = document.getElementById('snapLabel');
  const quickSeeBtn = document.getElementById('quickSeeBtn');
  const quickSeeBadge = document.getElementById('quickSeeBadge');
  const visionBtn = document.getElementById('visionBtn');
  const visionBadge = document.getElementById('visionBadge');
  const hideBtn = document.getElementById('hideBtn');
  const quickCmdInput = document.getElementById('quickCmdInput');
  const quickCmdBtn = document.getElementById('quickCmdBtn');

  const menuView = document.getElementById('menuView');
  const pickerView = document.getElementById('pickerView');
  const previewView = document.getElementById('previewView');
  const captureNotice = document.getElementById('captureNotice');
  const pickerBackBtn = document.getElementById('pickerBackBtn');
  const captureRegionBtn = document.getElementById('captureRegionBtn');
  const sourceList = document.getElementById('sourceList');
  const previewBackBtn = document.getElementById('previewBackBtn');
  const visionOptionsBtn = document.getElementById('visionOptionsBtn');
  const visionOptionsPanel = document.getElementById('visionOptionsPanel');
  const previewImg = document.getElementById('previewImg');
  const previewMeta = document.getElementById('previewMeta');
  const previewStorageNote = document.getElementById('previewStorageNote');
  const previewStaleBanner = document.getElementById('previewStaleBanner');
  const visionRetentionSelect = document.getElementById('visionRetentionSelect');
  const confirmCaptureBtn = document.getElementById('confirmCaptureBtn');
  const retakeCaptureBtn = document.getElementById('retakeCaptureBtn');
  const discardCaptureBtn = document.getElementById('discardCaptureBtn');
  const visionAskBox = document.getElementById('visionAskBox');
  const visionModelSelect = document.getElementById('visionModelSelect');
  const visionPromptInput = document.getElementById('visionPromptInput');
  const askVisionBtn = document.getElementById('askVisionBtn');
  const visionPendingActions = document.getElementById('visionPendingActions');
  const visionCheckStatusBtn = document.getElementById('visionCheckStatusBtn');
  const visionCancelBtn = document.getElementById('visionCancelBtn');
  const visionAnswerCard = document.getElementById('visionAnswerCard');
  const visionAnswerMeta = document.getElementById('visionAnswerMeta');
  const visionAnswerText = document.getElementById('visionAnswerText');
  const visionSendToChatBtn = document.getElementById('visionSendToChatBtn');
  const visionFollowupBtn = document.getElementById('visionFollowupBtn');
  const visionClearContextBtn = document.getElementById('visionClearContextBtn');
  const visionDoneBtn = document.getElementById('visionDoneBtn');

  const COLLAPSED_SIZE = { width: 84, height: 84 };
  const VIEW_SIZES = {
    menu: { width: 256, height: 306 },
    picker: { width: 284, height: 326 },
    preview: { width: 324, height: 422 },
  };

  function syncPreviewWindowHeight() {
    if (!expanded || activeView !== 'preview') return;
    let h = 422;
    if (captureNotice?.classList.contains('visible')) h += 46;
    if (visionOptionsPanel?.classList.contains('open')) h += 88;
    if (visionPendingActions && visionPendingActions.style.display !== 'none') h += 38;
    if (visionAnswerCard?.classList.contains('visible')) h += 116;
    api?.companion?.setExpanded?.({
      expanded: true,
      width: VIEW_SIZES.preview.width,
      height: Math.min(640, h),
    });
  }
  const DRAG_THRESHOLD_PX = 6;
  const CLICK_DISAMBIGUATION_MS = 220;

  let expanded = false;
  let activeView = 'menu';
  let currentCapture = null;
  let visionTurnHistory = [];
  let lastVisionPromptText = '';
  let activeVisionRequestId = null;
  let lastVisionPromptHash = null;
  let isAskingVision = false;
  let isCapturing = false;
  let clickTimer = null;
  let blinkTimer = null;
  let blinkEndTimer = null;
  let suppressClickUntil = 0;
  let cornerIndex = 0;

  const isHidden = () => document.visibilityState === 'hidden';

  const setEyeBlink = (blinking) => {
    for (const el of document.querySelectorAll('.eye')) {
      el.classList.toggle('blink', blinking);
    }
  };

  const setEyeGaze = (gx, gy) => {
    const t = `translate(${gx}px, ${gy}px)`;
    if (eyesWrap) eyesWrap.style.transform = t;
    if (miniEyesWrap) miniEyesWrap.style.transform = t;
  };

  const stopBlinkLoop = () => {
    if (blinkTimer) {
      clearTimeout(blinkTimer);
      blinkTimer = null;
    }
    if (blinkEndTimer) {
      clearTimeout(blinkEndTimer);
      blinkEndTimer = null;
    }
    setEyeBlink(false);
  };

  const scheduleBlink = () => {
    stopBlinkLoop();
    if (isHidden()) return;
    const delay = 3200 + Math.random() * 3400;
    blinkTimer = setTimeout(() => {
      if (isHidden()) return;
      setEyeBlink(true);
      blinkEndTimer = setTimeout(() => {
        setEyeBlink(false);
        scheduleBlink();
      }, 125);
    }, delay);
  };

  const syncVisibility = () => {
    const hidden = isHidden();
    document.documentElement.classList.toggle('window-hidden', hidden);
    if (hidden) {
      stopBlinkLoop();
      setEyeGaze(0, 0);
    } else {
      scheduleBlink();
    }
  };

  syncVisibility();
  document.addEventListener('visibilitychange', syncVisibility);

  function showNotice(text, tone = 'error') {
    if (!captureNotice) return;
    if (!text) {
      captureNotice.textContent = '';
      captureNotice.className = 'notice-banner';
      syncPreviewWindowHeight();
      return;
    }
    captureNotice.textContent = text;
    captureNotice.className = `notice-banner visible ${tone === 'ok' ? 'ok' : ''}`;
    syncPreviewWindowHeight();
  }

  function applyCompanionTheme(theme) {
    if (theme !== 'light' && theme !== 'dark') return;
    document.documentElement.classList.toggle('dark', theme === 'dark');
  }

  function setCapturingIndicator(capturing) {
    isCapturing = Boolean(capturing);
    orbBtn?.classList.toggle('thinking', isCapturing);
    miniOrbBtn?.classList.toggle('thinking', isCapturing);
    if (statusSub) {
      statusSub.textContent = isCapturing ? 'Capturing screen…' : 'Spatial Glass Companion';
    }
  }

  function setView(viewName) {
    activeView = viewName;
    menuView?.classList.toggle('active', viewName === 'menu');
    pickerView?.classList.toggle('active', viewName === 'picker');
    previewView?.classList.toggle('active', viewName === 'preview');
    if (expanded) {
      const size = VIEW_SIZES[viewName] || VIEW_SIZES.menu;
      api?.companion?.setExpanded?.({
        expanded: true,
        width: size.width,
        height: size.height,
      });
    }
  }

  function clearPreviewImageElement() {
    if (previewImg) {
      previewImg.removeAttribute('src');
    }
  }

  function setExpanded(nextExpanded, nextView) {
    expanded = Boolean(nextExpanded);
    if (!expanded) {
      showNotice('');
      if (!currentCapture?.confirmed && previewImg) {
        clearPreviewImageElement();
      }
    }
    if (shell) {
      shell.classList.toggle('expanded', expanded);
    }
    if (orbBtn) {
      orbBtn.classList.toggle('curious', expanded);
    }
    if (expanded && nextView) {
      setView(nextView);
      return;
    }
    if (!expanded) {
      api?.companion?.setExpanded?.({
        expanded: false,
        width: COLLAPSED_SIZE.width,
        height: COLLAPSED_SIZE.height,
      });
      return;
    }
    const targetView = currentCapture ? activeView : 'menu';
    setView(targetView);
  }

  function updateStaleBannerFromMeta(meta) {
    if (!previewStaleBanner) return;
    if (meta?.stale && meta?.warningText) {
      previewStaleBanner.textContent = String(meta.warningText);
      previewStaleBanner.classList.add('visible');
    } else {
      previewStaleBanner.textContent = '';
      previewStaleBanner.classList.remove('visible');
    }
  }

  async function refreshCaptureMeta() {
    if (!currentCapture?.captureId || !api?.companion?.captureGetMeta) return;
    try {
      const res = await api.companion.captureGetMeta();
      const meta = res?.meta;
      if (!meta || meta.captureId !== currentCapture.captureId) {
        updateStaleBannerFromMeta(null);
        return;
      }
      currentCapture = {
        ...currentCapture,
        retentionMode: meta.retentionMode || currentCapture.retentionMode,
        expiresAt: meta.expiresAt ?? currentCapture.expiresAt,
      };
      if (visionRetentionSelect && meta.retentionMode) {
        visionRetentionSelect.value = meta.retentionMode;
      }
      updateStaleBannerFromMeta(meta);
    } catch {
      // Ignore metadata refresh failure
    }
  }

  function renderCapturePreview(capture, { preserveAnswer = false } = {}) {
    if (!currentCapture || currentCapture.captureId !== capture.captureId || currentCapture.generationSeq !== capture.generationSeq) {
      visionTurnHistory = [];
    }
    currentCapture = capture;
    if (previewImg) {
      previewImg.src = capture.previewDataUrl;
    }
    if (previewMeta) {
      const kb = Math.max(1, Math.round((capture.byteLength || 0) / 1024));
      previewMeta.textContent = `${capture.sourceLabel} · ${capture.width}×${capture.height} (${Math.round(
        (capture.scaleFactor || 1) * 100
      )}%) · ${kb} KB`;
    }
    const rMode = capture.retentionMode || visionRetentionSelect?.value || 'single_turn';
    if (visionRetentionSelect) {
      visionRetentionSelect.value = rMode;
    }
    if (previewStorageNote) {
      if (capture.confirmed) {
        previewStorageNote.textContent =
          rMode === 'single_turn'
            ? 'Confirmed in local RAM · Cleared automatically after 1 answer.'
            : rMode === 'session_until_cleared'
              ? 'Confirmed in local RAM · Held for follow-ups until you clear it.'
              : 'Confirmed in local RAM · Held for follow-ups (5-minute auto-clear).';
      } else {
        previewStorageNote.textContent =
          capture.storageNote || 'Stored in RAM only · Not saved to disk · Explicit Ask required.';
      }
    }
    if (confirmCaptureBtn) {
      confirmCaptureBtn.textContent = capture.confirmed ? 'Confirmed' : 'Confirm';
      confirmCaptureBtn.classList.toggle('confirmed', Boolean(capture.confirmed));
      confirmCaptureBtn.disabled = Boolean(capture.confirmed);
    }
    if (visionAskBox) {
      visionAskBox.classList.toggle('visible', Boolean(capture.confirmed));
    }
    if (visionAnswerCard && !preserveAnswer) {
      visionAnswerCard.classList.remove('visible');
    }
    if (visionClearContextBtn) {
      visionClearContextBtn.style.display = capture.confirmed && rMode !== 'single_turn' ? 'block' : 'none';
    }
    if (capture.confirmed) {
      void refreshVisionModelOptions();
    }
    void refreshCaptureMeta();
    setExpanded(true, 'preview');
  }

  async function refreshVisionModelOptions() {
    if (!visionModelSelect || !api?.companion?.visionListModels) return;
    try {
      const res = await api.companion.visionListModels();
      const prev = visionModelSelect.value;
      visionModelSelect.innerHTML = '<option value="">Auto-select compatible vision model</option>';
      for (const m of res?.models || []) {
        const opt = document.createElement('option');
        opt.value = m.name;
        const lang = m.language_support && m.language_support !== 'Multilingual' ? ` · ${m.language_support}` : '';
        opt.textContent = `${m.display_name || m.name} (${m.size_gb ?? '?'} GB${lang})`;
        visionModelSelect.appendChild(opt);
      }
      if (prev) visionModelSelect.value = prev;
    } catch {
      // Keep default auto-select option
    }
  }

  function applyCompletedVisionResponse(res, promptForHistory) {
    if (res?.captureId && currentCapture && res.captureId !== currentCapture.captureId) {
      return;
    }
    if (typeof res?.captureGenerationSeq === 'number' && currentCapture && typeof currentCapture.generationSeq === 'number' && res.captureGenerationSeq !== currentCapture.generationSeq) {
      return;
    }
    if (visionAnswerMeta) {
      const modelLabel = res.display_name || res.model || 'Local Vision Model';
      visionAnswerMeta.textContent = `${modelLabel} · ${res.normalized_dimensions || ''}`.trim();
    }
    if (visionAnswerText && String(res?.reply || '').trim()) {
      visionAnswerText.textContent = String(res.reply);
    }
    visionAnswerCard?.classList.add('visible');
    if (visionPendingActions) visionPendingActions.style.display = 'none';
    syncPreviewWindowHeight();

    const usedPrompt = (promptForHistory || lastVisionPromptText || '').trim();
    if (usedPrompt && String(res?.reply || '').trim()) {
      visionTurnHistory = [
        ...visionTurnHistory.slice(-10),
        { role: 'user', content: usedPrompt },
        { role: 'assistant', content: String(res.reply).trim() },
      ];
    }

    activeVisionRequestId = null;
    lastVisionPromptHash = null;

    if (res?.captureRetained && currentCapture) {
      currentCapture = {
        ...currentCapture,
        retentionMode: res.retentionMode || currentCapture.retentionMode,
        expiresAt: res.captureMeta?.expiresAt ?? currentCapture.expiresAt,
      };
      if (visionPromptInput) visionPromptInput.value = '';
      renderCapturePreview(currentCapture, { preserveAnswer: true });
      showNotice('Answer ready · Capture retained in RAM for follow-up questions.', 'ok');
    } else {
      if (visionAskBox) visionAskBox.classList.remove('visible');
      if (visionClearContextBtn) visionClearContextBtn.style.display = 'none';
      currentCapture = null;
      visionTurnHistory = [];
      clearPreviewImageElement();
      updateStaleBannerFromMeta(null);
      showNotice('Local vision answer complete; capture cleared from RAM.', 'ok');
    }
  }

  async function submitVisionAsk() {
    if (isAskingVision || !currentCapture?.confirmed) return;
    const streamFn = api?.companion?.visionStream;
    const fallbackFn = api?.companion?.visionAsk;
    if (!streamFn && !fallbackFn) return;

    const prompt = (visionPromptInput?.value || '').trim();
    if (!prompt) {
      showNotice('Enter a question about the confirmed screen capture.');
      return;
    }
    const targetCaptureId = currentCapture.captureId;
    const targetGenSeq = currentCapture.generationSeq;
    await refreshCaptureMeta();
    const modelName = visionModelSelect?.value || '';
    const retentionMode = visionRetentionSelect?.value || currentCapture?.retentionMode || 'single_turn';
    const attemptKey = `${targetCaptureId}|${targetGenSeq ?? ''}|${modelName}|${prompt}`;
    // Reuse same requestId ONLY for retryable failures of the exact same prompt/model/capture
    if (!activeVisionRequestId || lastVisionPromptHash !== attemptKey) {
      activeVisionRequestId =
        typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
          ? crypto.randomUUID()
          : `vis-${Date.now()}-${Math.random().toString(16).slice(2)}`;
      lastVisionPromptHash = attemptKey;
    }
    lastVisionPromptText = prompt;

    isAskingVision = true;
    showNotice('');
    if (askVisionBtn) askVisionBtn.disabled = true;
    if (visionPendingActions) visionPendingActions.style.display = 'flex';
    if (visionAnswerText) visionAnswerText.textContent = '';
    if (visionAnswerMeta) visionAnswerMeta.textContent = 'Streaming local vision analysis…';
    orbBtn?.classList.add('thinking');
    miniOrbBtn?.classList.add('thinking');
    if (statusSub) statusSub.textContent = 'Streaming local vision…';

    try {
      const payload = {
        captureId: targetCaptureId,
        prompt,
        requestId: activeVisionRequestId,
        modelName: modelName || undefined,
        retentionMode,
        history: visionTurnHistory,
      };
      const res = streamFn ? await streamFn(payload) : await fallbackFn(payload);
      if (!currentCapture || currentCapture.captureId !== targetCaptureId || (typeof targetGenSeq === 'number' && currentCapture.generationSeq !== targetGenSeq)) {
        return;
      }
      if (res?.ok && String(res?.reply || '').trim()) {
        applyCompletedVisionResponse(res, prompt);
        return;
      }

      if (res?.uncertain) {
        showNotice(
          res.error || 'Upstream state uncertain. Click Check Status before retrying.',
          'error'
        );
      } else {
        if (visionPendingActions) visionPendingActions.style.display = 'none';
        if (!String(visionAnswerText?.textContent || '').trim()) {
          visionAnswerCard?.classList.remove('visible');
          if (visionAnswerMeta) visionAnswerMeta.textContent = 'Local Vision Answer';
        }
        const rawErr = String(res?.error || '');
        const friendlyErr = rawErr.toLowerCase().includes('embedded')
          ? 'Screen vision needs Ollama. Start Ollama or switch the AI engine to Ollama in Settings.'
          : rawErr || 'Vision query failed; your confirmed capture was kept for retry.';
        showNotice(friendlyErr, 'error');
        if (!res?.retryable) {
          activeVisionRequestId = null;
          lastVisionPromptHash = null;
        }
      }
    } catch (err) {
      if (visionPendingActions) visionPendingActions.style.display = 'none';
      if (!String(visionAnswerText?.textContent || '').trim()) {
        visionAnswerCard?.classList.remove('visible');
        if (visionAnswerMeta) visionAnswerMeta.textContent = 'Local Vision Answer';
      }
      showNotice(err instanceof Error ? err.message : 'Vision request error.');
    } finally {
      isAskingVision = false;
      if (askVisionBtn) askVisionBtn.disabled = false;
      orbBtn?.classList.remove('thinking');
      miniOrbBtn?.classList.remove('thinking');
      if (statusSub && !isCapturing) statusSub.textContent = 'Spatial Glass Companion';
    }
  }

  async function discardCurrentCapture() {
    const id = currentCapture?.captureId;
    currentCapture = null;
    visionTurnHistory = [];
    lastVisionPromptText = '';
    activeVisionRequestId = null;
    lastVisionPromptHash = null;
    if (visionAskBox) visionAskBox.classList.remove('visible');
    if (visionAnswerCard) visionAnswerCard.classList.remove('visible');
    if (visionPendingActions) visionPendingActions.style.display = 'none';
    clearPreviewImageElement();
    if (api?.companion?.captureDiscard) {
      try {
        await api.companion.captureDiscard(id);
      } catch {
        // Ignore discard cleanup errors
      }
    }
  }

  async function openCapturePicker() {
    showNotice('');
    setExpanded(true, 'picker');
    if (!sourceList) return;
    sourceList.textContent = 'Loading displays & windows…';

    if (!api?.companion?.captureListSources) {
      sourceList.textContent = '';
      showNotice('Screen capture IPC is unavailable.');
      return;
    }

    try {
      const data = await api.companion.captureListSources();
      const displays = Array.isArray(data?.displays) ? data.displays : [];
      const windows = Array.isArray(data?.windows) ? data.windows : [];
      sourceList.textContent = '';

      for (const disp of displays) {
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'source-item';
        btn.textContent = `Display: ${disp.label}`;
        btn.addEventListener('click', () => {
          void runTargetedCapture({ mode: 'display', sourceId: disp.sourceId });
        });
        sourceList.appendChild(btn);
      }

      for (const win of windows) {
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'source-item';
        btn.textContent = `Window: ${win.name}`;
        btn.title = win.name;
        btn.addEventListener('click', () => {
          void runTargetedCapture({ mode: 'window', sourceId: win.id });
        });
        sourceList.appendChild(btn);
      }

      if (displays.length === 0 && windows.length === 0) {
        sourceList.textContent = 'No displays or windows available.';
      }
    } catch (err) {
      sourceList.textContent = '';
      showNotice(err instanceof Error ? err.message : 'Failed to list capture sources.');
    }
  }

  async function runQuickDisplayCapture() {
    if (isCapturing || !api?.companion?.captureListSources || !api?.companion?.captureScreen) {
      await openCapturePicker();
      return;
    }
    showNotice('');
    setExpanded(true, 'menu');
    setCapturingIndicator(true);
    try {
      const data = await api.companion.captureListSources();
      const displays = Array.isArray(data?.displays) ? data.displays : [];
      if (displays.length === 0 || !displays[0]?.sourceId) {
        setCapturingIndicator(false);
        await openCapturePicker();
        return;
      }
      const res = await api.companion.captureScreen({
        mode: 'display',
        sourceId: displays[0].sourceId,
      });
      if (!res?.ok || !res.capture) {
        showNotice(res?.error || 'Could not capture your primary display.');
        return;
      }
      renderCapturePreview(res.capture);
      showNotice('Preview ready. Click Confirm to keep in RAM and ask.', 'ok');
    } catch (err) {
      showNotice(err instanceof Error ? err.message : 'Quick capture failed.');
    } finally {
      setCapturingIndicator(false);
    }
  }

  async function runTargetedCapture(req) {
    if (isCapturing || !api?.companion?.captureScreen) return;
    showNotice('');
    setCapturingIndicator(true);
    try {
      const res = await api.companion.captureScreen(req);
      if (!res?.ok || !res.capture) {
        showNotice(res?.error || 'Could not capture selected target.');
        return;
      }
      renderCapturePreview(res.capture);
    } catch (err) {
      showNotice(err instanceof Error ? err.message : 'Screen capture failed.');
    } finally {
      setCapturingIndicator(false);
    }
  }

  async function runRegionCapture() {
    if (isCapturing || !api?.companion?.captureStartRegion) return;
    showNotice('');
    setCapturingIndicator(true);
    try {
      const res = await api.companion.captureStartRegion();
      if (res?.cancelled) {
        setExpanded(true, 'picker');
        showNotice('Region selection cancelled.', 'ok');
        return;
      }
      if (!res?.ok || !res.capture) {
        setExpanded(true, 'picker');
        showNotice(res?.error || 'Could not capture selected region.');
        return;
      }
      renderCapturePreview(res.capture);
    } catch (err) {
      setExpanded(true, 'picker');
      showNotice(err instanceof Error ? err.message : 'Region capture failed.');
    } finally {
      setCapturingIndicator(false);
    }
  }

  function triggerOpenMainOnce() {
    if (clickTimer) {
      clearTimeout(clickTimer);
      clickTimer = null;
    }
    api?.companion?.sendAction?.('open_main');
  }

  // Absolute-anchor drag controller: prevents double-applying deltas and never steals clicks
  function installDragBehavior(handleEl, { allowClickOnOrb = false } = {}) {
    if (!handleEl) return;

    let pointerActive = false;
    let pointerId = null;
    let didDrag = false;
    let startScreenX = 0;
    let startScreenY = 0;
    let startWinX = 0;
    let startWinY = 0;
    let rafId = null;
    let inFlightMove = false;
    let queuedPos = null;

    const flushMove = () => {
      rafId = null;
      if (inFlightMove || !queuedPos || !api?.companion?.moveTo) return;
      const target = queuedPos;
      queuedPos = null;
      inFlightMove = true;
      Promise.resolve(api.companion.moveTo(target))
        .catch(() => {})
        .finally(() => {
          inFlightMove = false;
          if (queuedPos) {
            flushMove();
          }
        });
    };

    handleEl.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return;
      if (!allowClickOnOrb && e.target instanceof Element && e.target.closest('button')) {
        return;
      }
      pointerActive = true;
      pointerId = e.pointerId;
      didDrag = false;
      startScreenX = e.screenX;
      startScreenY = e.screenY;
      startWinX = Number.isFinite(window.screenX) ? window.screenX : 0;
      startWinY = Number.isFinite(window.screenY) ? window.screenY : 0;

      if (typeof handleEl.setPointerCapture === 'function') {
        try {
          handleEl.setPointerCapture(e.pointerId);
        } catch {
          // Ignore synthetic test environments
        }
      }

      if (api?.companion?.getFloatingState) {
        void Promise.resolve(api.companion.getFloatingState())
          .then((st) => {
            if (pointerActive && !didDrag && st?.bounds) {
              startWinX = st.bounds.x;
              startWinY = st.bounds.y;
            }
          })
          .catch(() => {});
      }
    });

    handleEl.addEventListener('pointermove', (e) => {
      if (allowClickOnOrb && !pointerActive && !isHidden()) {
        const rect = handleEl.getBoundingClientRect();
        if (rect.width > 0 && rect.height > 0) {
          const nx = ((e.clientX - rect.left) / rect.width - 0.5) * 2;
          const ny = ((e.clientY - rect.top) / rect.height - 0.5) * 2;
          setEyeGaze(
            Math.max(-3.5, Math.min(3.5, Math.round(nx * 3.5))),
            Math.max(-2.5, Math.min(2.5, Math.round(ny * 2.5)))
          );
        }
      }

      if (!pointerActive || e.pointerId !== pointerId) return;
      const totalDx = Math.round(e.screenX - startScreenX);
      const totalDy = Math.round(e.screenY - startScreenY);

      if (!didDrag && Math.hypot(totalDx, totalDy) < DRAG_THRESHOLD_PX) {
        return;
      }

      if (!didDrag) {
        didDrag = true;
        if (clickTimer) {
          clearTimeout(clickTimer);
          clickTimer = null;
        }
        orbBtn?.classList.add('dragging');
      }

      queuedPos = {
        x: Math.round(startWinX + totalDx),
        y: Math.round(startWinY + totalDy),
      };
      if (rafId === null) {
        rafId = requestAnimationFrame(flushMove);
      }
    });

    const endPointer = (e) => {
      if (!pointerActive || (pointerId !== null && e.pointerId !== pointerId)) return;
      pointerActive = false;
      pointerId = null;
      orbBtn?.classList.remove('dragging');
      if (didDrag) {
        suppressClickUntil = Date.now() + 260;
        if (rafId !== null) {
          cancelAnimationFrame(rafId);
          rafId = null;
        }
        flushMove();
      }
      didDrag = false;
    };

    handleEl.addEventListener('pointerup', endPointer);
    handleEl.addEventListener('pointercancel', endPointer);
    handleEl.addEventListener('pointerleave', () => {
      if (!pointerActive) {
        setEyeGaze(0, 0);
      }
    });
  }

  installDragBehavior(orbBtn, { allowClickOnOrb: true });
  installDragBehavior(menuHeader, { allowClickOnOrb: false });

  // Single-click vs Double-click disambiguation on floating orb
  orbBtn?.addEventListener('click', (e) => {
    if (Date.now() < suppressClickUntil) return;
    if (e.detail >= 2) return;
    if (clickTimer) clearTimeout(clickTimer);
    clickTimer = setTimeout(() => {
      clickTimer = null;
      if (expanded) {
        setExpanded(false);
      } else if (currentCapture) {
        renderCapturePreview(currentCapture);
      } else {
        setExpanded(true, 'menu');
      }
    }, CLICK_DISAMBIGUATION_MS);
  });

  orbBtn?.addEventListener('dblclick', () => {
    if (Date.now() < suppressClickUntil) return;
    triggerOpenMainOnce();
  });

  miniOrbBtn?.addEventListener('click', () => setExpanded(false));
  collapseBtn?.addEventListener('click', () => setExpanded(false));

  let isRunningQuickCmd = false;

  async function runQuickCommand() {
    if (isRunningQuickCmd || !api?.companion?.runCommand) return;
    const cmd = (quickCmdInput?.value || '').trim();
    if (!cmd) {
      showNotice('Type a command like "open youtube".');
      return;
    }
    isRunningQuickCmd = true;
    if (quickCmdBtn) quickCmdBtn.disabled = true;
    showNotice('');
    try {
      const res = await api.companion.runCommand(cmd);
      if (!res?.ok) {
        showNotice(res?.error || 'Could not run command.');
        return;
      }
      if (res.handled) {
        if (quickCmdInput) quickCmdInput.value = '';
        showNotice(res.reply || 'Done.', res.mode === 'executed' ? 'ok' : 'error');
        return;
      }
      showNotice('Not a quick action yet — open NexusBlob Chat for general questions.');
    } catch (err) {
      showNotice(err instanceof Error ? err.message : 'Command failed.');
    } finally {
      isRunningQuickCmd = false;
      if (quickCmdBtn) quickCmdBtn.disabled = false;
    }
  }

  quickCmdBtn?.addEventListener('click', () => {
    void runQuickCommand();
  });

  quickCmdInput?.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      void runQuickCommand();
    }
  });

  openMainBtn?.addEventListener('click', () => {
    triggerOpenMainOnce();
  });

  quickSeeBtn?.addEventListener('click', () => {
    void runQuickDisplayCapture();
  });

  visionBtn?.addEventListener('click', () => {
    void openCapturePicker();
  });

  pickerBackBtn?.addEventListener('click', () => {
    showNotice('');
    setView('menu');
  });

  visionOptionsBtn?.addEventListener('click', () => {
    const isOpen = visionOptionsPanel?.classList.toggle('open') || false;
    visionOptionsBtn.setAttribute('aria-expanded', String(isOpen));
    visionOptionsBtn.textContent = isOpen ? 'Hide' : 'Options';
    syncPreviewWindowHeight();
  });

  previewBackBtn?.addEventListener('click', () => {
    showNotice('');
    setView('menu');
  });

  captureRegionBtn?.addEventListener('click', () => {
    void runRegionCapture();
  });

  confirmCaptureBtn?.addEventListener('click', async () => {
    if (!currentCapture?.captureId || !api?.companion?.captureConfirm) return;
    showNotice('');
    try {
      const selectedRetention = visionRetentionSelect?.value || currentCapture.retentionMode || 'single_turn';
      const res = await api.companion.captureConfirm(currentCapture.captureId, selectedRetention);
      if (!res?.ok) {
        showNotice(res?.error || 'Could not confirm capture.');
        return;
      }
      currentCapture = {
        ...currentCapture,
        confirmed: true,
        retentionMode: res.retentionMode || selectedRetention,
        expiresAt: res.expiresAt ?? currentCapture.expiresAt,
      };
      renderCapturePreview(currentCapture);
      showNotice('Screenshot confirmed in RAM. Ask your question below.', 'ok');
      setTimeout(() => {
        visionPromptInput?.focus();
      }, 40);
    } catch (err) {
      showNotice(err instanceof Error ? err.message : 'Confirmation failed.');
    }
  });

  visionRetentionSelect?.addEventListener('change', async () => {
    if (!currentCapture?.captureId || !api?.companion?.captureSetRetention) return;
    const mode = visionRetentionSelect.value;
    try {
      const res = await api.companion.captureSetRetention(currentCapture.captureId, mode);
      if (res?.ok && res.meta) {
        currentCapture = {
          ...currentCapture,
          retentionMode: res.meta.retentionMode,
          expiresAt: res.meta.expiresAt ?? null,
        };
        renderCapturePreview(currentCapture, {
          preserveAnswer: visionAnswerCard?.classList.contains('visible'),
        });
      }
    } catch {
      // Ignore transient change error
    }
  });

  askVisionBtn?.addEventListener('click', () => {
    void submitVisionAsk();
  });

  visionPromptInput?.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      void submitVisionAsk();
    }
  });

  visionCheckStatusBtn?.addEventListener('click', async () => {
    if (!activeVisionRequestId || !api?.companion?.visionStatus) return;
    try {
      const st = await api.companion.visionStatus(
        activeVisionRequestId,
        currentCapture?.captureId,
        currentCapture?.generationSeq
      );
      if (st?.status === 'completed' && String(st?.result?.reply || '').trim()) {
        applyCompletedVisionResponse({
          ...st.result,
          captureGenerationSeq: currentCapture?.generationSeq,
          captureRetained: st.captureRetained,
          retentionMode: st.retentionMode,
          captureMeta: st.captureMeta,
        });
        showNotice('Recovered completed local vision response.', 'ok');
        return;
      }
      if (st?.status === 'in_flight' && String(st?.partial_reply || '').trim()) {
        if (visionAnswerText) visionAnswerText.textContent = String(st.partial_reply);
        visionAnswerCard?.classList.add('visible');
      }
      showNotice(`Status: ${st?.status || 'unknown'}${st?.error ? ` — ${st.error}` : ''}`);
    } catch (err) {
      showNotice(err instanceof Error ? err.message : 'Status check failed.');
    }
  });

  visionCancelBtn?.addEventListener('click', async () => {
    if (!activeVisionRequestId || !api?.companion?.visionCancel) return;
    try {
      const res = await api.companion.visionCancel(activeVisionRequestId);
      showNotice(
        res?.cancelled_confirmed
          ? 'Vision request cancelled safely.'
          : res?.message || 'Cancellation requested; awaiting upstream status.',
        res?.cancelled_confirmed ? 'ok' : 'error'
      );
      if (res?.cancelled_confirmed) {
        activeVisionRequestId = null;
        lastVisionPromptHash = null;
        if (visionPendingActions) visionPendingActions.style.display = 'none';
      }
    } catch (err) {
      showNotice(err instanceof Error ? err.message : 'Cancel request failed.');
    }
  });

  visionSendToChatBtn?.addEventListener('click', async () => {
    if (!api?.companion?.sendContextToChat) return;
    try {
      const res = await api.companion.sendContextToChat({
        captureId: currentCapture?.captureId,
        promptSummary: lastVisionPromptText || '',
        answerSummary: visionAnswerText?.textContent || '',
      });
      if (!res?.ok) {
        showNotice(res?.error || 'Could not hand off context to NEXUS Chat.');
        return;
      }
      if (res.context?.retentionMode && currentCapture) {
        currentCapture = { ...currentCapture, retentionMode: res.context.retentionMode, expiresAt: res.context.expiresAt ?? null };
      }
      showNotice('Sent context to NexusBlob Chat.', 'ok');
    } catch (err) {
      showNotice(err instanceof Error ? err.message : 'Context handoff failed.');
    }
  });

  visionFollowupBtn?.addEventListener('click', async () => {
    visionAnswerCard?.classList.remove('visible');
    await discardCurrentCapture();
    await openCapturePicker();
  });

  visionClearContextBtn?.addEventListener('click', async () => {
    await discardCurrentCapture();
    updateStaleBannerFromMeta(null);
    showNotice('Visual context cleared from RAM.', 'ok');
    setView('menu');
  });

  visionDoneBtn?.addEventListener('click', () => {
    visionAnswerCard?.classList.remove('visible');
    showNotice('');
    setView('menu');
  });

  retakeCaptureBtn?.addEventListener('click', async () => {
    await discardCurrentCapture();
    await openCapturePicker();
  });

  discardCaptureBtn?.addEventListener('click', async () => {
    await discardCurrentCapture();
    showNotice('');
    setView('menu');
  });

  snapBtn?.addEventListener('click', async () => {
    const sw = window.screen?.availWidth || 1920;
    const sh = window.screen?.availHeight || 1040;
    const curSize = expanded ? VIEW_SIZES[activeView] || VIEW_SIZES.menu : COLLAPSED_SIZE;
    const w = curSize.width;
    const h = curSize.height;
    const corners = [
      { label: 'Top-Right', x: Math.max(16, sw - w - 20), y: 20 },
      { label: 'Bot-Right', x: Math.max(16, sw - w - 20), y: Math.max(20, sh - h - 20) },
      { label: 'Bot-Left', x: 20, y: Math.max(20, sh - h - 20) },
      { label: 'Top-Left', x: 20, y: 20 },
    ];
    cornerIndex = (cornerIndex + 1) % corners.length;
    const next = corners[cornerIndex];
    if (snapLabel) snapLabel.textContent = next.label;
    try {
      await api?.companion?.moveTo?.({ x: next.x, y: next.y });
    } catch {
      // Ignore if move IPC unavailable
    }
  });

  hideBtn?.addEventListener('click', async () => {
    if (!currentCapture?.confirmed) {
      await discardCurrentCapture();
    }
    setExpanded(false);
    if (api?.companion?.hideFloating) {
      await api.companion.hideFloating();
    } else {
      api?.companion?.close?.();
    }
  });

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && expanded) {
      setExpanded(false);
    }
  });

  // Read capability contract cleanly (camera and Ollama calls stay disabled in Batch 4)
  if (api?.companion?.getVisionCapabilities) {
    void Promise.resolve(api.companion.getVisionCapabilities())
      .then((caps) => {
        if (quickSeeBtn) {
          quickSeeBtn.disabled = !caps?.screenCaptureSupported;
        }
        if (quickSeeBadge) {
          quickSeeBadge.textContent = caps?.screenCaptureSupported ? '1-Click' : 'Locked';
        }
        if (visionBtn) {
          visionBtn.disabled = !caps?.screenCaptureSupported;
        }
        if (visionBadge) {
          visionBadge.textContent = caps?.screenCaptureSupported ? 'Ready' : 'Locked';
        }
      })
      .catch(() => {});
  }

  api?.companion?.onVisionStreamEvent?.((evt) => {
    if (!evt || typeof evt !== 'object') return;
    if (!activeVisionRequestId || evt.requestId !== activeVisionRequestId) return;
    if (evt.captureId && currentCapture && evt.captureId !== currentCapture.captureId) return;
    if (typeof evt.captureGenerationSeq === 'number' && currentCapture && typeof currentCapture.generationSeq === 'number' && evt.captureGenerationSeq !== currentCapture.generationSeq) {
      return;
    }
    if (evt.event === 'start') {
      if (visionAnswerMeta) {
        visionAnswerMeta.textContent = `${evt.display_name || evt.model || 'Local Vision Model'} · Streaming…`;
      }
      visionAnswerCard?.classList.add('visible');
      return;
    }
    if (evt.event === 'token' && typeof evt.token === 'string' && evt.token) {
      visionAnswerCard?.classList.add('visible');
      if (visionAnswerText) {
        visionAnswerText.textContent += evt.token;
        visionAnswerText.scrollTop = visionAnswerText.scrollHeight;
      }
      return;
    }
    if (evt.event === 'done' && visionAnswerMeta) {
      visionAnswerMeta.textContent = `${evt.display_name || evt.model || 'Local Vision Model'} · ${
        evt.normalized_dimensions || ''
      }`.trim();
    }
  });

  api?.companion?.onStateChange?.((state) => {
    if (!state || typeof state !== 'object') return;
    if (state.theme === 'light' || state.theme === 'dark') {
      applyCompanionTheme(state.theme);
    }
    if (state.type === 'theme') {
      return;
    }
    if (state.type === 'background_task') {
      if (statusTitle && state.title) statusTitle.textContent = String(state.title);
      if (statusSub && !isCapturing && state.detail) statusSub.textContent = String(state.detail);
      const isThinking = Boolean(state.active) || isCapturing;
      orbBtn?.classList.toggle('thinking', isThinking);
      miniOrbBtn?.classList.toggle('thinking', isThinking);
    }
  });
})();
