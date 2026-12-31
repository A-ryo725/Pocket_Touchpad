import { Dial, dialTuning } from './dial';
import type { ClientConfig, DeckLayout } from './protocol';

export interface DeckActions {
  button(layout: number, slot: number, down: boolean): void;
  dial(layout: number, role: number, steps: number): void;
}

const LAYOUT_KEY = 'pocketpad.layout';
const COLUMNS = 3;

interface Held {
  element: Element;
  layout: number;
  slot: number;
}

/** The left-hand device: tabs for its layouts, their buttons and the dial. */
export function createDeck(out: DeckActions, storage: Pick<Storage, 'getItem' | 'setItem'>) {
  const deck = document.getElementById('deck')!;
  const tabs = document.getElementById('deck-tabs')!;
  const buttons = document.getElementById('deck-buttons')!;
  const face = document.getElementById('dial')!;
  const roleName = document.getElementById('dial-name')!;
  const roleDots = document.getElementById('dial-dots')!;
  const mark = document.getElementById('dial-mark')!;

  let layouts: DeckLayout[] = [];
  /** `layouts` as last heard, to tell a change. */
  let heard = '';
  let current = saved();
  /** The role of the dial chosen in each layout. */
  const roles = [0, 0, 0];
  let paused = false;
  /** Pointers resting on a button. */
  const held = new Map<number, Held>();
  /** New for each finger the dial takes, so that a snapshot knows its own. */
  let turning: object | null = null;
  /** How far round the mark is, in degrees. */
  let angle = 0;
  /** The elements of each layout's buttons; all stay in the page. */
  let pages: HTMLElement[][] = [];

  const dial = new Dial({
    turn(steps) {
      out.dial(current, roles[current]!, steps);
      angle += steps * dialTuning.stepDegrees;
      mark.style.setProperty('--turn', `${angle}deg`);
    },
    tap() {
      roles[current] = (roles[current]! + 1) % layouts[current]!.dial.length;
      showRole();
    },
  });

  function saved(): number {
    try {
      return Math.max(0, ['0', '1', '2'].indexOf(storage.getItem(LAYOUT_KEY) ?? ''));
    } catch {
      return 0;
    }
  }

  function release(pointerId: number): void {
    const pointer = held.get(pointerId);
    if (!pointer) return;
    held.delete(pointerId);
    // Another finger may be on the same button.
    if ([...held.values()].some((other) => other.element === pointer.element)) return;
    pointer.element.classList.remove('pressed');
    out.button(pointer.layout, pointer.slot, false);
  }

  function dropDial(): void {
    if (dial.pointer !== null) dial.cancel(dial.pointer);
  }

  /**
   * Gives up one pointer, releasing what only it held. Also for one that lands
   * again, which has lifted whether or not that was heard.
   */
  function lift(pointerId: number): void {
    release(pointerId);
    dial.cancel(pointerId);
  }

  /** Lets go of everything held and says so. */
  function letGo(): void {
    for (const pointerId of [...held.keys()]) release(pointerId);
    dropDial();
  }

  // On the window, so the release arrives even if the finger has left the button.
  addEventListener('pointerup', (event) => {
    release(event.pointerId);
    dial.up(event.pointerId, performance.now());
  });
  addEventListener('pointercancel', (event) => lift(event.pointerId));
  addEventListener('pointermove', (event) => {
    dial.move(event.pointerId, event.clientX, event.clientY);
  });

  face.addEventListener('pointerdown', (event) => {
    if (paused) return;
    lift(event.pointerId);
    const { left, top, width, height } = face.getBoundingClientRect();
    const circle = { x: left + width / 2, y: top + height / 2, radius: width / 2 };
    const { pointerId, clientX, clientY } = event;
    if (dial.down(pointerId, clientX, clientY, circle, performance.now())) turning = {};
  });

  function slotElement(layout: number, slot: number): HTMLElement {
    const known = layouts[layout]!.buttons[slot];
    // A free slot has nothing to touch.
    if (!known) return document.createElement('div');
    const element = document.createElement('button');
    element.type = 'button';
    element.textContent = known.label;
    if (known.hold) element.classList.add('hold');
    element.addEventListener('pointerdown', (event) => {
      if (paused) return;
      lift(event.pointerId);
      held.set(event.pointerId, { element, layout, slot });
      element.classList.add('pressed');
      // Every finger presses: the first may have landed while disconnected.
      out.button(layout, slot, true);
    });
    return element;
  }

  /** How many slots to show: the rows that are free at the bottom are left out. */
  function used({ buttons }: DeckLayout): number {
    const last = buttons.reduce((found, button, slot) => (button ? slot : found), -1);
    return Math.ceil((last + 1) / COLUMNS) * COLUMNS;
  }

  function build(): void {
    tabs.replaceChildren(
      ...layouts.map(({ name }, index) => {
        const element = document.createElement('button');
        element.type = 'button';
        element.textContent = name;
        element.addEventListener('pointerdown', () => select(index));
        return element;
      }),
    );
    pages = layouts.map((layout, index) =>
      Array.from({ length: used(layout) }, (_, slot) => slotElement(index, slot)),
    );
    // Hidden rather than replaced on a switch: the lift of a finger still on an
    // element taken out of the page is not heard of.
    buttons.replaceChildren(...pages.flat());
  }

  function showRole(): void {
    const names = layouts[current]!.dial;
    roleName.textContent = names[roles[current]!]!;
    roleDots.replaceChildren(
      ...names.map((_, index) => {
        const dot = document.createElement('span');
        if (index === roles[current]) dot.classList.add('on');
        return dot;
      }),
    );
  }

  function show(): void {
    [...tabs.children].forEach((tab, index) => tab.classList.toggle('selected', index === current));
    pages.forEach((page, index) => {
      for (const element of page) element.hidden = index !== current;
    });
    showRole();
  }

  function select(index: number): void {
    if (index === current) return;
    // What is held belongs to the layout being left.
    letGo();
    current = index;
    try {
      storage.setItem(LAYOUT_KEY, String(index));
    } catch {
      // It starts from the first next time.
    }
    show();
  }

  return {
    apply(config: ClientConfig): void {
      deck.hidden = config.mode !== 'deck';
      const next = JSON.stringify(config.layouts);
      const changed = next !== heard;
      // The PC has let go of everything, but may have taken a press sent before
      // the phone heard of it.
      if (config.paused || changed) letGo();
      paused = config.paused;
      if (!changed) return;
      heard = next;
      layouts = config.layouts;
      layouts.forEach((layout, index) => {
        if (roles[index]! >= layout.dial.length) roles[index] = 0;
      });
      build();
      show();
    },
    letGo,
    lift,
    /** What is held now; the function returned lets go of what still is. */
    snapshot(): () => void {
      const taken = [...held];
      const finger = turning;
      return () => {
        for (const [pointerId, pointer] of taken) {
          if (held.get(pointerId) === pointer) release(pointerId);
        }
        if (turning === finger) dropDial();
      };
    },
    /** A lost connection has released everything: nothing is sent. */
    reset(): void {
      for (const { element } of held.values()) element.classList.remove('pressed');
      held.clear();
      dropDial();
      paused = false;
    },
  };
}
