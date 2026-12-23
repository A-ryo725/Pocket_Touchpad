import type { Os, Settings, Shortcut } from './api';
import { icon } from './icon';
import {
  MAX_SHORTCUTS,
  autoLabel,
  format,
  fromKeyboardEvent,
  heldModifiers,
  keyNames,
  move,
  nextId,
  presets,
  type Combo,
} from './shortcuts';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export interface EditorOptions {
  change(patch: Partial<Settings>): void;
  reset(): void;
}

/** The shortcut list and its dialogs. */
export function createShortcutEditor(options: EditorOptions) {
  const list = $<HTMLUListElement>('shortcut-list');
  const add = $<HTMLButtonElement>('add');
  const dialog = $<HTMLDialogElement>('editor');
  const label = $<HTMLInputElement>('editor-label');
  const record = $<HTMLButtonElement>('record');
  const hint = $('record-hint');
  const preset = $<HTMLSelectElement>('preset');
  const save = $<HTMLButtonElement>('save');
  const confirmReset = $<HTMLDialogElement>('confirm-reset');

  let shortcuts: Shortcut[] = [];
  let os: Os = 'windows';
  let listed = '';
  let editing = 0;
  let combo: Combo | null = null;
  let recording = false;
  /** The key whose press recording took, so its release is taken too. */
  let taken: string | null = null;

  function button(key: string, image: string, name: string, action: () => void) {
    const element = document.createElement('button');
    element.type = 'button';
    element.className = 'quiet';
    element.append(icon(image));
    element.title = name;
    element.setAttribute('aria-label', name);
    element.dataset.focus = key;
    element.addEventListener('click', action);
    return element;
  }

  function row(shortcut: Shortcut, index: number) {
    const item = document.createElement('li');
    const title = document.createElement('span');
    title.textContent = shortcut.label;
    const keys = document.createElement('p');
    for (const key of keyNames(shortcut, os)) {
      const cap = document.createElement('kbd');
      cap.textContent = key;
      // The space keeps the names apart when read aloud.
      keys.append(cap, ' ');
    }
    const actions = document.createElement('div');
    const reorder = (direction: -1 | 1) =>
      options.change({ shortcuts: move(shortcuts, index, direction) });
    const { id, label: name } = shortcut;
    const up = button(`${id}:up`, 'up', `${name}を上へ`, () => reorder(-1));
    up.disabled = index === 0;
    const down = button(`${id}:down`, 'down', `${name}を下へ`, () => reorder(1));
    down.disabled = index === shortcuts.length - 1;
    actions.append(
      up,
      down,
      button(`${id}:edit`, 'edit', `${name}を編集`, () => open(shortcut)),
      button(`${id}:delete`, 'delete', `${name}を削除`, () =>
        options.change({ shortcuts: shortcuts.filter((s) => s.id !== id) }),
      ),
    );
    item.append(title, keys, actions);
    return item;
  }

  function showCombo() {
    record.classList.toggle('recording', recording);
    record.textContent = recording
      ? 'キーを押してください（Escで中止）'
      : combo
        ? format(combo, os)
        : 'クリックしてキーを押す';
    save.disabled = !combo;
  }

  function stopRecording() {
    recording = false;
    hint.textContent = '';
    showCombo();
  }

  function open(shortcut: Shortcut | null) {
    editing = shortcut?.id ?? nextId(shortcuts);
    combo = shortcut && { modifiers: shortcut.modifiers, key: shortcut.key };
    label.value = shortcut?.label ?? '';
    $('editor-title').textContent = shortcut ? 'ショートカットを編集' : 'ショートカットを追加';
    preset.replaceChildren(
      new Option('選んでください', ''),
      ...presets(os).map((p, i) => new Option(format(p, os), String(i))),
    );
    dialog.returnValue = '';
    stopRecording();
    dialog.showModal();
    label.focus();
  }

  record.addEventListener('click', () => {
    if (recording) return stopRecording();
    recording = true;
    hint.textContent = '';
    preset.value = '';
    showCombo();
    record.focus();
  });
  record.addEventListener('blur', () => {
    if (recording) stopRecording();
  });
  record.addEventListener('keydown', (event) => {
    if (!recording) {
      if (event.code === taken) {
        // Still held since it was recorded: a repeat must not press the button.
        if (event.repeat) event.preventDefault();
        // A new press: the release never came.
        else taken = null;
      }
      return;
    }
    // Otherwise the WebView would act on Ctrl+F, F5, Tab and the like.
    event.preventDefault();
    event.stopPropagation();
    taken = event.code;
    if (event.repeat) return;
    const held = heldModifiers(event);
    if (event.code === 'Escape' && held.length === 0) return stopRecording();
    const pressed = fromKeyboardEvent(event);
    if (pressed) {
      combo = pressed;
      return stopRecording();
    }
    const modifierOnly = /^(Control|Shift|Alt|Meta)(Left|Right)$/.test(event.code);
    hint.textContent = modifierOnly ? '続けて、もう1つのキーを押してください' : 'このキーは使えません';
  });
  // A released Space clicks the button, which would start recording again.
  record.addEventListener('keyup', (event) => {
    if (event.code !== taken) return;
    taken = null;
    event.preventDefault();
  });
  // Escape ends the recording, not the dialog.
  dialog.addEventListener('cancel', (event) => {
    if (recording) event.preventDefault();
  });

  preset.addEventListener('change', () => {
    const chosen = presets(os)[Number(preset.value || NaN)];
    if (!chosen) return;
    combo = { modifiers: chosen.modifiers, key: chosen.key };
    if (!label.value.trim()) label.value = chosen.label;
    stopRecording();
  });

  dialog.addEventListener('close', () => {
    recording = false;
    if (dialog.returnValue !== 'save' || !combo) return;
    const saved: Shortcut = {
      id: editing,
      label: label.value.trim() || autoLabel(combo, os),
      ...combo,
    };
    const exists = shortcuts.some((s) => s.id === editing);
    options.change({
      shortcuts: exists
        ? shortcuts.map((s) => (s.id === editing ? saved : s))
        : [...shortcuts, saved],
    });
  });

  /**
   * Gives the focus back after the rows are rebuilt: to the same button, to the
   * same action on the row now in its place, or to 追加.
   */
  function refocus(key: string, at: number) {
    const [id, action] = key.split(':');
    const row =
      list.querySelector(`[data-focus="${id}:edit"]`)?.closest('li') ??
      list.children[Math.min(at, list.children.length - 1)];
    const buttons = [...(row?.querySelectorAll('button') ?? [])];
    const same = buttons.find((b) => b.dataset.focus?.endsWith(`:${action}`));
    // An arrow is disabled at the end of the list; the other one is first then.
    const target = same && !same.disabled ? same : buttons.find((b) => !b.disabled);
    (target ?? add).focus();
  }

  $('cancel').addEventListener('click', () => dialog.close());
  add.addEventListener('click', () => open(null));
  $('reset').addEventListener('click', () => {
    confirmReset.returnValue = '';
    confirmReset.showModal();
  });
  confirmReset.addEventListener('close', () => {
    if (confirmReset.returnValue === 'reset') options.reset();
  });

  return {
    show(next: Shortcut[], target: Os) {
      shortcuts = next;
      os = target;
      add.disabled = next.length >= MAX_SHORTCUTS;
      const signature = JSON.stringify([next, target]);
      if (signature === listed) return;
      listed = signature;
      // Rebuilding the rows would otherwise drop the keyboard focus.
      const focused = document.activeElement as HTMLElement | null;
      const key = focused && list.contains(focused) ? focused.dataset.focus : undefined;
      const at = key ? [...list.children].indexOf(focused!.closest('li')!) : -1;
      list.replaceChildren(...next.map(row));
      $('shortcut-empty').hidden = next.length > 0;
      if (key) refocus(key, at);
    },
  };
}
