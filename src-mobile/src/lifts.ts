/** Takes note of what is held now; the function returned lets go of what of it still is. */
export type Snapshot = () => () => void;

/**
 * Finds pointers whose pointerup never arrived. With no touch left, anything
 * still held looks lost, but its pointerup may only be on the way, so it gets a
 * moment first.
 */
export function lostLiftCheck(snapshots: Snapshot[], delayMs: number) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  return {
    touchesEnded(): void {
      const releases = snapshots.map((take) => take());
      clearTimeout(timer);
      timer = setTimeout(() => releases.forEach((release) => release()), delayMs);
    },
    clear: (): void => clearTimeout(timer),
  };
}
