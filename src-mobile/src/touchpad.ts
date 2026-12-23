import { Button, ButtonState, Gesture } from './protocol';

export interface Output {
  move(dx: number, dy: number): void;
  scroll(dx: number, dy: number): void;
  /** The change of ln(spacing of two fingers); positive zooms in. */
  pinch?(ratio: number): void;
  /** A three finger gesture that has an assignment. */
  gesture?(id: Gesture): void;
  button(b: Button, s: ButtonState): void;
  /** A tap has just turned into a drag. */
  dragStart?(): void;
  /** Whether a button outside the pad is down, which rules out a swipe. */
  buttonHeld?(): boolean;
}

export interface GestureTuning {
  moveThresholdPx: number;
  tapMaxMs: number;
  tapReleaseMs: number;
  dragLockMs: number;
  /** A touch landing this soon after scrolling is never a tap. */
  scrollTapGuardMs: number;
  /** Mean travel of two fingers at which they are no longer a tap. */
  twoFingerTapSlopPx: number;
  /** A two finger swipe goes back or forward if it travels this far sideways, */
  swipeMinPx: number;
  /** this many times further than it does up or down, */
  swipeAxisRatio: number;
  /** takes no longer than this from the second finger landing, */
  swipeMaxMs: number;
  /** and is still this fast in px/ms at the lift. */
  swipeMinSpeed: number;
  /** Two fingers pinch once their spacing has changed by this much, */
  pinchStartPx: number;
  /** and by this many times more than they have travelled together. */
  pinchRatio: number;
  /** A scroll that has travelled further than this stays a scroll. */
  pinchScrollLockPx: number;
  /** Lifts this close together are read as one, to find a pinch held back until then. */
  liftPairMs: number;
  /** A third finger must land within this of the first to swipe. */
  threeFingerJoinMs: number;
  /** Mean travel at which three fingers have swiped, */
  threeFingerSwipePx: number;
  /** once one axis leads the other by this much. */
  threeFingerAxisRatio: number;
  /** Speed in px/ms a scroll needs at lift to keep going. */
  inertiaStart: number;
  /** Share of the speed left after 1ms. */
  inertiaFriction: number;
  /** Speed in px/ms under which inertia ends. */
  inertiaStop: number;
  /** How far back the lift speed is measured. */
  velocityWindowMs: number;
  /** Longest step inertia advances at once, so a stalled timer cannot jump. */
  inertiaMaxStepMs: number;
  /** How often the page runs the machine's timers. */
  tickMs: number;
  /** How long a pointerup may trail the last touchend before it counts as lost. */
  lostLiftMs: number;
  /** Length of the haptic pulse. */
  vibrateMs: number;
  /**
   * A touch whose longer side is this many px or more is a resting palm. On an
   * iPad Air 4, in its steps of 20.8: a fingertip 62 to 83, a flat thumb up to
   * 125, a palm mostly 146 and more, with smaller parts that pass as fingers.
   */
  palmContactPx: number;
  /** Left to itself, the page looks for palms on screens this wide both ways. */
  palmMinScreenPx: number;
  /** How far apart a pointer event and its touch event may put one finger. */
  palmMatchPx: number;
}

export const defaultTuning: GestureTuning = {
  moveThresholdPx: 4,
  tapMaxMs: 250,
  tapReleaseMs: 180,
  dragLockMs: 400,
  scrollTapGuardMs: 300,
  twoFingerTapSlopPx: 2.5,
  swipeMinPx: 50,
  swipeAxisRatio: 2,
  swipeMaxMs: 300,
  swipeMinSpeed: 0.3,
  pinchStartPx: 10,
  pinchRatio: 1.5,
  pinchScrollLockPx: 24,
  liftPairMs: 100,
  threeFingerJoinMs: 150,
  threeFingerSwipePx: 50,
  threeFingerAxisRatio: 1.5,
  inertiaStart: 0.15,
  inertiaFriction: 0.998,
  inertiaStop: 0.03,
  velocityWindowMs: 80,
  inertiaMaxStepMs: 50,
  tickMs: 8,
  lostLiftMs: 50,
  vibrateMs: 10,
  palmContactPx: 135,
  palmMinScreenPx: 600,
  palmMatchPx: 10,
};

