import { beforeEach, describe, expect, it } from 'vitest';
import { createPalmFilter } from './palm';
import { Button, ButtonState } from './protocol';
import { TouchpadMachine, defaultTuning } from './touchpad';

const LIMIT = defaultTuning.palmContactPx;
const tablet = { width: 820, height: 1180 };
const phone = { width: 390, height: 844 };

let cancelled: number[];
let screen: { width: number; height: number };
let filter: ReturnType<typeof createPalmFilter>;

beforeEach(() => {
  cancelled = [];
  screen = { ...tablet };
  filter = createPalmFilter((id) => cancelled.push(id), screen);
  filter.setMode('auto');
});

/** A pointer event of a finger whose contact is `width` by `height`. */
const pointer = (pointerId: number, width = 20, height = width, x = 100, y = 200) => ({
  pointerId,
  pointerType: 'touch',
  clientX: x,
  clientY: y,
  width,
  height,
});

/** A Touch, which reports radii, and numbers fingers in its own way. */
const touch = (identifier: number, radiusX: number, radiusY = radiusX, x = 100, y = 200) => ({
  identifier,
  clientX: x,
  clientY: y,
  radiusX,
  radiusY,
});

describe('which touches are palms', () => {
  it('is one whose longer side reaches the limit as it lands', () => {
    expect(LIMIT).toBe(135);
    expect(filter.down(pointer(1, LIMIT - 1))).toBe(true);
    expect(filter.down(pointer(2, LIMIT, 20))).toBe(false);
    expect(filter.down(pointer(3, 20, LIMIT))).toBe(false);
    expect(cancelled).toEqual([]);
  });

  it('is no finger as an iPad Air 4 measures them', () => {
    // Moving, tapping, and a thumb laid flat as it lands and at its broadest.
    for (const size of [62.4, 83.2, 104, 124.8]) {
      expect(filter.down(pointer(1, size)), `${size}`).toBe(true);
      filter.move(pointer(1, size));
    }
    filter.down(pointer(1, 104));
    filter.move(pointer(1, 124.8));
    expect(cancelled).toEqual([]);
    for (const size of [145.6, 187.1]) {
      expect(filter.down(pointer(2, size)), `${size}`).toBe(false);
    }
  });

  it('is never a mouse or a pen', () => {
    for (const pointerType of ['mouse', 'pen']) {
      expect(filter.down({ ...pointer(1, 200), pointerType })).toBe(true);
      filter.move({ ...pointer(1, 200), pointerType });
    }
    expect(cancelled).toEqual([]);
  });

  it('is judged on a tablet only when left to the phone', () => {
    for (const [mode, size, ignored] of [
      ['auto', tablet, true],
      ['auto', phone, false],
      ['auto', { width: 844, height: 390 }, false],
      ['auto', { width: 1180, height: 820 }, true],
      ['auto', { width: 600, height: 960 }, true],
      ['auto', { width: 599, height: 960 }, false],
      ['on', phone, true],
      ['off', tablet, false],
    ] as const) {
      filter.setMode(mode);
      Object.assign(screen, size);
      expect(filter.down(pointer(1, 150)), `${mode} ${size.width}x${size.height}`).toBe(!ignored);
      filter.up(pointer(1));
    }
  });

  it('is none until the PC says that palms are to be judged', () => {
    filter = createPalmFilter((id) => cancelled.push(id), screen);
    expect(filter.down(pointer(1, 150))).toBe(true);
  });

  it('is cancelled once if it grows past the limit later', () => {
    expect(filter.down(pointer(1, 30))).toBe(true);
    filter.move(pointer(1, 40));
    expect(cancelled).toEqual([]);
    filter.move(pointer(1, LIMIT));
    filter.move(pointer(1, 150));
    expect(cancelled).toEqual([1]);
  });

  it('stays one however small it gets', () => {
    expect(filter.down(pointer(1, 150))).toBe(false);
    filter.move(pointer(1, 10));
    expect(cancelled).toEqual([]);
    expect(filter.touchesEnded([], [touch(7, 5)])).toBe(false);
    // Bound to the pointer by the next touch event.
    filter.touch([touch(7, 5)]);
    expect(filter.touchesEnded([], [touch(7, 5)])).toBe(true);
  });

  it('is judged anew when an id comes again', () => {
    filter.down(pointer(1, 150));
    filter.up(pointer(1));
    expect(filter.down(pointer(1, 30))).toBe(true);
    filter.move(pointer(1, 150));
    expect(cancelled).toEqual([1]);
  });
});

