import type { Segment } from './types';

export type CaptionLayout = 'sentence' | 'paragraph';
export type ParagraphIdentity = Pick<
  Segment,
  'paragraphId' | 'paragraphSize' | 'paragraphCharacters' | 'recognitionGroup'
>;

const leadIn = /^(?:i mean|what i mean is|i meant|我是说|我的意思是|我想说)[.,，。…\s]*$/iu;

export function isBackchannel(source: string) {
  return /^(?:yeah(?:,? yeah)?|yep|yup|uh[- ]huh|mm[- ]?hm+|oh|mhm|嗯{1,4}|哦{1,4}|噢{1,4}|哈{2,6})[.。…]*$/iu.test(
    source.trim(),
  );
}

// Start times approximate turn spacing, not silence. Allow more time for a
// long clause but never stitch across a long break or a timestamp reset.
function continuesThought(previous: Segment, source: string, startMs?: number) {
  const last = previous.source.trim();
  if (/[?？]$/u.test(last) || leadIn.test(source.trim())) return false;
  if (previous.startMs !== undefined && startMs !== undefined) {
    const gap = startMs - previous.startMs;
    const limit = last.length <= 24 ? 3500 : 8000;
    if (!Number.isFinite(gap) || gap < 0 || gap > limit) return false;
  }
  return leadIn.test(last) || !/[?？]$/u.test(source.trim());
}

export function connectFragment(value: string, hasNext: boolean) {
  return hasNext && leadIn.test(value) ? value.replace(/[.。]$/u, '') : value;
}

/** Assign identity only when source text is committed, never when a translation arrives.
 * Counts travel with the last member so trimming the first member cannot regroup history. */
export function assignParagraph(
  previous: Segment | undefined,
  id: string,
  source: string,
  group: string,
  speaker?: number,
  startMs?: number,
): ParagraphIdentity {
  const characters = Array.from(source).length;
  const limit = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u.test(source) ? 120 : 360;
  const join =
    previous?.final &&
    previous.recognitionGroup === group &&
    previous.speaker === speaker &&
    previous.paragraphId &&
    continuesThought(previous, source, startMs) &&
    (previous.paragraphSize ?? 1) <
      (isBackchannel(previous.source) && isBackchannel(source) ? 6 : 3) &&
    (previous.paragraphCharacters ?? 0) + characters <= limit;
  return {
    recognitionGroup: group,
    paragraphId: join ? previous.paragraphId : id,
    paragraphSize: join ? (previous.paragraphSize ?? 1) + 1 : 1,
    paragraphCharacters: join ? (previous.paragraphCharacters ?? 0) + characters : characters,
  };
}

export interface CaptionMember {
  segmentId: string;
  paragraphId?: string;
  speaker?: number;
  color?: string;
  final: boolean;
  source: string;
  translation?: string;
  translationState: 'pending' | 'ready' | 'failed';
  time: string;
}

/** Display projection only: keep member objects, ordering, revisions and pending slots intact. */
export function captionGroups<T extends CaptionMember>(lines: readonly T[], layout: CaptionLayout) {
  const groups: { id: string; members: T[] }[] = [];
  for (const line of lines) {
    const previous = groups.at(-1);
    const id =
      layout === 'paragraph' && line.final ? (line.paragraphId ?? line.segmentId) : line.segmentId;
    if (
      layout === 'paragraph' &&
      line.final &&
      !line.segmentId.startsWith('expression:') &&
      previous?.id === id &&
      previous.members[0].speaker === line.speaker &&
      previous.members.every(
        (member) => member.final && !member.segmentId.startsWith('expression:'),
      )
    )
      previous.members.push(line);
    else groups.push({ id, members: [line] });
  }
  return groups;
}

/** Join written text without inserting spaces into Chinese, Japanese or Thai. */
export function captionSeparator(previous: string, next: string): string {
  if (!previous || !next || /\s$/u.test(previous) || /^\s/u.test(next)) return '';
  if (/^[,.;:!?，。！？、；：)\]}”’]/u.test(next) || /[(\[{“‘]$/u.test(previous)) return '';
  const unspaced =
    /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}]/u;
  if (unspaced.test(Array.from(previous).at(-1)!) || unspaced.test(Array.from(next)[0])) return '';
  return ' ';
}

export function workspaceCaptions(
  segments: readonly Segment[],
  colors: { expression: string; recognition: string },
): CaptionMember[] {
  return segments.map((segment) => ({
    segmentId: segment.id,
    paragraphId: segment.paragraphId,
    speaker: segment.speaker,
    final: segment.final,
    color: colors[segment.id.startsWith('expression:') ? 'expression' : 'recognition'],
    source: segment.source,
    translation: segment.translation,
    time: segment.time,
    translationState: segment.translation
      ? 'ready'
      : segment.translationError
        ? 'failed'
        : 'pending',
  }));
}
