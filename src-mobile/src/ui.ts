import { Button, type ClientConfig } from './protocol';

export interface UiActions {
  shortcut(id: number): void;
  press(button: Button): void;
  release(button: Button): void;
}

export function createUi(actions: UiActions) {
  const app = document.getElementById('app')!;
  const bar = document.getElementById('bar')!;
  const zone = document.getElementById('zone')!;
  const status = document.getElementById('status')!;
  /** Pointers resting on a button. */
  const held = new Map<number, { element: Element; button?: Button }>();

  const isHeld = (button: Button) => [...held.values()].some((h) => h.button === button);

  function hold(event: PointerEvent, element: Element, button?: Button) {
    held.set(event.pointerId, { element, button });
    element.classList.add('pressed');
  }

  // On the window, so the release arrives even if the button has been hidden since.
  function lift({ pointerId }: Pick<PointerEvent, 'pointerId'>) {
    const pointer = held.get(pointerId);
    if (!pointer) return;
    held.delete(pointerId);
    pointer.element.classList.remove('pressed');
    if (pointer.button !== undefined && !isHeld(pointer.button)) actions.release(pointer.button);
  }
  addEventListener('pointerup', lift);
  addEventListener('pointercancel', lift);

  for (const element of zone.querySelectorAll('button')) {
    const button = element.dataset.button === 'right' ? Button.Right : Button.Left;
    element.addEventListener('pointerdown', (event) => {
      // Every finger presses: the first may have landed while disconnected.
      actions.press(button);
      hold(event, element, button);
    });
  }

  return {
    /** The pointers held now; the function returned lifts those still held. */
    snapshot() {
      const taken = [...held];
      return () => {
        for (const [pointerId, pointer] of taken) {
          if (held.get(pointerId) === pointer) lift({ pointerId });
        }
      };
    },
    /** Forgets every held pointer: a lost connection has released the buttons. */
    reset() {
      for (const { element } of held.values()) element.classList.remove('pressed');
      held.clear();
    },
    apply(config: ClientConfig) {
      zone.hidden = !config.showButtons;
      bar.hidden = !config.showShortcutBar;
      app.dataset.bar = config.shortcutBarPosition;
      bar.replaceChildren(
        ...config.shortcuts.map(({ id, label }) => {
          const element = document.createElement('button');
          element.type = 'button';
          element.textContent = label;
          element.addEventListener('pointerdown', (event) => {
            hold(event, element);
            actions.shortcut(id);
          });
          return element;
        }),
      );
    },
    status(text: string) {
      status.textContent = text;
    },
  };
}
