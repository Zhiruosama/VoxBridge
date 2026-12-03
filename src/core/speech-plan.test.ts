import { describe, expect, it } from 'vitest';
import { SpeechConversation, plannedSpeech } from './speech-plan';
import { defaults, parseSettings } from './settings';
import { speechOptionDefaults } from './speech-options';

describe('contextual speech', () => {
  it('keeps bounded session history, replaces corrections and expires old conversations', () => {
    const history = new SpeechConversation();
    history.remember('one', 'remote', 'fifteen dollars', 0);
    const snapshot = history.snapshot(100);
    history.remember('one', 'remote', 'fifty dollars', 200);
    history.remember('self', 'self', 'really?', 300);
    expect(snapshot).toEqual([{ role: 'remote', text: 'fifteen dollars' }]);
    expect(history.snapshot(400)).toEqual([
      { role: 'remote', text: 'fifty dollars' },
      { role: 'self', text: 'really?' },
    ]);
    expect(history.snapshot(61_000)).toEqual([]);
    for (let i = 0; i < 20; i++) history.remember(String(i), 'remote', '中'.repeat(1000), 62_000);
    expect(history.snapshot(62_001).length).toBe(4);
    history.clear();
    expect(history.snapshot(62_001)).toEqual([]);
  });
  it('preserves voice identity and manual emotion, bounds automatic speed, and respects model capabilities', () => {
    const profile = {
      ...defaults.profiles[2],
      adapter: 'minimax_tts_ws' as const,
      modelId: 'speech-2.8-turbo',
      voice: 'my-voice',
      speed: 1.1,
    };
    const result = plannedSpeech(profile, {
      translation: 'Hello',
      speech: { emotion: 'happy', speed_multiplier: 1.05 },
    });
    expect(result.voice).toBe('my-voice');
    expect(result.speed).toBeCloseTo(1.155);
    expect(result.speechOptions).toEqual({ ...speechOptionDefaults, emotion: 'happy' });
    expect(profile.speechOptions).toBeUndefined();
    const manual = {
      ...profile,
      speechOptions: { ...speechOptionDefaults, emotion: 'calm' as const },
    };
    expect(
      plannedSpeech(manual, {
        translation: 'Hi',
        speech: { emotion: 'angry', speed_multiplier: 1.1 },
      }),
    ).toBe(manual);
    expect(
      plannedSpeech(profile, {
        translation: 'Hi',
        speech: { emotion: 'whisper', speed_multiplier: 8 },
      }),
    ).toMatchObject({ speed: 1.1, speechOptions: { emotion: 'auto' } });
    expect(
      plannedSpeech(
        { ...profile, modelId: 'new-model' },
        { translation: 'Hi', speech: { emotion: 'angry' } },
      ).speechOptions?.emotion,
    ).toBe('auto');
  });
  it('reaches past brief replies in casual mode while standard mode keeps the latest three self turns', () => {
    const history = new SpeechConversation();
    history.remember('old-topic', 'remote', 'Old topic', 0);
    for (let i = 0; i < 5; i++) history.remember(`self-${i}`, 'self', `发言 ${i}`, 3100 + i);
    history.remember('choice', 'remote', 'Aster or Rowen?', 5000);
    const fragments = ['Yeah.', 'Right.', 'Maybe.', 'Wait.', 'Oh.', 'Mm-hm.', 'Okay.'];
    fragments.forEach((text, i) => history.remember(`fragment-${i}`, 'remote', text, 6000 + i));
    history.remember('choice', 'remote', 'Aster or Rowan?', 9000);

    expect(history.outgoingSnapshot('conversation', 46_000)).toEqual([
      ...[0, 1, 2, 3, 4].map((i) => ({ role: 'self', text: `发言 ${i}` })),
      { role: 'remote', text: 'Aster or Rowan?' },
      ...fragments.map((text) => ({ role: 'remote', text })),
    ]);
    const standardTurns = [2, 3, 4].map((i) => ({ role: 'self', text: `发言 ${i}` }));
    expect(history.outgoingSnapshot('standard', 46_000)).toEqual(standardTurns);
    expect(history.outgoingSnapshot(null, 46_000)).toEqual(standardTurns);
    expect(history.outgoingSnapshot('conversation', 50_001)).not.toContainEqual({
      role: 'remote',
      text: 'Aster or Rowan?',
    });
  });

  it('bounds the expanded window and keeps a recent self turn through a burst of remote captions', () => {
    const history = new SpeechConversation();
    history.remember('self', 'self', '我看过两个版本。', 1000);
    for (let i = 0; i < 20; i++) history.remember(`remote-${i}`, 'remote', `Okay ${i}.`, 2000 + i);
    const turns = history.outgoingSnapshot('conversation', 3000);
    expect(turns).toHaveLength(18);
    expect(turns[0]).toEqual({ role: 'self', text: '我看过两个版本。' });
    expect(turns[1]).toEqual({ role: 'remote', text: 'Okay 3.' });
    expect(turns.at(-1)).toEqual({ role: 'remote', text: 'Okay 19.' });
  });

  it('stops expanding when the latest captions have enough text and enforces the character budget', () => {
    const history = new SpeechConversation();
    history.remember('self', 'self', '自己说的话', 1000);
    for (let i = 0; i < 9; i++) {
      history.remember(`remote-${i}`, 'remote', `句 ${i}`.padEnd(100, '字'), 2000 + i);
    }
    const longTurns = history.outgoingSnapshot('conversation', 3000);
    expect(longTurns).toHaveLength(7);
    expect(longTurns[0]).toEqual({ role: 'self', text: '自己说的话' });
    expect(longTurns[1].text).toMatch(/^句 3/);

    history.clear();
    history.remember('large', 'self', '字'.repeat(1200), 64_000);
    history.remember('question', 'remote', 'Aster or Rowan?', 64_001);
    expect(history.outgoingSnapshot('conversation', 64_002)).toEqual([
      { role: 'remote', text: 'Aster or Rowan?' },
    ]);
  });
  it('persists the speech and outgoing context preferences', () => {
    expect(parseSettings(defaults).composer.contextualSpeech).toBeUndefined();
    const settings = structuredClone(defaults);
    settings.composer.contextualSpeech = true;
    expect(parseSettings(settings).composer.contextualSpeech).toBe(true);
    expect(parseSettings(settings).composer.outgoingContext).toBe(true);
    settings.composer.outgoingContext = false;
    expect(parseSettings(settings).composer.outgoingContext).toBe(false);
  });
});
