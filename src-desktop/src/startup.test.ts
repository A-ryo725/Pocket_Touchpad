// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { AppState, Launch } from './api';
import { loadPage } from './dom';
import { createStartup } from './startup';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const box = (id: string) => $<HTMLInputElement>(id);
const button = (id: string) => $<HTMLButtonElement>(id);

let asked: unknown[][];
let view: ReturnType<typeof createStartup>;

const off: Launch = { autostart: 'off', startMenu: false, temporary: false, offer: false };
const show = (launch: Partial<Launch> = {}) =>
  view.show({ launch: { ...off, ...launch } } as AppState);

beforeEach(() => {
  loadPage();
  asked = [];
  view = createStartup({
    setAutostart: (on) => asked.push(['autostart', on]),
    setStartMenu: (on) => asked.push(['startMenu', on]),
    answer: (autostart, startMenu) => asked.push(['answer', autostart, startMenu]),
  });
  show();
});

describe('the offer of the first run', () => {
  it('is shown only when the PC says so, with both ticked', () => {
    expect($('offer').hidden).toBe(true);
    show({ offer: true });
    expect($('offer').hidden).toBe(false);
    expect($('offer').textContent).toContain('PCの起動時に自動で開きますか？');
    expect(box('offer-autostart').checked).toBe(true);
    expect(box('offer-menu').checked).toBe(true);
    expect(asked).toEqual([]);
  });

  it('is at the top of the settings, away from the QR code', () => {
    expect($('offer').closest('main')!.firstElementChild).toBe($('offer'));
    expect($('offer').closest('#connection, dialog')).toBeNull();
  });

  it('switches on what is ticked', () => {
    show({ offer: true });
    button('offer-yes').click();
    box('offer-autostart').click();
    button('offer-yes').click();
    expect(asked).toEqual([
      ['answer', true, true],
      ['answer', false, true],
    ]);
  });

  it('switches nothing on when put off, whatever is ticked', () => {
    show({ offer: true });
    button('offer-no').click();
    expect(asked).toEqual([['answer', false, false]]);
  });

  it('keeps the ticks while the state is shown again', () => {
    show({ offer: true });
    box('offer-menu').click();
    show({ offer: true });
    expect(box('offer-menu').checked).toBe(false);
  });

  it('hands the focus to the settings when it goes away', () => {
    show({ offer: true });
    button('offer-no').focus();
    show();
    expect(document.activeElement).toBe(document.querySelector('main'));
  });

  it('leaves the focus alone when it was elsewhere', () => {
    show({ offer: true });
    box('autostart').focus();
    show();
    expect(document.activeElement).toBe(box('autostart'));
  });
});

describe('the switches', () => {
  const name = (id: string) => box(id).closest('label')!.querySelector('.text')!.textContent;

  it('say their names, and nothing under them while all is well', () => {
    for (const launch of [{}, { autostart: 'on' as const, startMenu: true }]) {
      show(launch);
      expect(name('autostart')).toBe('スタートアップアプリ');
      expect(name('start-menu')).toBe('スタートメニューに登録');
    }
  });

  it('show what Windows holds', () => {
    expect(box('autostart').checked).toBe(false);
    expect(box('start-menu').checked).toBe(false);
    show({ autostart: 'on', startMenu: true });
    expect(box('autostart').checked).toBe(true);
    expect(box('start-menu').checked).toBe(true);
    expect($('blocked').hidden).toBe(true);
  });

  it('ask the PC', () => {
    box('autostart').click();
    box('start-menu').click();
    show({ autostart: 'on', startMenu: true });
    box('autostart').click();
    box('start-menu').click();
    expect(asked).toEqual([
      ['autostart', true],
      ['startMenu', true],
      ['autostart', false],
      ['startMenu', false],
    ]);
  });

  it('show off, with where to turn it on, what Windows has disabled', () => {
    show({ autostart: 'blocked' });
    expect(box('autostart').checked).toBe(false);
    expect(box('autostart').disabled).toBe(false);
    expect($('blocked').hidden).toBe(false);
    expect($('blocked').textContent).toContain('タスク マネージャー');
    expect($('blocked').textContent).toContain('スタートアップ アプリ');
    expect($('autostart-state').textContent).toBe('Windows側でオフになっています');
    // The entry can still be taken away, for one about to delete the exe.
    button('unregister').focus();
    button('unregister').click();
    expect(asked).toEqual([['autostart', false]]);
    show();
    expect($('blocked').hidden).toBe(true);
    expect(document.activeElement).toBe(box('autostart'));
  });
});

describe('running from the temporary folder', () => {
  it('says at the top to extract it, and cannot switch on', () => {
    show({ temporary: true });
    expect($('temporary').hidden).toBe(false);
    expect($('temporary').textContent).toContain('展開');
    expect($('temporary').closest('main')).not.toBeNull();
    expect(box('autostart').disabled).toBe(true);
    expect(box('start-menu').disabled).toBe(true);
    expect($('autostart-state').textContent).toContain('一時フォルダー');
  });

  it('can still switch off what was on', () => {
    show({ temporary: true, autostart: 'on', startMenu: true });
    expect(box('autostart').disabled).toBe(false);
    expect(box('start-menu').disabled).toBe(false);
  });

  it('is not mentioned otherwise', () => {
    expect($('temporary').hidden).toBe(true);
    expect(box('autostart').disabled).toBe(false);
  });
});
