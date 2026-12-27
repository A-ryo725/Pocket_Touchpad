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

  /** Returns whether a frame went out. */
  set(holder: Holder, button: Button, state: ButtonState): boolean {
    const holders = this.holders.get(button) ?? new Set<Holder>();
    this.holders.set(button, holders);
    if (state === ButtonState.Up) {
      return holders.delete(holder) && holders.size === 0 && this.send(button, state);
    }
    if (holders.size > 0) {
      if (state === ButtonState.Down) holders.add(holder);
      return false;
    }
    const sent = this.send(button, state);
    if (sent && state === ButtonState.Down) holders.add(holder);
    return sent;
  }

  holds(holder: Holder): boolean {
    return [...this.holders.values()].some((holders) => holders.has(holder));
  }

  /** Sends Up for each button that is held, and forgets who held it. */
  releaseAll(): void {
    for (const [button, holders] of this.holders) {
      if (holders.size > 0) this.send(button, ButtonState.Up);
    }
    this.clear();
  }

  /** Forgets the holders without a word, as when there is no one to tell. */
  clear(): void {
    this.holders.clear();
  }
}
