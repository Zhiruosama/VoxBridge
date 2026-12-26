export type Stage = 'asr' | 'translation' | 'tts';
export type Adapter =
  | 'openai_chat_completions'
  | 'minimax_tts_ws'
  | 'doubao_tts_http'
  | 'openai_audio_speech'
  | 'openai_audio_transcriptions'
  | 'qwen_chat_asr'
  | 'qwen_dashscope_asr'
  | 'doubao_realtime_asr'
  | 'pending_asr';
export interface AudioRouting {
  inputDeviceId?: string;
  previewDeviceId: string;
  sendDeviceId: string;
  sendVolume?: number;
  monitorEnabled?: boolean;
}
export interface SpeechProgress {
  requestId: string;
  phase:
    | 'monitorUnavailable'
    | 'waitingDevice'
    | 'synthesizing'
    | 'decoding'
    | 'playing'
    | 'playbackPaused'
    | 'completed'
    | 'stopped'
    | 'failed';
}
export interface ProviderProfile {
  id: string;
  name: string;
  stage: Stage;
  adapter: Adapter;
  baseUrl: string;
  modelId: string;
  voice: string;
  speakerLabels?: boolean;
  speed?: number;
  speechOptions?: import('./speech-options').SpeechOptions;
  modelPresets?: ProfilePreset[];
  voicePresets?: ProfilePreset[];
  thinking?: 'enabled' | 'disabled';
  translationPrompt?: string;
  translationPromptPresetId?: string;
}
export interface ProfilePreset {
  name: string;
  value: string;
  adapter: Adapter;
}
export interface SubtitleAppearance {
  colorMode: 'workspace' | 'custom';
  fontSize: number;
  backgroundOpacity: number;
  mode: 'compact' | 'continuous';
  content: 'translation' | 'bilingual' | 'source';
  textColor: string;
  lineHeight: number;
}
export interface OverlaySnapshot extends SubtitleAppearance {
  captionLayout?: import('./caption-layout').CaptionLayout;
  uiLanguage?: 'zh-CN' | 'en' | 'ru';
  version: number;
  sessionId: string | null;
  phase: 'idle' | 'starting' | 'running' | 'recovering' | 'stopping';
  lines: {
    segmentId: string;
    paragraphId?: string;
    speaker?: number;
    color?: string;
    revision: number;
    final: boolean;
    translationState: 'pending' | 'ready' | 'failed';
    source: string;
    translation?: string;
    time: string;
  }[];
}
export interface ComposerSettings {
  asrLanguage?: string;
  contextualSpeech?: boolean;
  outgoingContext?: boolean;
  playbackShortcut?: string;
  voiceInputMode?: 'dictate' | 'send';
  enterAction: 'speak' | 'translate' | 'newline';
  output: 'source' | 'translation';
  route: 'preview' | 'send';
}
export type SubtitleContextMode = 'standard' | 'conversation';
export interface Settings {
  uiLanguage: 'zh-CN' | 'en' | 'ru';
  schemaVersion: 1;
  profiles: ProviderProfile[];
  translationPromptPresets: import('./translation-prompt').TranslationPromptPreset[];
  nicknames: import('./nicknames').Nickname[];
  active: Record<Stage, string>;
  sourceLanguage: string;
  targetLanguage: string;
  theme: 'dark' | 'light' | 'system';
  mainWindowCloseBehavior: 'hide' | 'quit';
  automaticUpdates: boolean;
  captionLayout: import('./caption-layout').CaptionLayout;
  subtitleContextMode: SubtitleContextMode;
  captionColors: { recognition: string; expression: string };
  textTranslationOpacity: number;
  textOverlay: import('./text-overlay').TextOverlayAppearance;
  captionSpacing: number;
  captionFontSize: number;
  audio: AudioRouting;
  subtitle: SubtitleAppearance;
  composer: ComposerSettings;
  listening: { sourceLanguage: string; targetLanguage: string };
}
export interface Segment {
  speaker?: number;
  startMs?: number;
  paragraphId?: string;
  paragraphSize?: number;
  paragraphCharacters?: number;
  recognitionGroup?: string;
  id: string;
  revision: number;
  source: string;
  translation?: string;
  translationRevision?: number;
  translationError?: boolean;
  final: boolean;
  time: string;
}
export interface TranscriptEvent {
  speakerId?: string;
  correction?: boolean;
  generation?: number;
  sessionId: string;
  segmentId: string;
  revision: number;
  text: string;
  final: boolean;
  startMs?: number;
}
export interface Session {
  id: string | null;
  segments: Segment[];
}
export interface RuntimeInfo {
  platform: string;
  nativeCapture: boolean;
  message: string;
}
export interface VirtualMicStatus {
  provider: 'vb-cable' | 'voxbridge' | 'unsupported';
  output: OutputDevice | null;
  inputName: string | null;
  partial: boolean;
}
export interface OutputDevice {
  id: string;
  name: string;
}
export interface Transcript {
  text: string;
  audioSeconds: number;
}
export interface CaptureSource {
  pid: number;
  bundleId: string;
  name?: string;
  appScoped?: boolean;
}
export interface RecognitionMetrics {
  firstPartialMs: number | null;
  firstFinalMs: number | null;
  providerFinals: number;
  committedCaptions: number;
  correctedCaptions?: number;
  finalDisagreements?: number;
  finalizationSamples: number;
  commitSamples: number;
  partialToFinalP50Ms: number;
  partialToFinalP95Ms: number;
  commitHoldP50Ms: number;
  commitHoldP95Ms: number;
}
export interface TranslationMetrics {
  completed: number;
  failed: number;
  sampleCount: number;
  queued: number;
  inflight: number;
  queueP50Ms: number;
  queueP95Ms: number;
  requestP50Ms: number;
  requestP95Ms: number;
  totalP50Ms: number;
  totalP95Ms: number;
}
export type ListeningEvent =
  | {
      type: 'recognitionMetrics';
      sessionId: string;
      generation: number;
      metrics: RecognitionMetrics;
    }
  | {
      type: 'translationMetrics';
      sessionId: string;
      generation: number;
      metrics: TranslationMetrics;
    }
  | {
      type: 'translationError';
      sessionId: string;
      generation: number;
      segmentId: string;
      revision: number;
    }
  | { type: 'recovering'; sessionId: string; attempt: number; delayMs: number; reason: string }
  | { type: 'sourceChanged'; sessionId: string; generation: number; source: CaptureSource }
  | {
      type: 'progress';
      generation?: number;
      sessionId: string;
      phase: 'starting' | 'running' | 'stopped' | 'failed';
      sampleRate: number;
      frames: number;
      rms: number;
      audioQuality?: { monoRms: number; nearPeakFrames: number; lowDownmixWindows: number };
      droppedFrames: number;
      droppedSegments: number;
      discontinuities: number;
    }
  | (TranscriptEvent & { type: 'transcript'; startMs: number; generation?: number })
  | {
      type: 'translation';
      generation?: number;
      sessionId: string;
      segmentId: string;
      revision: number;
      text: string;
      sourceText?: string;
    };
