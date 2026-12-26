import { expect, it } from 'vitest';
import { defaults, profileFor, translationRequestProfile } from './settings';
import { applyPreferences, mergeQuickChanges, textToolSettings } from './settings-draft';
import { updateSpeechProfile } from './speech-presets';

it('previews appearance without routing automatic or selection requests through the draft', () => {
  const saved = structuredClone(defaults);
  profileFor(saved, 'translation').baseUrl = 'https://saved.example/v1';
  const draft = structuredClone(saved);
  profileFor(draft, 'translation').baseUrl = 'https://draft.example/v1';
  draft.uiLanguage = 'ru';
  draft.textOverlay.fontSize++;
  const tools = textToolSettings(saved, draft);
  expect(translationRequestProfile(tools).baseUrl).toBe('https://saved.example/v1');
  expect(tools.textOverlay).toEqual(draft.textOverlay);
  expect(tools.uiLanguage).toBe('ru');
  expect(translationRequestProfile(textToolSettings(draft, draft)).baseUrl).toBe(
    'https://draft.example/v1',
  );
});

it('rebases queued overlay and update switches on the committed or rolled-back settings', () => {
  const before = structuredClone(defaults);
  const after = structuredClone(before);
  profileFor(after, 'translation').baseUrl = 'https://new.example/v1';
  after.subtitle.fontSize++;
  const pending = { content: 'bilingual', automaticUpdates: false } as const;
  for (const current of [after, before]) {
    const merged = applyPreferences(current, pending);
    expect(merged.profiles).toBe(current.profiles);
    expect(merged.subtitle).toEqual({ ...current.subtitle, content: 'bilingual' });
    expect(merged.automaticUpdates).toBe(false);
    expect(applyPreferences(current, { automaticUpdates: true }).subtitle).toBe(current.subtitle);
  }
});

it('keeps unrelated drafts when quick changes are persisted', () => {
  const saved = structuredClone(defaults);
  const draft = structuredClone(saved);
  profileFor(draft, 'tts').baseUrl = 'https://draft.example';
  draft.audio.inputDeviceId = 'unsaved';
  draft.active.translation = 'unsaved';
  draft.composer.route = 'preview';
  const quick = updateSpeechProfile(saved, { speed: 1.4 });
  quick.targetLanguage = '日语';
  quick.audio = { ...saved.audio, monitorEnabled: true };
  const merged = mergeQuickChanges(draft, saved, quick);
  expect(profileFor(quick, 'tts').baseUrl).toBe('');
  expect(profileFor(merged, 'tts')).toMatchObject({ speed: 1.4, baseUrl: 'https://draft.example' });
  expect(merged.targetLanguage).toBe('日语');
  expect(merged.active.translation).toBe('unsaved');
  expect(merged.audio).toMatchObject({ inputDeviceId: 'unsaved', monitorEnabled: true });
  expect(merged.composer.route).toBe('preview');
});
