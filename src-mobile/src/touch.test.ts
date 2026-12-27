import { beforeEach, describe, expect, it } from 'vitest';
import { TouchPhase } from './protocol';
import { createTouch } from './touch';

const Up = TouchPhase.Up;
const Down = TouchPhase.Down;
const Move = TouchPhase.Move;
const Cancel = TouchPhase.Cancel;
let frame = { left: 100, top: 50, width: 800, height: 450 };
const at = (clientX: number, clientY: number, pointerId = 1) =>
  ({ pointerId, clientX, clientY }) as PointerEvent;

let sent: number[][];
let reads: number;
let touch: ReturnType<typeof createTouch>;

beforeEach(() => {
  frame = { left: 100, top: 50, width: 800, height: 450 };
  sent = [];
  reads = 0;
  touch = createTouch(
    () => (reads++, frame),
    (...sample) => sent.push(sample),
  );
});

/** Id and phase of all that was sent. */
const told = () => sent.map(([id, phase]) => [id, phase]);

describe('where a finger is', () => {
  it('maps the picture to the whole range', () => {
    touch.down(at(100, 50));
    touch.move(at(900, 500));
    touch.up(at(500, 275));
    expect(sent).toEqual([
      [0, Down, 0, 0],
      [0, Move, 65535, 65535],
      [0, Up, 32768, 32768],
    ]);
  });

  it('sends nothing for a finger that started in the margin, even once inside', () => {
    for (const [x, y] of [
      [99, 275],
      [901, 275],
      [500, 49],
      [500, 501],
    ] as const) {
      touch.down(at(x, y));
      touch.move(at(500, 275));
      touch.up(at(500, 275));
      touch.down(at(x, y));
      touch.cancel(1);
    }
    expect(sent).toEqual([]);
  });

  it('holds a finger that leaves the picture at its edge', () => {
    touch.down(at(500, 275));
    touch.move(at(950, 20));
    touch.move(at(20, 900));
    touch.up(at(2000, 275));
    expect(sent.slice(1)).toEqual([
      [0, Move, 65535, 0],
      [0, Move, 0, 65535],
      [0, Up, 65535, 32768],
    ]);
  });

  it('follows the picture as it is at each event', () => {
    touch.down(at(500, 275));
    frame = { left: 0, top: 0, width: 1000, height: 1000 };
    touch.move(at(500, 250));
    expect(sent.at(-1)).toEqual([0, Move, 32768, 16384]);
  });

  it('asks for the picture once an event, and not at all for a finger that is not down', () => {
    touch.down(at(500, 275));
    expect(reads).toBe(1);
    touch.move(at(510, 275));
    expect(reads).toBe(2);
    touch.move(at(510, 275, 7));
    touch.up(at(510, 275, 7));
    expect(reads).toBe(2);
  });
});

describe('which finger is which', () => {
  const press = (pointerId: number) => touch.down(at(500, 275, pointerId));
  const lift = (pointerId: number) => touch.up(at(500, 275, pointerId));

  it('takes the lowest number free, and uses a lifted one again', () => {
    press(11);
    press(12);
    press(13);
    lift(12);
    lift(11);
    press(14);
    press(15);
    press(16);
    expect(sent.filter(([, phase]) => phase === Down).map(([id]) => id)).toEqual([
      0, 1, 2, 0, 1, 3,
    ]);
  });

  it('ignores an eleventh finger until one of the ten has lifted', () => {
    for (let pointerId = 1; pointerId <= 10; pointerId++) press(pointerId);
    press(11);
    touch.move(at(510, 275, 11));
    lift(11);
    expect(sent.map(([id]) => id)).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    lift(4);
    lift(11);
    press(12);
    expect(told().slice(10)).toEqual([
      [3, Up],
      [3, Down],
    ]);
  });

  it('lets the others go on when one of them lifts', () => {
    press(1);
    press(2);
    lift(1);
    touch.move(at(520, 275, 2));
    expect(told()).toEqual([
      [0, Down],
      [1, Down],
      [0, Up],
      [1, Move],
    ]);
  });

  it('cancels only the finger named, where it was last, and then ignores it', () => {
    press(1);
    press(2);
    touch.move(at(900, 500, 1));
    touch.cancel(1);
    touch.cancel(1);
    touch.cancel(9);
    touch.move(at(500, 275, 1));
    touch.up(at(500, 275, 1));
    touch.move(at(520, 275, 2));
    expect(sent.slice(3).map(([id, phase]) => [id, phase])).toEqual([
      [0, Cancel],
      [1, Move],
    ]);
    expect(sent[3]).toEqual([0, Cancel, 65535, 65535]);
  });

  it('takes back a finger whose lift never came before it lands again', () => {
    press(1);
    press(1);
    expect(told()).toEqual([
      [0, Down],
      [0, Cancel],
      [0, Down],
    ]);
  });

  it('cancels every finger when all are to be taken back, where each was', () => {
    press(1);
    press(2);
    touch.move(at(900, 500, 2));
    touch.cancelAll();
    expect(sent.slice(3)).toEqual([
      [0, Cancel, 32768, 32768],
      [1, Cancel, 65535, 65535],
    ]);
    touch.move(at(510, 275, 1));
    lift(2);
    touch.cancelAll();
    expect(sent).toHaveLength(5);
    press(3);
    expect(told().at(-1)).toEqual([0, Down]);
  });

  it('forgets every finger on a reset, without a word to the PC', () => {
    press(1);
    press(2);
    touch.reset();
    touch.move(at(510, 275, 1));
    touch.up(at(510, 275, 2));
    touch.cancel(1);
    expect(sent).toHaveLength(2);
    press(3);
    expect(told().at(-1)).toEqual([0, Down]);
  });
});

describe('a lift that never arrived', () => {
  it('cancels the fingers that were there at the check, and lifts none', () => {
    touch.down(at(500, 275, 1));
    touch.down(at(500, 275, 2));
    touch.snapshot()();
    touch.up(at(500, 275, 1));
    expect(told().slice(2)).toEqual([
      [0, Cancel],
      [1, Cancel],
    ]);
  });

  it('spares a finger landed since, even under the same pointer id', () => {
    touch.down(at(500, 275, 1));
    const release = touch.snapshot();
    touch.up(at(500, 275, 1));
    touch.down(at(500, 275, 1));
    release();
    expect(told()).toEqual([
      [0, Down],
      [0, Up],
      [0, Down],
    ]);
  });
});
