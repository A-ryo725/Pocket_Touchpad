import { Button, type ClientConfig } from './protocol';

export interface UiActions {
  shortcut(id: number): void;
  press(button: Button): void;
  release(button: Button): void;
  /** Opens the box for typing, from within a tap. */
  type(): void;
}

export function createUi(actions: UiActions) {
  const app = document.getElementById('app')!;
  const bar = document.getElementById('bar')!;
  const zone = document.getElementById('zone')!;
  const status = document.getElementById('status')!;
  /** Pointers resting on a button. */
  const held = new Map<number, { element: Element; button?: Button }>();
  /** What the connection has to say. */
  let message = '';
  let paused = false;
  /** The pointer that pressed the button for typing. */
  let typing: number | undefined;

  function showStatus() {
    status.textContent = message || (paused ? '一時停止中' : '');
  }

  /** Forgets every held pointer without releasing: the PC already has. */
  function forget() {
    for (const { element } of held.values()) element.classList.remove('pressed');
    held.clear();
  }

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
  addEventListener('pointercancel', (event) => {
    if (event.pointerId === typing) typing = undefined;
    lift(event);
  });

  /**
   * Opens on the click, the one event in which every browser shows the keyboard,
   * but only for a tap this button heard land: a palm it never does.
   */
  function typingButton() {
    const element = document.createElement('button');
    element.type = 'button';
    element.textContent = '文字入力';
    element.dataset.native = '';
    element.addEventListener('pointerdown', (event) => {
      typing = event.pointerId;
      hold(event, element);
    });
    element.addEventListener('click', () => {
      if (typing === undefined) return;
      typing = undefined;
      actions.type();
    });
    return element;
  }

  for (const element of zone.querySelectorAll('button')) {
    const button = element.dataset.button === 'right' ? Button.Right : Button.Left;
    element.addEventListener('pointerdown', (event) => {
      if (paused) return;
      // Every finger presses: the first may have landed while disconnected.
      actions.press(button);
      hold(event, element, button);
    });
  }

  return {
    /** Gives up one pointer, releasing what only it held. */
    lift(pointerId: number) {
      if (pointerId === typing) typing = undefined;
      lift({ pointerId });
    },
    /** The pointers held now; the function returned lifts those still held. */
    snapshot() {
      const taken = [...held];
      return () => {
        for (const [pointerId, pointer] of taken) {
          if (held.get(pointerId) === pointer) lift({ pointerId });
        }
      };
    },
    /** A lost connection has released the buttons, and ends what was known. */
    reset() {
      forget();
      paused = false;
      showStatus();
    },
    apply(config: ClientConfig) {
      zone.hidden = !config.showButtons;
      bar.hidden = !config.showShortcutBar && !config.textInput;
      app.dataset.bar = config.shortcutBarPosition;
      const shortcuts = config.showShortcutBar ? config.shortcuts : [];
      const buttons = shortcuts.map(({ id, label }) => {
        const element = document.createElement('button');
        element.type = 'button';
        element.textContent = label;
        element.addEventListener('pointerdown', (event) => {
          if (paused) return;
          hold(event, element);
          actions.shortcut(id);
        });
        return element;
      });
      if (config.textInput) buttons.push(typingButton());
      bar.replaceChildren(...buttons);
      paused = config.paused;
      if (paused) forget();
      showStatus();
    },
    status(text: string) {
      message = text;
      showStatus();
    },
  };
}
