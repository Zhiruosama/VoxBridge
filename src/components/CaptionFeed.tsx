import { memo, type CSSProperties } from 'react';
import { t, useUiLanguage, type UiLanguage } from '../i18n';
import {
  captionGroups,
  captionSeparator,
  connectFragment,
  isBackchannel,
  type CaptionLayout,
  type CaptionMember,
} from '../core/caption-layout';
import ExpressionReveal from './ExpressionReveal';

interface FeedProps {
  lines: readonly CaptionMember[];
  layout: CaptionLayout;
  scope: 'workspace' | 'overlay';
  content?: 'source' | 'translation' | 'bilingual';
}

/** Keep a single language subscription even with hundreds of groups. */
const CaptionFeed = memo(function CaptionFeed({
  lines,
  layout,
  scope,
  content = 'bilingual',
}: FeedProps) {
  const language = useUiLanguage();
  return (
    <>
      {captionGroups(lines, layout).map(({ members }) => (
        <CaptionGroup
          key={members[0].segmentId}
          language={language}
          lines={members}
          layout={layout}
          scope={scope}
          content={content}
        />
      ))}
    </>
  );
});

export default CaptionFeed;

type GroupProps = FeedProps & { language: UiLanguage };

// Workspace projections and deserialized overlay snapshots recreate unchanged member objects.
export function sameCaptionGroup(previous: GroupProps, next: GroupProps) {
  return (
    previous.language === next.language &&
    previous.scope === next.scope &&
    previous.layout === next.layout &&
    previous.content === next.content &&
    previous.lines.length === next.lines.length &&
    previous.lines.every((line, index) => {
      const current = next.lines[index];
      return (
        line === current ||
        (line.segmentId === current.segmentId &&
          line.paragraphId === current.paragraphId &&
          line.speaker === current.speaker &&
          line.color === current.color &&
          line.final === current.final &&
          line.time === current.time &&
          line.source === current.source &&
          line.translation === current.translation &&
          line.translationState === current.translationState)
      );
    })
  );
}

const CaptionGroup = memo(function CaptionGroup({ lines, layout, scope, content }: GroupProps) {
  const first = lines[0];
  const expression = first.segmentId.startsWith('expression:');
  const color = first.color ?? '#ffffff';
  const main = scope === 'workspace';
  const speaker =
    first.speaker === undefined ? null : (
      <span className="caption-speaker">{t('说话人 {0}', first.speaker)}</span>
    );
  const reveal = (value: string) =>
    main && expression ? <ExpressionReveal text={value} /> : value;
  const hasSource = (line: CaptionMember) =>
    content !== 'translation' && (!main || line.source.trim() !== line.translation?.trim());
  function row(kind: 'source' | 'translation') {
    let previous = '';
    return lines.map((line, index) => {
      if (kind === 'source' && !hasSource(line)) return null;
      const next = lines[index + 1];
      const value = connectFragment(
        kind === 'source' ? line.source : (line.translation ?? ''),
        !!next && (kind === 'source' ? hasSource(next) : !!next.translation),
      );
      const pending =
        kind === 'translation' && !line.translation && (line.final || content === 'translation');
      if (!value && !pending) return null;
      const separator = captionSeparator(previous, value);
      const repeated =
        index > 0 && isBackchannel(lines[index - 1].source) && isBackchannel(line.source);
      if (value) previous = value;
      return (
        <span
          key={line.segmentId}
          data-caption-id={kind === 'source' || !hasSource(line) ? line.segmentId : undefined}
          className={
            !line.translation && kind === 'translation'
              ? 'caption-untranslated'
              : repeated
                ? 'caption-backchannel'
                : undefined
          }
        >
          {separator}
          {reveal(value)}
          {pending && (
            <span className="caption-inline-status" role="status">
              {t(
                !line.final
                  ? '识别中…'
                  : line.translationState === 'failed'
                    ? '暂未译出'
                    : '翻译中…',
              )}
            </span>
          )}
        </span>
      );
    });
  }
  return (
    <article
      className={`${main ? 'segment' : 'overlay-caption'} caption-group is-${layout}`}
      style={
        {
          color: main ? undefined : color,
          '--caption-color': color === '#ffffff' ? 'var(--text)' : color,
          '--caption-source':
            color === '#ffffff' ? 'var(--muted)' : `color-mix(in srgb, ${color} 72%, var(--bg))`,
          '--overlay-source-color': `color-mix(in srgb, ${color} 72%, #16181d)`,
        } as CSSProperties
      }
    >
      {main ? (
        <div className="segment-meta">
          <time>{first.time}</time>
          {speaker}
          {!first.final && <span>{t('识别中…')}</span>}
        </div>
      ) : (
        speaker
      )}
      {content !== 'translation' && lines.some(hasSource) && (
        <p
          dir="auto"
          className={
            main
              ? 'source-text'
              : content === 'source'
                ? 'subtitle-overlay-translation'
                : 'subtitle-overlay-source'
          }
        >
          {row('source')}
        </p>
      )}
      {content !== 'source' && (
        <p dir="auto" className={main ? 'translation-text' : 'subtitle-overlay-translation'}>
          {row('translation')}
        </p>
      )}
    </article>
  );
}, sameCaptionGroup);
