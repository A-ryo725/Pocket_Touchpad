import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Button } from './protocol';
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
let page: EventTarget;
let calls: string[];
let ui: ReturnType<typeof createUi>;

beforeEach(() => {
  left = new FakeElement();
  left.dataset.button = 'left';
  page = new EventTarget();
  const zone = new FakeElement([left]);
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
