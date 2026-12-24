import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ButtonArbiter } from './buttons';
import { Button, ButtonState, type ClientConfig } from './protocol';
import { createUi } from './ui';

class FakeElement extends EventTarget {
  dataset: Record<string, string> = {};
  hidden = false;
  textContent = '';
  children: FakeElement[] = [];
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
  replaceChildren(...children: FakeElement[]) {
    this.children = children;
  }
}

const pointer = (type: string, pointerId: number) =>
  Object.assign(new Event(type), { pointerId });

let left: FakeElement;
let zone: FakeElement;
let bar: FakeElement;
let status: FakeElement;
let page: EventTarget;
let calls: string[];
let ui: ReturnType<typeof createUi>;

beforeEach(() => {
  left = new FakeElement();
  left.dataset.button = 'left';
  page = new EventTarget();
  zone = new FakeElement([left]);
  bar = new FakeElement();
  status = new FakeElement();
  const known: Record<string, FakeElement> = { zone, bar, status };
  vi.stubGlobal('document', {
    getElementById: (id: string) => known[id] ?? new FakeElement(),
    createElement: () => new FakeElement(),
  });
  vi.stubGlobal('addEventListener', page.addEventListener.bind(page));
  calls = [];
  ui = createUi({
    shortcut: (id) => calls.push(`shortcut ${id}`),
    press: (b) => calls.push(b === Button.Left ? 'press' : 'press right'),
    release: () => calls.push('release'),
    type: () => calls.push('type'),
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

  it('can be given up for one pointer, as when it turns out to be a palm', () => {
    left.dispatchEvent(pointer('pointerdown', 1));
    left.dispatchEvent(pointer('pointerdown', 2));
    ui.lift(1);
    expect(calls).toEqual(['press', 'press']);
    ui.lift(2);
    ui.lift(3);
    expect(calls).toEqual(['press', 'press', 'release']);
    expect(left.classes.has('pressed')).toBe(false);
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
      type: () => {},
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

describe('while the PC is paused', () => {
  const config = (paused: boolean) =>
    ({
      showButtons: true,
      showShortcutBar: true,
      shortcutBarPosition: 'bottom',
      shortcuts: [{ id: 7, label: 'コピー' }],
      paused,
    }) as ClientConfig;

  it('says so until the PC takes input again', () => {
    ui.apply(config(false));
    expect(status.textContent).toBe('');
    ui.apply(config(true));
    expect(status.textContent).toBe('一時停止中');
    // The connection has nothing to say, which leaves the pause showing.
    ui.status('');
    expect(status.textContent).toBe('一時停止中');
    ui.apply(config(false));
    expect(status.textContent).toBe('');
  });

  it('gives way to what the connection has to say, and ends with it', () => {
    ui.apply(config(true));
    ui.status('接続中…');
    expect(status.textContent).toBe('接続中…');
    ui.reset();
    ui.status('');
    expect(status.textContent).toBe('');
  });

  it('presses no button and runs no shortcut', () => {
    ui.apply(config(true));
    left.dispatchEvent(pointer('pointerdown', 1));
    bar.children[0]!.dispatchEvent(pointer('pointerdown', 2));
    expect(calls).toEqual([]);
    expect(left.classes.has('pressed')).toBe(false);
  });

  it('lets go of a held button without releasing it, and ignores it after', () => {
    ui.apply(config(false));
    left.dispatchEvent(pointer('pointerdown', 1));
    ui.apply(config(true));
    expect(left.classes.has('pressed')).toBe(false);
    ui.apply(config(false));
    page.dispatchEvent(pointer('pointerup', 1));
    // The PC released it when it paused.
    expect(calls).toEqual(['press']);
    bar.children[0]!.dispatchEvent(pointer('pointerdown', 2));
    expect(calls).toEqual(['press', 'shortcut 7']);
  });
});

describe('the button that opens typing', () => {
  const config = (patch: Partial<ClientConfig> = {}) =>
    ({
      showButtons: false,
      showShortcutBar: true,
      shortcutBarPosition: 'bottom',
      shortcuts: [{ id: 7, label: 'コピー' }],
      paused: false,
      textInput: true,
      ...patch,
    }) as ClientConfig;
  const labels = () => bar.children.map((b) => b.textContent);
  const button = () => bar.children.at(-1)!;
  const tap = (pointerId: number) => {
    button().dispatchEvent(pointer('pointerdown', pointerId));
    page.dispatchEvent(pointer('pointerup', pointerId));
    button().dispatchEvent(new Event('click'));
  };

  it('is the last of the bar, and only there while the PC allows typing', () => {
    ui.apply(config());
    expect(labels()).toEqual(['コピー', '文字入力']);
    expect(bar.hidden).toBe(false);
    // Its touches keep their default, without which there is no click.
    expect(button().dataset.native).toBe('');
    ui.apply(config({ textInput: false }));
    expect(labels()).toEqual(['コピー']);
  });

  it('makes a bar of its own when the shortcuts are not shown', () => {
    ui.apply(config({ showShortcutBar: false }));
    expect(bar.hidden).toBe(false);
    expect(labels()).toEqual(['文字入力']);
    ui.apply(config({ showShortcutBar: false, textInput: false }));
    expect(bar.hidden).toBe(true);
    expect(labels()).toEqual([]);
  });

  it('opens on the click of its own tap, once', () => {
    ui.apply(config());
    tap(1);
    expect(calls).toEqual(['type']);
    expect(button().classes.has('pressed')).toBe(false);
    button().dispatchEvent(new Event('click'));
    expect(calls).toEqual(['type']);
  });

  it('ignores a palm, whose landing it never hears of or is told to give up', () => {
    ui.apply(config());
    button().dispatchEvent(new Event('click'));
    expect(calls).toEqual([]);
    button().dispatchEvent(pointer('pointerdown', 1));
    ui.lift(1);
    button().dispatchEvent(new Event('click'));
    expect(calls).toEqual([]);
  });

  it('forgets a tap that was cancelled', () => {
    ui.apply(config());
    button().dispatchEvent(pointer('pointerdown', 1));
    page.dispatchEvent(pointer('pointercancel', 1));
    button().dispatchEvent(new Event('click'));
    expect(calls).toEqual([]);
  });

  it('opens while paused too, as only sending waits', () => {
    ui.apply(config({ paused: true }));
    tap(1);
    expect(calls).toEqual(['type']);
  });
});
