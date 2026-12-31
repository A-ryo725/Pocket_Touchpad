import type { Modifier, Os, Shortcut } from './api';

export type Combo = Pick<Shortcut, 'modifiers' | 'key'>;
type Pressed = Pick<KeyboardEvent, 'code' | 'ctrlKey' | 'shiftKey' | 'altKey' | 'metaKey'>;

export const MAX_SHORTCUTS = 24;
export const MAX_LABEL = 20;

const range = (from: number, to: number) =>
  Array.from({ length: to - from + 1 }, (_, i) => from + i);
const letters = range(65, 90).map((code) => String.fromCharCode(code));

/** Keys the PC side can inject (`Key` in `input/keys.rs`), with their names. */
const KEY_NAMES = new Map<string, string>([
  ...letters.map((c) => [`Key${c}`, c] as const),
  ...range(0, 9).map((n) => [`Digit${n}`, `${n}`] as const),
  ...range(1, 24).map((n) => [`F${n}`, `F${n}`] as const),
  ['ArrowUp', '↑'],
  ['ArrowDown', '↓'],
  ['ArrowLeft', '←'],
  ['ArrowRight', '→'],
  ['Home', 'Home'],
  ['End', 'End'],
  ['PageUp', 'Page Up'],
  ['PageDown', 'Page Down'],
  ['Insert', 'Insert'],
  ['Delete', 'Delete'],
  ['Backspace', 'Backspace'],
  ['Tab', 'Tab'],
  ['Enter', 'Enter'],
  ['Escape', 'Esc'],
  ['Space', 'Space'],
  ['Minus', '-'],
  ['Equal', '='],
  ['Comma', ','],
  ['Period', '.'],
  ['Slash', '/'],
  ['Semicolon', ';'],
  ['BracketLeft', '['],
  ['BracketRight', ']'],
  ['AudioVolumeUp', '音量を上げる'],
  ['AudioVolumeDown', '音量を下げる'],
  ['AudioVolumeMute', 'ミュート'],
  ['MediaPlayPause', '再生 / 停止'],
  ['MediaTrackNext', '次の曲'],
  ['MediaTrackPrevious', '前の曲'],
  ['BrowserBack', 'ブラウザーで戻る'],
  ['BrowserForward', 'ブラウザーで進む'],
]);

const MODIFIER_NAMES: Record<Os, Record<Modifier, string>> = {
  windows: { primary: 'Ctrl', ctrl: 'Ctrl', alt: 'Alt', shift: 'Shift', meta: 'Win' },
  macos: { primary: 'Cmd', ctrl: 'Control', alt: 'Option', shift: 'Shift', meta: 'Cmd' },
};

/** The modifiers that will do by themselves. Not Win: let go, it opens the Start menu. */
const ALONE = new Map<string, Modifier>([
  ['ControlLeft', 'ctrl'],
  ['ShiftLeft', 'shift'],
  ['AltLeft', 'alt'],
]);

/** Modifiers held together, in press order: the last is the key. Null if they will not do. */
export function modifierCombo(codes: string[]): Combo | null {
  const keys = [...new Set(codes.map((code) => code.replace(/Right$/, 'Left')))];
  const key = keys.pop();
  const modifiers = keys.map((code) => ALONE.get(code));
  if (!key || !ALONE.has(key) || modifiers.includes(undefined)) return null;
  return { modifiers: modifiers as Modifier[], key };
}

export function heldModifiers(event: Pressed): Modifier[] {
  const held: [boolean, Modifier][] = [
    [event.metaKey, 'meta'],
    [event.ctrlKey, 'ctrl'],
    [event.altKey, 'alt'],
    [event.shiftKey, 'shift'],
  ];
  return held.filter(([down]) => down).map(([, modifier]) => modifier);
}

/** Null for a modifier on its own, or a key that cannot be sent. */
export function fromKeyboardEvent(event: Pressed): Combo | null {
  if (!KEY_NAMES.has(event.code)) return null;
  return { modifiers: heldModifiers(event), key: event.code };
}

/** The name on each key of the combination. */
export function keyNames(combo: Combo, os: Os): string[] {
  const alone = ALONE.get(combo.key);
  return [
    ...combo.modifiers.map((m) => MODIFIER_NAMES[os][m]),
    alone ? MODIFIER_NAMES[os][alone] : (KEY_NAMES.get(combo.key) ?? combo.key),
  ];
}

export function format(combo: Combo, os: Os): string {
  return keyNames(combo, os).join(' + ');
}

/** A name for a shortcut the user did not name. */
export function autoLabel(combo: Combo, os: Os): string {
  const full = format(combo, os);
  return full.length <= MAX_LABEL ? full : format({ modifiers: [], key: combo.key }, os);
}

export function move(list: Shortcut[], index: number, direction: -1 | 1): Shortcut[] {
  const next = [...list];
  const other = index + direction;
  if (index >= 0 && index < list.length && other >= 0 && other < list.length) {
    [next[index], next[other]] = [list[other], list[index]];
  }
  return next;
}

export function nextId(list: Shortcut[]): number {
  const used = new Set(list.map((s) => s.id));
  let id = Math.max(0, ...used) + 1;
  if (id > 0xffff) for (id = 1; used.has(id); id++);
  return id;
}

/**
 * Combinations the OS takes before the window can see them, after the keys
 * most often held if modifiers alone will do.
 */
export function presets(os: Os, modifiersAlone = false): (Combo & { label: string })[] {
  const preset = (label: string, key: string, ...modifiers: Modifier[]) => ({
    label,
    modifiers,
    key,
  });
  const system =
    os === 'macos'
      ? [preset('アプリ切替', 'Tab', 'primary'), preset('Spotlight', 'Space', 'primary')]
      : [
          preset('デスクトップ', 'KeyD', 'meta'),
          preset('アプリ切替', 'Tab', 'alt'),
          preset('タスクビュー', 'Tab', 'meta'),
          preset('エクスプローラー', 'KeyE', 'meta'),
          preset('画面の切り取り', 'KeyS', 'meta', 'shift'),
          preset('ウィンドウを閉じる', 'F4', 'alt'),
        ];
  const held = modifiersAlone ? ['Space', 'ShiftLeft', 'ControlLeft', 'AltLeft'] : [];
  return [
    ...held.map((key) => preset(format({ modifiers: [], key }, os), key)),
    ...system,
    preset('Esc', 'Escape'),
    preset('音量＋', 'AudioVolumeUp'),
    preset('音量−', 'AudioVolumeDown'),
    preset('ミュート', 'AudioVolumeMute'),
    preset('再生/停止', 'MediaPlayPause'),
    preset('次の曲', 'MediaTrackNext'),
    preset('前の曲', 'MediaTrackPrevious'),
  ];
}
