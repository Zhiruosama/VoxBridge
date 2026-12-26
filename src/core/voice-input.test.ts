import { expect, it } from 'vitest';
import { recordingPlan, recordingText } from './voice-input';

it('requires explicit consent to include an existing draft when direct send is on', () => {
  expect(recordingPlan('A', 'B', true, false, false)).toBe('confirm');
  expect(recordingText('A', 'B', 'recording')).toBe('B');
  expect(recordingText('A', 'B', 'combined')).toBe('A\nB');
});

it('sends only a new recording for an empty draft and keeps overlong text for editing', () => {
  for (const draft of ['', '  ']) {
    expect(recordingPlan(draft, 'B', true, false, false)).toBe('send');
    expect(recordingText(draft, 'B', 'recording')).toBe('B');
  }
  expect(recordingPlan('', 'B'.repeat(2001), true, false, false)).toBe('shorten');
});

it('appends only for review when dictating or when the draft changed during recording', () => {
  expect(recordingPlan('A', 'B', false, false, false)).toBe('append');
  expect(recordingPlan('', 'B', true, true, false)).toBe('append');
  expect(recordingText('edited', 'B', 'combined')).toBe('edited\nB');
});

it('discards late transcripts after cancellation, even when direct send is on', () => {
  for (const draft of ['', 'A']) {
    expect(recordingPlan(draft, 'B', true, false, true)).toBe('discard');
  }
});
