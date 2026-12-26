import { captionColorDefaults, parseCaptionColors } from './caption-colors';
import type { OverlaySnapshot, Session, SubtitleAppearance } from './types';

export const subtitleColors = ['#ffffff', '#ffe082', '#a5d6a7', '#80deea', '#ffcc80', '#f8bbd0'];
export const subtitleDefaults: SubtitleAppearance = {
  fontSize: 16,
  backgroundOpacity: 0.59,
  mode: 'continuous',
  content: 'translation',
  colorMode: 'workspace',
  textColor: '#ffffff',
  lineHeight: 1.3,
};
export const overlayHistoryLimit = 160;
export const overlayCharacterBudget = 48000;

export function parseSubtitleAppearance(value: unknown): SubtitleAppearance {
  const input = value && typeof value === 'object' ? (value as Record<string, unknown>) : {};
  return {
    mode: input.mode === 'compact' ? 'compact' : subtitleDefaults.mode,
    content: input.content === 'bilingual' ? 'bilingual' : subtitleDefaults.content,
    colorMode: input.colorMode === 'custom' ? 'custom' : 'workspace',
    textColor:
      typeof input.textColor === 'string' && /^#[\da-f]{6}$/i.test(input.textColor)
        ? input.textColor.toLowerCase()
        : subtitleDefaults.textColor,
    lineHeight:
      typeof input.lineHeight === 'number' && Number.isFinite(input.lineHeight)
        ? Math.max(1.2, Math.min(2.2, input.lineHeight))
        : subtitleDefaults.lineHeight,
    fontSize:
      typeof input.fontSize === 'number' && Number.isFinite(input.fontSize)
        ? Math.round(Math.max(14, Math.min(40, input.fontSize)))
        : subtitleDefaults.fontSize,
    backgroundOpacity:
      typeof input.backgroundOpacity === 'number' && Number.isFinite(input.backgroundOpacity)
        ? Math.max(0.2, Math.min(1, input.backgroundOpacity))
        : subtitleDefaults.backgroundOpacity,
  };
}

/** Count Unicode code points for the native budget without rebuilding ordinary caption text. */
function boundedText(value: string) {
  if (value.length <= 6000 && !/[\ud800-\udbff]/.test(value)) {
    return { text: value, cost: value.length };
  }
  const points = Array.from(value);
  return points.length > 6000
    ? { text: points.slice(0, 6000).join(''), cost: 6000 }
    : { text: value, cost: points.length };
}

export function overlaySnapshot(
  session: Session,
  phase: OverlaySnapshot['phase'],
  appearance: SubtitleAppearance,
  version: number,
  captionColors = captionColorDefaults,
  uiLanguage: 'zh-CN' | 'en' | 'ru' = 'zh-CN',
  captionLayout: import('./caption-layout').CaptionLayout = 'sentence',
): OverlaySnapshot {
  const parsed = parseSubtitleAppearance(appearance);
  const colors = parseCaptionColors(captionColors);
  // Always send a complete bounded snapshot: dropped events and reopening need no delta replay.
  const lines: OverlaySnapshot['lines'] = [];
  let budget = overlayCharacterBudget;
  const limit = parsed.mode === 'compact' ? 3 : overlayHistoryLimit;
  for (let index = session.segments.length - 1; index >= 0 && lines.length < limit; index--) {
    const segment = session.segments[index];
    const source = boundedText(segment.source);
    const translation =
      segment.translation === undefined ? undefined : boundedText(segment.translation);
    const cost = source.cost + (translation?.cost ?? 0);
    if (cost > budget) break;
    budget -= cost;
    lines.push({
      segmentId: segment.id,
      paragraphId: segment.paragraphId,
      speaker: segment.speaker,
      color:
        parsed.colorMode === 'workspace'
          ? colors[segment.id.startsWith('expression:') ? 'expression' : 'recognition']
          : parsed.textColor,
      revision: segment.revision,
      final: segment.final,
      translationState: translation?.text
        ? 'ready'
        : segment.translationError
          ? 'failed'
          : 'pending',
      source: source.text,
      translation: translation?.text,
      time: segment.time.slice(0, 32),
    });
  }
  return {
    uiLanguage,
    version,
    sessionId: session.id,
    phase,
    ...parsed,
    captionLayout,
    lines: lines.reverse(),
  };
}

export function newerOverlay(current: OverlaySnapshot, next: OverlaySnapshot): OverlaySnapshot {
  return next.version > current.version ? next : current;
}

/** While native IPC is busy only the newest complete snapshot needs to be queued.
 * Phase changes and reopening bypass the queue. Native version checks reject late arrivals. */
export class OverlayPublisher {
  private latestVersion?: number;
  private active?: OverlaySnapshot;
  private pending?: OverlaySnapshot;
  private sending = Promise.resolve();

  constructor(
    private readonly publish: (snapshot: OverlaySnapshot) => Promise<void>,
    private readonly onFailure: () => void,
  ) {}

  submit(snapshot: OverlaySnapshot) {
    this.latestVersion = snapshot.version;
    this.pending = snapshot;
    if (
      !this.active ||
      this.active.sessionId !== snapshot.sessionId ||
      this.active.phase !== snapshot.phase
    ) {
      void this.flush();
    }
  }

  flush() {
    const snapshot = this.pending;
    if (!snapshot) return this.sending;
    this.pending = undefined;
    this.active = snapshot;
    // A missing native acknowledgement must not freeze later captions or opening the window.
    let timeout: ReturnType<typeof setTimeout>;
    const release = new Promise<void>((resolve) => {
      timeout = setTimeout(resolve, 150);
    });
    const delivery = this.publish(snapshot).catch(() => {
      if (this.latestVersion === snapshot.version) this.onFailure();
    });
    this.sending = Promise.race([delivery, release]).finally(() => {
      clearTimeout(timeout);
      if (this.active !== snapshot) return;
      this.active = undefined;
      if (this.pending) void this.flush();
    });
    return this.sending;
  }

  clear() {
    this.latestVersion = undefined;
    this.pending = undefined;
    this.active = undefined;
    this.sending = Promise.resolve();
  }
}
