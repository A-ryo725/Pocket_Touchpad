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

/** Whether the pen is out of reach, in the air over the tablet, or on it. */
export const enum PenPhase {
  Leave,
  Hover,
  Contact,
}

/** What a finger on the screen does; `Cancel` takes the touch back. */
export const enum TouchPhase {
  Up,
  Down,
  Move,
  Cancel,
}

const MOVE = 0x01;
const BUTTON = 0x02;
const SCROLL = 0x03;
const GESTURE = 0x04;
const PING = 0x05;
const SHORTCUT = 0x06;
const PEN = 0x08;
const TOUCH = 0x0a;
const DECK_BUTTON = 0x0b;
const DIAL = 0x0c;
const DIAL_CENTER = 0x0d;
/** The most steps one frame of the dial turns, either way. */
export const MAX_STEPS = 32;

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

/** `x` and `y` are 0 to 65535, `pressure` 1 to 1024 in contact and otherwise 0. */
export function encodePen(phase: PenPhase, x: number, y: number, pressure: number): ArrayBuffer {
  const view = new DataView(new ArrayBuffer(8));
  view.setUint8(0, PEN);
  view.setUint8(1, phase);
  view.setUint16(2, x, true);
  view.setUint16(4, y, true);
  view.setUint16(6, pressure, true);
  return view.buffer;
}

/** `id` is the finger, 0 to 9; `x` and `y` are 0 to 65535. */
export function encodeTouch(id: number, phase: TouchPhase, x: number, y: number): ArrayBuffer {
  const view = new DataView(new ArrayBuffer(7));
  view.setUint8(0, TOUCH);
  view.setUint8(1, id);
  view.setUint8(2, phase);
  view.setUint16(3, x, true);
  view.setUint16(5, y, true);
  return view.buffer;
}

/** `layout` is 0 to 2 and `slot`, the button's place in it, 0 to 11. */
export function encodeDeckButton(layout: number, slot: number, down: boolean): ArrayBuffer {
  return new Uint8Array([DECK_BUTTON, layout, slot, down ? 1 : 0]).buffer;
}

/** `role` is 0 to 3; `steps` is not 0, up to `MAX_STEPS` each way, positive to the right. */
export function encodeDial(layout: number, role: number, steps: number): ArrayBuffer {
  const view = new DataView(new ArrayBuffer(5));
  view.setUint8(0, DIAL);
  view.setUint8(1, layout);
  view.setUint8(2, role);
  view.setInt16(3, steps, true);
  return view.buffer;
}

/** `layout` is 0 to 2: taps the centre of the dial to switch layouts. */
export function encodeDialCenter(layout: number): ArrayBuffer {
  return new Uint8Array([DIAL_CENTER, layout]).buffer;
}

export function isPing(d: ArrayBuffer): boolean {
  return d.byteLength === 5 && new Uint8Array(d)[0] === PING;
}

/** What a button or a role of the dial is told apart by. */
export interface Face {
  label: string;
  /** The number of the user's image, at `/images/<number>`. */
  image?: string;
}

export interface Shortcut extends Face {
  id: number;
}

/** `auto` ignores palms on a tablet's screen only. */
export type PalmRejection = 'auto' | 'on' | 'off';

/** Appearance theme chosen on the PC. */
export type Theme = 'auto' | 'dark' | 'light';

/** What the PC has the phone or tablet be. */
export type Mode = 'touchpad' | 'pen' | 'monitor' | 'deck';

/** Which neighbor a button joins with to cover two cells. */
export type Join = 'right' | 'below';

export interface DeckButton extends Face {
  hold: boolean;
  join?: Join;
}

/** A layout of the left-hand device, as shown; its keys stay on the PC. */
export interface DeckLayout {
  /** The number of the layout's background image, at `/images/<number>`. */
  background?: string;
  /** What the dial can do, one role at a time. */
  dial: Face[];
  /** Label shown in the dial centre when tapping it switches layouts. */
  dialSwitch?: string;
  /** Twelve, three to a row; null where there is none or a joined button covers it. */
  buttons: (DeckButton | null)[];
}

