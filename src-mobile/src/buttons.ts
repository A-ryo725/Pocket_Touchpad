import { Button, ButtonState } from './protocol';

export type Holder = 'pad' | 'zone';

/**
 * The pad and the button zone press the same PC buttons. Down goes out for the
 * first holder only, and Up once the last one lets go.
 */
export class ButtonArbiter {
  private holders = new Map<Button, Set<Holder>>();

  /** `send` reports whether the frame went out. */
  constructor(private send: (button: Button, state: ButtonState) => boolean) {}

  set(holder: Holder, button: Button, state: ButtonState): void {
    const holders = this.holders.get(button) ?? new Set<Holder>();
    this.holders.set(button, holders);
    if (state === ButtonState.Up) {
      if (holders.delete(holder) && holders.size === 0) this.send(button, state);
    } else if (holders.size > 0) {
      if (state === ButtonState.Down) holders.add(holder);
    } else if (this.send(button, state) && state === ButtonState.Down) {
      holders.add(holder);
    }
  }

  clear(): void {
    this.holders.clear();
  }
}
