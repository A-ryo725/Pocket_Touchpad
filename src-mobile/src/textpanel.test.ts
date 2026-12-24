import { xchacha20poly1305 } from '@noble/ciphers/chacha.js';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { TextResult } from './text';
import { allowsDefault, createTextPanel } from './textpanel';

class Fake extends EventTarget {
  id = '';
  hidden = false;
  textContent = '';
  value = '';
  selectionStart = 0;
  selectionEnd = 0;
  /** What an input method is holding, committed when the box is blurred. */
  composing = false;
  classes = new Set<string>();
  classList = {
    add: (name: string) => this.classes.add(name),
    remove: (name: string) => this.classes.delete(name),
    toggle: (name: string, on: boolean) => (on ? this.classes.add(name) : this.classes.delete(name)),
  };
  vars = new Map<string, string>();
  style = { setProperty: (name: string, value: string) => this.vars.set(name, value) };

  focus() {
    // A hidden box takes no focus.
    if (known.text!.hidden) return;
    active = this;
  }
  blur() {
    if (active !== this) return;
    if (this.composing) this.compose('end');
    active = null;
    this.dispatchEvent(new Event('blur'));
  }
  compose(edge: 'start' | 'end') {
    this.composing = edge === 'start';
    this.dispatchEvent(new Event(`composition${edge}`));
  }
  setRangeText(text: string, start: number, end: number) {
    this.value = this.value.slice(0, start) + text + this.value.slice(end);
  }
}

class Viewport extends EventTarget {
  width = 390;
  height = 844;
  offsetTop = 0;
  change(patch: Partial<Viewport>) {
    Object.assign(this, patch);
    this.dispatchEvent(new Event('resize'));
  }
}

const key = Uint8Array.from({ length: 32 }, (_, i) => i);

let known: Record<string, Fake>;
let root: Fake;
let active: Fake | null;
let sent: ArrayBuffer[];
let connected: boolean;
let viewport: Viewport;
let nonces: number;
let panel: ReturnType<typeof createTextPanel>;

function make(over: Partial<Parameters<typeof createTextPanel>[0]> = {}) {
  return createTextPanel({
    key,
    nonce: () => new Uint8Array(24).fill(++nonces),
    send: (frame) => {
      if (connected) sent.push(frame);
      return connected;
    },
    viewport: viewport as unknown as VisualViewport,
    layoutHeight: () => 844,
    closesWithKeyboard: true,
    ...over,
  });
}

/** A new page with one panel on it, which the PC lets type. */
function setUp(over: Parameters<typeof make>[0] = {}) {
  const ids = ['app', 'text', 'text-note', 'text-box', 'text-close', 'text-delete', 'text-send'];
  known = Object.fromEntries(ids.map((id) => [id, Object.assign(new Fake(), { id })]));
  known.text!.hidden = true;
  root = new Fake();
  active = null;
  sent = [];
  connected = true;
  viewport = new Viewport();
  nonces = 0;
  vi.stubGlobal('document', {
    getElementById: (id: string) => known[id],
    documentElement: root,
    get activeElement() {
      return active;
    },
  });
  panel = make(over);
  panel.apply({ textInput: true, paused: false });
}

