import * as api from './api';
import type {
  App,
  AppButton,
  Join,
  LayoutButton,
  LayoutTarget,
  Os,
  Settings,
  Shortcut,
  TextButton,
} from './api';
import { appIcon, createAppPicker } from './apps';
import { icon } from './icon';
import { BUTTON_SIDE, createImageField, encode, thumbnail } from './image';
import {
  MAX_SHORTCUTS,
  autoLabel,
  format,
  fromKeyboardEvent,
  heldModifiers,
  keyNames,
  modifierCombo,
  move,
  nextId,
  presets,
  type Combo,
} from './shortcuts';

/** A combination with the name the user gave it. */
export type Named = Combo & { label: string; hold?: boolean; image?: string; join?: Join };

/** What the dialog asks for, if not a named combination. */
export interface RecordOptions {
  /** Only the keys: no name, and no list of combinations to send. */
  keysOnly?: boolean;
  /** No name, for a caller that keeps its own. */
  noName?: boolean;
  /** Why a pressed combination will not do, or null. */
  reject?(combo: Combo): string | null;
  /** Ctrl, Shift and Alt will do by themselves. */
  modifiersAlone?: boolean;
  /** Asks whether the keys are typed or held; the answer comes back in `hold`. */
  asksHold?: boolean;
  /** Offers a text to paste in place of the keys. */
  takesText?: boolean;
  /** Offers an app to open in place of the keys. */
  takesApp?: boolean;
  /** Offers switching deck layouts in place of the keys. */
  layoutTargets?: { value: LayoutTarget; name: string }[];
  /** Offers an image, for what is a button on the phone. */
  takesImage?: boolean;
  /** Offers joining with the right or bottom neighbor, disabling unavailable sides. */
  canJoin?: { right: boolean; below: boolean };
  /** Offers 空にする. */
  clear?(): void;
}

const MODIFIER_CODE = /^(Control|Shift|Alt|Meta)(Left|Right)$/;
/** As the PC cuts a name. */
const MAX_LABEL_CHARS = 20;
// By characters, as the PC counts them.
const cutName = (name: string) => [...name].slice(0, MAX_LABEL_CHARS).join('').trimEnd();

