// @vitest-environment happy-dom
import { expect, it } from 'vitest';
import { loadPage } from './dom';

it('has numbered steps for locking an iPhone and an Android phone', () => {
  loadPage();
  const [apple, android, ...more] = [...document.querySelectorAll('#help details')];
  expect(more).toEqual([]);
  const steps = (details: Element) =>
    [...details.querySelectorAll('ol > li')].map((li) => li.textContent!).join('|');

  expect(apple!.querySelector('summary')!.textContent).toContain('アクセスガイド');
  for (const word of ['アクセシビリティ', '3回', '開始', '終了']) {
    expect(steps(apple!)).toContain(word);
  }
  expect(android!.querySelector('summary')!.textContent).toContain('画面の固定');
  for (const word of ['セキュリティ', 'アプリ固定', '最近使ったアプリ', 'アイコン', '固定']) {
    expect(steps(android!)).toContain(word);
  }
  expect(android!.textContent).toContain('機種により');
});
