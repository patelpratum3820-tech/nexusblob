import fs from 'fs';
import path from 'path';

export interface DisplayWorkArea {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface CompanionBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PersistedCompanionState {
  enabled: boolean;
  launchOnStartup: boolean;
  shortcut: string;
  x: number | null;
  y: number | null;
}

export interface CompanionFloatingState {
  enabled: boolean;
  visible: boolean;
  launchOnStartup: boolean;
  bounds: CompanionBounds;
  shortcut: string;
  shortcutRegistered: boolean;
  shortcutConflict: boolean;
  shortcutError?: string | null;
}

export const FLOATING_COMPANION_SHORTCUT = 'Ctrl+Shift+M';
export const SAFE_COMPANION_SHORTCUT_PRESETS = [
  'Ctrl+Shift+M',
  'Ctrl+Alt+M',
  'Alt+Shift+M',
  'Ctrl+Shift+B',
  'Ctrl+Alt+B',
] as const;
export const RESERVED_NEXUS_SHORTCUTS = new Set(['Alt+N', 'Alt+Space', 'Alt+V', 'Alt+Shift+V']);
export const DEFAULT_COMPANION_WIDTH = 336;
export const DEFAULT_COMPANION_HEIGHT = 60;
export const MIN_COMPANION_WIDTH = 72;
export const MAX_COMPANION_WIDTH = 440;
export const MIN_COMPANION_HEIGHT = 52;
export const MAX_COMPANION_HEIGHT = 640;

function pickBestWorkArea(
  bounds: Partial<CompanionBounds>,
  workAreas: DisplayWorkArea[],
  primaryWorkArea: DisplayWorkArea
): DisplayWorkArea {
  if (!Array.isArray(workAreas) || workAreas.length === 0) {
    return primaryWorkArea;
  }
  const hasXY =
    typeof bounds.x === 'number' &&
    Number.isFinite(bounds.x) &&
    typeof bounds.y === 'number' &&
    Number.isFinite(bounds.y);
  if (!hasXY) {
    return primaryWorkArea;
  }

  const cx = (bounds.x as number) + Math.max(0, Number(bounds.width || DEFAULT_COMPANION_WIDTH)) / 2;
  const cy = (bounds.y as number) + Math.max(0, Number(bounds.height || DEFAULT_COMPANION_HEIGHT)) / 2;

  for (const area of workAreas) {
    if (
      cx >= area.x &&
      cx < area.x + area.width &&
      cy >= area.y &&
      cy < area.y + area.height
    ) {
      return area;
    }
  }

  // Fallback to closest display center (handles disconnected external monitors safely)
  let best = primaryWorkArea;
  let bestDist = Infinity;
  for (const area of workAreas) {
    const ax = area.x + area.width / 2;
    const ay = area.y + area.height / 2;
    const dist = Math.hypot(cx - ax, cy - ay);
    if (dist < bestDist) {
      bestDist = dist;
      best = area;
    }
  }
  return best;
}

/**
 * Clamp floating companion bounds inside an active display workArea so multi-monitor,
 * DPI scaling, or monitor disconnects never strand the window off-screen.
 */
export function clampCompanionBounds(
  rawBounds: Partial<CompanionBounds> & { x?: number | null; y?: number | null },
  workAreas: DisplayWorkArea[],
  primaryWorkArea: DisplayWorkArea
): CompanionBounds {
  const safePrimary: DisplayWorkArea = {
    x: Number.isFinite(primaryWorkArea?.x) ? Math.round(primaryWorkArea.x) : 0,
    y: Number.isFinite(primaryWorkArea?.y) ? Math.round(primaryWorkArea.y) : 0,
    width: Math.max(320, Math.round(primaryWorkArea?.width || 1280)),
    height: Math.max(240, Math.round(primaryWorkArea?.height || 720)),
  };

  const targetWidth = Math.max(
    MIN_COMPANION_WIDTH,
    Math.min(MAX_COMPANION_WIDTH, Math.round(Number(rawBounds.width) || DEFAULT_COMPANION_WIDTH))
  );
  const targetHeight = Math.max(
    MIN_COMPANION_HEIGHT,
    Math.min(MAX_COMPANION_HEIGHT, Math.round(Number(rawBounds.height) || DEFAULT_COMPANION_HEIGHT))
  );

  const area = pickBestWorkArea(
    {
      x: rawBounds.x ?? undefined,
      y: rawBounds.y ?? undefined,
      width: targetWidth,
      height: targetHeight,
    },
    workAreas,
    safePrimary
  );

  const width = Math.min(targetWidth, Math.max(MIN_COMPANION_WIDTH, area.width));
  const height = Math.min(targetHeight, Math.max(MIN_COMPANION_HEIGHT, area.height));

  const defaultX = Math.round(area.x + (area.width - width) / 2);
  const defaultY = Math.round(area.y + 16);

  const rawX =
    typeof rawBounds.x === 'number' && Number.isFinite(rawBounds.x)
      ? Math.round(rawBounds.x)
      : defaultX;
  const rawY =
    typeof rawBounds.y === 'number' && Number.isFinite(rawBounds.y)
      ? Math.round(rawBounds.y)
      : defaultY;

  const maxX = area.x + Math.max(0, area.width - width);
  const maxY = area.y + Math.max(0, area.height - height);

  return {
    x: Math.max(area.x, Math.min(maxX, rawX)),
    y: Math.max(area.y, Math.min(maxY, rawY)),
    width,
    height,
  };
}

export function validateCompanionShortcut(raw: unknown): {
  valid: boolean;
  accelerator?: string;
  error?: string;
} {
  if (typeof raw !== 'string') {
    return { valid: false, error: 'Shortcut must be a non-empty string.' };
  }
  const parts = raw
    .split('+')
    .map((p) => p.trim())
    .filter(Boolean);
  if (parts.length < 2 || parts.length > 4) {
    return {
      valid: false,
      error: 'Shortcut must include at least one modifier (Ctrl, Alt, or Shift) plus one key.',
    };
  }

  const modifierOrder = ['Ctrl', 'Alt', 'Shift'] as const;
  const modifiers = new Set<string>();
  let mainKey: string | null = null;

  for (let i = 0; i < parts.length; i++) {
    const token = parts[i].toLowerCase();
    const isLast = i === parts.length - 1;
    if (!isLast) {
      if (token === 'ctrl' || token === 'control' || token === 'cmdorctrl' || token === 'commandorcontrol') {
        if (modifiers.has('Ctrl')) {
          return { valid: false, error: 'Duplicate modifier in shortcut.' };
        }
        modifiers.add('Ctrl');
      } else if (token === 'alt' || token === 'option') {
        if (modifiers.has('Alt')) {
          return { valid: false, error: 'Duplicate modifier in shortcut.' };
        }
        modifiers.add('Alt');
      } else if (token === 'shift') {
        if (modifiers.has('Shift')) {
          return { valid: false, error: 'Duplicate modifier in shortcut.' };
        }
        modifiers.add('Shift');
      } else {
        return {
          valid: false,
          error: `Unsupported modifier "${parts[i]}". Allowed modifiers: Ctrl, Alt, Shift.`,
        };
      }
      continue;
    }

    if (/^[a-z0-9]$/.test(token)) {
      mainKey = token.toUpperCase();
    } else if (/^f([1-9]|1[0-2])$/.test(token)) {
      mainKey = token.toUpperCase();
    } else if (token === 'space') {
      mainKey = 'Space';
    } else {
      return {
        valid: false,
        error: `Unsupported key "${parts[i]}". Use A–Z, 0–9, F1–F12, or Space.`,
      };
    }
  }

  if (modifiers.size === 0 || !mainKey) {
    return {
      valid: false,
      error: 'Shortcut must combine at least one modifier (Ctrl, Alt, Shift) with a valid key.',
    };
  }

  const orderedMods = modifierOrder.filter((m) => modifiers.has(m));
  const accelerator = `${orderedMods.join('+')}+${mainKey}`;
  if (RESERVED_NEXUS_SHORTCUTS.has(accelerator)) {
    return {
      valid: false,
      error: `${accelerator} is reserved by NEXUS (${accelerator === 'Alt+Space' ? 'Mini Mode' : 'Voice Push-to-Talk'}).`,
    };
  }

  return { valid: true, accelerator };
}

export class CompanionStateStore {
  private readonly stateFilePath: string;
  private state: PersistedCompanionState;

