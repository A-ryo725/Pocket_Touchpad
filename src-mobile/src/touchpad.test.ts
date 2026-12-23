import { beforeEach, describe, expect, it } from 'vitest';
import { Button, ButtonState } from './protocol';
import { TouchpadMachine, defaultTuning } from './touchpad';

type Event =
  | ['move' | 'scroll', number, number]
  | ['button', Button, ButtonState]
  | ['dragStart'];

let events: Event[];
let pad: TouchpadMachine;

const down: Event = ['button', Button.Left, ButtonState.Down];
const up: Event = ['button', Button.Left, ButtonState.Up];
const buttons = () => events.filter((e) => e[0] === 'button');
const total = (kind: 'move' | 'scroll') =>
  events.reduce(
    (sum, e) => (e[0] === kind ? [sum[0] + e[1], sum[1] + e[2]] : sum),
    [0, 0],
  );

function tap(t: number, id = 1) {
  pad.down(id, 100, 100, t);
  pad.up(id, t + 50);
}

function startDrag(t: number) {
  tap(t);
  pad.down(2, 100, 100, t + 100);
  pad.move(2, 120, 100, t + 110);
}

function twoFingers(t: number) {
  pad.down(1, 100, 200, t);
  pad.down(2, 160, 200, t);
}

/** Both fingers travel 10px down every 10ms. */
function flick(t: number, steps = 5) {
  for (let i = 1; i <= steps; i++) {
    pad.move(1, 100, 200 + 10 * i, t + 10 * i);
    pad.move(2, 160, 200 + 10 * i, t + 10 * i);
  }
  return t + 10 * steps;
}

beforeEach(() => {
  events = [];
  pad = new TouchpadMachine({
    move: (dx, dy) => events.push(['move', dx, dy]),
    scroll: (dx, dy) => events.push(['scroll', dx, dy]),
    button: (b, s) => events.push(['button', b, s]),
    dragStart: () => events.push(['dragStart']),
  });
});

describe('one finger', () => {
  it('movesImmediatelyPastThreshold', () => {
    pad.down(1, 100, 100, 0);
    pad.move(1, 105, 100, 1);
    expect(events).toEqual([['move', 5, 0]]);
  });

  it('holds back travel under the threshold, then sends all of it', () => {
    pad.down(1, 100, 100, 0);
    pad.move(1, 102, 101, 1);
    expect(events).toEqual([]);
    pad.move(1, 104, 101, 2);
    pad.move(1, 104.5, 101, 3);
    expect(events).toEqual([
      ['move', 4, 1],
      ['move', 0.5, 0],
    ]);
  });

  it('does not tap after moving', () => {
    pad.down(1, 100, 100, 0);
    pad.move(1, 110, 100, 10);
    pad.up(1, 20);
    pad.tick(1000);
    expect(buttons()).toEqual([]);
  });

  it('tapSendsDownThenDelayedUp', () => {
    tap(0);
    expect(events).toEqual([down]);
    expect(pad.needsTick()).toBe(true);
    pad.tick(50 + defaultTuning.tapReleaseMs - 1);
    expect(events).toEqual([down]);
    pad.tick(50 + defaultTuning.tapReleaseMs);
    expect(events).toEqual([down, up]);
    expect(pad.needsTick()).toBe(false);
  });

  it('slowPressIsNotTap', () => {
    pad.down(1, 100, 100, 0);
    pad.up(1, defaultTuning.tapMaxMs + 1);
    pad.tick(1000);
    expect(events).toEqual([]);
  });

  it('tapClickOffSendsNothing', () => {
    pad.setOptions({ tapClick: false, dragLock: true });
    tap(0);
    pad.down(2, 100, 100, 100);
    pad.move(2, 130, 100, 110);
    pad.up(2, 120);
    pad.down(1, 100, 100, 200);
    pad.down(2, 100, 100, 200);
    pad.up(1, 210);
    pad.up(2, 210);
    pad.tick(1000);
    expect(buttons()).toEqual([]);
  });

  it('ignores pointers it never saw go down', () => {
    pad.move(9, 500, 500, 0);
    pad.up(9, 10);
    pad.cancel(9, 10);
    expect(events).toEqual([]);
    pad.down(1, 100, 100, 20);
    pad.move(9, 600, 600, 25);
    pad.move(1, 110, 100, 30);
    expect(events).toEqual([['move', 10, 0]]);
  });
});

