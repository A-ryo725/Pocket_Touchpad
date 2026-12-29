// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { AppState, Hotkey, Role } from './api';
import { loadPage } from './dom';
import { createShortcutEditor } from './editor';
import { createHotkeySettings, hotkeyWarning } from './hotkey';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const standard: Hotkey = { enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyP' };
const opener: Hotkey = { enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyO' };

let sent: Hotkey[];
let roles: Role[];
let held: boolean[];
let editor: ReturnType<typeof createShortcutEditor>;
let view: ReturnType<typeof createHotkeySettings>;

type Registered = AppState['hotkeys']['pause'];
const registered = (hotkey: Hotkey): Registered => ({
  active: hotkey.enabled,
  refused: null,
  clash: false,
});

function state(
  pauseHotkey: Hotkey = standard,
  pause: Registered = registered(pauseHotkey),
  openHotkey: Hotkey = opener,
  open: Registered = registered(openHotkey),
) {
  return { os: 'windows', settings: { pauseHotkey, openHotkey }, hotkeys: { pause, open } } as AppState;
}

beforeEach(() => {
  loadPage();
  sent = [];
  roles = [];
  held = [];
  editor = createShortcutEditor({ change() {}, reset() {}, recording: (on) => held.push(on) });
  view = createHotkeySettings({
    set: (role, hotkey) => {
      roles.push(role);
      sent.push(hotkey);
    },
    record: editor.record,
  });
  view.show(state());
});

const key = () => $<HTMLButtonElement>('hotkey-key');
const enabled = () => $<HTMLInputElement>('hotkey-enabled');
const save = () => $<HTMLButtonElement>('save');

function press(code: string, ...held: ('ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey')[]) {
  const event = new KeyboardEvent('keydown', {
    code,
    bubbles: true,
    cancelable: true,
    ...Object.fromEntries(held.map((name) => [name, true])),
  });
  $('record').dispatchEvent(event);
}

/** The dialog's own way of closing with 保存. */
const confirm = () => $<HTMLDialogElement>('editor').close('save');

function record() {
  key().click();
  $('record').click();
}

describe('the hotkey row', () => {
  it('shows the combination and whether it is on', () => {
    expect(key().textContent).toBe('Ctrl + Alt + P');
    expect(key().getAttribute('aria-label')).toContain('Ctrl + Alt + P');
    expect(enabled().checked).toBe(true);
    view.show(state({ ...standard, enabled: false }));
    expect(enabled().checked).toBe(false);
    expect($('hotkey-state').textContent).toContain('オフ');
  });

  it('turns off and on', () => {
    enabled().click();
    expect(sent).toEqual([{ ...standard, enabled: false }]);
    view.show(state({ ...standard, enabled: false }));
    enabled().click();
    expect(sent.at(-1)).toEqual(standard);
  });

  it('takes a new combination from the recorder, without name or presets', () => {
    record();
    expect($('editor-title').textContent).toBe('一時停止のホットキー');
    expect($('editor-label-field').hidden).toBe(true);
    expect($('preset-field').hidden).toBe(true);
    press('KeyL', 'ctrlKey', 'shiftKey');
    confirm();
    expect(sent).toEqual([{ enabled: true, modifiers: ['ctrl', 'shift'], key: 'KeyL' }]);
  });

  it('has the PC let go of the hotkey while the current one is recorded', () => {
    record();
    expect(held).toEqual([true]);
    press('KeyP', 'ctrlKey', 'altKey');
    confirm();
    expect(held).toEqual([true, false]);
    expect(sent).toEqual([standard]);
  });

  it('keeps it let go while a refused key is followed by another', () => {
    record();
    press('KeyA');
    $('record').dispatchEvent(new KeyboardEvent('keyup', { code: 'KeyA', bubbles: true }));
    expect(held).toEqual([true]);
  });

  it('refuses a key without a modifier, and takes a function key alone', () => {
    record();
    press('KeyA');
    expect($('record-hint').textContent).toContain('一緒に押してください');
    expect($('record').textContent).toContain('キーを押してください');
    press('MediaPlayPause');
    expect($('record-hint').textContent).toContain('一緒に押してください');
    press('F9');
    expect($('record-hint').textContent).toBe('');
    expect(save().disabled).toBe(false);
    confirm();
    expect(sent).toEqual([{ enabled: true, modifiers: [], key: 'F9' }]);
  });

  it('leaves the dialog as it was for a shortcut', () => {
    record();
    $<HTMLDialogElement>('editor').close();
    $('add').click();
    expect($('editor-label-field').hidden).toBe(false);
    expect($('preset-field').hidden).toBe(false);
    $('record').click();
    press('KeyA');
    expect($('record').textContent).toBe('A');
    expect(sent).toEqual([]);
  });
});

describe('a refused hotkey', () => {
  const refused = { modifiers: ['ctrl' as const], key: 'KeyL' };

  it('is told with the one that is still in use', () => {
    const text = hotkeyWarning(state(standard, { active: true, refused, clash: false }));
    expect(text).toBe(
      'Ctrl + L は登録できませんでした。ほかのアプリが使っている可能性があります。これまでのキーを使います。',
    );
  });

  it('is told with what to do when none is in use', () => {
    const text = hotkeyWarning(state(standard, { active: false, refused, clash: false }));
    expect(text).toContain('別のキーを選んでください');
    view.show(state(standard, { active: false, refused: standard, clash: false }));
    expect(key().textContent).toBe('Ctrl + Alt + P');
    expect($('hotkey-state').textContent).toContain('登録できません');
  });

  it('is not told when all is well', () => {
    expect(hotkeyWarning(state())).toBeNull();
  });
});

const openKey = () => $<HTMLButtonElement>('open-hotkey-key');
const openEnabled = () => $<HTMLInputElement>('open-hotkey-enabled');

describe('the hotkey that opens the window', () => {
  it('has its own row, switch and recording', () => {
    expect(openKey().textContent).toBe('Ctrl + Alt + O');
    expect(openKey().getAttribute('aria-label')).toBe(
      'アプリショートカットを変更（現在は Ctrl + Alt + O）',
    );
    expect(openEnabled().getAttribute('aria-label')).toBe('アプリショートカットを使う');
    expect(openKey().closest('.card')!.querySelector('.text')!.textContent).toBe(
      'アプリショートカット',
    );
    expect(openEnabled().checked).toBe(true);
    openEnabled().click();
    expect(roles).toEqual(['open']);
    expect(sent).toEqual([{ ...opener, enabled: false }]);

    openKey().click();
    expect($('editor-title').textContent).toBe('アプリショートカット');
    $('record').click();
    press('KeyL', 'ctrlKey');
    confirm();
    expect(roles.at(-1)).toBe('open');
    expect(sent.at(-1)).toEqual({ enabled: true, modifiers: ['ctrl'], key: 'KeyL' });
  });

  it('says while recording that the other hotkey has those keys', () => {
    openKey().click();
    $('record').click();
    press('KeyP', 'ctrlKey', 'altKey');
    expect($('record-hint').textContent).toBe(
      'Ctrl + Alt + P は「一時停止」のホットキーと同じです。別のキーを押してください',
    );
    $<HTMLDialogElement>('editor').close();

    record();
    press('KeyO', 'ctrlKey', 'altKey');
    expect($('record-hint').textContent).toBe(
      'Ctrl + Alt + O はアプリショートカットと同じです。別のキーを押してください',
    );
  });

  it('says nothing under its name while it works or is off', () => {
    // The switch says whether it is on.
    expect($('open-hotkey-state').textContent).toBe('');
    view.show(state(standard, undefined, { ...opener, enabled: false }));
    expect(openEnabled().checked).toBe(false);
    expect($('open-hotkey-state').textContent).toBe('');
  });

  it('knows that the main modifier is Ctrl', () => {
    view.show(state({ ...standard, modifiers: ['primary', 'alt'] }));
    openKey().click();
    $('record').click();
    press('KeyP', 'ctrlKey', 'altKey');
    expect($('record-hint').textContent).toContain('同じです');
  });

  it('may be given the keys of a hotkey that is off', () => {
    view.show(state({ ...standard, enabled: false }));
    openKey().click();
    $('record').click();
    press('KeyP', 'ctrlKey', 'altKey');
    expect($('record-hint').textContent).toBe('');
    confirm();
    expect(sent).toEqual([{ enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyP' }]);
  });

  it('is told apart from the pause when refused', () => {
    const refused = { modifiers: ['ctrl' as const, 'alt' as const], key: 'KeyO' };
    const taken = state(standard, undefined, opener, { active: false, refused, clash: false });
    expect(hotkeyWarning(taken)).toBeNull();
    expect(hotkeyWarning(taken, 'open')).toBe(
      'アプリショートカットの Ctrl + Alt + O は登録できませんでした。ほかのアプリが使っている可能性があります。別のキーを選んでください。',
    );
    view.show(taken);
    expect($('open-hotkey-state').textContent).toBe('登録できません');
    expect($('hotkey-state').textContent).toBe('どのアプリからも使えます');
  });

  it('says plainly that the two cannot share keys', () => {
    const shared = state(standard, undefined, standard, {
      active: false,
      refused: standard,
      clash: true,
    });
    expect(hotkeyWarning(shared, 'open')).toBe(
      'アプリショートカットの Ctrl + Alt + P は、一時停止のホットキーと同じです。同じキーは使えません。別のキーを選んでください。',
    );
    view.show(shared);
    expect($('open-hotkey-state').textContent).toBe('一時停止と同じキーです');

    const kept = state(standard, { active: true, refused: opener, clash: true });
    expect(hotkeyWarning(kept)).toBe(
      'Ctrl + Alt + O は、アプリショートカットと同じです。同じキーは使えません。これまでのキーを使います。',
    );
    view.show(state(standard, { active: false, refused: opener, clash: true }));
    expect($('hotkey-state').textContent).toBe('アプリショートカットと同じキーです');
  });
});
