// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import { loadPage } from './dom';
import { createTabs } from './tabs';

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const main = () => document.querySelector('main')!;
const tabs = () => [...document.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
const panels = () => [...document.querySelectorAll<HTMLElement>('[role="tabpanel"]')];
const panel = (name: string) => $(`panel-${name}`);
const selected = () =>
  tabs()
    .filter((tab) => tab.getAttribute('aria-selected') === 'true')
    .map((tab) => tab.textContent!.trim());
const shown = () =>
  panels()
    .filter((one) => !one.hidden)
    .map((one) => one.id);

function press(key: string, init: KeyboardEventInit = {}) {
  const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init });
  document.activeElement!.dispatchEvent(event);
  return event;
}

beforeEach(() => {
  loadPage();
  createTabs();
});

describe('the tabs', () => {
  it('are a vertical list of three, each with its panel', () => {
    const list = document.querySelector('[role="tablist"]')!;
    expect(list.getAttribute('aria-orientation')).toBe('vertical');
    expect(tabs().map((tab) => tab.textContent!.trim())).toEqual(['ホーム', '起動', 'その他']);
    for (const tab of tabs()) {
      expect(tab.type, tab.id).toBe('button');
      expect(tab.querySelector('use'), tab.id).not.toBeNull();
      const its = $(tab.getAttribute('aria-controls')!);
      expect(its.getAttribute('role')).toBe('tabpanel');
      expect(its.getAttribute('aria-labelledby')).toBe(tab.id);
    }
  });

  it('open on ホーム', () => {
    expect(selected()).toEqual(['ホーム']);
    expect(shown()).toEqual(['panel-home']);
  });

  it('show the panel of the one clicked, and only that', () => {
    $('tab-startup').click();
    expect(selected()).toEqual(['起動']);
    expect(shown()).toEqual(['panel-startup']);
    $('tab-other').click();
    expect(selected()).toEqual(['その他']);
    expect(shown()).toEqual(['panel-other']);
  });

  it('move and select with the arrows, round the ends, and with Home and End', () => {
    $('tab-home').focus();
    const rows: [string, string][] = [
      ['ArrowDown', 'tab-startup'],
      ['ArrowRight', 'tab-other'],
      ['ArrowDown', 'tab-home'],
      ['ArrowUp', 'tab-other'],
      ['ArrowLeft', 'tab-startup'],
      ['Home', 'tab-home'],
      ['End', 'tab-other'],
    ];
    for (const [key, id] of rows) {
      // The window must not scroll with the key that moves the tab.
      expect(press(key).defaultPrevented, key).toBe(true);
      expect(document.activeElement, key).toBe($(id));
      expect($(id).getAttribute('aria-selected'), key).toBe('true');
      expect(shown(), key).toEqual([$(id).getAttribute('aria-controls')]);
    }
  });

  it('leave other keys alone, and arrows held with Alt or Ctrl', () => {
    $('tab-home').focus();
    for (const [key, init] of [
      ['Tab', {}],
      ['a', {}],
      ['ArrowDown', { altKey: true }],
      ['ArrowDown', { ctrlKey: true }],
      ['End', { metaKey: true }],
    ] as const) {
      expect(press(key, init).defaultPrevented, key).toBe(false);
    }
    expect(selected()).toEqual(['ホーム']);
  });

  it('let Tab go from the list into the content', () => {
    // Only the selected one is in the Tab order, and the content follows.
    expect(tabs().map((tab) => tab.tabIndex)).toEqual([0, -1, -1]);
    $('tab-other').click();
    expect(tabs().map((tab) => tab.tabIndex)).toEqual([-1, -1, 0]);
    expect(document.getElementById('rail')!.nextElementSibling).toBe(main());
  });

  it('start another panel at its top, and leave the one shown where it is', () => {
    main().scrollTop = 40;
    $('tab-home').click();
    expect(main().scrollTop).toBe(40);
    $('tab-startup').click();
    expect(main().scrollTop).toBe(0);
  });
});

describe('what each holds', () => {
  const heading = (name: string) =>
    [...panel(name).querySelectorAll('h1')].map((one) => one.textContent);
  const legends = (name: string) =>
    [...panel(name).querySelectorAll('legend')].map((one) => one.textContent);
  const holds = (name: string, id: string) => panel(name).contains($(id));

  it('ホーム has the uses, the handling and the shortcuts', () => {
    expect(heading('home')).toEqual(['ホーム']);
    expect(legends('home')).toEqual([
      '使い方',
      '操作感',
      '3本指の操作',
      'スマホの画面',
    ]);
    expect(holds('home', 'settings')).toBe(true);
    expect(holds('home', 'shortcuts')).toBe(true);
  });

  it('起動 has its three rows, in a group of that name with no second heading', () => {
    expect(heading('startup')).toEqual(['起動']);
    expect(legends('startup')).toEqual([]);
    const group = panel('startup').querySelector('fieldset')!;
    expect(group.getAttribute('aria-label')).toBe('起動');
    for (const id of ['autostart', 'blocked', 'start-menu', 'open-hotkey-key']) {
      expect(group.contains($(id)), id).toBe(true);
    }
  });

  it('その他 has the theme picker and the software used', () => {
    expect(heading('other')).toEqual(['その他']);
    expect(holds('other', 'theme-picker')).toBe(true);
    expect(holds('other', 'licenses')).toBe(true);
    expect($('licenses-title').textContent).toBe('使用しているソフト');
  });

  it('keeps the offer and the temporary folder above every one', () => {
    const [first] = panels();
    for (const id of ['offer', 'temporary']) {
      expect($(id).closest('[role="tabpanel"]'), id).toBeNull();
      expect(main().contains($(id)), id).toBe(true);
      expect($(id).compareDocumentPosition(first!) & Node.DOCUMENT_POSITION_FOLLOWING, id).toBeTruthy();
    }
  });

  it('has nothing of locking the phone, which the README tells', () => {
    expect(document.getElementById('help')).toBeNull();
    expect(document.body.textContent).not.toContain('アクセスガイド');
  });
});
