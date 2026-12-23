import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ButtonArbiter } from './buttons';
import { Button, ButtonState } from './protocol';
import { createUi } from './ui';

class FakeElement extends EventTarget {
  dataset: Record<string, string> = {};
  hidden = false;
  textContent = '';
  classes = new Set<string>();
  classList = {
    add: (name: string) => this.classes.add(name),
    remove: (name: string) => this.classes.delete(name),
  };
  constructor(public buttons: FakeElement[] = []) {
    super();
  }
  querySelectorAll() {
    return this.buttons;
  }
  replaceChildren() {}
}

const pointer = (type: string, pointerId: number) =>
  Object.assign(new Event(type), { pointerId });

let left: FakeElement;
let zone: FakeElement;
let page: EventTarget;
let calls: string[];
let ui: ReturnType<typeof createUi>;

beforeEach(() => {
  left = new FakeElement();
  left.dataset.button = 'left';
  page = new EventTarget();
  zone = new FakeElement([left]);
  vi.stubGlobal('document', {
    getElementById: (id: string) => (id === 'zone' ? zone : new FakeElement()),
  });
  vi.stubGlobal('addEventListener', page.addEventListener.bind(page));
  calls = [];
  ui = createUi({
    shortcut: (id) => calls.push(`shortcut ${id}`),
    press: (b) => calls.push(b === Button.Left ? 'press' : 'press right'),
    release: () => calls.push('release'),
  });
});

afterEach(() => vi.unstubAllGlobals());

describe('held zone buttons', () => {
  it('releases on lift', () => {
    left.dispatchEvent(pointer('pointerdown', 1));
    page.dispatchEvent(pointer('pointerup', 1));
    expect(calls).toEqual(['press', 'release']);
  });

  it('are forgotten on reset, so the next press goes through', () => {
    left.dispatchEvent(pointer('pointerdown', 1));
    ui.reset();
    expect(left.classes.has('pressed')).toBe(false);
    left.dispatchEvent(pointer('pointerdown', 2));
    page.dispatchEvent(pointer('pointerup', 1));
    expect(calls).toEqual(['press', 'press']);
    page.dispatchEvent(pointer('pointerup', 2));
    expect(calls).toEqual(['press', 'press', 'release']);
  });
});

describe('a lift that never arrived', () => {
  it('releases what was held at the check once, and a late lift does nothing', () => {
    left.dispatchEvent(pointer('pointerdown', 1));
    left.dispatchEvent(pointer('pointerdown', 2));
    ui.snapshot()();
    expect(left.classes.has('pressed')).toBe(false);
    page.dispatchEvent(pointer('pointerup', 1));
    expect(calls).toEqual(['press', 'press', 'release']);
  });

  it('keeps a button pressed since the snapshot', () => {
    left.dispatchEvent(pointer('pointerdown', 1));
    const release = ui.snapshot();
    left.dispatchEvent(pointer('pointerdown', 2));
    release();
    expect(calls).toEqual(['press', 'press']);
    page.dispatchEvent(pointer('pointerup', 2));
    expect(calls).toEqual(['press', 'press', 'release']);
  });

  it('keeps a new pointer under an old id', () => {
    left.dispatchEvent(pointer('pointerdown', 1));
    const release = ui.snapshot();
    page.dispatchEvent(pointer('pointerup', 1));
    left.dispatchEvent(pointer('pointerdown', 1));
    release();
    expect(calls).toEqual(['press', 'release', 'press']);
  });
});

describe('a zone button held over a reconnect', () => {
  it('lets a second finger press it', () => {
    let connected = false;
    const sent: ButtonState[] = [];
    const arbiter = new ButtonArbiter((_, state) => {
      if (connected) sent.push(state);
      return connected;
    });
    // Wired as in main.ts.
    createUi({
      shortcut: () => {},
      press: (b) => arbiter.set('zone', b, ButtonState.Down),
      release: (b) => arbiter.set('zone', b, ButtonState.Up),
    });
    left.dispatchEvent(pointer('pointerdown', 1));
    connected = true;
    left.dispatchEvent(pointer('pointerdown', 2));
    expect(sent).toEqual([ButtonState.Down]);
    page.dispatchEvent(pointer('pointerup', 1));
    page.dispatchEvent(pointer('pointerup', 2));
    expect(sent).toEqual([ButtonState.Down, ButtonState.Up]);
  });
});
