import type { AppState, Hotkey } from './api';
import type { Named, RecordOptions } from './editor';
import { format, type Combo } from './shortcuts';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export interface HotkeyOptions {
  set(hotkey: Hotkey): void;
  /** Asks for a key combination; `save` is not called if the user gives up. */
  record(
    title: string,
    initial: Named | null,
    save: (recorded: Named) => void,
    options?: RecordOptions,
  ): void;
}

/** The hotkey that opens the window, as the window calls it. */
const TITLE = 'アプリショートカット';

/** A key that a program may take without a modifier. */
const FUNCTION_KEY = /^F([1-9]|1\d|2[0-4])$/;

/** The rule of `KeyCombo` in `config/hotkey.rs`, told while recording. */
function reject({ modifiers, key }: Combo): string | null {
  return modifiers.length > 0 || FUNCTION_KEY.test(key)
    ? null
    : 'Ctrl / Alt / Shift / Win と一緒に押してください（F1〜F24は単独可）';
}

/** What to say about a hotkey the PC did not register. */
export function hotkeyWarning({ hotkey, os }: AppState): string | null {
  const { refused, active } = hotkey;
  if (!refused) return null;
  return (
    `${TITLE}の ${format(refused, os)} は登録できませんでした。ほかのアプリが使っている可能性があります。` +
    (active ? 'これまでのキーを使います。' : '別のキーを選んでください。')
  );
}

/** The row for the global hotkey. */
export function createHotkeySettings(options: HotkeyOptions) {
  let current: AppState;
  const key = $<HTMLButtonElement>('open-hotkey-key');
  const enabled = $<HTMLInputElement>('open-hotkey-enabled');
  const hotkey = () => current.settings.openHotkey;

  key.addEventListener('click', () => {
    const { modifiers, key } = hotkey();
    options.record(
      TITLE,
      { label: '', modifiers, key },
      ({ modifiers, key }) => options.set({ enabled: hotkey().enabled, modifiers, key }),
      { keysOnly: true, reject },
    );
  });
  enabled.addEventListener('change', () =>
    options.set({ ...hotkey(), enabled: enabled.checked }),
  );

  return {
    show(state: AppState) {
      current = state;
      const chosen = hotkey();
      const name = format(chosen, state.os);
      if (key.textContent !== name) key.textContent = name;
      key.setAttribute('aria-label', `${TITLE}を変更（現在は ${name}）`);
      enabled.checked = chosen.enabled;
      // Only what is wrong: the switch says whether it is on.
      $('open-hotkey-state').textContent =
        chosen.enabled && !state.hotkey.active ? '登録できません' : '';
    },
  };
}
