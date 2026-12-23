import { describe, expect, it } from 'vitest';
import {
  Button,
  ButtonState,
  encodeButton,
  encodeMove,
  encodeScroll,
  encodeShortcut,
  isPing,
  parseConfig,
} from './protocol';

const bytes = (b: ArrayBuffer) => [...new Uint8Array(b)];

describe('binary frames', () => {
  it('encodes move as little endian i16 pairs', () => {
    expect(bytes(encodeMove(-1, 300))).toEqual([0x01, 0xff, 0xff, 0x2c, 0x01]);
  });

  it('keeps the i16 limits', () => {
    expect(bytes(encodeMove(-32768, 32767))).toEqual([0x01, 0x00, 0x80, 0xff, 0x7f]);
    expect(bytes(encodeScroll(32767, -32768))).toEqual([0x03, 0xff, 0x7f, 0x00, 0x80]);
  });

  it('encodes buttons and shortcuts', () => {
    expect(bytes(encodeButton(Button.Right, ButtonState.Click))).toEqual([0x02, 1, 2]);
    expect(bytes(encodeButton(Button.Middle, ButtonState.Down))).toEqual([0x02, 2, 1]);
    expect(bytes(encodeButton(Button.Back, ButtonState.Click))).toEqual([0x02, 3, 2]);
    expect(bytes(encodeButton(Button.Forward, ButtonState.Click))).toEqual([0x02, 4, 2]);
    expect(bytes(encodeShortcut(0x1234))).toEqual([0x06, 0x34, 0x12]);
    expect(bytes(encodeShortcut(65535))).toEqual([0x06, 0xff, 0xff]);
  });

  it('has fixed frame lengths', () => {
    expect(encodeMove(0, 0).byteLength).toBe(5);
    expect(encodeScroll(0, 0).byteLength).toBe(5);
    expect(encodeButton(Button.Left, ButtonState.Up).byteLength).toBe(3);
    expect(encodeShortcut(1).byteLength).toBe(3);
  });

  it('recognises only 5 byte ping frames', () => {
    expect(isPing(new Uint8Array([0x05, 1, 2, 3, 4]).buffer)).toBe(true);
    expect(isPing(new Uint8Array([0x05, 1, 2]).buffer)).toBe(false);
    expect(isPing(new Uint8Array([0x01, 1, 2, 3, 4]).buffer)).toBe(false);
    expect(isPing(new ArrayBuffer(0))).toBe(false);
  });
});

describe('parseConfig', () => {
  const config = {
    showButtons: true,
    showShortcutBar: false,
    shortcutBarPosition: 'bottom',
    orientation: 'landscape',
    tapClick: true,
    dragLock: false,
    haptics: true,
    swipeNavigation: false,
    shortcuts: [{ id: 3, label: 'コピー' }],
  };
  const frame = (patch: object = {}) => JSON.stringify({ type: 'config', ...config, ...patch });

  it('reads a config frame without its type', () => {
    expect(parseConfig(frame())).toEqual(config);
  });

  it('returns null for malformed input', () => {
    expect(parseConfig('{nope')).toBeNull();
    expect(parseConfig('null')).toBeNull();
    expect(parseConfig(frame({ type: 'other' }))).toBeNull();
    expect(parseConfig(frame({ shortcuts: {} }))).toBeNull();
    expect(parseConfig(frame({ shortcuts: [{ id: '3', label: 'x' }] }))).toBeNull();
    expect(parseConfig(frame({ shortcuts: [null] }))).toBeNull();
    expect(parseConfig(frame({ tapClick: 'yes' }))).toBeNull();
    expect(parseConfig(frame({ swipeNavigation: undefined }))).toBeNull();
    expect(parseConfig(frame({ orientation: 'sideways' }))).toBeNull();
    expect(parseConfig(frame({ shortcutBarPosition: 'left' }))).toBeNull();
  });
});
