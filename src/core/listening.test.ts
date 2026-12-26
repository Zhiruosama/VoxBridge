import { describe, expect, it } from 'vitest';
import { ListeningEpoch, acceptDuringDrain } from './listening';
import { applyTranscript, applyTranslation, discardUnfinished } from './session';
import type { ListeningEvent, Session } from './types';

describe('listening recovery', () => {
  it('retires stale pending translations while preserving the session and next attempt', () => {
    const event = { sessionId: 's', segmentId: 'a', revision: 1, text: 'hello', final: true };
    const state = applyTranscript({ id: 's', segments: [] }, event);
    const next = discardUnfinished(state);
    expect(next.id).toBe('s');
    expect(next.segments[0]).toMatchObject({ source: 'hello', translationError: true });
    const resumed = applyTranscript(next, { ...event, generation: 1, segmentId: 'b' });
    expect(resumed.segments[1].translationError).toBeFalsy();
    expect(applyTranslation(resumed, 's', 'b', 1, '你好').segments[1].translation).toBe('你好');
  });
  it('rejects late captions, translations, status and duplicate recovery from the previous attempt', () => {
    const epochs = new ListeningEpoch();
    const caption: ListeningEvent = {
      type: 'transcript',
      sessionId: 's',
      segmentId: 's-1',
      revision: 1,
      text: 'old',
      final: false,
      startMs: 0,
      generation: 0,
    };
    expect(epochs.accept(caption)).toBe(true);
    const recovering: ListeningEvent = {
      type: 'recovering',
      sessionId: 's',
      attempt: 1,
      delayMs: 1000,
      reason: 'offline',
    };
    expect(epochs.accept(recovering)).toBe(true);
    expect(epochs.accept(recovering)).toBe(false);
    expect(epochs.accept(caption)).toBe(false);
    expect(
      epochs.accept({
        type: 'translation',
        sessionId: 's',
        generation: 0,
        segmentId: 's-1',
        revision: 1,
        text: 'late',
      }),
    ).toBe(false);
    expect(
      epochs.accept({
        type: 'progress',
        sessionId: 's',
        generation: 0,
        phase: 'running',
        sampleRate: 16000,
        frames: 100,
        rms: 0,
        droppedFrames: 0,
        droppedSegments: 0,
        discontinuities: 0,
      }),
    ).toBe(false);
    expect(epochs.accept({ ...caption, generation: 1, segmentId: 's-r1-1' })).toBe(true);
  });
  it('preserves final captions while removing incomplete speech and allowing fresh provider sentence IDs', () => {
    let state: Session = { id: 's', segments: [] };
    state = applyTranscript(state, {
      sessionId: 's',
      segmentId: 's-1',
      revision: 2,
      text: 'final',
      final: true,
    });
    state = applyTranslation(state, 's', 's-1', 2, '定稿');
    state = applyTranscript(state, {
      sessionId: 's',
      segmentId: 's-2',
      revision: 1,
      text: 'partial',
      final: false,
    });
    state = discardUnfinished(state);
    expect(state.segments).toHaveLength(1);
    expect(state.segments[0].translation).toBe('定稿');
    state = applyTranscript(state, {
      sessionId: 's',
      segmentId: 's-r1-1',
      revision: 1,
      text: 'new',
      final: true,
    });
    expect(state.segments.map((segment) => segment.source)).toEqual(['final', 'new']);
  });
  it('does not mix old recognition timing or translation statistics into a recovered connection', () => {
    const epochs = new ListeningEpoch();
    const metrics: Extract<ListeningEvent, { type: 'recognitionMetrics' }> = {
      type: 'recognitionMetrics',
      sessionId: 's',
      generation: 0,
      metrics: {
        firstPartialMs: 500,
        firstFinalMs: 900,
        providerFinals: 1,
        committedCaptions: 2,
        finalizationSamples: 1,
        commitSamples: 2,
        partialToFinalP50Ms: 400,
        partialToFinalP95Ms: 400,
        commitHoldP50Ms: 0,
        commitHoldP95Ms: 900,
      },
    };
    expect(epochs.accept(metrics)).toBe(true);
    epochs.accept({
      type: 'recovering',
      sessionId: 's',
      attempt: 1,
      delayMs: 1000,
      reason: 'offline',
    });
    expect(epochs.accept(metrics)).toBe(false);
    expect(epochs.accept({ ...metrics, generation: 1 })).toBe(true);
  });
  it('drains final captions and translations without admitting new partials or recovery', () => {
    const event: ListeningEvent = {
      type: 'transcript',
      sessionId: 's',
      generation: 0,
      segmentId: 's-1',
      revision: 2,
      text: 'tail',
      startMs: 0,
      final: true,
    };
    expect(acceptDuringDrain(event)).toBe(true);
    expect(acceptDuringDrain({ ...event, final: false })).toBe(false);
    expect(
      acceptDuringDrain({
        type: 'translation',
        sessionId: 's',
        generation: 0,
        segmentId: 's-1',
        revision: 2,
        text: '尾句',
      }),
    ).toBe(true);
    expect(
      acceptDuringDrain({
        type: 'recovering',
        sessionId: 's',
        attempt: 1,
        delayMs: 1000,
        reason: 'offline',
      }),
    ).toBe(false);
  });
});