/**
 * What the fingers on the pad currently mean. `tapDrag` is a touch that follows
 * a tap while the left button is still down; `two` scrolls until it turns into
 * a `pinch`; `three` waits for a swipe; `none` ignores motion until every
 * finger has lifted.
 */
type Mode = 'single' | 'tapDrag' | 'drag' | 'two' | 'pinch' | 'three' | 'none';

interface Finger {
  x: number;
  y: number;
  /** Where the movement threshold is measured from. */
  anchorX: number;
  anchorY: number;
  /** Where a pinch or a three finger swipe is measured from. */
  fromX: number;
  fromY: number;
}

export interface Options {
  tapClick: boolean;
  dragLock: boolean;
  swipeNavigation: boolean;
  pinchZoom?: boolean;
  /** The three finger gestures that have an assignment. */
  gestures?: readonly Gesture[];
  /** The PC takes no input: no touch counts, then or later. */
  paused?: boolean;
}

/** The spacing of two fingers, never 0 so that it has a logarithm. */
const spacing = (ax: number, ay: number, bx: number, by: number) =>
  Math.max(1, Math.hypot(ax - bx, ay - by));

interface Sample {
  t: number;
  x: number;
  y: number;
}

export class TouchpadMachine {
  private fingers = new Map<number, Finger>();
  private mode: Mode = 'none';
  private options: Required<Options> = {
    tapClick: true,
    dragLock: true,
    swipeNavigation: true,
    pinchZoom: true,
    // Nothing is assigned until the PC says so.
    gestures: [],
    paused: false,
  };

  private startT = 0;
  private maxFingers = 0;
  private moved = false;
  private noTap = false;
  /** The cursor or scroll has passed the threshold and is being sent. */
  private active = false;
  private dragId = 0;
  /** A third finger stopped the gesture before anything moved: it can be taken back. */
  private undoable = false;
  /** The fingers now down have scrolled. */
  private scrolled = false;
  /** When a scroll, its lift or its glide was last seen. */
  private lastScrollT = -Infinity;
  /** When the pair now scrolling was formed. */
  private pairT = 0;
  /** Cancelled, or begun as a tap-drag: no swipe until every finger has lifted. */
  private noSwipe = false;
  /** How far the first of a pair to leave had travelled. */
  private gone: { x: number; y: number } | null = null;
  /** The other finger of a pair whose first finger has ended its scroll. */
  private partner: Finger | null = null;

  /** The two fingers that scroll or pinch, kept after either has lifted. */
  private pair: [Finger, Finger] | null = null;
  private fromSpacing = 0;
  private lastSpacing = 0;
  /** The pair has scrolled too far to become a pinch. */
  private pinchLocked = false;
  /** The other finger of a pinch whose first finger has lifted. */
  private zoomPartner: Finger | null = null;
  /** The finger of the pair that has reported since the pinch was last judged. */
  private reported: Finger | null = null;
  /** The finger left when the other ended a pair not yet judged a pinch. */
  private unjudged: { finger: Finger; t: number } | null = null;
  /** Summed travel of the fingers that have left a three finger swipe. */
  private goneX = 0;
  private goneY = 0;

  /** Delayed left Up after a tap or a drag lift. */
  private release: { at: number; kind: 'tap' | 'lock' } | null = null;
  /** Cumulative scroll positions, for the speed at lift. */
  private samples: Sample[] = [];
  private inertia: { vx: number; vy: number; t: number } | null = null;

  constructor(
    private out: Output,
    private tuning: GestureTuning = defaultTuning,
  ) {}

  setOptions(o: Options): void {
    this.options = {
      tapClick: o.tapClick,
      dragLock: o.dragLock,
      swipeNavigation: o.swipeNavigation,
      pinchZoom: o.pinchZoom ?? true,
      gestures: o.gestures ?? [],
      paused: o.paused ?? false,
    };
    // A finger that is down now stays unknown, so it is ignored until it lifts.
    if (this.options.paused) this.reset();
  }

