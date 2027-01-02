import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createDeck } from './deck';
import { retry } from './face';
import { FakeElement as Base } from './fake-element';
import type { ClientConfig, DeckLayout } from './protocol';

class FakeElement extends Base {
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

const roles = (...names: string[]) => names.map((label) => ({ label }));

const layouts = (): DeckLayout[] => [
  {
    dial: roles('ズーム', 'ブラシサイズ', 'スクロール'),
    buttons: slots({ 0: key('元に戻す'), 3: key('コピー'), 10: key('Shift', true) }),
  },
  { dial: roles('コマ送り', '音量'), buttons: slots({ 0: key('削除'), 8: key('末尾へ') }) },
  { dial: roles('音量'), buttons: slots({ 0: key('切り取り'), 11: key('ミュート') }) },
];

const config = (patch: Partial<ClientConfig> = {}) =>
  ({ mode: 'deck', paused: false, layout: 0, layouts: layouts(), ...patch }) as ClientConfig;

let known: Record<string, FakeElement>;
let page: EventTarget;
let calls: string[];
let deck: ReturnType<typeof createDeck>;
let time: number;

/** What the page showed at each word to the PC. */
let shownAtCall: string[];

beforeEach(() => {
  known = Object.fromEntries(
    ['deck', 'deck-buttons', 'dial', 'dial-name', 'dial-dots', 'dial-switch', 'dial-mark'].map(
      (id) => [id, new FakeElement()],
    ),
  );
  page = new EventTarget();
  vi.stubGlobal('addEventListener', page.addEventListener.bind(page));
  vi.stubGlobal('document', {
    getElementById: (id: string) => known[id],
    createElement: (tag: string) => new FakeElement(tag),
    querySelectorAll: (selector: string) =>
      Object.values(known).flatMap((element) => element.withClass(selector.slice(1))),
  });
  time = 1000;
  vi.stubGlobal('performance', { now: () => time });
  calls = [];
  shownAtCall = [];
  deck = newDeck();
  deck.apply(config());
});

/** A deck that has heard nothing from the PC yet. */
const newDeck = () =>
  createDeck({
    button: (layout, slot, down) => {
      calls.push(`button ${layout} ${slot} ${down ? 'down' : 'up'}`);
      shownAtCall.push(shown()[0]!.textContent);
    },
    dial: (layout, role, steps) => calls.push(`dial ${layout} ${role} ${steps}`),
    dialCenter: (layout) => calls.push(`dialCenter ${layout}`),
  });

afterEach(() => vi.unstubAllGlobals());

/** The slots of the layout shown, filled and free. */
const shown = () => known['deck-buttons']!.children.filter((element) => !element.hidden);
const touch = (slot: number, id: number) =>
  shown()[slot]!.dispatchEvent(pointer('pointerdown', id));
const lift = (id: number) => page.dispatchEvent(pointer('pointerup', id));
/** The PC's word that another layout is to be shown. */
const choose = (layout: number, patch: Partial<ClientConfig> = {}) =>
  deck.apply(config({ layout, ...patch }));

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

  it('names its buttons, and marks those that are held', () => {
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
    choose(1);
    expect(shown()).toHaveLength(9);
    choose(2);
    expect(shown()).toHaveLength(12);
  });

  it('tells the page how many rows there are, as the room around them follows', () => {
    const rows = () => known.deck!.properties['--rows'];
    expect(rows()).toBe('4');
    choose(1);
    expect(rows()).toBe('3');
  });
});

