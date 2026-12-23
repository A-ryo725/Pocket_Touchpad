import { Button, ButtonState } from './protocol';

export interface Output {
  move(dx: number, dy: number): void;
  scroll(dx: number, dy: number): void;
  button(b: Button, s: ButtonState): void;
  /** A tap has just turned into a drag. */
  dragStart?(): void;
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
  private options = { tapClick: true, dragLock: true };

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
  /** How far the first of a pair had travelled, when it left before scrolling. */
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

  setOptions(o: { tapClick: boolean; dragLock: boolean }): void {
    this.options = { tapClick: o.tapClick, dragLock: o.dragLock };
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
      this.release = null;
      this.dragId = id;
      this.active = false;
    } else if (!first) {
      this.join();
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
      if (this.active) {
        this.startInertia(t);
        this.mode = 'none';
        this.partner = [...this.fingers.values()][0] ?? null;
      } else {
        this.gone = { x: finger.x - finger.anchorX, y: finger.y - finger.anchorY };
        this.leaveTwo();
      }
    } else if (this.undoable) {
      this.startTwo();
    }

    if (this.fingers.size === 0) this.endSession(t);
  }

  cancel(id: number, _t: number): void {
    if (!this.fingers.delete(id)) return;
    this.noTap = true;
    const holding = this.mode === 'tapDrag' || (this.mode === 'drag' && id === this.dragId);
    if (holding) this.button(ButtonState.Up);
    if (holding || (this.mode === 'two' && this.active)) this.mode = 'none';
    else if (this.mode === 'two') this.leaveTwo();
    else if (this.undoable) this.startTwo();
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
    // The rest of a scroll whose other finger left first.
    if (finger === this.partner && (dx !== 0 || dy !== 0)) this.out.scroll(dx / 2, dy / 2);
    const travelX = x - finger.anchorX;
    const travelY = y - finger.anchorY;
    this.moved ||= Math.hypot(travelX, travelY) >= this.tuning.moveThresholdPx;
    if (this.gone) this.judgePair(this.gone.x + travelX, this.gone.y + travelY);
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
  private join(): void {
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
      this.startTwo();
    }
  }

  private startTwo(): void {
    this.undoable = false;
    this.gone = null;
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
    const since = t - this.tuning.velocityWindowMs;
    // The position held as the window opened: resting before lift means no speed.
    const from = this.samples.findLast((s) => s.t <= since) ?? this.samples[0];
    const to = this.samples.at(-1);
    if (!from || !to) return;
    const span = t - Math.max(from.t, since);
    if (span <= 0) return;
    const vx = (to.x - from.x) / span;
    const vy = (to.y - from.y) / span;
    if (Math.hypot(vx, vy) >= this.tuning.inertiaStart) this.inertia = { vx, vy, t };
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
