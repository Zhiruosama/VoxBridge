import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ClipboardWatcher, type ClipboardSample } from './clipboard-watch';
function fixture() {
  let text: string | null = 'existing clipboard';
  let sequence = 1;
  const read = vi.fn(
    async (_previousSequence: number | null): Promise<ClipboardSample | null> =>
      text === null ? null : { text, sequence },
  );
  const onText = vi.fn();
  const onStatus = vi.fn();
  const watcher = new ClipboardWatcher({ read, onText, onStatus });
  return {
    watcher,
    read,
    onText,
    onStatus,
    copy: (value: string | null) => {
      text = value;
      sequence++;
    },
  };
}
beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
});
async function tick(ms = 500) {
  await vi.advanceTimersByTimeAsync(ms);
}
describe('explicit clipboard watching', () => {
  it('does not read before opt-in, skips existing content and only emits new nonempty text once', async () => {
    const f = fixture();
    expect(f.read).not.toHaveBeenCalled();
    f.watcher.start();
    await tick(0);
    expect(f.onText).not.toHaveBeenCalled();
    f.copy('New copied text');
    await tick(1500);
    expect(f.onText.mock.calls).toEqual([['New copied text']]);
    f.copy('  ');
    await tick();
    expect(f.onText).toHaveBeenCalledOnce();
    f.watcher.stop();
    const count = f.read.mock.calls.length;
    f.copy('off');
    await tick(2000);
    expect(f.read).toHaveBeenCalledTimes(count);
  });
  it('keeps its baseline when a selection translation temporarily holds the clipboard', async () => {
    const f = fixture();
    f.copy(null);
    f.watcher.start();
    await tick(1000);
    f.copy('existing clipboard');
    await tick();
    expect(f.onText).not.toHaveBeenCalled();
    f.copy(null);
    await tick();
    f.copy('A real copy');
    await tick();
    expect(f.onText.mock.calls).toEqual([['A real copy']]);
  });
  it('ignores own output once, even after a long pause, and allows new external copies later', async () => {
    const f = fixture();
    f.watcher.start();
    await tick(0);
    f.watcher.ignoreCopy('Our translation');
    f.copy('Our translation');
    await tick(10000);
    expect(f.onText).not.toHaveBeenCalled();
    f.copy('External text');
    await tick();
    f.copy('Our translation');
    await tick();
    expect(f.onText.mock.calls).toEqual([['External text'], ['Our translation']]);
  });
  it('supports 10,000 Unicode characters and preserves edits near the end of a long copy', async () => {
    const f = fixture();
    f.watcher.start();
    await tick(0);
    f.copy('😀'.repeat(10_001));
    await tick(1000);
    expect(f.onText).not.toHaveBeenCalled();
    expect(f.onStatus.mock.calls.at(-1)?.[0]).toContain('10000');
    const prefix = '😀'.repeat(9_999);
    f.copy(prefix + '🙂');
    await tick();
    f.copy(prefix + '😃');
    await tick();
    expect(f.onText.mock.calls).toEqual([[prefix + '🙂'], [prefix + '😃']]);
  });
  it('never overlaps slow reads and discards a late read after stop', async () => {
    const f = fixture();
    let finish!: (sample: ClipboardSample) => void;
    f.read.mockImplementationOnce(
      () =>
        new Promise<ClipboardSample>((resolve) => {
          finish = resolve;
        }),
    );
    f.watcher.start();
    await tick(3000);
    expect(f.read).toHaveBeenCalledOnce();
    f.watcher.stop();
    finish({ text: 'private late text', sequence: 1 });
    await tick(3000);
    expect(f.onText).not.toHaveBeenCalled();
    expect(f.onStatus).not.toHaveBeenCalled();
    expect(f.read).toHaveBeenCalledOnce();
  });
  it('keeps the baseline across IPC failures and does not expose native errors', async () => {
    const f = fixture();
    f.read.mockRejectedValueOnce(new Error('private native error'));
    f.watcher.start();
    await tick(0);
    expect(f.onStatus.mock.calls[0][0]).not.toContain('private');
    await tick();
    expect(f.onText).not.toHaveBeenCalled();
    f.copy('Readable text');
    await tick(1500);
    expect(f.onText).toHaveBeenCalledOnce();
    expect(f.onText).toHaveBeenCalledWith('Readable text');
    f.watcher.stop();
  });
  it('uses a changed sequence to recognize a new copy during a busy initial read', async () => {
    const f = fixture();
    f.read.mockResolvedValueOnce({ text: null, sequence: 1 });
    f.watcher.start();
    await tick(0);
    f.copy('copied during recovery');
    await tick(1500);
    expect(f.onText.mock.calls).toEqual([['copied during recovery']]);
    expect(f.read.mock.calls.at(-1)).toEqual([2]);
  });
  it('suppresses old text after repeated read failures, including after a restart', async () => {
    const f = fixture();
    for (const sequence of [1, null]) {
      f.read.mockResolvedValueOnce({ text: null, sequence }).mockRejectedValueOnce(Error('busy'));
      f.watcher.start();
      await tick(1500);
      expect(f.onText).not.toHaveBeenCalled();
      f.watcher.stop();
    }
  });
  it('treats a non-text clipboard as an established baseline', async () => {
    const f = fixture();
    f.copy('');
    f.watcher.start();
    await tick(0);
    f.copy('first text');
    await tick(1000);
    expect(f.onText.mock.calls).toEqual([['first text']]);
  });
});
