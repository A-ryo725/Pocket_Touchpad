// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { AppState, Hotkey } from './api';
import { loadPage } from './dom';
import { createShortcutEditor } from './editor';
import { createHotkeySettings, hotkeyWarning } from './hotkey';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const standard: Hotkey = { enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyO' };

let sent: Hotkey[];
let held: boolean[];
let editor: ReturnType<typeof createShortcutEditor>;
let view: ReturnType<typeof createHotkeySettings>;

type Registered = AppState['hotkey'];

function state(
  openHotkey: Hotkey = standard,
  hotkey: Registered = { active: openHotkey.enabled, refused: null },
) {
  return { os: 'windows', settings: { openHotkey }, hotkey } as AppState;
}

beforeEach(() => {
  loadPage();
  sent = [];
  held = [];
  editor = createShortcutEditor({ change() {}, reset() {}, recording: (on) => held.push(on) });
  view = createHotkeySettings({ set: (hotkey) => sent.push(hotkey), record: editor.record });
  view.show(state());
});

const key = () => $<HTMLButtonElement>('open-hotkey-key');
const enabled = () => $<HTMLInputElement>('open-hotkey-enabled');
const note = () => $('open-hotkey-state').textContent;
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

it('is the only global hotkey of the window', () => {
  expect(document.getElementById('hotkey-key')).toBeNull();
  expect(document.getElementById('hotkey-enabled')).toBeNull();
  expect(document.getElementById('panel-home')!.textContent).not.toContain('一時停止');
});

describe('the app shortcut row', () => {
  it('shows the combination and whether it is on', () => {
    expect(key().textContent).toBe('Ctrl + Alt + O');
    expect(key().getAttribute('aria-label')).toBe(
      'アプリショートカットを変更（現在は Ctrl + Alt + O）',
    );
    expect(enabled().getAttribute('aria-label')).toBe('アプリショートカットを使う');
    expect(key().closest('.card')!.querySelector('.text')!.textContent).toBe(
      'アプリショートカット',
    );
    expect(enabled().checked).toBe(true);
    view.show(state({ ...standard, enabled: false }));
    expect(enabled().checked).toBe(false);
  });

  it('says nothing under its name while it works or is off', () => {
    // The switch says whether it is on.
    expect(note()).toBe('');
    view.show(state({ ...standard, enabled: false }));
    expect(note()).toBe('');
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
    expect($('editor-title').textContent).toBe('アプリショートカット');
    expect($('editor-label-field').hidden).toBe(true);
    expect($('preset-field').hidden).toBe(true);
    press('KeyL', 'ctrlKey', 'shiftKey');
    confirm();
    expect(sent).toEqual([{ enabled: true, modifiers: ['ctrl', 'shift'], key: 'KeyL' }]);
  });

  it('has the PC let go of the hotkey while the current one is recorded', () => {
    record();
    expect(held).toEqual([true]);
    press('KeyO', 'ctrlKey', 'altKey');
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

  it('takes the keys that once paused', () => {
    record();
    press('KeyP', 'ctrlKey', 'altKey');
    expect($('record-hint').textContent).toBe('');
    confirm();
    expect(sent).toEqual([{ enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyP' }]);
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
    expect(hotkeyWarning(state(standard, { active: true, refused }))).toBe(
      'アプリショートカットの Ctrl + L は登録できませんでした。ほかのアプリが使っている可能性があります。これまでのキーを使います。',
    );
  });

  it('is told with what to do when none is in use', () => {
    const taken = state(standard, { active: false, refused: standard });
    expect(hotkeyWarning(taken)).toBe(
      'アプリショートカットの Ctrl + Alt + O は登録できませんでした。ほかのアプリが使っている可能性があります。別のキーを選んでください。',
    );
    view.show(taken);
    expect(key().textContent).toBe('Ctrl + Alt + O');
    expect(note()).toBe('登録できません');
  });

  it('is not told when all is well', () => {
    expect(hotkeyWarning(state())).toBeNull();
  });
});
