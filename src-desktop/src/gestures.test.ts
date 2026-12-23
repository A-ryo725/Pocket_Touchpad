// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { GestureAction, Gestures, Os, Shortcut } from './api';
import { loadPage } from './dom';
import { createShortcutEditor } from './editor';
import { createGestureSettings } from './gestures';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const keys = (label: string, key: string, ...modifiers: ('meta' | 'alt' | 'primary')[]) =>
  ({ type: 'shortcut', label, modifiers, key }) as const;

const defaults: Gestures = {
  swipeUp: keys('タスクビュー', 'Tab', 'meta'),
  swipeDown: keys('デスクトップ表示', 'KeyD', 'meta'),
  swipeLeft: keys('アプリ切替', 'Tab', 'alt'),
  swipeRight: keys('アプリ切替', 'Tab', 'alt'),
  tap: { type: 'middleClick' },
};

const registered: Shortcut[] = [{ id: 1, label: 'コピー', modifiers: ['primary'], key: 'KeyC' }];

let gestures: Gestures;
let shortcuts: Shortcut[];
let changes: number;
let view: ReturnType<typeof createGestureSettings>;

function show(os: Os = 'windows') {
  editor.show(shortcuts, os);
  view.show(gestures, shortcuts, os);
}

let editor: ReturnType<typeof createShortcutEditor>;

beforeEach(() => {
  loadPage();
  gestures = defaults;
  shortcuts = registered;
  changes = 0;
  editor = createShortcutEditor({ change() {}, reset() {}, recording() {} });
  view = createGestureSettings({
    change(patch) {
      changes++;
      gestures = patch.gestures!;
      show();
    },
    record: editor.record,
  });
  show();
});

const select = (name: keyof Gestures) =>
  document.querySelector<HTMLSelectElement>(`[data-gesture="${name}"]`)!;
const texts = (name: keyof Gestures) => [...select(name).options].map((o) => o.text);
const chosen = (name: keyof Gestures) => texts(name)[select(name).selectedIndex];

function choose(name: keyof Gestures, text: string) {
  const at = texts(name).indexOf(text);
  expect(at, text).toBeGreaterThanOrEqual(0);
  select(name).value = select(name).options[at].value;
  select(name).dispatchEvent(new Event('change'));
}

describe('gesture rows', () => {
  it('offer nothing, middle click, the three standards, the list and recording', () => {
    expect(texts('swipeUp')).toEqual([
      'なし',
      '中クリック',
      'タスクビュー（Win + Tab）',
      'デスクトップ表示（Win + D）',
      'アプリ切替（Alt + Tab）',
      'コピー（Ctrl + C）',
      'キーを登録…',
    ]);
  });

  it('show what each one does', () => {
    expect(
      (['swipeUp', 'swipeDown', 'swipeLeft', 'swipeRight', 'tap'] as const).map(chosen),
    ).toEqual([
      'タスクビュー（Win + Tab）',
      'デスクトップ表示（Win + D）',
      'アプリ切替（Alt + Tab）',
      'アプリ切替（Alt + Tab）',
      '中クリック',
    ]);
  });

  it('change one assignment and keep the others', () => {
    choose('swipeUp', 'なし');
    expect(gestures).toEqual({ ...defaults, swipeUp: { type: 'none' } });
    choose('tap', 'コピー（Ctrl + C）');
    const copy: GestureAction = keys('コピー', 'KeyC', 'primary');
    expect(gestures.tap).toEqual(copy);
    expect(chosen('tap')).toBe('コピー（Ctrl + C）');
    expect(gestures.swipeUp).toEqual({ type: 'none' });
  });

  it('keep a shortcut that has left the list', () => {
    choose('swipeUp', 'コピー（Ctrl + C）');
    shortcuts = [];
    show();
    expect(chosen('swipeUp')).toBe('コピー（Ctrl + C）');
    expect(texts('swipeDown')).not.toContain('コピー（Ctrl + C）');
  });

  it('name the keys of the PC', () => {
    gestures = { ...defaults, swipeUp: keys('x', 'Tab', 'meta') };
    show('macos');
    expect(chosen('swipeUp')).toBe('x（Cmd + Tab）');
    expect(texts('swipeUp')).toContain('アプリ切替（Cmd + Tab）');
  });

  it('are not rebuilt while nothing changes', () => {
    const first = select('swipeUp').options[0];
    show();
    expect(select('swipeUp').options[0]).toBe(first);
  });
});

describe('recording a key for a gesture', () => {
  const dialog = () => $<HTMLDialogElement>('editor');

  function pick(preset: string) {
    const list = $<HTMLSelectElement>('preset');
    list.value = [...list.options].find((o) => o.text === preset)!.value;
    list.dispatchEvent(new Event('change'));
  }

  it('saves what the editor dialog recorded', () => {
    choose('swipeDown', 'キーを登録…');
    expect(dialog().open).toBe(true);
    expect($('editor-title').textContent).toBe('下にスワイプのキーを登録');
    // The row still shows what is assigned.
    expect(chosen('swipeDown')).toBe('デスクトップ表示（Win + D）');
    expect($<HTMLInputElement>('editor-label').value).toBe('デスクトップ表示');

    $<HTMLInputElement>('editor-label').value = '';
    pick('Alt + F4');
    dialog().close('save');
    expect(gestures.swipeDown).toEqual({
      type: 'shortcut',
      label: 'ウィンドウを閉じる',
      modifiers: ['alt'],
      key: 'F4',
    });
    expect(chosen('swipeDown')).toBe('ウィンドウを閉じる（Alt + F4）');
  });

  it('names it after its keys when left unnamed', () => {
    choose('tap', 'キーを登録…');
    expect($<HTMLInputElement>('editor-label').value).toBe('');
    const record = $('record');
    record.click();
    record.dispatchEvent(new KeyboardEvent('keydown', { code: 'F5' }));
    dialog().close('save');
    expect(gestures.tap).toEqual({ type: 'shortcut', label: 'F5', modifiers: [], key: 'F5' });
  });

  it('changes nothing when cancelled', () => {
    choose('swipeLeft', 'キーを登録…');
    $('cancel').click();
    expect(changes).toBe(0);
    expect(chosen('swipeLeft')).toBe('アプリ切替（Alt + Tab）');
  });
});
