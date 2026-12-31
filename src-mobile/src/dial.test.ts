import { describe, expect, test } from 'vitest';
import { Dial, dialTuning, type Circle } from './dial';

const circle: Circle = { x: 100, y: 100, radius: 100 };

/** A point of the dial: degrees run clockwise from the right, as the screen has it. */
function at(degrees: number, distance = 70): [number, number] {
  const radians = (degrees * Math.PI) / 180;
  return [
    circle.x + distance * Math.cos(radians),
    circle.y + distance * Math.sin(radians),
  ];
}

function setup() {
  const turns: number[] = [];
  let taps = 0;
  const dial = new Dial({ turn: (steps) => turns.push(steps), tap: () => taps++ });
  return {
    dial,
    turns,
    total: () => turns.reduce((sum, steps) => sum + steps, 0),
    taps: () => taps,
    down: (point: [number, number], id = 1, now = 0) => dial.down(id, ...point, circle, now),
    move: (point: [number, number], id = 1) => dial.move(id, ...point),
  };
}

describe('turning', () => {
  test.each([
    [5, 24],
    [-5, -24],
    [1, 24],
    [-1, -24],
  ])('a full turn in moves of %i degrees is %i steps, wherever it starts', (by, steps) => {
    for (let start = 0; start < 360; start += 7) {
      const t = setup();
      t.down(at(start));
      for (let turned = by; Math.abs(turned) <= 360; turned += by) t.move(at(start + turned));
      expect(t.total(), `from ${start}`).toBe(steps);
      expect(t.turns).not.toContain(0);
    }
  });

  test('going over 0 degrees does not turn it back', () => {
    const t = setup();
    t.down(at(350));
    t.move(at(20));
    expect(t.turns).toEqual([2]);
    t.move(at(350));
    expect(t.turns).toEqual([2, -2]);
  });

  test('a step takes 15 degrees', () => {
    const t = setup();
    t.down(at(0));
    t.move(at(14));
    expect(t.turns).toEqual([]);
    t.move(at(15));
    expect(t.turns).toEqual([1]);
  });

  test('a turn undone before the first step is nothing', () => {
    const t = setup();
    t.down(at(0));
    t.move(at(14));
    t.move(at(0));
    t.move(at(-14));
    expect(t.turns).toEqual([]);
  });
});

describe('where the finger is', () => {
  test.each([
    [201, 100],
    [0, 0],
    [200, 0],
    [0, 200],
    [200, 200],
  ])('a touch at %i, %i misses the circle', (x, y) => {
    const t = setup();
    expect(t.down([x, y])).toBe(false);
    expect(t.dial.pointer).toBeNull();
    t.move(at(90));
    expect(t.turns).toEqual([]);
  });

  test('a finger that started turning goes on outside the circle', () => {
    const t = setup();
    expect(t.down(at(0))).toBe(true);
    t.move(at(30, 250));
    expect(t.turns).toEqual([2]);
  });

  test('a finger leaving the centre counts from where it left, and is no tap', () => {
    const t = setup();
    t.down([100, 100]);
    t.move(at(90));
    expect(t.turns).toEqual([]);
    t.move(at(105));
    expect(t.turns).toEqual([1]);
    t.dial.up(1, 100);
    expect(t.taps()).toBe(0);
  });

  test('a finger back in the centre after leaving it is no tap', () => {
    const t = setup();
    t.down([100, 100]);
    t.move(at(0));
    t.move([100, 100]);
    t.dial.up(1, 100);
    expect(t.taps()).toBe(0);
  });

  test('a straight way through the centre turns nothing', () => {
    const t = setup();
    t.down(at(0));
    for (let x = 160; x >= 30; x -= 10) t.move([x, 100]);
    expect(t.turns).toEqual([]);
    t.move(at(195));
    expect(t.turns).toEqual([1]);
  });

  test('nor does one so fast that nothing is reported inside the centre', () => {
    const t = setup();
    t.down(at(0));
    t.move(at(180));
    expect(t.turns).toEqual([]);
    t.move(at(195));
    expect(t.turns).toEqual([1]);
  });
});

describe('tapping the centre', () => {
  test.each([
    [499, 1],
    [500, 1],
    [501, 0],
  ])('lifted after %i ms: %i taps', (held, taps) => {
    const t = setup();
    t.down([110, 100], 1, 1000);
    t.dial.up(1, 1000 + held);
    expect(t.taps()).toBe(taps);
    expect(t.turns).toEqual([]);
  });

  test('a finger moving within the centre still taps', () => {
    const t = setup();
    t.down([80, 100]);
    t.move([120, 100]);
    t.dial.up(1, 100);
    expect(t.taps()).toBe(1);
  });

  test('a finger on the ring does not tap', () => {
    const t = setup();
    t.down(at(0));
    t.dial.up(1, 100);
    expect(t.taps()).toBe(0);
  });

  test('a cancelled finger does not tap', () => {
    const t = setup();
    t.down([100, 100]);
    t.dial.cancel(1);
    t.dial.up(1, 100);
    expect(t.taps()).toBe(0);
    expect(t.dial.pointer).toBeNull();
  });
});

describe('one finger at a time', () => {
  test('a second finger is refused and the first goes on', () => {
    const t = setup();
    t.down(at(0));
    expect(t.down([100, 100], 2)).toBe(false);
    t.move(at(90), 2);
    t.dial.up(2, 100);
    t.dial.cancel(2);
    expect(t.turns).toEqual([]);
    expect(t.taps()).toBe(0);
    expect(t.dial.pointer).toBe(1);
    t.move(at(30));
    expect(t.turns).toEqual([2]);
  });

  test('after a lift the next finger is taken, with nothing left over', () => {
    const t = setup();
    t.down(at(0));
    t.move(at(14));
    t.dial.up(1, 100);
    expect(t.dial.pointer).toBeNull();
    expect(t.down(at(0), 2)).toBe(true);
    t.move(at(1), 2);
    expect(t.turns).toEqual([]);
  });
});

test('the step is taken from the tuning', () => {
  const turns: number[] = [];
  const dial = new Dial(
    { turn: (steps) => turns.push(steps), tap: () => {} },
    { ...dialTuning, stepDegrees: 45 },
  );
  dial.down(1, ...at(0), circle, 0);
  dial.move(1, ...at(90));
  expect(turns).toEqual([2]);
});
