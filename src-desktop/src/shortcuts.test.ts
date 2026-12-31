import { describe, expect, it } from 'vitest';
import type { Shortcut } from './api';
import {
  MAX_SHORTCUTS,
  autoLabel,
  format,
  fromKeyboardEvent,
  modifierCombo,
  move,
  nextId,
  presets,
} from './shortcuts';

const press = (code: string, held: Partial<Record<'ctrl' | 'shift' | 'alt' | 'meta', true>> = {}) => ({
  code,
  ctrlKey: !!held.ctrl,
  shiftKey: !!held.shift,
  altKey: !!held.alt,
  metaKey: !!held.meta,
});

const list = (...ids: number[]): Shortcut[] =>
  ids.map((id) => ({ id, label: `${id}`, modifiers: [], key: 'KeyA' }));

const ids = (shortcuts: Shortcut[]) => shortcuts.map((s) => s.id);

describe('fromKeyboardEvent', () => {
  it('records the held modifiers and the physical key', () => {
    expect(fromKeyboardEvent(press('KeyT', { ctrl: true, shift: true }))).toEqual({
      modifiers: ['ctrl', 'shift'],
      key: 'KeyT',
    });
    expect(
      fromKeyboardEvent(press('ArrowLeft', { meta: true, ctrl: true, alt: true, shift: true })),
    ).toEqual({ modifiers: ['meta', 'ctrl', 'alt', 'shift'], key: 'ArrowLeft' });
  });

  it('accepts a key without modifiers', () => {
    for (const code of ['KeyA', 'Digit0', 'F24', 'Enter', 'Space', 'BracketLeft', 'MediaPlayPause']) {
      expect(fromKeyboardEvent(press(code))).toEqual({ modifiers: [], key: code });
    }
  });

  it('waits while only modifiers are held', () => {
    for (const code of ['ControlLeft', 'ControlRight', 'ShiftLeft', 'AltRight', 'MetaLeft']) {
      expect(fromKeyboardEvent(press(code, { ctrl: true }))).toBeNull();
    }
  });

  it('rejects keys the PC side does not know', () => {
    for (const code of ['', 'F25', 'Backquote', 'NumpadAdd', 'IntlYen', 'CapsLock', 'toString']) {
      expect(fromKeyboardEvent(press(code, { ctrl: true }))).toBeNull();
    }
  });
});

describe('modifierCombo', () => {
  it('takes the last pressed as the key and the rest as modifiers', () => {
    expect(modifierCombo(['ShiftLeft'])).toEqual({ modifiers: [], key: 'ShiftLeft' });
    expect(modifierCombo(['ControlLeft', 'AltLeft', 'ShiftLeft'])).toEqual({
      modifiers: ['ctrl', 'alt'],
      key: 'ShiftLeft',
    });
  });

  it('counts the right-hand keys as the left-hand ones', () => {
    expect(modifierCombo(['ControlRight', 'ShiftLeft'])).toEqual({
      modifiers: ['ctrl'],
      key: 'ShiftLeft',
    });
    expect(modifierCombo(['AltRight'])).toEqual({ modifiers: [], key: 'AltLeft' });
    expect(modifierCombo(['ShiftLeft', 'ShiftRight'])).toEqual({ modifiers: [], key: 'ShiftLeft' });
  });

  it('refuses the Win key, other keys and nothing at all', () => {
    for (const codes of [[], ['MetaLeft'], ['MetaRight'], ['MetaLeft', 'ShiftLeft'], ['KeyA']]) {
      expect(modifierCombo(codes), codes.join()).toBeNull();
    }
  });
});

