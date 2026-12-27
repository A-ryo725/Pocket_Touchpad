import type { Snapshot } from './lifts';
import { PenPhase, type Mode } from './protocol';
import { defaultTuning } from './touchpad';

type PenEvent = Pick<
  PointerEvent,
  'pointerId' | 'pointerType' | 'clientX' | 'clientY' | 'pressure'
>;
/** `touchType` is Safari's. */
type PenTouch = Pick<Touch, 'clientX' | 'clientY'> & { touchType?: string };
type Frame = Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>;
/** `x` and `y` are 0 to 65535 across the frame, `pressure` 0 to 1024. */
type PenOut = (phase: PenPhase, x: number, y: number, pressure: number) => void;

const POSITIONS = 65535;
const MAX_PRESSURE = 1024;

const share = (at: number, from: number, size: number) =>
  Math.min(1, Math.max(0, (at - from) / size));

/**
 * Turns the events of a pen into where it is on the PC's screen, which the
 * frame stands for. One pen at a time.
 */
export function createPen(frame: () => Frame, out: PenOut) {
  let mode: Mode = 'touchpad';
  /** The pen now touching; `outside` if it landed off the frame, so not to draw. */
  let stroke: { pointerId: number; outside: boolean; x: number; y: number } | null = null;
  /** The PC has a pen over or on its screen. */
  let there = false;

  function send(phase: PenPhase, e: PenEvent) {
    const { left, top, width, height } = frame();
    out(
      phase,
      Math.round(share(e.clientX, left, width) * POSITIONS),
      Math.round(share(e.clientY, top, height) * POSITIONS),
      phase === PenPhase.Contact ? Math.max(1, Math.round(e.pressure * MAX_PRESSURE)) : 0,
    );
    there = phase !== PenPhase.Leave;
  }

  function inside({ clientX, clientY }: PenEvent): boolean {
    const { left, top, width, height } = frame();
    return (
      clientX >= left && clientX <= left + width && clientY >= top && clientY <= top + height
    );
  }

  /** The PC has let go of the pen, or is about to: nothing is sent. */
  function reset() {
    stroke = null;
    there = false;
  }

  /** Whether another pen is drawing. */
  const busy = (e: PenEvent) => stroke !== null && stroke.pointerId !== e.pointerId;

  return {
    setMode(next: Mode) {
      if (next !== mode) reset();
      mode = next;
    },
    /** Whether a pointer is to be ignored: only pens count on a pen tablet. */
    blocks: (e: Pick<PointerEvent, 'pointerType'>) => mode === 'pen' && e.pointerType !== 'pen',
    /** Whether a pointer on the pad is handled as the pen. */
    takes: (e: Pick<PointerEvent, 'pointerType'>) => mode !== 'touchpad' && e.pointerType === 'pen',
    /** Whether a touch is the pen's, rather than of a hand resting beside it. */
    isTouch({ clientX, clientY, touchType }: PenTouch): boolean {
      if (touchType) return touchType === 'stylus';
      return (
        stroke !== null &&
        Math.hypot(clientX - stroke.x, clientY - stroke.y) <= defaultTuning.palmMatchPx
      );
    },
    down(e: PenEvent) {
      if (busy(e)) return;
      stroke = { pointerId: e.pointerId, outside: !inside(e), x: e.clientX, y: e.clientY };
      if (!stroke.outside) send(PenPhase.Contact, e);
    },
    move(e: PenEvent) {
      if (busy(e)) return;
      if (stroke) [stroke.x, stroke.y] = [e.clientX, e.clientY];
      if (stroke?.outside) return;
      // A stroke is held at the edge; a pen in the air goes over it.
      if (stroke) send(PenPhase.Contact, e);
      else if (inside(e)) send(PenPhase.Hover, e);
      else if (there) send(PenPhase.Leave, e);
    },
    up(e: PenEvent) {
      if (stroke?.pointerId !== e.pointerId) return;
      if (!stroke.outside) send(PenPhase.Hover, e);
      stroke = null;
    },
    /** For pointerleave, which follows the lift of a pen not seen in the air, and pointercancel. */
    leave(e: PenEvent) {
      if (busy(e)) return;
      stroke = null;
      if (there) send(PenPhase.Leave, e);
    },
    reset,
    /** The stroke under way now; the function returned ends it if it still is. */
    snapshot: (() => {
      const taken = stroke;
      return () => {
        if (!taken || stroke !== taken) return;
        reset();
        if (!taken.outside) out(PenPhase.Leave, 0, 0, 0);
      };
    }) satisfies Snapshot,
  };
}
