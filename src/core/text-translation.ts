import { recordDiagnostic } from '../diagnostics';
import { errorKind } from './diagnostics';
import { RequestTask } from './request-task';
import type { ProviderProfile } from './types';
import { validateProfile } from './settings';
import { recoveryHint } from './operation-feedback';

type Dependencies = Pick<typeof import('../bridge'), 'translate' | 'cancelTranslation'>;
export const textTranslationLanguages = [
  '英语',
  '简体中文',
  '日语',
  '韩语',
  '西班牙语',
  '印尼语',
  '粤语',
  '芬兰语',
  '俄语',
  '德语',
];
export const textTranslationLimit = 10_000;
export const textTranslationLimitError = `每次最多翻译 ${textTranslationLimit} 个字符。`;

export function exceedsTextTranslationLimit(text: string): boolean {
  if (text.length <= textTranslationLimit) return false;
  if (text.length > textTranslationLimit * 2) return true;
  return [...text].length > textTranslationLimit;
}

// Match providers.rs LONG_TEXT_TIMEOUT and SHORT_TRANSLATION_LIMIT.
// Rust counts Unicode scalar values, including each surrogate pair as one.
function translationTimeoutMs(text: string) {
  return [...text].length > 2_000 ? 120_000 : 45_000;
}

export interface TextTranslationState {
  input: string;
  source: string;
  target: string;
  result: string;
  resultTarget: string;
  busy: boolean;
  error: string;
  canRetry: boolean;
  startedAt: number;
  timeoutMs: number;
}

function profileError(profile: ProviderProfile) {
  return profile.stage !== 'translation' ? '请选择文字翻译服务。' : validateProfile(profile);
}

/** Only local validation is safe to surface verbatim in the floating window. */
export function textTranslationHint(state: TextTranslationState, profile: ProviderProfile) {
  if (!state.error) return '';
  if (!state.canRetry && state.error === textTranslationLimitError) return state.error;
  // Recheck on return from settings, without submitting anything automatically.
  return profileError(profile) ?? (state.canRetry ? recoveryHint(state.error) : '');
}

/** Session-only text tool; deliberately has no audio or speech dependencies. */
export class TextTranslationController {
  private state: TextTranslationState;
  private listeners = new Set<() => void>();
  private request: string | null = null;
  private task: RequestTask | null = null;
  private failed: Pick<TextTranslationState, 'input' | 'source' | 'target'> | null = null;
  constructor(
    private dependencies: Dependencies,
    target: string,
    draft?: Pick<TextTranslationState, 'input' | 'source' | 'target' | 'result' | 'resultTarget'>,
  ) {
    this.state = {
      input: '',
      source: '自动识别',
      target,
      result: '',
      resultTarget: '',
      busy: false,
      error: '',
      canRetry: false,
      startedAt: 0,
      timeoutMs: 0,
      ...draft,
    };
  }
  getSnapshot = () => this.state;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };
  update(patch: Partial<Pick<TextTranslationState, 'input' | 'source' | 'target'>>) {
    const text = patch.input?.trim();
    if (
      text !== undefined &&
      !this.state.busy &&
      (!text ||
        (this.state.error === textTranslationLimitError && !exceedsTextTranslationLimit(text)))
    ) {
      this.failed = null;
      this.set({ ...patch, error: '', canRetry: false });
    } else this.set(patch);
  }
  acceptClipboard(input: string) {
    this.cancel();
    this.failed = null;
    this.set({ input, result: '', resultTarget: '', error: '', canRetry: false });
  }
  private set(patch: Partial<TextTranslationState>) {
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((listener) => listener());
  }
  cancel = () => {
    this.request = null;
    this.task?.cancel();
    this.task = null;
    this.set({ busy: false, startedAt: 0, timeoutMs: 0 });
  };
  clear = () => {
    this.cancel();
    this.failed = null;
    this.set({ input: '', result: '', resultTarget: '', error: '', canRetry: false });
  };
  retry(profile: ProviderProfile) {
    if (this.failed) return this.submit(profile, this.failed);
  }
  async submit(
    profile: ProviderProfile,
    previous?: Pick<TextTranslationState, 'input' | 'source' | 'target'>,
  ) {
    if (this.state.busy) return;
    const snapshot = previous ?? this.state;
    const { source, target } = snapshot;
    const text = snapshot.input.trim();
    if (!text) {
      this.failed = null;
      this.set({ error: '', canRetry: false });
      return;
    }
    const invalid = exceedsTextTranslationLimit(text)
      ? textTranslationLimitError
      : profileError(profile);
    if (invalid) {
      // A retry still owns the failed snapshot. Its hint reflects the current profile.
      if (!previous) {
        this.failed = null;
        this.set({ error: invalid, canRetry: false });
      }
      return;
    }
    const request = crypto.randomUUID();
    this.request = request;
    const task = new RequestTask(() => this.dependencies.cancelTranslation(request));
    this.task = task;
    const timeoutMs = translationTimeoutMs(text);
    this.set({ busy: true, error: '', canRetry: false, startedAt: Date.now(), timeoutMs });
    try {
      const result =
        source === target
          ? text
          : await task.run(
              () =>
                this.dependencies.translate(
                  structuredClone(profile),
                  text,
                  source,
                  target,
                  request,
                  'text-tool',
                ),
              timeoutMs,
            );
      if (this.request !== request) return;
      if (!result.trim()) throw new Error('翻译服务未返回有效译文，请重试或更换模型。');
      this.failed = null;
      this.set({ result, resultTarget: target, canRetry: false });
    } catch (error) {
      if (this.request === request) {
        recordDiagnostic({ operation: 'frontend', kind: 'error', reason: errorKind(error) });
        this.failed = { input: text, source, target };
        this.set({ error: error instanceof Error ? error.message : String(error), canRetry: true });
      }
    } finally {
      if (this.request === request) {
        this.request = null;
        this.task = null;
        this.set({ busy: false, startedAt: 0, timeoutMs: 0 });
      }
    }
  }
}

/** Safari can report the IME-confirming Enter with keyCode 229 after composition ends. */
export function textTranslationSubmitKey(event: {
  key: string;
  shiftKey: boolean;
  altKey: boolean;
  isComposing: boolean;
  keyCode?: number;
}): boolean {
  return (
    event.key === 'Enter' &&
    !event.shiftKey &&
    !event.altKey &&
    !event.isComposing &&
    event.keyCode !== 229
  );
}