describe('format', () => {
  it('writes the keys the way Windows names them', () => {
    const windows = (modifiers: Shortcut['modifiers'], key: string) =>
      format({ modifiers, key }, 'windows');
    expect(windows(['ctrl', 'shift'], 'KeyT')).toBe('Ctrl + Shift + T');
    expect(windows(['primary'], 'KeyC')).toBe('Ctrl + C');
    expect(windows(['meta'], 'KeyD')).toBe('Win + D');
    expect(windows(['alt'], 'ArrowLeft')).toBe('Alt + ←');
    expect(windows([], 'Digit7')).toBe('7');
    expect(windows([], 'AudioVolumeUp')).toBe('音量を上げる');
    expect(windows([], 'F11')).toBe('F11');
  });

  it('names a modifier that is the key itself', () => {
    const alone = (key: string, os: 'windows' | 'macos') => format({ modifiers: [], key }, os);
    expect(alone('ShiftLeft', 'windows')).toBe('Shift');
    expect(alone('ControlLeft', 'windows')).toBe('Ctrl');
    expect(alone('AltLeft', 'windows')).toBe('Alt');
    expect(alone('AltLeft', 'macos')).toBe('Option');
  });

  it('uses the Mac names on a Mac', () => {
    expect(format({ modifiers: ['primary', 'alt'], key: 'Tab' }, 'macos')).toBe(
      'Cmd + Option + Tab',
    );
  });
});

describe('autoLabel', () => {
  it('writes the keys out while they fit', () => {
    expect(autoLabel({ modifiers: ['ctrl', 'shift'], key: 'KeyT' }, 'windows')).toBe(
      'Ctrl + Shift + T',
    );
  });

  it('names only the key when the whole combination is too long', () => {
    const combo = { modifiers: ['meta', 'ctrl', 'alt', 'shift'] as const, key: 'PageDown' };
    expect(autoLabel({ ...combo, modifiers: [...combo.modifiers] }, 'windows')).toBe('Page Down');
  });
});

describe('move', () => {
  it('swaps with the neighbour without changing the original', () => {
    const before = list(1, 2, 3);
    expect(ids(move(before, 1, -1))).toEqual([2, 1, 3]);
    expect(ids(move(before, 1, 1))).toEqual([1, 3, 2]);
    expect(ids(before)).toEqual([1, 2, 3]);
  });

  it('stays put at either end or outside the list', () => {
    for (const [index, direction] of [
      [0, -1],
      [2, 1],
      [-1, 1],
      [5, -1],
    ] as const) {
      expect(ids(move(list(1, 2, 3), index, direction))).toEqual([1, 2, 3]);
    }
  });
});

describe('nextId', () => {
  it('is one past the highest id', () => {
    expect(nextId([])).toBe(1);
    expect(nextId(list(3, 1))).toBe(4);
  });

  it('fills a gap when the highest id is taken', () => {
    expect(nextId(list(1, 65535))).toBe(2);
  });
});

describe('presets', () => {
  const combos = (os: 'windows' | 'macos') => presets(os).map((p) => format(p, os));

  it('offers what recording cannot capture', () => {
    expect(combos('windows')).toEqual(
      expect.arrayContaining(['Win + D', 'Alt + Tab', 'Esc', '再生 / 停止', 'ミュート']),
    );
    expect(combos('macos')).toEqual(expect.arrayContaining(['Cmd + Tab', '再生 / 停止']));
  });

  it('adds the keys that are held, when modifiers alone will do', () => {
    const labelled = presets('windows', true).slice(0, 4);
    expect(labelled.map((p) => format(p, 'windows'))).toEqual(['Space', 'Shift', 'Ctrl', 'Alt']);
    expect(labelled.map((p) => p.label)).toEqual(['Space', 'Shift', 'Ctrl', 'Alt']);
    expect(presets('windows', true).slice(4)).toEqual(presets('windows'));
    expect(combos('windows')[0]).toBe('Win + D');
    expect(combos('windows')).not.toContain('Shift');
  });

  it('fits the labels the PC side keeps', () => {
    for (const preset of [...presets('windows'), ...presets('macos')]) {
      expect(preset.label.length).toBeGreaterThan(0);
      expect(preset.label.length).toBeLessThanOrEqual(20);
    }
    expect(MAX_SHORTCUTS).toBe(24);
  });
});
