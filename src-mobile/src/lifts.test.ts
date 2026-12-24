import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { lostLiftCheck } from './lifts';
import { Button, ButtonState } from './protocol';
import { TouchpadMachine, defaultTuning } from './touchpad';

const delay = defaultTuning.lostLiftMs;
const down = [Button.Left, ButtonState.Down];
const up = [Button.Left, ButtonState.Up];

let buttons: [Button, ButtonState][];
let moves: [number, number][];
let pad: TouchpadMachine;
let check: ReturnType<typeof lostLiftCheck>;

const wait = (ms: number) => vi.advanceTimersByTime(ms);
const press = (id: number) => pad.down(id, 100, 100, Date.now());
const slide = (id: number, x: number) => pad.move(id, x, 100, Date.now());
const lift = (id: number) => pad.up(id, Date.now());

/** The order under suspicion: touchend first, pointerup shortly after. */
function lateLift(id: number) {
  check.touchesEnded();
  wait(5);
  lift(id);
}

beforeEach(() => {
  vi.useFakeTimers();
  buttons = [];
  moves = [];
  pad = new TouchpadMachine({
    move: (dx, dy) => moves.push([dx, dy]),
    scroll: () => {},
    button: (b, s) => buttons.push([b, s]),
  });
  check = lostLiftCheck([() => pad.snapshot()], delay);
});

afterEach(() => vi.useRealTimers());

describe('touchend ahead of pointerup', () => {
  it('still gives a tap', () => {
    press(1);
    lateLift(1);
    wait(defaultTuning.tapReleaseMs);
    pad.tick(Date.now());
    expect(buttons).toEqual([down, up]);
  });

  it('still gives a double tap, the second touch landing within the delay', () => {
    press(1);
    lateLift(1);
    wait(10);
    press(2);
    wait(delay); // The first check comes due while the second finger is down.
    lateLift(2);
    wait(defaultTuning.tapReleaseMs);
    pad.tick(Date.now());
    expect(buttons).toEqual([down, up, down, up]);
  });

  it('still gives a tap-drag with one Down', () => {
    press(1);
    lateLift(1);
    wait(10);
    press(2);
    wait(delay);
    slide(2, 120);
    wait(delay);
    slide(2, 130);
    lateLift(2);
    wait(defaultTuning.dragLockMs);
    pad.tick(Date.now());
    expect(buttons).toEqual([down, up]);
    expect(moves).toEqual([
      [20, 0],
      [10, 0],
    ]);
  });
});

describe('a pointerup that never arrives', () => {
  it('has its finger cancelled after the delay, so the next one moves the cursor', () => {
    press(1);
    check.touchesEnded();
    wait(delay);
    press(2);
    slide(2, 110);
    expect(moves).toEqual([[10, 0]]);
  });

  it('has the button of its drag released', () => {
    press(1);
    lift(1);
    press(2);
    slide(2, 120);
    check.touchesEnded();
    wait(delay - 1);
    expect(buttons).toEqual([down]);
    wait(1);
    expect(buttons).toEqual([down, up]);
  });

  it('leaves a finger that landed within the delay alone', () => {
    press(1); // Its lift gets lost.
    check.touchesEnded();
    wait(10);
    press(2);
    wait(delay);
    slide(2, 110);
    expect(moves).toEqual([[10, 0]]);
  });

  it('spares a new finger even under the same pointer id', () => {
    press(1);
    check.touchesEnded();
    wait(10);
    lift(1);
    press(1);
    wait(delay);
    slide(1, 110);
    expect(moves).toEqual([[10, 0]]);
  });

  it('is not looked for once cleared', () => {
    press(1);
    lift(1);
    press(2);
    slide(2, 120);
    check.touchesEnded();
    check.clear();
    wait(delay);
    expect(buttons).toEqual([down]);
  });
});
