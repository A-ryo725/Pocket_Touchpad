/** `centre` is a share of the radius; a finger lifted there within `tapMs` is a tap. */
export const dialTuning = { stepDegrees: 15, centre: 0.35, tapMs: 500 };

/** Centre and radius, in CSS px. */
export interface Circle {
  x: number;
  y: number;
  radius: number;
}

/** `steps` is positive to the right and never 0. */
export interface DialOutput {
  turn(steps: number): void;
  tap(): void;
}

/** Degrees. Summed angles fall a hair short of a whole step. */
const SLACK = 1e-6;

/** How close to (0, 0) the straight way from a to b comes. */
function nearest(ax: number, ay: number, bx: number, by: number): number {
  const dx = bx - ax;
  const dy = by - ay;
  const length = dx * dx + dy * dy;
  const along = length ? Math.min(1, Math.max(0, -(ax * dx + ay * dy) / length)) : 0;
  return Math.hypot(ax + along * dx, ay + along * dy);
}

interface Finger {
  id: number;
  circle: Circle;
  /** From the centre of the dial. */
  x: number;
  y: number;
  /** Where it is counted from; null while in the centre. */
  angle: number | null;
  /** Degrees not yet made into a step. */
  turned: number;
  /** When it landed, while it may still be a tap. */
  tapFrom: number | null;
}

/** Turns a finger going round into steps. One finger at a time. */
export class Dial {
  private finger: Finger | null = null;

  constructor(
    private readonly out: DialOutput,
    private readonly tuning = dialTuning,
  ) {}

  get pointer(): number | null {
    return this.finger?.id ?? null;
  }

  /** Returns whether it took the pointer. */
  down(id: number, x: number, y: number, circle: Circle, now: number): boolean {
    const dx = x - circle.x;
    const dy = y - circle.y;
    const distance = Math.hypot(dx, dy);
    if (this.finger || distance > circle.radius) return false;
    const central = distance <= circle.radius * this.tuning.centre;
    this.finger = {
      id,
      circle,
      x: dx,
      y: dy,
      angle: central ? null : degrees(dx, dy),
      turned: 0,
      tapFrom: central ? now : null,
    };
    return true;
  }

  move(id: number, x: number, y: number): void {
    const finger = this.finger;
    if (finger?.id !== id) return;
    const dx = x - finger.circle.x;
    const dy = y - finger.circle.y;
    const centre = finger.circle.radius * this.tuning.centre;
    // A fast finger may cross the centre with nothing reported inside it.
    const crossed = nearest(finger.x, finger.y, dx, dy) <= centre;
    finger.x = dx;
    finger.y = dy;
    if (Math.hypot(dx, dy) <= centre) {
      finger.angle = null;
      return;
    }
    finger.tapFrom = null;
    const from = finger.angle;
    finger.angle = degrees(dx, dy);
    if (from === null || crossed) return;
    // The short way round, so that passing 180 degrees does not turn it back.
    finger.turned += ((finger.angle - from + 540) % 360) - 180;
    const step = this.tuning.stepDegrees;
    const steps = Math.trunc((finger.turned + Math.sign(finger.turned) * SLACK) / step);
    if (!steps) return;
    finger.turned -= steps * step;
    this.out.turn(steps);
  }

  up(id: number, now: number): void {
    const finger = this.finger;
    if (finger?.id !== id) return;
    this.finger = null;
    if (finger.tapFrom !== null && now - finger.tapFrom <= this.tuning.tapMs) this.out.tap();
  }

  cancel(id: number): void {
    if (this.finger?.id === id) this.finger = null;
  }
}

/** Clockwise from the right, as y grows downwards on the screen. */
function degrees(x: number, y: number): number {
  return (Math.atan2(y, x) * 180) / Math.PI;
}
