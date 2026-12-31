// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as api from './api';
import type { Shortcut, TextButton } from './api';
import { chooseFile, loadPage, standInForDrawing } from './dom';
import { createShortcutEditor, type Named, type RecordOptions } from './editor';

vi.mock('./api', () => ({ addImage: vi.fn(), getImage: vi.fn() }));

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

/** What a button of the deck asks of the dialog. */
describe('the dialog for the deck', () => {
  const key = (type: 'keydown' | 'keyup', code: string, repeat = false) => {
    const event = new KeyboardEvent(type, { code, repeat, bubbles: true, cancelable: true });
    $('record').dispatchEvent(event);
    return event.defaultPrevented;
  };
  const down = (...codes: string[]) => codes.forEach((code) => key('keydown', code));
  const up = (...codes: string[]) => codes.forEach((code) => key('keyup', code));
  const dialog = () => $<HTMLDialogElement>('editor');
  const recorded = () => $('record').textContent;
  const waiting = 'キーを押してください（Escで中止）';

  let save: ReturnType<typeof vi.fn<(saved: Named) => void>>;

  function open(options?: RecordOptions, initial: Named | null = null) {
    if (dialog().open) dialog().close();
    held = [];
    editor.record('ボタン', initial, save, options);
  }

  function record(options: RecordOptions = { modifiersAlone: true }) {
    open(options);
    $('record').click();
  }

  beforeEach(() => {
    start(list());
    save = vi.fn<(saved: Named) => void>();
  });

  describe('modifiers by themselves', () => {
    it('records one when it is let go', () => {
      record();
      down('ShiftLeft');
      expect(recorded()).toBe(waiting);
      // Or the WebView would open its menu on Alt.
      expect(key('keyup', 'ShiftLeft')).toBe(true);
      expect(recorded()).toBe('Shift');
      expect(held).toEqual([true, false]);
      dialog().close('save');
      expect(save).toHaveBeenCalledWith({ label: 'Shift', modifiers: [], key: 'ShiftLeft' });
    });

    it('records those held together once all are let go', () => {
      record();
      down('ControlRight', 'ShiftLeft');
      key('keydown', 'ShiftLeft', true);
      up('ControlRight');
      expect(recorded()).toBe(waiting);
      up('ShiftLeft');
      expect(recorded()).toBe('Ctrl + Shift');
    });

    it('leaves out one let go before the next was pressed', () => {
      record();
      down('ControlLeft', 'ShiftLeft');
      up('ShiftLeft');
      down('AltLeft');
      up('AltLeft', 'ControlLeft');
      expect(recorded()).toBe('Ctrl + Alt');
    });

    it('takes AltGr as the two keys Windows sends', () => {
      record();
      down('ControlLeft', 'AltRight');
      up('ControlLeft', 'AltRight');
      expect(recorded()).toBe('Ctrl + Alt');
    });

    it('still records a key pressed with them', () => {
      record();
      down('ShiftLeft');
      $('record').dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyA', shiftKey: true }));
      expect(recorded()).toBe('Shift + A');
      up('ShiftLeft', 'KeyA');
      expect(recorded()).toBe('Shift + A');
      expect(held).toEqual([true, false]);
    });

    it('records none once another key has joined them', () => {
      record();
      down('ShiftLeft', 'Backquote');
      up('Backquote', 'ShiftLeft');
      expect(recorded()).toBe(waiting);
      // The next ones start afresh.
      down('ControlLeft');
      up('ControlLeft');
      expect(recorded()).toBe('Ctrl');
    });

    it('never records the Win key', () => {
      record();
      for (const codes of [['MetaLeft'], ['ShiftLeft', 'MetaRight']]) {
        down(...codes);
        up(...codes);
        expect(recorded(), codes.join()).toBe(waiting);
      }
      expect(held).toEqual([true]);
    });

    it('ignores the release of one pressed before recording', () => {
      record();
      up('ShiftLeft');
      expect(recorded()).toBe(waiting);
    });

    it('asks whether it will do, as for any combination', () => {
      record({ modifiersAlone: true, reject: () => 'だめです' });
      down('ShiftLeft');
      up('ShiftLeft');
      expect(recorded()).toBe(waiting);
      expect($('record-hint').textContent).toBe('だめです');
    });

    it('forgets those half pressed when the window loses the focus', () => {
      record();
      down('ShiftLeft');
      $('record').dispatchEvent(new FocusEvent('blur'));
      up('ShiftLeft');
      expect(recorded()).toBe('クリックしてキーを押す');
      expect(held).toEqual([true, false]);
      // Nor do they join the next recording.
      $('record').click();
      down('AltLeft');
      up('AltLeft');
      expect(recorded()).toBe('Alt');
    });

    it('records none after the dialog has closed', () => {
      record();
      down('ShiftLeft');
      dialog().close();
      up('ShiftLeft');
      expect(held).toEqual([true, false]);
      expect(recorded()).not.toBe('Shift');
      open({ modifiersAlone: true });
      expect(recorded()).toBe('クリックしてキーを押す');
    });

    it('says that letting go decides, while they would do', () => {
      const hint = () => $('record-hint').textContent;
      const released = '離すと決まります。続けて別のキーも押せます';
      record();
      down('ShiftLeft');
      expect(hint()).toBe(released);
      down('ControlRight');
      expect(hint()).toBe(released);
      // The Win key would not.
      down('MetaLeft');
      expect(hint()).toBe('続けて、もう1つのキーを押してください');
      up('ShiftLeft', 'ControlRight', 'MetaLeft');
      // Nor do those held with a key that cannot be sent.
      down('ShiftLeft', 'Backquote', 'ControlLeft');
      expect(hint()).toBe('続けて、もう1つのキーを押してください');
    });

    it('is not offered to the other callers', () => {
      for (const options of [undefined, { modifiersAlone: false }, { keysOnly: true }]) {
        open(options);
        $('record').click();
        down('ShiftLeft');
        up('ShiftLeft');
        expect(recorded()).toBe(waiting);
        expect($('record-hint').textContent).toBe('続けて、もう1つのキーを押してください');
      }
    });

    it('offers them in the list only when they will do', () => {
      const preset = $<HTMLSelectElement>('preset');
      const offered = () => [...preset.options].map((o) => o.text);
      open({ modifiersAlone: true });
      expect(offered().slice(1, 5)).toEqual(['Space', 'Shift', 'Ctrl', 'Alt']);
      preset.value = '1';
      preset.dispatchEvent(new Event('change'));
      expect(recorded()).toBe('Shift');
      dialog().close('save');
      expect(save).toHaveBeenCalledWith({ label: 'Shift', modifiers: [], key: 'ShiftLeft' });
      open();
      expect(offered()).not.toContain('Shift');
      expect(offered()[1]).toBe('Win + D');
    });
  });

  describe('typed or held', () => {
    const radio = (name: string) =>
      [...dialog().querySelectorAll('label')]
        .find((label) => label.textContent!.trim() === name)!
        .querySelector('input')!;
    const shown = () => !radio('1回押す').closest('[hidden]');
    const space = { label: '手のひら', modifiers: [], key: 'Space' };

    it('is asked only when the caller asks for it', () => {
      open({ asksHold: true });
      expect(shown()).toBe(true);
      open();
      expect(shown()).toBe(false);
      dialog().close('save');
      open(undefined, { ...space, hold: true });
      dialog().close('save');
      expect(save.mock.lastCall![0]).not.toHaveProperty('hold');
    });

    it('starts from what the button does now, or typed', () => {
      open({ asksHold: true }, { ...space, hold: true });
      expect(radio('押している間').checked).toBe(true);
      dialog().close('save');
      expect(save).toHaveBeenLastCalledWith({ ...space, hold: true });
      open({ asksHold: true }, space);
      expect(radio('1回押す').checked).toBe(true);
      dialog().close('save');
      expect(save).toHaveBeenLastCalledWith({ ...space, hold: false });
    });

    it('gives back what was chosen', () => {
      open({ asksHold: true }, space);
      radio('押している間').click();
      dialog().close('save');
      expect(save).toHaveBeenLastCalledWith({ ...space, hold: true });
    });

    /** As the deck asks: modifiers alone will do, and are typed or held. */
    const asked = { modifiersAlone: true, asksHold: true };
    const press = (...codes: string[]) => {
      $('record').click();
      down(...codes);
      up(...codes);
    };

    it('offers held when modifiers alone are recorded', () => {
      open(asked);
      press('ControlLeft', 'ShiftLeft');
      expect(radio('押している間').checked).toBe(true);
      dialog().close('save');
      expect(save.mock.lastCall![0]).toMatchObject({ key: 'ShiftLeft', hold: true });
    });

    it('offers held when a modifier is chosen from the list', () => {
      open(asked);
      const preset = $<HTMLSelectElement>('preset');
      preset.value = [...preset.options].find((o) => o.text === 'Alt')!.value;
      preset.dispatchEvent(new Event('change'));
      expect(radio('押している間').checked).toBe(true);
      dialog().close('save');
      const alt = { label: 'Alt', modifiers: [], key: 'AltLeft', hold: true };
      expect(save).toHaveBeenLastCalledWith(alt);
    });

    it('keeps the choice the user has made in this opening', () => {
      open(asked);
      // Already selected, which is a choice all the same.
      radio('1回押す').click();
      press('ShiftLeft');
      expect(radio('1回押す').checked).toBe(true);
      // The next opening starts over.
      open(asked);
      press('ShiftLeft');
      expect(radio('押している間').checked).toBe(true);
    });

    it('goes back to what it opened with for an ordinary combination', () => {
      for (const [initial, opened] of [
        [null, '1回押す'],
        [{ ...space, hold: false }, '1回押す'],
        [{ ...space, hold: true }, '押している間'],
      ] as const) {
        open(asked, initial);
        press('ShiftLeft');
        expect(radio('押している間').checked).toBe(true);
        press('KeyA');
        expect(radio(opened).checked, JSON.stringify(initial)).toBe(true);
      }
    });
  });

  describe('keys or a text', () => {
    const radio = (name: string) =>
      [...dialog().querySelectorAll('label')]
        .find((label) => label.textContent!.trim() === name)!
        .querySelector('input')!;
    const field = () => $<HTMLTextAreaElement>('editor-text');
    const nameField = () => $<HTMLInputElement>('editor-label');
    const saveButton = () => $<HTMLButtonElement>('save');
    const shown = (id: string) => !$(id).closest('[hidden]');
    const type = (into: HTMLInputElement | HTMLTextAreaElement, value: string) => {
      into.value = value;
      into.dispatchEvent(new Event('input', { bubbles: true }));
    };
    /** As the deck asks. */
    const asked = { takesText: true, modifiersAlone: true, asksHold: true };
    const copy = { label: 'コピー', modifiers: [], key: 'KeyC', hold: false };
    const greeting = { label: 'あいさつ', text: 'こんにちは' };

    let written: ReturnType<typeof vi.fn<(saved: Named | TextButton) => void>>;

    function openFor(initial: Named | TextButton | null = null, options: RecordOptions = asked) {
      if (dialog().open) dialog().close();
      held = [];
      editor.record('ボタン', initial, written, options);
    }

    beforeEach(() => {
      written = vi.fn<(saved: Named | TextButton) => void>();
    });

    it('offers the kind only where a text will do', () => {
      openFor();
      expect(shown('editor-kind-keys')).toBe(true);
      const group = $('editor-kind-field');
      expect(group.getAttribute('role')).toBe('radiogroup');
      expect($(group.getAttribute('aria-labelledby')!).textContent).toBe('種類');
      openFor(greeting);
      dialog().close();
      open();
      expect(shown('editor-kind-keys')).toBe(false);
      expect(shown('record')).toBe(true);
      expect(shown('editor-text')).toBe(false);
    });

    it('opens a new button as keys and a text button as a text', () => {
      openFor();
      expect(radio('キー').checked).toBe(true);
      expect(shown('editor-text')).toBe(false);
      openFor(greeting);
      expect(radio('文章').checked).toBe(true);
      expect(field().value).toBe('こんにちは');
      expect(nameField().value).toBe('あいさつ');
      expect(shown('record')).toBe(false);
      openFor(copy);
      expect(radio('キー').checked).toBe(true);
      expect(shown('record')).toBe(true);
      expect(field().value).toBe('');
    });

    it('shows a field for the text instead of all that is about keys', () => {
      openFor(copy);
      const parts = ['record', 'editor-press', 'preset'];
      radio('文章').click();
      for (const id of parts) expect(shown(id), id).toBe(false);
      expect(shown('editor-text')).toBe(true);
      expect(document.activeElement).toBe(field());
      radio('キー').click();
      for (const id of parts) expect(shown(id), id).toBe(true);
      expect(shown('editor-text')).toBe(false);
    });

    it('ends a recording and gives the pause hotkey back', () => {
      openFor();
      $('record').click();
      expect(held).toEqual([true]);
      radio('文章').click();
      expect(held).toEqual([true, false]);
      radio('キー').click();
      expect(recorded()).toBe('クリックしてキーを押す');
      // Also when the recorded key is still down.
      $('record').click();
      key('keydown', 'KeyL');
      radio('文章').click();
      expect(held).toEqual([true, false, true, false]);
    });

    it('keeps both while the dialog is open, and saves the chosen one', () => {
      openFor(copy);
      radio('文章').click();
      type(field(), 'よろしく');
      radio('キー').click();
      expect(recorded()).toBe('C');
      radio('文章').click();
      expect(field().value).toBe('よろしく');
      dialog().close('save');
      // The name of the keys is not one for the text.
      expect(written).toHaveBeenLastCalledWith({ label: 'よろしく', text: 'よろしく' });
      openFor(greeting);
      radio('キー').click();
      $('record').click();
      key('keydown', 'KeyA');
      key('keyup', 'KeyA');
      dialog().close('save');
      expect(written).toHaveBeenLastCalledWith({
        label: 'A',
        modifiers: [],
        key: 'KeyA',
        hold: false,
      });
    });

    /** By the keys, as the list shows them. */
    const fromList = (keys: string) => {
      const preset = $<HTMLSelectElement>('preset');
      preset.value = [...preset.options].find((o) => o.text === keys)!.value;
      preset.dispatchEvent(new Event('change'));
    };
    const pressKeys = (code: string) => {
      $('record').click();
      key('keydown', code);
      key('keyup', code);
    };
    /** The name of what `save` would hand over now. */
    const savedName = () => {
      dialog().close('save');
      return written.mock.lastCall![0].label;
    };

    it('drops a name not typed here when the kind changes, and brings it back', () => {
      openFor(copy);
      radio('文章').click();
      expect(nameField().value).toBe('');
      radio('キー').click();
      expect(nameField().value).toBe('コピー');
      radio('文章').click();
      type(field(), 'よろしく\nお願いします');
      expect(savedName()).toBe('よろしく');
      // The other way round.
      openFor(greeting);
      radio('キー').click();
      expect(nameField().value).toBe('');
      radio('文章').click();
      expect(nameField().value).toBe('あいさつ');
      radio('キー').click();
      pressKeys('KeyA');
      expect(savedName()).toBe('A');
    });

    it('counts a name filled in from the list as not typed', () => {
      openFor();
      fromList('Win + D');
      expect(nameField().value).toBe('デスクトップ');
      radio('文章').click();
      expect(nameField().value).toBe('');
      radio('キー').click();
      expect(nameField().value).toBe('デスクトップ');
      radio('文章').click();
      type(field(), 'こんにちは');
      expect(savedName()).toBe('こんにちは');
      // Also over what was typed and then taken out again.
      openFor(copy);
      type(nameField(), '');
      fromList('Win + D');
      radio('文章').click();
      expect(nameField().value).toBe('');
      // And for a text button turned into keys.
      openFor(greeting);
      radio('キー').click();
      fromList('Win + D');
      radio('文章').click();
      expect(nameField().value).toBe('あいさつ');
      radio('キー').click();
      expect(nameField().value).toBe('デスクトップ');
    });

    it('keeps a typed name through every change', () => {
      for (const initial of [null, copy, greeting]) {
        openFor(initial);
        type(nameField(), 'わたし');
        for (const kind of ['文章', 'キー', '文章', 'キー']) {
          radio(kind).click();
          expect(nameField().value, `${initial?.label} ${kind}`).toBe('わたし');
        }
      }
    });

    it('keeps the name of a text button whose kind is left as it was', () => {
      openFor(greeting);
      type(field(), 'こんばんは');
      expect(savedName()).toBe('あいさつ');
    });

    it('shows the name an empty one comes to as the placeholder', () => {
      openFor();
      expect(nameField().placeholder).toBe('');
      pressKeys('KeyA');
      expect(nameField().placeholder).toBe('A');
      fromList('Win + D');
      expect(nameField().placeholder).toBe('Win + D');
      radio('文章').click();
      expect(nameField().placeholder).toBe('');
      type(field(), '\n こんにちは \n二行目');
      expect(nameField().placeholder).toBe('こんにちは');
      type(field(), '𠮷'.repeat(25));
      expect(nameField().placeholder).toBe('𠮷'.repeat(20));
      radio('キー').click();
      expect(nameField().placeholder).toBe('Win + D');
      // Nothing of it is left for the next opening.
      openFor(greeting);
      expect(nameField().placeholder).toBe('こんにちは');
      openFor();
      expect(nameField().placeholder).toBe('');
    });

    it('has no placeholder where no name is asked for', () => {
      openFor(copy, { noName: true });
      expect(nameField().placeholder).toBe('');
      openFor(copy, { keysOnly: true });
      expect(nameField().placeholder).toBe('');
      openFor(copy, {});
      expect(nameField().placeholder).toBe('C');
    });

    it('leaves nothing for the next opening', () => {
      openFor(copy);
      radio('文章').click();
      type(field(), 'よろしく');
      openFor();
      expect(radio('キー').checked).toBe(true);
      expect(field().value).toBe('');
      expect(recorded()).toBe('クリックしてキーを押す');
      openFor(greeting);
      radio('キー').click();
      expect(recorded()).toBe('クリックしてキーを押す');
      expect(saveButton().disabled).toBe(true);
    });

    it('will not save a text of spaces and line ends only', () => {
      openFor(copy);
      radio('文章').click();
      expect(saveButton().disabled).toBe(true);
      type(field(), ' \n\t　\n');
      expect(saveButton().disabled).toBe(true);
      dialog().close('save');
      expect(written).not.toHaveBeenCalled();
      openFor();
      radio('文章').click();
      type(field(), 'a');
      expect(saveButton().disabled).toBe(false);
      // What the keys allow has no say here, nor the text there.
      radio('キー').click();
      expect(saveButton().disabled).toBe(true);
    });

    it('holds 1000 characters and keeps them as typed', () => {
      openFor();
      radio('文章').click();
      expect(field().maxLength).toBe(1000);
      type(field(), '\n  一行目\n\n二行目  \n');
      dialog().close('save');
      expect(written.mock.lastCall![0]).toHaveProperty('text', '\n  一行目\n\n二行目  \n');
    });

    it('takes Enter in the field as a line end, and in the name as 保存', () => {
      openFor(greeting);
      const enter = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
      field().dispatchEvent(enter);
      expect(enter.defaultPrevented).toBe(false);
      expect(dialog().open).toBe(true);
      expect(field().closest('form')).not.toBeNull();
      // Enter in a text input presses the first button that submits, unless it is disabled.
      const submits = nameField().form!.querySelector('button:not([type="button"])');
      expect(submits).toBe(saveButton());
      expect(saveButton().disabled).toBe(false);
      type(field(), ' ');
      expect(saveButton().disabled).toBe(true);
    });

    it('names a text button after its first line that says something', () => {
      for (const [text, label] of [
        ['\n \n  お世話になっております。  \n二行目', 'お世話になっております。'],
        // Characters, not the two halves some take in a JavaScript string.
        ['𠮷'.repeat(25), '𠮷'.repeat(20)],
        [`${'a'.repeat(19)} bcd`, 'a'.repeat(19)],
      ]) {
        openFor();
        radio('文章').click();
        type(field(), text!);
        type(nameField(), '  ');
        dialog().close('save');
        expect(written.mock.lastCall![0]).toEqual({ label, text });
      }
    });

    it('says what to mind, and reads it with the field', () => {
      openFor(greeting);
      const note = $(field().getAttribute('aria-describedby')!);
      expect(note.textContent).toBe(
        'コピーしてあったものは、この文章に置き換わります。パスワードは登録しないでください。',
      );
      expect(shown(note.id)).toBe(true);
      expect(field().labels![0]!.textContent!.trim()).toBe('文章');
    });
  });

  describe('空にする', () => {
    const button = () =>
      [...dialog().querySelectorAll('button')].find((b) => b.textContent === '空にする')!;

    it('empties the slot and saves nothing', () => {
      const clear = vi.fn();
      open({ clear }, { label: 'a', modifiers: [], key: 'KeyA' });
      expect(button().hidden).toBe(false);
      // Enter in the name field must still save.
      expect(button().type).toBe('button');
      button().click();
      expect(clear).toHaveBeenCalledTimes(1);
      expect(dialog().open).toBe(false);
      expect(save).not.toHaveBeenCalled();
    });

    it('gives the pause hotkey back before emptying', () => {
      // What the PC had been told by the time the slot was emptied.
      let told: boolean[] = [];
      record({ clear: () => (told = [...held]) });
      button().click();
      expect(told).toEqual([true, false]);
    });

    it('is not offered to the other callers', () => {
      const clear = vi.fn();
      open({ clear });
      open();
      expect(button().hidden).toBe(true);
    });
  });

  describe('keys for a caller with a name of its own', () => {
    const preset = () => $<HTMLSelectElement>('preset');

    it('asks for no name but still offers the list', () => {
      open({ noName: true }, { label: '', modifiers: [], key: 'ArrowRight' });
      expect($('editor-label-field').hidden).toBe(true);
      expect($('preset-field').hidden).toBe(false);
      expect(document.activeElement).toBe($('record'));
      const volume = [...preset().options].find((o) => o.text === '音量を上げる')!;
      preset().value = volume.value;
      preset().dispatchEvent(new Event('change'));
      dialog().close('save');
      expect(save.mock.lastCall![0]).toMatchObject({ modifiers: [], key: 'AudioVolumeUp' });
      open();
      expect($('editor-label-field').hidden).toBe(false);
    });
  });
});

