import { paint } from './face';
import { Button, type ClientConfig, type Mode, type Theme } from './protocol';

/**
 * タッチパッドのショートカットボタン機能を有効にするか。
 * 現在は廃止扱い（将来の再有効化に備えてコードと設定互換性は保持）。
 * 再有効化する場合は `true` に戻し、`src-desktop/src/features.ts` と
 * `src-tauri/src/config/mod.rs` の `TOUCHPAD_SHORTCUTS_ENABLED` も `true` にする。
 */
export const TOUCHPAD_SHORTCUTS_ENABLED = false;

export interface UiActions {
  shortcut(id: number): void;
  press(button: Button): void;
  release(button: Button): void;
}

export function createUi(actions: UiActions, options?: { shortcutBar?: boolean }) {
  const shortcutBarEnabled = options?.shortcutBar ?? TOUCHPAD_SHORTCUTS_ENABLED;
  const app = document.getElementById('app')!;
  const bar = document.getElementById('bar')!;
  const zone = document.getElementById('zone')!;
  const pad = document.getElementById('pad')!;
  const sheet = document.getElementById('sheet')!;
  const sheetName = document.getElementById('sheet-name')!;
  const status = document.getElementById('status')!;
  /** Pointers resting on a button. */
  const held = new Map<number, { element: Element; button?: Button }>();
  /** What the connection has to say. */
  let message = '';
  let paused = false;
  let ready = false;
  let mode: Mode = 'touchpad';
  let themeMode: Theme = 'auto';
  /** The shortcuts the bar was last made of. */
  let made = '';

  const lightQuery =
    typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: light)') : null;

  function applyTheme() {
    const resolved =
      themeMode === 'auto' ? (lightQuery?.matches ? 'light' : 'dark') : themeMode;
    if (document.documentElement?.dataset) {
      document.documentElement.dataset.theme = resolved;
    }
    const meta = document.querySelector?.<HTMLMetaElement>('meta[name="theme-color"]');
    if (meta) meta.content = resolved === 'light' ? '#efeee9' : '#000000';
  }
  lightQuery?.addEventListener?.('change', applyTheme);
  applyTheme();

  function showStatus() {
    const text = message || (paused ? '一時停止中' : '');
    status.textContent = text;
    status.dataset.kind = !text
      ? ''
      : !message && paused
        ? 'paused'
        : message === '接続中…'
          ? 'connecting'
          : 'error';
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
  addEventListener('pointercancel', lift);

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
      ready = false;
      pad.classList.remove('ready');
      showStatus();
    },
    apply(config: ClientConfig) {
      themeMode = config.theme ?? 'auto';
      applyTheme();
      // Fingers pressed these, and in another mode their lift is not heard of.
      if (config.mode !== mode) forget();
      mode = config.mode;
      app.dataset.mode = mode;
      // A left-hand device has its own buttons in place of all of these.
      pad.hidden = mode === 'deck';
      sheet.hidden = mode === 'touchpad';
      sheetName.textContent = mode === 'monitor' ? 'サブモニター' : 'ペンタブ';
      sheet.style.setProperty('--aspect', String(config.screenAspect));
      // The buttons and the shortcuts are the touchpad's alone.
      zone.hidden = !config.showButtons || mode !== 'touchpad';
      bar.hidden = !shortcutBarEnabled || !config.showShortcutBar || mode !== 'touchpad';
      app.dataset.bar = config.shortcutBarPosition;
      // Only on a change: the PC says everything again for each setting, and
      // images made anew would flicker.
      if (shortcutBarEnabled) {
        const next = JSON.stringify(config.shortcuts);
        if (next !== made) {
          made = next;
          bar.replaceChildren(
            ...config.shortcuts.map((shortcut) => {
              const element = document.createElement('button');
              element.type = 'button';
              paint(element, shortcut);
              element.addEventListener('pointerdown', (event) => {
                if (paused) return;
                hold(event, element);
                actions.shortcut(shortcut.id);
              });
              return element;
            }),
          );
        }
      } else if (made) {
        made = '';
        bar.replaceChildren();
      }
      paused = config.paused;
      if (paused) forget();
      showStatus();
    },
    status(text: string) {
      message = text;
      if (!text && !ready) {
        ready = true;
        pad.classList.add('ready');
      }
      showStatus();
    },
  };
}