export interface CaptureProgress {
  sessionId: string;
  phase: 'starting' | 'running' | 'stopped' | 'failed';
  sampleRate: number;
  frames: number;
  droppedFrames: number;
  rms: number;
}

export interface OverlayVoiceState {
  version: number;
  phase:
    | 'idle'
    | 'starting'
    | 'recording'
    | 'recognizing'
    | 'cancelling'
    | 'waitingDevice'
    | 'detecting'
    | 'translating'
    | 'synthesizing'
    | 'decoding'
    | 'playing'
    | 'playbackPaused'
    | 'stopping';
  level: number;
  mode: 'send' | 'dictate';
  enabled: boolean;
  targetLanguage: string;
  speed: number;
  sendVolume: number;
  queue: import('./send-queue').QueueView;
  error: string;
  draft: string;
  submission?: { id: string; accepted: boolean; error: string } | null;
}
export type OverlayVoiceRequest =
  | { action: 'start' | 'finish' | 'cancel' | 'stop' | 'discard' }
  | { action: 'togglePlayback'; id: string }
  | { action: 'send'; text: string; requestId?: string }
  | { action: 'editorDraft'; revision: number; text: string }
  | { action: 'subtitleContent'; bilingual: boolean }
  | { action: 'speed'; speed: number }
  | { action: 'sendVolume'; volume: number }
  | import('./send-queue').QueueAction;
