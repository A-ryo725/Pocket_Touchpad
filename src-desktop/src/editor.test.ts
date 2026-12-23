// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { Shortcut } from './api';
import { loadPage } from './dom';
import { createShortcutEditor } from './editor';

const list = (...names: string[]): Shortcut[] =>
  names.map((label, i) => ({ id: i + 1, label, modifiers: [], key: 'KeyA' }));

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

let shortcuts: Shortcut[];
let editor: ReturnType<typeof createShortcutEditor>;

function start(initial: Shortcut[]) {
  shortcuts = initial;
  editor.show(shortcuts, 'windows');
}

beforeEach(() => {
  loadPage();
  editor = createShortcutEditor({
    change(patch) {
      shortcuts = patch.shortcuts!;
      editor.show(shortcuts, 'windows');
    },
    reset() {},
  });
});

/** Focuses and clicks, as a keyboard user does. */
function press(label: string) {
  const button = document.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!;
  button.focus();
  button.click();
}

const focused = () => document.activeElement?.getAttribute('aria-label') ?? document.activeElement?.id;

describe('focus in the list', () => {
  it('moves to the next row, then the previous one, then 追加 as rows are deleted', () => {
    start(list('a', 'b', 'c'));
    press('bを削除');
    expect(focused()).toBe('cを削除');
    press('cを削除');
    expect(focused()).toBe('aを削除');
    press('aを削除');
    expect(focused()).toBe('add');
  });

  it('turns to the other arrow when a row reaches an end', () => {
    start(list('a', 'b', 'c'));
    press('bを上へ');
    expect(focused()).toBe('bを下へ');
    press('bを下へ');
    expect(focused()).toBe('bを下へ');
    press('bを下へ');
    expect(focused()).toBe('bを上へ');
  });
});

describe('recording', () => {
  const key = (type: 'keydown' | 'keyup', code: string, repeat = false) => {
    const event = new KeyboardEvent(type, { code, repeat, bubbles: true, cancelable: true });
    $('record').dispatchEvent(event);
    return event.defaultPrevented;
  };

  beforeEach(() => {
    start(list());
    $('add').click();
  });

  it('leaves Space free to press the button', () => {
    expect(key('keydown', 'Space')).toBe(false);
    expect(key('keyup', 'Space')).toBe(false);
  });

  it('swallows only the release of the key it recorded', () => {
    $('record').click();
    expect(key('keydown', 'Space')).toBe(true);
    expect($('record').textContent).toBe('Space');
    expect(key('keyup', 'Space')).toBe(true);
    // The next press is an ordinary one again.
    expect(key('keydown', 'Space')).toBe(false);
    expect(key('keyup', 'Space')).toBe(false);
  });

  it('takes the repeats and the release of a key held after it was recorded', () => {
    for (const code of ['Space', 'Enter']) {
      $('record').click();
      expect(key('keydown', code)).toBe(true);
      // A repeat left alone would press the button and record again.
      expect(key('keydown', code, true)).toBe(true);
      expect(key('keydown', code, true)).toBe(true);
      expect(key('keyup', code)).toBe(true);
      expect($('record').textContent).toBe(code);
    }
  });

  it('forgets a release that never came', () => {
    $('record').click();
    key('keydown', 'Space');
    // Focus left before the key was let go.
    expect(key('keydown', 'Space')).toBe(false);
    expect(key('keyup', 'Space')).toBe(false);
  });
});
