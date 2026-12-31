import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createDeck } from './deck';
import type { ClientConfig, DeckLayout } from './protocol';

class FakeElement extends EventTarget {
  hidden = false;
  textContent = '';
  children: FakeElement[] = [];
  properties: Record<string, string> = {};
  style = { setProperty: (name: string, value: string) => (this.properties[name] = value) };
  classes = new Set<string>();
  classList = {
    add: (name: string) => this.classes.add(name),
    remove: (name: string) => this.classes.delete(name),
    toggle: (name: string, on: boolean) => (on ? this.classes.add(name) : this.classes.delete(name)),
  };
  replaceChildren(...children: FakeElement[]) {
    this.children = children;
  }
  /** 200px across, centred on (100, 100), as the dial is. */
  getBoundingClientRect() {
    return { left: 0, top: 0, width: 200, height: 200 };
  }
}

const pointer = (type: string, pointerId: number, x = 0, y = 0) =>
  Object.assign(new Event(type), { pointerId, clientX: x, clientY: y });

type Button = DeckLayout['buttons'][number];
const key = (label: string, hold = false): Button => ({ label, hold });
/** Twelve slots, of which those in `filled` have a button. */
const slots = (filled: Record<number, Button>) =>
  Array.from({ length: 12 }, (_, slot) => filled[slot] ?? null);

const layouts = (): DeckLayout[] => [
  {
    name: 'お絵かき',
    dial: ['ズーム', 'ブラシサイズ', 'スクロール'],
    buttons: slots({ 0: key('元に戻す'), 3: key('コピー'), 10: key('Shift', true) }),
  },
  { name: '動画編集', dial: ['コマ送り', '音量'], buttons: slots({ 0: key('削除'), 8: key('末尾へ') }) },
  { name: '普段使い', dial: ['音量'], buttons: slots({ 0: key('切り取り'), 11: key('ミュート') }) },
];

const config = (patch: Partial<ClientConfig> = {}) =>
  ({ mode: 'deck', paused: false, layouts: layouts(), ...patch }) as ClientConfig;

let known: Record<string, FakeElement>;
let page: EventTarget;
let calls: string[];
let saved: Map<string, string>;
let storage: Pick<Storage, 'getItem' | 'setItem'>;
let deck: ReturnType<typeof createDeck>;
let time: number;

const make = () =>
  createDeck(
    {
      button: (layout, slot, down) => calls.push(`button ${layout} ${slot} ${down ? 'down' : 'up'}`),
      dial: (layout, role, steps) => calls.push(`dial ${layout} ${role} ${steps}`),
    },
    storage,
  );

function freshPage() {
  known = Object.fromEntries(
    ['deck', 'deck-tabs', 'deck-buttons', 'dial', 'dial-name', 'dial-dots', 'dial-mark'].map(
      (id) => [id, new FakeElement()],
    ),
  );
  page = new EventTarget();
  vi.stubGlobal('addEventListener', page.addEventListener.bind(page));
}

beforeEach(() => {
  freshPage();
  vi.stubGlobal('document', {
    getElementById: (id: string) => known[id],
    createElement: () => new FakeElement(),
  });
  time = 1000;
  vi.stubGlobal('performance', { now: () => time });
  calls = [];
  saved = new Map();
  storage = {
    getItem: (name) => saved.get(name) ?? null,
    setItem: (name, value) => void saved.set(name, value),
  };
  deck = make();
  deck.apply(config());
});

afterEach(() => vi.unstubAllGlobals());

const tabs = () => known['deck-tabs']!.children;
const selected = () => tabs().findIndex((tab) => tab.classes.has('selected'));
/** The slots of the layout shown, filled and free. */
const shown = () => known['deck-buttons']!.children.filter((element) => !element.hidden);
const touch = (slot: number, id: number) =>
  shown()[slot]!.dispatchEvent(pointer('pointerdown', id));