  constructor(userDataDir: string) {
    this.stateFilePath = path.join(userDataDir, 'mini-blob-state.json');
    this.state = this.loadFromDisk();
  }

  private loadFromDisk(): PersistedCompanionState {
    const defaults: PersistedCompanionState = {
      enabled: false,
      launchOnStartup: false,
      shortcut: FLOATING_COMPANION_SHORTCUT,
      x: null,
      y: null,
    };
    try {
      if (!fs.existsSync(this.stateFilePath)) {
        return defaults;
      }
      const parsed = JSON.parse(fs.readFileSync(this.stateFilePath, 'utf8'));
      if (!parsed || typeof parsed !== 'object') {
        return defaults;
      }
      const validatedShortcut = validateCompanionShortcut(parsed.shortcut);
      return {
        enabled: Boolean(parsed.enabled),
        launchOnStartup: Boolean(parsed.launchOnStartup),
        shortcut: validatedShortcut.valid && validatedShortcut.accelerator
          ? validatedShortcut.accelerator
          : FLOATING_COMPANION_SHORTCUT,
        x: typeof parsed.x === 'number' && Number.isFinite(parsed.x) ? Math.round(parsed.x) : null,
        y: typeof parsed.y === 'number' && Number.isFinite(parsed.y) ? Math.round(parsed.y) : null,
      };
    } catch {
      return defaults;
    }
  }

