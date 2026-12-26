import { describe, expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { createElement } from 'react';
import CaptionFeed, { sameCaptionGroup } from '../components/CaptionFeed';
import {
  assignParagraph,
  captionGroups,
  captionSeparator,
  isBackchannel,
  workspaceCaptions,
} from './caption-layout';
import { appendExpression, applyTranscript, applyTranslation } from './session';
import { defaults, parseSettings } from './settings';
import { overlaySnapshot } from './overlay';
import type { Session } from './types';

function add(
  state: Session,
  id: string,
  source = 'A sentence.',
  generation = 0,
  final = true,
): Session {
  return applyTranscript(state, {
    sessionId: state.id!,
    segmentId: id,
    revision: 1,
    text: source,
    generation,
    final,
  });
}
function three() {
  let state: Session = { id: 'session', segments: [] };
  for (const id of ['a', 'b', 'c']) state = add(state, id);
  return state;
}
const lines = (state: Session) => workspaceCaptions(state.segments, defaults.captionColors);

describe('caption display projection', () => {
  it.each([
    { edit: 'withdrawal across a gap', step: 3000, text: '', groups: [['a'], ['c'], ['d']] },
    {
      edit: 'same-speaker question',
      step: 300,
      text: 'Tonight?',
      groups: [['a'], ['b'], ['c'], ['d']],
    },
  ])(
    'rechecks both feeds after a $edit without moving sentence anchors',
    ({ step, text, groups }) => {
      let state: Session = { id: 'chat', segments: [] };
      const put = (segmentId: string, startMs: number, value: string, correction = false) => {
        state = applyTranscript(
          state,
          {
            sessionId: 'chat',
            segmentId,
            startMs,
            text: value,
            final: true,
            revision: correction ? 2 : 1,
            correction,
          },
          1,
          true,
        );
      };
      put('a', 0, 'Yeah.');
      put('b', step, 'Yeah.');
      put('c', step * 2, 'Yeah.');
      put('d', 15000, 'Later.');
      state = applyTranslation(state, 'chat', 'c', 1, '嗯。');
      const before = state.segments;
      expect(captionGroups(lines(state), 'paragraph').map((g) => g.members.length)).toEqual([3, 1]);
      put('b', step, text, true);
      expect(state.segments[0]).toBe(before[0]);
      expect(state.segments.at(-1)).toBe(before.at(-1));
      expect(state.segments.at(-2)?.translation).toBe('嗯。');
      for (const [scope, members] of [
        ['workspace', lines(state)],
        ['overlay', overlaySnapshot(state, 'running', defaults.subtitle, 1).lines],
      ] as const) {
        for (const layout of ['paragraph', 'sentence'] as const) {
          expect(
            captionGroups(members, layout).map((g) => g.members.map((m) => m.segmentId)),
          ).toEqual(groups);
          const html = renderToStaticMarkup(
            createElement(CaptionFeed, { lines: members, scope, layout }),
          );
          expect(html).not.toContain('caption-backchannel');
          expect(
            Array.from(html.matchAll(/data-caption-id="([^"]+)"/g), (match) => match[1]),
          ).toEqual(groups.flat());
        }
      }
    },
  );

  it('isolates missing labels, changed speakers and long breaks in both feeds', () => {
    let state: Session = { id: 'chat', segments: [] };
    const put = (id: string, startMs: number, speaker?: number, correction = false) => {
      state = applyTranscript(
        state,
        {
          sessionId: 'chat',
          segmentId: id,
          revision: correction ? 2 : 1,
          correction,
          startMs,
          final: true,
          text: 'I can join the voice channel later.',
        },
        speaker,
        true,
      );
    };
    put('a', 0, 1);
    put('b', 2000, 1);
    put('c', 4000, 1);
    expect(captionGroups(lines(state), 'paragraph')).toHaveLength(1);
    put('b', 2000, 2, true);
    put('d', 60000, 1);
    put('e', 61000);
    put('f', 62000);
    put('g', 63000, 2);
    put('h', 100, 2);
    for (const members of [
      lines(state),
      overlaySnapshot(state, 'running', defaults.subtitle, 1).lines,
    ]) {
      expect(
        captionGroups(members, 'paragraph').map((g) => g.members.map((m) => m.segmentId)),
      ).toEqual(['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'].map((id) => [id]));
    }
  });

  it('compresses consecutive acknowledgments and keeps corrections, questions and failures prominent', () => {
    let state: Session = { id: 'chat', segments: [] };
    for (const [i, text] of ['Yeah.', 'Uh-huh.', '嗯嗯。', 'Oh.', 'Wait.', 'No.'].entries()) {
      state = add(state, String(i), text);
      if (i !== 3) state = applyTranslation(state, 'chat', String(i), 1, 'reply ' + i);
    }
    for (const word of ['Wait.', 'No.', 'Yeah?', 'Oh!', 'Yeah, but no.', '嗯？', 'Oh 12'])
      expect(isBackchannel(word)).toBe(false);
    const members = lines(state);
    expect(captionGroups(members, 'paragraph').map((g) => g.members.length)).toEqual([4, 2]);
    for (const scope of ['workspace', 'overlay'] as const) {
      const render = (layout: 'sentence' | 'paragraph') =>
        renderToStaticMarkup(createElement(CaptionFeed, { lines: members, scope, layout }));
      const html = render('paragraph');
      expect(html.match(/caption-backchannel/g)).toHaveLength(5);
      expect(html).toContain('翻译中…');
      expect(html.match(/data-caption-id=/g)).toHaveLength(6);
      expect(render('sentence')).not.toContain('caption-backchannel');
    }
  });

  it('keeps a short lead-in with its continuation without joining questions or distant turns', () => {
    let state: Session = { id: 'chat', segments: [] };
    for (const [i, text] of [
      'Tonight?',
      'Yeah.',
      'Wait.',
      'I mean.',
      'Tomorrow.',
      'Okay.',
    ].entries()) {
      state = applyTranscript(state, {
        sessionId: 'chat',
        segmentId: String(i),
        revision: 1,
        final: true,
        text,
        startMs: i === 5 ? 9000 : i * 1000,
      });
    }
    state = applyTranslation(state, 'chat', '3', 1, '我是说。');
    state = applyTranslation(state, 'chat', '4', 1, '明天。');
    for (const members of [
      lines(state),
      overlaySnapshot(state, 'running', defaults.subtitle, 1).lines,
    ]) {
      expect(captionGroups(members, 'paragraph').map((g) => g.members.length)).toEqual([
        1, 2, 2, 1,
      ]);
      const render = (layout: 'sentence' | 'paragraph') =>
        renderToStaticMarkup(
          createElement(CaptionFeed, { lines: members, scope: 'workspace', layout }),
        ).replace(/<[^>]+>/g, '');
      expect(render('paragraph')).toContain('我是说明天。');
      expect(render('sentence')).toContain('我是说。');
    }
  });

  it('reuses cloned caption groups but refreshes every displayed field and locale', () => {
    const group = {
      lines: lines(three()),
      layout: 'paragraph',
      scope: 'workspace',
      content: 'bilingual',
      language: 'zh-CN',
    } as const;
    expect(sameCaptionGroup(group, structuredClone(group))).toBe(true);
    expect(sameCaptionGroup(group, { ...group, language: 'en' })).toBe(false);
    expect(sameCaptionGroup(group, { ...group, layout: 'sentence' })).toBe(false);
    expect(sameCaptionGroup(group, { ...group, scope: 'overlay' })).toBe(false);
    expect(sameCaptionGroup(group, { ...group, content: 'translation' })).toBe(false);
    expect(sameCaptionGroup(group, { ...group, lines: group.lines.slice(1) })).toBe(false);
    for (const update of [
      { translation: '新译文' },
      { translationState: 'failed' as const },
      { source: 'corrected' },
      { segmentId: 'other' },
      { paragraphId: 'other' },
      { speaker: 2 },
      { time: 'updated' },
      { final: false },
      { color: '#123456' },
    ]) {
      const next = structuredClone(group);
      Object.assign(next.lines[1], update);
      expect(sameCaptionGroup(group, next)).toBe(false);
    }
  });

  it('groups at most three committed members and leaves the partial tail independent', () => {
    let state = three();
    state = add(state, 'partial', 'Still speaking', 0, false);
    expect(
      captionGroups(lines(state), 'paragraph').map((g) => g.members.map((m) => m.segmentId)),
    ).toEqual([['a', 'b', 'c'], ['partial']]);
    expect(captionGroups(lines(state), 'sentence')).toHaveLength(4);
    state = applyTranscript(state, {
      sessionId: 'session',
      segmentId: 'partial',
      revision: 2,
      text: 'Now complete.',
      final: true,
    });
    expect(state.segments.at(-1)?.paragraphId).toBe('partial');
  });

  it('replaces a combined preview with distinct speaker captions in both windows', () => {
    const preview = add({ id: 'session', segments: [] }, 'a', 'Really? Yes.', 0, false);
    const first = applyTranscript(
      preview,
      {
        sessionId: 'session',
        segmentId: 'a',
        revision: 2,
        text: 'Really?',
        final: true,
      },
      1,
    );
    let state = applyTranscript(
      first,
      {
        sessionId: 'session',
        segmentId: 'b',
        revision: 1,
        text: 'Yes.',
        final: true,
      },
      2,
    );
    state = applyTranslation(state, 'session', 'b', 1, '对。');
    state = applyTranslation(state, 'session', 'a', 2, '真的吗？');
    const workspace = lines(state);
    const overlay = overlaySnapshot(state, 'running', defaults.subtitle, 1).lines;
    for (const [scope, members] of [
      ['workspace', workspace],
      ['overlay', overlay],
    ] as const) {
      expect(captionGroups(members, 'paragraph')).toHaveLength(2);
      expect(members.map(({ speaker, translation }) => [speaker, translation])).toEqual([
        [1, '真的吗？'],
        [2, '对。'],
      ]);
      const html = renderToStaticMarkup(
        createElement(CaptionFeed, { lines: members, scope, layout: 'paragraph' }),
      );
      expect(html).toContain('说话人 1');
      expect(html).toContain('说话人 2');
    }
  });

  it('keeps paragraph identities and pending slots when translations arrive out of order', () => {
    let state = three();
    const identities = state.segments.map((s) => s.paragraphId);
    state = applyTranslation(state, 'session', 'c', 1, 'Third.');
    state = applyTranslation(state, 'session', 'a', 1, 'First.');
    const group = captionGroups(lines(state), 'paragraph')[0];
    expect(group.members.map((m) => m.translation)).toEqual(['First.', undefined, 'Third.']);
    expect(group.members[1].translationState).toBe('pending');
    expect(state.segments.map((s) => s.paragraphId)).toEqual(identities);
    const before = structuredClone(state);
    captionGroups(lines(state), 'sentence');
    captionGroups(lines(state), 'paragraph');
    expect(state).toEqual(before);
  });

  it('does not cross recovery generations, sessions or expression messages', () => {
    let state = add(three(), 'new-generation', 'New audio.', 1);
    expect(state.segments.at(-1)?.paragraphId).toBe('new-generation');
    state = appendExpression(state, {
      id: 'mine',
      source: 'My message.',
      translation: '我的消息。',
      time: 'now',
    });
    state = add(state, 'after-expression', 'Back to listening.', 1);
    expect(state.segments.at(-1)?.paragraphId).toBe('after-expression');
    state = add({ ...state, id: 'another' }, 'new-session', 'Another source.', 1);
    expect(state.segments.at(-1)?.paragraphId).toBe('new-session');
  });

  it('bounds source character counts and retains group IDs after history clipping', () => {
    let state: Session = { id: 'session', segments: [] };
    for (let i = 0; i < 502; i++) state = add(state, String(i));
    expect(state.segments).toHaveLength(500);
    expect(state.segments[0].id).toBe('2');
    expect(state.segments[0].paragraphId).toBe('0');
    const projected = captionGroups(lines(state), 'paragraph');
    expect(projected[0].id).toBe('0');
    expect(projected[0].members.map((m) => m.segmentId)).toEqual(['2']);
    for (const text of ['你'.repeat(61), 'a'.repeat(181)]) {
      let bounded: Session = { id: 'budget', segments: [] };
      bounded = add(add(bounded, 'first', text), 'second', text);
      expect(bounded.segments[1].paragraphId).toBe('second');
    }
    expect(assignParagraph(undefined, 'unicode', '😀', 'g').paragraphCharacters).toBe(1);
  });

  it('uses the same member identities in main and bounded overlay projections', () => {
    const state = three();
    const snapshot = overlaySnapshot(
      state,
      'running',
      defaults.subtitle,
      1,
      defaults.captionColors,
      'en',
      'paragraph',
    );
    expect(snapshot.captionLayout).toBe('paragraph');
    expect(captionGroups(snapshot.lines, 'paragraph').map((g) => g.id)).toEqual(
      captionGroups(lines(state), 'paragraph').map((g) => g.id),
    );
    expect(snapshot.lines.map((l) => l.source)).toEqual(state.segments.map((s) => s.source));
    expect(parseSettings({ ...defaults, captionLayout: 'paragraph' }).captionLayout).toBe(
      'paragraph',
    );
    expect(parseSettings({ ...defaults, captionLayout: 'invalid' }).captionLayout).toBe('sentence');
  });

  it('joins CJK and Thai without spaces, but preserves word spaces, decimals and punctuation', () => {
    for (const [left, right, expected] of [
      ['你好。', '明天见。', ''],
      ['テスト。', '次です。', ''],
      ['สวัสดี', 'ครับ', ''],
      ['Hello.', 'Next sentence.', ' '],
      ['السعر', '٣٫١٤ دولار', ' '],
      ['안녕하세요.', '반갑습니다.', ' '],
      ['Dr.', 'Smith paid 3.14 dollars.', ' '],
      ['Ready', '?', ''],
      ['Hello ', 'world', ''],
    ])
      expect(captionSeparator(left, right)).toBe(expected);
  });

  it('renders each translated, pending and failed slot without losing original text or anchors', () => {
    let state = three();
    state = applyTranslation(state, 'session', 'a', 1, 'First result.');
    state = {
      ...state,
      segments: state.segments.map((s) => (s.id === 'c' ? { ...s, translationError: true } : s)),
    };
    const html = renderToStaticMarkup(
      createElement(CaptionFeed, { lines: lines(state), layout: 'paragraph', scope: 'workspace' }),
    );
    expect((html.match(/<article/g) ?? []).length).toBe(1);
    expect(html).toContain('First result.');
    expect(html).toContain('翻译中…');
    expect(html).toContain('暂未译出');
    for (const id of ['a', 'b', 'c']) expect(html).toContain(`data-caption-id="${id}"`);
    expect((html.match(/A sentence\./g) ?? []).length).toBe(3);
    expect(html).toContain('dir="auto"');
  });
});

describe('floating bilingual switch', () => {
  it('shows both languages when on, only translations when off, without mutating captions', () => {
    let state = add({ id: 'session', segments: [] }, 'a', 'Original sentence.');
    state = applyTranslation(state, 'session', 'a', 1, '译文内容。');
    const members = lines(state);
    const render = (content: 'bilingual' | 'translation') =>
      renderToStaticMarkup(
        createElement(CaptionFeed, {
          lines: members,
          layout: 'sentence',
          scope: 'overlay',
          content,
        }),
      );
    expect(render('bilingual')).toContain('Original sentence.');
    expect(render('bilingual')).toContain('译文内容。');
    expect(render('translation')).not.toContain('Original sentence.');
    expect(render('translation')).toContain('译文内容。');
    expect(members[0].source).toBe('Original sentence.');
    expect(render('bilingual')).toContain('Original sentence.');
  });
  it('does not leak the source while waiting for translation or after a failure', () => {
    for (const final of [true, false]) {
      const state = add(
        { id: 'session', segments: [] },
        'a',
        'Private original sentence.',
        0,
        final,
      );
      for (const failed of [false, true]) {
        const members = lines(state).map((line) => ({
          ...line,
          translationState: failed ? ('failed' as const) : ('pending' as const),
        }));
        const html = renderToStaticMarkup(
          createElement(CaptionFeed, {
            lines: members,
            layout: 'paragraph',
            scope: 'overlay',
            content: 'translation',
          }),
        );
        expect(html).not.toContain('Private original sentence.');
        expect(html).toContain(!final ? '识别中…' : failed ? '暂未译出' : '翻译中…');
        expect(html).toContain('data-caption-id="a"');
      }
    }
  });
});
