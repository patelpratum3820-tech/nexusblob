import React, { useEffect, useRef, useState } from 'react';
import {
  AudioLines,
  Copy,
  MessageSquare,
  Mic,
  MicOff,
  Settings,
  Sparkles,
  Square,
  Trash2,
  Volume2,
} from 'lucide-react';
import { api } from '../../services/api';
import { readVoiceSilenceSec, usePushToTalk } from '../../hooks/usePushToTalk';
import { VoiceStatus } from '../../types';
import { LiquidAcousticRibbon } from './LiquidAcousticRibbon';

interface VoiceStudioViewProps {
  onSendToChat: (text: string) => void;
  onOpenSettings: () => void;
}

export const VoiceStudioView: React.FC<VoiceStudioViewProps> = ({
  onSendToChat,
  onOpenSettings,
}) => {
  const [voiceStatus, setVoiceStatus] = useState<VoiceStatus | null>(null);
  const [transcript, setTranscript] = useState('');
  const [statusError, setStatusError] = useState<string | null>(null);
  const [statusNote, setStatusNote] = useState<string | null>(null);
  const [speaking, setSpeaking] = useState(false);
  const [isAskingAi, setIsAskingAi] = useState(false);
  const [autoSpeakAfterTalk, setAutoSpeakAfterTalk] = useState(true);
  const [silenceSec, setSilenceSec] = useState<number>(() => readVoiceSilenceSec());
  const [aiReply, setAiReply] = useState<{ text: string; model?: string } | null>(null);
  const [voiceTurns, setVoiceTurns] = useState<Array<{ role: 'user' | 'assistant'; content: string }>>([]);
  const transcriptRef = useRef<HTMLTextAreaElement | null>(null);
  const voiceConvIdRef = useRef<string | null>(null);

  const persistVoiceTurn = async (userText: string, assistantText: string, modelName: string, provider: string) => {
    try {
      let convId = voiceConvIdRef.current;
      if (!convId) {
        const created = await api.conversations.create('Voice Studio', undefined, modelName);
        convId = created?.id || null;
        voiceConvIdRef.current = convId;
      }
      if (!convId) return;
      await api.conversations.appendMessage(convId, {
        role: 'user',
        content: userText,
      });
      await api.conversations.appendMessage(convId, {
        role: 'assistant',
        content: assistantText,
        model_name: modelName,
        provider,
        status: 'completed',
      });
    } catch (_) {}
  };

  useEffect(() => {
    const syncSilence = () => setSilenceSec(readVoiceSilenceSec());
    window.addEventListener('focus', syncSilence);
    return () => window.removeEventListener('focus', syncSilence);
  }, []);

  useEffect(() => {
    let mounted = true;
    api.voice
      .status()
      .then((res) => {
        if (mounted) setVoiceStatus(res);
      })
      .catch(() => {});
    return () => {
      mounted = false;
    };
  }, []);

  const speakText = async (text: string) => {
    const clean = text.trim();
    if (!clean) return;
    setStatusError(null);
    setSpeaking(true);
    try {
      const res = await api.voice.speak(clean, 'main_chat', true);
      if (!res.started) {
        setSpeaking(false);
        setStatusError(res.reason || 'TTS playback was not started. Enable Voice in Settings if it is OFF.');
      } else {
        setTimeout(() => setSpeaking(false), Math.min(20000, Math.max(4000, clean.length * 80)));
      }
    } catch (err) {
      setSpeaking(false);
      setStatusError(err instanceof Error ? err.message : 'TTS playback unavailable');
    }
  };

  const handleAskAiAndSpeak = async (overrideText?: string) => {
    const question = (overrideText ?? transcript).trim();
    if (!question || isAskingAi) {
      if (!question) setStatusError('Speak with Push to Talk or type a question first.');
      return;
    }
    setStatusError(null);
    setStatusNote('Asking NexusBlob AI...');
    setIsAskingAi(true);
    try {
      // Route spoken commands ("open spotify and play ...", "open youtube ...", "scroll down")
      // through the unified Rust orchestrator first, just like Chat.
      try {
        const orch = await api.orchestrator.run(question, { inputSource: 'user_typed' });
        if (orch?.handled) {
          const actionReply = String(orch.reply || 'Done.').trim();
          if (orch.layer === 'desktop_input' && orch.computer_command) {
            await api.computer.act(orch.computer_command);
          }
          const modelTag = orch.layer === 'desktop_input' ? 'Win32 Input' : 'Orchestrator';
          setAiReply({ text: actionReply, model: modelTag });
          await persistVoiceTurn(question, actionReply, modelTag, 'orchestrator');
          setStatusNote(orch.ok ? 'Done — speaking...' : 'Notice — speaking...');
          await speakText(actionReply);
          setStatusNote('Done.');
          return;
        }
      } catch (_) {
        // Fall through cleanly to normal AI voice chat if action router is unavailable
      }

      const nextHistory = [...voiceTurns.slice(-8), { role: 'user' as const, content: question }];
      const res = await api.ai.chat(nextHistory);
      const replyText = String(res?.reply || res?.message || res?.content || '').trim();
      if (!replyText) {
        setStatusError('AI returned an empty reply. Check your selected model in Settings.');
        setStatusNote(null);
        return;
      }
      const modelTag = typeof res?.model === 'string' ? res.model : undefined;
      setAiReply({ text: replyText, model: modelTag });
      setVoiceTurns([...nextHistory, { role: 'assistant', content: replyText }]);
      await persistVoiceTurn(question, replyText, modelTag || 'local', 'ollama');
      setStatusNote('Answer ready — speaking aloud...');
      await speakText(replyText);
      setStatusNote('Done.');
    } catch (err) {
      setStatusNote(null);
      setStatusError(err instanceof Error ? err.message : 'Could not get an AI response.');
    } finally {
      setIsAskingAi(false);
    }
  };

  const ptt = usePushToTalk({
    silenceTimeoutMs: silenceSec * 1000,
    onTranscript: (text) => {
      setStatusError(null);
      // Replace the previous transcript automatically so the user never has to click Clear.
      const clean = text.trim();
      setTranscript(clean);
      setStatusNote('Transcribed audio to text.');
      setTimeout(() => transcriptRef.current?.focus(), 30);
      if (autoSpeakAfterTalk && clean) {
        void handleAskAiAndSpeak(clean);
      }
    },
    onError: (err) => {
      setStatusNote(null);
      setStatusError(err);
    },
  });

  const handleTestSpeak = async () => {
    const sample = transcript.trim() || 'NexusBlob local offline voice engine is ready.';
    await speakText(sample);
  };

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="max-w-4xl mx-auto space-y-5">
        <div className="glass-card rounded-[24px] p-6 space-y-6">
          <div className="flex items-center justify-between flex-wrap gap-3">
            <div>
              <div className="flex items-center gap-2 text-spatial-ink">
                <AudioLines className="w-5 h-5 text-spatial-teal" />
                <h2 className="text-lg font-semibold">Voice Studio</h2>
              </div>
              <p className="text-xs text-spatial-muted mt-0.5">
                Push-to-Talk offline transcription, direct AI voice answers, and local TTS playback. Double-click MINI BLOB or press{' '}
                <span className="font-mono">Alt+Shift+V</span> anywhere.
              </p>
            </div>

            <button
              type="button"
              onClick={onOpenSettings}
              className="px-3.5 py-1.5 rounded-full vision-field text-xs font-medium text-spatial-ink hover:opacity-80 inline-flex items-center gap-1.5"
            >
              <Settings className="w-3.5 h-3.5" />
              <span>Voice Profiles &amp; Settings</span>
            </button>
          </div>

          <div className="rounded-[24px] vision-field p-7 flex flex-col items-center justify-center gap-5 min-h-[250px]">
            <div className="flex items-center gap-2 px-3 py-1 rounded-full vision-pill text-[11px] font-medium text-spatial-ink">
              <span
                className={`w-2 h-2 rounded-full ${
                  ptt.isRecording
                    ? 'bg-spatial-red-fill animate-pulse'
                    : ptt.isTranscribing || isAskingAi
                    ? 'bg-spatial-amber animate-pulse'
                    : voiceStatus?.voice_enabled
                    ? 'bg-spatial-green'
                    : 'bg-spatial-muted'
                }`}
              />
              <span>
                {ptt.isRecording
                  ? 'Recording Push-to-Talk (16 kHz)...'
                  : ptt.isTranscribing
                  ? 'Transcribing audio to text...'
                  : isAskingAi
                  ? 'Thinking & preparing voice answer...'
                  : speaking
                  ? 'Speaking answer aloud...'
                  : voiceStatus?.voice_enabled
                  ? `Voice Ready · ${voiceStatus.settings?.voice_profile || 'default'}`
                  : 'Voice is OFF (Enable in Settings or click Record)'}
              </span>
            </div>

            <LiquidAcousticRibbon
              size="studio"
              variant="light"
              active={ptt.isRecording || speaking || isAskingAi}
              useLiveMic={ptt.isRecording}
            />

            <div className="flex items-center gap-2.5 flex-wrap justify-center">
              <button
                type="button"
                onClick={() => {
                  if (!ptt.isRecording) {
                    setTranscript('');
                    setStatusError(null);
                  }
                  ptt.toggleRecording();
                }}
                disabled={ptt.isTranscribing || isAskingAi}
                className={`px-5 py-2.5 rounded-full text-xs font-semibold flex items-center gap-2 transition-opacity disabled:opacity-50 ${
                  ptt.isRecording
                    ? 'bg-spatial-red-fill text-white'
                    : 'bg-spatial-ink text-spatial-inv hover:opacity-90'
                }`}
              >
                {ptt.isRecording ? <MicOff className="w-4 h-4" /> : <Mic className="w-4 h-4" />}
                <span>{ptt.isRecording ? 'Stop & Transcribe' : 'Push to Talk'}</span>
              </button>

              {ptt.isRecording && (
                <button
                  type="button"
                  onClick={() => {
                    ptt.cancelRecording();
                    setStatusError(null);
                    setStatusNote('Recording cancelled.');
                  }}
                  className="px-4 py-2.5 rounded-full vision-pill text-spatial-red text-xs font-semibold flex items-center gap-1.5 hover:opacity-85 transition-opacity"
                  title="Discard this recording without running any command"
                >
                  <Square className="w-3.5 h-3.5" />
                  <span>Cancel</span>
                </button>
              )}

              <button
                type="button"
                disabled={!transcript.trim() || isAskingAi || ptt.isRecording}
                onClick={() => void handleAskAiAndSpeak()}
                className="px-4 py-2.5 rounded-full bg-spatial-blue text-white text-xs font-semibold flex items-center gap-1.5 hover:opacity-90 disabled:opacity-45 transition-opacity"
              >
                <MessageSquare className="w-3.5 h-3.5" />
                <span>{isAskingAi ? 'Thinking...' : 'Ask AI & Speak'}</span>
              </button>

              <button
                type="button"
                onClick={() => void handleTestSpeak()}
                className="px-4 py-2.5 rounded-full vision-pill text-spatial-ink text-xs font-medium flex items-center gap-1.5 hover:opacity-85"
              >
                <Volume2 className="w-3.5 h-3.5 text-spatial-teal" />
                <span>{speaking ? 'Speaking...' : 'Read Aloud'}</span>
              </button>

              {speaking && (
                <button
                  type="button"
                  onClick={() => {
                    void api.voice.stop().catch(() => {});
                    setSpeaking(false);
                  }}
                  className="px-4 py-2.5 rounded-full vision-pill text-spatial-red text-xs font-medium flex items-center gap-1.5"
                >
                  <Square className="w-3 h-3 fill-current" />
                  <span>Stop Audio</span>
                </button>
              )}

              <button
                type="button"
                disabled={!transcript.trim()}
                onClick={() => {
                  const text = transcript.trim();
                  if (!text) return;
                  setTranscript('');
                  onSendToChat(text);
                }}
                className="px-4 py-2.5 rounded-full vision-pill text-spatial-ink text-xs font-medium flex items-center gap-1.5 disabled:opacity-40"
              >
                <Sparkles className="w-3.5 h-3.5 text-spatial-teal" />
                <span>Send to Chat</span>
              </button>
            </div>

            <button
              type="button"
              onClick={() => setAutoSpeakAfterTalk((v) => !v)}
              aria-pressed={autoSpeakAfterTalk}
              className={`px-3 py-1 rounded-full text-[11px] font-medium border transition-colors ${
                autoSpeakAfterTalk
                  ? 'bg-spatial-blue/15 border-spatial-blue/40 text-spatial-blue'
                  : 'vision-pill text-spatial-muted hover:text-spatial-ink'
              }`}
            >
              {autoSpeakAfterTalk
                ? `Auto Ask AI & Speak: ON (auto-stops after ${silenceSec}s silence)`
                : `Auto Ask AI & Speak: OFF (auto-stops after ${silenceSec}s silence)`}
            </button>
          </div>

          {statusError && (
            <div className="rounded-2xl border border-amber-500/35 bg-amber-500/10 px-4 py-2.5 text-xs text-spatial-amber" role="alert">
              {statusError}
            </div>
          )}

          {statusNote && !statusError && (
            <div className="text-[11px] font-medium text-spatial-teal px-1" aria-live="polite">
              {statusNote}
            </div>
          )}

          <div className="space-y-2">
            <div className="flex items-center justify-between gap-2">
              <label htmlFor="voice-studio-transcript" className="text-xs font-semibold text-spatial-ink">
                Transcript (Audio → Text)
              </label>
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={!transcript.trim()}
                  onClick={() => {
                    void navigator.clipboard?.writeText(transcript).catch(() => {});
                    setStatusNote('Transcript copied.');
                  }}
                  className="px-2.5 py-1 rounded-full vision-field text-[11px] text-spatial-ink inline-flex items-center gap-1 disabled:opacity-40"
                >
                  <Copy className="w-3 h-3" />
                  <span>Copy</span>
                </button>
                <button
                  type="button"
                  disabled={!transcript.trim()}
                  onClick={() => {
                    setTranscript('');
                    setStatusNote(null);
                  }}
                  className="px-2.5 py-1 rounded-full vision-field text-[11px] text-spatial-red inline-flex items-center gap-1 disabled:opacity-40"
                >
                  <Trash2 className="w-3 h-3" />
                  <span>Clear</span>
                </button>
              </div>
            </div>
            <textarea
              id="voice-studio-transcript"
              ref={transcriptRef}
              rows={3}
              value={transcript}
              onChange={(e) => setTranscript(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
                  e.preventDefault();
                  void handleAskAiAndSpeak();
                }
              }}
              placeholder="Captured speech appears here — or type a question and click Ask AI & Speak..."
              className="w-full rounded-2xl vision-field p-3.5 text-sm text-spatial-ink placeholder:text-spatial-muted focus:outline-none resize-none"
            />
          </div>

          {aiReply && (
            <div className="rounded-2xl vision-field border border-spatial-blue/25 p-4 space-y-2.5">
              <div className="flex items-center justify-between gap-2 flex-wrap">
                <div className="flex items-center gap-2 text-xs font-semibold text-spatial-ink">
                  <Volume2 className="w-4 h-4 text-spatial-teal" />
                  <span>AI Voice Reply</span>
                  {aiReply.model && (
                    <span className="font-mono text-[10.5px] font-normal text-spatial-muted px-2 py-0.5 rounded-full vision-pill">
                      {aiReply.model}
                    </span>
                  )}
                </div>
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => void speakText(aiReply.text)}
                    className="px-3 py-1 rounded-full vision-pill text-[11px] font-medium text-spatial-ink inline-flex items-center gap-1"
                  >
                    <Volume2 className="w-3 h-3 text-spatial-teal" />
                    <span>Replay</span>
                  </button>
                  {speaking && (
                    <button
                      type="button"
                      onClick={() => {
                        void api.voice.stop().catch(() => {});
                        setSpeaking(false);
                      }}
                      className="px-3 py-1 rounded-full vision-pill text-[11px] font-medium text-spatial-red inline-flex items-center gap-1"
                    >
                      <Square className="w-3 h-3 fill-current" />
                      <span>Stop</span>
                    </button>
                  )}
                </div>
              </div>
              <p className="text-sm text-spatial-ink whitespace-pre-wrap leading-relaxed select-text">
                {aiReply.text}
              </p>
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