  private persist(): void {
    try {
      const dir = path.dirname(this.stateFilePath);
      fs.mkdirSync(dir, { recursive: true });
      const tmpPath = `${this.stateFilePath}.tmp`;
      fs.writeFileSync(tmpPath, JSON.stringify(this.state, null, 2), 'utf8');
      fs.renameSync(tmpPath, this.stateFilePath);
    } catch {
      // Best-effort local UI position persistence; never throw into Electron main loop
    }
  }

  getState(): PersistedCompanionState {
    return { ...this.state };
  }

  setEnabled(enabled: boolean): PersistedCompanionState {
    this.state.enabled = Boolean(enabled);
    this.persist();
    return this.getState();
  }

  setLaunchOnStartup(launchOnStartup: boolean): PersistedCompanionState {
    this.state.launchOnStartup = Boolean(launchOnStartup);
    this.persist();
    return this.getState();
  }

  setShortcut(shortcut: string): PersistedCompanionState {
    const validated = validateCompanionShortcut(shortcut);
    if (!validated.valid || !validated.accelerator) {
      throw new Error(validated.error || 'Invalid shortcut');
    }
    this.state.shortcut = validated.accelerator;
    this.persist();
    return this.getState();
  }

  setPosition(x: number, y: number): PersistedCompanionState {
    if (!Number.isFinite(x) || !Number.isFinite(y)) {
      return this.getState();
    }
    this.state.x = Math.round(x);
    this.state.y = Math.round(y);
    this.persist();
    return this.getState();
  }
}

export interface ShortcutRegistrar {
  isRegistered(accelerator: string): boolean;
  register(accelerator: string, callback: () => void): boolean;
  unregister(accelerator: string): void;
}

/**
 * Safely manage the Phase 1 MINI BLOB global shortcut so it stays OFF until explicitly
 * enabled and never crashes when another desktop application already owns the hotkey.
 */
export class CompanionShortcutController {
  private accelerator: string;
  private registered = false;
  private conflict = false;
  private lastError: string | null = null;

  constructor(accelerator: string = FLOATING_COMPANION_SHORTCUT) {
    const validated = validateCompanionShortcut(accelerator);
    this.accelerator =
      validated.valid && validated.accelerator ? validated.accelerator : FLOATING_COMPANION_SHORTCUT;
  }

