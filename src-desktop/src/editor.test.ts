// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { Shortcut } from './api';
import { loadPage } from './dom';
import { createShortcutEditor } from './editor';

const list = (...names: string[]): Shortcut[] =>
  names.map((label, i) => ({ id: i + 1, label, modifiers: [], key: 'KeyA' }));

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

let shortcuts: Shortcut[];
/** What the PC was told: whether the pause hotkey is to be let go of. */
let held: boolean[];
let editor: ReturnType<typeof createShortcutEditor>;

function start(initial: Shortcut[]) {
  shortcuts = initial;
  editor.show(shortcuts, 'windows');
}

beforeEach(() => {
  loadPage();
  held = [];
  editor = createShortcutEditor({
    recording: (on) => held.push(on),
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

/** The PC must let go of the pause hotkey exactly while a key is being read. */
describe('the pause hotkey while recording', () => {
  const key = (type: 'keydown' | 'keyup', code: string, init: KeyboardEventInit = {}) => {
    const event = new KeyboardEvent(type, { code, bubbles: true, cancelable: true, ...init });
    $('record').dispatchEvent(event);
  };
  const dialog = () => $<HTMLDialogElement>('editor');

  beforeEach(() => {
    start(list());
    $('add').click();
  });

  it('is left alone until recording starts', () => {
    dialog().close();
    expect(held).toEqual([]);
  });

  it('is taken back once the recorded key has been let go', () => {
    $('record').click();
    expect(held).toEqual([true]);
    key('keydown', 'ControlLeft', { ctrlKey: true });
    key('keydown', 'AltLeft', { ctrlKey: true, altKey: true });
    key('keydown', 'KeyP', { ctrlKey: true, altKey: true });
    expect($('record').textContent).toBe('Ctrl + Alt + P');
    // Taken back now, a repeat of the key still held would pause.
    key('keydown', 'KeyP', { ctrlKey: true, altKey: true, repeat: true });
    key('keyup', 'ControlLeft');
    expect(held).toEqual([true]);
    key('keyup', 'KeyP');
    expect(held).toEqual([true, false]);
  });

  it('is kept let go while a modifier is let go and pressed again', () => {
    $('record').click();
    key('keydown', 'ControlLeft', { ctrlKey: true });
    key('keyup', 'ControlLeft');
    expect(held).toEqual([true]);
  });

  it('is taken back when the release of the recorded key never comes', () => {
    $('record').click();
    key('keydown', 'KeyL', { ctrlKey: true });
    $('record').dispatchEvent(new FocusEvent('blur'));
    expect(held).toEqual([true, false]);
  });

  it('is taken back when recording is given up', () => {
    for (const giveUp of [
      () => key('keydown', 'Escape'),
      () => $('record').click(),
      () => $('record').dispatchEvent(new FocusEvent('blur')),
      () => {
        const preset = $<HTMLSelectElement>('preset');
        preset.value = '0';
        preset.dispatchEvent(new Event('change'));
      },
      () => dialog().close(),
      () => dialog().close('save'),
    ]) {
      held = [];
      if (!dialog().open) $('add').click();
      $('record').click();
      giveUp();
      expect(held, String(giveUp)).toEqual([true, false]);
    }
  });

  it('is taken back when the dialog closes before the key is let go', () => {
    $('record').click();
    key('keydown', 'KeyL', { ctrlKey: true });
    dialog().close('save');
    expect(held).toEqual([true, false]);
  });

  it('is let go again for the next recording', () => {
    $('record').click();
    key('keydown', 'KeyL', { ctrlKey: true });
    key('keyup', 'KeyL');
    $('record').click();
    expect(held).toEqual([true, false, true]);
  });

  it('is kept let go when recording starts again before the last key is let go', () => {
    $('record').click();
    key('keydown', 'KeyL', { ctrlKey: true });
    $('record').click();
    key('keyup', 'KeyL');
    expect(held).toEqual([true]);
  });
});