describe('tap and drag', () => {
  it('tapThenDragSendsSingleDown', () => {
    startDrag(0);
    expect(events).toEqual([down, ['dragStart'], ['move', 20, 0]]);
    pad.up(2, 200);
    pad.tick(200 + defaultTuning.dragLockMs);
    expect(buttons()).toEqual([down, up]);
  });

  it('doubleTapSendsTwoPairs', () => {
    tap(0);
    tap(100);
    pad.tick(1000);
    expect(events).toEqual([down, up, down, up]);
  });

  it('suspends the pending Up while the second touch is undecided', () => {
    tap(0);
    pad.down(2, 100, 100, 200);
    pad.tick(200 + defaultTuning.tapMaxMs);
    expect(events).toEqual([down]);
    pad.move(2, 110, 100, 455);
    expect(buttons()).toEqual([down]);
  });

  it('turns a second touch held still into a drag', () => {
    tap(0);
    pad.down(2, 100, 100, 100);
    expect(pad.needsTick()).toBe(true);
    pad.tick(101 + defaultTuning.tapMaxMs);
    expect(events).toEqual([down, ['dragStart']]);
    expect(pad.needsTick()).toBe(false);
    pad.up(2, 600);
    pad.tick(600 + defaultTuning.dragLockMs);
    expect(buttons()).toEqual([down, up]);
  });

  it('treats a late lift of the second touch as a drag hold even without a tick', () => {
    tap(0);
    pad.down(2, 100, 100, 100);
    pad.up(2, 500);
    expect(events).toEqual([down]);
    pad.tick(500 + defaultTuning.dragLockMs);
    expect(events).toEqual([down, up]);
  });

  it('dragLockContinuesAcrossLift', () => {
    startDrag(0);
    pad.up(2, 200);
    pad.tick(200 + defaultTuning.dragLockMs - 1);
    pad.down(3, 300, 300, 599);
    pad.tick(1500);
    pad.move(3, 310, 300, 1500);
    expect(buttons()).toEqual([down]);
    expect(total('move')).toEqual([30, 0]);
    pad.up(3, 1600);
    pad.tick(1600 + defaultTuning.dragLockMs);
    expect(buttons()).toEqual([down, up]);
  });

  it('restarts the lock window when the continuing finger does not move', () => {
    startDrag(0);
    pad.up(2, 200);
    tap(500, 3);
    pad.tick(550 + defaultTuning.dragLockMs - 1);
    expect(buttons()).toEqual([down]);
    pad.tick(550 + defaultTuning.dragLockMs);
    expect(buttons()).toEqual([down, up]);
  });

  it('dragLockOffReleasesImmediately', () => {
    pad.setOptions({ tapClick: true, dragLock: false });
    startDrag(0);
    pad.up(2, 200);
    expect(buttons()).toEqual([down, up]);
  });

  it('ignores extra fingers during a drag', () => {
    startDrag(0);
    events = [];
    pad.down(3, 200, 200, 150);
    pad.move(3, 250, 250, 160);
    expect(events).toEqual([]);
    pad.move(2, 125, 100, 170);
    expect(events).toEqual([['move', 5, 0]]);
    pad.cancel(3, 180);
    pad.up(2, 190);
    pad.tick(190 + defaultTuning.dragLockMs);
    expect(events).toEqual([['move', 5, 0], up]);
  });

  it('releases the tap before a second finger starts another gesture', () => {
    tap(0);
    pad.down(2, 100, 100, 100);
    pad.down(3, 160, 100, 110);
    expect(events).toEqual([down, up]);
    pad.up(2, 150);
    pad.up(3, 150);
    expect(events).toEqual([down, up, ['button', Button.Right, ButtonState.Click]]);
  });

  it('cancelReleasesDrag', () => {
    startDrag(0);
    pad.cancel(2, 200);
    expect(buttons()).toEqual([down, up]);
    pad.tick(1000);
    expect(buttons()).toEqual([down, up]);
  });

  it('releases at once when the undecided second touch is cancelled', () => {
    tap(0);
    pad.down(2, 100, 100, 100);
    pad.cancel(2, 120);
    expect(events).toEqual([down, up]);
  });

  it('reset drops a drag without output', () => {
    startDrag(0);
    events = [];
    pad.reset();
    pad.move(2, 200, 100, 200);
    pad.up(2, 210);
    pad.tick(1000);
    expect(events).toEqual([]);
    expect(pad.needsTick()).toBe(false);
  });
});

