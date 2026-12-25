export type ModelRole = 'chat' | 'miniblob' | 'voice' | 'planning' | 'fast';

export type ModelRoleMap = Record<ModelRole, string>;

export const MODEL_ROLES_STORAGE_KEY = 'nexus_model_roles_v1';

export const DEFAULT_MODEL_ROLES: ModelRoleMap = {
  chat: 'qwen2.5:3b',
  miniblob: 'qwen2.5:3b',
  voice: 'qwen2.5:3b',
  planning: 'qwen3:4b',
  fast: 'gemma3:1b',
};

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
  return readModelRoles()[role] || DEFAULT_MODEL_ROLES[role];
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
