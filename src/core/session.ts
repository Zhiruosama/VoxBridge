import { assignParagraph } from './caption-layout';
import type { Session, TranscriptEvent } from './types';

// A correction can invalidate either neighboring boundary. Split only the edited
// paragraph in the new array, keeping unaffected captions and their anchors intact.
function recheckParagraph(segments: Session['segments'], index: number, paragraphId?: string) {
  if (!paragraphId) return;
  if (segments[index - 1]?.paragraphId !== paragraphId) index++;
  for (; index < segments.length; index++) {
    const current = segments[index];
    if (current.paragraphId !== paragraphId || !current.recognitionGroup) break;
    const paragraph = assignParagraph(
      segments[index - 1],
      current.id,
      current.source,
      current.recognitionGroup,
      current.speaker,
      current.startMs,
    );
    if (paragraph.paragraphId !== paragraphId) segments[index] = { ...current, ...paragraph };
  }
}

/** Only explicit provider-final corrections can revise a published caption. */
export function applyTranscript(
  state: Session,
  event: TranscriptEvent,
  speaker?: number,
  expectsSpeakers = false,
): Session {
  if (!state.id || state.id !== event.sessionId) return state;
  const existing = state.segments.find((segment) => segment.id === event.segmentId);
  const correction = !!existing?.final && event.correction === true && event.final;
  if (existing && ((!correction && existing.final) || event.revision <= existing.revision))
    return state;
  const index = existing ? state.segments.indexOf(existing) : state.segments.length;
  if (!event.text.trim()) {
    if (!existing || !event.final) return state;
    const segments = state.segments.filter((segment) => segment.id !== event.segmentId);
    recheckParagraph(segments, index, existing.paragraphId);
    return { ...state, segments };
  }
  const paragraph = event.final
    ? assignParagraph(
        // Missing labels on a diarized stream do not identify a common speaker.
        expectsSpeakers && speaker === undefined ? undefined : state.segments[index - 1],
        event.segmentId,
        event.text,
        `${event.sessionId}:${event.generation ?? 0}`,
        speaker,
        event.startMs,
      )
    : {};
  const segment = {
    ...paragraph,
    ...(correction && existing && existing.speaker === speaker
      ? {
          paragraphId: existing.paragraphId,
          paragraphSize: existing.paragraphSize,
          paragraphCharacters: existing.paragraphCharacters,
          recognitionGroup: existing.recognitionGroup,
        }
      : {}),
    id: event.segmentId,
    startMs: event.startMs ?? existing?.startMs,
    revision: event.revision,
    source: event.text,
    final: event.final,
    speaker,
    ...(!correction && existing && event.text.startsWith(existing.source)
      ? { translation: existing.translation, translationRevision: existing.translationRevision }
      : {}),
    time:
      event.startMs !== undefined && Number.isFinite(event.startMs) && event.startMs >= 0
        ? [
            Math.floor(event.startMs / 3600000),
            Math.floor(event.startMs / 60000) % 60,
            Math.floor(event.startMs / 1000) % 60,
          ]
            .map((part) => String(part).padStart(2, '0'))
            .join(':')
        : new Date().toLocaleTimeString('zh-CN', { hour12: false }),
  };
  const segments = existing
    ? state.segments.map((item) => (item.id === segment.id ? segment : item))
    : [...state.segments, segment];
  if (correction) recheckParagraph(segments, index, existing.paragraphId);
  return { ...state, segments: segments.slice(-500) };
}

export function applyTranslation(
  state: Session,
  sessionId: string,
  segmentId: string,
  revision: number,
  text: string,
  sourceText?: string,
): Session {
  if (!state.id || state.id !== sessionId) return state;
  return {
    ...state,
    segments: state.segments.map((segment) => {
      if (segment.id !== segmentId || revision < (segment.translationRevision ?? 0)) return segment;
      const matches =
        sourceText === undefined
          ? segment.final && segment.revision === revision
          : !segment.final &&
            revision <= segment.revision &&
            !!sourceText.trim() &&
            segment.source.startsWith(sourceText);
      return matches
        ? { ...segment, translation: text, translationRevision: revision, translationError: false }
        : segment;
    }),
  };
}

/** The previous stream can no longer deliver a translation after a reconnect. */
export function discardUnfinished(state: Session): Session {
  return {
    ...state,
    segments: state.segments
      .filter((segment) => segment.final)
      .map((segment) => (segment.translation ? segment : { ...segment, translationError: true })),
  };
}

/** Expression results share the subtitle feed without changing the active audio session. */
export function appendExpression(
  state: Session,
  expression: { id: string; source: string; translation: string; time: string },
): Session {
  const segment = { ...expression, id: `expression:${expression.id}`, revision: 1, final: true };
  const segments = state.segments.filter((item) => item.id !== segment.id);
  return { ...state, segments: [...segments, segment].slice(-500) };
}

export function applyTranslationError(
  state: Session,
  sessionId: string,
  segmentId: string,
  revision: number,
): Session {
  if (state.id !== sessionId) return state;
  return {
    ...state,
    segments: state.segments.map((segment) =>
      segment.id === segmentId &&
      segment.final &&
      segment.revision === revision &&
      !segment.translation
        ? { ...segment, translationError: true }
        : segment,
    ),
  };
}

/** Closed sessions keep completed text, discard hypotheses and mark unfinished translations. */
export function endSession(state: Session): Session {
  return { ...discardUnfinished(state), id: null };
}
