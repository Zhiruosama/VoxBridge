import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { SelectionCard, type SelectionView } from './SelectionPanel';

const snapshot: SelectionView = {
  id: 'test',
  theme: 'system',
  opacity: 85,
  target: '英语',
  languages: [{ value: '英语', label: 'English' }],
  content: { phase: 'offer' },
  labels: {
    translate: 'Translate',
    translating: 'Translating…',
    failed: 'Translation failed',
    selectionFailed: 'Select the text again',
    retry: 'Retry',
    result: 'Translation',
    copyResult: 'Copy translation',
    copied: 'Copied',
    copyFailed: 'Copy failed',
    targetLanguage: 'Target language',
    close: 'Close',
  },
};

function render(content: SelectionView['content']) {
  return renderToStaticMarkup(<SelectionCard view={{ ...snapshot, content }} />);
}

it('offers one explicit action before allowing language changes or copying', () => {
  const offer = render({ phase: 'offer' });
  expect(offer).toContain('Translate');
  expect(offer).not.toContain('Target language');
  expect(offer).not.toContain('Copy');
  const loading = render({ phase: 'loading' });
  expect(loading).toContain('Target language');
  expect(loading).toContain('Translating…');
  expect(loading).not.toContain('Retry');
});

it('only offers retry on failure and renders translations as inert text', () => {
  const error = render({ phase: 'failed' });
  expect(error).toContain('Retry');
  expect(error).toMatch(/aria-label="Copy translation" disabled/);
  const result = render({ phase: 'result', result: '<b>Hello</b>' });
  expect(result).toContain('&lt;b&gt;Hello&lt;/b&gt;');
  expect(result).toContain('Copy');
  expect(result).not.toContain('Retry');
  expect(result).toContain('text-translation-panel');
  expect(result).toContain('--text-panel-opacity:85%');
  expect(result).toContain('text-translation-result-heading');
  expect(result).not.toContain('disabled');
});

it('disables repeated clicks during verification and never offers retry or a target for changed text', () => {
  const checking = render({ phase: 'checking' });
  expect(checking).toContain('aria-busy="true"');
  expect(checking).toContain('disabled');
  expect(checking).not.toContain('Target language');
  const changed = render({ phase: 'selectionFailed' });
  expect(changed).toContain('Select the text again');
  expect(changed).toContain('Close');
  expect(changed).not.toMatch(/Translate|Target language|Retry|Copy/);
});

it('only confirms a successful clipboard write', () => {
  const view = { ...snapshot, content: { phase: 'result' as const, result: 'Hello' } };
  expect(renderToStaticMarkup(<SelectionCard view={view} copied />)).toContain('Copied');
  expect(renderToStaticMarkup(<SelectionCard view={view} copied={false} />)).toContain(
    'Copy failed',
  );
});