  setAccelerator(
    nextAccelerator: string,
    enabled: boolean,
    registrar: ShortcutRegistrar,
    onTrigger: () => void
  ): {
    ok: boolean;
    error: string | null;
    shortcut: string;
    shortcutRegistered: boolean;
    shortcutConflict: boolean;
    shortcutError: string | null;
  } {
    const validated = validateCompanionShortcut(nextAccelerator);
    if (!validated.valid || !validated.accelerator) {
      const error = validated.error || 'Invalid shortcut';
      return {
        ok: false,
        error,
        ...this.getStatus(),
      };
    }

    const candidate = validated.accelerator;

    if (!enabled) {
      if (this.registered) {
        try {
          registrar.unregister(this.accelerator);
        } catch {
          // Ignore teardown errors
        }
      }
      this.accelerator = candidate;
      this.registered = false;
      this.conflict = false;
      this.lastError = null;
      return {
        ok: true,
        error: null,
        ...this.getStatus(),
      };
    }

    // Same accelerator already configured
    if (candidate === this.accelerator) {
      if (this.registered) {
        return {
          ok: true,
          error: null,
          ...this.getStatus(),
        };
      }
      const synced = this.sync(true, registrar, onTrigger);
      return {
        ok: synced.shortcutRegistered && !synced.shortcutConflict,
        error: synced.shortcutError,
        ...synced,
      };
    }

    // Attempt new registration FIRST without unregistering the currently working shortcut
    try {
      if (registrar.isRegistered(candidate)) {
        const error = `${candidate} is already registered by another app. Kept ${this.accelerator}.`;
        return {
          ok: false,
          error,
          ...this.getStatus(),
        };
      }
      const regOk = registrar.register(candidate, onTrigger);
      if (!regOk) {
        const error = `${candidate} could not be registered (another app may own this hotkey). Kept ${this.accelerator}.`;
        return {
          ok: false,
          error,
          ...this.getStatus(),
        };
      }
    } catch (err) {
      const msg =
        err instanceof Error && err.message
          ? err.message
          : `Failed to register ${candidate}.`;
      const error = `${msg} Kept ${this.accelerator}.`;
      return {
        ok: false,
        error,
        ...this.getStatus(),
      };
    }

    // New registration succeeded: now safely unregister the previous shortcut and switch state
    const previousAccelerator = this.accelerator;
    const wasRegistered = this.registered;
    if (wasRegistered && previousAccelerator !== candidate) {
      try {
        registrar.unregister(previousAccelerator);
      } catch {
        // Ignore teardown errors after new shortcut is active
      }
    }
    this.accelerator = candidate;
    this.registered = true;
    this.conflict = false;
    this.lastError = null;
    return {
      ok: true,
      error: null,
      ...this.getStatus(),
    };
  }

  sync(enabled: boolean, registrar: ShortcutRegistrar, onTrigger: () => void): {
    shortcut: string;
    shortcutRegistered: boolean;
    shortcutConflict: boolean;
    shortcutError: string | null;
  } {
    if (!enabled) {
      if (this.registered) {
        try {
          registrar.unregister(this.accelerator);
        } catch {
          // Ignore teardown errors
        }
      }
      this.registered = false;
      this.conflict = false;
      this.lastError = null;
      return this.getStatus();
    }

    if (this.registered) {
      return this.getStatus();
    }

    try {
      if (registrar.isRegistered(this.accelerator)) {
        this.registered = false;
        this.conflict = true;
        this.lastError = `${this.accelerator} is already registered by another app.`;
        return this.getStatus();
      }
      const ok = registrar.register(this.accelerator, onTrigger);
      this.registered = Boolean(ok);
      this.conflict = !ok;
      this.lastError = ok
        ? null
        : `${this.accelerator} could not be registered (another app may own this hotkey).`;
    } catch (err) {
      this.registered = false;
      this.conflict = true;
      this.lastError =
        err instanceof Error && err.message
          ? err.message
          : `Failed to register ${this.accelerator}.`;
    }
    return this.getStatus();
  }

  getStatus(): {
    shortcut: string;
    shortcutRegistered: boolean;
    shortcutConflict: boolean;
    shortcutError: string | null;
  } {
    return {
      shortcut: this.accelerator,
      shortcutRegistered: this.registered,
      shortcutConflict: this.conflict,
      shortcutError: this.lastError,
    };
  }
}
