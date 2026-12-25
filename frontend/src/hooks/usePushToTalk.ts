import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../services/api';

/**
 * Downsample arbitrary WebAudio PCM float samples cleanly to 16 kHz mono 16-bit WAV.
 * Pure TypeScript so local faster-whisper requires zero external ffmpeg binaries.
 */
export function encodeMonoWav16k(chunks: Float32Array[], sourceSampleRate: number): Blob {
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
  if (sourceSampleRate !== targetRate && sourceSampleRate > 0) {
    const ratio = sourceSampleRate / targetRate;
    const outLen = Math.max(1, Math.floor(merged.length / ratio));
    const resampled = new Float32Array(outLen);
    for (let i = 0; i < outLen; i++) {
      const srcIdx = Math.min(merged.length - 1, Math.floor(i * ratio));
      resampled[i] = merged[srcIdx];
    }
    samples = resampled;
  }

  const buffer = new ArrayBuffer(44 + samples.length * 2);
  const view = new DataView(buffer);
  const writeString = (pos: number, str: string) => {
    for (let i = 0; i < str.length; i++) {
      view.setUint8(pos + i, str.charCodeAt(i));
    }
  };

  writeString(0, 'RIFF');
  view.setUint32(4, 36 + samples.length * 2, true);
  writeString(8, 'WAVE');
  writeString(12, 'fmt ');
  view.setUint32(16, 16, true); // PCM
  view.setUint16(20, 1, true); // linear PCM
  view.setUint16(22, 1, true); // mono
  view.setUint32(24, targetRate, true);
  view.setUint32(28, targetRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  writeString(36, 'data');
  view.setUint32(40, samples.length * 2, true);

  let dataPos = 44;
  for (let i = 0; i < samples.length; i++) {
    const clamped = Math.max(-1, Math.min(1, samples[i]));
    view.setInt16(dataPos, clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff, true);
    dataPos += 2;
  }
  return new Blob([buffer], { type: 'audio/wav' });
}

interface UsePushToTalkOptions {
  onTranscript: (text: string) => void;
  onError?: (message: string) => void;
  /** Optional silence duration (ms) after speech is detected before auto-stopping (e.g. 5000). */
  silenceTimeoutMs?: number;
}

const SPEECH_RMS_THRESHOLD = 0.015;
export const VOICE_SILENCE_STORAGE_KEY = 'nexus_voice_silence_sec';

export function readVoiceSilenceSec(): number {
  try {
    const raw = window.localStorage.getItem(VOICE_SILENCE_STORAGE_KEY);
    const parsed = raw ? Number(raw) : 5;
    if (Number.isFinite(parsed)) {
      return Math.max(1, Math.min(5, Math.round(parsed)));
    }
  } catch (_) {}
  return 5;
}

export function saveVoiceSilenceSec(sec: number): number {
  const clamped = Math.max(1, Math.min(5, Math.round(sec)));
  try {
    window.localStorage.setItem(VOICE_SILENCE_STORAGE_KEY, String(clamped));
  } catch (_) {}
  return clamped;
}

/**
 * Explicit Push-to-Talk microphone capture hook.
 * Zero passive background listening: opens hardware mic strictly between start() and stop(),
 * immediately releases MediaStreamTracks, and interrupts active TTS playback (barge-in).
 */
export function usePushToTalk({ onTranscript, onError, silenceTimeoutMs = 0 }: UsePushToTalkOptions) {
  const [isRecording, setIsRecording] = useState(false);
  const [isTranscribing, setIsTranscribing] = useState(false);
  const streamRef = useRef<MediaStream | null>(null);
  const audioCtxRef = useRef<AudioContext | null>(null);
  const processorRef = useRef<ScriptProcessorNode | null>(null);
  const sourceRef = useRef<MediaStreamAudioSourceNode | null>(null);
  const chunksRef = useRef<Float32Array[]>([]);
  const sampleRateRef = useRef<number>(16000);
  const recordingRef = useRef(false);
  const hasSpokenRef = useRef(false);
  const lastSpeechAtRef = useRef<number>(0);
  const stopRef = useRef<() => Promise<void>>(async () => {});

  const releaseAudioHardware = useCallback(() => {
    try {
      processorRef.current?.disconnect();
    } catch (_) {}
    try {
      sourceRef.current?.disconnect();
    } catch (_) {}
    processorRef.current = null;
    sourceRef.current = null;

    if (audioCtxRef.current && audioCtxRef.current.state !== 'closed') {
      void audioCtxRef.current.close().catch(() => {});
    }
    audioCtxRef.current = null;

    if (streamRef.current) {
      streamRef.current.getTracks().forEach((track) => {
        try {
          track.stop();
        } catch (_) {}
      });
      streamRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      recordingRef.current = false;
      releaseAudioHardware();
    };
  }, [releaseAudioHardware]);

  const startRecording = useCallback(async () => {
    if (recordingRef.current || isTranscribing) return;
    try {
      // Immediate barge-in: stop active NEXUS speech as soon as user triggers Mic
      void api.voice.stop().catch(() => {});

      if (!navigator?.mediaDevices?.getUserMedia) {
        onError?.('Microphone capture is unavailable in this environment.');
        return;
      }

      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const AudioCtx = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
      const ctx = new AudioCtx();
      const src = ctx.createMediaStreamSource(stream);
      const proc = ctx.createScriptProcessor(4096, 1, 1);

      chunksRef.current = [];
      hasSpokenRef.current = false;
      lastSpeechAtRef.current = Date.now();
      sampleRateRef.current = ctx.sampleRate || 16000;
      proc.onaudioprocess = (ev) => {
        if (!recordingRef.current) return;
        const ch = ev.inputBuffer.getChannelData(0);
        chunksRef.current.push(new Float32Array(ch));

        if (silenceTimeoutMs > 0) {
          let sumSq = 0;
          for (let i = 0; i < ch.length; i++) {
            sumSq += ch[i] * ch[i];
          }
          const rms = Math.sqrt(sumSq / Math.max(1, ch.length));
          const now = Date.now();
          if (rms >= SPEECH_RMS_THRESHOLD) {
            hasSpokenRef.current = true;
            lastSpeechAtRef.current = now;
          } else if (hasSpokenRef.current && now - lastSpeechAtRef.current >= silenceTimeoutMs) {
            void stopRef.current();
          }
        }
      };

      src.connect(proc);
      proc.connect(ctx.destination);

      streamRef.current = stream;
      audioCtxRef.current = ctx;
      sourceRef.current = src;
      processorRef.current = proc;
      recordingRef.current = true;
      setIsRecording(true);
    } catch (err) {
      releaseAudioHardware();
      recordingRef.current = false;
      setIsRecording(false);
      onError?.(err instanceof Error ? err.message : 'Microphone permission denied.');
    }
  }, [isTranscribing, onError, releaseAudioHardware]);

  const stopAndTranscribe = useCallback(async () => {
    if (!recordingRef.current) return;
    recordingRef.current = false;
    setIsRecording(false);

    const captured = chunksRef.current.slice();
    const rate = sampleRateRef.current;
    chunksRef.current = [];
    releaseAudioHardware();

    if (captured.length === 0) return;

    setIsTranscribing(true);
    try {
      const wavBlob = encodeMonoWav16k(captured, rate);
      const res = await api.voice.transcribe(wavBlob, 'push_to_talk.wav', 'en');
      const text = (res.text || '').trim();
      if (text) {
        onTranscript(text);
      } else {
        onError?.('No speech detected in Push-to-Talk clip.');
      }
    } catch (err) {
      onError?.(err instanceof Error ? err.message : 'Speech transcription failed.');
    } finally {
      setIsTranscribing(false);
    }
  }, [onError, onTranscript, releaseAudioHardware]);

  useEffect(() => {
    stopRef.current = stopAndTranscribe;
  }, [stopAndTranscribe]);

  const cancelRecording = useCallback(() => {
    if (!recordingRef.current) return;
    recordingRef.current = false;
    hasSpokenRef.current = false;
    chunksRef.current = [];
    setIsRecording(false);
    releaseAudioHardware();
  }, [releaseAudioHardware]);

  const toggleRecording = useCallback(() => {
    if (recordingRef.current) {
      void stopAndTranscribe();
    } else {
      void startRecording();
    }
  }, [startRecording, stopAndTranscribe]);

  return {
    isRecording,
    isTranscribing,
    startRecording,
    stopAndTranscribe,
    cancelRecording,
    toggleRecording,
  };
}
