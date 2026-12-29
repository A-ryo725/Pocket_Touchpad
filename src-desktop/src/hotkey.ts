import type { AppState, Hotkey, Os, Role } from './api';
import type { Named, RecordOptions } from './editor';
import { format, type Combo } from './shortcuts';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export interface HotkeyOptions {
  set(role: Role, hotkey: Hotkey): void;
  /** Asks for a key combination; `save` is not called if the user gives up. */
  record(
    title: string,
    initial: Named | null,
    save: (recorded: Named) => void,
    options?: RecordOptions,
  ): void;
}

const ROWS = {
  pause: {
    /** The start of the ids of the row's parts. */
    id: 'hotkey',
    title: '一時停止のホットキー',
    name: '「一時停止」のホットキー',
    works: 'どのアプリからも使えます',
    off: 'オフです',
    taken: 'アプリショートカットと同じキーです',
  },
  open: {
    id: 'open-hotkey',
    title: 'アプリショートカット',
    name: 'アプリショートカット',
    // Its row says only what is wrong: the switch says whether it is on.
    works: '',
    off: '',
    taken: '一時停止と同じキーです',
  },
} as const;

const ROLES: readonly Role[] = ['pause', 'open'];
const other = (role: Role): Role => (role === 'pause' ? 'open' : 'pause');
const hotkeyOf = (settings: AppState['settings'], role: Role): Hotkey =>
  role === 'pause' ? settings.pauseHotkey : settings.openHotkey;

/** The rule of `KeyCombo::same_keys` in `config/hotkey.rs`. */
function sameKeys(a: Combo, b: Combo, os: Os): boolean {
  const main = os === 'windows' ? 'ctrl' : 'meta';
  const held = ({ modifiers }: Combo) =>
    [...new Set(modifiers.map((m) => (m === 'primary' ? main : m)))].sort().join();
  return a.key === b.key && held(a) === held(b);
}

/** A key that a program may take without a modifier. */
const FUNCTION_KEY = /^F([1-9]|1\d|2[0-4])$/;

/** The rule of `KeyCombo` in `config/hotkey.rs`, told while recording. */
function reject({ modifiers, key }: Combo): string | null {
  return modifiers.length > 0 || FUNCTION_KEY.test(key)
    ? null
    : 'Ctrl、Alt、Shift、Winと一緒に押してください（F1〜F24は単独でも使えます）';
}

/** What to say about a hotkey the PC did not register. */
export function hotkeyWarning({ hotkeys, os }: AppState, role: Role = 'pause'): string | null {
  const { refused, clash, active } = hotkeys[role];
  if (!refused) return null;
  // The pause hotkey was the only one once, and its message still starts so.
  const subject = role === 'pause' ? '' : `${ROWS[role].title}の `;
  const keys = `${subject}${format(refused, os)} `;
  const why = clash
    ? `は、${ROWS[other(role)].title}と同じです。同じキーは使えません。`
    : 'は登録できませんでした。ほかのアプリが使っている可能性があります。';
  return keys + why + (active ? 'これまでのキーを使います。' : '別のキーを選んでください。');
}

/** The rows for the global hotkeys. */
export function createHotkeySettings(options: HotkeyOptions) {
  let current: AppState;

  const rows = ROLES.map((role) => {
    const { id, title, works, off, taken } = ROWS[role];
    const key = $<HTMLButtonElement>(`${id}-key`);
    const enabled = $<HTMLInputElement>(`${id}-enabled`);
    const hotkey = () => hotkeyOf(current.settings, role);

    /** Why the recorded keys will not do, or null. */
    function refuse(combo: Combo): string | null {
      const theirs = hotkeyOf(current.settings, other(role));
      if (theirs.enabled && sameKeys(combo, theirs, current.os)) {
        return `${format(combo, current.os)} は${ROWS[other(role)].name}と同じです。別のキーを押してください`;
      }
      return reject(combo);
    }

    key.addEventListener('click', () => {
      const { modifiers, key } = hotkey();
      options.record(
        title,
        { label: '', modifiers, key },
        ({ modifiers, key }) =>
          options.set(role, { enabled: hotkey().enabled, modifiers, key }),
        { keysOnly: true, reject: refuse },
      );
    });
    enabled.addEventListener('change', () =>
      options.set(role, { ...hotkey(), enabled: enabled.checked }),
    );

    return () => {
      const chosen = hotkey();
      const { active, clash } = current.hotkeys[role];
      const name = format(chosen, current.os);
      if (key.textContent !== name) key.textContent = name;
      key.setAttribute('aria-label', `${title}を変更（現在は ${name}）`);
      enabled.checked = chosen.enabled;
      $(`${id}-state`).textContent = !chosen.enabled
        ? off
        : active
          ? works
          : clash
            ? taken
            : '登録できません';
    };
  });

  return {
    show(state: AppState) {
      current = state;
      for (const show of rows) show();
    },
  };
}
