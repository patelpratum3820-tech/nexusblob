import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const __dirname = path.dirname(fileURLToPath(import.meta.url));
const frontendRoot = path.resolve(__dirname, '..');

const esbuild = require(require.resolve('esbuild', { paths: [frontendRoot] }));
const React = require(require.resolve('react', { paths: [frontendRoot] }));
const ReactDOMServer = require(require.resolve('react-dom/server', { paths: [frontendRoot] }));

async function importTsxModule(relativeSrcPath) {
  const entry = path.join(frontendRoot, relativeSrcPath);
  const outFile = path.join(
    __dirname,
    `.tmp-${path.basename(relativeSrcPath, path.extname(relativeSrcPath))}-${Date.now()}-${Math.random().toString(16).slice(2)}.mjs`
  );
  await esbuild.build({
    entryPoints: [entry],
    bundle: true,
    platform: 'node',
    format: 'esm',
    jsx: 'automatic',
    outfile: outFile,
    external: ['react', 'react-dom', 'react-dom/server', 'lucide-react', 'react/jsx-runtime'],
  });
  try {
    return await import(pathToFileURL(outFile).href);
  } finally {
    fs.rmSync(outFile, { force: true });
  }
}

test('Standalone Mini Mode companion.html includes GPU-only motion states and reduced-motion pause', async () => {
  const companionHtml = fs.readFileSync(path.resolve(frontendRoot, '..', 'desktop', 'companion.html'), 'utf8');
  assert.ok(companionHtml.includes('orb-btn'), 'Mini Mode companion must keep orb button');
  assert.ok(companionHtml.includes('orb-idle-breathe'), 'Mini Mode companion must include idle breathing');
  assert.ok(companionHtml.includes('orb-think-spin'), 'Mini Mode companion must include thinking state');
  assert.ok(companionHtml.includes('html.window-hidden *'), 'Mini Mode companion must pause when hidden');
  assert.ok(companionHtml.includes('@media (prefers-reduced-motion: reduce)'), 'Mini Mode companion must honor reduced motion');
  assert.ok(companionHtml.includes("img-src 'self' data:"), 'Companion CSP must permit preview data URLs');
  assert.ok(
    companionHtml.includes('quickSeeBtn') &&
      companionHtml.includes('captureRegionBtn') &&
      companionHtml.includes('confirmCaptureBtn') &&
      companionHtml.includes('discardCaptureBtn') &&
      companionHtml.includes('visionAskBox') &&
      companionHtml.includes('askVisionBtn') &&
      companionHtml.includes('visionAnswerCard') &&
      companionHtml.includes('html.dark'),
    'Companion HTML must include Light/Dark Spatial Glass theme, quick capture, Batch 4 capture & Batch 5 vision ask controls'
  );
});

