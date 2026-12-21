/**
 * Vision & Multimodal Capability Contract for MINI BLOB (Batch 5 — Local Vision Intelligence).
 *
 * Strict capability boundaries:
 * - `ollamaCallsAllowed: true`: authorizes ONLY explicit user-initiated vision inference via
 *   the validated FastAPI backend pipeline (`POST /api/ai/vision/ask`). Zero background capture
 *   or silent inference.
 * - `modelLoadingAllowed: true`: authorizes ONLY explicit user-confirmed local model downloads,
 *   updates, and hardware-admitted loading via `AIProviderFactory` & `ResourceManager`. Zero
 *   automatic downloads.
 * - `cameraSupported: false`: camera access remains permanently disabled.
 */

export interface VisionCapabilityStatus {
  readonly phase: 3;
  readonly screenCaptureSupported: true;
  readonly continuousCaptureAllowed: false;
  readonly permanentStorageByDefault: false;
  readonly cameraSupported: false;
  readonly ollamaCallsAllowed: true;
  readonly modelLoadingAllowed: true;
  readonly explicitConsentRequired: true;
  readonly reason: string;
}

const BATCH_5_VISION_CAPABILITIES: VisionCapabilityStatus = Object.freeze({
  phase: 3,
  screenCaptureSupported: true,
  continuousCaptureAllowed: false,
  permanentStorageByDefault: false,
  cameraSupported: false,
  ollamaCallsAllowed: true,
  modelLoadingAllowed: true,
  explicitConsentRequired: true,
  reason:
    'User-initiated local screen vision analysis is active via FastAPI using hardware-admitted Ollama vision models and temporary RAM capture staging. Camera access, continuous capture, automatic model downloads, and action execution from screenshots remain disabled.',
});

export function getPhase1VisionCapabilities(): VisionCapabilityStatus {
  return BATCH_5_VISION_CAPABILITIES;
}

export function getVisionCapabilities(): VisionCapabilityStatus {
  return BATCH_5_VISION_CAPABILITIES;
}