describe('the image of a button', () => {
  const dialog = () => $<HTMLDialogElement>('editor');
  const group = () => $('editor-image-field');
  const saveButton = () => $<HTMLButtonElement>('save');
  const inField = (name: string) =>
    [...group().querySelectorAll('button')].find((b) => b.textContent === name)!;
  const preview = () => group().querySelector('img');
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
  const radio = (name: string) =>
    [...dialog().querySelectorAll('label')]
      .find((label) => label.textContent!.trim() === name)!
      .querySelector('input')!;

  let adds: ((id: string | null) => void)[];
  /** Picks a file and waits until the PC has been asked to keep it. */
  async function choose() {
    const before = adds.length;
    chooseFile(group());
    await vi.waitFor(() => expect(adds).toHaveLength(before + 1));
  }
  async function chosen(id: string) {
    await choose();
    adds.at(-1)!(id);
    await settle();
  }

  beforeEach(() => {
    standInForDrawing();
    adds = [];
    vi.mocked(api.addImage)
      .mockReset()
      .mockImplementation(
        () =>
          new Promise((resolve, reject) => adds.push((id) => (id ? resolve(id) : reject(null)))),
      );
    vi.mocked(api.getImage).mockReset().mockResolvedValue(new ArrayBuffer(4));
  });
  afterEach(() => vi.restoreAllMocks());

  const withImage = (image: string): Shortcut[] => [{ ...list('a')[0]!, image }];

  it('is asked for under the name of a shortcut, and of no other combination', () => {
    start(list('a'));
    press('aを編集');
    expect(group().hidden).toBe(false);
    expect(group().getAttribute('role')).toBe('group');
    expect($(group().getAttribute('aria-labelledby')!).textContent).toBe('画像');
    expect(group().previousElementSibling).toBe($('editor-label-field'));
    dialog().close();
    // As the hotkey, the gestures and the dial ask.
    for (const options of [undefined, { keysOnly: true }, { noName: true }]) {
      editor.record('ボタン', null, () => {}, options);
      expect(group().hidden, JSON.stringify(options)).toBe(true);
      dialog().close();
    }
  });

  it('is saved with the shortcut, and not before', async () => {
    start(list('a'));
    press('aを編集');
    await chosen('10');
    expect(preview()).not.toBeNull();
    expect(shortcuts).toEqual(list('a'));
    dialog().close('save');
    expect(shortcuts).toEqual(withImage('10'));
  });

  it('is saved with a shortcut that is new', async () => {
    start(list());
    $('add').click();
    await chosen('11');
    const preset = $<HTMLSelectElement>('preset');
    preset.value = '0';
    preset.dispatchEvent(new Event('change'));
    dialog().close('save');
    expect(shortcuts).toMatchObject([{ id: 1, image: '11' }]);
  });

  it('is left as it was by closing without saving', async () => {
    start(withImage('12'));
    press('aを編集');
    await chosen('13');
    dialog().close();
    press('aを編集');
    inField('外す').click();
    dialog().close();
    expect(shortcuts).toEqual(withImage('12'));
    press('aを編集');
    expect(inField('外す').hidden).toBe(false);
  });

  it('is left out of what is saved once taken off', () => {
    start(withImage('14'));
    press('aを編集');
    inField('外す').click();
    expect(preview()).toBeNull();
    expect(inField('外す').hidden).toBe(true);
    dialog().close('save');
    expect(shortcuts[0]).not.toHaveProperty('image');
  });

  it('holds 保存 while it is being kept, whatever else changes', async () => {
    start(list('a'));
    press('aを編集');
    await choose();
    expect(saveButton().disabled).toBe(true);
    const preset = $<HTMLSelectElement>('preset');
    preset.value = '0';
    preset.dispatchEvent(new Event('change'));
    expect(saveButton().disabled).toBe(true);
    adds[0]!('15');
    await settle();
    expect(saveButton().disabled).toBe(false);
  });

  it('keeps the one before when the new one cannot be kept, and says so', async () => {
    start(withImage('16'));
    press('aを編集');
    await choose();
    adds[0]!(null);
    await settle();
    expect(group().textContent).toContain('画像を保存できませんでした。');
    expect(saveButton().disabled).toBe(false);
    dialog().close('save');
    expect(shortcuts).toEqual(withImage('16'));
    press('aを編集');
    expect(group().textContent).not.toContain('画像を保存できませんでした。');
  });

  it('takes the later of two', async () => {
    start(list('a'));
    press('aを編集');
    await choose();
    await choose();
    adds[1]!('18');
    await settle();
    adds[0]!('17');
    await settle();
    dialog().close('save');
    expect(shortcuts).toEqual(withImage('18'));
  });

  it('that is kept after the dialog has closed goes to no other button', async () => {
    start(list('a', 'b'));
    press('aを編集');
    await choose();
    dialog().close();
    press('bを編集');
    expect(saveButton().disabled).toBe(false);
    adds[0]!('19');
    await settle();
    expect(preview()).toBeNull();
    dialog().close('save');
    expect(shortcuts).toEqual(list('a', 'b'));
  });

  it('goes with its shortcut as the list is put in another order, and shows there', async () => {
    start([...list('a', 'b').slice(0, 1), { ...list('a', 'b')[1]!, image: '1a' }]);
    const thumbs = () => [...$('shortcut-list').children].map((row) => !!row.querySelector('img'));
    expect(thumbs()).toEqual([false, true]);
    press('bを上へ');
    expect(shortcuts.map((s) => [s.label, s.image])).toEqual([
      ['b', '1a'],
      ['a', undefined],
    ]);
    expect(thumbs()).toEqual([true, false]);
    expect($('shortcut-list').children[0]!.querySelector('span')!.textContent).toBe('b');
  });

  it('stays through a change between keys and a text', async () => {
    const saved = vi.fn();
    const asked = { takesText: true, takesImage: true };
    const copy = { label: 'コピー', modifiers: [], key: 'KeyC', image: '1b' };
    editor.record<Named | TextButton>('ボタン', copy, saved, asked);
    radio('文章').click();
    const field = $<HTMLTextAreaElement>('editor-text');
    field.value = 'こんにちは';
    field.dispatchEvent(new Event('input', { bubbles: true }));
    dialog().close('save');
    const text = { label: 'こんにちは', text: 'こんにちは', image: '1b' };
    expect(saved).toHaveBeenLastCalledWith(text);
    // As the PC writes it, or its answer would draw the slot anew.
    expect(Object.keys(saved.mock.lastCall![0])).toEqual(['label', 'image', 'text']);
    editor.record<Named | TextButton>('ボタン', text, saved, asked);
    expect(inField('外す').hidden).toBe(false);
    radio('キー').click();
    expect(inField('外す').hidden).toBe(false);
    $('record').click();
    $('record').dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyA', bubbles: true }));
    dialog().close('save');
    expect(saved).toHaveBeenLastCalledWith({ label: 'A', modifiers: [], key: 'KeyA', image: '1b' });
  });

  it('leaves the next opening at its top, though a low window made it scroll', () => {
    start(list('a'));
    press('aを編集');
    const content = dialog().querySelector('.content')!;
    content.scrollTop = 80;
    dialog().close();
    press('aを編集');
    expect(content.scrollTop).toBe(0);
  });

  it('scrolls to the note under the text when 文章 is chosen, past the image', () => {
    editor.record('ボタン', null, () => {}, { takesText: true, takesImage: true });
    const content = dialog().querySelector('.content')!;
    vi.spyOn(content, 'scrollHeight', 'get').mockReturnValue(500);
    radio('文章').click();
    expect(content.scrollTop).toBe(500);
  });

  it('leaves nothing for the next opening', async () => {
    start([...list('a'), { ...list('a', 'b')[1]!, image: '1c' }]);
    press('bを編集');
    dialog().close();
    press('aを編集');
    expect(preview()).toBeNull();
    dialog().close('save');
    expect(shortcuts[0]).not.toHaveProperty('image');
  });
});

