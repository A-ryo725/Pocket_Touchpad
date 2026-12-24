import { beforeEach, describe, expect, it } from 'vitest';
import { Button, ButtonState, Gesture } from './protocol';
import { TouchpadMachine, defaultTuning } from './touchpad';

type Event =
  | ['move' | 'scroll', number, number]
  | ['button', Button, ButtonState]
  | ['pinch', number]
  | ['gesture', Gesture]
  | ['dragStart'];

let events: Event[];
let pad: TouchpadMachine;
/** A button outside the pad is down. */
let held: boolean;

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

const everyGesture = [
  Gesture.SwipeUp,
  Gesture.SwipeDown,
  Gesture.SwipeLeft,
  Gesture.SwipeRight,
  Gesture.Tap,
];

/** What the PC says is assigned. */
function assign(...gestures: Gesture[]) {
  pad.setOptions({ tapClick: true, dragLock: true, swipeNavigation: true, gestures });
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
  held = false;
  pad = new TouchpadMachine({
    move: (dx, dy) => events.push(['move', dx, dy]),
    scroll: (dx, dy) => events.push(['scroll', dx, dy]),
    button: (b, s) => events.push(['button', b, s]),
    pinch: (ratio) => events.push(['pinch', ratio]),
    gesture: (id) => events.push(['gesture', id]),
    dragStart: () => events.push(['dragStart']),
    buttonHeld: () => held,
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
    pad.setOptions({ tapClick: false, dragLock: true, swipeNavigation: true });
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
    pad.setOptions({ tapClick: true, dragLock: false, swipeNavigation: true });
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

  it('threeFingerTapSendsItsGesture', () => {
    assign(Gesture.Tap);
    twoFingers(0);
    pad.down(3, 220, 200, 10);
    pad.up(3, 100);
    pad.up(1, 100);
    pad.up(2, 100);
    expect(events).toEqual([['gesture', Gesture.Tap]]);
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

  it('still takes a staggered three finger tap', () => {
    assign(Gesture.Tap);
    third();
    pad.up(1, 60);
    pad.up(3, 90);
    pad.up(2, 150);
    pad.tick(1000);
    expect(events).toEqual([['gesture', Gesture.Tap]]);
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
    tap(t + defaultTuning.scrollTapGuardMs, 3);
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

describe('no click around a scroll', () => {
  const guard = defaultTuning.scrollTapGuardMs;

  /** Scrolls, then rests before lifting, so nothing glides. Returns the lift time. */
  function scrollStroke(t = 0) {
    twoFingers(t);
    const lifted = flick(t) + 100;
    pad.up(1, lifted);
    pad.up(2, lifted);
    return lifted;
  }

  /** Flicks and lets the glide end; returns the time of its last step. */
  function glideOut() {
    twoFingers(0);
    let t = flick(0);
    pad.up(1, t);
    pad.up(2, t);
    while (pad.needsTick()) pad.tick((t += defaultTuning.tickMs));
    return t;
  }

  it('ignores a brief touch just after a scroll lifts', () => {
    const lifted = scrollStroke();
    tap(lifted + 60, 3);
    pad.tick(lifted + 1000);
    expect(buttons()).toEqual([]);
  });

  it('ignores a brief touch just after the glide has ended', () => {
    const end = glideOut();
    tap(end + 80, 3);
    pad.tick(end + 1000);
    expect(buttons()).toEqual([]);
  });

  it('ignores a brief touch just after a glide stopped from outside', () => {
    twoFingers(0);
    let t = flick(0);
    pad.up(1, t);
    pad.up(2, t);
    for (let i = 0; i < 40; i++) pad.tick((t += defaultTuning.tickMs));
    pad.stopInertia();
    tap(t + 80, 3);
    expect(buttons()).toEqual([]);
  });

  it('clicks again once the guard has passed', () => {
    const lifted = scrollStroke();
    tap(lifted + guard - 1, 3);
    expect(buttons()).toEqual([]);
    tap(lifted + guard, 4);
    expect(buttons()).toEqual([down]);
  });

  it('counts the guard from the last finger to leave the scroll', () => {
    twoFingers(0);
    const t = flick(0) + 100;
    pad.up(1, t);
    pad.up(2, t + 200);
    tap(t + 400, 3);
    expect(buttons()).toEqual([]);
  });

  it('also ignores a two finger touch inside the guard', () => {
    const lifted = scrollStroke();
    twoFingers(lifted + 60);
    pad.up(1, lifted + 120);
    pad.up(2, lifted + 120);
    expect(buttons()).toEqual([]);
  });

  it('still moves and scrolls at once inside the guard', () => {
    const lifted = scrollStroke();
    events = [];
    pad.down(3, 100, 100, lifted + 10);
    pad.move(3, 105, 100, lifted + 11);
    pad.down(4, 160, 100, lifted + 12);
    pad.move(3, 105, 110, lifted + 13);
    expect(events).toEqual([
      ['move', 5, 0],
      ['scroll', 0, 5],
    ]);
  });

  it('sends no button for quick strokes with brief touches between', () => {
    let t = 0;
    for (let i = 0; i < 5; i++) {
      twoFingers(t);
      t = flick(t);
      pad.up(1, t);
      pad.up(2, t);
      pad.tick(t + 8);
      tap(t + 20, 3);
      pad.tick(t + 90);
      tap(t + 100, 4);
      t += 200;
    }
    pad.tick(t + 1000);
    expect(buttons()).toEqual([]);
  });

  it('forgets the scroll on reset', () => {
    const lifted = scrollStroke();
    pad.reset();
    events = [];
    tap(lifted + 10, 3);
    expect(buttons()).toEqual([down]);
  });

  it('leaves tap-drag and drag lock as before after the guard', () => {
    const t = scrollStroke() + guard;
    events = [];
    startDrag(t);
    pad.up(2, t + 200);
    pad.tick(t + 200 + defaultTuning.dragLockMs);
    expect(events).toEqual([down, ['dragStart'], ['move', 20, 0], up]);
  });
});

describe('two finger tap slop', () => {
  const rightClick: Event = ['button', Button.Right, ButtonState.Click];

  function liftBoth() {
    pad.up(1, 100);
    pad.up(2, 100);
  }

  it('does not right click after both fingers nudge 3px together', () => {
    twoFingers(0);
    pad.move(1, 100, 203, 10);
    pad.move(2, 160, 203, 10);
    liftBoth();
    expect(events).toEqual([]);
  });

  it.each([
    [2.4, [rightClick]],
    [2.5, []],
  ])('judges a mean travel of %f px', (px, expected) => {
    twoFingers(0);
    pad.move(1, 100 + px, 200, 10);
    pad.move(2, 160 + px, 200, 10);
    liftBoth();
    expect(events).toEqual(expected);
  });

  it('still right clicks through opposite jitter', () => {
    twoFingers(0);
    pad.move(1, 100, 203.9, 10);
    pad.move(2, 160, 196.1, 10);
    liftBoth();
    expect(events).toEqual([rightClick]);
  });

  it('still right clicks through one finger jitter', () => {
    twoFingers(0);
    pad.move(1, 103.9, 200, 10);
    liftBoth();
    expect(events).toEqual([rightClick]);
  });
});

describe('movement first reported by the lift', () => {
  const rightClick: Event = ['button', Button.Right, ButtonState.Click];

  it('scrolls instead of right clicking', () => {
    twoFingers(0);
    pad.up(1, 60, 100, 210);
    pad.up(2, 60, 160, 210);
    pad.tick(1000);
    expect(buttons()).toEqual([]);
    expect(total('scroll')).toEqual([0, 10]);
    expect(events.every((e) => e[0] === 'scroll')).toBe(true);
  });

  it('does not right click after a small shared nudge', () => {
    twoFingers(0);
    pad.up(1, 60, 100, 203);
    pad.up(2, 60, 160, 203);
    expect(events).toEqual([]);
  });

  it('does not right click when only the last finger to lift moved', () => {
    twoFingers(0);
    pad.up(1, 60, 100, 200);
    pad.up(2, 60, 160, 210);
    expect(events).toEqual([]);
  });

  it('still right clicks with a little jitter', () => {
    twoFingers(0);
    pad.up(1, 60, 101, 201);
    pad.up(2, 60, 159, 199);
    expect(events).toEqual([rightClick]);
  });

  it('still takes a three finger tap with a little jitter', () => {
    assign(Gesture.Tap);
    twoFingers(0);
    pad.down(3, 220, 200, 10);
    pad.up(1, 60, 101, 200);
    pad.up(2, 60, 160, 201);
    pad.up(3, 60, 220, 200);
    expect(events).toEqual([['gesture', Gesture.Tap]]);
  });

  it('adds nothing to a scroll whose lifts repeat the last positions', () => {
    twoFingers(0);
    const end = flick(0);
    events = [];
    pad.up(1, end, 100, 250);
    pad.up(2, end, 160, 250);
    expect(events).toEqual([]);
    expect(pad.needsTick()).toBe(true);
  });

  it('never moves the cursor or loses the click for one finger', () => {
    pad.down(1, 100, 100, 0);
    pad.up(1, 50, 110, 100);
    expect(events).toEqual([down]);
  });

  it('does not jump the cursor at the end of a move', () => {
    pad.down(1, 100, 100, 0);
    pad.move(1, 120, 100, 10);
    pad.up(1, 20, 130, 100);
    expect(events).toEqual([['move', 20, 0]]);
  });

  it('does not move the cursor for the finger left from a pair', () => {
    twoFingers(0);
    pad.up(2, 30, 160, 200);
    pad.up(1, 60, 110, 200);
    expect(events).toEqual([]);
  });
});

describe('swipe navigation', () => {
  const back: Event = ['button', Button.Back, ButtonState.Click];
  const forward: Event = ['button', Button.Forward, ButtonState.Click];

  /** Both fingers travel to (dx, dy) evenly over `ms`; returns the time then. */
  function travel(dx: number, dy: number, ms: number, t0 = 0, steps = 6) {
    for (let i = 1; i <= steps; i++) {
      const t = t0 + (ms * i) / steps;
      pad.move(1, 100 + (dx * i) / steps, 200 + (dy * i) / steps, t);
      pad.move(2, 160 + (dx * i) / steps, 200 + (dy * i) / steps, t);
    }
    return t0 + ms;
  }

  function liftAt(t: number, dx: number, dy: number) {
    pad.up(1, t, 100 + dx, 200 + dy);
    pad.up(2, t, 160 + dx, 200 + dy);
  }

  function swipe(dx: number, dy: number, ms: number, t0 = 0) {
    twoFingers(t0);
    const t = travel(dx, dy, ms, t0);
    liftAt(t, dx, dy);
    return t;
  }

  it.each([
    ['right goes back', 120, back],
    ['left goes forward', -120, forward],
  ])('%s', (_, dx, click) => {
    swipe(dx, 0, 100);
    expect(buttons()).toEqual([click]);
    // The scroll went out as the fingers moved, before the click.
    expect(total('scroll')).toEqual([dx, 0]);
    expect(events.at(-1)).toEqual(click);
    expect(pad.needsTick()).toBe(false);
  });

  it.each([
    ['slow', 120, 0, 600],
    ['diagonal', 90, 60, 100],
    ['vertical', 0, 120, 100],
    ['longer than a swipe', 200, 0, 301],
  ])('only scrolls and glides when %s', (_, dx, dy, ms) => {
    swipe(dx, dy, ms);
    expect(buttons()).toEqual([]);
    const [x, y] = total('scroll');
    expect(x).toBeCloseTo(dx);
    expect(y).toBeCloseTo(dy);
    expect(pad.needsTick()).toBe(true);
  });

  it.each([
    [50, 0, 100, 1],
    [49, 0, 100, 0],
    [60, 30, 100, 1],
    [60, 31, 100, 0],
    [-60, -30, 100, 1],
    [100, 0, 300, 1],
    [100, 0, 301, 0],
  ])('judges a travel of (%i, %i) in %ims', (dx, dy, ms, clicks) => {
    swipe(dx, dy, ms);
    expect(buttons()).toHaveLength(clicks);
  });

  it('needs the fingers still going that way at the lift', () => {
    twoFingers(0);
    const t = travel(120, 0, 100);
    liftAt(t + 100, 120, 0);
    expect(buttons()).toEqual([]);
  });

  it('is not fooled by a swipe that came back', () => {
    twoFingers(0);
    travel(150, 0, 80);
    pad.move(1, 160, 200, 180);
    pad.move(2, 220, 200, 180);
    liftAt(181, 60, 0);
    expect(buttons()).toEqual([]);
  });

  it('does nothing different when switched off', () => {
    pad.setOptions({ tapClick: true, dragLock: true, swipeNavigation: false });
    swipe(120, 0, 100);
    expect(buttons()).toEqual([]);
    expect(total('scroll')).toEqual([120, 0]);
    expect(pad.needsTick()).toBe(true);
  });

  it('gives one click for each swipe', () => {
    swipe(120, 0, 100);
    swipe(120, 0, 100, 250);
    expect(buttons()).toEqual([back, back]);
  });

  it('does not click for a brief touch right after', () => {
    const t = swipe(120, 0, 100);
    tap(t + 60, 3);
    expect(buttons()).toEqual([back]);
  });

  describe('with moves held back by the browser', () => {
    it('counts the rest of the way from the lifts', () => {
      twoFingers(0);
      travel(30, 0, 40);
      liftAt(100, 120, 0);
      expect(buttons()).toEqual([back]);
      expect(pad.needsTick()).toBe(false);
    });

    it('waits for the second lift when the first is not enough', () => {
      twoFingers(0);
      liftAt(100, -60, 0);
      expect(buttons()).toEqual([forward]);
      expect(total('scroll')).toEqual([-60, 0]);
      expect(pad.needsTick()).toBe(false);
    });

    it('clicks once when the first lift is enough', () => {
      twoFingers(0);
      liftAt(100, 200, 0);
      expect(buttons()).toEqual([back]);
    });
  });

  it('never comes from three fingers', () => {
    twoFingers(0);
    pad.down(3, 220, 200, 5);
    travel(120, 0, 100);
    pad.move(3, 340, 200, 100);
    liftAt(100, 120, 0);
    pad.up(3, 100, 340, 200);
    expect(buttons()).toEqual([]);
  });

  it('never comes after a third finger that left early', () => {
    twoFingers(0);
    pad.down(3, 220, 200, 5);
    pad.up(3, 10);
    const t = travel(120, 0, 100, 10);
    liftAt(t, 120, 0);
    expect(buttons()).toEqual([]);
  });

  it('never comes from a cancelled touch', () => {
    twoFingers(0);
    const t = travel(120, 0, 100);
    pad.cancel(1, t);
    pad.up(2, t, 280, 200);
    expect(buttons()).toEqual([]);

    twoFingers(1000);
    pad.cancel(2, 1005);
    pad.down(3, 160, 200, 1010);
    for (let i = 1; i <= 6; i++) {
      pad.move(1, 100 + 20 * i, 200, 1010 + 16 * i);
      pad.move(3, 160 + 20 * i, 200, 1010 + 16 * i);
    }
    pad.up(1, 1106, 220, 200);
    pad.up(3, 1106, 280, 200);
    expect(buttons()).toEqual([]);
  });

  it('never comes out of a tap-drag', () => {
    tap(0);
    twoFingers(100);
    const t = travel(120, 0, 100, 100);
    liftAt(t, 120, 0);
    pad.tick(t + 1000);
    expect(buttons()).toEqual([down, up]);
  });

  it('never comes during a drag lock', () => {
    startDrag(0);
    pad.up(2, 200);
    events = [];
    twoFingers(250);
    const t = travel(120, 0, 100, 250);
    liftAt(t, 120, 0);
    pad.tick(t + 1000);
    expect(buttons()).toEqual([up]);
  });

  it('scrolls and glides as usual while a button is held elsewhere', () => {
    held = true;
    swipe(120, 0, 100);
    expect(buttons()).toEqual([]);
    expect(pad.needsTick()).toBe(true);
  });
});

const pinches = () => events.flatMap((e) => (e[0] === 'pinch' ? [e[1]] : []));
const pinched = () => pinches().reduce((sum, ratio) => sum + ratio, 0);

/** The two fingers of `twoFingers` end `by` px further apart each, in 5px steps. */
function spread(by: number, t0 = 0) {
  const steps = Math.ceil(Math.abs(by) / 5);
  for (let i = 1; i <= steps; i++) {
    const t = t0 + 10 * i;
    pad.move(1, 100 - (by * i) / steps, 200, t);
    pad.move(2, 160 + (by * i) / steps, 200, t);
  }
  return t0 + 10 * steps;
}

function liftBoth(t: number) {
  pad.up(1, t);
  pad.up(2, t);
}

describe('pinch', () => {
  it.each([
    ['out', 30, Math.log(120 / 60)],
    ['in', -20, Math.log(20 / 60)],
  ])('sends the change of spacing when pinching %s', (_, by, expected) => {
    twoFingers(0);
    liftBoth(spread(by));
    pad.tick(1000);
    expect(pinched()).toBeCloseTo(expected);
    expect(buttons()).toEqual([]);
    // What was scrolled before the pinch showed cancels out.
    expect(total('scroll')).toEqual([0, 0]);
    expect(pad.needsTick()).toBe(false);
  });

  it('waits for the spacing to change by 10px, then sends all of it', () => {
    twoFingers(0);
    pad.move(1, 95.1, 200, 10);
    pad.move(2, 164.9, 200, 10);
    expect(pinches()).toEqual([]);
    pad.move(1, 95, 200, 20);
    pad.move(2, 165, 200, 20);
    expect(pinched()).toBeCloseTo(Math.log(70 / 60));
  });

  it('follows one finger while the other rests', () => {
    twoFingers(0);
    for (let i = 1; i <= 8; i++) pad.move(2, 160 + 5 * i, 200, 10 * i);
    expect(pinched()).toBeCloseTo(Math.log(100 / 60));
    // Only what moved before it showed was scrolled.
    expect(total('scroll')[0]).toBeLessThanOrEqual(5);
  });

  it('stays a pinch when the fingers then move together', () => {
    twoFingers(0);
    const t = spread(20);
    events = [];
    for (let i = 1; i <= 6; i++) {
      pad.move(1, 80, 200 + 20 * i, t + 10 * i);
      pad.move(2, 180, 200 + 20 * i, t + 10 * i);
    }
    expect(events.every((e) => e[0] === 'pinch')).toBe(true);
    expect(pinched()).toBeCloseTo(0);
  });

  it('ignores the finger left behind, and a third one', () => {
    twoFingers(0);
    const t = spread(20);
    pad.down(3, 300, 300, t + 5);
    events = [];
    pad.move(3, 300, 400, t + 10);
    expect(events).toEqual([]);
    pad.move(1, 70, 200, t + 15);
    expect(pinches()).toHaveLength(1);
    pad.up(1, t + 20);
    events = [];
    pad.move(2, 260, 320, t + 30);
    pad.move(3, 340, 460, t + 30);
    pad.up(2, t + 40, 260, 320);
    pad.up(3, t + 40);
    pad.tick(t + 1000);
    expect(events).toEqual([]);
  });

  it('ends when a finger is cancelled', () => {
    twoFingers(0);
    const t = spread(20);
    events = [];
    pad.cancel(1, t);
    pad.move(2, 300, 300, t + 10);
    pad.up(2, t + 20);
    pad.tick(t + 1000);
    expect(events).toEqual([]);
  });

  it('never swipes back or forward', () => {
    twoFingers(0);
    // Apart by 100px while the middle moves 60px right, quickly.
    for (let i = 1; i <= 5; i++) {
      pad.move(1, 100 + 2 * i, 200, 10 * i);
      pad.move(2, 160 + 22 * i, 200, 10 * i);
    }
    pad.up(1, 50, 110, 200);
    pad.up(2, 50, 270, 200);
    expect(buttons()).toEqual([]);
    expect(pad.needsTick()).toBe(false);
  });

  it('keeps a brief touch right after from clicking', () => {
    twoFingers(0);
    const lifted = spread(20);
    liftBoth(lifted);
    tap(lifted + defaultTuning.scrollTapGuardMs - 1, 3);
    expect(buttons()).toEqual([]);
    tap(lifted + defaultTuning.scrollTapGuardMs, 4);
    expect(buttons()).toEqual([down]);
  });

  it('is not taken from a fast scroll with one finger above the other', () => {
    pad.down(1, 100, 200, 0);
    pad.down(2, 100, 300, 0);
    for (let i = 1; i <= 6; i++) {
      pad.move(1, 100, 200 + 40 * i, 10 * i);
      pad.move(2, 100, 300 + 40 * i, 10 * i);
    }
    expect(pinches()).toEqual([]);
    expect(total('scroll')).toEqual([0, 240]);
  });

  it('is not taken from a scroll while the spacing drifts', () => {
    twoFingers(0);
    for (let i = 1; i <= 6; i++) {
      pad.move(1, 100 - i, 200 + 4 * i, 10 * i);
      pad.move(2, 160 + i, 200 + 4 * i, 10 * i);
    }
    expect(pinches()).toEqual([]);
  });

  it.each([
    [24, true],
    [26, false],
  ])('after a scroll of %ipx can still start: %s', (travel, can) => {
    twoFingers(0);
    pad.move(1, 100, 200 + travel, 10);
    pad.move(2, 160, 200 + travel, 10);
    for (let i = 1; i <= 8; i++) {
      pad.move(1, 100 - 5 * i, 200 + travel, 10 + 10 * i);
      pad.move(2, 160 + 5 * i, 200 + travel, 10 + 10 * i);
    }
    expect(pinches().length > 0).toBe(can);
    expect(total('scroll')[1]).toBeCloseTo(travel);
  });

  it('can be switched off', () => {
    pad.setOptions({ tapClick: true, dragLock: true, swipeNavigation: true, pinchZoom: false });
    twoFingers(0);
    liftBoth(spread(30));
    expect(pinches()).toEqual([]);
    expect(events.every((e) => e[0] === 'scroll')).toBe(true);
  });

  describe('with moves held back by the browser', () => {
    it('is found from the lifts', () => {
      twoFingers(0);
      pad.up(1, 60, 90, 200);
      pad.up(2, 60, 170, 200);
      pad.tick(1000);
      expect(pinched()).toBeCloseTo(Math.log(80 / 60));
      expect(buttons()).toEqual([]);
      expect(total('scroll')).toEqual([0, 0]);
      expect(pad.needsTick()).toBe(false);
    });

    it('is found when only one finger moved and it lifts first', () => {
      twoFingers(0);
      pad.up(1, 60, 88, 200);
      pad.up(2, 60, 160, 200);
      pad.tick(1000);
      expect(pinched()).toBeCloseTo(Math.log(72 / 60));
      expect(buttons()).toEqual([]);
      expect(pad.needsTick()).toBe(false);
    });

    it('is not found by a finger that lifts much later', () => {
      twoFingers(0);
      pad.up(1, 60, 88, 200);
      pad.up(2, 60 + defaultTuning.liftPairMs + 1, 160, 200);
      expect(pinches()).toEqual([]);
    });

    it('is not found once the remaining finger has moved on its own', () => {
      twoFingers(0);
      pad.up(1, 30, 88, 200);
      pad.move(2, 175, 200, 40);
      pad.up(2, 50, 175, 200);
      expect(pinches()).toEqual([]);
    });

    it('sends the rest of a pinch already under way', () => {
      twoFingers(0);
      const t = spread(10);
      pad.up(1, t + 10, 85, 200);
      pad.up(2, t + 10, 175, 200);
      expect(pinched()).toBeCloseTo(Math.log(90 / 60));
      expect(buttons()).toEqual([]);
    });
  });
});

describe('three fingers', () => {
  beforeEach(() => assign(...everyGesture));

  /** A third finger joins `twoFingers`, `after` ms behind the first. */
  function three(after = 20) {
    twoFingers(0);
    pad.down(3, 220, 200, after);
  }

  /** All three travel to (dx, dy) from where they landed. */
  function drag(dx: number, dy: number, t: number) {
    pad.move(1, 100 + dx, 200 + dy, t);
    pad.move(2, 160 + dx, 200 + dy, t);
    pad.move(3, 220 + dx, 200 + dy, t);
  }

  function liftThree(t: number) {
    for (const id of [1, 2, 3]) pad.up(id, t);
  }

  it.each([
    ['up', 0, -1, Gesture.SwipeUp],
    ['down', 0, 1, Gesture.SwipeDown],
    ['left', -1, 0, Gesture.SwipeLeft],
    ['right', 1, 0, Gesture.SwipeRight],
  ])('swipes %s, once, as soon as they are far enough', (_, x, y, gesture) => {
    three();
    drag(49 * x, 49 * y, 40);
    expect(events).toEqual([]);
    drag(50 * x, 50 * y, 50);
    expect(events).toEqual([['gesture', gesture]]);
    drag(200 * x, 200 * y, 60);
    drag(-200 * x, -200 * y, 70);
    liftThree(80);
    pad.tick(1000);
    expect(events).toEqual([['gesture', gesture]]);
  });

  it('waits for one axis to lead by half as much again', () => {
    three();
    drag(60, 41, 40);
    expect(events).toEqual([]);
    drag(60, 40, 50);
    expect(events).toEqual([['gesture', Gesture.SwipeRight]]);
  });

  it.each([
    [150, 1],
    [151, 0],
  ])('counts a third finger landing %ims after the first', (after, sent) => {
    three(after);
    drag(0, 80, after + 20);
    liftThree(after + 30);
    expect(events).toHaveLength(sent);
  });

  it('measures from where the fingers were once all three were down', () => {
    twoFingers(0);
    pad.move(1, 100, 230, 5);
    pad.move(2, 160, 230, 5);
    events = [];
    pad.down(3, 220, 230, 20);
    pad.move(1, 100, 270, 30);
    pad.move(2, 160, 270, 30);
    pad.move(3, 220, 270, 30);
    expect(events).toEqual([]);
    for (const id of [1, 2, 3]) pad.move(id, 40 + 60 * id, 280, 40);
    expect(events).toEqual([['gesture', Gesture.SwipeDown]]);
  });

  it('sends nothing for a direction with no assignment', () => {
    assign(Gesture.SwipeUp);
    three();
    drag(0, 80, 40);
    drag(0, -200, 50);
    liftThree(60);
    pad.tick(1000);
    expect(events).toEqual([]);
  });

  it('sends nothing for a tap with no assignment', () => {
    assign(Gesture.SwipeUp);
    three();
    liftThree(100);
    expect(events).toEqual([]);
  });

  it('does not tap with tap to click switched off', () => {
    pad.setOptions({ tapClick: false, dragLock: true, swipeNavigation: true, gestures: everyGesture });
    three();
    liftThree(100);
    expect(events).toEqual([]);
  });

  it('swipes with tap to click switched off', () => {
    pad.setOptions({ tapClick: false, dragLock: true, swipeNavigation: true, gestures: everyGesture });
    three();
    drag(0, 80, 40);
    expect(events).toEqual([['gesture', Gesture.SwipeDown]]);
  });

  it('is found from lifts that carry the rest of the way', () => {
    three();
    drag(30, 0, 30);
    pad.up(1, 60, 170, 200);
    pad.up(2, 60, 230, 200);
    pad.up(3, 60, 290, 200);
    expect(events).toEqual([['gesture', Gesture.SwipeRight]]);
  });

  it('sends nothing once a finger has left and the others move on', () => {
    three();
    drag(30, 0, 30);
    pad.up(3, 40);
    pad.move(1, 300, 200, 50);
    pad.move(2, 360, 200, 50);
    pad.up(1, 60);
    pad.up(2, 60);
    expect(events).toEqual([]);
  });

  it('sends nothing with a fourth finger', () => {
    three();
    pad.down(4, 280, 200, 30);
    drag(0, 80, 40);
    pad.move(4, 280, 280, 40);
    pad.up(4, 50);
    liftThree(60);
    expect(events).toEqual([]);
  });

  it('does not click for a brief touch right after a swipe', () => {
    three();
    drag(0, 80, 40);
    liftThree(50);
    events = [];
    tap(100, 4);
    expect(events).toEqual([]);
    tap(50 + defaultTuning.scrollTapGuardMs, 5);
    expect(events).toEqual([down]);
  });
});

describe('while the PC is paused', () => {
  const pause = (paused: boolean) =>
    pad.setOptions({
      tapClick: true,
      dragLock: true,
      swipeNavigation: true,
      gestures: everyGesture,
      paused,
    });

  /** Everything the machine might still send by itself. */
  function wait() {
    for (let t = 1000; t < 3000; t += 8) pad.tick(t);
  }

  it('forgets a drag under way and its release', () => {
    startDrag(0);
    events = [];
    pause(true);
    pad.move(2, 200, 100, 200);
    pad.up(2, 210);
    wait();
    expect(events).toEqual([]);
    expect(pad.needsTick()).toBe(false);
  });

  it('forgets the release a tap still owes', () => {
    tap(0);
    events = [];
    pause(true);
    wait();
    expect(events).toEqual([]);
  });

  it('forgets the glide of a scroll', () => {
    twoFingers(0);
    const t = flick(0);
    pad.up(1, t);
    pad.up(2, t);
    expect(pad.needsTick()).toBe(true);
    events = [];
    pause(true);
    wait();
    expect(events).toEqual([]);
  });

  it('takes no notice of any touch', () => {
    pause(true);
    tap(0);
    twoFingers(1000);
    flick(1000);
    pad.up(1, 1100);
    pad.up(2, 1100);
    for (const id of [1, 2, 3]) pad.down(id, 100 * id, 300, 2000);
    for (const id of [1, 2, 3]) pad.move(id, 100 * id, 200, 2010);
    for (const id of [1, 2, 3]) pad.up(id, 2020);
    wait();
    expect(events).toEqual([]);
  });

  it('keeps ignoring a finger that stayed down across the resume until it lifts', () => {
    pad.down(1, 100, 100, 0);
    pad.move(1, 120, 100, 10);
    events = [];
    pause(true);
    pad.down(2, 200, 100, 20);
    pause(false);
    for (const id of [1, 2]) {
      pad.move(id, 300, 100, 30);
      pad.up(id, 40);
    }
    wait();
    expect(events).toEqual([]);
    // Lifted and back, it works as before.
    pad.down(1, 100, 100, 4000);
    pad.move(1, 120, 100, 4010);
    expect(events).toEqual([['move', 20, 0]]);
  });

  it('takes a tap right after the resume, whatever had been scrolling before', () => {
    twoFingers(0);
    const t = flick(0);
    pause(true);
    pause(false);
    events = [];
    tap(t + 10);
    expect(events).toEqual([down]);
  });

  it('leaves a gesture alone when other settings change', () => {
    pad.down(1, 100, 100, 0);
    pad.move(1, 110, 100, 10);
    pause(false);
    pad.move(1, 115, 100, 20);
    expect(total('move')).toEqual([15, 0]);
  });
});
