import type { AppState, PauseHotkey } from './api';
import type { Named, RecordOptions } from './editor';
import { format, type Combo } from './shortcuts';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export interface HotkeyOptions {
  set(hotkey: PauseHotkey): void;
  /** Asks for a key combination; `save` is not called if the user gives up. */
  record(
    title: string,
    initial: Named | null,
    save: (recorded: Named) => void,
    options?: RecordOptions,
  ): void;
}

/** A key that a program may take without a modifier. */
const FUNCTION_KEY = /^F([1-9]|1\d|2[0-4])$/;

/** The rule of `KeyCombo` in `config/hotkey.rs`, told while recording. */
function reject({ modifiers, key }: Combo): string | null {
  return modifiers.length > 0 || FUNCTION_KEY.test(key)
    ? null
    : 'Ctrl、Alt、Shift、Winと一緒に押してください（F1〜F24は単独でも使えます）';
}

/** What to say about a combination the PC could not register. */
export function hotkeyWarning({ hotkey, os }: AppState): string | null {
  if (!hotkey.refused) return null;
  const next = hotkey.active ? 'これまでのキーを使います。' : '別のキーを選んでください。';
  return `${format(hotkey.refused, os)} は登録できませんでした。ほかのアプリが使っている可能性があります。${next}`;
}

/** The row for the global hotkey of the pause. */
export function createHotkeySettings(options: HotkeyOptions) {
  const key = $<HTMLButtonElement>('hotkey-key');
  const enabled = $<HTMLInputElement>('hotkey-enabled');
  let current: PauseHotkey;

  key.addEventListener('click', () => {
    options.record(
      '一時停止のホットキー',
      { label: '', modifiers: current.modifiers, key: current.key },
      ({ modifiers, key }) => options.set({ enabled: current.enabled, modifiers, key }),
      { keysOnly: true, reject },
    );
  });
  enabled.addEventListener('change', () =>
    options.set({ ...current, enabled: enabled.checked }),
  );

  return {
    show({ settings, hotkey, os }: AppState) {
      current = settings.pauseHotkey;
      const name = format(current, os);
      if (key.textContent !== name) key.textContent = name;
      key.setAttribute('aria-label', `ホットキーを変更（現在は ${name}）`);
      enabled.checked = current.enabled;
      $('hotkey-state').textContent = !current.enabled
        ? 'オフです'
        : hotkey.active
          ? 'どのアプリからも使えます'
          : '登録できません';
    },
  };
}
