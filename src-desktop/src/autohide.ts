export interface AutoHideOptions {
  /** The window has been used: the PC is to leave it open. */
  touched(): void;
  /** Closes the window. */
  hide(): void;
  /** True while something is showing that must not vanish. */
  keep(): boolean;
}

const MODIFIER = /^(Control|Shift|Alt|Meta)(Left|Right)$/;

/**
 * The window's side of closing by itself once the phone is there: the PC knows
 * when, the page knows whether it has been used or has something to say.
 */
export function watchAutoHide(options: AutoHideOptions) {
  let used = false;

  function use(event: Event) {
    // The keys that opened the window may still be down.
    if (event instanceof KeyboardEvent && (event.repeat || MODIFIER.test(event.code))) return;
    if (used) return;
    used = true;
    options.touched();
  }

  const events = ['pointerdown', 'keydown', 'wheel', 'scroll'];
  // Capturing, as a scroll does not bubble and a dialog may stop a key.
  for (const event of events) window.addEventListener(event, use, true);

  return {
    /** The PC says the phone has been there long enough. */
    ask(): void {
      if (!used && !options.keep()) options.hide();
    },
    stop(): void {
      for (const event of events) window.removeEventListener(event, use, true);
    },
  };
}
