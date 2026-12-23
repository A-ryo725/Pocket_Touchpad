export const enum Button {
  Left,
  Right,
  Middle,
  Back,
  Forward,
}

export const enum ButtonState {
  Up,
  Down,
  Click,
}

const MOVE = 0x01;
const BUTTON = 0x02;
const SCROLL = 0x03;
const PING = 0x05;
const SHORTCUT = 0x06;

function motion(type: number, dx: number, dy: number): ArrayBuffer {
  const view = new DataView(new ArrayBuffer(5));
  view.setUint8(0, type);
  view.setInt16(1, dx, true);
  view.setInt16(3, dy, true);
  return view.buffer;
}

export function encodeMove(dx: number, dy: number): ArrayBuffer {
  return motion(MOVE, dx, dy);
}

export function encodeScroll(dx: number, dy: number): ArrayBuffer {
  return motion(SCROLL, dx, dy);
}

export function encodeButton(b: Button, s: ButtonState): ArrayBuffer {
  return new Uint8Array([BUTTON, b, s]).buffer;
}

export function encodeShortcut(id: number): ArrayBuffer {
  const view = new DataView(new ArrayBuffer(3));
  view.setUint8(0, SHORTCUT);
  view.setUint16(1, id, true);
  return view.buffer;
}

export function isPing(d: ArrayBuffer): boolean {
  return d.byteLength === 5 && new Uint8Array(d)[0] === PING;
}

export interface Shortcut {
  id: number;
  label: string;
}

export interface ClientConfig {
  showButtons: boolean;
  showShortcutBar: boolean;
  shortcutBarPosition: 'top' | 'bottom';
  orientation: 'auto' | 'portrait' | 'landscape';
  tapClick: boolean;
  dragLock: boolean;
  haptics: boolean;
  swipeNavigation: boolean;
  shortcuts: Shortcut[];
}

export function parseConfig(text: string): ClientConfig | null {
  let raw: any;
  try {
    raw = JSON.parse(text);
  } catch {
    return null;
  }
  if (raw?.type !== 'config') return null;
  const { type: _, ...config } = raw;
  const flags = [
    'showButtons',
    'showShortcutBar',
    'tapClick',
    'dragLock',
    'haptics',
    'swipeNavigation',
  ];
  const valid =
    flags.every((key) => typeof config[key] === 'boolean') &&
    ['top', 'bottom'].includes(config.shortcutBarPosition) &&
    ['auto', 'portrait', 'landscape'].includes(config.orientation) &&
    Array.isArray(config.shortcuts) &&
    config.shortcuts.every(
      (s: any) => typeof s?.id === 'number' && typeof s.label === 'string',
    );
  return valid ? config : null;
}