describe('multi finger taps', () => {
  it('twoFingerTapRightClick', () => {
    twoFingers(0);
    pad.up(1, 100);
    pad.up(2, 120);
    pad.tick(1000);
    expect(events).toEqual([['button', Button.Right, ButtonState.Click]]);
  });

  it('threeFingerTapMiddleClick', () => {
    twoFingers(0);
    pad.down(3, 220, 200, 10);
    pad.up(3, 100);
    pad.up(1, 100);
    pad.up(2, 100);
    expect(events).toEqual([['button', Button.Middle, ButtonState.Click]]);
  });

  it('times the tap from first down to last up', () => {
    pad.down(1, 100, 200, 0);
    pad.down(2, 160, 200, 200);
    pad.up(2, 220);
    pad.up(1, defaultTuning.tapMaxMs + 1);
    expect(events).toEqual([]);
  });

  it('does not click when four fingers tap', () => {
    for (let id = 1; id <= 4; id++) pad.down(id, id * 60, 200, 0);
    for (let id = 1; id <= 4; id++) pad.up(id, 100);
    expect(events).toEqual([]);
  });

  it('does nothing when three fingers move', () => {
    twoFingers(0);
    pad.down(3, 220, 200, 0);
    for (let id = 1; id <= 3; id++) pad.move(id, id * 60, 300, 20);
    pad.up(3, 30);
    pad.move(1, 100, 400, 40);
    pad.up(1, 50);
    pad.up(2, 50);
    expect(events).toEqual([]);
  });

  it('is cancelled by a finger moving past the threshold', () => {
    twoFingers(0);
    pad.move(1, 100, 210, 20);
    pad.up(1, 30);
    pad.up(2, 30);
    expect(buttons()).toEqual([]);
  });
});

describe('one of two fingers leaves before scrolling', () => {
  it('gives the cursor back to the remaining finger', () => {
    twoFingers(0);
    pad.up(2, 30);
    pad.move(1, 110, 200, 40);
    expect(events).toEqual([['move', 10, 0]]);
  });

  it('does not jump and applies the threshold again', () => {
    twoFingers(0);
    pad.move(1, 103, 200, 10);
    pad.up(2, 30);
    pad.move(1, 105, 200, 40);
    expect(events).toEqual([]);
    pad.move(1, 108, 200, 50);
    expect(events).toEqual([['move', 5, 0]]);
  });

  it('does the same when the finger is cancelled', () => {
    twoFingers(0);
    pad.cancel(2, 30);
    pad.move(1, 110, 200, 40);
    pad.up(1, 50);
    expect(events).toEqual([['move', 10, 0]]);
  });

  it('still right clicks a staggered two finger tap', () => {
    twoFingers(0);
    pad.up(2, 60);
    pad.up(1, 150);
    expect(events).toEqual([['button', Button.Right, ButtonState.Click]]);
  });

  it('never taps once a finger has passed the threshold', () => {
    pad.down(1, 100, 200, 0);
    pad.move(1, 110, 200, 10);
    pad.down(2, 160, 200, 20);
    pad.up(2, 30);
    pad.up(1, 40);
    expect(events).toEqual([['move', 10, 0]]);
  });
});

