import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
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

test('Light Spatial Glass UI components render cleanly', async () => {
  globalThis.window = {
    location: { hash: '' },
    nexusAPI: { companion: { onStateChange: () => () => {} } },
  };
  const { DynamicIsland } = await importTsxModule('src/components/companion/DynamicIsland.tsx');
  const { TodayDashboard } = await importTsxModule('src/components/today/TodayDashboard.tsx');
  const { ActionsTimelineView } = await importTsxModule('src/components/actions/ActionsTimelineView.tsx');
  const { MemoryManager } = await importTsxModule('src/components/memory/MemoryManager.tsx');
  const { ProjectList } = await importTsxModule('src/components/projects/ProjectList.tsx');
  const { Header } = await importTsxModule('src/components/layout/Header.tsx');
  const { SettingsView } = await importTsxModule('src/components/settings/SettingsView.tsx');
  const { ResearchView } = await importTsxModule('src/components/research/ResearchView.tsx');
  const { VoiceStudioView } = await importTsxModule('src/components/voice/VoiceStudioView.tsx');
  const { ActionLogView } = await importTsxModule('src/components/actions/ActionLogView.tsx');
  const { GlassIntroOverlay } = await importTsxModule('src/components/intro/GlassIntroOverlay.tsx');

  const islandHtml = ReactDOMServer.renderToStaticMarkup(React.createElement(DynamicIsland, {}));
  assert.ok(islandHtml.includes('Ready'), 'Collapsed DynamicIsland should display Ready status');

  const todayHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(TodayDashboard, {
      briefingTitle: 'Morning Briefing',
      briefingBody: 'Schedule synced',
      schedule: [],
      onRefreshSchedule: () => {},
      meetings: [],
      tasks: [],
      onToggleTask: () => {},
      onAddTask: () => {},
      messagesSummary: [],
      onOpenMessages: () => {},
      onOpenVoiceStudio: () => {},
      onOpenFullChat: () => {},
      focusMode: false,
      searchQuery: '',
    })
  );
  assert.ok(todayHtml.includes('Full-Day Work Schedule'), 'TodayDashboard should render work schedule');
  assert.ok(todayHtml.includes('Voice Access'), 'TodayDashboard should render right-side Voice Access');

  const actionHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(ActionsTimelineView, {
      actions: [],
      onUndoAction: () => {},
      routines: [],
      onToggleRoutine: () => {},
      onRunRoutine: () => {},
    })
  );
  assert.ok(actionHtml.includes('Activity Timeline'), 'ActionsTimelineView should render timeline');

  const memoryHtml = ReactDOMServer.renderToStaticMarkup(React.createElement(MemoryManager, {}));
  assert.ok(memoryHtml.includes('Personal Preferences'), 'MemoryManager should render Personal Preferences');

  const projectHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(ProjectList, { onSelectProject: () => {}, onStartDiscovery: () => {} })
  );
  assert.ok(projectHtml.includes('Guided Discovery'), 'ProjectList should render discovery header');

  const headerHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(Header, {
      greeting: 'Good morning',
      searchQuery: '',
      onSearchChange: () => {},
      metrics: {
        cpu_percent: 18,
        ram_used_gb: 6,
        ram_total_gb: 16,
        ram_available_gb: 10,
        ram_load_percent: 38,
        status: 'normal',
        active_tasks_count: 0,
        can_start_heavy_task: true,
        timestamp: 0,
      },
      activeModel: 'Local 8B',
      focusMode: false,
      onToggleFocusMode: () => {},
      onMinimizeToIsland: () => {},
      onMinimizeWindow: () => {},
      onExitRequest: () => {},
      unreadNotificationsCount: 0,
    })
  );
  assert.ok(headerHtml.includes('Local 8B'), 'Header should display active model telemetry');

  const settingsHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(SettingsView, {
      metrics: {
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
      },
      onChangeTheme: () => {},
      onExitApp: () => {},
    })
  );
  assert.ok(settingsHtml.includes('Configurable Safety Limits'), 'SettingsView should render Safety Limits');
  assert.ok(settingsHtml.includes('Appearance'), 'SettingsView should render Appearance & Spatial Theme switcher');
  assert.ok(settingsHtml.includes('Local AI Speed Benchmarks'), 'SettingsView should mount AiBenchmarksAndRoutingCard');
  assert.ok(settingsHtml.includes('AI Task Assignment'), 'SettingsView should render AI Task Assignment');

  const introHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(GlassIntroOverlay, { onComplete: () => {} })
  );
  assert.ok(introHtml.includes('aria-label="nexus"'), 'GlassIntroOverlay should render cursive nexus SVG draw');

  const researchHtml = ReactDOMServer.renderToStaticMarkup(React.createElement(ResearchView, {}));
  assert.ok(researchHtml.includes('Permissioned Legal'), 'ResearchView should render header');
  assert.ok(researchHtml.includes('Free Online APIs Hub'), 'ResearchView should render Free Online APIs Hub');

  const voiceHtml = ReactDOMServer.renderToStaticMarkup(
    React.createElement(VoiceStudioView, { onSendToChat: () => {} })
  );
  assert.ok(voiceHtml.includes('Voice Studio'), 'VoiceStudioView should render header');
  assert.ok(voiceHtml.includes('Start Listening'), 'VoiceStudioView should render Voice controls');

  const actionLogHtml = ReactDOMServer.renderToStaticMarkup(React.createElement(ActionLogView, { embedded: true }));
  assert.ok(actionLogHtml.includes('Level 2 Action Log'), 'ActionLogView should render embedded audit log');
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
});
