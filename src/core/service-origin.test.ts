import { expect, it, vi } from 'vitest';
import { defaults, profileFor } from './settings';
import { approveSettingsSave, changedOrigin } from './service-origin';

function setup() {
  const saved = structuredClone(defaults);
  profileFor(saved, 'translation').baseUrl = 'https://one.example/v1';
  profileFor(saved, 'tts').baseUrl = 'wss://speech.example/ws';
  const draft = structuredClone(saved);
  const confirm = vi.fn(async () => true);
  const exists = vi.fn(async (_id: string) => true);
  const approve = (replacing?: string) =>
    approveSettingsSave(saved, draft, replacing, exists, confirm);
  return { saved, draft, approve, exists, confirm };
}

it('compares normalized origins, including schemes and non-default ports, without exposing URL paths', () => {
  const { saved, draft } = setup();
  const text = profileFor(draft, 'translation');
  text.baseUrl = 'https://ONE.example:443/another/path';
  expect(changedOrigin(saved, text)).toBeNull();
  text.baseUrl = 'https://one.example:8443/private';
  expect(changedOrigin(saved, text)).toMatchObject({
    before: 'https://one.example',
    after: 'https://one.example:8443',
  });
  text.baseUrl = 'wss://one.example/';
  expect(changedOrigin(saved, text)?.after).toBe('wss://one.example');
});

it('checks all edited tabs before the save, including an inactive profile, and fails closed on cancellation', async () => {
  const { draft, confirm, approve } = setup();
  profileFor(draft, 'translation').baseUrl = 'https://other.example/path';
  profileFor(draft, 'tts').baseUrl = 'wss://other-speech.example/ws';
  draft.active.translation = 'new-profile';
  confirm.mockResolvedValueOnce(false);
  expect(await approve()).toBeNull();
  expect(confirm).toHaveBeenCalledWith([
    expect.objectContaining({ after: 'https://other.example', stage: 'translation' }),
    expect.objectContaining({ after: 'wss://other-speech.example', stage: 'tts' }),
  ]);
});

it('exempts only the profile receiving a new key and checks unrelated changes on deletion', async () => {
  const { draft, confirm, approve, exists } = setup();
  const text = profileFor(draft, 'translation');
  text.baseUrl = 'https://other.example';
  const speech = profileFor(draft, 'tts');
  speech.baseUrl = 'wss://other-speech.example';
  expect(await approve(text.id)).not.toBeNull();
  expect(exists).not.toHaveBeenCalledWith(text.id);
  expect(confirm).toHaveBeenCalledWith([expect.objectContaining({ id: speech.id })]);
  draft.profiles = draft.profiles.filter((p) => p.id !== text.id);
  confirm.mockResolvedValueOnce(false);
  expect(await approve()).toBeNull();
  expect(exists).not.toHaveBeenCalledWith(text.id);
  expect(confirm).toHaveBeenCalledTimes(2);
});

it('does not prompt for keyless first setup but checks existing credentials even if the old address was blank', async () => {
  const { draft, confirm, approve, exists } = setup();
  const asr = profileFor(draft, 'asr');
  asr.baseUrl = 'https://asr.example';
  exists.mockResolvedValueOnce(false);
  expect(await approve()).not.toBeNull();
  expect(confirm).not.toHaveBeenCalled();
  await approve();
  expect(confirm).toHaveBeenCalledWith([
    expect.objectContaining({ id: asr.id, before: '', after: asr.baseUrl }),
  ]);
});

it('binds approval to the exact reviewed snapshot and never caches it for another destination', async () => {
  const { draft, confirm, approve } = setup();
  const text = profileFor(draft, 'translation');
  text.baseUrl = 'https://reviewed.example';
  confirm.mockImplementationOnce(async () => {
    text.baseUrl = 'https://later.example';
    return true;
  });
  const approved = await approve();
  expect(profileFor(approved!, 'translation').baseUrl).toBe('https://reviewed.example');
  confirm.mockResolvedValueOnce(false);
  expect(await approve()).toBeNull();
  expect(confirm).toHaveBeenLastCalledWith([
    expect.objectContaining({ after: 'https://later.example' }),
  ]);
});

it('fails closed on malformed endpoints and credential status errors', async () => {
  const { draft, confirm, approve, exists } = setup();
  const text = profileFor(draft, 'translation');
  text.baseUrl = 'https://invalid.example/?private';
  await expect(approve()).rejects.toThrow('地址');
  expect(exists).not.toHaveBeenCalled();
  text.baseUrl = 'https://valid.example';
  exists.mockRejectedValueOnce(new Error('Unavailable'));
  await expect(approve()).rejects.toThrow('Unavailable');
  expect(confirm).not.toHaveBeenCalled();
});
