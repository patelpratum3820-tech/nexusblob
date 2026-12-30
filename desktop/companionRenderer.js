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
      } else {
        // Keep the sleek pill UI (disable the old white expanded menu popup for now)
        // and let single-click toggle Push-to-Talk voice right in the pill.
        void toggleMiniVoice();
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

  // Self-contained Push-to-Talk voice control inside MINI BLOB (triggered by Alt+V).
  const islandWaveCanvas = document.getElementById('islandWaveCanvas');
  const islandStatusText = document.getElementById('islandStatusText');
  const islandPauseBtn = document.getElementById('islandPauseBtn');
  const islandMicBtn = document.getElementById('islandMicBtn');
  const islandRestoreBtn = document.getElementById('islandRestoreBtn');
  const islandCloseBtn = document.getElementById('islandCloseBtn');

  let pttRecording = false;
  let pttStream = null;
  let pttCtx = null;
  let pttSource = null;
  let pttProc = null;
  let pttChunks = [];
  let pttSampleRate = 16000;
  let pttHasSpoken = false;
  let pttLastSpeechAt = 0;
  let miniChatHistory = [];
  let islandMode = 'idle'; // 'idle' | 'listening' | 'thinking'
  let islandAudioLevel = 0;
  let islandTargetLevel = 0;
  let islandWavePhase = 0;
  const reducedMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches ?? false;

  function drawIslandWave() {
    if (islandWaveCanvas && islandWaveCanvas.getContext) {
      const ctx = islandWaveCanvas.getContext('2d');
      const w = islandWaveCanvas.width;
      const h = islandWaveCanvas.height;
      const mid = h / 2;
      ctx.clearRect(0, 0, w, h);

      // Smoothly ease displayed wave energy toward live mic RMS.
      const baseAmp =
        islandMode === 'listening'
          ? 6 + Math.min(18, islandTargetLevel * 220)
          : islandMode === 'thinking'
          ? 9
          : 4.5;
      islandAudioLevel += (baseAmp - islandAudioLevel) * 0.22;
      const speed =
        islandMode === 'listening' ? 0.17 : islandMode === 'thinking' ? 0.13 : 0.05;
      if (!reducedMotion && !document.hidden) {
        islandWavePhase += speed;
      }

      const drawRibbon = (freq, phaseOffset, ampScale, alpha, lineWidth) => {
        const grad = ctx.createLinearGradient(0, 0, w, 0);
        grad.addColorStop(0, `rgba(56, 189, 248, 0)`);
        grad.addColorStop(0.22, `rgba(56, 189, 248, ${alpha * 0.7})`);
        grad.addColorStop(0.5, `rgba(224, 242, 254, ${alpha})`);
        grad.addColorStop(0.78, `rgba(56, 189, 248, ${alpha * 0.7})`);
        grad.addColorStop(1, `rgba(56, 189, 248, 0)`);

        ctx.beginPath();
        for (let x = 0; x <= w; x += 2) {
          const norm = x / w;
          // Taper smoothly at both ends so the wave floats like a liquid line.
          const env = Math.sin(norm * Math.PI);
          const y =
            mid +
            Math.sin(norm * freq * Math.PI * 2 + islandWavePhase + phaseOffset) *
              islandAudioLevel *
              ampScale *
              env *
              env;
          if (x === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }
        ctx.strokeStyle = grad;
        ctx.lineWidth = lineWidth;
        ctx.lineCap = 'round';
        ctx.shadowColor = islandMode === 'listening' ? 'rgba(56, 189, 248, 0.9)' : 'rgba(125, 211, 252, 0.65)';
        ctx.shadowBlur = islandMode === 'listening' ? 12 : 7;
        ctx.stroke();
      };

      drawRibbon(1.6, 0, 1.0, 0.95, 3.2);
      drawRibbon(2.4, 1.35, 0.55, 0.55, 1.8);
    }
    requestAnimationFrame(drawIslandWave);
  }
  requestAnimationFrame(drawIslandWave);

  function setMiniVoiceVisual(mode, titleText, subText) {
    islandMode = mode || 'idle';
    if (mode !== 'listening') islandTargetLevel = 0;
    orbBtn?.classList.toggle('listening', mode === 'listening');
    miniOrbBtn?.classList.toggle('listening', mode === 'listening');
    orbBtn?.classList.toggle('thinking', mode === 'thinking');
    miniOrbBtn?.classList.toggle('thinking', mode === 'thinking');
    islandMicBtn?.classList.toggle('active', mode === 'listening');
    islandPauseBtn?.classList.toggle('active', mode === 'listening');
    if (islandStatusText) {
      islandStatusText.textContent =
        mode === 'listening'
          ? 'Listening…'
          : mode === 'thinking'
          ? (titleText || 'Working…')
          : subText && subText !== 'No audio captured'
          ? titleText && titleText !== 'NexusBlob Ready'
            ? `${titleText}`
            : 'Ready · Alt+V'
          : 'Ready · Alt+V';
    }
    if (statusTitle && titleText) statusTitle.textContent = titleText;
    if (statusSub && subText !== undefined) statusSub.textContent = subText;
  }

  for (const btn of [islandMicBtn, islandPauseBtn, islandRestoreBtn, islandCloseBtn]) {
    if (btn) {
      btn.addEventListener('pointerdown', (e) => e.stopPropagation());
      btn.addEventListener('dblclick', (e) => e.stopPropagation());
    }
  }
  islandRestoreBtn?.addEventListener('click', (e) => {
    e.stopPropagation();
    void stopMiniSpeaking();
    if (api?.system?.enterMainMode) {
      api.system.enterMainMode();
    } else if (api?.companion?.openMain) {
      api.companion.openMain();
    }
  });
  islandCloseBtn?.addEventListener('click', (e) => {
    e.stopPropagation();
    void stopMiniSpeaking();
    if (pttRecording) {
      pttRecording = false;
      pttChunks = [];
      releaseMiniAudio();
    }
    if (api?.companion?.hideFloating) {
      void api.companion.hideFloating();
    } else {
      api?.companion?.close?.();
    }
  });
  islandMicBtn?.addEventListener('click', (e) => {
    e.stopPropagation();
    void toggleMiniVoice();
  });
  async function stopMiniSpeaking() {
    try {
      const [token, baseUrl] = await Promise.all([
        api?.system?.getSessionToken?.(),
        api?.system?.getBackendUrl?.(),
      ]);
      const apiRoot = (baseUrl || 'http://127.0.0.1:8765').replace(/\/+$/, '');
      const headers = {};
      if (token) headers['X-NEXUS-Token'] = token;
      await fetch(`${apiRoot}/api/voice/stop`, { method: 'POST', headers });
    } catch {}
  }

  islandPauseBtn?.addEventListener('click', (e) => {
    e.stopPropagation();
    void stopMiniSpeaking();
    if (pttRecording) {
      pttRecording = false;
      pttChunks = [];
      releaseMiniAudio();
      setMiniVoiceVisual('idle', 'NexusBlob Ready', 'Stopped');
    } else {
      setMiniVoiceVisual('idle', 'NexusBlob Ready', 'Stopped');
    }
  });

  function releaseMiniAudio() {
    try { pttProc?.disconnect(); } catch {}
    try { pttSource?.disconnect(); } catch {}
    pttProc = null;
    pttSource = null;
    if (pttCtx && pttCtx.state !== 'closed') {
      pttCtx.close().catch(() => {});
    }
    pttCtx = null;
    if (pttStream) {
      for (const track of pttStream.getTracks()) {
        try { track.stop(); } catch {}
      }
      pttStream = null;
    }
  }

  function encodeMiniWav16k(chunks, sourceRate) {
    let totalLen = 0;
    for (const c of chunks) totalLen += c.length;
    const merged = new Float32Array(totalLen);
    let offset = 0;
    for (const c of chunks) {
      merged.set(c, offset);
      offset += c.length;
    }
    const targetRate = 16000;
    let samples = merged;
    if (sourceRate !== targetRate && sourceRate > 0) {
      const ratio = sourceRate / targetRate;
      const outLen = Math.max(1, Math.floor(merged.length / ratio));
      samples = new Float32Array(outLen);
      for (let i = 0; i < outLen; i++) {
        samples[i] = merged[Math.min(merged.length - 1, Math.floor(i * ratio))];
      }
    }
    const buffer = new ArrayBuffer(44 + samples.length * 2);
    const view = new DataView(buffer);
    const writeStr = (pos, str) => {
      for (let i = 0; i < str.length; i++) view.setUint8(pos + i, str.charCodeAt(i));
    };
    writeStr(0, 'RIFF');
    view.setUint32(4, 36 + samples.length * 2, true);
    writeStr(8, 'WAVE');
    writeStr(12, 'fmt ');
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true);
    view.setUint16(22, 1, true);
    view.setUint32(24, targetRate, true);
    view.setUint32(28, targetRate * 2, true);
    view.setUint16(32, 2, true);
    view.setUint16(34, 16, true);
    writeStr(36, 'data');
    view.setUint32(40, samples.length * 2, true);
    let dataPos = 44;
    for (let i = 0; i < samples.length; i++) {
      const clamped = Math.max(-1, Math.min(1, samples[i]));
      view.setInt16(dataPos, clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff, true);
      dataPos += 2;
    }
    return new Blob([buffer], { type: 'audio/wav' });
  }

  async function stopMiniVoiceAndRun() {
    if (!pttRecording) return;
    pttRecording = false;
    const chunks = pttChunks;
    const rate = pttSampleRate;
    pttChunks = [];
    releaseMiniAudio();
    if (!chunks.length) {
      setMiniVoiceVisual('idle', 'NexusBlob Ready', 'No audio captured');
      return;
    }
    setMiniVoiceVisual('thinking', 'Transcribing…', 'Processing voice command');
    try {
      const [token, baseUrl] = await Promise.all([
        api?.system?.getSessionToken?.(),
        api?.system?.getBackendUrl?.(),
      ]);
      const apiRoot = (baseUrl || 'http://127.0.0.1:8765').replace(/\/+$/, '');
      const headers = {};
      if (token) headers['X-NEXUS-Token'] = token;

      const wav = encodeMiniWav16k(chunks, rate);
      const fd = new FormData();
      fd.append('file', wav, 'mini_voice.wav');
      fd.append('input_source', 'voice_user');
      fd.append('language', 'en');
      const sttRes = await fetch(`${apiRoot}/api/voice/transcribe`, {
        method: 'POST',
        headers,
        body: fd,
      });
      const sttData = await sttRes.json().catch(() => ({}));
      const transcript = String(sttData?.text || '').trim();
      if (!sttRes.ok || !transcript) {
        setMiniVoiceVisual('idle', 'Voice Notice', sttData?.detail || 'Did not catch that.');
        return;
      }

      // Hard safety denylist on Mini Blob: never close, quit, or kill apps.
      const lowCmd = transcript.toLowerCase();
      const isBlockedClose =
        /\b(close_app|exit_app|kill_process|taskkill|kill process|force kill)\b/i.test(lowCmd) ||
        (!(/\bclose\b.*\b(tab|teb)\b/i.test(lowCmd)) &&
          /\b(close|clse|quit|exit|kill|terminate)\b/i.test(lowCmd) &&
          /\b(chrome|whatsapp|spotify|youtube|gmail|notepad|edge|explorer|vscode|vs code|settings|browser|app|window)\b|\.exe\b/i.test(lowCmd));
      if (isBlockedClose) {
        const msg = 'Closing apps is disabled for safety.';
        void fetch(`${apiRoot}/api/session/update`, {
          method: 'POST',
          headers: { ...headers, 'Content-Type': 'application/json' },
          body: JSON.stringify({
            surface: 'miniblob',
            role: 'assistant',
            text: msg,
            status: 'blocked',
            status_detail: msg,
          }),
        }).catch(() => {});
        setMiniVoiceVisual('idle', 'Blocked', msg);
        return;
      }

      setMiniVoiceVisual('thinking', 'Running…', transcript);
      void fetch(`${apiRoot}/api/session/update`, {
        method: 'POST',
        headers: { ...headers, 'Content-Type': 'application/json' },
        body: JSON.stringify({
          surface: 'miniblob',
          role: 'user',
          text: transcript,
          status: 'running',
        }),
      }).catch(() => {});
      const orchRes = await fetch(`${apiRoot}/api/orchestrator/run`, {
        method: 'POST',
        headers: { ...headers, 'Content-Type': 'application/json' },
        body: JSON.stringify({
          message: transcript,
          input_source: 'user_typed',
          max_browser_steps: 6,
        }),
      });
      const speakMini = (text) => {
        const clean = String(text || '').trim();
        if (!clean) return;
        void fetch(`${apiRoot}/api/voice/speak`, {
          method: 'POST',
          headers: { ...headers, 'Content-Type': 'application/json' },
          body: JSON.stringify({ text: clean, source: 'voice', force: true }),
        }).catch(() => {});
      };

      const orch = await orchRes.json().catch(() => ({}));
      const rawReply = String(orch?.reply || '').trim();
      const rawLow = rawReply.toLowerCase();
      const actionSucceeded =
        Boolean(orch?.handled) &&
        Boolean(orch?.ok) &&
        !rawLow.includes('is not in the') &&
        !rawLow.includes("can't do") &&
        !rawLow.includes('could not') &&
        !rawLow.includes('not available');

      if (actionSucceeded) {
        if (orch?.layer === 'desktop_input' && orch?.computer_command) {
          void fetch(`${apiRoot}/api/computer/act`, {
            method: 'POST',
            headers: { ...headers, 'Content-Type': 'application/json' },
            body: JSON.stringify({
              command: orch.computer_command,
              input_source: 'user_typed',
            }),
          }).catch(() => {});
        }
        const replyText = rawReply || `Done: ${transcript}`;
        miniChatHistory = [
          ...miniChatHistory.slice(-6),
          { role: 'user', content: transcript },
          { role: 'assistant', content: replyText },
        ];
        setMiniVoiceVisual('idle', 'Done', replyText);
        speakMini(replyText);
      } else {
        // Not a deterministic action command — have a real back-and-forth conversation via AI chat!
        setMiniVoiceVisual('thinking', 'Thinking…', transcript);
        const nextMessages = [
          ...miniChatHistory.slice(-6),
          { role: 'user', content: transcript },
        ];
        // Read the user's chosen MINI BLOB model from Settings (never hardcode gemma3:1b!).
        let selectedMiniModel = 'qwen2.5:3b';
        try {
          const roles = await api?.system?.getModelRoles?.();
          if (roles && typeof roles.miniblob === 'string' && roles.miniblob.trim()) {
            selectedMiniModel = roles.miniblob.trim();
          }
        } catch {}

        // Try Ollama chat first if running; automatically fall back to built-in
        // zero-Ollama llama.cpp offline chat (/api/offline-llm/chat) using backend/models/*.gguf!
        let aiText = '';
        let errDetail = '';
        try {
          const chatRes = await fetch(`${apiRoot}/api/ai/chat`, {
            method: 'POST',
            headers: { ...headers, 'Content-Type': 'application/json' },
            body: JSON.stringify({
              messages: nextMessages,
              model_name: selectedMiniModel,
              is_explicit_confirmation: false,
            }),
          });
          const chatData = await chatRes.json().catch(() => ({}));
          if (chatRes.ok) {
            aiText = String(chatData?.reply || chatData?.message || chatData?.content || '').trim();
          } else {
            errDetail = String(chatData?.detail || chatData?.error || '');
          }
        } catch (e) {
          errDetail = String(e?.message || '');
        }

        if (!aiText) {
          setMiniVoiceVisual('thinking', 'Offline AI…', `Using ${selectedMiniModel}`);
          const offRes = await fetch(`${apiRoot}/api/offline-llm/chat`, {
            method: 'POST',
            headers: { ...headers, 'Content-Type': 'application/json' },
            body: JSON.stringify({
              messages: nextMessages,
              model: selectedMiniModel,
              max_tokens: 200,
            }),
          });
          const offData = await offRes.json().catch(() => ({}));
          if (offRes.ok) {
            aiText = String(offData?.reply || '').trim();
          } else {
            errDetail = String(offData?.error || errDetail || '');
          }
        }

        if (aiText) {
          miniChatHistory = [
            ...nextMessages,
            { role: 'assistant', content: aiText },
          ];
          const shortPreview = aiText.length > 48 ? `${aiText.slice(0, 47)}…` : aiText;
          setMiniVoiceVisual('idle', 'Reply', shortPreview);
          speakMini(aiText);
        } else {
          const fallbackMsg = errDetail
            ? `Sorry, offline AI could not reply (${errDetail}).`
            : `I couldn't answer "${transcript}" right now.`;
          setMiniVoiceVisual('idle', 'No Reply', fallbackMsg);
          speakMini(fallbackMsg);
        }
      }
    } catch (err) {
      setMiniVoiceVisual('idle', 'Voice Error', err?.message || 'Voice request failed');
    }
  }

  async function toggleMiniVoice() {
    if (pttRecording) {
      await stopMiniVoiceAndRun();
      return;
    }
    // Instant barge-in: stop TTS speaking immediately when the user hits Alt+V or clicks Mic.
    void stopMiniSpeaking();
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const AudioCtx = window.AudioContext || window.webkitAudioContext;
      const ctx = new AudioCtx();
      const source = ctx.createMediaStreamSource(stream);
      const proc = ctx.createScriptProcessor(4096, 1, 1);
      pttStream = stream;
      pttCtx = ctx;
      pttSource = source;
      pttProc = proc;
      pttSampleRate = ctx.sampleRate || 16000;
      pttChunks = [];
      pttHasSpoken = false;
      pttLastSpeechAt = Date.now();
      pttRecording = true;

      let silenceSec = 2;
      try {
        const raw = window.localStorage.getItem('nexus_voice_silence_sec');
        if (raw && Number.isFinite(Number(raw))) {
          silenceSec = Math.max(1, Math.min(5, Math.round(Number(raw))));
        }
      } catch {}
      const silenceMs = silenceSec * 1000;

      proc.onaudioprocess = (ev) => {
        if (!pttRecording) return;
        const input = ev.inputBuffer.getChannelData(0);
        const copy = new Float32Array(input.length);
        copy.set(input);
        pttChunks.push(copy);

        let sumSq = 0;
        for (let i = 0; i < input.length; i++) sumSq += input[i] * input[i];
        const rms = Math.sqrt(sumSq / Math.max(1, input.length));
        islandTargetLevel = rms;
        const now = Date.now();
        if (rms >= 0.015) {
          pttHasSpoken = true;
          pttLastSpeechAt = now;
        } else if (pttHasSpoken && now - pttLastSpeechAt >= silenceMs) {
          void stopMiniVoiceAndRun();
        }
      };

      source.connect(proc);
      proc.connect(ctx.destination);
      setMiniVoiceVisual('listening', 'Listening…', 'Speak now (Alt+V to stop)');
    } catch (err) {
      releaseMiniAudio();
      pttRecording = false;
      setMiniVoiceVisual('idle', 'Mic Error', err?.message || 'Microphone unavailable');
    }
  }

  api?.companion?.onStateChange?.((state) => {
    if (!state || typeof state !== 'object') return;
    if (state.theme === 'light' || state.theme === 'dark') {
      applyCompanionTheme(state.theme);
    }
    if (state.type === 'theme') {
      return;
    }
    if (state.type === 'voice_ptt_trigger') {
      void toggleMiniVoice();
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
