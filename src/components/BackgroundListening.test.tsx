import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { BackgroundListening, type ListeningPhase } from './ListeningStatus';

function render(phase: ListeningPhase, settings = true) {
  return renderToStaticMarkup(
    <BackgroundListening phase={phase} settings={settings} onStop={() => {}} />,
  );
}

it('keeps an explicit stop action outside the workspace throughout live listening', () => {
  expect(render('idle')).toBe('');
  for (const phase of ['starting', 'running', 'recovering'] as const) {
    expect(render(phase)).toContain('下次监听生效');
    expect(render(phase, false)).toContain('停止监听');
    expect(render(phase)).not.toContain('disabled');
  }
  expect(render('stopping')).toContain('disabled');
});