/** The first line with something on it. */
export const firstLine = (text: string) =>
  text
    .split('\n')
    .map((line) => line.trim())
    .find(Boolean) ?? '';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export interface EditorOptions {
  change(patch: Partial<Settings>): void;
  reset(): void;
  /**
   * True while a key is being read, when the PC must let go of its hotkey, or
   * that would never arrive here.
   */
  recording(on: boolean): void;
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
  const keysChoice = $<HTMLInputElement>('editor-kind-keys');
  const textChoice = $<HTMLInputElement>('editor-kind-text');
  const text = $<HTMLTextAreaElement>('editor-text');
  const appChoice = $<HTMLInputElement>('editor-kind-app');
  const appPicture = $('editor-app-icon');
  const appChoose = $<HTMLButtonElement>('editor-app-choose');
  const layoutChoice = $<HTMLInputElement>('editor-kind-layout');
  const layoutTarget = $<HTMLSelectElement>('editor-layout-target');
  const picker = createAppPicker();
  const pressChoice = $<HTMLInputElement>('editor-press');
  const holdChoice = $<HTMLInputElement>('editor-hold');
  const joinNone = $<HTMLInputElement>('editor-join-none');
  const joinRight = $<HTMLInputElement>('editor-join-right');
  const joinBelow = $<HTMLInputElement>('editor-join-below');
  const clearButton = $<HTMLButtonElement>('clear');
  const confirmReset = $<HTMLDialogElement>('confirm-reset');

  let shortcuts: Shortcut[] = [];
  let os: Os = 'windows';
  let listed = '';
  /** Takes what the open dialog saves. */
  let done: (saved: Named | TextButton | AppButton | LayoutButton) => void = () => {};
  let combo: Combo | null = null;
  let reject: RecordOptions['reject'];
  let modifiersAlone = false;
  let asksHold = false;
  /** 動き as the dialog opened, and whether the user has chosen it since. */
  let openedHeld = false;
  let chose = false;
  /** Whether the name in the field is the user's own, typed since opening. */
  let typed = false;
  /** Else it is that of the chosen kind: the button's own, or from the list. */
  let untyped = { keys: '', text: '', app: '', layout: '' };
  let layoutTargets: { value: LayoutTarget; name: string }[] = [];
  let previousLayoutValue = '';
  let clear: RecordOptions['clear'];
  /** The image of the user's own that the open dialog would save. */
  let own: string | undefined;
  /** Else, for an app, its icon. */
  let auto: string | undefined;
  /** The app chosen, without `icon`, which is told at saving. */
  let app: App | null = null;
  /** The icon of `app`, as it was read or is being read. */
  let drawing: Promise<HTMLCanvasElement> | null = null;
  /** The icon of the app is on its way to become the image. */
  let fetching = false;
  /** Counts the icons taken and dropped, so that only the last one counts. */
  let latest = 0;
  /** Counts the openings of the dialog. */
  let opening = 0;
  const picture = createImageField({
    // An image of the user's own lies over the icon of the app, which is there
    // again once that is taken off. Taken off by itself, the icon is gone.
    change(image) {
      const had = own;
      own = image;
      if (image) {
        // The icon still to come could be over an older one, of another app.
        if (fetching) auto = undefined;
        dropIcon();
      } else if (!had) {
        auto = undefined;
        dropIcon();
      } else if (drawing && !auto) {
        void keepIcon();
      }
      showImage();
    },
    saving: () => showSave(),
  });
  $('editor-image-field').append(picture.element);
  let offered: ReturnType<typeof presets> = [];
  /** The modifiers down while recording, in press order. */
  let down: string[] = [];
  /** Those down at the last press; null once another key has joined them. */
  let together: string[] | null = null;
  let recording = false;
  /** What the PC was last told about reading a key. */
  let told = false;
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
    if (shortcut.image) title.prepend(thumbnail(shortcut.image));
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
      button(`${id}:edit`, 'edit', `${name}を編集`, () => edit(shortcut)),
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
    showSave();
  }

  const kind = () =>
    textChoice.checked
      ? 'text'
      : appChoice.checked
        ? 'app'
        : layoutChoice.checked
          ? 'layout'
          : 'keys';

  const selectedLayoutTarget = (): LayoutTarget | null => {
    if (!layoutTargets.length) return null;
    if (layoutTarget.value === 'next') return 'next';
    const index = Number(layoutTarget.value);
    return Number.isInteger(index) ? index : null;
  };

  function layoutAutoName(value: string) {
    if (value === 'next') return '次の配置';
    const found = layoutTargets.find((target) => String(target.value) === value);
    return found ? cutName(found.name) : '';
  }

  /** What a name left empty comes to. */
  function autoName() {
    if (textChoice.checked) return cutName(firstLine(text.value));
    if (appChoice.checked) return app ? cutName(app.name) : '';
    if (layoutChoice.checked) return layoutAutoName(layoutTarget.value);
    return combo ? autoLabel(combo, os) : '';
  }

  function showSave() {
    const missing = textChoice.checked
      ? !text.value.trim()
      : appChoice.checked
        ? !app
        : layoutChoice.checked
          ? selectedLayoutTarget() === null
          : !combo;
    save.disabled = missing || picture.saving() || (appChoice.checked && fetching);
    label.placeholder = $('editor-label-field').hidden ? '' : autoName();
  }

  /** The icon of an app is the image of no other kind. */
  const showImage = () => picture.show(own ?? (appChoice.checked ? auto : undefined));

  function showKind() {
    $('editor-keys').hidden = kind() !== 'keys';
    $('editor-text-part').hidden = kind() !== 'text';
    $('editor-app-part').hidden = kind() !== 'app';
    $('editor-layout-part').hidden = kind() !== 'layout';
    showImage();
    showSave();
  }

  /** A name the user did not type belongs to one kind, not to the others. */
  function changeKind() {
    if (!typed) label.value = untyped[kind()];
    showKind();
  }

  function dropIcon() {
    latest++;
    fetching = false;
    showSave();
  }

  /** Keeps the icon in the PC, as the image of the button. */
  async function keepIcon() {
    const mine = ++latest;
    fetching = true;
    showSave();
    // Without an icon the app can be registered all the same.
    let id: string | undefined;
    try {
      const small = await encode(await drawing!);
      // Not worth keeping in the PC if it is no longer wanted.
      if (mine !== latest) return;
      id = await api.addImage(new Uint8Array(await small.arrayBuffer()));
    } catch {}
    if (mine !== latest) return;
    auto = id;
    fetching = false;
    showImage();
    showSave();
  }

  /** Shows the app of the button; its icon becomes the image where `asImage`. */
  function showApp(next: App | null, asImage = false) {
    // In the PC's order, or its answer would draw the slot anew.
    const shown = next && {
      name: next.name,
      ...(next.id ? { id: next.id } : {}),
      ...(next.path ? { path: next.path } : {}),
    };
    app = shown;
    dropIcon();
    $('editor-app-name').textContent = shown?.name ?? '';
    appPicture.hidden = !shown;
    appPicture.replaceChildren(icon('app'));
    drawing = shown && appIcon(shown, BUTTON_SIDE);
    drawing?.then(
      // Told late, it may be of an app no longer chosen.
      (canvas) => app === shown && appPicture.replaceChildren(canvas),
      () => {},
    );
    if (drawing && asImage) void keepIcon();
  }

  function tell(on: boolean) {
    if (on === told) return;
    told = on;
    options.recording(on);
  }

  /** With the recorded key still down, the PC is told once it has been let go. */
  function stopRecording(keyDown = false) {
    recording = false;
    down = [];
    hint.textContent = '';
    showCombo();
    if (!keyDown) tell(false);
  }

  /** A modifier typed once does nothing by itself, so it is offered as held. */
  function suggestHold(next: Combo) {
    if (!asksHold || chose) return;
    (openedHeld || MODIFIER_CODE.test(next.key) ? holdChoice : pressChoice).checked = true;
  }

  /** Ends the recording with the combination, unless it will not do. */
  function take(pressed: Combo, keyDown: boolean) {
    const refusal = reject?.(pressed);
    if (refusal) {
      hint.textContent = refusal;
      return;
    }
    combo = pressed;
    suggestHold(combo);
    stopRecording(keyDown);
  }

  /**
   * `T` takes in `TextButton` only where `takesText` is asked for, `AppButton`
   * only with `takesApp`, and `LayoutButton` only with `layoutTargets`.
   */
  function open<T extends Named | TextButton | AppButton | LayoutButton = Named>(
    title: string,
    initial: T | null,
    save: (saved: T) => void,
    asked: RecordOptions = {},
  ) {
    const { keysOnly = false, noName = keysOnly } = asked;
    done = save as (saved: Named | TextButton | AppButton | LayoutButton) => void;
    const from: Named | TextButton | AppButton | LayoutButton | null = initial;
    const written = from && 'text' in from ? from : null;
    const opens = from && 'app' in from ? from : null;
    const switching = from && 'layout' in from ? from : null;
    const keys =
      from && !('text' in from) && !('app' in from) && !('layout' in from) ? from : null;
    opening++;
    reject = asked.reject;
    modifiersAlone = asked.modifiersAlone ?? false;
    asksHold = asked.asksHold ?? false;
    clear = asked.clear;
    $('editor-hold-field').hidden = !asksHold;
    openedHeld = keys?.hold ?? false;
    chose = false;
    (openedHeld ? holdChoice : pressChoice).checked = true;
    clearButton.hidden = !clear;
    $('editor-label-field').hidden = noName;
    $('preset-field').hidden = keysOnly;
    $('editor-image-field').hidden = !asked.takesImage;
    picture.reset();
    const image = asked.takesImage ? from?.image : undefined;
    own = opens?.app.icon ? undefined : image;
    auto = opens?.app.icon ? image : undefined;
    $('editor-join-field').hidden = !asked.canJoin;
    joinRight.disabled = !asked.canJoin?.right;
    joinBelow.disabled = !asked.canJoin?.below;
    if (asked.canJoin?.right && from?.join === 'right') joinRight.checked = true;
    else if (asked.canJoin?.below && from?.join === 'below') joinBelow.checked = true;
    else joinNone.checked = true;
    combo = keys && { modifiers: keys.modifiers, key: keys.key };
    label.value = from?.label ?? '';
    typed = false;
    untyped = {
      keys: keys?.label ?? '',
      text: written?.label ?? '',
      app: opens?.label ?? '',
      layout: switching?.label ?? '',
    };
    text.value = written?.text ?? '';
    layoutTargets = asked.layoutTargets ?? [];
    layoutTarget.replaceChildren(
      ...layoutTargets.map((target) => new Option(target.name, String(target.value))),
    );
    if (switching && layoutTargets.some((target) => target.value === switching.layout)) {
      layoutTarget.value = String(switching.layout);
    } else if (layoutTargets.length) {
      layoutTarget.value = String(layoutTargets[0]!.value);
    }
    previousLayoutValue = layoutTarget.value;
    $('editor-kind-field').hidden = !asked.takesText && !asked.takesApp && !layoutTargets.length;
    textChoice.closest('label')!.hidden = !asked.takesText;
    appChoice.closest('label')!.hidden = !asked.takesApp;
    layoutChoice.closest('label')!.hidden = !layoutTargets.length;
    (written ? textChoice : opens ? appChoice : switching ? layoutChoice : keysChoice).checked = true;
    // The image it has stays as it is, and one taken off does not come back.
    showApp(opens?.app ?? null);
    showKind();
    $('editor-title').textContent = title;
    offered = presets(os, modifiersAlone);
    preset.replaceChildren(
      new Option('選んでください', ''),
      ...offered.map((p, i) => new Option(format(p, os), String(i))),
    );
    dialog.returnValue = '';
    stopRecording();
    dialog.showModal();
    // Kept from the last opening, where a low window had it scroll.
    dialog.querySelector('.content')!.scrollTop = 0;
    (noName ? record : label).focus();
  }

  /** Adds a shortcut to the list, or changes one in it. */
  function edit(shortcut: Shortcut | null) {
    const id = shortcut?.id ?? nextId(shortcuts);
    const save = (named: Named) => {
      const saved: Shortcut = { id, ...named };
      const exists = shortcuts.some((s) => s.id === id);
      options.change({
        shortcuts: exists
          ? shortcuts.map((s) => (s.id === id ? saved : s))
          : [...shortcuts, saved],
      });
    };
    const title = shortcut ? 'ショートカットを編集' : 'ショートカットを追加';
    open<Named>(title, shortcut, save, { takesImage: true });
  }

  record.addEventListener('click', () => {
    if (recording) return stopRecording();
    recording = true;
    tell(true);
    hint.textContent = '';
    preset.value = '';
    showCombo();
    record.focus();
  });
  // Also the end of the wait for a release, which would not arrive here.
  record.addEventListener('blur', () => {
    if (recording) stopRecording();
    tell(false);
  });
  record.addEventListener('keydown', (event) => {
    if (!recording) {
      if (event.code === taken) {
        // Still held since it was recorded: a repeat must not press the button.
        if (event.repeat) event.preventDefault();
        // A new press: the release never came.
        else {
          taken = null;
          tell(false);
        }
      }
      return;
    }
    // Otherwise the WebView would act on Ctrl+F, F5, Tab and the like.
    event.preventDefault();
    event.stopPropagation();
    taken = event.code;
    if (event.repeat) return;
    if (event.code === 'Escape' && heldModifiers(event).length === 0) return stopRecording();
    const modifierOnly = MODIFIER_CODE.test(event.code);
    if (!modifierOnly) together = null;
    else if (modifiersAlone) {
      // A new start once the last ones have all been let go.
      if (!down.length) together = [];
      down.push(event.code);
      together &&= [...down];
    }
    const pressed = fromKeyboardEvent(event);
    if (pressed) return take(pressed, true);
    hint.textContent = !modifierOnly
      ? 'このキーは使えません'
      : together && modifierCombo(together)
        ? '離すと決まります。続けて別のキーも押せます'
        : '続けて、もう1つのキーを押してください';
  });
  // A released Space clicks the button, which would start recording again.
  record.addEventListener('keyup', (event) => {
    if (event.code === taken) {
      taken = null;
      event.preventDefault();
      if (!recording) tell(false);
    }
    if (!down.includes(event.code)) return;
    // Or the WebView would open its menu on Alt.
    event.preventDefault();
    down = down.filter((code) => code !== event.code);
    const pressed = !down.length && together && modifierCombo(together);
    if (pressed) take(pressed, false);
  });
  // Escape ends the recording, not the dialog.
  dialog.addEventListener('cancel', (event) => {
    if (recording) event.preventDefault();
  });

  preset.addEventListener('change', () => {
    const chosen = offered[Number(preset.value || NaN)];
    if (!chosen) return;
    combo = { modifiers: chosen.modifiers, key: chosen.key };
    if (!label.value.trim()) {
      label.value = untyped.keys = chosen.label;
      typed = false;
    }
    suggestHold(combo);
    stopRecording();
  });

  keysChoice.addEventListener('change', changeKind);
  textChoice.addEventListener('change', () => {
    // A key being read would be hidden from here on.
    stopRecording();
    changeKind();
    text.focus();
    // To the end, for the note under the field, which a low window would hide.
    const content = dialog.querySelector('.content')!;
    content.scrollTop = content.scrollHeight;
  });
  appChoice.addEventListener('change', () => {
    stopRecording();
    changeKind();
    // To the end, past the image, which a low window would leave in the way.
    const content = dialog.querySelector('.content')!;
    content.scrollTop = content.scrollHeight;
  });
  layoutChoice.addEventListener('change', () => {
    stopRecording();
    changeKind();
    const content = dialog.querySelector('.content')!;
    content.scrollTop = content.scrollHeight;
  });
  layoutTarget.addEventListener('change', () => {
    if (label.value.trim() === layoutAutoName(previousLayoutValue)) {
      label.value = untyped.layout = '';
      typed = false;
    }
    previousLayoutValue = layoutTarget.value;
    showSave();
  });
  appChoose.addEventListener('click', async () => {
    const mine = opening;
    const chosen = await picker.choose();
    // Chosen for a dialog that is not there any more.
    if (mine !== opening || !dialog.open) return;
    appChoose.focus();
    if (!chosen) return;
    // A name that only said which app it was says which it is now.
    if (app && label.value.trim() === cutName(app.name)) {
      label.value = untyped.app = '';
      typed = false;
    }
    // The icon of the app before is not to come back from under the user's image.
    if (own) auto = undefined;
    showApp(chosen, !own && !$('editor-image-field').hidden);
  });
  // The key that chose from the list may still be held, and would open it again.
  appChoose.addEventListener('keydown', (event) => {
    if (event.repeat && event.key === 'Enter') event.preventDefault();
  });
  text.addEventListener('input', showSave);
  label.addEventListener('input', () => (typed = true));

  // Not `change`, which choosing the one already selected does not send.
  for (const choice of [pressChoice, holdChoice]) {
    choice.addEventListener('click', () => (chose = true));
  }

  dialog.addEventListener('close', () => {
    recording = false;
    down = [];
    // What is still on its way is not of this button any more.
    picture.reset();
    dropIcon();
    // Before what was recorded is saved, or the slot emptied.
    tell(false);
    if (dialog.returnValue === 'clear') return clear?.();
    if (dialog.returnValue !== 'save') return;
    const name = label.value.trim() || autoName();
    const chosen = own ?? (appChoice.checked ? auto : undefined);
    const image = chosen ? { image: chosen } : {};
    const join = $('editor-join-field').hidden
      ? {}
      : joinRight.checked
        ? { join: 'right' as const }
        : joinBelow.checked
          ? { join: 'below' as const }
          : {};
    if (textChoice.checked) {
      if (!text.value.trim()) return;
      // In the PC's order, or its answer would draw the slot anew.
      return done({ label: name, ...image, ...join, text: text.value });
    }
    if (appChoice.checked) {
      if (!app) return;
      const iconed = !own && auto ? { icon: true } : {};
      return done({ label: name, ...image, ...join, app: { ...app, ...iconed } });
    }
    if (layoutChoice.checked) {
      const target = selectedLayoutTarget();
      if (target === null) return;
      return done({ label: name, ...image, ...join, layout: target });
    }
    if (!combo) return;
    const named: Named = { label: name, ...combo, ...image, ...join };
    if (asksHold) named.hold = holdChoice.checked;
    done(named);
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
  clearButton.addEventListener('click', () => dialog.close('clear'));
  add.addEventListener('click', () => edit(null));
  $('reset').addEventListener('click', () => {
    confirmReset.returnValue = '';
    confirmReset.showModal();
  });
  confirmReset.addEventListener('close', () => {
    if (confirmReset.returnValue === 'reset') options.reset();
  });

  return {
    /** The same dialog, for a combination kept outside the list. */
    record: open,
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
