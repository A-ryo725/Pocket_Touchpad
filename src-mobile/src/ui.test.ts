import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ButtonArbiter } from './buttons';
import { FakeElement as Base } from './fake-element';
import { Button, ButtonState, type ClientConfig, type Mode } from './protocol';
import { createUi } from './ui';

class FakeElement extends Base {
  dataset: Record<string, string> = {};
  constructor(
    tag?: string,
    public buttons: FakeElement[] = [],
  ) {
    super(tag);
  }
  querySelectorAll() {
    return this.buttons;
  }
}

const pointer = (type: string, pointerId: number) =>
  Object.assign(new Event(type), { pointerId });

let left: FakeElement;
let zone: FakeElement;
let bar: FakeElement;
let status: FakeElement;
let sheet: FakeElement;
let sheetName: FakeElement;
let app: FakeElement;
let pad: FakeElement;
let root: FakeElement;
let themeMeta: { content: string };
let page: EventTarget;
let calls: string[];
let ui: ReturnType<typeof createUi>;

const makeUi = (shortcutBar = false) =>
  createUi(
    {
      shortcut: (id) => calls.push(`shortcut ${id}`),
      press: (b) => calls.push(b === Button.Left ? 'press' : 'press right'),
      release: () => calls.push('release'),
    },
    { shortcutBar },
  );

function reset(shortcutBar = false) {
  left = new FakeElement();
  left.dataset.button = 'left';
  page = new EventTarget();
  zone = new FakeElement('div', [left]);
  bar = new FakeElement();
  status = new FakeElement();
  sheet = new FakeElement();
  sheetName = new FakeElement();
  app = new FakeElement();
  pad = new FakeElement();
  root = new FakeElement('html');
  themeMeta = { content: '#000000' };
  const known: Record<string, FakeElement> = {
    app,
    pad,
    zone,
    bar,
    status,
    sheet,
    'sheet-name': sheetName,
  };
  vi.stubGlobal('document', {
    documentElement: root,
    getElementById: (id: string) => known[id] ?? new FakeElement(),
    querySelector: (sel: string) => (sel === 'meta[name="theme-color"]' ? themeMeta : null),
    createElement: (tag: string) => new FakeElement(tag),
  });
  vi.stubGlobal('addEventListener', page.addEventListener.bind(page));
  calls = [];
  ui = makeUi(shortcutBar);
}

