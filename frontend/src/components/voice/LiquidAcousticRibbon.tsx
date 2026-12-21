import React, { useEffect, useRef } from 'react';

interface LiquidAcousticRibbonProps {
  active?: boolean;
  /** Optional external 0..1 audio level from a custom voice engine */
  audioLevel?: number;
  /** Optional legacy intensity cap when simulating */
  intensity?: number;
  /** Enable real microphone Web Audio reactivity when active */
  useLiveMic?: boolean;
  size?: 'island' | 'composer' | 'studio';
  variant?: 'dark' | 'light' | 'warm-night';
  className?: string;
}

/**
 * #1 Liquid Glass Acoustic Ribbon — True Voice-Reactive Mode
 * - Silent / paused: calm near-flat translucent hairline
 * - Active: measures live microphone RMS volume via Web Audio AnalyserNode
 *   (or accepts external audioLevel prop), with a natural speech-cadence fallback
 *   so it never looks like constant 100% high-bass audio when nobody is speaking.
 */
export const LiquidAcousticRibbon: React.FC<LiquidAcousticRibbonProps> = ({
  active = false,
  audioLevel,
  useLiveMic = true,
  size = 'studio',
  variant = 'dark',
  className = '',
}) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const externalLevelRef = useRef<number | undefined>(audioLevel);
  externalLevelRef.current = audioLevel;

  const dimensions =
    size === 'island'
      ? { width: 58, height: 24 }
      : size === 'composer'
      ? { width: 136, height: 32 }
      : { width: 280, height: 84 };

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;
    canvas.width = dimensions.width * dpr;
    canvas.height = dimensions.height * dpr;
    ctx.scale(dpr, dpr);

    let rafId = 0;
    let phase = 0;
    let currentAmp = 0.04;
    let speechClock = 0;

    // Optional live Web Audio mic stream when active
    let audioCtx: AudioContext | null = null;
    let analyser: AnalyserNode | null = null;
    let dataArray: Uint8Array<ArrayBuffer> | null = null;
    let micStream: MediaStream | null = null;
    let micReady = false;
    let cancelled = false;

    if (active && useLiveMic && typeof navigator !== 'undefined' && navigator.mediaDevices?.getUserMedia) {
      navigator.mediaDevices
        .getUserMedia({ audio: true })
        .then((stream) => {
          if (cancelled) {
            stream.getTracks().forEach((t) => t.stop());
            return;
          }
          micStream = stream;
          const AudioCtx = window.AudioContext || (window as any).webkitAudioContext;
          if (!AudioCtx) return;
          audioCtx = new AudioCtx();
          const source = audioCtx.createMediaStreamSource(stream);
          analyser = audioCtx.createAnalyser();
          analyser.fftSize = 256;
          analyser.smoothingTimeConstant = 0.78;
          source.connect(analyser);
          dataArray = new Uint8Array(new ArrayBuffer(analyser.frequencyBinCount));
          micReady = true;
        })
        .catch(() => {
          // Permission declined or no mic device — stay gracefully on natural cadence
          micReady = false;
        });
    }

    const getTargetAmplitude = (): number => {
      if (!active) return 0.04; // Calm quiet hairline when paused/idle

      if (typeof externalLevelRef.current === 'number') {
        return Math.max(0.05, Math.min(1, externalLevelRef.current));
      }

      if (micReady && analyser && dataArray) {
        analyser.getByteTimeDomainData(dataArray);
        let sumSq = 0;
        for (let i = 0; i < dataArray.length; i++) {
          const centered = (dataArray[i] - 128) / 128;
          sumSq += centered * centered;
        }
        const rms = Math.sqrt(sumSq / dataArray.length);
        // Dead-zone noise floor so quiet room stays calm & flat (~0.05)
        const gated = Math.max(0, rms - 0.015) * 4.8;
        return Math.max(0.05, Math.min(1, gated));
      }

      // Natural human speech cadence fallback (syllables + quiet pauses, never constant high-bass)
      speechClock += 0.045;
      const phraseGate = Math.sin(speechClock * 0.65) > -0.2 ? 1 : 0.15;
      const syllable =
        0.22 +
        0.38 * Math.abs(Math.sin(speechClock * 1.9)) * Math.abs(Math.cos(speechClock * 0.85));
      return Math.max(0.06, syllable * phraseGate);
    };

    const drawRibbon = () => {
      const w = dimensions.width;
      const h = dimensions.height;
      const midY = h / 2;

      const targetAmp = getTargetAmplitude();
      // Fast attack, smooth release
      const lerpSpeed = targetAmp > currentAmp ? 0.24 : 0.1;
      currentAmp += (targetAmp - currentAmp) * lerpSpeed;
      phase += active ? 0.055 + currentAmp * 0.05 : 0.01;

      ctx.clearRect(0, 0, w, h);

      const strands =
        variant === 'light'
          ? [
              { freq: 2.1, speed: 1.0, ampScale: 1.0, alpha: active ? 0.92 : 0.42, width: size === 'studio' ? 2.2 : 1.5, color: '#0071A4' },
              { freq: 3.0, speed: -0.75, ampScale: 0.72, alpha: active ? 0.78 : 0.25, width: size === 'studio' ? 1.6 : 1.15, color: '#0EA5E9' },
              { freq: 1.6, speed: 0.55, ampScale: 0.52, alpha: active ? 0.6 : 0.2, width: 1.1, color: '#6366F1' },
            ]
          : variant === 'warm-night'
          ? [
              { freq: 2.1, speed: 1.0, ampScale: 1.0, alpha: active ? 0.9 : 0.45, width: size === 'studio' ? 2.0 : 1.5, color: '#E2B76B' },
              { freq: 3.0, speed: -0.75, ampScale: 0.72, alpha: active ? 0.68 : 0.25, width: size === 'studio' ? 1.5 : 1.15, color: '#D4A373' },
              { freq: 1.6, speed: 0.55, ampScale: 0.52, alpha: active ? 0.5 : 0.18, width: 1.0, color: '#E4E4E7' },
            ]
          : [
              { freq: 2.1, speed: 1.0, ampScale: 1.0, alpha: active ? 0.92 : 0.45, width: size === 'studio' ? 2.0 : 1.5, color: '#7DD3FC' },
              { freq: 3.0, speed: -0.75, ampScale: 0.72, alpha: active ? 0.72 : 0.22, width: size === 'studio' ? 1.5 : 1.15, color: '#38BDF8' },
              { freq: 1.6, speed: 0.55, ampScale: 0.52, alpha: active ? 0.58 : 0.18, width: 1.0, color: '#E0F2FE' },
            ];

      strands.forEach((strand, idx) => {
        ctx.save();
        ctx.beginPath();

        const maxAmp = h * 0.36 * currentAmp * strand.ampScale;

        for (let x = 0; x <= w; x += 2) {
          const normX = x / w;
          const envelope = Math.pow(Math.sin(normX * Math.PI), 1.45);
          const wave1 = Math.sin(normX * Math.PI * 2 * strand.freq + phase * strand.speed + idx * 0.9);
          const wave2 = Math.cos(normX * Math.PI * 3.1 - phase * 0.75 + idx);
          const y = midY + (wave1 * 0.72 + wave2 * 0.28) * maxAmp * envelope;

          if (x === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }

        const grad = ctx.createLinearGradient(0, 0, w, 0);
        if (variant === 'light') {
          grad.addColorStop(0, 'rgba(0, 113, 164, 0)');
          grad.addColorStop(0.2, strand.color);
          grad.addColorStop(0.5, '#38BDF8');
          grad.addColorStop(0.8, strand.color);
          grad.addColorStop(1, 'rgba(0, 113, 164, 0)');
        } else if (variant === 'warm-night') {
          grad.addColorStop(0, 'rgba(226, 183, 107, 0)');
          grad.addColorStop(0.2, strand.color);
          grad.addColorStop(0.5, '#F5E6CC');
          grad.addColorStop(0.8, strand.color);
          grad.addColorStop(1, 'rgba(226, 183, 107, 0)');
        } else {
          grad.addColorStop(0, 'rgba(56, 189, 248, 0)');
          grad.addColorStop(0.2, strand.color);
          grad.addColorStop(0.5, '#E0F2FE');
          grad.addColorStop(0.8, strand.color);
          grad.addColorStop(1, 'rgba(56, 189, 248, 0)');
        }

        ctx.strokeStyle = grad;
        ctx.globalAlpha = strand.alpha;
        ctx.lineWidth = strand.width;
        ctx.stroke();

        if (idx === 0 && currentAmp > 0.12) {
          ctx.globalAlpha = 0.15;
          ctx.lineWidth = size === 'studio' ? 6 : 3.5;
          ctx.stroke();
        }
        ctx.restore();
      });

      if (active || currentAmp > 0.05) {
        rafId = requestAnimationFrame(drawRibbon);
      }
    };

    drawRibbon();
    return () => {
      cancelled = true;
      cancelAnimationFrame(rafId);
      micStream?.getTracks().forEach((t) => t.stop());
      audioCtx?.close().catch(() => {});
    };
  }, [active, useLiveMic, size, variant, dimensions.width, dimensions.height]);

  return (
    <canvas
      ref={canvasRef}
      style={{ width: dimensions.width, height: dimensions.height, maxWidth: '100%' }}
      className={`pointer-events-none select-none ${className}`}
    />
  );
};