const lift = (id: number) => page.dispatchEvent(pointer('pointerup', id));
const tab = (index: number) => tabs()[index]!.dispatchEvent(pointer('pointerdown', 99));

const dialEvent = (type: string, id: number, x: number, y: number) => {
  const target = type === 'pointerdown' ? known.dial! : page;
  target.dispatchEvent(pointer(type, id, x, y));
};
/** A finger of the dial on its ring, `degrees` clockwise from the right. */
const ring = (type: string, degrees: number, id = 50) => {
  const angle = (degrees * Math.PI) / 180;
  dialEvent(type, id, 100 + 80 * Math.cos(angle), 100 + 80 * Math.sin(angle));
};
const tapCentre = () => {
  dialEvent('pointerdown', 60, 100, 100);
  dialEvent('pointerup', 60, 100, 100);
};
const role = () => known['dial-name']!.textContent;
const dots = () => known['dial-dots']!.children.map((dot) => dot.classes.has('on'));

describe('the deck', () => {
  it('shows only as a left-hand device', () => {
    expect(known.deck!.hidden).toBe(false);
    deck.apply(config({ mode: 'touchpad' }));
    expect(known.deck!.hidden).toBe(true);
  });

  it('names its tabs and buttons, and marks the buttons that are held', () => {
    expect(tabs().map((t) => t.textContent)).toEqual(['お絵かき', '動画編集', '普段使い']);
    expect(shown().map((b) => b.textContent).filter(Boolean)).toEqual(['元に戻す', 'コピー', 'Shift']);
    expect(shown().map((b) => b.classes.has('hold')).indexOf(true)).toBe(10);
  });

  it('presses a button for as long as it is touched', () => {
    touch(3, 1);
    expect(calls).toEqual(['button 0 3 down']);
    expect(shown()[3]!.classes.has('pressed')).toBe(true);
    // Sliding off it says nothing: the lift is heard wherever it happens.
    page.dispatchEvent(pointer('pointermove', 1, 500, 500));
    lift(1);
    expect(calls).toEqual(['button 0 3 down', 'button 0 3 up']);
    expect(shown()[3]!.classes.has('pressed')).toBe(false);
  });

  it('lets go when the browser cancels the touch', () => {
    touch(3, 1);
    page.dispatchEvent(pointer('pointercancel', 1));
    expect(calls).toEqual(['button 0 3 down', 'button 0 3 up']);
  });

  it('lets go only when the last finger on a button does', () => {
    touch(10, 1);
    touch(10, 2);
    touch(0, 3);
    lift(1);
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 down', 'button 0 0 down']);
    expect(shown()[10]!.classes.has('pressed')).toBe(true);
    lift(2);
    lift(3);
    expect(calls.slice(3)).toEqual(['button 0 10 up', 'button 0 0 up']);
  });

  it('lets go of what a pointer held when it lands again', () => {
    touch(10, 1);
    touch(3, 1);
    lift(1);
    expect(calls).toEqual([
      'button 0 10 down',
      'button 0 10 up',
      'button 0 3 down',
      'button 0 3 up',
    ]);
  });

  it('has nothing to touch where a slot is free', () => {
    touch(1, 1);
    lift(1);
    expect(calls).toEqual([]);
    expect(shown()[1]!.classes.has('pressed')).toBe(false);
  });

  it('keeps a row that is free, unless every row below is free too', () => {
    // The third row of the first layout is free, and the fourth is not.
    expect(shown()).toHaveLength(12);
    tab(1);
    expect(shown()).toHaveLength(9);
    tab(2);
    expect(shown()).toHaveLength(12);
  });
});