beforeEach(() => {
  reset(false);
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

describe('shortcut bar retired by default', () => {
  it('keeps the bar hidden and empty even when showShortcutBar is true', () => {
    ui = createUi({
      shortcut: (id) => calls.push(`shortcut ${id}`),
      press: () => {},
      release: () => {},
    });
    ui.apply({
      showButtons: true,
      showShortcutBar: true,
      shortcutBarPosition: 'top',
      shortcuts: [{ id: 7, label: 'コピー' }],
      paused: false,
      mode: 'touchpad',
      screenAspect: 1.6,
    } as unknown as ClientConfig);
    expect(bar.hidden).toBe(true);
    expect(bar.children).toEqual([]);
  });
});

describe('while the PC is paused', () => {
  beforeEach(() => {
    reset(true);
  });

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
    expect(status.dataset.kind).toBe('');
    ui.apply(config(true));
    expect(status.textContent).toBe('一時停止中');
    expect(status.dataset.kind).toBe('paused');
    // The connection has nothing to say, which leaves the pause showing.
    ui.status('');
    expect(status.textContent).toBe('一時停止中');
    expect(status.dataset.kind).toBe('paused');
    expect(pad.classes.has('ready')).toBe(true);
    ui.apply(config(false));
    expect(status.textContent).toBe('');
    expect(status.dataset.kind).toBe('');
  });

  it('gives way to what the connection has to say, and ends with it', () => {
    ui.apply(config(true));
    ui.status('接続中…');
    expect(status.textContent).toBe('接続中…');
    expect(status.dataset.kind).toBe('connecting');
    ui.status('');
    expect(pad.classes.has('ready')).toBe(true);
    ui.reset();
    expect(pad.classes.has('ready')).toBe(false);
    ui.status('');
    expect(status.textContent).toBe('');
    expect(status.dataset.kind).toBe('');
    expect(pad.classes.has('ready')).toBe(true);
    ui.status('別の端末が接続中です');
    expect(status.dataset.kind).toBe('error');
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

describe('as a pen tablet or a second monitor', () => {
  beforeEach(() => {
    reset(true);
  });

  const config = (mode: Mode, paused = false) =>
    ({
      showButtons: true,
      showShortcutBar: true,
      shortcutBarPosition: 'bottom',
      shortcuts: [],
      paused,
      mode,
      screenAspect: 1.6,
    }) as unknown as ClientConfig;

  it('shows the frame of the PC screen in place of the click buttons', () => {
    for (const [mode, name] of [
      ['pen', 'ペンタブ'],
      ['monitor', 'サブモニター'],
    ] as const) {
      ui.apply(config(mode));
      expect([zone.hidden, sheet.hidden, bar.hidden]).toEqual([true, false, true]);
      expect([sheetName.textContent, app.dataset.mode]).toEqual([name, mode]);
      expect(sheet.properties['--aspect']).toBe('1.6');
    }
    ui.apply(config('touchpad'));
    expect([zone.hidden, sheet.hidden, bar.hidden]).toEqual([false, true, false]);
    expect(app.dataset.mode).toBe('touchpad');
  });

  it('has neither the pad, the click buttons nor the bar as a left-hand device', () => {
    ui.apply(config('deck'));
    expect([pad.hidden, zone.hidden, bar.hidden]).toEqual([true, true, true]);
    expect(app.dataset.mode).toBe('deck');
    ui.apply(config('touchpad'));
    expect([pad.hidden, zone.hidden, bar.hidden]).toEqual([false, false, false]);
  });

  it('has no shortcut bar, whatever the setting says, and lets go of a button held on it', () => {
    const pad = { ...config('touchpad'), shortcuts: [{ id: 7, label: 'コピー' }] };
    for (const mode of ['pen', 'monitor'] as const) {
      ui.apply(pad);
      const key = bar.children[0]!;
      key.dispatchEvent(pointer('pointerdown', 1));
      ui.apply({ ...pad, mode });
      expect([bar.hidden, key.classes.has('pressed')]).toEqual([true, false]);
    }
    // The setting is as it was, so the bar is back with the touchpad.
    ui.apply(pad);
    expect(bar.hidden).toBe(false);
  });

  it('forgets what a finger held before, whose lift it will not hear of', () => {
    for (const mode of ['pen', 'monitor'] as const) {
      calls = [];
      ui.apply(config('touchpad'));
      left.dispatchEvent(pointer('pointerdown', 1));
      ui.apply(config(mode));
      expect(left.classes.has('pressed')).toBe(false);
      ui.apply(config('touchpad'));
      left.dispatchEvent(pointer('pointerdown', 2));
      page.dispatchEvent(pointer('pointerup', 2));
      expect(calls).toEqual(['press', 'press', 'release']);
    }
  });

  it('says that input is paused, over the screen of a second monitor', () => {
    ui.apply(config('monitor', true));
    expect([status.textContent, sheet.hidden]).toEqual(['一時停止中', false]);
  });
});

describe('the shortcut bar', () => {
  beforeEach(() => {
    reset(true);
  });

  const [ONE, TWO] = ['1'.repeat(32), '2'.repeat(32)];
  const config = (patch: Partial<ClientConfig> = {}) =>
    ({
      showButtons: true,
      showShortcutBar: true,
      shortcutBarPosition: 'bottom',
      shortcuts: [
        { id: 7, label: 'コピー', image: ONE },
        { id: 8, label: '貼り付け', image: TWO },
        { id: 9, label: '戻る' },
      ],
      paused: false,
      mode: 'touchpad',
      ...patch,
    }) as ClientConfig;
  const keys = () => bar.children as FakeElement[];

  it('shows the images, and the name where there is none', () => {
    ui.apply(config());
    expect(keys().map((key) => key.picture?.src)).toEqual([
      `/images/${ONE}`,
      `/images/${TWO}`,
      undefined,
    ]);
    expect(keys().map((key) => key.textContent)).toEqual(['コピー', '貼り付け', '戻る']);
    expect(keys()[2]!.children).toEqual([]);
  });

  it('is left as it is when another setting changes, a finger on it too', () => {
    ui.apply(config());
    const before = [...keys()];
    before[0]!.dispatchEvent(pointer('pointerdown', 1));
    ui.apply(config({ shortcutBarPosition: 'top' }));
    keys().forEach((key, i) => expect(key).toBe(before[i]));
    expect(before[0]!.classes.has('pressed')).toBe(true);
    page.dispatchEvent(pointer('pointerup', 1));
    expect(before[0]!.classes.has('pressed')).toBe(false);
    expect(calls).toEqual(['shortcut 7']);
  });

  it('is made anew when the shortcuts change', () => {
    ui.apply(config());
    const before = keys()[0];
    ui.apply(config({ shortcuts: [{ id: 7, label: 'コピー', image: TWO }] }));
    expect(keys()).toHaveLength(1);
    expect(keys()[0]).not.toBe(before);
    expect(keys()[0]!.picture!.src).toBe(`/images/${TWO}`);
  });
});

describe('theme switching', () => {
  it('follows dark, light, and auto OS preference including live media changes', () => {
    let matchesLight = true;
    const listeners = new Set<() => void>();
    vi.stubGlobal('matchMedia', () => ({
      get matches() {
        return matchesLight;
      },
      addEventListener: (_type: string, cb: () => void) => listeners.add(cb),
    }));

    const localUi = makeUi(false);
    // Initial paint follows OS preference before any config arrives.
    expect(root.dataset.theme).toBe('light');
    expect(themeMeta.content).toBe('#efeee9');

    const applyThemeConfig = (theme: ClientConfig['theme']) =>
      localUi.apply({
        showButtons: true,
        showShortcutBar: false,
        shortcutBarPosition: 'top',
        shortcuts: [],
        paused: false,
        mode: 'touchpad',
        screenAspect: 1.6,
        theme,
      } as unknown as ClientConfig);

    applyThemeConfig('dark');
    expect(root.dataset.theme).toBe('dark');
    expect(themeMeta.content).toBe('#000000');

    applyThemeConfig('light');
    expect(root.dataset.theme).toBe('light');
    expect(themeMeta.content).toBe('#efeee9');

    matchesLight = false;
    applyThemeConfig('auto');
    expect(root.dataset.theme).toBe('dark');
    expect(themeMeta.content).toBe('#000000');

    matchesLight = true;
    for (const cb of listeners) cb();
    expect(root.dataset.theme).toBe('light');
    expect(themeMeta.content).toBe('#efeee9');
  });
});