describe('a size that only the touch events report', () => {
  for (const nothing of [0, 1]) {
    it(`is read when the pointer event says ${nothing}`, () => {
      // The pointer event comes first, and is let through at once.
      expect(filter.down(pointer(5, nothing))).toBe(true);
      expect(cancelled).toEqual([]);
      filter.touch([touch(900, LIMIT / 2, 10)]);
      expect(cancelled).toEqual([5]);
    });
  }

  it('cancels one that grows, and only the one that did', () => {
    filter.down(pointer(5, 1, 1, 100, 200));
    filter.touch([touch(0, 10, 10, 100, 200)]);
    filter.down(pointer(6, 1, 1, 400, 500));
    filter.touch([touch(1, 10, 10, 400, 500)]);
    // Found again by their identifiers, wherever they have moved to.
    filter.move(pointer(5, 1, 1, 300, 300));
    filter.touch([touch(1, 70, 20, 420, 520), touch(0, 12, 12, 300, 300)]);
    expect(cancelled).toEqual([6]);
  });

  it('is used when the touch event comes first', () => {
    filter.touch([touch(0, 70)]);
    expect(filter.down(pointer(5, 1))).toBe(false);
    expect(cancelled).toEqual([]);
  });

  it('is not used over a size the pointer event did report', () => {
    filter.down(pointer(5, 30));
    filter.touch([touch(0, 80)]);
    expect(cancelled).toEqual([]);
  });

  it('leaves a finger of unknown size a normal one', () => {
    expect(filter.down(pointer(5, 1))).toBe(true);
    filter.touch([{ identifier: 0, clientX: 100, clientY: 200 } as never]);
    filter.touch([touch(0, 0.5)]);
    expect(cancelled).toEqual([]);
  });

  it('is not taken from a stylus, nor from a touch somewhere else', () => {
    filter.down(pointer(5, 1));
    filter.touch([{ ...touch(0, 80), touchType: 'stylus' }]);
    filter.touch([touch(1, 80, 80, 500, 600)]);
    expect(cancelled).toEqual([]);
  });

  it('is forgotten with the touch, before its identifier is used again', () => {
    filter.touch([touch(0, 80)]);
    filter.touchesEnded([touch(0, 80)], []);
    expect(filter.down(pointer(5, 1))).toBe(true);
    filter.touch([touch(0, 10)]);
    expect(cancelled).toEqual([]);
  });

  it('is not looked at while palms are not judged', () => {
    Object.assign(screen, phone);
    filter.down(pointer(5, 1));
    filter.touch([touch(0, 80)]);
    filter.move(pointer(5, 150));
    expect(cancelled).toEqual([]);
  });
});

/** Lost lifts are looked for once no finger is left, and a palm is no finger. */
describe('whether any finger is left', () => {
  it('is not while only palms remain', () => {
    filter.down(pointer(1, 150, 150, 100, 200));
    filter.touch([touch(10, 75, 75, 100, 200)]);
    filter.down(pointer(2, 20, 20, 400, 500));
    filter.touch([touch(11, 10, 10, 400, 500)]);
    const palm = touch(10, 75);
    const finger = touch(11, 10);
    filter.up(pointer(2));
    expect(filter.touchesEnded([finger], [palm])).toBe(true);
    expect(filter.touchesEnded([palm], [finger])).toBe(false);
  });

  it('counts a palm known by either size', () => {
    filter.down(pointer(1, 1));
    filter.touch([touch(10, 75)]);
    expect(filter.touchesEnded([touch(11, 10)], [touch(10, 75)])).toBe(true);
  });

  it('is when nothing is down, judged or not', () => {
    expect(filter.touchesEnded([touch(10, 75)], [])).toBe(true);
    filter.setMode('off');
    expect(filter.touchesEnded([touch(10, 75)], [])).toBe(true);
  });

  it('is while palms are not judged, however broad the rest is', () => {
    Object.assign(screen, phone);
    filter.down(pointer(1, 150));
    filter.touch([touch(10, 75)]);
    expect(filter.touchesEnded([], [touch(10, 75)])).toBe(false);
  });
});

/** As main.ts wires them: a palm never reaches the pad, and a late one is cancelled. */
describe('a palm and the pad', () => {
  let events: string[];
  let pad: TouchpadMachine;
  let t: number;

  beforeEach(() => {
    events = [];
    t = 0;
    pad = new TouchpadMachine({
      move: (dx, dy) => events.push(`move ${dx} ${dy}`),
      scroll: (dx, dy) => events.push(`scroll ${dx} ${dy}`),
      button: (b, s) =>
        events.push(
          `button ${b === Button.Left ? 'left' : 'other'} ${s === ButtonState.Down ? 'down' : 'up'}`,
        ),
    });
    filter = createPalmFilter((id) => pad.cancel(id, t), screen);
    filter.setMode('auto');
  });

  const down = (id: number, x: number, size = 20) => {
    const event = pointer(id, size, size, x, 200);
    if (filter.down(event)) pad.down(id, x, 200, (t += 10));
  };
  const move = (id: number, x: number, size = 20) => {
    filter.move(pointer(id, size, size, x, 200));
    pad.move(id, x, 200, (t += 10));
  };
  const up = (id: number) => {
    filter.up(pointer(id));
    pad.up(id, (t += 10));
  };

  it('is as if it were not there when it lands broad', () => {
    down(9, 500, 150);
    down(1, 100);
    move(1, 110);
    move(9, 560, 150);
    up(1);
    down(2, 100);
    up(2);
    pad.tick(t + 1000);
    // No scroll, and the tap beside it clicks left, not right.
    expect(events).toEqual(['move 10 0', 'button left down', 'button left up']);
    up(9);
    expect(events).toHaveLength(3);
  });

  it('that grows leaves the cursor to the finger that had not scrolled yet', () => {
    down(1, 100);
    move(1, 110);
    down(9, 500, 30);
    move(9, 501, 150);
    move(1, 130);
    move(9, 560, 150);
    up(1);
    up(9);
    pad.tick(t + 1000);
    expect(events).toEqual(['move 10 0', 'move 20 0']);
  });

  it('that grows alone clicks nothing, and the next finger works', () => {
    down(9, 500, 30);
    move(9, 501, 150);
    up(9);
    pad.tick((t += 1000));
    expect(events).toEqual([]);
    down(1, 100);
    up(1);
    expect(events).toEqual(['button left down']);
  });

  it('that grows after scrolling ends the scroll, until the finger is lifted', () => {
    down(9, 500, 30);
    down(1, 100);
    move(1, 120);
    expect(events).toEqual(['scroll 10 0']);
    move(9, 500, 150);
    move(1, 140);
    up(1);
    expect(events).toEqual(['scroll 10 0']);
    // The palm still rests there.
    down(2, 100);
    move(2, 110);
    expect(events).toEqual(['scroll 10 0', 'move 10 0']);
  });
});
