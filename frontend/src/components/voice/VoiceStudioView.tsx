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
import { getSlotConfig } from '../../utils/modelRoles';
import { VoiceStatus } from '../../types';
import { LiquidAcousticRibbon } from './LiquidAcousticRibbon';
import {
  ChainApprovalCard,
  ChainProposalPayload,
  isCloseAppCommand,
  looksLikeChainCommand,
  proposeChainRecipeFirst,
} from '../actions/ChainApprovalCard';

interface VoiceStudioViewProps {
  onSendToChat: (text: string) => void;
  onOpenSettings: () => void;
  autoStartRecording?: boolean;
  onAutoStartConsumed?: () => void;
}

export const VoiceStudioView: React.FC<VoiceStudioViewProps> = ({
  onSendToChat,
  onOpenSettings,
  autoStartRecording = false,
  onAutoStartConsumed,
}) => {
  const [voiceStatus, setVoiceStatus] = useState<VoiceStatus | null>(null);
  const [transcript, setTranscript] = useState('');
  const [statusError, setStatusError] = useState<string | null>(null);
  const [statusNote, setStatusNote] = useState<string | null>(null);
  const [speaking, setSpeaking] = useState(false);
  const [isAskingAi, setIsAskingAi] = useState(false);
  const [autoSpeakAfterTalk, setAutoSpeakAfterTalk] = useState(true);
  const [silenceSec, setSilenceSec] = useState<number>(() => readVoiceSilenceSec());
  const [chainRes, setChainRes] = useState<ChainProposalPayload | null>(null);
  const [chainExec, setChainExec] = useState<any | null>(null);
  const [chainExecuting, setChainExecuting] = useState(false);

  const handleApproveVoiceChain = async () => {
    const steps = chainRes?.chain?.steps;
    if (!chainRes || chainRes.refused || !Array.isArray(steps) || steps.length === 0) return;
    setChainExecuting(true);
    setStatusError(null);
    setChainExec(null);
    try {
      const res = await api.universalSkills.runChain(steps);
      setChainExec(res);
      setStatusNote(res?.verified ? 'Chain verified.' : 'Chain halted.');
    } catch (err) {
      setStatusError(err instanceof Error ? err.message : 'Chain execution failed.');
    } finally {
      setChainExecuting(false);
    }
  };
  const [aiReply, setAiReply] = useState<{ text: string; model?: string } | null>(null);
  const [voiceTurns, setVoiceTurns] = useState<Array<{ role: 'user' | 'assistant'; content: string }>>([]);
  const [lastActiveApp, setLastActiveApp] = useState<string | null>(null);
  const [lastUrlOrTarget, setLastUrlOrTarget] = useState<string | null>(null);
  const [appendDictation, setAppendDictation] = useState(false);
  const [ttsEngine, setTtsEngine] = useState<string>('auto');
  const [voiceProfile, setVoiceProfile] = useState<string>('aria_natural');
  const [voiceProfiles, setVoiceProfiles] = useState<Array<{ id: string; label: string }>>([]);
  const [learned, setLearned] = useState<
    Array<{ id: number; kind: string; wrong_text: string; right_text: string; service: string; use_count: number }>
  >([]);
  const [teachWrong, setTeachWrong] = useState('');
  const [teachRight, setTeachRight] = useState('');
  const transcriptRef = useRef<HTMLTextAreaElement | null>(null);
  const voiceConvIdRef = useRef<string | null>(null);

  const refreshLearned = () => {
    api.learning
      .list()
      .then((res) => setLearned(Array.isArray(res.corrections) ? res.corrections : []))
      .catch(() => {});
  };

  useEffect(() => {
    refreshLearned();
    api.voice
      .getProfiles()
      .then((res: any) => {
        if (Array.isArray(res?.profiles)) {
          setVoiceProfiles(
            res.profiles
              .filter((p: any) => p?.id && p?.label)
              .map((p: any) => ({ id: String(p.id), label: String(p.label) }))
          );
        }
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (voiceStatus?.settings?.preferred_tts) {
      setTtsEngine(String(voiceStatus.settings.preferred_tts));
    }
    if (voiceStatus?.settings?.voice_profile) {
      setVoiceProfile(String(voiceStatus.settings.voice_profile));
    }
  }, [voiceStatus?.settings?.preferred_tts, voiceStatus?.settings?.voice_profile]);

  // Global ESC immediately cancels active TTS playback (no orphan audio).
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && speaking) {
        void api.voice.stop().catch(() => {});
        setSpeaking(false);
        setStatusNote('Playback stopped.');
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [speaking]);

  const handleNewVoiceChat = () => {
    void api.voice.stop().catch(() => {});
    setSpeaking(false);
    setVoiceTurns([]);
    setAiReply(null);
    setTranscript('');
    setChainRes(null);
    setChainExec(null);
    setLastActiveApp(null);
    setLastUrlOrTarget(null);
    setStatusError(null);
    setStatusNote('Started a new voice chat session.');
    voiceConvIdRef.current = null;
  };

  const handleVoiceSettingChange = async (patch: { preferred_tts?: string; voice_profile?: string }) => {
    try {
      if (patch.preferred_tts) setTtsEngine(patch.preferred_tts);
      if (patch.voice_profile) setVoiceProfile(patch.voice_profile);
      await api.voice.updateSettings({
        ...(patch.preferred_tts ? { preferred_tts: patch.preferred_tts as 'auto' | 'piper' | 'edge_tts' | 'kokoro' | 'sapi5' } : {}),
        ...(patch.voice_profile ? { voice_profile: patch.voice_profile } : {}),
      });
      setStatusNote('Voice settings saved.');
    } catch (err: any) {
      setStatusError(err?.message || 'Could not update voice settings.');
    }
  };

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

  const speakText = async (text: string, manual = false) => {
    const clean = text.trim();
    if (!clean) return;
    if (!manual && !voiceStatus?.voice_enabled) {
      return;
    }
    setStatusError(null);
    setSpeaking(true);
    try {
      const res = await api.voice.speak(clean, 'main_chat', true);
      if (!res.started) {
        setSpeaking(false);
        if (manual) {
          setStatusError(res.reason || 'TTS playback was not started. Enable Voice in Settings if it is OFF.');
        }
      } else {
        setTimeout(() => setSpeaking(false), Math.min(20000, Math.max(4000, clean.length * 80)));
      }
    } catch (err) {
      setSpeaking(false);
      if (manual) {
        setStatusError(err instanceof Error ? err.message : 'TTS playback unavailable');
      }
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
    setChainRes(null);
    setChainExec(null);
    try {
      // Hard safety policy: never close, quit, or kill apps from voice or chains.
      if (isCloseAppCommand(question)) {
        const notice = 'Closing apps is disabled for safety.';
        setChainRes({
          ok: true,
          refused: true,
          reason_code: 'close_app_disabled',
          model: 'rust_guard_0ms',
          chain: { steps: [], display_summary: notice, refused: true, reason_code: 'close_app_disabled' },
        });
        setAiReply({ text: notice, model: 'safety_guard_0ms' });
        setStatusNote(notice);
        await speakText(notice, false);
        return;
      }

      // B1 recipe-first chain proposal for app/compound voice commands (matches One-Box).
      // Reuses lastActiveApp session context so follow-up turns never fall back to a plain LLM refusal.
      const mentionsApp = /\b(gmail|gamin|gamil|gmal|youtube|youtub|spotify|spotfy|notepad|nodepad|calendar|calender|whatsapp|watsapp|settings|vscode|vs code|explorer|chrome|edge)\b/i.test(question);
      if (looksLikeChainCommand(question, Boolean(lastActiveApp))) {
        try {
          const contextualGoal =
            lastActiveApp && !mentionsApp
              ? `In ${lastActiveApp}: ${question}`
              : question;
          const miniSlot = getSlotConfig('miniblob');
          const proposal = await proposeChainRecipeFirst(contextualGoal, miniSlot.model, 'miniblob');
          if (proposal?.refused || (Array.isArray(proposal?.chain?.steps) && proposal.chain!.steps!.length > 0)) {
            setChainRes(proposal);
            const steps = Array.isArray(proposal?.chain?.steps) ? proposal.chain!.steps! : [];
            if (!proposal.refused && steps.length > 0) {
              const lastStep = steps[steps.length - 1];
              if (lastStep?.app_id) setLastActiveApp(String(lastStep.app_id));
              if (lastStep?.args?.url) setLastUrlOrTarget(String(lastStep.args.url));
            }
            const summary = proposal.refused
              ? `Blocked: ${proposal.chain?.display_summary || proposal.reason_code || 'unsafe action'}`
              : `Proposed ${steps.length}-step chain${lastActiveApp ? ` (context: ${lastActiveApp})` : ''}. Review and approve below.`;
            setAiReply({ text: summary, model: proposal.model || 'recipe-router' });
            setStatusNote(proposal.refused ? 'Blocked by 0ms Safety Guard.' : 'Ready — approve chain below.');
            await speakText(summary, false);
            return;
          }
        } catch (chainErr) {
          const msg = chainErr instanceof Error ? chainErr.message : '';
          if (msg) setStatusError(`Chain planner warning: ${msg}`);
        }
      }

      // Route remaining spoken commands through the unified Rust orchestrator first, just like Chat.
      try {
        const orch = await api.orchestrator.run(question, { inputSource: 'user_typed' });
        if (orch?.handled) {
          const actionReply = String(orch.reply || 'Done.').trim();
          if (orch.layer === 'desktop_input' && orch.computer_command) {
            await api.computer.act(orch.computer_command);
          }
          const modelTag =
            orch.mode === 'learned'
              ? 'Self-Learning'
              : orch.layer === 'desktop_input'
              ? 'Win32 Input'
              : 'Orchestrator';
          setAiReply({ text: actionReply, model: modelTag });
          if (orch.mode === 'learned') {
            refreshLearned();
          }
          await persistVoiceTurn(question, actionReply, modelTag, 'orchestrator');
          setStatusNote(
            orch.ok
              ? voiceStatus?.voice_enabled
                ? 'Done — speaking...'
                : 'Done.'
              : voiceStatus?.voice_enabled
              ? 'Notice — speaking...'
              : 'Done.'
          );
          await speakText(actionReply, false);
          setStatusNote('Done.');
          // Auto-open MINI BLOB after a successful action/open command so the user can see the target app
          // and press Alt+V anytime to continue right where they left off.
          if (orch.ok && orch.mode !== 'learned') {
            setTimeout(() => {
              window.nexusAPI?.system?.enterMiniMode?.();
            }, 450);
          }
          return;
        }
      } catch (orchErr) {
        const msg = orchErr instanceof Error ? orchErr.message : '';
        if (msg) {
          setStatusError(`Action router warning: ${msg}`);
        }
        // Fall through cleanly to normal AI voice chat if action router is unavailable
      }

      const nextHistory = [...voiceTurns.slice(-8), { role: 'user' as const, content: question }];
      const voiceModel = getSlotConfig('miniblob').model;
      const res = await api.ai.chat(nextHistory, voiceModel);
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
      const clean = text.trim();
      if (!clean) return;
      if (appendDictation) {
        setTranscript((prev) => (prev.trim() ? `${prev.trim()} ${clean}` : clean));
        setStatusNote('Appended dictation to transcript.');
        setTimeout(() => transcriptRef.current?.focus(), 30);
        return;
      }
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

  useEffect(() => {
    const off = window.nexusAPI?.companion?.onStateChange?.((payload) => {
      if (payload?.type === 'voice_ptt_trigger') {
        ptt.toggleRecording();
      }
    });
    return () => {
      if (off) off();
    };
  }, [ptt.toggleRecording]);

  const startRecordingRef = useRef(ptt.startRecording);
  startRecordingRef.current = ptt.startRecording;
  const onAutoStartConsumedRef = useRef(onAutoStartConsumed);
  onAutoStartConsumedRef.current = onAutoStartConsumed;

  useEffect(() => {
    if (!autoStartRecording) return;
    const timer = setTimeout(() => {
      onAutoStartConsumedRef.current?.();
      void startRecordingRef.current();
    }, 120);
    return () => clearTimeout(timer);
  }, [autoStartRecording]);

  const handleTestSpeak = async () => {
    const sample = transcript.trim() || 'NexusBlob local offline voice engine is ready.';
    await speakText(sample, true);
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
                <span className="font-mono">Alt+V</span> anywhere.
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

              <button
                type="button"
                disabled={!ptt.isRecording}
                onClick={() => {
                  ptt.cancelRecording();
                  setStatusError(null);
                  setStatusNote('Recording cancelled.');
                }}
                className="px-4 py-2.5 rounded-full vision-pill text-spatial-red text-xs font-semibold flex items-center gap-1.5 hover:opacity-85 disabled:opacity-40 transition-opacity"
                title="Discard this recording without running any command"
              >
                <Square className="w-3.5 h-3.5" />
                <span>Cancel</span>
              </button>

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

            <div className="flex items-center flex-wrap justify-center gap-2">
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
                  ? `Auto Ask AI & Speak: ON (${silenceSec}s silence)`
                  : `Auto Ask AI & Speak: OFF (${silenceSec}s silence)`}
              </button>

              <button
                type="button"
                onClick={() => setAppendDictation((v) => !v)}
                aria-pressed={appendDictation}
                className={`px-3 py-1 rounded-full text-[11px] font-medium border transition-colors ${
                  appendDictation
                    ? 'bg-emerald-500/15 border-emerald-500/35 text-spatial-green'
                    : 'vision-pill text-spatial-muted hover:text-spatial-ink'
                }`}
                title="When ON, new dictation appends onto your transcript so you can pause, edit, and continue before sending"
              >
                {appendDictation ? 'Append Dictation: ON' : 'Append Dictation: OFF'}
              </button>

              <button
                type="button"
                onClick={handleNewVoiceChat}
                className="px-3 py-1 rounded-full vision-pill text-[11px] font-medium text-spatial-ink hover:opacity-85"
                title="Clear in-memory voice conversation history and start fresh"
              >
                New Voice Chat
              </button>
            </div>

            <div className="flex items-center flex-wrap justify-center gap-2 text-[11px]">
              <label className="inline-flex items-center gap-1.5 vision-pill rounded-full px-3 py-1">
                <span className="text-spatial-muted">Engine</span>
                <select
                  value={ttsEngine}
                  onChange={(e) => void handleVoiceSettingChange({ preferred_tts: e.target.value })}
                  className="bg-transparent text-spatial-ink font-mono focus:outline-none"
                  aria-label="TTS Engine"
                >
                  <option value="auto" className="bg-slate-900 text-white">auto (offline first)</option>
                  <option value="edge_tts" className="bg-slate-900 text-white">edge-tts (natural neural)</option>
                  <option value="piper" className="bg-slate-900 text-white">piper (offline neural)</option>
                  <option value="sapi5" className="bg-slate-900 text-white">sapi5 (Windows offline)</option>
                </select>
              </label>

              {voiceProfiles.length > 0 && (
                <label className="inline-flex items-center gap-1.5 vision-pill rounded-full px-3 py-1">
                  <span className="text-spatial-muted">Voice</span>
                  <select
                    value={voiceProfile}
                    onChange={(e) => void handleVoiceSettingChange({ voice_profile: e.target.value })}
                    className="bg-transparent text-spatial-ink font-mono focus:outline-none"
                    aria-label="Voice Profile"
                  >
                    {voiceProfiles.map((p) => (
                      <option key={p.id} value={p.id} className="bg-slate-900 text-white">
                        {p.label}
                      </option>
                    ))}
                  </select>
                </label>
              )}

              <button
                type="button"
                onClick={() => void speakText('Hello! NexusBlob voice preview is ready.', true)}
                className="px-3 py-1 rounded-full vision-pill text-spatial-teal font-medium hover:opacity-85"
              >
                Preview Voice
              </button>
            </div>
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

          {(chainRes || chainExec) && (
            <div className="mt-2">
              <ChainApprovalCard
                chainRes={chainRes}
                execResult={chainExec}
                executing={chainExecuting}
                onApprove={() => void handleApproveVoiceChain()}
                onDismiss={() => {
                  setChainRes(null);
                  setChainExec(null);
                }}
              />
            </div>
          )}

          {(voiceTurns.length > 0 || lastActiveApp) && (
            <div className="rounded-2xl vision-field p-3.5 space-y-2 max-h-52 overflow-y-auto">
              <div className="flex items-center justify-between gap-2 text-[11px] text-spatial-muted flex-wrap">
                <span className="font-semibold text-spatial-ink">
                  Voice Session History ({voiceTurns.length} turn{voiceTurns.length === 1 ? '' : 's'})
                </span>
                <div className="flex items-center gap-2">
                  {lastActiveApp && (
                    <span
                      className="px-2 py-0.5 rounded-full bg-emerald-500/15 border border-emerald-500/30 text-spatial-green font-mono text-[10px]"
                      title={lastUrlOrTarget || undefined}
                    >
                      Active app: {lastActiveApp}
                    </span>
                  )}
                  <span>In-memory · follow-ups keep context</span>
                </div>
              </div>
              <div className="space-y-1.5">
                {voiceTurns.slice(-6).map((t, i) => (
                  <div
                    key={`${t.role}-${i}`}
                    className={`text-xs rounded-xl px-3 py-1.5 ${
                      t.role === 'user'
                        ? 'bg-[#1D1D1F]/80 text-white ml-8'
                        : 'bg-white/[0.06] text-spatial-ink mr-8'
                    }`}
                  >
                    <span className="font-mono text-[10px] opacity-60 mr-1.5">
                      {t.role === 'user' ? 'You' : 'AI'}:
                    </span>
                    <span>{t.content}</span>
                  </div>
                ))}
              </div>
            </div>
          )}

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
                    onClick={() => void speakText(aiReply.text, true)}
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

          <div className="rounded-2xl vision-field p-4 space-y-3">
            <div className="flex items-center justify-between gap-2 flex-wrap">
              <div>
                <div className="text-xs font-semibold text-spatial-ink flex items-center gap-1.5">
                  <Sparkles className="w-3.5 h-3.5 text-spatial-blue" />
                  <span>Self-Learning ({learned.length})</span>
                </div>
                <p className="text-[11px] text-spatial-muted mt-0.5">
                  Talk back to teach it — e.g. <span className="font-mono">&quot;no, I meant MrBeast&quot;</span>,{' '}
                  <span className="font-mono">&quot;when I say X I mean Y&quot;</span>, or{' '}
                  <span className="font-mono">&quot;remember that ...&quot;</span>.
                </p>
              </div>
            </div>

            <div className="flex items-center gap-2 flex-wrap">
              <input
                type="text"
                value={teachWrong}
                onChange={(e) => setTeachWrong(e.target.value)}
                placeholder="Wrong text (e.g. mister based)"
                className="flex-1 min-w-[140px] px-3 py-1.5 rounded-xl vision-pill text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
              />
              <span className="text-xs text-spatial-muted">→</span>
              <input
                type="text"
                value={teachRight}
                onChange={(e) => setTeachRight(e.target.value)}
                placeholder="Correct text (e.g. MrBeast)"
                className="flex-1 min-w-[140px] px-3 py-1.5 rounded-xl vision-pill text-xs text-spatial-ink placeholder:text-spatial-muted focus:outline-none"
              />
              <button
                type="button"
                disabled={!teachRight.trim()}
                onClick={() => {
                  const right = teachRight.trim();
                  const wrong = teachWrong.trim();
                  if (!right) return;
                  void api.learning
                    .save({
                      kind: wrong ? 'phrase_fix' : 'instruction',
                      wrong_text: wrong,
                      right_text: right,
                      service: 'any',
                    })
                    .then(() => {
                      setTeachWrong('');
                      setTeachRight('');
                      setStatusError(null);
                      setStatusNote(`Learned: ${wrong ? `"${wrong}" → "${right}"` : `"${right}"`}`);
                      refreshLearned();
                    })
                    .catch((err) => setStatusError(err instanceof Error ? err.message : 'Could not save lesson'));
                }}
                className="px-3 py-1.5 rounded-full bg-spatial-ink text-spatial-inv text-[11px] font-semibold hover:opacity-90 disabled:opacity-40"
              >
                Teach
              </button>
            </div>

            {learned.length > 0 && (
              <div className="space-y-1.5 max-h-40 overflow-y-auto">
                {learned.map((item) => (
                  <div
                    key={item.id}
                    className="flex items-center justify-between gap-2 px-3 py-1.5 rounded-xl bg-white/5 border border-white/10 text-[11.5px]"
                  >
                    <div className="min-w-0 truncate text-spatial-ink">
                      {item.kind === 'instruction' ? (
                        <span>Rule: {item.right_text}</span>
                      ) : (
                        <span>
                          <span className="text-spatial-muted">&quot;{item.wrong_text}&quot;</span> →{' '}
                          <span className="font-medium">&quot;{item.right_text}&quot;</span>
                        </span>
                      )}
                      {item.use_count > 0 && (
                        <span className="ml-2 text-[10px] text-spatial-muted">used {item.use_count}×</span>
                      )}
                    </div>
                    <button
                      type="button"
                      onClick={() => {
                        void api.learning
                          .remove(item.id)
                          .then(() => refreshLearned())
                          .catch(() => {});
                      }}
                      className="text-spatial-muted hover:text-spatial-red shrink-0"
                      title="Forget this lesson"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
