import { it, expect } from 'vitest';
import { ListeningEpoch } from './listening';
import type { ListeningEvent } from './types';

const progress: ListeningEvent = {
  type: 'progress',
  sessionId: 'next',
  phase: 'starting',
  frames: 0,
  sampleRate: 0,
  droppedSegments: 0,
  droppedFrames: 0,
  discontinuities: 0,
  rms: 0,
};
const first: ListeningEvent = {
  type: 'transcript',
  sessionId: 'next',
  segmentId: 'one',
  revision: 1,
  text: 'hello',
  final: true,
  startMs: 0,
};

it('does not replace a completed session on a failed or cancelled start', () => {
  const epoch = new ListeningEpoch();
  expect(epoch.startsSession(progress)).toBe(false);
  expect(epoch.startsSession({ ...progress, phase: 'failed' })).toBe(false);
  expect(epoch.startsSession({ ...progress, phase: 'stopped' })).toBe(false);
});

it('switches exactly once on a running capture or an earlier transcript', () => {
  const running = { ...progress, phase: 'running' as const };
  for (const event of [first, running]) {
    const epoch = new ListeningEpoch();
    expect(epoch.startsSession(event)).toBe(true);
    expect(epoch.startsSession(running)).toBe(false);
    expect(epoch.startsSession(first)).toBe(false);
    expect(epoch.startsSession({ ...running, generation: 1 })).toBe(false);
  }
});
