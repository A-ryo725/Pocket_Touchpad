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

/** What `0x04` carries: a pinch, or one of the three finger gestures. */
export const enum Gesture {
  Pinch,
  SwipeUp,
  SwipeDown,
  SwipeLeft,
  SwipeRight,
  Tap,
}

const MOVE = 0x01;
const BUTTON = 0x02;
const SCROLL = 0x03;
const GESTURE = 0x04;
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

function gesture(id: Gesture, value: number): ArrayBuffer {
  const view = new DataView(new ArrayBuffer(4));
  view.setUint8(0, GESTURE);
  view.setUint8(1, id);
  view.setInt16(2, value, true);
  return view.buffer;
}

/** `value` is ln(spacing now / spacing last sent) x 1000; positive zooms in. */
export function encodePinch(value: number): ArrayBuffer {
  return gesture(Gesture.Pinch, value);
}

export function encodeGesture(id: Gesture): ArrayBuffer {
  return gesture(id, 0);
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

/** `auto` ignores palms on a tablet's screen only. */
export type PalmRejection = 'auto' | 'on' | 'off';

export interface ClientConfig {
  showButtons: boolean;
  showShortcutBar: boolean;
  shortcutBarPosition: 'top' | 'bottom';
  orientation: 'auto' | 'portrait' | 'landscape';
  tapClick: boolean;
  dragLock: boolean;
  haptics: boolean;
  swipeNavigation: boolean;
  pinchZoom: boolean;
  palmRejection: PalmRejection;
  /** The three finger gestures the PC has something to do for. */
  gestures: Gesture[];
  shortcuts: Shortcut[];
  /** The PC drops all input, so the phone sends none. */
  /** The PC takes typed text. */
  textInput: boolean;
  paused: boolean;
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
    'pinchZoom',
    'textInput',
    'paused',
  ];
  const valid =
    flags.every((key) => typeof config[key] === 'boolean') &&
    ['top', 'bottom'].includes(config.shortcutBarPosition) &&
    ['auto', 'portrait', 'landscape'].includes(config.orientation) &&
    ['auto', 'on', 'off'].includes(config.palmRejection) &&
    Array.isArray(config.gestures) &&
    config.gestures.every((g: any) => typeof g === 'number') &&
    Array.isArray(config.shortcuts) &&
    config.shortcuts.every(
      (s: any) => typeof s?.id === 'number' && typeof s.label === 'string',
    );
  return valid ? config : null;
}