beforeEach(() => {
  vi.useFakeTimers();
  setUp();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const box = () => known['text-box']!;
const note = () => known['text-note']!.textContent;

/** What a sent frame holds. */
function opened(frame: ArrayBuffer) {
  const bytes = new Uint8Array(frame);
  const header = bytes.slice(0, 3);
  const plain = xchacha20poly1305(key, bytes.slice(3, 27), header).decrypt(bytes.slice(27));
  return {
    seq: header[1]! | (header[2]! << 8),
    kind: ['text', 'enter', 'backspace'][plain[0]!]!,
    text: new TextDecoder().decode(plain.slice(1)),
  };
}
const said = () => sent.map((f) => opened(f)).map((f) => (f.kind === 'text' ? f.text : `<${f.kind}>`));

function answer(result = TextResult.Typed, seq = opened(sent.at(-1)!).seq) {
  panel.result(new Uint8Array([9, seq & 0xff, seq >> 8, result]).buffer);
}

function type(value: string) {
  box().value = value;
  box().dispatchEvent(new Event('input'));
}

function event(type: string, props: object) {
  return Object.assign(new Event(type, { cancelable: true }), props);
}

/** A tap on one of the panel's buttons. */
function tap(name: 'close' | 'delete' | 'send', pointerId = 1) {
  const button = known[`text-${name}`]!;
  const down = event('pointerdown', { pointerId });
  button.dispatchEvent(down);
  button.dispatchEvent(event('pointerup', { pointerId }));
  return down;
}

function press(name: string, props: object = {}) {
  const down = event('keydown', { key: name, keyCode: 0, isComposing: false, repeat: false, ...props });
  box().dispatchEvent(down);
  return down;
}

describe('opening and closing', () => {
  it('shows the panel and focuses the box at once, inside the tap', () => {
    panel.open();
    expect(known.text!.hidden).toBe(false);
    expect(known.app!.classes.has('typing')).toBe(true);
    expect(active).toBe(box());
    expect(panel.isOpen()).toBe(true);
  });

  it('closes with × and keeps what was typed', () => {
    panel.open();
    type('打ちかけ');
    tap('close');
    expect(known.text!.hidden).toBe(true);
    expect(known.app!.classes.has('typing')).toBe(false);
    expect(active).toBeNull();
    expect(panel.isOpen()).toBe(false);
    panel.open();
    expect(box().value).toBe('打ちかけ');
  });

  it('closes when the keyboard takes the focus away, not when the window does', () => {
    panel.open();
    box().dispatchEvent(new Event('blur'));
    expect(panel.isOpen()).toBe(true);
    box().blur();
    expect(panel.isOpen()).toBe(false);
  });

  it('closes, and will not open, while the PC does not allow typing', () => {
    panel.open();
    panel.apply({ textInput: false, paused: false });
    expect(panel.isOpen()).toBe(false);
    panel.open();
    expect(known.text!.hidden).toBe(true);
  });

  it('keeps the buttons from taking the focus', () => {
    panel.open();
    for (const name of ['close', 'delete', 'send'] as const) {
      const mouse = event('mousedown', {});
      known[`text-${name}`]!.dispatchEvent(mouse);
      expect(mouse.defaultPrevented).toBe(true);
    }
    expect(tap('send').defaultPrevented).toBe(true);
    expect(active).toBe(box());
  });

  it('acts only on a tap that began on the button and was not given up', () => {
    panel.open();
    type('a');
    const button = known['text-send']!;
    button.dispatchEvent(event('pointerup', { pointerId: 1 }));
    button.dispatchEvent(event('pointerdown', { pointerId: 2 }));
    panel.lift(2);
    button.dispatchEvent(event('pointerup', { pointerId: 2 }));
    button.dispatchEvent(event('pointerdown', { pointerId: 3 }));
    button.dispatchEvent(event('pointercancel', { pointerId: 3 }));
    button.dispatchEvent(event('pointerup', { pointerId: 3 }));
    expect(sent).toEqual([]);
  });
});

describe('sending', () => {
  beforeEach(() => panel.open());

  it('keeps the text until the PC has typed it', () => {
    type('日本語と👍');
    tap('send');
    expect(said()).toEqual(['日本語と👍']);
    expect(box().value).toBe('日本語と👍');
    answer();
    expect(box().value).toBe('');
    expect(note()).toBe('');
  });

  it('keeps what was typed while waiting, wherever it went', () => {
    type('abc');
    tap('send');
    type('先abc後');
    answer();
    expect(box().value).toBe('先後');
  });

  it('removes nothing when the sent text was changed while waiting, and says so', () => {
    type('abc');
    tap('send');
    type('abX new');
    answer();
    expect(box().value).toBe('abX new');
    expect(note()).toBe('PCに入力しました。直した文字は残しています');
  });

  it('ignores a result for another frame', () => {
    type('a');
    tap('send');
    answer(TextResult.Typed, 40);
    expect(box().value).toBe('a');
  });

  it.each([TextResult.Paused, TextResult.Off])('keeps the text on result %i', (result) => {
    type('a');
    tap('send');
    answer(result);
    expect(box().value).toBe('a');
    tap('send');
    expect(said()).toEqual(['a', 'a']);
  });

  it('keeps the text and says so when the PC could not type it', () => {
    type('a');
    tap('send');
    answer(TextResult.Failed);
    expect(box().value).toBe('a');
    expect(note()).toBe('PCに入力できませんでした');
    type('ab');
    expect(note()).toBe('');
  });

  it('keeps the text on a lost connection and never sends it again by itself', () => {
    type('a');
    tap('send');
    panel.lost();
    panel.lost();
    panel.apply({ textInput: true, paused: false });
    vi.advanceTimersByTime(60_000);
    expect(box().value).toBe('a');
    expect(note()).toBe('送れたかPCで確かめてください');
    expect(said()).toEqual(['a']);
  });

  it('has nothing to warn of when nothing was on its way', () => {
    type('a');
    panel.lost();
    expect(note()).toBe('');
  });

  it('gives up waiting after five seconds', () => {
    type('a');
    tap('send');
    vi.advanceTimersByTime(5000);
    expect(note()).toBe('送れたかPCで確かめてください');
    tap('send');
    expect(said()).toEqual(['a', 'a']);
    expect(box().value).toBe('a');
  });

  it('has one frame on its way at a time', () => {
    type('a');
    tap('send');
    tap('send');
    press('Enter');
    expect(sent).toHaveLength(1);
  });

  it('keeps the text while disconnected', () => {
    connected = false;
    type('a');
    tap('send');
    expect(box().value).toBe('a');
    expect(note()).toBe('');
    connected = true;
    tap('send');
    expect(said()).toEqual(['a']);
  });

  it('sends nothing while paused', () => {
    panel.apply({ textInput: true, paused: true });
    type('a');
    tap('send');
    press('Enter');
    expect(sent).toEqual([]);
    expect(box().value).toBe('a');
  });

  it('sends a long text in parts, each after the one before is typed', () => {
    const long = 'あ'.repeat(300) + 'い'.repeat(300) + '😀';
    type(long);
    tap('send');
    expect(said()).toEqual(['あ'.repeat(300)]);
    answer();
    expect(said()).toEqual(['あ'.repeat(300), 'い'.repeat(300)]);
    type(box().value + '続き');
    answer();
    answer();
    expect(said()).toEqual(['あ'.repeat(300), 'い'.repeat(300), '😀']);
    // What was added after the tap stays to be sent.
    expect(box().value).toBe('続き');
  });

  it('stops after a part when the rest has been changed', () => {
    type('あ'.repeat(301));
    tap('send');
    type('あ'.repeat(300) + 'ん');
    answer();
    expect(sent).toHaveLength(1);
    expect(box().value).toBe('ん');
  });

  it.each([TextResult.Paused, TextResult.Failed])('stops the parts on result %i', (result) => {
    type('a'.repeat(901));
    tap('send');
    answer(result);
    expect(sent).toHaveLength(1);
    expect(box().value).toHaveLength(901);
  });
});

describe('an empty box', () => {
  beforeEach(() => panel.open());

  it('offers Enter and 削除 instead of 送信', () => {
    const labels = () => [known['text-send']!.textContent, known['text-delete']!.hidden];
    expect(labels()).toEqual(['Enter', false]);
    type('a');
    expect(labels()).toEqual(['送信', true]);
    tap('send');
    answer();
    expect(labels()).toEqual(['Enter', false]);
  });

  it('sends Enter and Backspace, by button and by key', () => {
    for (const act of [
      () => tap('send'),
      () => tap('delete'),
      () => press('Enter'),
      () => press('Backspace'),
    ]) {
      act();
      answer();
    }
    expect(said()).toEqual(['<enter>', '<backspace>', '<enter>', '<backspace>']);
  });

  it('takes a held key once', () => {
    press('Backspace', { repeat: true });
    press('Enter', { repeat: true });
    expect(sent).toEqual([]);
  });

  it('leaves Backspace to the box while it holds text', () => {
    type('a');
    expect(press('Backspace').defaultPrevented).toBe(false);
    expect(sent).toEqual([]);
  });
});

describe('the keyboard Enter', () => {
  beforeEach(() => {
    panel.open();
    type('にほん');
  });

  it('sends', () => {
    expect(press('Enter').defaultPrevented).toBe(true);
    expect(said()).toEqual(['にほん']);
  });

  it('only confirms while composing', () => {
    box().compose('start');
    expect(press('Enter', { isComposing: true, keyCode: 229 }).defaultPrevented).toBe(false);
    expect(sent).toEqual([]);
  });

  it('only confirms in Safari, which ends the composition first', () => {
    box().compose('start');
    box().compose('end');
    press('Enter', { keyCode: 229 });
    expect(sent).toEqual([]);
    press('Enter', { keyCode: 13 });
    expect(sent).toHaveLength(1);
  });
});

describe('while composing', () => {
  beforeEach(() => panel.open());

  it('commits for the send button, and stays open with the keyboard', () => {
    type('にほん');
    box().compose('start');
    tap('send');
    expect(box().composing).toBe(false);
    expect(panel.isOpen()).toBe(true);
    expect(active).toBe(box());
    expect(said()).toEqual(['にほん']);
  });

  it('leaves the box alone until the composition ends', () => {
    type('送る');
    tap('send');
    box().compose('start');
    type('送るつぎ');
    answer();
    expect(box().value).toBe('送るつぎ');
    box().compose('end');
    vi.advanceTimersByTime(0);
    expect(box().value).toBe('つぎ');
  });

  it('takes out what was typed before it sends the next', () => {
    type('送る');
    tap('send');
    box().compose('start');
    type('送る次');
    answer();
    tap('send');
    expect(said()).toEqual(['送る', '次']);
  });

  it('does not warn of a typed text when the connection is then lost', () => {
    type('送る');
    tap('send');
    box().compose('start');
    answer();
    panel.lost();
    box().compose('end');
    vi.advanceTimersByTime(0);
    expect(box().value).toBe('');
    expect(note()).toBe('');
  });
});

describe('pasting', () => {
  const paste = (text: string) => {
    const pasted = event('paste', { clipboardData: { getData: () => text } });
    box().dispatchEvent(pasted);
    return pasted;
  };

  it('turns line breaks into spaces', () => {
    panel.open();
    type('[]');
    box().selectionStart = box().selectionEnd = 1;
    expect(paste('a\r\nb\nc\rd').defaultPrevented).toBe(true);
    expect(box().value).toBe('[a b c d]');
    expect(known['text-send']!.textContent).toBe('送信');
  });

  it('stops at 2000 characters without halving a pair', () => {
    panel.open();
    type('a'.repeat(1999));
    box().selectionStart = box().selectionEnd = 1999;
    paste('😀');
    expect(box().value).toBe('a'.repeat(1999));
  });
});

describe('without a key in the address', () => {
  it('asks for the QR code again and sends nothing', () => {
    setUp({ key: null });
    panel.open();
    expect(note()).toBe('QRコードを読み取り直してください');
    type('a');
    tap('send');
    expect(sent).toEqual([]);
    expect(note()).toBe('QRコードを読み取り直してください');
  });
});

describe('the visible part of the screen', () => {
  const height = () => root.vars.get('--visible-height');
  const keyboard = () => known.app!.classes.has('keyboard');

  it('is what the panel fills while the keyboard is up', () => {
    panel.open();
    expect([height(), keyboard()]).toEqual(['844px', false]);
    viewport.change({ height: 500, offsetTop: 20 });
    expect([height(), root.vars.get('--visible-top'), keyboard()]).toEqual(['500px', '20px', true]);
  });

  it('closes when the keyboard is put away', () => {
    panel.open();
    viewport.change({ height: 500 });
    viewport.change({ height: 470 });
    expect(panel.isOpen()).toBe(true);
    viewport.change({ height: 844 });
    expect(panel.isOpen()).toBe(false);
  });

  it('leaves that to the focus where the browser takes it away', () => {
    setUp({ closesWithKeyboard: false });
    panel.open();
    viewport.change({ height: 500 });
    viewport.change({ height: 844 });
    expect(panel.isOpen()).toBe(true);
  });

  it('is not mistaken for a keyboard put away when the screen is turned', () => {
    panel.open();
    viewport.change({ height: 500 });
    viewport.change({ width: 844, height: 390 });
    expect(panel.isOpen()).toBe(true);
  });
});

describe('the defaults of touches', () => {
  const inside = { closest: (selector: string) => (selector === '[data-native]' ? {} : null) };
  const outside = { closest: () => null };
  const target = (of: object) => of as unknown as EventTarget;

  it('stay only where a tap or the keyboard needs them', () => {
    for (const type of ['touchstart', 'touchmove']) {
      expect(allowsDefault(type, target({ ...inside, id: 'text-box' }))).toBe(true);
      expect(allowsDefault(type, target(inside))).toBe(true);
      expect(allowsDefault(type, target(outside))).toBe(false);
      expect(allowsDefault(type, null)).toBe(false);
    }
    expect(allowsDefault('gesturestart', target({ ...inside, id: 'text-box' }))).toBe(false);
    expect(allowsDefault('contextmenu', target({ ...inside, id: 'text-box' }))).toBe(true);
    expect(allowsDefault('contextmenu', target(inside))).toBe(false);
  });
});
