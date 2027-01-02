import { Dial, dialTuning } from './dial';
import { paint } from './face';
import type { ClientConfig, DeckLayout } from './protocol';

export interface DeckActions {
  button(layout: number, slot: number, down: boolean): void;
  dial(layout: number, role: number, steps: number): void;
  dialCenter(layout: number): void;
}

const COLUMNS = 3;

interface Held {
  element: Element;
  layout: number;
  slot: number;
}

/** The left-hand device: the buttons and the dial of the layout the PC has chosen. */
export function createDeck(out: DeckActions) {
  const deck = document.getElementById('deck')!;
  const buttons = document.getElementById('deck-buttons')!;
  const face = document.getElementById('dial')!;
  const roleName = document.getElementById('dial-name')!;
  const roleDots = document.getElementById('dial-dots')!;
  const roleSwitch = document.getElementById('dial-switch')!;
  const mark = document.getElementById('dial-mark')!;

  let layouts: DeckLayout[] = [];
  /** `layouts` as last heard, to tell a change. */
  let heard = '';
  let current = 0;
  /** The role of the dial chosen in each layout. */
  const roles = [0, 0, 0];
  let paused = false;
  /** Pointers resting on a button. */
  const held = new Map<number, Held>();
  /** New for each finger the dial takes, so that a snapshot knows its own. */
  let turning: object | null = null;
  /** How far round the mark is, in degrees. */
  let angle = 0;
  /** The row count and elements of each layout's buttons; all stay in the page. */
  let pages: { rows: number; elements: HTMLElement[] }[] = [];

  const dial = new Dial({
    turn(steps) {
      out.dial(current, roles[current]!, steps);
      angle += steps * dialTuning.stepDegrees;
      mark.style.setProperty('--turn', `${angle}deg`);
    },
    tap() {
      if (layouts[current]!.dialSwitch !== undefined) {
        out.dialCenter(current);
        return;
      }
      roles[current] = (roles[current]! + 1) % layouts[current]!.dial.length;
      showRole();
    },
  });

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
    paint(element, known);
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

  function isCovered(layoutButtons: DeckLayout['buttons'], slot: number): boolean {
    return (
      (slot % COLUMNS > 0 && layoutButtons[slot - 1]?.join === 'right') ||
      (slot >= COLUMNS && layoutButtons[slot - COLUMNS]?.join === 'below')
    );
  }

  /** How many rows to show: the rows that are free at the bottom are left out. */
  function rowCount({ buttons: layoutButtons }: DeckLayout): number {
    const last = layoutButtons.reduce(
      (found, button, slot) =>
        button ? Math.max(found, button.join === 'below' ? slot + COLUMNS : slot) : found,
      -1,
    );
    return Math.ceil((last + 1) / COLUMNS);
  }

  function build(): void {
    pages = layouts.map((layout, index) => {
      const rows = rowCount(layout);
      const elements: HTMLElement[] = [];
      for (let slot = 0; slot < rows * COLUMNS; slot++) {
        if (isCovered(layout.buttons, slot)) continue;
        const element = slotElement(index, slot);
        const row = Math.floor(slot / COLUMNS) + 1;
        const col = (slot % COLUMNS) + 1;
        const rowSpan = layout.buttons[slot]?.join === 'below' ? 2 : 1;
        const colSpan = layout.buttons[slot]?.join === 'right' ? 2 : 1;
        element.style.setProperty(
          'grid-area',
          `${row} / ${col} / ${row + rowSpan} / ${col + colSpan}`,
        );
        elements.push(element);
      }
      return { rows, elements };
    });
    // Hidden rather than replaced on a switch: the lift of a finger still on an
    // element taken out of the page is not heard of.
    buttons.replaceChildren(...pages.flatMap((page) => page.elements));
  }

  function showRole(): void {
    const layout = layouts[current]!;
    const dialRoles = layout.dial;
    paint(roleName, dialRoles[roles[current]!]!);
    if (layout.dialSwitch !== undefined) {
      roleDots.hidden = true;
      roleDots.replaceChildren();
      roleSwitch.hidden = false;
      roleSwitch.textContent = `⇄ ${layout.dialSwitch}`;
      return;
    }
    roleSwitch.hidden = true;
    roleSwitch.textContent = '';
    roleDots.hidden = false;
    roleDots.replaceChildren(
      ...dialRoles.map((_, index) => {
        const dot = document.createElement('span');
        if (index === roles[current]) dot.classList.add('on');
        return dot;
      }),
    );
  }

  function show(): void {
    // The room around the buttons follows the number of rows, so that they grow no taller.
    deck.style.setProperty('--rows', String(pages[current]!.rows));
    pages.forEach((page, index) => {
      for (const element of page.elements) element.hidden = index !== current;
    });
    showRole();
  }

  return {
    apply(config: ClientConfig): void {
      deck.hidden = config.mode !== 'deck';
      // Background changes are handled separately so they never rebuild buttons mid-press.
      const next = JSON.stringify(
        config.layouts.map(({ dial, dialSwitch, buttons: list }) => ({
          dial,
          dialSwitch,
          buttons: list,
        })),
      );
      const changed = next !== heard;
      const switched = config.layout !== current;
      // The PC has let go of everything, but may have taken a press sent before
      // the phone heard of it.
      if (config.paused || changed || switched) letGo();
      paused = config.paused;
      current = config.layout;
      if (changed) {
        heard = next;
        layouts = config.layouts;
        layouts.forEach((layout, index) => {
          if (roles[index]! >= layout.dial.length) roles[index] = 0;
        });
        build();
      }
      if (changed || switched) show();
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
