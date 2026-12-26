import { expect, it, vi } from 'vitest';
import { SendQueue } from './send-queue';
import { defaults, profileFor } from './settings';
import type { SpeechProgress } from './types';
function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((r) => (resolve = r));
  return { promise, resolve };
}
function fixture() {
  const settings = structuredClone(defaults);
  settings.audio.sendDeviceId = 'virtual';
  for (const p of settings.profiles) {
    p.name = 'Test';
    p.baseUrl = p.stage === 'tts' ? 'wss://example.com' : 'https://example.com';
    p.modelId = 'model';
    p.voice = 'voice';
  }
  const playing = new Map<string, ReturnType<typeof deferred>>();
  const progress = new Map<string, (event: SpeechProgress) => void>();
  const order: string[] = [];
  const play = vi.fn(async (...args: any[]) => {
    const id = typeof args[0] === 'object' && 'sendDeviceId' in args[0] ? args[2] : args[4];
    order.push(id);
    progress.set(id, args.at(-1));
    progress.get(id)!({ requestId: id, phase: 'playing' });
    const gate = deferred();
    playing.set(id, gate);
    await gate.promise;
  });
  const deps = {
    detectLanguage: vi.fn(async () => '简体中文'),
    translate: vi.fn(async (_p: any, text: string) => text + ' translated'),
    speak: play,
    prepare: vi.fn(async () => {}),
    playPrepared: play,
    discardPrepared: vi.fn(async () => {}),
    togglePlayback: vi.fn(async (_id: string) => {}),
    cancelTranslation: vi.fn(async () => {}),
    stopSpeech: vi.fn(async (id: string) => {
      playing.get(id)?.resolve();
    }),
  };
  const queue = new SendQueue(deps);
  const accepted = vi.fn(),
    translation = vi.fn();
  const enqueue = (id: string) =>
    queue.run(
      { id, text: id, settings, action: 'speak' },
      { accepted, translation, phase: () => {} },
    );
  const submit = (
    id: string,
    key: string,
    check: () => Promise<undefined>,
    onCancel?: () => void,
  ) =>
    queue.run(
      { id, text: id, settings, action: 'speak' },
      { accepted: () => accepted(id), translation, phase: () => {} },
      { key, check, onCancel },
    );
  return {
    queue,
    deps,
    settings,
    playing,
    progress,
    order,
    enqueue,
    submit,
    accepted,
    translation,
  };
}
it('protects replacement keys from paused and retryable jobs targeting the old origin', async () => {
  const f = fixture();
  f.queue.pause();
  const send = f.enqueue('frozen');
  for (const stage of ['translation', 'tts'] as const) {
    const profile = profileFor(f.settings, stage);
    expect(f.queue.conflictsWithKey({ ...profile, baseUrl: profile.baseUrl + '/other' })).toBe(
      false,
    );
    expect(
      f.queue.conflictsWithKey({
        ...profile,
        id: 'unrelated',
        baseUrl: 'https://elsewhere.example',
      }),
    ).toBe(false);
    expect(f.queue.conflictsWithKey({ ...profile, baseUrl: 'https://elsewhere.example' })).toBe(
      true,
    );
  }
  const changed = { ...profileFor(f.settings, 'tts'), baseUrl: 'wss://elsewhere.example' };
  f.deps.speak.mockRejectedValueOnce(new Error('failed'));
  f.queue.resume();
  await vi.waitFor(() => expect(f.queue.snapshot().items[0]?.status).toBe('failed'));
  expect(f.queue.conflictsWithKey(changed)).toBe(true);
  await f.queue.cancel('frozen');
  await send;
  expect(f.queue.conflictsWithKey(changed)).toBe(false);
});
it('deduplicates a draft in flight, admits parallel checks in click order and keeps origins independent', async () => {
  const f = fixture(),
    first = deferred();
  const slow = vi.fn(async () => {
    await first.promise;
    return undefined;
  });
  const quick = vi.fn(async () => undefined);
  const a = f.submit('one', 'main:1', slow);
  const duplicate = f.submit('duplicate', 'main:1', slow);
  const b = f.submit('two', 'main:2', quick);
  const c = f.submit('three', 'overlay:1', quick);
  await duplicate;
  expect(slow).toHaveBeenCalledTimes(1);
  expect(quick).toHaveBeenCalledTimes(2);
  expect(f.accepted).not.toHaveBeenCalled();
  expect(f.deps.translate).not.toHaveBeenCalled();
  expect(f.queue.snapshot().items.map((j) => j.id)).toEqual(['one', 'two', 'three']);
  first.resolve();
  await vi.waitFor(() => expect(f.order).toEqual(['one:0']));
  expect(f.accepted.mock.calls).toEqual([['one'], ['two'], ['three']]);
  f.playing.get('one:0')!.resolve();
  await a;
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:0']));
  f.playing.get('two:0')!.resolve();
  await b;
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:0', 'three:0']));
  f.playing.get('three:0')!.resolve();
  await c;
});
it('releases later submissions after failed checks and allows retrying the same draft', async () => {
  const f = fixture(),
    first = deferred();
  const bad = f.submit('bad', 'main:1', async () => {
    await first.promise;
    throw new Error('output disconnected');
  });
  const good = f.submit('good', 'main:2', async () => undefined);
  first.resolve();
  await expect(bad).rejects.toThrow('disconnected');
  await vi.waitFor(() => expect(f.order).toEqual(['good:0']));
  expect(f.accepted.mock.calls).toEqual([['good']]);
  const retry = f.submit('retry', 'main:1', async () => undefined);
  await vi.waitFor(() => expect(f.accepted).toHaveBeenLastCalledWith('retry'));
  await f.queue.clear();
  await Promise.all([good, retry]);
});
it('cancels pending checks without clearing their drafts or reviving late results', async () => {
  const f = fixture(),
    first = deferred(),
    cancelled = vi.fn();
  const a = f.submit(
    'one',
    'recording:1',
    async () => {
      await first.promise;
      return undefined;
    },
    cancelled,
  );
  const b = f.submit('two', 'main:2', async () => undefined);
  await Promise.resolve();
  await f.queue.edit('one', 'replacement');
  expect(f.queue.snapshot().items[0]).toMatchObject({ text: 'one', status: 'checking' });
  f.queue.cancelCheck('recording:1');
  expect(await a).toBe('stopped');
  expect(cancelled).toHaveBeenCalledTimes(1);
  first.resolve();
  await vi.waitFor(() => expect(f.order).toEqual(['two:0']));
  expect(f.accepted.mock.calls).toEqual([['two']]);
  f.playing.get('two:0')!.resolve();
  await b;
});
it('never admits checked drafts while disposing a queue waiting for the first check', async () => {
  const f = fixture(),
    first = deferred();
  const a = f.submit('one', 'main:1', async () => {
    await first.promise;
    return undefined;
  });
  const b = f.submit('two', 'main:2', async () => undefined);
  await Promise.resolve();
  await f.queue.clear();
  first.resolve();
  await Promise.all([a, b]);
  expect(f.accepted).not.toHaveBeenCalled();
  expect(f.queue.busy).toBe(false);
  expect(f.deps.translate).not.toHaveBeenCalled();
});
it('accepts multiple messages, prefetches only the next one, and serializes output', async () => {
  const f = fixture();
  const results = [f.enqueue('one'), f.enqueue('two'), f.enqueue('three')];
  expect(f.accepted).toHaveBeenCalledTimes(3);
  await vi.waitFor(() => expect(f.queue.snapshot().items[1].status).toBe('ready'));
  expect(f.order).toEqual(['one:0']);
  expect(f.deps.prepare).toHaveBeenCalledTimes(1);
  expect(f.deps.translate).toHaveBeenCalledTimes(2);
  f.playing.get('one:0')!.resolve();
  await results[0];
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:0']));
  await vi.waitFor(() => expect(f.deps.prepare).toHaveBeenCalledTimes(2));
  f.playing.get('two:0')!.resolve();
  await results[1];
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:0', 'three:0']));
  f.playing.get('three:0')!.resolve();
  await results[2];
  expect(f.queue.busy).toBe(false);
});
it('holds a faster second preparation behind a slow first translation', async () => {
  const f = fixture(),
    first = deferred();
  f.deps.translate.mockImplementation(async (_p, text) => {
    if (text === 'one') await first.promise;
    return text;
  });
  const a = f.enqueue('one'),
    b = f.enqueue('two');
  await vi.waitFor(() => expect(f.deps.prepare).toHaveBeenCalledTimes(1));
  expect(f.order).toEqual([]);
  first.resolve();
  await vi.waitFor(() => expect(f.order).toEqual(['one:0']));
  f.playing.get('one:0')!.resolve();
  await a;
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:0']));
  f.playing.get('two:0')!.resolve();
  await b;
});
it('stop cancels current output and pauses remaining prepared messages until resumed', async () => {
  const f = fixture();
  const a = f.enqueue('one'),
    b = f.enqueue('two');
  await vi.waitFor(() => expect(f.queue.snapshot().items[1].status).toBe('ready'));
  await f.queue.stop();
  expect(await a).toBe('stopped');
  expect(f.queue.snapshot().paused).toBe(true);
  expect(f.order).toEqual(['one:0']);
  f.queue.resume();
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:0']));
  f.playing.get('two:0')!.resolve();
  await b;
});
it('pauses and resumes the active speech without handing playback to the next item', async () => {
  const f = fixture();
  const one = f.enqueue('one');
  const two = f.enqueue('two');
  await vi.waitFor(() => expect(f.queue.snapshot().items[1].status).toBe('ready'));
  await f.queue.togglePlayback('two');
  expect(f.deps.togglePlayback).not.toHaveBeenCalled();
  await f.queue.togglePlayback('one');
  expect(f.deps.togglePlayback).toHaveBeenLastCalledWith('one:0');
  f.progress.get('one:0')!({ requestId: 'one:0', phase: 'playbackPaused' });
  expect(f.queue.snapshot()).toMatchObject({
    paused: false,
    items: [
      { id: 'one', status: 'playbackPaused', active: true },
      { id: 'two', status: 'ready' },
    ],
  });
  expect(f.order).toEqual(['one:0']);
  await f.queue.togglePlayback('one');
  expect(f.deps.togglePlayback).toHaveBeenCalledTimes(2);
  f.progress.get('one:0')!({ requestId: 'one:0', phase: 'playing' });
  expect(f.queue.snapshot().items[0].status).toBe('playing');
  f.playing.get('one:0')!.resolve();
  expect(await one).toBe('completed');
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:0']));
  f.playing.get('two:0')!.resolve();
  expect(await two).toBe('completed');
});
it('skips a failed message and retries it after content already waiting', async () => {
  const f = fixture();
  f.deps.translate.mockRejectedValueOnce(new Error('network failed'));
  const a = f.enqueue('one'),
    b = f.enqueue('two'),
    c = f.enqueue('three');
  await vi.waitFor(() => expect(f.order).toEqual(['two:0']));
  expect(f.queue.snapshot().items[0]).toMatchObject({ status: 'failed', text: 'one' });
  expect(f.queue.snapshot().paused).toBe(false);
  await f.queue.retry('one');
  expect(f.queue.snapshot().items.map((item) => item.id)).toEqual(['two', 'three', 'one']);
  f.playing.get('two:0')!.resolve();
  await b;
  await vi.waitFor(() => expect(f.order).toEqual(['two:0', 'three:0']));
  f.playing.get('three:0')!.resolve();
  await c;
  await vi.waitFor(() => expect(f.order).toEqual(['two:0', 'three:0', 'one:1']));
  f.playing.get('one:1')!.resolve();
  await a;
});
it('repeated retry failures do not block new submissions or leave the composer busy', async () => {
  const f = fixture();
  f.deps.translate.mockImplementation(async (_p, text) => {
    if (text === 'bad') throw new Error('network failed');
    return text;
  });
  const bad = f.enqueue('bad');
  await vi.waitFor(() => expect(f.queue.snapshot().items[0].status).toBe('failed'));
  expect(f.queue.busy).toBe(false);
  await f.queue.retry('bad');
  const good = f.enqueue('good');
  await vi.waitFor(() => expect(f.order).toEqual(['good:0']));
  expect(f.queue.snapshot().items[0].status).toBe('failed');
  f.playing.get('good:0')!.resolve();
  await good;
  expect(f.queue.busy).toBe(false);
  await f.queue.cancel('bad');
  expect(await bad).toBe('stopped');
});
it('skips a prefetch failure without interrupting current playback or later messages', async () => {
  const f = fixture();
  f.deps.prepare.mockRejectedValueOnce(new Error('synthesis failed'));
  const a = f.enqueue('one'),
    b = f.enqueue('two'),
    c = f.enqueue('three');
  await vi.waitFor(() => expect(f.queue.snapshot().items[1].status).toBe('failed'));
  await vi.waitFor(() => expect(f.queue.snapshot().items[2].status).toBe('ready'));
  expect(f.order).toEqual(['one:0']);
  f.playing.get('one:0')!.resolve();
  await a;
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'three:0']));
  f.playing.get('three:0')!.resolve();
  await c;
  await f.queue.cancel('two');
  await b;
});
it('continues after playback failure and keeps failed entries available', async () => {
  const f = fixture();
  f.deps.speak.mockRejectedValueOnce(new Error('output failed'));
  const a = f.enqueue('one'),
    b = f.enqueue('two');
  await vi.waitFor(() => expect(f.order).toEqual(['two:0']));
  expect(f.queue.snapshot().items[0].status).toBe('failed');
  f.playing.get('two:0')!.resolve();
  await b;
  await f.queue.cancel('one');
  await a;
});
it('keeps a 2001-character translation local and waits for explicit confirmation to synthesize it', async () => {
  const f = fixture(),
    long = 'x'.repeat(2001);
  f.settings.targetLanguage = '英语';
  f.deps.translate.mockResolvedValueOnce(long);
  const done = f.enqueue('source');
  await vi.waitFor(() => expect(f.queue.snapshot().items[0].status).toBe('failed'));
  expect(f.queue.failedTranslation('source')).toEqual({ text: long, route: 'send' });
  expect(JSON.stringify(f.queue.snapshot())).not.toContain(long);
  expect(f.translation).not.toHaveBeenCalled();
  f.queue.speakTranslation('source', long);
  f.queue.speakTranslation('source', ' ');
  expect(f.deps.speak).not.toHaveBeenCalled();
  f.settings.targetLanguage = '日语';
  const edited = 'a'.repeat(1999) + '😀';
  f.queue.speakTranslation('source', edited);
  f.queue.speakTranslation('source', 'duplicate');
  await vi.waitFor(() => expect(f.order).toEqual(['source:1']));
  expect(f.deps.translate).toHaveBeenCalledTimes(1);
  expect(f.deps.detectLanguage).toHaveBeenCalledTimes(1);
  expect(f.deps.speak.mock.calls[0][0].language).toBe('英语');
  expect(f.deps.speak.mock.calls[0][1]).toBe(edited);
  expect(f.translation).toHaveBeenCalledWith(edited, 'source');
  f.playing.get('source:1')!.resolve();
  await done;
  expect(f.queue.failedTranslation('source')).toBeUndefined();
});
it('keeps failed preview translations on preview and drops stale translations after source edits', async () => {
  const f = fixture();
  f.settings.composer.route = 'preview';
  f.settings.audio.previewDeviceId = 'headset';
  f.deps.speak.mockRejectedValueOnce(new Error('output failed'));
  const done = f.enqueue('source');
  await vi.waitFor(() =>
    expect(f.queue.failedTranslation('source')).toEqual({
      text: 'source translated',
      route: 'preview',
    }),
  );
  f.deps.speak.mockRejectedValueOnce(new Error('output failed'));
  f.queue.speakTranslation('source', 'edited');
  await vi.waitFor(() => expect(f.queue.failedTranslation('source')?.text).toBe('edited'));
  expect(f.deps.speak.mock.calls[1][3]).toBe('preview');
  f.deps.translate.mockRejectedValueOnce(new Error('new translation failed'));
  await f.queue.edit('source', 'new source');
  await vi.waitFor(() => expect(f.queue.snapshot().items[0].status).toBe('failed'));
  expect(f.queue.failedTranslation('source')).toBeUndefined();
  f.queue.speakTranslation('source', 'stale');
  expect(f.deps.speak).toHaveBeenCalledTimes(2);
  await f.queue.cancel('source');
  await done;
});
it('preserves manual pause during failure and retry, then resumes despite failed rows', async () => {
  const f = fixture(),
    gate = deferred();
  f.deps.translate.mockImplementation(async (_p, text) => {
    if (text === 'bad') {
      await gate.promise;
      throw new Error('network failed');
    }
    return text;
  });
  const bad = f.enqueue('bad'),
    good = f.enqueue('good');
  f.queue.pause();
  gate.resolve();
  await vi.waitFor(() => expect(f.queue.snapshot().items[0].status).toBe('failed'));
  expect(f.queue.snapshot().paused).toBe(true);
  f.queue.resume();
  await vi.waitFor(() => expect(f.order).toEqual(['good:0']));
  f.queue.pause();
  await f.queue.retry('bad');
  expect(f.queue.snapshot().paused).toBe(true);
  f.playing.get('good:0')!.resolve();
  await good;
  expect(f.order).toEqual(['good:0']);
  f.queue.resume();
  await vi.waitFor(() => expect(f.queue.snapshot().items[0].status).toBe('failed'));
  await f.queue.cancel('bad');
  await bad;
});
it('editing a prepared waiting message discards the old audio and keeps FIFO position', async () => {
  const f = fixture();
  const a = f.enqueue('one'),
    b = f.queue.run(
      {
        id: 'two',
        text: 'two',
        settings: f.settings,
        action: 'speak',
        detection: { language: '英语' },
      },
      { accepted: f.accepted, translation: f.translation, phase: () => {} },
    );
  await vi.waitFor(() => expect(f.queue.snapshot().items[1].status).toBe('ready'));
  await f.queue.edit('two', 'edited');
  await vi.waitFor(() => expect(f.deps.prepare).toHaveBeenCalledTimes(2));
  expect(f.queue.snapshot().items[1].text).toBe('edited');
  f.playing.get('one:0')!.resolve();
  await a;
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:1']));
  expect(f.translation).toHaveBeenLastCalledWith('edited translated', 'edited');
  f.playing.get('two:1')!.resolve();
  await b;
});
it('canceling a waiting item never plays it, and invalid/full submissions do not clear input', async () => {
  const f = fixture();
  const a = f.enqueue('one'),
    b = f.enqueue('two');
  await vi.waitFor(() => expect(f.queue.snapshot().items[1].status).toBe('ready'));
  await f.queue.cancel('two');
  expect(await b).toBe('stopped');
  f.playing.get('one:0')!.resolve();
  await a;
  expect(f.order).toEqual(['one:0']);
  expect(() =>
    f.queue.run(
      { id: 'empty', text: '', settings: f.settings, action: 'speak' },
      { phase: () => {}, translation: () => {} },
    ),
  ).toThrow();
});
it('late cleanup of an edited preparation cannot unlock newer audio output', async () => {
  const f = fixture(),
    cleanup = deferred();
  const a = f.enqueue('one'),
    b = f.enqueue('two'),
    c = f.enqueue('three');
  await vi.waitFor(() => expect(f.queue.snapshot().items[1].status).toBe('ready'));
  f.deps.discardPrepared.mockImplementation(async (id?: string) => {
    if (id === 'two:0') await cleanup.promise;
  });
  const editing = f.queue.edit('two', 'replacement');
  f.playing.get('one:0')!.resolve();
  await a;
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:1']));
  cleanup.resolve();
  await editing;
  await vi.waitFor(() =>
    expect(f.queue.snapshot().items.find((i) => i.id === 'three')?.status).toBe('ready'),
  );
  expect(f.queue.snapshot().items.find((i) => i.id === 'two')?.active).toBe(true);
  expect(f.order).toHaveLength(2);
  f.playing.get('two:1')!.resolve();
  await b;
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:1', 'three:0']));
  f.playing.get('three:0')!.resolve();
  await c;
});
it('bounds the queue and clears all pending preparations on disposal', async () => {
  const f = fixture();
  const promises = Array.from({ length: 10 }, (_, i) => f.enqueue('message-' + i));
  expect(() => f.enqueue('overflow')).toThrow('队列已满');
  expect(f.accepted).toHaveBeenCalledTimes(10);
  await f.queue.clear();
  await Promise.all(promises);
  expect(f.queue.snapshot().items).toEqual([]);
});
it('keeps ten failures recoverable and frees capacity only after explicit confirmation', async () => {
  const f = fixture();
  f.deps.translate.mockRejectedValue(new Error('network failed'));
  const failed = Array.from({ length: 10 }, (_, index) => f.enqueue('bad-' + index));
  await vi.waitFor(() => expect(f.queue.busy).toBe(false));
  expect(() => f.enqueue('eleven')).toThrow('查看失败项');
  const removal = f.queue.prepareClearFailed();
  expect(removal.count).toBe(10);
  expect(f.queue.snapshot().items).toHaveLength(10);
  expect(f.deps.translate).toHaveBeenCalledTimes(10);
  expect(f.deps.speak).not.toHaveBeenCalled();
  removal.confirm();
  expect(await Promise.all(failed)).toEqual(Array(10).fill('stopped'));
  expect(f.queue.snapshot().items).toHaveLength(0);
  f.deps.translate.mockResolvedValueOnce('ready');
  const next = f.enqueue('eleven');
  await vi.waitFor(() => expect(f.order).toEqual(['eleven:0']));
  f.playing.get('eleven:0')!.resolve();
  expect(await next).toBe('completed');
});
it('clears only the failed generations shown for confirmation, preserving active and newer work', async () => {
  const f = fixture();
  f.deps.translate.mockImplementation(async (_p, text) => {
    if (text === 'good') return 'ready';
    throw new Error('failed');
  });
  const a = f.enqueue('a'),
    b = f.enqueue('b');
  await vi.waitFor(() => expect(f.queue.busy).toBe(false));
  const removal = f.queue.prepareClearFailed();
  await f.queue.retry('b');
  const c = f.enqueue('c'),
    good = f.enqueue('good');
  await vi.waitFor(() => expect(f.order).toEqual(['good:0']));
  removal.confirm();
  expect(await a).toBe('stopped');
  expect(f.queue.snapshot().items.map((j) => [j.id, j.status])).toEqual([
    ['b', 'failed'],
    ['c', 'failed'],
    ['good', 'playing'],
  ]);
  expect(f.queue.snapshot().paused).toBe(false);
  expect(f.deps.stopSpeech).not.toHaveBeenCalled();
  f.playing.get('good:0')!.resolve();
  await good;
  f.queue.prepareClearFailed().confirm();
  await Promise.all([b, c]);
});