test('ActionLogView renders audit header, MemoryManager, ProjectList, Header, and SettingsView cleanly', async () => {
  globalThis.window = {
    location: { hash: '' },
    nexusAPI: { companion: { onStateChange: () => () => {} } },
  };
  const { ActionLogView } = await importTsxModule('src/components/actions/ActionLogView.tsx');
  const { MemoryManager } = await importTsxModule('src/components/memory/MemoryManager.tsx');
  const { ProjectList } = await importTsxModule('src/components/projects/ProjectList.tsx');
  const { Header } = await importTsxModule('src/components/layout/Header.tsx');

  const actionHtml = ReactDOMServer.renderToStaticMarkup(React.createElement(ActionLogView, {}));
  assert.ok(actionHtml.includes('Level 2 Action Log &amp; Allowlist'), 'ActionLogView should display header');
  assert.ok(actionHtml.includes('Activity Timeline'), 'ActionLogView should display unified Activity Timeline');
  assert.ok(actionHtml.includes('One-Click Routines'), 'ActionLogView should display Batch 8 One-Click Routines panel');
  assert.ok(actionHtml.includes('Prompt-Injection Guarded'), 'ActionLogView should display safety guarantee');
  assert.ok(actionHtml.includes('File Organization Batches (24h Verified Undo)'), 'ActionLogView should display 24h Undo card');
  assert.ok(actionHtml.includes('Scoped Desktop Windows'), 'ActionLogView should display Phase 4B UIA panel');

  const memoryHtml = ReactDOMServer.renderToStaticMarkup(React.createElement(MemoryManager, {}));
  assert.ok(memoryHtml.includes('What I Learned'), 'MemoryManager should render What I Learned tab');
  assert.ok(memoryHtml.includes('Hybrid ON'), 'MemoryManager should advertise hybrid search toggle');
  assert.ok(memoryHtml.includes('Sync Vectors'), 'MemoryManager should include explicit vector sync control');

  const projectHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(ProjectList, { onSelectProject: () => {}, onStartDiscovery: () => {} })
  );
  assert.ok(projectHtml.includes('Read-Only Project Folder Helper'), 'ProjectList should render Project Intelligence helper');
  assert.ok(
    projectHtml.includes('Developer Project Planner &amp; Option Advisor'),
    'ProjectList should render Developer Project Planner & Option Advisor'
  );
  assert.ok(
    projectHtml.includes('File Finder &amp; Safe Organizer'),
    'ProjectList should render Batch 3 File Finder & Safe Organizer card'
  );
  assert.ok(
    projectHtml.includes('Explain Clipboard Error'),
    'ProjectList should expose Explain Clipboard Error action'
  );

  const headerHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(Header, {
      onMinimize: () => {},
      onExit: () => {},
      onEnterMiniMode: () => {},
      isInfoPanelOpen: false,
      onToggleInfoPanel: () => {},
      providerStatus: null,
      catalog: [],
      selectedModel: 'gemma3:1b',
      autoRouting: true,
      onToggleAutoRouting: () => {},
      isBusy: false,
      confirmedRestrictedModels: {},
      onSelectModel: () => {},
    })
  );
  assert.ok(headerHtml.includes('NexusBlob'), 'Header should display NexusBlob brand');
  assert.ok(headerHtml.includes('Today'), 'Header should include Today tab');
  assert.ok(headerHtml.includes('Voice'), 'Header should include Voice tab');
  assert.ok(headerHtml.includes('Auto'), 'Header should display Auto routing toggle');
  assert.ok(headerHtml.includes('Projects'), 'Header should keep Projects tab');
  assert.equal(headerHtml.includes('>Research<'), false, 'Header should not clutter top nav with Research');
  assert.equal(headerHtml.includes('>Actions<'), false, 'Header should not clutter top nav with Actions');
  assert.equal(headerHtml.includes('>Memory<'), false, 'Header should not clutter top nav with Memory');

  const { SettingsView } = await importTsxModule('src/components/settings/SettingsView.tsx');
  const settingsMetrics = {
    cpu_percent: 20,
    ram_used_gb: 9,
    ram_total_gb: 16,
    ram_available_gb: 7,
    ram_load_percent: 56,
    status: 'normal',
    active_tasks_count: 0,
    can_start_heavy_task: true,
    hardware_tier_label: 'Balanced (16 GB RAM)',
    timestamp: 0,
  };
  const settingsGeneralHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(SettingsView, {
      metrics: settingsMetrics,
      onExitApp: () => {},
      initialSection: 'general',
    })
  );
  assert.ok(settingsGeneralHtml.includes('General'), 'SettingsView should render General tab');
  assert.ok(settingsGeneralHtml.includes('AI &amp; Hardware'), 'SettingsView should render AI & Hardware tab');
  assert.ok(settingsGeneralHtml.includes('Mini Blob &amp; Voice'), 'SettingsView should render Mini Blob & Voice tab');
  assert.ok(settingsGeneralHtml.includes('Integrations'), 'SettingsView should render Integrations tab');
  assert.ok(settingsGeneralHtml.includes('Exit NexusBlob Fully'), 'SettingsView should brand Exit button as NexusBlob');
  assert.ok(settingsGeneralHtml.includes('Appearance &amp; Spatial Theme'), 'General tab should render theme card');

  const settingsAiHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(SettingsView, {
      metrics: settingsMetrics,
      onExitApp: () => {},
      initialSection: 'ai',
    })
  );
  assert.ok(settingsAiHtml.includes('Local AI Speed Benchmarks (On-Demand)'), 'AI tab should render Benchmarks card');
  assert.ok(settingsAiHtml.includes('AI Task Assignment'), 'AI tab should render Task Assignment card');
  assert.ok(settingsAiHtml.includes('Mute CPU / RAM Resource Alerts in Chat'), 'AI tab should render Mute Alerts switch');
});