export interface ClientConfig {
  showButtons: boolean;
  showShortcutBar: boolean;
  shortcutBarPosition: 'top' | 'bottom';
  orientation: 'auto' | 'portrait' | 'landscape';
  tapClick: boolean;
  dragLock: boolean;
  swipeNavigation: boolean;
  pinchZoom: boolean;
  palmRejection: PalmRejection;
  /** The three finger gestures the PC has something to do for. */
  gestures: Gesture[];
  shortcuts: Shortcut[];
  /** The three layouts of the left-hand device. */
  layouts: DeckLayout[];
  /** The one of `layouts` to show. */
  layout: number;
  /** The PC drops all input, so the phone sends none. */
  paused: boolean;
  /**
   * As a pen tablet only a pen works, and it works like one. As a second
   * monitor the screen fills the frame, and as a left-hand device buttons and a
   * dial do. In none of them do fingers move the cursor.
   */
  mode: Mode;
  /** Video of the PC's screen may be shown in the frame. */
  screen: boolean;
  /** Width / height of the screen the pen draws on. */
  screenAspect: number;
  /** Background image for the current mode, chosen by the PC. */
  background?: string;
  /** Appearance theme synced from the PC. */
  theme: Theme;
}

/** Nothing but a number goes into the address the image is fetched from. */
const isImageId = (id: unknown) =>
  id === undefined || (typeof id === 'string' && /^[0-9a-f]{32}$/.test(id));

const isJoin = (join: unknown) => join === undefined || join === 'right' || join === 'below';

const isFace = (face: any) => typeof face?.label === 'string' && isImageId(face.image);

const isLayout = (layout: any) =>
  isImageId(layout?.background) &&
  (layout?.dialSwitch === undefined || typeof layout.dialSwitch === 'string') &&
  Array.isArray(layout?.dial) &&
  layout.dial.length >= 1 &&
  layout.dial.length <= 4 &&
  layout.dial.every(isFace) &&
  Array.isArray(layout.buttons) &&
  layout.buttons.length === 12 &&
  layout.buttons.every(
    (b: any) => b === null || (isFace(b) && typeof b.hold === 'boolean' && isJoin(b.join)),
  );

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
    'swipeNavigation',
    'pinchZoom',
    'paused',
    'screen',
  ];
  const valid =
    flags.every((key) => typeof config[key] === 'boolean') &&
    ['top', 'bottom'].includes(config.shortcutBarPosition) &&
    ['auto', 'portrait', 'landscape'].includes(config.orientation) &&
    ['auto', 'on', 'off'].includes(config.palmRejection) &&
    ['touchpad', 'pen', 'monitor', 'deck'].includes(config.mode) &&
    ['auto', 'dark', 'light'].includes(config.theme) &&
    Number.isFinite(config.screenAspect) &&
    config.screenAspect > 0 &&
    isImageId(config.background) &&
    Array.isArray(config.gestures) &&
    config.gestures.every((g: any) => typeof g === 'number') &&
    Array.isArray(config.shortcuts) &&
    config.shortcuts.every((s: any) => isFace(s) && typeof s.id === 'number') &&
    Array.isArray(config.layouts) &&
    config.layouts.length === 3 &&
    config.layouts.every(isLayout) &&
    [0, 1, 2].includes(config.layout);
  return valid ? config : null;
}

/** `0x09`: the PC's side of a video connection; the answer carries the same id. */
export interface Offer {
  id: number;
  sdp: string;
}

export function parseOffer(text: string): Offer | null {
  let raw: any;
  try {
    raw = JSON.parse(text);
  } catch {
    return null;
  }
  const valid =
    raw?.type === 'offer' && typeof raw.id === 'number' && typeof raw.sdp === 'string';
  return valid ? { id: raw.id, sdp: raw.sdp } : null;
}

export function encodeAnswer(id: number, sdp: string): string {
  return JSON.stringify({ type: 'answer', id, sdp });
}

/** How large the picture can be, in CSS pixels, for the PC to shape a monitor to it. */
export function encodeView(width: number, height: number): string {
  return JSON.stringify({ type: 'view', width: Math.round(width), height: Math.round(height) });
}

/** The video has broken off: asks for another offer. */
export const RETRY = '{"type":"retry"}';