it('applies monitoring changes when a prefetched message reaches playback', async () => {
  const f = fixture();
  const a = f.enqueue('one'),
    b = f.enqueue('two');
  await vi.waitFor(() => expect(f.queue.snapshot().items[1].status).toBe('ready'));
  await f.queue.setMonitoring(true);
  f.playing.get('one:0')!.resolve();
  await a;
  await vi.waitFor(() => expect(f.order).toEqual(['one:0', 'two:0']));
  expect(f.deps.playPrepared.mock.calls[1][0].monitorEnabled).toBe(true);
  f.playing.get('two:0')!.resolve();
  await b;
});

it('shows each queued message target from its submission snapshot', async () => {
  const f = fixture();
  f.settings.targetLanguage = '英语';
  const a = f.enqueue('one');
  f.settings.targetLanguage = '日语';
  const b = f.enqueue('two');
  f.settings.targetLanguage = '简体中文';
  expect(f.queue.snapshot().items.map((item) => item.targetLanguage)).toEqual(['英语', '日语']);
  await f.queue.clear();
  await Promise.all([a, b]);
});

it('editing a failed row rejoins the tail without blocking content already playing', async () => {
  const f = fixture();
  f.deps.translate.mockRejectedValueOnce(new Error('network failed'));
  const a = f.enqueue('one'),
    b = f.enqueue('two');
  await vi.waitFor(() => expect(f.order).toEqual(['two:0']));
  await f.queue.edit('one', 'replacement');
  expect(f.queue.snapshot().items.map((item) => item.id)).toEqual(['two', 'one']);
  expect(f.order).toEqual(['two:0']);
  f.playing.get('two:0')!.resolve();
  await b;
  await vi.waitFor(() => expect(f.order).toEqual(['two:0', 'one:1']));
  expect(f.translation).toHaveBeenLastCalledWith('replacement translated', 'replacement');
  f.playing.get('one:1')!.resolve();
  await a;
});
it('stop skips retained failures when cancelling the next pending request', async () => {
  const f = fixture(),
    gate = deferred();
  f.deps.translate.mockRejectedValueOnce(new Error('network failed'));
  const bad = f.enqueue('bad');
  await vi.waitFor(() => expect(f.queue.snapshot().items[0].status).toBe('failed'));
  f.deps.translate.mockImplementation(async () => {
    await gate.promise;
    return 'translated';
  });
  const good = f.enqueue('good');
  await vi.waitFor(() => expect(f.deps.translate).toHaveBeenCalledTimes(2));
  await f.queue.stop();
  expect(await good).toBe('stopped');
  expect(f.queue.snapshot().items.map((item) => item.id)).toEqual(['bad']);
  expect(f.queue.snapshot().paused).toBe(true);
  gate.resolve();
  await f.queue.cancel('bad');
  await bad;
});
