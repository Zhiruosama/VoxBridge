import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import NicknameEditor from './NicknameEditor';

it('keeps 120 nicknames behind a closed dialog with only eight rows on the first page', () => {
  const nicknames = Array.from({ length: 120 }, (_, index) => ({
    name: `player-${index + 1}`,
    recognition: index % 4 === 0,
  }));
  const html = renderToStaticMarkup(<NicknameEditor nicknames={nicknames} onChange={() => {}} />);

  expect(html).toContain('120 个昵称，30 个用于语音识别');
  expect(html).toContain('aria-haspopup="dialog"');
  expect(html).not.toMatch(/<dialog[^>]+\bopen=/);
  expect(html.match(/class="nickname-row"/g)).toHaveLength(8);
  expect(html).toContain('第 1–8 条，共 120 条');
  expect(html).toContain('aria-label="下一页"');
});