  down(id: number, x: number, y: number, t: number): void {
    if (this.options.paused) return;
    this.advance(t);
    const stopsInertia = this.inertia !== null;
    this.stopInertia();
    const first = this.fingers.size === 0;
    this.fingers.set(id, { x, y, anchorX: x, anchorY: y, fromX: x, fromY: y });

    if (first) {
      this.startT = t;
      this.maxFingers = 0;
      this.moved = false;
      this.noTap = false;
      this.active = false;
      this.undoable = false;
      this.scrolled = false;
      this.noSwipe = false;
      this.gone = null;
      this.partner = null;
      this.pair = null;
      this.zoomPartner = null;
      this.mode = 'single';
    }
    this.unjudged = null;
    // A touch that only stops the scroll, or follows it closely, must not click.
    this.noTap ||= stopsInertia || t - this.lastScrollT < this.tuning.scrollTapGuardMs;

    if (this.release) {
      // Only a tap or a drag leaves a release behind: this touch may continue it.
      this.mode = this.release.kind === 'tap' ? 'tapDrag' : 'drag';
      this.noTap ||= this.mode === 'drag';
      this.noSwipe = true;
      this.release = null;
      this.dragId = id;
      this.active = false;
    } else if (!first) {
      this.join(t);
    }
    this.maxFingers = Math.max(this.maxFingers, this.fingers.size);
  }

  move(id: number, x: number, y: number, t: number): void {
    const finger = this.fingers.get(id);
    if (!finger) return;
    // Its moves are not held back, so whatever it does now is something else.
    if (this.unjudged?.finger === finger) this.unjudged = null;
    const dx = x - finger.x;
    const dy = y - finger.y;
    finger.x = x;
    finger.y = y;
    const travelX = x - finger.anchorX;
    const travelY = y - finger.anchorY;
    const past = Math.hypot(travelX, travelY) >= this.tuning.moveThresholdPx;
    this.moved ||= past;
    if (past) this.undoable = false;

    if (this.mode === 'tapDrag' && past) this.startDrag();

    if (this.mode === 'single' || (this.mode === 'drag' && id === this.dragId)) {
      if (this.active) {
        this.out.move(dx, dy);
      } else if (past) {
        this.active = true;
        this.out.move(travelX, travelY);
      }
    } else if (this.mode === 'pinch') {
      if (this.pair?.includes(finger)) this.sendPinch(t);
    } else if (this.mode === 'three') {
      // A finger has left, so this is no longer a swipe by three.
      if (this.fingers.size < 3) this.mode = 'none';
      else this.judgeThree(t);
    } else if (this.mode === 'two' && this.fingers.size === 2) {
      const [a, b] = [...this.fingers.values()] as [Finger, Finger];
      this.judgePair(a.x - a.anchorX + b.x - b.anchorX, a.y - a.anchorY + b.y - b.anchorY);
      if (this.active) {
        this.scrollBy(dx / 2, dy / 2, t);
      } else if (past) {
        this.active = true;
        let meanX = 0;
        let meanY = 0;
        for (const f of this.fingers.values()) {
          meanX += (f.x - f.anchorX) / 2;
          meanY += (f.y - f.anchorY) / 2;
        }
        this.scrollBy(meanX, meanY, t);
      }
      // After the scroll, which is never held back to find a pinch out.
      this.judgePinch(finger, t);
    }
  }

