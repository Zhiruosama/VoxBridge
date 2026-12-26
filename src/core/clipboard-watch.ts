import { exceedsTextTranslationLimit, textTranslationLimit } from './text-translation';

export interface ClipboardSample {
  sequence: number | null;
  text: string | null;
}

/** Session-only polling. No clipboard content is persisted or logged. */
export class ClipboardWatcher {
  private generation = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private last: string | undefined;
  private sequence: number | null = null;
  private initialSequence: number | null = null;
  private own = new Set<string>();
  private oversized = false;
  constructor(
    private dependencies: {
      read: (previousSequence: number | null) => Promise<ClipboardSample | null>;
      onText: (text: string) => void;
      onStatus: (message: string) => void;
    },
  ) {}
  private key(text: string) {
    return `${text.length}:${text.slice(0, textTranslationLimit * 2)}`;
  }
  ignoreCopy(text: string) {
    this.own.add(this.key(text));
    while (this.own.size > 4) this.own.delete(this.own.keys().next().value!);
  }
  forgetCopy(text: string) {
    this.own.delete(this.key(text));
  }
  start() {
    this.stop();
    void this.poll(this.generation);
  }
  stop() {
    this.generation++;
    clearTimeout(this.timer);
    this.own.clear();
    this.last = undefined;
    this.sequence = null;
    this.initialSequence = null;
    this.oversized = false;
  }
  private async poll(generation: number) {
    try {
      const sample = await this.dependencies.read(this.sequence);
      if (generation !== this.generation || !sample) return;
      const { text, sequence } = sample;
      if (text === null) {
        if (this.last === undefined) this.initialSequence ??= sequence;
        this.dependencies.onStatus('等待可读取的剪贴板文字…');
        return;
      }
      // Never import the initial clipboard after a failed read. A changed
      // native sequence can prove a copy happened while the first read was busy.
      const baseline =
        this.last === undefined &&
        (this.initialSequence === null || sequence === null || sequence === this.initialSequence);
      this.sequence = sequence;
      const key = this.key(text);
      const changed = key !== this.last;
      this.last = key;
      const owned = this.own.delete(key);
      if (changed) this.oversized = false;
      if (!this.oversized) this.dependencies.onStatus('');
      if (!baseline && changed && !owned && text.trim()) {
        if (exceedsTextTranslationLimit(text)) {
          this.oversized = true;
          this.dependencies.onStatus(
            `剪贴板文字超过 ${textTranslationLimit} 字符，请手动精简后翻译。`,
          );
        } else {
          this.dependencies.onText(text);
        }
      }
    } catch {
      if (generation === this.generation) this.dependencies.onStatus('等待可读取的剪贴板文字…');
    } finally {
      if (generation === this.generation)
        this.timer = setTimeout(() => void this.poll(generation), 500);
    }
  }
}
