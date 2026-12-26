import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { ListeningNotice } from './ListeningStatus';
import { configurationSection } from '../core/configuration-guidance';

it.each([
  ['文字翻译', 'translation'],
  ['语音识别', 'asr'],
])('identifies the missing %s credential without masking the reason', (service, stage) => {
  const reason = '尚未保存密钥，请在设置中输入并保存。';
  const message = service + '服务密钥：' + reason;
  expect(configurationSection(message)).toBe(stage);
  const html = renderToStaticMarkup(
    <ListeningNotice
      message={message}
      onDismiss={() => {}}
      onSettings={() => {}}
      onRefresh={() => {}}
      refreshing={false}
    />,
  );
  expect(html).toContain('请检查' + service + '服务密钥');
  expect(html).toContain(reason);
  expect(html).toContain('服务设置');
});