  /** `x` and `y` are where the finger left the pad, if known. */
  up(id: number, t: number, x?: number, y?: number): void {
    const finger = this.fingers.get(id);
    if (!finger) return;
    // The browser may hold back moves inside its touch slop, leaving the lift to
    // report them. A lone finger's are ignored: the cursor must not jump.
    if (this.maxFingers > 1) {
      const zoomed = this.pinchAtLift(finger, x ?? finger.x, y ?? finger.y, t);
      if (x !== undefined && y !== undefined) this.settle(id, finger, x, y, t);
      // The first lift may have started a glide before the pinch showed.
      if (zoomed) this.inertia = null;
    }
    this.fingers.delete(id);
    if (this.scrolled) this.lastScrollT = t;

    if (this.mode === 'tapDrag') {
      if (t - this.startT > this.tuning.tapMaxMs) {
        this.liftDrag(t);
      } else {
        this.button(ButtonState.Up);
        this.mode = 'none';
        if (this.options.tapClick) this.tapLeft(t);
      }
      this.noTap = true;
    } else if (this.mode === 'drag') {
      if (id === this.dragId) this.liftDrag(t);
    } else if (this.mode === 'pinch') {
      const [a, b] = this.pair!;
      if (finger === a || finger === b) {
        this.zoomPartner = finger === a ? b : a;
        this.mode = 'none';
      }
    } else if (this.mode === 'three') {
      if (this.undoable) {
        this.startTwo(t);
      } else {
        this.goneX += finger.x - finger.fromX;
        this.goneY += finger.y - finger.fromY;
        this.judgeThree(t);
      }
    } else if (this.mode === 'two') {
      this.gone = { x: finger.x - finger.anchorX, y: finger.y - finger.anchorY };
      if (this.active) {
        const other = [...this.fingers.values()][0];
        if (other && this.options.pinchZoom && !this.pinchLocked) {
          this.unjudged = { finger: other, t };
        }
        if (!other || !this.swipe(other.x - other.anchorX, other.y - other.anchorY, t)) {
          this.startInertia(t);
          this.partner = other ?? null;
        }
        this.mode = 'none';
      } else {
        this.leaveTwo();
      }
    } else if (this.undoable) {
      this.startTwo(t);
    }

    if (this.fingers.size === 0) this.endSession(t);
  }

  cancel(id: number, t: number): void {
    const finger = this.fingers.get(id);
    if (!finger) return;
    this.fingers.delete(id);
    this.noTap = true;
    this.noSwipe = true;
    this.unjudged = null;
    const holding = this.mode === 'tapDrag' || (this.mode === 'drag' && id === this.dragId);
    if (holding) this.button(ButtonState.Up);
    const pinching = this.mode === 'pinch' && this.pair!.includes(finger);
    if (holding || pinching || (this.mode === 'two' && this.active)) this.mode = 'none';
    else if (this.mode === 'two') this.leaveTwo();
    else if (this.undoable) this.startTwo(t);
    else if (this.mode === 'three') this.mode = 'none';
    if (this.fingers.size === 0) this.mode = 'none';
  }

  /** The fingers down now; the function returned cancels those still down. */
  snapshot(): () => void {
    const taken = [...this.fingers];
    return () => {
      // A finger that has landed since is another object, whatever its id.
      for (const [id, finger] of taken) {
        if (this.fingers.get(id) === finger) this.cancel(id, performance.now());
      }
    };
  }

  tick(t: number): void {
    this.advance(t);
    if (!this.inertia) return;
    const { vx, vy } = this.inertia;
    const dt = Math.min(t - this.inertia.t, this.tuning.inertiaMaxStepMs);
    if (dt <= 0) return;
    const decay = this.tuning.inertiaFriction ** dt;
    this.inertia = { vx: vx * decay, vy: vy * decay, t };
    this.lastScrollT = t;
    this.out.scroll(this.inertia.vx * dt, this.inertia.vy * dt);
    if (Math.hypot(this.inertia.vx, this.inertia.vy) < this.tuning.inertiaStop) {
      this.inertia = null;
    }
  }

  needsTick(): boolean {
    return this.release !== null || this.inertia !== null || this.mode === 'tapDrag';
  }

  stopInertia(): void {
    this.inertia = null;
  }

  reset(): void {
    this.fingers.clear();
    this.mode = 'none';
    this.undoable = false;
    this.release = null;
    this.inertia = null;
    this.scrolled = false;
    this.lastScrollT = -Infinity;
    this.pair = null;
    this.partner = null;
    this.zoomPartner = null;
    this.unjudged = null;
  }

