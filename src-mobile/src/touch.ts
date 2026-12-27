import type { Snapshot } from './lifts';
import { TouchPhase } from './protocol';

/** As many as the PC can hold down, numbered from 0. */
const MAX_FINGERS = 10;
const POSITIONS = 65535;

type FingerEvent = Pick<PointerEvent, 'pointerId' | 'clientX' | 'clientY'>;
type Frame = Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>;
/** `x` and `y` are 0 to 65535 across the picture. */
type TouchOut = (id: number, phase: TouchPhase, x: number, y: number) => void;

interface Finger {
  /** What the PC knows it by. */
  id: number;
  x: number;
  y: number;
}

const share = (at: number, from: number, size: number) =>
  Math.round(Math.min(1, Math.max(0, (at - from) / size)) * POSITIONS);

/**
 * Turns the fingers on the picture of the PC's screen, which the frame is, into
 * touches there. Every event is passed on as it comes: what is a tap, a scroll
 * or a long press is for the PC to say. A finger that lands off the picture is
 * never heard of; one that leaves it is held at its edge.
 */
export function createTouch(frame: () => Frame, out: TouchOut) {
  /** Those that are down, by pointer id. */
  const fingers = new Map<number, Finger>();

  function place(finger: Finger, e: FingerEvent, { left, top, width, height }: Frame) {
    finger.x = share(e.clientX, left, width);
    finger.y = share(e.clientY, top, height);
  }

  const tell = ({ id, x, y }: Finger, phase: TouchPhase) => out(id, phase, x, y);

  /**
   * Takes a touch back. On the PC that clicks nothing if it was the only finger;
   * beside others it arrives as an ordinary lift.
   */
  function cancel(pointerId: number) {
    const finger = fingers.get(pointerId);
    if (!finger) return;
    fingers.delete(pointerId);
    tell(finger, TouchPhase.Cancel);
  }

  function freeId(): number {
    const taken = new Set([...fingers.values()].map((finger) => finger.id));
    let id = 0;
    while (taken.has(id)) id++;
    return id;
  }

  return {
    down(e: PointerEvent) {
      // Its lift never came.
      cancel(e.pointerId);
      const at = frame();
      const inside =
        e.clientX >= at.left &&
        e.clientX <= at.left + at.width &&
        e.clientY >= at.top &&
        e.clientY <= at.top + at.height;
      const id = freeId();
      if (!inside || id >= MAX_FINGERS) return;
      const finger = { id, x: 0, y: 0 };
      place(finger, e, at);
      fingers.set(e.pointerId, finger);
      tell(finger, TouchPhase.Down);
    },
    move(e: PointerEvent) {
      const finger = fingers.get(e.pointerId);
      if (!finger) return;
      place(finger, e, frame());
      tell(finger, TouchPhase.Move);
    },
    up(e: PointerEvent) {
      const finger = fingers.get(e.pointerId);
      if (!finger) return;
      place(finger, e, frame());
      fingers.delete(e.pointerId);
      tell(finger, TouchPhase.Up);
    },
    cancel,
    /** Takes every touch back, saying so to the PC. */
    cancelAll() {
      for (const pointerId of [...fingers.keys()]) cancel(pointerId);
    },
    /** The PC has let go of every finger, or is about to: nothing is sent. */
    reset: () => fingers.clear(),
    /** The fingers down now; the function returned cancels those still down. */
    snapshot: (() => {
      const taken = [...fingers];
      return () => {
        for (const [pointerId, finger] of taken) {
          if (fingers.get(pointerId) === finger) cancel(pointerId);
        }
      };
    }) satisfies Snapshot,
  };
}
