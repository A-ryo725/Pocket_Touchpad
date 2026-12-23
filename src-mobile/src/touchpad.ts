import { Button, ButtonState } from './protocol';

export interface Output {
  move(dx: number, dy: number): void;
  scroll(dx: number, dy: number): void;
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
  inertiaStart: 0.15,
  inertiaFriction: 0.998,
  inertiaStop: 0.03,
  velocityWindowMs: 80,
  inertiaMaxStepMs: 50,
  tickMs: 8,
  lostLiftMs: 50,
  vibrateMs: 10,
};

/**
 * What the fingers on the pad currently mean. `tapDrag` is a touch that follows
 * a tap while the left button is still down; `none` ignores motion until every
 * finger has lifted.
 */
type Mode = 'single' | 'tapDrag' | 'drag' | 'two' | 'none';

interface Finger {
  x: number;
  y: number;
  /** Where the movement threshold is measured from. */
  anchorX: number;
  anchorY: number;
}

interface Sample {
  t: number;
  x: number;
  y: number;
}

export class TouchpadMachine {
  private fingers = new Map<number, Finger>();
  private mode: Mode = 'none';
  private options = { tapClick: true, dragLock: true, swipeNavigation: true };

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

  /** Delayed left Up after a tap or a drag lift. */
  private release: { at: number; kind: 'tap' | 'lock' } | null = null;
  /** Cumulative scroll positions, for the speed at lift. */
  private samples: Sample[] = [];
  private inertia: { vx: number; vy: number; t: number } | null = null;

  constructor(
    private out: Output,
    private tuning: GestureTuning = defaultTuning,
  ) {}

  setOptions(o: { tapClick: boolean; dragLock: boolean; swipeNavigation: boolean }): void {
    this.options = {
      tapClick: o.tapClick,
      dragLock: o.dragLock,
      swipeNavigation: o.swipeNavigation,
    };
  }

  down(id: number, x: number, y: number, t: number): void {
    this.advance(t);
    const stopsInertia = this.inertia !== null;
    this.stopInertia();
    const first = this.fingers.size === 0;
    this.fingers.set(id, { x, y, anchorX: x, anchorY: y });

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
      this.mode = 'single';
    }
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
    }
  }

  /** `x` and `y` are where the finger left the pad, if known. */
  up(id: number, t: number, x?: number, y?: number): void {
    const finger = this.fingers.get(id);
    if (!finger) return;
    // The browser may hold back moves inside its touch slop, leaving the lift to
    // report them. A lone finger's are ignored: the cursor must not jump.
    if (this.maxFingers > 1 && x !== undefined && y !== undefined) {
      this.settle(id, finger, x, y, t);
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
    } else if (this.mode === 'two') {
      this.gone = { x: finger.x - finger.anchorX, y: finger.y - finger.anchorY };
      if (this.active) {
        const other = [...this.fingers.values()][0];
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
    if (!this.fingers.delete(id)) return;
    this.noTap = true;
    this.noSwipe = true;
    const holding = this.mode === 'tapDrag' || (this.mode === 'drag' && id === this.dragId);
    if (holding) this.button(ButtonState.Up);
    if (holding || (this.mode === 'two' && this.active)) this.mode = 'none';
    else if (this.mode === 'two') this.leaveTwo();
    else if (this.undoable) this.startTwo(t);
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
  }

  /** Takes in the last position of a finger of a multi finger gesture. */
  private settle(id: number, finger: Finger, x: number, y: number, t: number): void {
    const dx = x - finger.x;
    const dy = y - finger.y;
    if (this.mode === 'two') {
      if (dx !== 0 || dy !== 0) this.move(id, x, y, t);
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
    if (this.mode === 'drag') return;
    if (this.mode === 'none') {
      this.undoable = false;
      return;
    }
    if (this.mode === 'tapDrag') this.button(ButtonState.Up);
    if (this.fingers.size > 2) {
      this.undoable = !this.active;
      this.mode = 'none';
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
    else if (this.maxFingers === 3) this.out.button(Button.Middle, ButtonState.Click);
  }
}