describe('the tabs', () => {
  it('let go of what is held before showing another layout', () => {
    touch(10, 1);
    tab(1);
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
    expect(selected()).toBe(1);
    expect(shown()[0]!.textContent).toBe('削除');
    lift(1);
    expect(calls).toHaveLength(2);
    touch(0, 2);
    expect(calls.at(-1)).toBe('button 1 0 down');
  });

  it('keep what is held when the layout shown is tapped', () => {
    touch(10, 1);
    tab(0);
    expect(calls).toEqual(['button 0 10 down']);
  });

  it('are remembered for the next time', () => {
    expect(selected()).toBe(0);
    tab(1);
    expect(saved.get('pocketpad.layout')).toBe('1');
    freshPage();
    const again = make();
    again.apply(config());
    expect(selected()).toBe(1);
    expect(shown()[0]!.textContent).toBe('削除');
    expect(role()).toBe('コマ送り');
  });

  it('start from the first where nothing usable is saved', () => {
    for (const value of ['9', 'x', '', '-1', '1.5']) {
      saved.set('pocketpad.layout', value);
      freshPage();
      make().apply(config());
      expect(selected(), value).toBe(0);
    }
  });

  it('work where nothing can be saved', () => {
    const refuse = () => {
      throw new Error('denied');
    };
    storage = { getItem: refuse, setItem: refuse };
    freshPage();
    make().apply(config());
    expect(selected()).toBe(0);
    tab(2);
    expect(selected()).toBe(2);
  });
});

describe('the dial', () => {
  it('sends its steps for the layout and role shown, and turns its mark', () => {
    ring('pointerdown', 0);
    ring('pointermove', 35);
    expect(calls).toEqual(['dial 0 0 2']);
    expect(known['dial-mark']!.properties['--turn']).toBe('30deg');
    ring('pointermove', 0);
    expect(calls.at(-1)).toBe('dial 0 0 -2');
    expect(known['dial-mark']!.properties['--turn']).toBe('0deg');
  });

  it('goes to the next role on a tap in the centre, and round again', () => {
    expect([role(), dots()]).toEqual(['ズーム', [true, false, false]]);
    tapCentre();
    expect([role(), dots()]).toEqual(['ブラシサイズ', [false, true, false]]);
    ring('pointerdown', 0);
    ring('pointermove', 20);
    ring('pointerup', 20);
    expect(calls).toEqual(['dial 0 1 1']);
    tapCentre();
    tapCentre();
    expect(role()).toBe('ズーム');
  });

  it('keeps the role while the finger stays long in the centre', () => {
    dialEvent('pointerdown', 60, 100, 100);
    time += 501;
    dialEvent('pointerup', 60, 100, 100);
    expect(role()).toBe('ズーム');
  });

  it('remembers the role of each layout', () => {
    tapCentre();
    tab(1);
    expect(role()).toBe('コマ送り');
    tapCentre();
    tab(0);
    expect(role()).toBe('ブラシサイズ');
    tab(1);
    expect(role()).toBe('音量');
  });

  it('stops turning when the tabs take its layout away', () => {
    ring('pointerdown', 0);
    tab(1);
    ring('pointermove', 30);
    expect(calls).toEqual([]);
  });

  it('takes a pointer that lands again, its lift unheard', () => {
    ring('pointerdown', 0, 1);
    ring('pointerdown', 90, 1);
    ring('pointermove', 105, 1);
    expect(calls).toEqual(['dial 0 0 1']);
  });

  it('is free for the next finger once one is cancelled or given up', () => {
    for (const end of [
      () => ring('pointercancel', 0, 1),
      () => deck.lift(1),
      () => deck.snapshot()(),
    ]) {
      calls = [];
      ring('pointerdown', 0, 1);
      end();
      ring('pointermove', 30, 1);
      ring('pointerdown', 0, 2);
      ring('pointermove', 15, 2);
      ring('pointerup', 15, 2);
      expect(calls).toHaveLength(1);
      expect(calls[0]).toMatch(/^dial 0 0 1$/);
    }
  });
});