describe('another layout chosen on the PC', () => {
  it('is shown once what was held on the last has been let go of', () => {
    touch(10, 1);
    choose(1);
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
    expect(shownAtCall).toEqual(['元に戻す', '元に戻す']);
    expect([shown()[0]!.textContent, role()]).toEqual(['削除', 'コマ送り']);
    lift(1);
    expect(calls).toHaveLength(2);
    touch(0, 2);
    expect(calls.at(-1)).toBe('button 1 0 down');
  });

  it('is the one shown from the start', () => {
    deck = newDeck();
    deck.apply(config({ layout: 2 }));
    expect([shown()[0]!.textContent, role()]).toEqual(['切り取り', '音量']);
  });

  it('keeps every button in the page', () => {
    const before = [...known['deck-buttons']!.children];
    choose(2);
    expect(known['deck-buttons']!.children).toEqual(before);
    known['deck-buttons']!.children.forEach((element, i) => expect(element).toBe(before[i]));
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
    choose(1);
    expect(role()).toBe('コマ送り');
    tapCentre();
    choose(0);
    expect(role()).toBe('ブラシサイズ');
    choose(1);
    expect(role()).toBe('音量');
  });

  it('stops turning when its layout is taken away', () => {
    ring('pointerdown', 0);
    choose(1);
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

  it('sends nothing, and still shows the layout chosen', () => {
    touch(3, 1);
    lift(1);
    ring('pointerdown', 0);
    ring('pointermove', 90);
    ring('pointerup', 90);
    tapCentre();
    expect([calls, role()]).toEqual([[], 'ズーム']);
    choose(1, { paused: true });
    expect(shown()[0]!.textContent).toBe('削除');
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
    renamed[0]!.buttons[10] = key('Ctrl', true);
    deck.apply(config({ layouts: renamed }));
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
    expect(shown()[10]!.textContent).toBe('Ctrl');
    lift(1);
    expect(calls).toHaveLength(2);
  });

  it('keeps what is held and what is shown when the layouts are the same', () => {
    touch(10, 1);
    const before = shown();
    deck.apply(config());
    const after = shown();
    expect(after.every((element, i) => element === before[i])).toBe(true);
    expect(calls).toEqual(['button 0 10 down']);
    lift(1);
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
  });

  it('shows the first role where the one chosen is gone', () => {
    tapCentre();
    tapCentre();
    const fewer = layouts();
    fewer[0]!.dial = roles('ズーム');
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

describe('images', () => {
  const [ONE, TWO, THREE] = ['1'.repeat(32), '2'.repeat(32), '3'.repeat(32)];
  const pictured = () => {
    const found = layouts();
    found[0]!.buttons[0] = { label: '元に戻す', hold: false, image: ONE };
    found[0]!.dial = [
      { label: 'ズーム', image: TWO },
      { label: 'ブラシサイズ', image: THREE },
      { label: 'スクロール' },
    ];
    return found;
  };
  const dialName = () => known['dial-name']!;

  beforeEach(() => deck.apply(config({ layouts: pictured() })));

  it('are on the button, which keeps its name', () => {
    expect(shown()[0]!.picture!.src).toBe(`/images/${ONE}`);
    expect(shown()[0]!.textContent).toBe('元に戻す');
    expect(shown()[3]!.children).toEqual([]);
  });

  it('change on the dial with its role', () => {
    expect(dialName().picture!.src).toBe(`/images/${TWO}`);
    tapCentre();
    expect(dialName().picture!.src).toBe(`/images/${THREE}`);
    tapCentre();
    expect([dialName().picture, role()]).toEqual([undefined, 'スクロール']);
    expect(dialName().classes.has('pictured')).toBe(false);
  });

  it('that arrive late are not shown over another role', () => {
    const late = dialName().picture!;
    tapCentre();
    late.arrive();
    expect(dialName().classes.has('pictured')).toBe(false);
    dialName().picture!.arrive();
    expect(dialName().classes.has('pictured')).toBe(true);
    // Back to the first, whose image has arrived by now.
    tapCentre();
    tapCentre();
    expect([role(), dialName().classes.has('pictured')]).toEqual(['ズーム', true]);
  });

  const fail = (element: Base) => element.picture!.dispatchEvent(new Event('error'));

  it('that failed are asked for again on the button held, which stays pressed', () => {
    const button = shown()[0]!;
    fail(button);
    // A config of the same layouts asks for nothing by itself.
    deck.apply(config({ layouts: pictured() }));
    expect(button.picture).toBeUndefined();
    touch(0, 1);
    retry();
    expect(shown()[0]).toBe(button);
    expect(button.picture!.src).toBe(`/images/${ONE}`);
    expect(button.classes.has('pressed')).toBe(true);
    expect(calls).toEqual(['button 0 0 down']);
    lift(1);
    expect(calls).toEqual(['button 0 0 down', 'button 0 0 up']);
  });

  it('that failed on a role left since do not bring its name back', () => {
    fail(dialName());
    tapCentre();
    retry();
    expect([role(), dialName().picture!.src]).toEqual(['ブラシサイズ', `/images/${THREE}`]);
  });

  it('that are changed make the buttons anew, once what was held has been let go of', () => {
    touch(10, 1);
    const before = shown()[0];
    const changed = pictured();
    changed[0]!.buttons[0]!.image = TWO;
    deck.apply(config({ layouts: changed }));
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
    expect(shown()[0]).not.toBe(before);
    expect(shown()[0]!.picture!.src).toBe(`/images/${TWO}`);
  });
});

describe('joined buttons', () => {
  it('places right and below joined buttons with grid-area and omits covered slots', () => {
    const joined = layouts();
    joined[0]!.buttons = slots({
      0: { label: '横長', hold: false, join: 'right' },
      2: { label: '縦長', hold: false, join: 'below' },
      6: key('左下'),
    });
    deck.apply(config({ layouts: joined }));
    const visible = shown();
    expect(visible.map((el) => el.properties['grid-area'])).toEqual([
      '1 / 1 / 2 / 3', // slot 0 spans cols 1..3 (slot 1 omitted)
      '1 / 3 / 3 / 4', // slot 2 spans rows 1..3 (slot 5 omitted)
      '2 / 1 / 3 / 2', // slot 3
      '2 / 2 / 3 / 3', // slot 4
      '3 / 1 / 4 / 2', // slot 6
      '3 / 2 / 4 / 3', // slot 7
      '3 / 3 / 4 / 4', // slot 8
    ]);
    expect(visible).toHaveLength(7);
    expect(known.deck!.properties['--rows']).toBe('3');
    // Origin slot numbers are sent on touch.
    visible[0]!.dispatchEvent(pointer('pointerdown', 1));
    visible[1]!.dispatchEvent(pointer('pointerdown', 2));
    expect(calls).toEqual(['button 0 0 down', 'button 0 2 down']);
  });

  it('keeps the bottom row when a below-joined button reaches into it', () => {
    const joined = layouts();
    joined[0]!.buttons = slots({ 6: { label: '下へ', hold: false, join: 'below' } });
    deck.apply(config({ layouts: joined }));
    expect(known.deck!.properties['--rows']).toBe('4');
    const tall = shown().find((el) => el.textContent === '下へ')!;
    expect(tall.properties['grid-area']).toBe('3 / 1 / 5 / 2');
  });

  it('rebuilds when join changes but keeps elements and held presses on background-only changes', () => {
    touch(0, 1);
    const before = shown()[0]!;
    const bgChanged = layouts();
    bgChanged[0]!.background = 'a'.repeat(32);
    deck.apply(config({ layouts: bgChanged }));
    expect(shown()[0]).toBe(before);
    expect(before.classes.has('pressed')).toBe(true);
    expect(calls).toEqual(['button 0 0 down']);

    bgChanged[0]!.buttons[0] = { label: '元に戻す', hold: false, join: 'right' };
    deck.apply(config({ layouts: bgChanged }));
    expect(calls).toEqual(['button 0 0 down', 'button 0 0 up']);
    expect(shown()[0]).not.toBe(before);
    expect(shown()[0]!.properties['grid-area']).toBe('1 / 1 / 2 / 3');
  });
});

describe('dial centre layout switching', () => {
  it('shows dial-switch instead of dots and sends dialCenter on tap when dialSwitch is set', () => {
    expect(known['dial-dots']!.hidden).toBe(false);
    expect(known['dial-switch']!.hidden).toBe(true);

    const switching = layouts();
    switching[0]!.dialSwitch = '動画編集';
    deck.apply(config({ layouts: switching }));
    expect(known['dial-dots']!.hidden).toBe(true);
    expect(known['dial-switch']!.hidden).toBe(false);
    expect(known['dial-switch']!.textContent).toBe('⇄ 動画編集');
    expect(role()).toBe('ズーム');

    // Tapping the centre notifies PC instead of cycling role.
    tapCentre();
    expect(calls).toEqual(['dialCenter 0']);
    expect(role()).toBe('ズーム');

    // Dragging from centre out to ring still turns without sending dialCenter.
    calls = [];
    dialEvent('pointerdown', 61, 100, 100);
    ring('pointermove', 0, 61);
    ring('pointermove', 30, 61);
    ring('pointerup', 30, 61);
    expect(calls).toEqual(['dial 0 0 2']);
  });

  it('updates dial-switch and releases held buttons when dialSwitch changes', () => {
    touch(10, 1);
    const updated = layouts();
    updated[0]!.dialSwitch = '次の配置';
    deck.apply(config({ layouts: updated }));
    expect(calls).toEqual(['button 0 10 down', 'button 0 10 up']);
    expect(known['dial-switch']!.textContent).toBe('⇄ 次の配置');

    const cleared = layouts();
    deck.apply(config({ layouts: cleared }));
    expect(known['dial-dots']!.hidden).toBe(false);
    expect(known['dial-switch']!.hidden).toBe(true);
    expect(known['dial-switch']!.textContent).toBe('');
  });
});