test('api.ts attaches X-NEXUS-Token and enforces user_typed / shutdown headers', async () => {
  const calls = [];
  globalThis.window = {
    nexusAPI: {
      system: {
        getSessionToken: async () => 'test-secret-token-123',
      },
    },
  };
  globalThis.fetch = async (url, init) => {
    calls.push({ url, init });
    return {
      ok: true,
      json: async () => ({ handled: true, mode: 'executed', reply: 'Opened Chrome.' }),
    };
  };

  const { api } = await importTsxModule('src/services/api.ts');

  const routed = await api.actions.route('open chrome', 'user_typed');
  assert.equal(routed.reply, 'Opened Chrome.');
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, 'http://127.0.0.1:8765/api/actions/route');
  assert.equal(calls[0].init.headers.get('X-NEXUS-Token'), 'test-secret-token-123');
  assert.deepEqual(JSON.parse(calls[0].init.body), { message: 'open chrome', input_source: 'user_typed' });

  await api.system.shutdown();
  assert.equal(calls[1].url, 'http://127.0.0.1:8765/api/system/shutdown');
  assert.equal(calls[1].init.headers.get('X-NEXUS-Token'), 'test-secret-token-123');
  assert.equal(calls[1].init.headers.get('X-NEXUS-Confirm'), 'shutdown');

  await api.system.selfQuery('how much RAM is free?', 'user_typed');
  assert.equal(calls[2].url, 'http://127.0.0.1:8765/api/system/self-query');
  assert.equal(calls[2].init.headers.get('X-NEXUS-Token'), 'test-secret-token-123');
  assert.deepEqual(JSON.parse(calls[2].init.body), { message: 'how much RAM is free?', input_source: 'user_typed' });

  await api.email.syncNow(10);
  assert.equal(calls[3].url, 'http://127.0.0.1:8765/api/email/sync');
  assert.equal(calls[3].init.headers.get('X-NEXUS-Token'), 'test-secret-token-123');
  assert.deepEqual(JSON.parse(calls[3].init.body), { max_messages: 10, input_source: 'user_typed' });
});

test('SettingsView derives hardware-scaled RAM presets without exceeding host RAM', async () => {
  const { deriveHardwareRamBounds, SettingsView } = await importTsxModule('src/components/settings/SettingsView.tsx');

  const bounds16 = deriveHardwareRamBounds(15.7);
  assert.equal(bounds16.maxRamGb, 12);
  assert.deepEqual(bounds16.presetsGb, [2, 4, 6, 8, 12]);
  assert.ok(bounds16.presetsGb.every((v) => v <= 15.7));

  const bounds64 = deriveHardwareRamBounds(64);
  assert.equal(bounds64.maxRamGb, 48);
  assert.ok(bounds64.presetsGb.includes(32));
  assert.ok(bounds64.presetsGb.includes(48));
  assert.ok(bounds64.presetsGb.every((v) => v <= 64));

  const base16Metrics = {
    cpu_percent: 25,
    ram_used_gb: 6.2,
    ram_total_gb: 15.7,
    ram_available_gb: 9.5,
    ram_load_percent: 39,
    status: 'normal',
    active_tasks_count: 0,
    can_start_heavy_task: true,
    timestamp: 0,
  };
  const settingsAi16Html = ReactDOMServer.renderToStaticMarkup(
    React.createElement(SettingsView, {
      metrics: base16Metrics,
      onExitApp: () => {},
      initialSection: 'ai',
    })
  );
  assert.ok(settingsAi16Html.includes('Max selectable: 12 GB'));
  assert.equal(settingsAi16Html.includes('>32 GB<'), false);
  assert.ok(settingsAi16Html.includes('Hardware-Aware Model Setup &amp; Shipped Catalog'));

  const settingsCompanionHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(SettingsView, {
      metrics: base16Metrics,
      onExitApp: () => {},
      initialSection: 'companion',
    })
  );
  assert.ok(settingsCompanionHtml.includes('Voice Intelligence'));
  assert.ok(settingsCompanionHtml.includes('Push-to-Talk Only'));
  assert.ok(settingsCompanionHtml.includes('MINI BLOB Floating Companion'));
  assert.ok(settingsCompanionHtml.includes('Enable Floating MINI BLOB'));
  assert.ok(settingsCompanionHtml.includes('Launch MINI BLOB Automatically When NexusBlob Starts (OFF by Default)'));
  assert.ok(settingsCompanionHtml.includes('Windows OS login startup remains disabled'));
  assert.ok(settingsCompanionHtml.includes('Global Toggle Shortcut'));
  assert.ok(settingsCompanionHtml.includes('Screen Capture'));
  assert.ok(settingsCompanionHtml.includes('Camera Access'));
  assert.ok(settingsCompanionHtml.includes('Disabled'));
  assert.ok(settingsCompanionHtml.includes('Screen capture and camera access are not enabled yet'));

  const settingsIntegrationsHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(SettingsView, {
      metrics: base16Metrics,
      onExitApp: () => {},
      initialSection: 'integrations',
    })
  );
  assert.ok(settingsIntegrationsHtml.includes('Declarative Skills &amp; Versioned Manifests'));
  assert.ok(settingsIntegrationsHtml.includes('Arbitrary Code Plugins Locked'));
  assert.ok(settingsIntegrationsHtml.includes('Optional Remote Access (Tailscale Only · OFF by Default)'));
  assert.ok(settingsIntegrationsHtml.includes('Disable Remote Access Now'));
  assert.ok(settingsIntegrationsHtml.includes('Read-Only Email Notifier'));
  assert.ok(settingsIntegrationsHtml.includes('Windows Credential Manager'));
  assert.ok(settingsIntegrationsHtml.includes('How Email Notifier Works &amp; 3-Step Setup'));

  const cssSource = fs.readFileSync(path.join(frontendRoot, 'src', 'styles', 'index.css'), 'utf8');
  assert.ok(cssSource.includes('html.dark select option'));

  const darkSettingsHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(SettingsView, {
      metrics: base16Metrics,
      onExitApp: () => {},
      theme: 'dark',
      initialSection: 'general',
    })
  );
  assert.ok(darkSettingsHtml.includes('Appearance &amp; Spatial Theme'));
  assert.ok(darkSettingsHtml.includes('Light Glass'));
  assert.ok(darkSettingsHtml.includes('Dark Mode'));
  assert.ok(darkSettingsHtml.includes('aria-pressed="true"'));
});