describe('a third finger that leaves before anything moves', () => {
  const third = () => {
    twoFingers(0);
    pad.down(3, 220, 200, 10);
  };

  it('leaves two fingers scrolling', () => {
    third();
    pad.up(3, 30);
    pad.move(1, 100, 210, 40);
    pad.move(2, 160, 210, 40);
    expect(total('scroll')).toEqual([0, 10]);
    expect(events.every((e) => e[0] === 'scroll')).toBe(true);
  });

  it('gives the cursor to the last finger when the others leave too', () => {
    third();
    pad.up(1, 30);
    pad.up(2, 40);
    pad.move(3, 230, 200, 50);
    expect(events).toEqual([['move', 10, 0]]);
  });

  it('does the same when it is cancelled', () => {
    third();
    pad.cancel(3, 30);
    pad.up(2, 40);
    pad.move(1, 110, 200, 50);
    expect(events).toEqual([['move', 10, 0]]);
  });

  it('measures the threshold again from where the fingers are', () => {
    third();
    pad.move(1, 103, 200, 20);
    pad.up(3, 30);
    pad.up(2, 40);
    pad.move(1, 106, 200, 50);
    expect(events).toEqual([]);
    pad.move(1, 107, 200, 60);
    expect(events).toEqual([['move', 4, 0]]);
  });

  it('still middle clicks a staggered three finger tap', () => {
    third();
    pad.up(1, 60);
    pad.up(3, 90);
    pad.up(2, 150);
    pad.tick(1000);
    expect(events).toEqual([['button', Button.Middle, ButtonState.Click]]);
  });

  it('does not bring motion back after four fingers', () => {
    third();
    pad.down(4, 280, 200, 20);
    pad.up(4, 30);
    pad.up(3, 40);
    pad.up(2, 50);
    pad.move(1, 140, 200, 60);
    expect(events).toEqual([]);
  });

  it('does not restart a scroll it interrupted', () => {
    twoFingers(0);
    const end = flick(0, 2);
    pad.down(3, 220, 200, end);
    pad.up(3, end + 10);
    events = [];
    pad.move(1, 100, 260, end + 20);
    pad.move(2, 160, 260, end + 20);
    expect(events).toEqual([]);
  });
});

describe('a touch that stops inertia', () => {
  let t: number;

  beforeEach(() => {
    twoFingers(0);
    t = flick(0);
    pad.up(1, t);
    pad.up(2, t);
    pad.tick(t + 16);
    events = [];
  });

  it('is not a tap, and the next one clicks', () => {
    tap(t + 30, 3);
    pad.tick(t + 1000);
    expect(events).toEqual([]);
    tap(t + 1100, 4);
    expect(events).toEqual([down]);
  });

  it('is not a two finger tap either', () => {
    pad.down(3, 100, 100, t + 30);
    pad.down(4, 160, 100, t + 40);
    pad.up(3, t + 90);
    pad.up(4, t + 90);
    expect(events).toEqual([]);
  });

  it('does not start a tap-drag', () => {
    tap(t + 30, 3);
    pad.down(4, 100, 100, t + 100);
    pad.move(4, 120, 100, t + 110);
    expect(events).toEqual([['move', 20, 0]]);
  });

  it('can still move and scroll', () => {
    pad.down(3, 100, 100, t + 30);
    pad.move(3, 100, 110, t + 40);
    pad.down(4, 160, 100, t + 50);
    pad.move(3, 100, 130, t + 60);
    expect(events).toEqual([
      ['move', 0, 10],
      ['scroll', 0, 10],
    ]);
  });
});

describe('stopInertia', () => {
  it('ends the scroll without touching a drag or later taps', () => {
    twoFingers(0);
    const t = flick(0);
    pad.up(1, t);
    pad.up(2, t);
    events = [];
    pad.stopInertia();
    pad.tick(t + 16);
    expect(events).toEqual([]);
    expect(pad.needsTick()).toBe(false);
    tap(t + 30, 3);
    expect(events).toEqual([down]);
  });
});

