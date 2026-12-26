import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { OriginReview } from './OriginReview';
import { changedOrigin } from '../core/service-origin';
import { defaults, profileFor } from '../core/settings';

it('shows only the previous and proposed origins and distinguishes a single test from saving', () => {
  const saved = structuredClone(defaults);
  const profile = profileFor(saved, 'translation');
  profile.baseUrl = 'https://old.example/old-path';
  const change = changedOrigin(saved, {
    ...profile,
    baseUrl: 'https://new.example:9443/new-path',
  })!;
  const render = (purpose: 'test' | 'save') =>
    renderToStaticMarkup(<OriginReview changes={[change]} purpose={purpose} decide={() => {}} />);
  const test = render('test');
  expect(test).toContain('https://old.example');
  expect(test).toContain('https://new.example:9443');
  expect(test).not.toContain('-path');
  expect(test).toContain('仅本次测试使用');
  expect(test).toContain('取消');
  expect(test).not.toContain('确认使用并保存');
  expect(render('save')).toContain('确认使用并保存');
});