  /** Takes in the last position of a finger of a multi finger gesture. */
  private settle(id: number, finger: Finger, x: number, y: number, t: number): void {
    const dx = x - finger.x;
    const dy = y - finger.y;
    if (this.mode === 'two' || this.mode === 'pinch') {
      if (dx !== 0 || dy !== 0) this.move(id, x, y, t);
      return;
    }
    if (this.mode === 'three') {
      finger.x = x;
      finger.y = y;
      this.moved ||=
        Math.hypot(x - finger.anchorX, y - finger.anchorY) >= this.tuning.moveThresholdPx;
      return;
    }
    // The rest of a pinch whose other finger left first.
    if (finger === this.zoomPartner) {
      if (dx === 0 && dy === 0) return;
      const [a, b] = this.pair!;
      const gone = finger === a ? b : a;
      const before = spacing(finger.x, finger.y, gone.x, gone.y);
      this.out.pinch?.(Math.log(spacing(x, y, gone.x, gone.y) / before));
      this.lastScrollT = t;
      return;
    }
    const travelX = x - finger.anchorX;
    const travelY = y - finger.anchorY;
    this.moved ||= Math.hypot(travelX, travelY) >= this.tuning.moveThresholdPx;
    if (this.gone) this.judgePair(this.gone.x + travelX, this.gone.y + travelY);
    // The rest of a scroll whose other finger left first. Only now are both ends
    // of the pair known, so a swipe the browser held back shows here.
    if (finger === this.partner && (dx !== 0 || dy !== 0)) {
      this.scrollBy(dx / 2, dy / 2, t);
      if (this.swipe(travelX, travelY, t)) this.inertia = null;
    }
  }

  /**
   * Sends Back or Forward if the pair made a swipe. `x` and `y` are the travel
   * of the finger still to be added to that of the first to leave.
   */
  private swipe(x: number, y: number, t: number): boolean {
    const { gone, tuning } = this;
    const allowed =
      this.options.swipeNavigation &&
      !this.noSwipe &&
      this.maxFingers === 2 &&
      !this.out.buttonHeld?.();
    if (!allowed || !gone || t - this.pairT > tuning.swipeMaxMs) return false;
    const dx = (gone.x + x) / 2;
    const dy = (gone.y + y) / 2;
    if (Math.abs(dx) < tuning.swipeMinPx) return false;
    if (Math.abs(dx) < tuning.swipeAxisRatio * Math.abs(dy)) return false;
    const speed = (this.liftVelocity(t)?.vx ?? 0) * Math.sign(dx);
    if (speed < tuning.swipeMinSpeed) return false;
    this.out.button(dx > 0 ? Button.Back : Button.Forward, ButtonState.Click);
    return true;
  }

  /**
   * Turns the pair into a pinch if their spacing has changed much more than
   * they have travelled. `finger` is the one that has just moved.
   */
  private judgePinch(finger: Finger, t: number): void {
    if (!this.options.pinchZoom || this.pinchLocked || !this.pair) return;
    // The two fingers report one at a time, so judging after the first would
    // read a scroll with one finger above the other as a pinch. Wait for the
    // second, or for the first again, which shows that the other is resting.
    if (this.reported === null) {
      this.reported = finger;
      return;
    }
    if (this.reported !== finger) this.reported = null;
    const [a, b] = this.pair;
    const travel = this.pairTravel(a.x, a.y, b.x, b.y);
    if (this.spreads(spacing(a.x, a.y, b.x, b.y), travel)) {
      this.startPinch(t);
    } else if (this.active && travel > this.tuning.pinchScrollLockPx) {
      this.pinchLocked = true;
    }
  }

  /** How far the middle of the pair has travelled, with one finger at each point. */
  private pairTravel(ax: number, ay: number, bx: number, by: number): number {
    const [a, b] = this.pair!;
    return Math.hypot(ax - a.fromX + bx - b.fromX, ay - a.fromY + by - b.fromY) / 2;
  }

