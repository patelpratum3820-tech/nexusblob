import React, { useEffect, useState } from 'react';
import { Gauge, Mic, Play, ShieldCheck, Square, Volume2 } from 'lucide-react';
import { api } from '../../services/api';
import { readVoiceSilenceSec, saveVoiceSilenceSec } from '../../hooks/usePushToTalk';
import { VoiceStatus } from '../../types';

export const VoiceSettingsCard: React.FC = () => {
  const [silenceSec, setSilenceSec] = useState<number>(() => readVoiceSilenceSec());
  const [voice, setVoice] = useState<VoiceStatus | null>({
    mode: 'push_to_talk_only',
    passive_listening: false,
    voice_enabled: false,
    voice_cloning_enabled: false,
    is_speaking: false,
    is_transcribing: false,
    last_stt_ms: null,
    last_tts_ms: null,
    last_stt_engine: null,
    last_tts_engine: null,
    limits: { max_audio_bytes: 10 * 1024 * 1024, max_text_chars: 1500 },
    engines: {
      stt: { ready: false, active_engine: null, installed_engines: [] },
      tts: { ready: false, active_engine: null, installed_engines: [] },
    },
    settings: {
      voice_enabled: false,
      tts_enabled: false,
      speak_main_chat: false,
      stt_model: 'base',
      tts_rate: 185,
      preferred_tts: 'auto',
      voice_profile: 'female_nova',
      voice_cloning_enabled: false,
    },
  });
  const [saving, setSaving] = useState(false);
  const [speakingTest, setSpeakingTest] = useState(false);
  const [benchmarking, setBenchmarking] = useState(false);
  const [benchResult, setBenchResult] = useState<any | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [liveProfiles, setLiveProfiles] = useState<Array<{ id: string; label: string; license?: string }>>([]);

  useEffect(() => {
    void api.voice.status().then(setVoice);
    void api.voice
      .getProfiles()
      .then((res: any) => {
        if (Array.isArray(res?.profiles) && res.profiles.length > 0) {
          setLiveProfiles(res.profiles);
        }
      })
      .catch(() => {});
  }, []);

  const updateSetting = async (patch: Partial<VoiceStatus['settings']>) => {
    if (!voice) return;
    setNotice(null);
    setSaving(true);
    try {
      const res = await api.voice.updateSettings(patch);
      if (res?.voice) {
        setVoice(res.voice);
      } else {
        setVoice((prev) =>
          prev ? { ...prev, settings: { ...prev.settings, ...patch } } : prev
        );
      }
    } catch (err) {
      setNotice(err instanceof Error ? err.message : 'Failed to update voice settings');
    } finally {
      setSaving(false);
    }
  };

  const handleTestVoice = async () => {
    setNotice(null);
    try {
      if (speakingTest) {
        await api.voice.stop();
        setSpeakingTest(false);
        return;
      }
      setSpeakingTest(true);
      const res = await api.voice.speak(
        'NEXUS local voice output is active and ready for Push to Talk.',
        'voice',
        true
      );
      if (!res.started) {
        setSpeakingTest(false);
        setNotice(res.reason || 'Voice playback did not start.');
      } else {
        setTimeout(() => setSpeakingTest(false), 5000);
      }
    } catch (err) {
      setSpeakingTest(false);
      setNotice(err instanceof Error ? err.message : 'TTS playback unavailable');
    }
  };

  const handleBenchmarkPipeline = async () => {
    setNotice(null);
    setBenchmarking(true);
    try {
      const res = await api.voice.benchmark();
      setBenchResult(res);
    } catch (err) {
      setNotice(err instanceof Error ? err.message : 'Voice benchmark failed.');
    } finally {
      setBenchmarking(false);
    }
  };

  const sttReady = voice?.engines?.stt?.ready ?? false;
  const ttsReady = voice?.engines?.tts?.ready ?? false;
  const installedTts = voice?.engines?.tts?.installed_engines ?? [];
  const ttsBadgeText = !ttsReady
    ? 'Unavailable'
    : voice?.settings?.preferred_tts === 'edge_tts' && installedTts.includes('edge-tts')
    ? 'edge-tts (online neural)'
    : installedTts.length > 0
    ? installedTts
        .map((e) => (e === 'edge-tts' ? 'edge-tts (online)' : e.includes('sapi5') ? 'sapi5 (offline)' : e))
        .join(' · ')
    : voice?.engines?.tts?.active_engine || 'Ready';

  return (
    <div className="vision-pill rounded-3xl p-5 space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-spatial-ink flex items-center gap-2">
            <Mic className="w-4 h-4 text-spatial-teal" /> Voice Intelligence (Push-to-Talk &amp; Local TTS)
          </h2>
          <p className="text-[11.5px] text-spatial-muted mt-0.5">
            Shortcut <span className="font-mono font-semibold text-spatial-ink">Alt+Shift+V</span> or Mic button. Zero background microphone listening.
          </p>
        </div>

        <span className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-emerald-500/10 border border-emerald-500/25 text-[11px] font-medium text-spatial-green">
          <ShieldCheck className="w-3.5 h-3.5" />
          Push-to-Talk Only
        </span>
      </div>

      {/* Engine Status Strip */}
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
        <div className="vision-field rounded-2xl p-3 space-y-1">
          <div className="flex items-center justify-between gap-2">
            <span className="text-spatial-muted">Speech-to-Text (STT)</span>
            <span className={sttReady ? 'text-spatial-green font-semibold' : 'text-spatial-amber font-semibold'}>
              {sttReady ? voice?.engines.stt.active_engine : 'Not installed'}
            </span>
          </div>
          <p className="text-[11px] text-spatial-muted">
            {sttReady
              ? `Ready (${voice?.settings.stt_model || 'base'} tier).`
              : voice?.engines?.stt?.install_hint ||
                'Run "pip install faster-whisper" for offline Whisper STT (browser Push-to-Talk works meanwhile).'}
          </p>
        </div>

        <div className="vision-field rounded-2xl p-3 space-y-1">
          <div className="flex items-center justify-between gap-2">
            <span className="text-spatial-muted">Text-to-Speech (TTS)</span>
            <span className={`${ttsReady ? 'text-spatial-green' : 'text-spatial-amber'} font-semibold text-right truncate`}>
              {ttsBadgeText}
            </span>
          </div>
          <p className="text-[11px] text-spatial-muted">
            {voice?.engines?.tts?.install_hint ||
              'Select edge-tts (natural neural) or sapi5 (Windows offline) below.'}
          </p>
        </div>
      </div>

      {/* Policy Controls */}
      {voice && (
        <div className="space-y-3 pt-1">
          <div className="flex items-center justify-between gap-4 pb-2 border-b border-black/[0.06] dark:border-white/[0.08]">
            <div>
              <span className="text-xs font-semibold text-spatial-ink block">
                Voice Mode (OFF by Default · Push-to-Talk Only)
              </span>
              <span className="text-[11px] text-spatial-muted">
                No wake word. Double-click the Mini Blob or press Alt+Shift+V to speak once enabled.
              </span>
            </div>
            <button
              type="button"
              disabled={saving}
              onClick={() => void updateSetting({ voice_enabled: !voice.settings.voice_enabled })}
              className={`px-3.5 py-1.5 rounded-full border text-xs font-semibold shrink-0 transition-colors ${
                voice.settings.voice_enabled
                  ? 'bg-emerald-500/15 border-emerald-500/35 text-spatial-green'
                  : 'vision-field text-spatial-muted hover:text-spatial-ink'
              }`}
            >
              {voice.settings.voice_enabled ? 'ON' : 'OFF'}
            </button>
          </div>

          <div className="flex items-center justify-between gap-4">
            <div>
              <span className="text-xs font-medium text-spatial-ink block">
                Speak Mini Blob Voice Replies Automatically
              </span>
              <span className="text-[11px] text-spatial-muted">
                Reads short replies aloud when you ask NEXUS via Push-to-Talk in Dynamic Island.
              </span>
            </div>
            <button
              type="button"
              disabled={saving}
              onClick={() => void updateSetting({ tts_enabled: !voice.settings.tts_enabled })}
              className={`px-3.5 py-1.5 rounded-full border text-xs font-semibold shrink-0 transition-colors ${
                voice.settings.tts_enabled
                  ? 'bg-spatial-teal/15 border-spatial-teal/35 text-spatial-teal'
                  : 'vision-field text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]'
              }`}
            >
              {voice.settings.tts_enabled ? 'Enabled' : 'Muted'}
            </button>
          </div>

          <div className="flex items-center justify-between gap-4">
            <div>
              <span className="text-xs font-medium text-spatial-ink block">
                Auto-Speak Full Workspace Chat Replies
              </span>
              <span className="text-[11px] text-spatial-muted">
                Keep off while coding; you can always click Read Aloud on any message individually.
              </span>
            </div>
            <button
              type="button"
              disabled={saving}
              onClick={() => void updateSetting({ speak_main_chat: !voice.settings.speak_main_chat })}
              className={`px-3.5 py-1.5 rounded-full border text-xs font-semibold shrink-0 transition-colors ${
                voice.settings.speak_main_chat
                  ? 'bg-spatial-blue/15 border-spatial-blue/35 text-spatial-blue'
                  : 'vision-field text-spatial-ink hover:bg-black/[0.06] dark:hover:bg-white/[0.08]'
              }`}
            >
              {voice.settings.speak_main_chat ? 'On' : 'Silent'}
            </button>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 pt-1">
            <div>
              <label className="text-xs text-spatial-muted block mb-1">
                TTS Engine
              </label>
              <select
                value={voice.settings.preferred_tts || 'auto'}
                disabled={saving}
                onChange={(e) =>
                  void updateSetting({
                    preferred_tts: e.target.value as VoiceStatus['settings']['preferred_tts'],
                  })
                }
                className="w-full px-3.5 py-2 rounded-2xl vision-field text-xs text-spatial-ink focus:outline-none"
              >
                <option value="auto">auto (offline first)</option>
                <option value="edge_tts">edge-tts (natural neural · online)</option>
                <option value="piper">piper (offline neural · optional)</option>
                <option value="sapi5">sapi5 (Windows built-in offline)</option>
              </select>
            </div>

            <div>
              <label className="text-xs text-spatial-muted block mb-1">
                Verified Original Voice Profile (No Cloning)
              </label>
              <select
                value={voice.settings.voice_profile || 'aria_natural'}
                disabled={saving}
                onChange={(e) => void updateSetting({ voice_profile: e.target.value })}
                className="w-full px-3.5 py-2 rounded-2xl vision-field text-xs text-spatial-ink focus:outline-none"
              >
                {(liveProfiles.length > 0
                  ? liveProfiles
                  : voice.profiles && voice.profiles.length > 0
                  ? voice.profiles
                  : [
                      { id: 'aria_natural', label: 'Aria (Natural Neural · Edge TTS)', license: 'en-US-AriaNeural / SAPI5' },
                      { id: 'neerja_natural', label: 'Neerja (Indian English Neural · Edge TTS)', license: 'en-IN-NeerjaNeural / SAPI5' },
                      { id: 'guy_natural', label: 'Guy (Natural Male · Edge TTS)', license: 'en-US-GuyNeural / SAPI5' },
                      { id: 'female_nova', label: 'Female (Original)', license: 'Apache-2.0 / SAPI5' },
                      { id: 'male_atlas', label: 'Male (Original)', license: 'Apache-2.0 / SAPI5' },
                      { id: 'child_pip', label: 'Child-Style (Synthetic Original)', license: 'Apache-2.0 / SAPI5' },
                      { id: 'anime_kira', label: 'Anime-Style (Synthetic Original)', license: 'Apache-2.0 / SAPI5' },
                    ]
                ).map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}{p.license ? ` — ${p.license}` : ''}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label className="text-xs text-spatial-muted block mb-1">Offline Whisper STT Tier</label>
              <select
                value={voice.settings.stt_model}
                disabled={saving}
                onChange={(e) =>
                  void updateSetting({ stt_model: e.target.value as VoiceStatus['settings']['stt_model'] })
                }
                className="w-full px-3.5 py-2 rounded-2xl vision-field text-xs text-spatial-ink focus:outline-none"
              >
                <option value="tiny">tiny (~150 MB RAM, fastest English)</option>
                <option value="base">base (~220 MB RAM, balanced English/Hinglish)</option>
                <option value="base.en">base.en (~200 MB RAM, crisp English)</option>
                <option value="small">small (~480 MB RAM, best Hinglish/Hindi)</option>
              </select>
            </div>

            <div>
              <div className="flex justify-between text-xs text-spatial-muted mb-1">
                <span>Speech Rate</span>
                <span className="font-mono font-semibold text-spatial-ink">{voice.settings.tts_rate} WPM</span>
              </div>
              <input
                type="range"
                min={110}
                max={260}
                step={5}
                value={voice.settings.tts_rate}
                onChange={(e) =>
                  setVoice((prev) =>
                    prev
                      ? { ...prev, settings: { ...prev.settings, tts_rate: Number(e.target.value) } }
                      : prev
                  )
                }
                onMouseUp={() => void updateSetting({ tts_rate: voice.settings.tts_rate })}
                onTouchEnd={() => void updateSetting({ tts_rate: voice.settings.tts_rate })}
                className="w-full accent-spatial-teal cursor-pointer mt-1.5"
              />
            </div>

            <div>
              <div className="flex justify-between text-xs text-spatial-muted mb-1">
                <span>Silence Auto-Stop Timer</span>
                <span className="font-mono font-semibold text-spatial-ink">{silenceSec} sec</span>
              </div>
              <input
                type="range"
                min={1}
                max={5}
                step={1}
                value={silenceSec}
                onChange={(e) => setSilenceSec(saveVoiceSilenceSec(Number(e.target.value)))}
                className="w-full accent-spatial-teal cursor-pointer mt-1.5"
              />
              <div className="flex justify-between text-[10px] text-spatial-muted mt-0.5">
                <span>1s (fast)</span>
                <span>5s (relaxed)</span>
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={!ttsReady || !voice.settings.voice_enabled}
                onClick={() => void handleTestVoice()}
                className="inline-flex items-center gap-1.5 px-4 py-1.5 rounded-full vision-field hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-xs font-medium text-spatial-ink disabled:opacity-40 transition-colors"
              >
                {speakingTest ? (
                  <>
                    <Square className="w-3 h-3 text-spatial-red fill-current" />
                    <span>Stop Test Voice</span>
                  </>
                ) : (
                  <>
                    <Volume2 className="w-3.5 h-3.5 text-spatial-teal" />
                    <Play className="w-3 h-3" />
                    <span>Test Offline Voice</span>
                  </>
                )}
              </button>

              <button
                type="button"
                disabled={benchmarking}
                onClick={() => void handleBenchmarkPipeline()}
                className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-full vision-field hover:bg-black/[0.06] dark:hover:bg-white/[0.08] text-xs font-medium text-spatial-ink disabled:opacity-40 transition-colors"
              >
                <Gauge className="w-3.5 h-3.5 text-spatial-teal" />
                <span>{benchmarking ? 'Benchmarking...' : 'Benchmark STT + TTS + Chat'}</span>
              </button>
            </div>
            {notice && <span className="text-[11px] text-spatial-amber">{notice}</span>}
          </div>

          {benchResult && (
            <div className="rounded-2xl vision-field p-3 text-[11px] text-spatial-muted space-y-1">
              <div className="text-spatial-ink font-semibold">
                16 GB Pipeline Check · RAM Free: {benchResult.ram_available_before_gb} GB -&gt; {benchResult.ram_available_after_gb} GB
              </div>
              <div>
                STT ({benchResult.stt?.engine || 'none'}): {benchResult.stt?.status} · TTS ({benchResult.tts?.engine || 'none'} · Kokoro={benchResult.tts?.kokoro_installed ? 'ready' : 'not installed'}, Piper=archived) · Chat ({benchResult.chat?.model}): {benchResult.chat?.elapsed_ms ? `${benchResult.chat.elapsed_ms} ms (${benchResult.chat.tokens_per_second ?? '—'} tok/s)` : benchResult.chat?.status}
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
};
