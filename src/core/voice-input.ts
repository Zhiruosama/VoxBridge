export type RecordingChoice = 'recording' | 'combined';

export function recordingPlan(
  draft: string,
  transcript: string,
  direct: boolean,
  edited: boolean,
  cancelled: boolean,
) {
  if (cancelled) return 'discard';
  if (edited || !direct) return 'append';
  if (draft.trim()) return 'confirm';
  return [...transcript].length > 2000 ? 'shorten' : 'send';
}

export function recordingText(draft: string, transcript: string, choice: RecordingChoice) {
  return choice === 'recording' ? transcript : [draft, transcript].filter(Boolean).join('\n');
}
