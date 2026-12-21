(() => {
  const api = window.nexusAPI?.regionSelect;
  const params = new URLSearchParams(window.location.search);
  const displayId = params.get('displayId') || '';
  const displayLabel = params.get('label') || '';

  const hudBar = document.getElementById('hudBar');
  const hudText = document.getElementById('hudText');
  const cancelBtn = document.getElementById('cancelBtn');
  const selectionBox = document.getElementById('selectionBox');
  const sizeTag = document.getElementById('sizeTag');

  if (hudText && displayLabel) {
    hudText.textContent = `Screen Capture Active (${displayLabel}) — Drag to select region · Esc to cancel`;
  }

  let dragging = false;
  let startX = 0;
  let startY = 0;
  let curX = 0;
  let curY = 0;

  const updateBox = () => {
    const left = Math.min(startX, curX);
    const top = Math.min(startY, curY);
    const width = Math.abs(curX - startX);
    const height = Math.abs(curY - startY);
    if (selectionBox) {
      selectionBox.style.display = 'block';
      selectionBox.style.left = `${left}px`;
      selectionBox.style.top = `${top}px`;
      selectionBox.style.width = `${width}px`;
      selectionBox.style.height = `${height}px`;
    }
    if (sizeTag) {
      sizeTag.textContent = `${Math.round(width)} × ${Math.round(height)}`;
    }
    return { left, top, width, height };
  };

  const cancel = () => {
    dragging = false;
    void api?.cancel?.();
  };

  cancelBtn?.addEventListener('click', (e) => {
    e.stopPropagation();
    cancel();
  });

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      cancel();
    }
  });

  document.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    cancel();
  });

  document.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    if (hudBar && e.target instanceof Node && hudBar.contains(e.target)) {
      return;
    }
    dragging = true;
    startX = e.clientX;
    startY = e.clientY;
    curX = e.clientX;
    curY = e.clientY;
    updateBox();
  });

  document.addEventListener('pointermove', (e) => {
    if (!dragging) return;
    curX = e.clientX;
    curY = e.clientY;
    updateBox();
  });

  document.addEventListener('pointerup', (e) => {
    if (!dragging || e.button !== 0) return;
    dragging = false;
    curX = e.clientX;
    curY = e.clientY;
    const rect = updateBox();
    const viewW = Math.max(1, window.innerWidth || document.documentElement.clientWidth || 1);
    const viewH = Math.max(1, window.innerHeight || document.documentElement.clientHeight || 1);

    if (rect.width < 12 || rect.height < 12) {
      if (selectionBox) selectionBox.style.display = 'none';
      return;
    }

    void api?.submit?.({
      displayId,
      rx: Math.max(0, Math.min(1, rect.left / viewW)),
      ry: Math.max(0, Math.min(1, rect.top / viewH)),
      rw: Math.max(0, Math.min(1, rect.width / viewW)),
      rh: Math.max(0, Math.min(1, rect.height / viewH)),
    });
  });
})();