  private spreads(now: number, travel: number): boolean {
    const change = Math.abs(now - this.fromSpacing);
    return change >= this.tuning.pinchStartPx && change >= this.tuning.pinchRatio * travel;
  }

  private startPinch(t: number): void {
    this.mode = 'pinch';
    this.markPinched(t);
    this.lastSpacing = this.fromSpacing;
    this.sendPinch(t);
  }

  /** A pinch never taps, swipes or glides, and no click follows it closely. */
  private markPinched(t: number): void {
    this.noTap = true;
    this.noSwipe = true;
    this.scrolled = true;
    this.lastScrollT = t;
    this.stopInertia();
  }

  private sendPinch(t: number): void {
    const [a, b] = this.pair!;
    const now = spacing(a.x, a.y, b.x, b.y);
    this.out.pinch?.(Math.log(now / this.lastSpacing));
    this.lastSpacing = now;
    this.lastScrollT = t;
  }

  /**
   * Finds a pinch whose moves the browser held back until the lifts: only once
   * the second finger lifts, at (x, y), are both ends of the pair known. If the
   * first lift carried no movement, the finger left is a lone one and stays so.
   */
  private pinchAtLift(finger: Finger, x: number, y: number, t: number): boolean {
    const unjudged = this.unjudged;
    if (!unjudged || unjudged.finger !== finger || !this.pair) return false;
    this.unjudged = null;
    if (t - unjudged.t > this.tuning.liftPairMs || this.pinchLocked) return false;
    const [a, b] = this.pair;
    const other = finger === a ? b : a;
    const now = spacing(x, y, other.x, other.y);
    if (!this.spreads(now, this.pairTravel(x, y, other.x, other.y))) return false;
    this.markPinched(t);
    this.out.pinch?.(Math.log(now / this.fromSpacing));
    return true;
  }

  /** `x` and `y` are the summed travel of two fingers. */
  private judgePair(x: number, y: number): void {
    this.noTap ||= Math.hypot(x, y) / 2 >= this.tuning.twoFingerTapSlopPx;
  }

  /** Runs the timers that are due. */
  private advance(t: number): void {
    if (this.release && t >= this.release.at) {
      this.release = null;
      this.button(ButtonState.Up);
    }
    if (this.mode === 'tapDrag' && t - this.startT > this.tuning.tapMaxMs) {
      this.startDrag();
    }
  }

  private button(state: ButtonState): void {
    this.out.button(Button.Left, state);
  }

  private tapLeft(t: number): void {
    this.button(ButtonState.Down);
    this.release = { at: t + this.tuning.tapReleaseMs, kind: 'tap' };
  }

  private startDrag(): void {
    this.mode = 'drag';
    this.noTap = true;
    this.out.dragStart?.();
  }

  private liftDrag(t: number): void {
    this.mode = 'none';
    if (this.options.dragLock) {
      this.release = { at: t + this.tuning.dragLockMs, kind: 'lock' };
    } else {
      this.button(ButtonState.Up);
    }
  }

  /** Another finger has landed during a gesture. */
  private join(t: number): void {
    // A pinch lasts until one of its own fingers leaves.
    if (this.mode === 'drag' || this.mode === 'pinch') return;
    // Ignored, as are a fourth finger and one that replaces a lifted third.
    if (this.mode === 'none' || this.mode === 'three') {
      this.mode = 'none';
      this.undoable = false;
      return;
    }
    if (this.mode === 'tapDrag') this.button(ButtonState.Up);
    if (this.fingers.size > 2) {
      this.undoable = !this.active;
      const swipes = this.fingers.size === 3 && t - this.startT <= this.tuning.threeFingerJoinMs;
      if (swipes) this.startThree();
      else this.mode = 'none';
    } else {
      this.startTwo(t);
    }
  }

