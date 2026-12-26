import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { defaults, loadSettings, profileFor, saveSettings } from './settings';
import { commitSettings } from './settings-commit';

const memory = new Map<string, string>();
beforeEach(() => {
  memory.clear();
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => memory.get(key) ?? null,
    setItem: (key: string, value: string) => memory.set(key, value),
    removeItem: (key: string) => memory.delete(key),
  });
});
afterEach(() => {
  vi.unstubAllGlobals();
});

it('does not remove a key when another profile is invalid or storage is unavailable', async () => {
  const draft = structuredClone(defaults);
  const change = vi.fn(async () => {});
  const shortcut = vi.fn(async () => {});
  profileFor(draft, 'asr').baseUrl = 'invalid';
  await expect(commitSettings(defaults, draft, shortcut, change)).rejects.toThrow('API');
  localStorage.setItem = () => {
    throw new Error('quota');
  };
  await expect(commitSettings(defaults, defaults, shortcut, change)).rejects.toThrow('quota');
  expect(change).not.toHaveBeenCalled();
});

it('restores the previous profile, backup and shortcut if a credential change fails', async () => {
  saveSettings(defaults);
  const before = new Map(memory);
  const draft = structuredClone(defaults);
  draft.composer.playbackShortcut = 'Ctrl+F3';
  draft.targetLanguage = '日语';
  const shortcut = vi.fn(async (_value: string) => {});
  await expect(
    commitSettings(defaults, draft, shortcut, async () => {
      expect(loadSettings().targetLanguage).toBe('日语');
      throw new Error('key failed');
    }),
  ).rejects.toThrow('key failed');
  expect(memory).toEqual(before);
  expect(shortcut.mock.calls).toEqual([['Ctrl+F3'], ['']]);
});

it('leaves no new settings or fallback after the first credential write fails', async () => {
  await expect(
    commitSettings(
      defaults,
      defaults,
      async () => {},
      async () => {
        throw new Error('failed');
      },
    ),
  ).rejects.toThrow('failed');
  expect(memory.size).toBe(0);
});

it.each(['first save', 'backup only', 'current and backup', 'unreadable current'])(
  'restores recovery data when the primary write fails (%s)',
  async (state) => {
    const key = 'voxbridge.settings.v1';
    if (state !== 'first save') saveSettings(defaults);
    if (state === 'backup only') memory.delete(key);
    if (state === 'current and backup') saveSettings({ ...defaults, targetLanguage: '日语' });
    if (state === 'unreadable current') {
      memory.set(key, '{broken');
      memory.set(`${key}.unreadable`, '{older');
    }
    const before = new Map(memory);
    const previous = loadSettings();
    const draft = structuredClone(previous);
    profileFor(draft, 'translation').baseUrl = 'https://unsaved.example/v1';
    const credential = vi.fn(async () => {});
    localStorage.setItem = (name, value) => {
      if (name === key) throw new Error('quota');
      memory.set(name, value);
    };
    await expect(commitSettings(previous, draft, async () => {}, credential)).rejects.toThrow(
      'quota',
    );
    expect(credential).not.toHaveBeenCalled();
    expect(loadSettings()).toEqual(previous);
    expect(memory).toEqual(before);
  },
);