describe('while the PC is paused', () => {
  beforeEach(() => deck.apply(config({ paused: true })));

  it('sends nothing, and still changes layout', () => {
    touch(3, 1);
    lift(1);
    ring('pointerdown', 0);
    ring('pointermove', 90);
    ring('pointerup', 90);
    tapCentre();
    expect([calls, role()]).toEqual([[], 'ズーム']);
    tab(1);
    expect(selected()).toBe(1);
  });
});

describe('hearing that the PC has let go', () => {
  it('says up for what is held on a pause, and nothing from that finger after', () => {
    touch(10, 1);
    ring('pointerdown', 0);
    deck.apply(config({ paused: true }));
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
    expect(shown()[10]!.classes.has('pressed')).toBe(false);
    deck.apply(config());
    ring('pointermove', 90);
    lift(1);
    expect(calls).toHaveLength(2);
  });

  it('says up for what is held when the layouts change, and shows the new names', () => {
    touch(10, 1);
    const renamed = layouts();
    renamed[0]!.name = '下書き';
    renamed[0]!.buttons[10] = key('Ctrl', true);
    deck.apply(config({ layouts: renamed }));
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
    expect(tabs()[0]!.textContent).toBe('下書き');
    expect(shown()[10]!.textContent).toBe('Ctrl');
    lift(1);
    expect(calls).toHaveLength(2);
  });

  it('keeps what is held and what is shown when the layouts are the same', () => {
    touch(10, 1);
    const before = [...tabs(), ...shown()];
    deck.apply(config());
    const after = [...tabs(), ...shown()];
    expect(after.every((element, i) => element === before[i])).toBe(true);
    expect(calls).toEqual(['button 0 10 down']);
    lift(1);
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
  });

  it('shows the first role where the one chosen is gone', () => {
    tapCentre();
    tapCentre();
    const fewer = layouts();
    fewer[0]!.dial = ['ズーム'];
    deck.apply(config({ layouts: fewer }));
    expect([role(), dots()]).toEqual(['ズーム', [true]]);
  });

  it('says up for each button once, when told to let go', () => {
    touch(10, 1);
    touch(10, 2);
    touch(3, 3);
    deck.letGo();
    expect(calls.slice(3).sort()).toEqual(['button 0 10 up', 'button 0 3 up']);
    lift(1);
    lift(2);
    lift(3);
    expect(calls).toHaveLength(5);
  });
});

describe('a lift that never arrived', () => {
  it('releases what was held at the check, and spares what came since', () => {
    touch(10, 1);
    const release = deck.snapshot();
    touch(3, 2);
    release();
    expect(calls).toEqual(['button 0 10 down', 'button 0 3 down', 'button 0 10 up']);
    lift(1);
    lift(2);
    expect(calls.slice(3)).toEqual(['button 0 3 up']);
  });

  it('spares a finger of the dial that came since', () => {
    ring('pointerdown', 0, 1);
    const release = deck.snapshot();
    ring('pointerup', 0, 1);
    ring('pointerdown', 0, 1);
    release();
    ring('pointermove', 15, 1);
    expect(calls).toEqual(['dial 0 0 1']);
  });

  it('gives up one pointer, as when it turns out to be a palm', () => {
    touch(10, 1);
    touch(3, 2);
    deck.lift(1);
    expect(calls).toEqual(['button 0 10 down', 'button 0 3 down', 'button 0 10 up']);
  });
});

describe('over a lost connection', () => {
  it('forgets what is held without a word, and takes input again', () => {
    touch(10, 1);
    ring('pointerdown', 0);
    deck.apply(config({ paused: true }));
    calls = [];
    deck.apply(config());
    touch(10, 2);
    ring('pointerdown', 0);
    deck.reset();
    expect(calls).toEqual(['button 0 10 down']);
    expect(shown()[10]!.classes.has('pressed')).toBe(false);
    lift(2);
    ring('pointermove', 90);
    expect(calls).toEqual(['button 0 10 down']);
    ring('pointerdown', 0, 7);
    ring('pointermove', 15, 7);
    expect(calls.at(-1)).toBe('dial 0 0 1');
  });
});