describe('joining a button with its neighbor', () => {
  const dialog = () => $<HTMLDialogElement>('editor');
  const group = () => $('editor-join-field');
  const joinRadio = (id: string) => $<HTMLInputElement>(id);
  const kindRadio = (name: string) =>
    [...dialog().querySelectorAll('label')]
      .find((label) => label.textContent!.trim() === name)!
      .querySelector('input')!;
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

  beforeEach(() => {
    standInForDrawing();
    vi.mocked(api.addImage).mockReset().mockResolvedValue('j1');
    vi.mocked(api.getImage).mockReset().mockResolvedValue(new ArrayBuffer(4));
  });
  afterEach(() => vi.restoreAllMocks());

  it('is placed between image and kind and shown only when canJoin is passed', () => {
    editor.record('ボタン', null, () => {}, {
      takesText: true,
      takesImage: true,
      canJoin: { right: true, below: false },
    });
    expect(group().hidden).toBe(false);
    expect(group().previousElementSibling).toBe($('editor-image-field'));
    expect(group().nextElementSibling).toBe($('editor-kind-field'));
    expect(joinRadio('editor-join-none').disabled).toBe(false);
    expect(joinRadio('editor-join-right').disabled).toBe(false);
    expect(joinRadio('editor-join-below').disabled).toBe(true);
    expect(joinRadio('editor-join-none').checked).toBe(true);
    dialog().close();

    for (const options of [undefined, { keysOnly: true }, { noName: true }, { takesImage: true }]) {
      editor.record('キー', { label: 'a', modifiers: [], key: 'KeyA', join: 'right' }, () => {}, options);
      expect(group().hidden, JSON.stringify(options)).toBe(true);
      dialog().close();
    }
  });

  it('preserves join across kind and image changes and saves TextButton in PC key order', async () => {
    const saved = vi.fn();
    editor.record<Named | TextButton>(
      'ボタン',
      { label: 'コピー', modifiers: [], key: 'KeyC', hold: false, join: 'right' },
      saved,
      {
        takesText: true,
        takesImage: true,
        asksHold: true,
        canJoin: { right: true, below: true },
      },
    );
    expect(joinRadio('editor-join-right').checked).toBe(true);
    joinRadio('editor-join-below').click();
    kindRadio('文章').click();
    const field = $<HTMLTextAreaElement>('editor-text');
    field.value = 'こんにちは';
    field.dispatchEvent(new Event('input', { bubbles: true }));
    chooseFile($('editor-image-field'));
    await settle();
    expect(joinRadio('editor-join-below').checked).toBe(true);
    dialog().close('save');
    expect(saved).toHaveBeenLastCalledWith({
      label: 'こんにちは',
      image: 'j1',
      join: 'below',
      text: 'こんにちは',
    });
    expect(Object.keys(saved.mock.lastCall![0])).toEqual(['label', 'image', 'join', 'text']);

    editor.record<Named | TextButton>(
      'ボタン',
      { label: 'こんにちは', image: 'j1', join: 'below', text: 'こんにちは' },
      saved,
      {
        takesText: true,
        takesImage: true,
        asksHold: true,
        canJoin: { right: true, below: true },
      },
    );
    const remove = [...$('editor-image-field').querySelectorAll('button')].find(
      (b) => b.textContent === '外す',
    )!;
    remove.click();
    kindRadio('キー').click();
    $('record').click();
    $('record').dispatchEvent(new KeyboardEvent('keydown', { code: 'KeyA', bubbles: true }));
    expect(joinRadio('editor-join-below').checked).toBe(true);
    dialog().close('save');
    expect(saved).toHaveBeenLastCalledWith({
      label: 'A',
      modifiers: [],
      key: 'KeyA',
      join: 'below',
      hold: false,
    });
  });
});

