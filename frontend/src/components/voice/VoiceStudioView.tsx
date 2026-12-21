import React, { useState } from 'react';
import { AudioLines, Mic, Sparkles, Square, Volume2 } from 'lucide-react';
import { LiquidAcousticRibbon } from './LiquidAcousticRibbon';

interface VoiceStudioViewProps {
  theme?: 'light' | 'dark';
  onSendToChat: (text: string) => void;
}

const TONE_MODES = [
  { id: 'warm', label: 'Warm & Supportive', desc: 'Empathetic pacing for human check-ins' },
  { id: 'calm', label: 'Calm Focus', desc: 'Minimal, clear answers while working' },
  { id: 'direct', label: 'Crisp & Direct', desc: 'Fast action-oriented voice replies' },
] as const;

export const VoiceStudioView: React.FC<VoiceStudioViewProps> = ({
  theme = 'light',
  onSendToChat,
}) => {
  const [isListening, setIsListening] = useState(false);
  const [selectedTone, setSelectedTone] = useState<'warm' | 'calm' | 'direct'>('warm');
  const [transcript, setTranscript] = useState(
    'Listening... summarize my morning emails and check if I have time before the 10:00 AM Design Review.'
  );

  const toggleVoice = () => {
    setIsListening((p) => !p);
  };

  return (
    <div className="h-full overflow-y-auto pr-1 space-y-4">
      <div className="glass-card rounded-[24px] p-6 space-y-6">
        <div
          style={{ '--stagger-i': 0 } as React.CSSProperties}
          className="content-cascade flex items-center justify-between flex-wrap gap-3"
        >
          <div>
            <div className="flex items-center gap-2 text-ink">
              <AudioLines className="w-5 h-5" />
              <h2 className="text-lg font-semibold">Voice Studio</h2>
            </div>
            <p className="text-xs text-ink-muted mt-0.5">
              Dedicated voice interface powered by the Liquid Glass Acoustic Ribbon. Ready for your custom local STT/TTS engine.
            </p>
          </div>

          <div className="flex items-center gap-1.5 bg-white/75 p-1 rounded-full border border-white">
            {TONE_MODES.map((t) => (
              <button
                key={t.id}
                onClick={() => setSelectedTone(t.id)}
                title={t.desc}
                className={`px-3 py-1.5 rounded-full text-xs font-medium transition-all ${
                  selectedTone === t.id
                    ? 'bg-obsidian text-white shadow-sm'
                    : 'text-ink-muted hover:text-ink'
                }`}
              >
                {t.label}
              </button>
            ))}
          </div>
        </div>

        {/* Central Spatial Glass Voice Stage */}
        <div
          style={{ '--stagger-i': 1 } as React.CSSProperties}
          className="content-cascade glint-card rounded-[26px] border border-white bg-gradient-to-br from-white/90 via-sky-50/70 to-white/85 dark:from-[#1f2127] dark:via-[#191a1f] dark:to-[#1d1e24] shadow-[0_18px_40px_-14px_rgba(17,19,23,0.12),inset_0_1px_0_rgba(255,255,255,0.95)] dark:shadow-[0_18px_40px_-14px_rgba(0,0,0,0.5)] p-8 flex flex-col items-center justify-center gap-6 min-h-[286px]"
        >
          <div className="flex items-center gap-2 px-3 py-1 rounded-full bg-white/90 border border-black/[0.08] text-[11px] font-medium text-ink shadow-sm">
            <span className={`w-2 h-2 rounded-full ${isListening ? 'bg-sky-500 animate-pulse' : 'bg-ink-subtle/50'}`} />
            <span>{isListening ? 'Voice Capture Active' : 'Standby'}</span>
          </div>

          <LiquidAcousticRibbon
            size="studio"
            variant={theme === 'dark' ? 'warm-night' : 'light'}
            active={isListening}
            intensity={0.9}
          />

          <div className="max-w-xl text-center space-y-2">
            <p className="text-sm font-medium text-ink leading-relaxed">{transcript}</p>
          </div>

          <div className="flex items-center gap-3 flex-wrap justify-center">
            <button
              onClick={toggleVoice}
              className={`px-5 py-2.5 rounded-full text-xs font-semibold flex items-center gap-2 transition-all ${
                isListening
                  ? 'bg-sky-600 text-white shadow-md shadow-sky-500/25'
                  : 'bg-obsidian text-white hover:bg-obsidian/90 shadow-sm'
              }`}
            >
              <Mic className="w-4 h-4" />
              {isListening ? 'Listening...' : 'Start Listening'}
            </button>

            <button
              onClick={() => setIsListening(false)}
              className="px-4 py-2.5 rounded-full bg-white hover:bg-black/[0.04] border border-black/10 text-ink text-xs font-medium flex items-center gap-1.5"
            >
              <Square className="w-3.5 h-3.5 fill-current" />
              Stop
            </button>

            <button
              onClick={() => onSendToChat(transcript)}
              className="px-4 py-2.5 rounded-full bg-white hover:bg-black/[0.04] border border-black/10 text-ink text-xs font-medium flex items-center gap-1.5"
            >
              <Sparkles className="w-3.5 h-3.5 text-icy-deep" />
              Send to Chat
            </button>
          </div>
        </div>

        {/* Editable Capture Preview */}
        <div
          style={{ '--stagger-i': 2 } as React.CSSProperties}
          className="content-cascade glint-card rounded-2xl bg-white/75 border border-white p-4 space-y-2"
        >
          <div className="flex items-center justify-between text-xs">
            <span className="font-semibold text-ink flex items-center gap-1.5">
              <Volume2 className="w-3.5 h-3.5 text-ink-muted" />
              Voice Transcript Buffer (Hooks directly into your custom Voice Engine)
            </span>
            <span className="font-mono text-[10px] text-ink-subtle">Tone: {selectedTone}</span>
          </div>
          <textarea
            value={transcript}
            onChange={(e) => setTranscript(e.target.value)}
            rows={2}
            className="w-full bg-white/80 rounded-xl border border-black/10 px-3 py-2 text-xs text-ink focus:outline-none focus:border-obsidian resize-none"
          />
        </div>
      </div>
    </div>
  );
};
