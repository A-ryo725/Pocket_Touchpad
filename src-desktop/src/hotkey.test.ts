// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { AppState, PauseHotkey } from './api';
import { loadPage } from './dom';
import { createShortcutEditor } from './editor';
import { createHotkeySettings, hotkeyWarning } from './hotkey';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const standard: PauseHotkey = { enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyP' };

let sent: PauseHotkey[];
let held: boolean[];
let editor: ReturnType<typeof createShortcutEditor>;
let view: ReturnType<typeof createHotkeySettings>;

function state(
  pauseHotkey: PauseHotkey = standard,
  hotkey: AppState['hotkey'] = { active: pauseHotkey.enabled, refused: null },
) {
  return { os: 'windows', settings: { pauseHotkey }, hotkey } as AppState;
}

beforeEach(() => {
  loadPage();
  sent = [];
  held = [];
  editor = createShortcutEditor({ change() {}, reset() {}, recording: (on) => held.push(on) });
  view = createHotkeySettings({ set: (hotkey) => sent.push(hotkey), record: editor.record });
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
    const text = hotkeyWarning(state(standard, { active: true, refused }));
    expect(text).toBe(
      'Ctrl + L は登録できませんでした。ほかのアプリが使っている可能性があります。これまでのキーを使います。',
    );
  });

  it('is told with what to do when none is in use', () => {
    const text = hotkeyWarning(state(standard, { active: false, refused }));
    expect(text).toContain('別のキーを選んでください');
    view.show(state(standard, { active: false, refused: standard }));
    expect(key().textContent).toBe('Ctrl + Alt + P');
    expect($('hotkey-state').textContent).toContain('登録できません');
  });

  it('is not told when all is well', () => {
    expect(hotkeyWarning(state())).toBeNull();
  });
});