  private startTwo(t: number): void {
    this.undoable = false;
    this.pairT = t;
    this.gone = null;
    this.partner = null;
    this.mode = 'two';
    this.active = false;
    this.samples = [];
    this.anchorFingers();
    this.measureFromHere();
    this.pair = [...this.fingers.values()] as [Finger, Finger];
    const [a, b] = this.pair;
    this.fromSpacing = spacing(a.x, a.y, b.x, b.y);
    this.pinchLocked = false;
    this.reported = null;
  }

  private startThree(): void {
    this.mode = 'three';
    this.goneX = this.goneY = 0;
    this.measureFromHere();
  }

  private measureFromHere(): void {
    for (const f of this.fingers.values()) {
      f.fromX = f.x;
      f.fromY = f.y;
    }
  }

  /** Sends the gesture as soon as the three fingers have swiped. */
  private judgeThree(t: number): void {
    let x = this.goneX;
    let y = this.goneY;
    for (const f of this.fingers.values()) {
      x += f.x - f.fromX;
      y += f.y - f.fromY;
    }
    x /= 3;
    y /= 3;
    if (Math.hypot(x, y) < this.tuning.threeFingerSwipePx) return;
    const [main, cross] = Math.abs(x) > Math.abs(y) ? [x, y] : [y, x];
    if (Math.abs(main) < this.tuning.threeFingerAxisRatio * Math.abs(cross)) return;
    const id =
      main === x
        ? x > 0
          ? Gesture.SwipeRight
          : Gesture.SwipeLeft
        : y > 0
          ? Gesture.SwipeDown
          : Gesture.SwipeUp;
    this.mode = 'none';
    this.noTap = true;
    this.scrolled = true;
    this.lastScrollT = t;
    this.sendGesture(id);
  }

  private sendGesture(id: Gesture): void {
    if (this.options.gestures.includes(id)) this.out.gesture?.(id);
  }

  /** A finger left before any scrolling: the one remaining moves the cursor again. */
  private leaveTwo(): void {
    if (this.fingers.size !== 1) return;
    this.mode = 'single';
    this.anchorFingers();
  }

  /** Measures the movement threshold from where the fingers are now. */
  private anchorFingers(): void {
    for (const f of this.fingers.values()) {
      f.anchorX = f.x;
      f.anchorY = f.y;
    }
  }

  private scrollBy(dx: number, dy: number, t: number): void {
    const last = this.samples.at(-1) ?? { t: this.startT, x: 0, y: 0 };
    if (this.samples.length === 0) this.samples.push(last);
    this.samples.push({ t, x: last.x + dx, y: last.y + dy });
    while (this.samples.length > 2 && this.samples[1]!.t <= t - this.tuning.velocityWindowMs) {
      this.samples.shift();
    }
    this.scrolled = true;
    this.lastScrollT = t;
    this.out.scroll(dx, dy);
  }

  private startInertia(t: number): void {
    const v = this.liftVelocity(t);
    if (v && Math.hypot(v.vx, v.vy) >= this.tuning.inertiaStart) this.inertia = { ...v, t };
  }

  /** The speed of the scroll over the last moments before `t`. */
  private liftVelocity(t: number): { vx: number; vy: number } | null {
    const since = t - this.tuning.velocityWindowMs;
    // The position held as the window opened: resting before lift means no speed.
    const from = this.samples.findLast((s) => s.t <= since) ?? this.samples[0];
    const to = this.samples.at(-1);
    if (!from || !to) return null;
    const span = t - Math.max(from.t, since);
    if (span <= 0) return null;
    return { vx: (to.x - from.x) / span, vy: (to.y - from.y) / span };
  }

  private endSession(t: number): void {
    this.mode = 'none';
    const tapped =
      this.options.tapClick &&
      !this.moved &&
      !this.noTap &&
      t - this.startT <= this.tuning.tapMaxMs;
    if (!tapped) return;
    if (this.maxFingers === 1) this.tapLeft(t);
    else if (this.maxFingers === 2) this.out.button(Button.Right, ButtonState.Click);
    else if (this.maxFingers === 3) this.sendGesture(Gesture.Tap);
  }
}
