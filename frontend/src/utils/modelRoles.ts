export type ModelRole = 'chat' | 'miniblob' | 'voice' | 'planning' | 'fast';
export type ModelRoleMap = Record<ModelRole, string>;

export type ModelSlotName = 'router' | 'miniblob' | 'normal' | 'vision';

export interface SlotConfig {
  model: string;
  keep_alive: string;
  locked: boolean;
}

export interface VisionContract {
  on_demand_only: boolean;
  continuous_streaming_allowed: boolean;
  cannot_write_sqlite: boolean;
  must_pass_safety_gateway: boolean;
  untrusted_read_non_persistent: boolean;
}

export interface ModelSlotsConfig {
  router: SlotConfig;
  miniblob: SlotConfig;
  normal: SlotConfig;
  vision: SlotConfig;
  allow_model_swap: boolean;
  router_enabled: boolean;
  vision_contract: VisionContract;
}

export const MODEL_ROLES_STORAGE_KEY = 'nexus_model_roles_v1';
export const MODEL_SLOTS_STORAGE_KEY = 'nexus_model_slots_v1';
export const DEFAULT_KEEP_ALIVE = '5m';

export const DEFAULT_MODEL_ROLES: ModelRoleMap = {
  chat: 'qwen3:4b',
  miniblob: 'qwen3:4b',
  voice: 'qwen3:4b',
  planning: 'qwen3:4b',
  fast: 'gemma3:1b',
};

export const DEFAULT_MODEL_SLOTS: ModelSlotsConfig = {
  router: { model: 'gemma3:1b', keep_alive: DEFAULT_KEEP_ALIVE, locked: false },
  miniblob: { model: 'qwen3:4b', keep_alive: DEFAULT_KEEP_ALIVE, locked: false },
  normal: { model: 'qwen3:4b', keep_alive: DEFAULT_KEEP_ALIVE, locked: false },
  vision: { model: 'qwen3-vl:2b', keep_alive: DEFAULT_KEEP_ALIVE, locked: false },
  allow_model_swap: false,
  router_enabled: false,
  vision_contract: {
    on_demand_only: true,
    continuous_streaming_allowed: false,
    cannot_write_sqlite: true,
    must_pass_safety_gateway: true,
    untrusted_read_non_persistent: true,
  },
};

export const MODEL_SLOT_META: Array<{
  slot: ModelSlotName;
  label: string;
  description: string;
}> = [
  {
    slot: 'normal',
    label: 'Normal Slot',
    description: 'Docs, chat, and multi-step chains',
  },
  {
    slot: 'miniblob',
    label: 'MINI BLOB Slot',
    description: 'Voice Studio & quick floating actions',
  },
  {
    slot: 'router',
    label: 'Router Slot (Optional)',
    description: 'Fast selector only when Router & Swap are enabled',
  },
  {
    slot: 'vision',
    label: 'Vision Slot (On-Demand)',
    description: 'Screenshots & images only · non-persistent · no SQLite writes',
  },
];

export const MODEL_ROLE_META: Array<{
  role: ModelRole;
  label: string;
  description: string;
}> = [
  { role: 'chat', label: 'Normal Chat', description: 'Main conversation workspace' },
  { role: 'miniblob', label: 'MINI BLOB', description: 'Floating pill voice & chat replies' },
  { role: 'voice', label: 'Voice Studio', description: 'Push-to-Talk & spoken answers' },
  { role: 'planning', label: 'Planning', description: 'Multi-step task planning' },
  { role: 'fast', label: 'Fast Answer', description: 'Quick lightweight replies' },
];

export function readModelSlots(): ModelSlotsConfig {
  try {
    const raw = window.localStorage.getItem(MODEL_SLOTS_STORAGE_KEY);
    if (raw) {
      const p = JSON.parse(raw);
      if (p && typeof p === 'object') {
        const readSlot = (k: ModelSlotName): SlotConfig => ({
          model: String(p[k]?.model || DEFAULT_MODEL_SLOTS[k].model),
          keep_alive: String(p[k]?.keep_alive || DEFAULT_KEEP_ALIVE),
          locked: Boolean(p[k]?.locked),
        });
        return {
          router: readSlot('router'),
          miniblob: readSlot('miniblob'),
          normal: readSlot('normal'),
          vision: readSlot('vision'),
          allow_model_swap: Boolean(p.allow_model_swap),
          router_enabled: Boolean(p.router_enabled),
          vision_contract: { ...DEFAULT_MODEL_SLOTS.vision_contract },
        };
      }
    }
  } catch {
    // Fallback to defaults
  }
  const legacy = readModelRoles();
  return {
    router: { model: legacy.fast || DEFAULT_MODEL_SLOTS.router.model, keep_alive: DEFAULT_KEEP_ALIVE, locked: false },
    miniblob: { model: legacy.miniblob || DEFAULT_MODEL_SLOTS.miniblob.model, keep_alive: DEFAULT_KEEP_ALIVE, locked: false },
    normal: { model: legacy.planning || legacy.chat || DEFAULT_MODEL_SLOTS.normal.model, keep_alive: DEFAULT_KEEP_ALIVE, locked: false },
    vision: { ...DEFAULT_MODEL_SLOTS.vision },
    allow_model_swap: false,
    router_enabled: false,
    vision_contract: { ...DEFAULT_MODEL_SLOTS.vision_contract },
  };
}

export function getSlotConfig(slot: ModelSlotName): SlotConfig {
  return readModelSlots()[slot];
}

export function saveModelSlots(next: ModelSlotsConfig): ModelSlotsConfig {
  const normalized: ModelSlotsConfig = {
    ...next,
    vision_contract: { ...DEFAULT_MODEL_SLOTS.vision_contract },
  };
  try {
    window.localStorage.setItem(MODEL_SLOTS_STORAGE_KEY, JSON.stringify(normalized));
  } catch {
    // Ignore storage quota errors
  }
  // Keep legacy role map in sync for Electron MINI BLOB compatibility.
  saveModelRoles({
    chat: normalized.normal.model,
    planning: normalized.normal.model,
    miniblob: normalized.miniblob.model,
    voice: normalized.miniblob.model,
    fast: normalized.router.model,
  });
  return normalized;
}

export function readModelRoles(): ModelRoleMap {
  try {
    const raw = window.localStorage.getItem(MODEL_ROLES_STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (parsed && typeof parsed === 'object') {
        return {
          chat: String(parsed.chat || DEFAULT_MODEL_ROLES.chat),
          miniblob: String(parsed.miniblob || DEFAULT_MODEL_ROLES.miniblob),
          voice: String(parsed.voice || DEFAULT_MODEL_ROLES.voice),
          planning: String(parsed.planning || DEFAULT_MODEL_ROLES.planning),
          fast: String(parsed.fast || DEFAULT_MODEL_ROLES.fast),
        };
      }
    }
  } catch {
    // Fallback to defaults
  }
  return { ...DEFAULT_MODEL_ROLES };
}

export function getModelForRole(role: ModelRole): string {
  const slots = readModelSlots();
  if (role === 'miniblob' || role === 'voice') return slots.miniblob.model;
  if (role === 'fast') return slots.router.model;
  return slots.normal.model;
}

export function saveModelRoles(next: ModelRoleMap): ModelRoleMap {
  try {
    window.localStorage.setItem(MODEL_ROLES_STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage quota errors
  }
  try {
    const setter = (window.nexusAPI?.system as any)?.setModelRoles;
    if (typeof setter === 'function') {
      void setter(next);
    }
  } catch {
    // Ignore if running outside Electron
  }
  return next;
}
