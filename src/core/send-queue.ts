import { recordDiagnostic } from '../diagnostics';
import { correlationId, errorKind } from './diagnostics';
import { ComposerController, type ComposerPhase } from './composer';
import { profileFor, validateProfile } from './settings';
import type { Settings, SpeechProgress } from './types';

export const sendQueueLimit = 10;
export const fullWithFailuresMessage = '待发送队列已满。请点击「查看失败项」，移除或重试失败项。';

type Dependencies = ConstructorParameters<typeof ComposerController>[0] & {
  prepare: (
    profile: Settings['profiles'][number] & { language?: string },
    text: string,
    id: string,
  ) => Promise<void>;
  playPrepared: (
    audio: Settings['audio'],
    route: Settings['composer']['route'],
    id: string,
    progress: (event: SpeechProgress) => void,
  ) => Promise<void>;
  discardPrepared: (id: string) => Promise<unknown>;
  togglePlayback: (requestId: string) => Promise<void>;
};
export type QueueAction =
  | { action: 'queuePause' | 'queueResume' }
  | { action: 'queueCancel' | 'queueRetry'; id: string }
  | { action: 'queueEdit'; id: string; text: string };
export type QueueView = {
  paused: boolean;
  items: {
    id: string;
    text: string;
    status: string;
    error: string;
    active: boolean;
    targetLanguage: string;
  }[];
};
type Input = Parameters<ComposerController['run']>[0];
export type QueueCallbacks = Omit<Parameters<ComposerController['run']>[1], 'translation'> & {
  translation: (text: string, source?: string) => void;
};
type Preflight = {
  key: string;
  check: () => Promise<Input['detection']>;
  onCancel?: () => void;
};
type Job = {
  id: string;
  input: Input;
  callbacks: QueueCallbacks;
  pending?: { key: string; ready: boolean; onCancel?: () => void };
  failedTranslation?: string;
  confirmedTranslation?: string;
  status: string;
  error: string;
  generation: number;
  controller?: ComposerController;
  wake?: () => void;
  resolve: (outcome: 'completed' | 'stopped') => void;
};
export class SendQueue {
  private jobs: Job[] = [];
  private workers = 0;
  private playing: Job | null = null;
  private playingGeneration = -1;
  private paused = false;
  private diagnosticStates = new Map<string, string>();
  private diagnosticPaused: boolean | null = null;
  private listeners = new Set<(view: QueueView) => void>();
  constructor(private readonly deps: Dependencies) {}
  get busy() {
    return this.jobs.some((job) => job.status !== 'failed');
  }
  // Jobs freeze the endpoint, but native requests resolve the key by profile
  // ID when they run. Paused and failed jobs can still use their old endpoint.
  conflictsWithKey(profile: Settings['profiles'][number]) {
    if (profile.stage === 'asr') return false;
    return this.jobs.some(({ input }) => {
      const queued = profileFor(input.settings, profile.stage);
      if (queued.id !== profile.id || !queued.baseUrl.trim()) return false;
      if (!profile.baseUrl.trim()) return true;
      return new URL(queued.baseUrl).origin !== new URL(profile.baseUrl).origin;
    });
  }
  private get head() {
    return this.jobs.find((job) => job.status !== 'failed');
  }
  subscribe(listener: (view: QueueView) => void) {
    this.listeners.add(listener);
    listener(this.snapshot());
    return () => {
      this.listeners.delete(listener);
    };
  }
  snapshot(): QueueView {
    return {
      paused: this.paused,
      items: this.jobs.map((j) => ({
        id: j.id,
        text: j.input.text,
        targetLanguage: j.input.settings.targetLanguage,
        status: j.status,
        error: j.error,
        active: this.playing === j,
      })),
    };
  }
  private emit() {
    const view = this.snapshot();
    if (this.diagnosticPaused !== view.paused) {
      recordDiagnostic({
        operation: 'queue',
        kind: 'state',
        phase: view.paused ? 'paused' : 'running',
        count: view.items.length,
      });
      this.diagnosticPaused = view.paused;
    }
    for (const item of view.items) {
      if (this.diagnosticStates.get(item.id) !== item.status) {
        recordDiagnostic({
          operation: 'queue',
          kind: 'state',
          phase: item.status === 'checking' ? 'preparing' : item.status,
          correlationId: correlationId(item.id),
          count: view.items.length,
        });
        this.diagnosticStates.set(item.id, item.status);
      }
    }
    for (const id of this.diagnosticStates.keys()) {
      if (!view.items.some((item) => item.id === id)) this.diagnosticStates.delete(id);
    }
    this.listeners.forEach((l) => l(view));
    this.jobs.forEach((j) => j.wake?.());
  }
  run(
    input: Input,
    callbacks: QueueCallbacks,
    preflight?: Preflight,
  ): Promise<'completed' | 'stopped'> {
    if (preflight && this.jobs.some((job) => job.pending?.key === preflight.key))
      return Promise.resolve('stopped');
    if (this.jobs.length >= sendQueueLimit) {
      if (this.jobs.some((job) => job.status === 'failed'))
        throw new Error(fullWithFailuresMessage);
      throw new Error('待发送队列已满（最多 10 条），请稍后再发送。');
    }
    if (!input.text.trim() || [...input.text].length > 2000)
      throw new Error('请输入 1–2000 字的内容。');
    if (!preflight) {
      const { settings } = input;
      const route = input.route ?? settings.composer.route;
      const invalid = validateProfile(profileFor(settings, 'tts'));
      if (invalid) throw new Error(`${invalid} 请到设置页完善语音合成服务。`);
      if (!(route === 'preview' ? settings.audio.previewDeviceId : settings.audio.sendDeviceId))
        throw new Error('请先选择语音输出设备。');
      if (route === 'send' && settings.audio.monitorEnabled && !settings.audio.previewDeviceId)
        throw new Error('请先选择试听设备，或关闭发送时试听。');
    }
    if (!this.jobs.length) this.paused = false;
    return new Promise<'completed' | 'stopped'>((resolve, reject) => {
      const job: Job = {
        id: input.id,
        input: structuredClone(input),
        callbacks,
        status: preflight ? 'checking' : 'queued',
        error: '',
        generation: 0,
        resolve,
      };
      this.jobs.push(job);
      if (preflight) {
        job.pending = { key: preflight.key, ready: false, onCancel: preflight.onCancel };
        this.emit();
        void this.check(job, preflight.check, reject);
      } else {
        callbacks.accepted?.();
        this.emit();
        this.pump();
      }
    });
  }
  private async check(job: Job, check: Preflight['check'], reject: (error: unknown) => void) {
    try {
      const detection = await check();
      if (!job.pending) return;
      job.input.detection = detection;
      job.pending.ready = true;
    } catch (error) {
      if (!job.pending) return;
      this.jobs = this.jobs.filter((j) => j !== job);
      reject(error);
    }
    this.admitChecked();
  }
  // Device checks may finish in parallel. A draft is only accepted once all
  // earlier submissions have passed, failed, or been explicitly cancelled.
  private admitChecked() {
    for (const job of this.jobs) {
      if (!job.pending) continue;
      if (!job.pending.ready) break;
      job.pending = undefined;
      job.status = 'queued';
      job.callbacks.accepted?.();
    }
    this.emit();
    this.pump();
  }
  cancelCheck(key: string) {
    const job = this.jobs.find((j) => j.pending?.key === key);
    if (job) void this.cancel(job.id);
  }
  private pump() {
    if (this.paused) return;
    while (this.workers < 2) {
      const job = this.jobs.find((j) => j.pending || j.status === 'queued');
      if (!job || job.pending) break;
      job.status = 'preparing';
      this.workers++;
      void this.process(job, job.generation);
    }
    this.emit();
  }
  private async process(job: Job, generation: number) {
    const valid = () => this.jobs.includes(job) && job.generation === generation;
    const id = `${job.id}:${generation}`;
    let translated = job.confirmedTranslation;
    const turn = async () => {
      let wake: (() => void) | undefined;
      while (valid() && (this.paused || this.head !== job || this.playing))
        await new Promise<void>((resolve) => {
          wake = resolve;
          job.wake = resolve;
        });
      if (job.wake === wake) job.wake = undefined;
      if (!valid()) throw new Error('已取消');
      this.playing = job;
      this.playingGeneration = generation;
      job.status = 'synthesizing';
      if (translated !== undefined) job.callbacks.translation(translated, job.input.text);
      this.emit();
    };
    const controller = new ComposerController({
      ...this.deps,
      stopSpeech: async (request) => {
        await Promise.allSettled([
          this.deps.discardPrepared(request),
          this.deps.stopSpeech(request),
        ]);
      },
      speak: async (profile, text, audio, route, request, progress) => {
        // Keep first-response latency: stream the head, prepare only the following item.
        if (valid() && this.head === job && !this.paused && !this.playing) {
          await turn();
          await this.deps.speak(profile, text, audio, route, request, progress);
        } else {
          if (!valid()) throw new Error('已取消');
          job.status = 'synthesizing';
          this.emit();
          await this.deps.prepare(profile, text, request);
          if (!valid()) throw new Error('已取消');
          job.status = 'ready';
          this.emit();
          await turn();
          await this.deps.playPrepared(
            { ...audio, monitorEnabled: job.input.settings.audio.monitorEnabled },
            route,
            request,
            progress,
          );
        }
      },
    });
    job.controller = controller;
    try {
      // A reviewed translation is ready for TTS. Keep the source for the
      // conversation history and bind synthesis to the original target language.
      const input: Input = { ...job.input, id };
      if (translated !== undefined) {
        input.text = translated;
        input.output = 'source';
        input.detection = { language: input.settings.targetLanguage };
      }
      const outcome = await controller.run(input, {
        translation: (value) => {
          translated = value;
        },
        notice: job.callbacks.notice,
        phase: (phase) => {
          if (!valid()) return;
          if (phase !== 'idle') {
            job.status = phase;
            if (this.playing === job) job.callbacks.phase(phase as ComposerPhase);
          }
          this.emit();
        },
      });
      if (valid()) {
        recordDiagnostic({
          operation: 'queue',
          kind: 'state',
          correlationId: correlationId(job.id),
          phase: outcome === 'completed' ? 'completed' : 'cancelled',
        });
        this.jobs = this.jobs.filter((j) => j !== job);
        job.resolve(outcome === 'completed' ? 'completed' : 'stopped');
      }
    } catch (error) {
      if (valid()) {
        recordDiagnostic({
          operation: 'queue',
          kind: 'error',
          correlationId: correlationId(job.id),
          reason: errorKind(error),
        });
        job.status = 'failed';
        if (translated !== undefined) job.failedTranslation = translated;
        job.error = Array.from(String(error).replace(/^Error: /, ''))
          .slice(0, 400)
          .join('');
        job.callbacks.notice?.(job.error);
      }
    } finally {
      await this.deps.discardPrepared(id).catch(() => {});
      if (this.playing === job && this.playingGeneration === generation) this.playing = null;
      if (valid() && job.generation === generation) job.controller = undefined;
      this.workers--;
      this.emit();
      this.pump();
    }
  }
  pause() {
    this.paused = true;
    this.emit();
  }
  resume() {
    this.paused = false;
    this.emit();
    this.pump();
  }
  async togglePlayback(id: string) {
    const job = this.playing;
    if (
      job?.id === id &&
      this.jobs.includes(job) &&
      (job.status === 'playing' || job.status === 'playbackPaused')
    ) {
      await this.deps.togglePlayback(`${job.id}:${this.playingGeneration}`);
    }
  }
  async cancel(id: string) {
    const job = this.jobs.find((j) => j.id === id);
    if (!job) return;
    recordDiagnostic({
      operation: 'queue',
      kind: 'state',
      correlationId: correlationId(job.id),
      phase: 'cancelled',
    });
    if (this.playing === job) this.paused = true;
    this.jobs = this.jobs.filter((j) => j !== job);
    if (job.pending) {
      const { onCancel } = job.pending;
      job.pending = undefined;
      onCancel?.();
      job.resolve('stopped');
      this.admitChecked();
      return;
    }
    job.wake?.();
    this.emit();
    await job.controller?.cancel();
    job.resolve('stopped');
    this.pump();
  }
  async stop() {
    this.pause();
    if (this.playing) await this.cancel(this.playing.id);
    else {
      const head = this.head;
      if (head) await this.cancel(head.id);
    }
  }
  // Keep potentially long translations in the main window, outside the overlay snapshots.
  failedTranslation(id: string) {
    const job = this.jobs.find((j) => j.id === id);
    if (!job || job.status !== 'failed' || !job.failedTranslation) return;
    return {
      text: job.failedTranslation,
      route: job.input.route ?? job.input.settings.composer.route,
    };
  }
  speakTranslation(id: string, text: string) {
    const job = this.jobs.find((j) => j.id === id);
    if (
      !job ||
      job.status !== 'failed' ||
      !job.failedTranslation ||
      !text.trim() ||
      [...text].length > 2000
    )
      return;
    job.confirmedTranslation = text;
    this.requeue(job);
  }
  async retry(id: string, settings?: Settings) {
    const job = this.jobs.find((j) => j.id === id);
    if (!job || job.status !== 'failed') return;
    job.confirmedTranslation = undefined;
    if (settings) {
      if (settings.targetLanguage !== job.input.settings.targetLanguage)
        job.failedTranslation = undefined;
      job.input = { ...job.input, settings: structuredClone(settings) };
    }
    this.requeue(job);
  }
  private requeue(job: Job) {
    // Retried content joins the end instead of overtaking messages already waiting.
    this.jobs = [...this.jobs.filter((j) => j !== job), job];
    job.generation++;
    job.error = '';
    job.status = 'queued';
    this.emit();
    this.pump();
  }
  async edit(id: string, text: string) {
    const job = this.jobs.find((j) => j.id === id);
    if (!job || job.pending || this.playing === job || !text.trim() || [...text].length > 2000)
      return;
    const old = job.controller;
    if (job.status === 'failed') this.jobs = [...this.jobs.filter((j) => j !== job), job];
    job.generation++;
    job.wake?.();
    // A language preflight belongs to the submitted text, never an edited draft.
    job.input = { ...job.input, text, detection: undefined };
    job.failedTranslation = undefined;
    job.confirmedTranslation = undefined;
    job.error = '';
    job.status = 'queued';
    job.controller = undefined;
    this.emit();
    await old?.cancel();
    this.pump();
  }
  async setMonitoring(enabled: boolean) {
    await Promise.allSettled(
      this.jobs.map((j) => {
        j.input.settings.audio.monitorEnabled = enabled;
        return j.controller?.setMonitoring(enabled);
      }),
    );
  }
  prepareClearFailed() {
    // Never remove new failures or messages retried while the confirmation was visible.
    const failures = new Map(
      this.jobs.filter((job) => job.status === 'failed').map((job) => [job, job.generation]),
    );
    return {
      count: failures.size,
      confirm: () => {
        this.jobs = this.jobs.filter((job) => {
          if (job.status !== 'failed' || failures.get(job) !== job.generation) return true;
          job.resolve('stopped');
          return false;
        });
        this.emit();
      },
    };
  }
  async clear() {
    this.pause();
    // Remove waiting submissions first so disposal never accepts a blocked draft.
    await Promise.allSettled([...this.jobs].reverse().map((j) => this.cancel(j.id)));
  }
}