test('ToastStack, WAV encoder, VoiceSettingsCard, SourceCardsList, and motion CSS render cleanly', async () => {
  const { encodeMonoWav16k } = await importTsxModule('src/hooks/usePushToTalk.ts');
  const { VoiceSettingsCard } = await importTsxModule('src/components/settings/VoiceSettingsCard.tsx');
  const { ToastStack } = await importTsxModule('src/components/common/ToastStack.tsx');
  assert.equal(typeof ToastStack, 'function');

  const motionCss = fs.readFileSync(path.join(frontendRoot, 'src', 'styles', 'index.css'), 'utf8');
  assert.ok(motionCss.includes('@media (prefers-reduced-motion: reduce)'));
  assert.ok(motionCss.includes('html.window-hidden *'));
  assert.ok(motionCss.includes('.nx-line-draw'));
  assert.ok(motionCss.includes('.nx-bar-grow-y'));
  assert.ok(motionCss.includes('.nx-toast-enter'));

  const voiceHtml = ReactDOMServer.renderToStaticMarkup(React.createElement(VoiceSettingsCard, {}));
  assert.ok(voiceHtml.includes('Push-to-Talk Only'));
  assert.ok(voiceHtml.includes('Alt+Shift+V'));
  assert.ok(voiceHtml.includes('Voice Mode (OFF by Default'));
  assert.ok(voiceHtml.includes('Benchmark STT + TTS + Chat'));

  const { SourceCardsList } = await importTsxModule('src/components/research/SourceCardsList.tsx');
  const sourceHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(SourceCardsList, {
      sources: [
        {
          url: 'https://example.org/dpdp-act',
          domain: 'example.org',
          title: 'DPDP Act Section 4',
          excerpt: 'A person may process personal data only for a lawful purpose with consent.',
          fetched_at: '2026-12-14T00:00:00Z',
          bytes_read: 512,
        },
      ],
    })
  );
  assert.ok(sourceHtml.includes('Cited Sources (1)'));
  assert.ok(sourceHtml.includes('DPDP Act Section 4'));
  assert.ok(sourceHtml.includes('lawful purpose with consent'));

  const wavBlob = encodeMonoWav16k([new Float32Array(4800)], 48000);
  const bytes = new Uint8Array(await wavBlob.arrayBuffer());
  assert.equal(wavBlob.type, 'audio/wav');
  assert.equal(String.fromCharCode(...bytes.slice(0, 4)), 'RIFF');
  assert.equal(String.fromCharCode(...bytes.slice(8, 12)), 'WAVE');
  // 4800 samples at 48kHz downsampled 3:1 -> 1600 samples * 2 bytes + 44 header = 3244 bytes
  assert.equal(bytes.length, 3244);

  const memStore = new Map();
  globalThis.localStorage = {
    getItem: (k) => (memStore.has(k) ? memStore.get(k) : null),
    setItem: (k, v) => memStore.set(k, String(v)),
    removeItem: (k) => memStore.delete(k),
  };
  const { ConversationWorkspace, loadSavedDraft, persistDraft } = await importTsxModule(
    'src/components/chat/ConversationWorkspace.tsx'
  );
  persistDraft('conv-1', 'Unsent architectural question');
  assert.equal(loadSavedDraft('conv-1'), 'Unsent architectural question');
  persistDraft('conv-1', '');
  assert.equal(loadSavedDraft('conv-1'), '');

  const workspaceHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(ConversationWorkspace, {
      onStartDiscovery: () => {},
      activeProject: null,
      activeConversationId: null,
      onConversationCreated: () => {},
      onConversationUpdated: () => {},
      providerStatus: null,
      catalog: [],
      selectedModel: 'gemma3:1b',
      confirmedRestrictedModels: {},
      pendingConfirmModel: null,
      switchError: null,
      onDismissSwitchError: () => {},
      onCancelConfirmModel: () => {},
      onConfirmRestrictedModel: () => {},
      isBusy: false,
      onBusyChange: () => {},
      onRefreshMetadata: async () => null,
      onUpdateModelSync: () => {},
      attachedScreenContext: {
        captureId: 'cap-6b-ui-1',
        generationSeq: 2,
        mode: 'window',
        sourceLabel: 'VS Code',
        width: 1280,
        height: 720,
        confirmed: true,
        capturedAt: Date.now(),
        retentionMode: 'ttl_5m',
        answerSummary: 'Editor shows TypeScript route handler.',
      },
    })
  );
  assert.ok(workspaceHtml.includes('Screen Context: VS Code (1280×720)'), 'Workspace renders attached screen context bar');
  assert.ok(workspaceHtml.includes('Clear Context'), 'Workspace renders Clear Context button');

  const { TodayDashboard } = await importTsxModule('src/components/today/TodayDashboard.tsx');
  const todayHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(TodayDashboard, {
      metrics: {
        cpu_percent: 18,
        ram_used_gb: 6.4,
        ram_total_gb: 16.0,
        ram_available_gb: 9.6,
        ram_load_percent: 40,
        status: 'normal',
        active_tasks_count: 0,
        can_start_heavy_task: true,
        timestamp: 0,
      },
      selectedModel: 'gemma3:1b',
      providerStatus: null,
      conversations: [],
      onSelectConversation: () => {},
      onOpenChat: () => {},
      onOpenTab: () => {},
    })
  );
  assert.ok(todayHtml.includes('NexusBlob Privacy Core'), 'TodayDashboard renders real NexusBlob privacy panel');
  assert.ok(todayHtml.includes('Tasks &amp; Reminders'), 'TodayDashboard renders real Notes/Reminders card');
  assert.equal(todayHtml.includes('14 mails'), false, 'TodayDashboard must never contain fabricated email counts');

  const { VoiceStudioView } = await importTsxModule('src/components/voice/VoiceStudioView.tsx');
  const voiceStudioHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(VoiceStudioView, {
      onSendToChat: () => {},
      onOpenSettings: () => {},
    })
  );
  assert.ok(voiceStudioHtml.includes('Voice Studio'), 'VoiceStudioView renders Voice Studio title');
  assert.ok(voiceStudioHtml.includes('Push to Talk'), 'VoiceStudioView renders Push to Talk action');

  const { GlassIntroOverlay } = await importTsxModule('src/components/intro/GlassIntroOverlay.tsx');
  const introHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(GlassIntroOverlay, { onComplete: () => {} })
  );
  assert.ok(introHtml.includes('NexusBlob Workspace'), 'GlassIntroOverlay renders NexusBlob Workspace badge');
});
