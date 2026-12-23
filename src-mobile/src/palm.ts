import type { PalmRejection } from './protocol';
import { defaultTuning, type GestureTuning } from './touchpad';

type Pointer = Pick<
  PointerEvent,
  'pointerId' | 'pointerType' | 'clientX' | 'clientY' | 'width' | 'height'
>;

type Contacts = ArrayLike<
  Pick<Touch, 'identifier' | 'clientX' | 'clientY' | 'radiusX' | 'radiusY'> & {
    touchType?: string;
  }
>;

interface Tracked {
  x: number;
  y: number;
  /** Its pointer events report a size, so the touch events are not asked. */
  sized: boolean;
  palm: boolean;
  /** A Touch has been found to be this pointer. */
  bound: boolean;
}

/** A Touch, which numbers fingers in its own way. */
interface Seen {
  x: number;
  y: number;
  /** The longer side of the contact; NaN where the browser does not say. */
  size: number;
  pointer: number | undefined;
}

/**
 * Tells a resting palm from a finger by the size of its contact. `down` says
 * whether to let a pointer through; one that grows too broad only later is
 * given to `cancel`. Sizes come from the pointer events, or from the touch
 * events where those report none; either kind of event may come first.
 */
export function createPalmFilter(
  cancel: (pointerId: number) => void,
  screen: { width: number; height: number },
  tuning: GestureTuning = defaultTuning,
) {
  /** Both stay empty while palms are not judged. */
  const pointers = new Map<number, Tracked>();
  const touches = new Map<number, Seen>();
  let mode: PalmRejection = 'auto';

  // By the screen, not the window, which split view and toolbars make smaller.
  const active = () =>
    mode === 'on' ||
    (mode === 'auto' && Math.min(screen.width, screen.height) >= tuning.palmMinScreenPx);

  const near = (a: { x: number; y: number }, b: { x: number; y: number }) =>
    Math.abs(a.x - b.x) <= tuning.palmMatchPx && Math.abs(a.y - b.y) <= tuning.palmMatchPx;

  function reject(pointerId: number, pointer: Tracked): void {
    if (pointer.palm) return;
    pointer.palm = true;
    cancel(pointerId);
  }

  return {
    setMode(next: PalmRejection): void {
      mode = next;
    },
    /** False for a palm, which nothing else must hear of. */
    down(e: Pointer): boolean {
      pointers.delete(e.pointerId);
      if (e.pointerType !== 'touch' || !active()) return true;
      const size = Math.max(e.width, e.height);
      // 0 or 1 is what a browser says when it does not know.
      const pointer = {
        x: e.clientX,
        y: e.clientY,
        sized: size > 1,
        palm: size >= tuning.palmContactPx,
        bound: false,
      };
      pointers.set(e.pointerId, pointer);
      // Its touch event may have come first.
      for (const touch of touches.values()) {
        if (touch.pointer !== undefined || !near(pointer, touch)) continue;
        touch.pointer = e.pointerId;
        pointer.bound = true;
        pointer.palm ||= !pointer.sized && touch.size >= tuning.palmContactPx;
        break;
      }
      return !pointer.palm;
    },
    move(e: Pointer): void {
      const pointer = pointers.get(e.pointerId);
      if (!pointer) return;
      pointer.x = e.clientX;
      pointer.y = e.clientY;
      const size = Math.max(e.width, e.height);
      if (size <= 1) return;
      pointer.sized = true;
      if (size >= tuning.palmContactPx) reject(e.pointerId, pointer);
    },
    /** A pointerup or pointercancel. */
    up(e: Pick<PointerEvent, 'pointerId'>): void {
      pointers.delete(e.pointerId);
    },
    /** The changed touches of a touchstart or touchmove. */
    touch(changed: Contacts): void {
      if (!active()) return;
      for (let i = 0; i < changed.length; i++) {
        const contact = changed[i]!;
        if (contact.touchType === 'stylus') continue;
        let touch = touches.get(contact.identifier);
        if (!touch) {
          touch = { x: 0, y: 0, size: 0, pointer: undefined };
          touches.set(contact.identifier, touch);
        }
        touch.x = contact.clientX;
        touch.y = contact.clientY;
        touch.size = 2 * Math.max(contact.radiusX, contact.radiusY);
        if (touch.pointer === undefined) {
          for (const [pointerId, pointer] of pointers) {
            if (pointer.bound || !near(pointer, touch)) continue;
            touch.pointer = pointerId;
            pointer.bound = true;
            break;
          }
        }
        if (touch.pointer === undefined) continue;
        const pointer = pointers.get(touch.pointer);
        if (pointer && !pointer.sized && touch.size >= tuning.palmContactPx) {
          reject(touch.pointer, pointer);
        }
      }
    },
    /**
     * For a touchend or touchcancel: whether no touch is left but palms, which
     * may rest there for minutes.
     */
    touchesEnded(changed: Contacts, remaining: Contacts): boolean {
      let onlyPalms = true;
      for (let i = 0; i < remaining.length && onlyPalms; i++) {
        const pointerId = touches.get(remaining[i]!.identifier)?.pointer;
        onlyPalms = pointerId !== undefined && pointers.get(pointerId)?.palm === true;
      }
      for (let i = 0; i < changed.length; i++) touches.delete(changed[i]!.identifier);
      if (remaining.length === 0) {
        touches.clear();
        pointers.clear();
      }
      return onlyPalms;
    },
  };
}