describe('scroll', () => {
  it('twoFingerScrollNoMove', () => {
    twoFingers(0);
    const end = flick(0, 3);
    pad.up(1, end + 200);
    pad.up(2, end + 200);
    expect(total('scroll')).toEqual([0, 30]);
    expect(events.every((e) => e[0] === 'scroll')).toBe(true);
  });

  it('waits for the threshold before scrolling', () => {
    twoFingers(0);
    pad.move(1, 100, 203, 10);
    expect(events).toEqual([]);
    pad.move(2, 160, 206, 12);
    expect(total('scroll')).toEqual([0, 4.5]);
  });

  it('does not jump when the second finger joins a moving one', () => {
    pad.down(1, 100, 200, 0);
    pad.move(1, 100, 260, 10);
    pad.down(2, 160, 200, 20);
    pad.move(1, 100, 262, 30);
    expect(total('scroll')).toEqual([0, 0]);
    pad.move(1, 100, 266, 40);
    expect(total('scroll')).toEqual([0, 3]);
  });

  it('fingerLeftAfterScrollDoesNotMove', () => {
    twoFingers(0);
    const end = flick(0);
    pad.up(1, end);
    events = [];
    pad.move(2, 200, 400, end + 10);
    expect(events.filter((e) => e[0] === 'move')).toEqual([]);
    pad.down(3, 100, 100, end + 20);
    pad.move(3, 100, 300, end + 30);
    pad.move(2, 200, 500, end + 30);
    expect(events).toEqual([]);
    pad.up(2, end + 40);
    pad.up(3, end + 40);
    pad.down(1, 100, 100, end + 50);
    pad.move(1, 110, 100, end + 60);
    expect(events).toEqual([['move', 10, 0]]);
  });

  it('inertiaDecaysAndStopsOnTouch', () => {
    twoFingers(0);
    const end = flick(0);
    pad.up(1, end);
    pad.up(2, end);
    events = [];
    expect(pad.needsTick()).toBe(true);
    pad.tick(end + 16);
    pad.tick(end + 32);
    pad.tick(end + 48);
    const steps = events.map((e) => (e[0] === 'scroll' ? e[2] : NaN));
    expect(steps).toHaveLength(3);
    expect(steps[0]).toBeGreaterThan(steps[1]!);
    expect(steps[1]).toBeGreaterThan(steps[2]!);
    expect(steps[2]).toBeGreaterThan(0);

    pad.down(3, 100, 100, end + 60);
    events = [];
    pad.tick(end + 76);
    expect(events).toEqual([]);
    expect(pad.needsTick()).toBe(false);
  });

  it('lets inertia run out by itself', () => {
    twoFingers(0);
    let t = flick(0);
    pad.up(1, t);
    pad.up(2, t);
    for (let i = 0; i < 1000 && pad.needsTick(); i++) pad.tick((t += 16));
    expect(pad.needsTick()).toBe(false);
  });

  it('has no inertia when the fingers rest before lifting', () => {
    twoFingers(0);
    const end = flick(0);
    pad.up(1, end + 200);
    pad.up(2, end + 200);
    expect(pad.needsTick()).toBe(false);
  });

  it('keeps inertia for a flick after the fingers rested', () => {
    twoFingers(0);
    const end = flick(1000);
    pad.up(1, end);
    expect(pad.needsTick()).toBe(true);
  });

  it('has no inertia after a cancel', () => {
    twoFingers(0);
    const end = flick(0);
    pad.cancel(1, end);
    pad.cancel(2, end);
    expect(pad.needsTick()).toBe(false);
  });
});

describe('glide', () => {
  /** Two fingers move down at `speed` px/ms for 50ms; returns the time then. */
  function swipe(speed: number) {
    twoFingers(0);
    for (let t = 10; t <= 50; t += 10) {
      pad.move(1, 100, 200 + speed * t, t);
      pad.move(2, 160, 200 + speed * t, t);
    }
    return 50;
  }

  function lift(t: number) {
    pad.up(1, t);
    pad.up(2, t);
    events = [];
  }

  /** Runs the timers as the page does; returns the time at the end. */
  function runOut(t: number) {
    while (pad.needsTick() && t < 10_000) pad.tick((t += defaultTuning.tickMs));
    return t;
  }

  const steps = () => events.map((e) => (e[0] === 'scroll' ? e[2] : NaN));

  it('lasts about two seconds after a release at 1.5 px/ms, ever slower', () => {
    const lifted = swipe(1.5);
    lift(lifted);
    const glide = runOut(lifted) - lifted;
    expect(glide).toBeGreaterThanOrEqual(1700);
    expect(glide).toBeLessThanOrEqual(2300);
    const s = steps();
    expect(s.every((step, i) => step > 0 && (i === 0 || step < s[i - 1]!))).toBe(true);
    // Speed over -ln(friction) a ms.
    expect(total('scroll')[1]).toBeGreaterThan(700);
    expect(total('scroll')[1]).toBeLessThan(800);
  });

  it('stops on touch part way through', () => {
    let t = swipe(1.5);
    lift(t);
    for (let i = 0; i < 60; i++) pad.tick((t += defaultTuning.tickMs));
    pad.down(3, 100, 100, t + 1);
    events = [];
    pad.tick(t + 20);
    expect(events).toEqual([]);
    expect(pad.needsTick()).toBe(false);
  });

  it('follows a gentle release', () => {
    lift(swipe(0.2));
    expect(pad.needsTick()).toBe(true);
  });

  it('does not follow fingers that stopped before lifting', () => {
    const t = swipe(1.5);
    lift(t + 100);
    expect(pad.needsTick()).toBe(false);
  });
});
