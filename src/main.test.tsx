import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { ReactElement } from 'react';

const windows = [
  './App',
  './components/SubtitleOverlay',
  './components/TextTranslationOverlay',
  './components/SelectionPanel',
  './components/Setup',
  './components/Uninstall',
  './components/UpdateSetup',
];
const loaded: string[] = [];
const dataset: Record<string, string> = {};
const render = vi.fn();
const preset = vi.fn();
const events = new EventTarget();
const ready = vi.fn();
events.addEventListener('voxbridge:ready', ready);

beforeEach(() => {
  vi.resetModules();
  vi.clearAllMocks();
  loaded.length = 0;
  delete dataset.overlay;
  vi.stubGlobal('window', events);
  vi.stubGlobal('document', { documentElement: { dataset }, getElementById: () => ({}) });
  for (const path of windows)
    vi.doMock(path, () => {
      loaded.push(path);
      return { default: () => null };
    });
  vi.doMock('./core/private-preset', () => ({ bootstrapPrivatePreset: preset }));
  vi.doMock('react-dom/client', () => ({ default: { createRoot: () => ({ render }) } }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

async function boot(label: string, search = '', desktop = true) {
  vi.stubGlobal('location', { search });
  vi.doMock('@tauri-apps/api/webviewWindow', () => ({
    getCurrentWebviewWindow: () => ({ label }),
  }));
  vi.doMock('@tauri-apps/api/core', () => ({ isTauri: () => desktop, invoke: vi.fn() }));
  await import('./main');
  await vi.dynamicImportSettled();
}

function rendered() {
  expect(render).toHaveBeenCalledOnce();
  expect(ready).not.toHaveBeenCalled();
  const [content, signal] = render.mock.calls[0][0].props.children as [
    ReactElement<{ bootstrapError?: string }>,
    ReactElement<unknown, () => null> | false,
  ];
  return { content, signal };
}

it.each(['SubtitleOverlay', 'TextTranslationOverlay', 'SelectionPanel'])(
  'loads only %s and keeps hidden windows transparent without splash or preset events',
  async (name) => {
    const labels: Record<string, string> = {
      SubtitleOverlay: 'subtitle',
      TextTranslationOverlay: 'text-overlay',
      SelectionPanel: 'selection',
    };
    await boot(labels[name]);
    expect(dataset.overlay).toBe('true');
    expect(loaded).toEqual([`./components/${name}`]);
    expect(rendered().signal).toBe(false);
    expect(preset).not.toHaveBeenCalled();
  },
);

it.each([
  ['', 'Setup'],
  ['?window=setup&mode=update', 'UpdateSetup'],
  ['?window=setup&mode=uninstall', 'Uninstall'],
])('loads just the requested setup mode %s', async (search, component) => {
  await boot('setup', search);
  expect(loaded).toEqual([`./components/${component}`]);
  expect(rendered().signal).toBeTruthy();
  expect(dataset.overlay).toBeUndefined();
  expect(preset).not.toHaveBeenCalled();
});

it('waits for the desktop preset and emits ready only in the committed layout effect', async () => {
  let resolve!: () => void;
  preset.mockReturnValueOnce(new Promise<void>((done) => (resolve = done)));
  await boot('main');
  expect(loaded).toEqual(['./App']);
  expect(preset).toHaveBeenCalledOnce();
  expect(render).not.toHaveBeenCalled();
  resolve();
  await vi.waitFor(() => expect(render).toHaveBeenCalledOnce());
  const { content, signal } = rendered();
  expect(content.props.bootstrapError).toBe('');
  const react = (await import('react')).default;
  const effect = vi.spyOn(react, 'useLayoutEffect').mockImplementation(() => {});
  if (!signal) throw new Error('Missing startup handoff');
  signal.type();
  expect(ready).not.toHaveBeenCalled();
  effect.mock.calls[0][0]();
  expect(ready).toHaveBeenCalledOnce();
});

it('surfaces failed preset imports without blocking the main window', async () => {
  preset.mockRejectedValueOnce(new Error('failed'));
  await boot('main');
  expect(rendered().content.props.bootstrapError).toContain('体验配置导入失败');
});

it('keeps browser preview in the main window without reading a native preset', async () => {
  await boot('setup', '?window=setup&mode=uninstall', false);
  expect(loaded).toEqual(['./App']);
  expect(rendered().signal).toBeTruthy();
  expect(preset).not.toHaveBeenCalled();
});
