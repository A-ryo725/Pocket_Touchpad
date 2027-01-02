import type {
  AppButton,
  Deck,
  DeckButton,
  DeckLayout,
  Join,
  LayoutButton,
  LayoutTarget,
  Os,
  Role,
  Settings,
  TextButton,
  Turn,
} from './api';
import { firstLine, type Named, type RecordOptions } from './editor';
import { icon } from './icon';
import { BACKGROUND_SIDE, createImageField, thumbnail } from './image';
import { format, keyNames, type Combo } from './shortcuts';

export interface DeckOptions {
  change(patch: Partial<Settings>): void;
  /**
   * Has the PC put the layout of this number back to how it came. Done once it
   * has answered.
   */
  reset(index: number): Promise<void>;
  /**
   * Asks for a key combination, or with `takesText` a text to paste, or with
   * `takesApp` an app to open, or with `layoutTargets` a layout to switch to;
   * `save` is not called if the user gives up.
   */
  record<T extends Named | TextButton | AppButton | LayoutButton = Named>(
    title: string,
    initial: T | null,
    save: (recorded: T) => void,
    options?: RecordOptions,
  ): void;
}

const LAYOUTS = 3;
const COLUMNS = 3;
const SLOTS = 12;
const MAX_ROLES = 4;
/** How far the pointer goes before a press is a drag and no longer a click. */
const DRAG = 5;

/** The names a role starts with, in the order they are offered. */
const KINDS: Record<Turn['type'], string> = {
  scroll: 'スクロール',
  scrollSideways: '横スクロール',
  zoom: 'ズーム',
  keys: 'キー',
};
const STEP: Record<Join, number> = { right: 1, below: COLUMNS };
const SIDES = [
  ['right', '右'],
  ['left', '左'],
] as const;

function cells(at: number, join?: Join): number[] | null {
  if (!join) return [at];
  const other = at + STEP[join];
  if (at < 0 || other >= SLOTS || (join === 'right' && other % COLUMNS === 0)) return null;
  return [at, other];
}

/** The slot whose button covers `cell`, or `cell` itself. */
export function originOf(buttons: (DeckButton | null)[], cell: number): number {
  const origin = buttons.findIndex((b, at) => b?.join && at + STEP[b.join] === cell);
  return origin < 0 ? cell : origin;
}

export function canJoin(buttons: (DeckButton | null)[], at: number) {
  const ok = (dir: Join) => {
    const place = cells(at, dir);
    if (!place) return false;
    const other = place[1]!;
    if (buttons[at]?.join === dir) return true;
    return !buttons[other]?.join && originOf(buttons, other) === other;
  };
  return { right: ok('right'), below: ok('below') };
}

export interface Moved {
  buttons: (DeckButton | null)[];
  at: number;
  moved: Record<number, number>;
}

export function move(buttons: (DeckButton | null)[], from: number, to: number): Moved | null {
  if (from === to) return null;
  const join = buttons[from]?.join;
  const other = buttons[to]?.join;
  if (other && other !== join) {
    if (join) return null; // joined the other way round
    const back = move(buttons, to, from); // the joined one goes to the small one's place
    return back && { ...back, at: back.moved[from]! };
  }
  const own = cells(from, join);
  if (!own) return null;
  for (const origin of other || !join ? [to] : [to, to - STEP[join]]) {
    const place = cells(origin, join);
    if (!place || origin === from) continue;
    const pushed = place.filter((c) => !own.includes(c));
    const freed = own.filter((c) => !place.includes(c));
    if (!other && join && pushed.some((c) => buttons[c]?.join || originOf(buttons, c) !== c)) {
      continue;
    }
    const next = [...buttons];
    const moved: Record<number, number> = {};
    freed.forEach((c, i) => {
      const src = pushed[i]!;
      next[c] = buttons[src]!;
      moved[src] = c;
    });
    place.forEach((c, i) => {
      next[c] = buttons[own[i]!]!;
    });
    return { buttons: next, at: origin, moved };
  }
  return null;
}

function turnOf(type: Turn['type']): Turn {
  if (type !== 'keys') return { type };
  return {
    type,
    right: { modifiers: [], key: 'ArrowRight' },
    left: { modifiers: [], key: 'ArrowLeft' },
  };
}

/** The role with this image, or with none. */
function withImage({ image: _, ...role }: Role, image?: string): Role {
  return image ? { ...role, image } : role;
}

/** The layout with this background in PC field order, or with none. */
export function withBackground(
  { name, dial, dialCenter, buttons }: DeckLayout,
  background?: string,
): DeckLayout {
  return {
    name,
    ...(background ? { background } : {}),
    dial,
    ...(dialCenter !== undefined ? { dialCenter } : {}),
    buttons,
  };
}

/** The layout with this dial center action in PC field order, or with none. */
export function withDialCenter(
  { name, background, dial, buttons }: DeckLayout,
  dialCenter?: LayoutTarget,
): DeckLayout {
  return {
    name,
    ...(background ? { background } : {}),
    dial,
    ...(dialCenter !== undefined ? { dialCenter } : {}),
    buttons,
  };
}

function element<K extends keyof HTMLElementTagNameMap>(tag: K, className = '', text = '') {
  const made = document.createElement(tag);
  made.className = className;
  made.textContent = text;
  return made;
}

function keys(combo: Combo, os: Os) {
  const line = element('span', 'keys');
  // The space keeps the names apart when read aloud.
  for (const name of keyNames(combo, os)) line.append(element('kbd', '', name), ' ');
  return line;
}

/**
 * Draws into `target` only when `of` has changed: a state comes twice a second,
 * and a press must not lose what it began on.
 */
function refill(target: HTMLElement, of: unknown, draw: () => (Node | string)[]) {
  const drawn = JSON.stringify(of);
  if (target.dataset.drawn === drawn) return false;
  target.dataset.drawn = drawn;
  target.replaceChildren(...draw());
  return true;
}

/** A name field that a state arriving does not overwrite while it is typed in. */
function nameField(input: HTMLInputElement, commit: (value: string) => void) {
  let shown = input.value;
  const editing = () => document.activeElement === input && input.value !== shown;
  input.addEventListener('change', () => {
    shown = input.value;
    commit(shown);
  });
  return {
    editing,
    show(value: string) {
      if (editing()) return;
      if (input.value !== value) input.value = value;
      shown = value;
    },
  };
}

/** The layouts of the left-hand device: their names, buttons and dial. */
export function createDeckSettings(options: DeckOptions) {
  const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
  const panel = $('deck-panel');
  const grid = $('deck-slots');
  const face = $<HTMLButtonElement>('deck-dial-button');
  const dialPanel = $('deck-dial');
  const dialCenter = $<HTMLSelectElement>('deck-dial-center-action');
  const dialCenterNote = $('deck-dial-center-note');
  const add = $<HTMLButtonElement>('deck-role-add');
  const confirm = $<HTMLDialogElement>('confirm-layout');

  let deck: Deck;
  let os: Os = 'windows';
  let dialCenterSignature = '';

  /** The layout being edited, which is the one the phone shows. */
  const layout = () => deck.layouts[deck.selected]!;

  const layoutTargetName = (target: LayoutTarget) =>
    target === 'next' ? '次の配置' : (deck.layouts[target]?.name ?? `配置${target + 1}`);

  const otherLayoutTargets = (at: number): { value: LayoutTarget; name: string }[] => [
    { value: 'next', name: '次の配置（順番に切り替え）' },
    ...deck.layouts
      .map((one, index) => ({ value: index as LayoutTarget, name: one.name }))
      .filter((one) => one.value !== at),
  ];

  dialCenter.addEventListener('change', () => {
    const value = dialCenter.value;
    const target: LayoutTarget | undefined =
      value === '' ? undefined : value === 'next' ? 'next' : Number(value);
    save(withDialCenter(layout(), target));
  });

  /** A reset has been asked for and not yet answered. */
  let resetting = false;

  /** Kept here at once, so that the next edit builds on it. */
  function put(next: Deck) {
    // It would be made of the layouts from before the reset, and undo it.
    if (resetting) return;
    show(next, os);
    options.change({ deck });
  }

  // `to`: for a dialog, the layout it was opened for, which `selected` may have left.
  const save = (changed: DeckLayout, to = deck.selected) =>
    put({ ...deck, layouts: deck.layouts.map((one, i) => (i === to ? changed : one)) });

  function setButton(at: number, button: DeckLayout['buttons'][number], to = deck.selected) {
    const one = deck.layouts[to]!;
    save({ ...one, buttons: one.buttons.map((b, i) => (i === at ? button : b)) }, to);
  }
  const setDial = (dial: Role[], to = deck.selected) => save({ ...deck.layouts[to]!, dial }, to);
  const setRole = (at: number, role: Role, to = deck.selected) =>
    setDial(deck.layouts[to]!.dial.map((one, i) => (i === at ? role : one)), to);

  // Here and not in the page, where the tabs at the left are the only ones.
  panel.setAttribute('role', 'tabpanel');
  const tabs = Array.from({ length: LAYOUTS }, (_, at) => {
    const tab = element('button');
    tab.type = 'button';
    tab.id = `deck-tab-${at}`;
    tab.setAttribute('role', 'tab');
    tab.setAttribute('aria-controls', panel.id);
    tab.addEventListener('click', () => select(at));
    return tab;
  });
  $('deck-tabs').append(...tabs);
  $('deck-tabs').addEventListener('keydown', (event) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const at = tabs.indexOf(event.target as HTMLButtonElement);
    const to: Record<string, number> = {
      ArrowLeft: at - 1,
      ArrowRight: at + 1,
      Home: 0,
      End: tabs.length - 1,
    };
    if (at < 0 || !(event.key in to)) return;
    event.preventDefault();
    const next = (to[event.key]! + tabs.length) % tabs.length;
    select(next);
    tabs[next]!.focus();
  });

  function select(at: number) {
    if (at !== deck.selected) put({ ...deck, selected: at });
  }

  const name = nameField($<HTMLInputElement>('deck-name'), (value) =>
    save({ ...layout(), name: value }),
  );
  const background = createImageField({
    of: '背景の',
    side: BACKGROUND_SIDE,
    change: (image) => save(withBackground(layout(), image)),
  });
  $('deck-background').append(background.element);
  let backgroundLayout = -1;

  /** The slot being dragged, from where the pointer took it. */
  let drag: { from: number; pointer: number; x: number; y: number; moved: boolean } | null = null;
  /** The last press was a drag, so the click that ends it is not one. */
  let dragged = false;

  const slotUnder = (event: PointerEvent) =>
    slots.indexOf(
      document.elementFromPoint(event.clientX, event.clientY)?.closest('button') as HTMLButtonElement,
    );

  function mark(over: number) {
    const canDrop = !!drag?.moved && over >= 0 && move(layout().buttons, drag.from, over) !== null;
    slots.forEach((slot, at) => {
      slot.classList.toggle('dragged', !!drag?.moved && at === drag.from);
      slot.classList.toggle('over', canDrop && at === over);
    });
  }

  function endDrag() {
    drag = null;
    mark(-1);
  }

  function edit(at: number) {
    const to = deck.selected;
    const buttons = layout().buttons;
    const button = buttons[at];
    options.record<Named | TextButton | AppButton | LayoutButton>(
      button ? `ボタン${at + 1}を編集` : `ボタン${at + 1}に登録`,
      button,
      (saved) => {
        if ('text' in saved || 'app' in saved || 'layout' in saved) {
          return setButton(at, saved, to);
        }
        const { label, modifiers, key, hold = false, image, join } = saved;
        // In the PC's order, or its answer would draw the slot anew.
        setButton(
          at,
          {
            label,
            ...(image ? { image } : {}),
            ...(join ? { join } : {}),
            modifiers,
            key,
            hold,
          },
          to,
        );
      },
      {
        takesText: true,
        takesApp: true,
        layoutTargets: otherLayoutTargets(to),
        takesImage: true,
        canJoin: canJoin(buttons, at),
        modifiersAlone: true,
        asksHold: true,
        clear: button ? () => setButton(at, null, to) : undefined,
      },
    );
  }

  // Made once and only refilled, so that the focus stays, and so does a press
  // that began before a redraw.
  const slots = Array.from({ length: SLOTS }, (_, at) => {
    const slot = element('button', 'slot');
    slot.type = 'button';
    slot.addEventListener('click', (event) => {
      // `detail` is 0 for the keyboard, whose click is never that of a drag.
      if (!(dragged && event.detail)) edit(at);
    });
    slot.addEventListener('keydown', (event) => {
      if (!event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
      const buttons = layout().buttons;
      const button = buttons[at];
      let cell: number;
      if (event.key === 'ArrowLeft') {
        if (at % COLUMNS === 0) return;
        cell = at - 1;
      } else if (event.key === 'ArrowRight') {
        cell = at + (button?.join === 'right' ? 2 : 1);
        if (Math.floor(cell / COLUMNS) !== Math.floor(at / COLUMNS)) return;
      } else if (event.key === 'ArrowUp') {
        cell = at - COLUMNS;
        if (cell < 0) return;
      } else if (event.key === 'ArrowDown') {
        cell = at + (button?.join === 'below' ? COLUMNS * 2 : COLUMNS);
        if (cell >= SLOTS) return;
      } else {
        return;
      }
      event.preventDefault();
      const moved = move(buttons, at, originOf(buttons, cell));
      if (!moved) return;
      save({ ...layout(), buttons: moved.buttons });
      slots[moved.at]!.focus();
    });
    // Pointer events: in a Tauri window on Windows, HTML drag and drop does not
    // arrive.
    slot.addEventListener('pointerdown', (event) => {
      dragged = false;
      if (event.button !== 0 || !event.isPrimary) return;
      const { pointerId: pointer, clientX: x, clientY: y } = event;
      drag = { from: at, pointer, x, y, moved: false };
      // So that the moves arrive from outside the slot.
      slot.setPointerCapture(pointer);
    });
    slot.addEventListener('pointermove', (event) => {
      if (drag?.pointer !== event.pointerId) return;
      drag.moved ||= Math.hypot(event.clientX - drag.x, event.clientY - drag.y) >= DRAG;
      if (drag.moved) mark(slotUnder(event));
    });
    slot.addEventListener('pointerup', (event) => {
      if (drag?.pointer !== event.pointerId) return;
      const { from, moved: isDrag } = drag;
      endDrag();
      if (!isDrag) return;
      dragged = true;
      const to = slotUnder(event);
      if (to < 0) return;
      const moved = move(layout().buttons, from, to);
      if (moved) save({ ...layout(), buttons: moved.buttons });
    });
    // Cancelled, or taken away; after `pointerup` there is nothing left to end.
    for (const type of ['pointercancel', 'lostpointercapture']) slot.addEventListener(type, endDrag);
    return slot;
  });
  grid.append(...slots);

  /** The slot of an app is its image, or in words where that cannot be seen. */
  function appFace({ label, image }: AppButton): Node[] {
    const words = () => [element('span', 'name', label), element('small', '', 'アプリを開く')];
    if (!image) return words();
    const face = thumbnail(image, (lost) => lost.replaceWith(...words()));
    face.classList.add('face');
    return [face];
  }

  function fill(slot: HTMLButtonElement, at: number) {
    const buttons = layout().buttons;
    const button = buttons[at];
    const covered = originOf(buttons, at) !== at;
    slot.hidden = covered;
    const row = Math.floor(at / COLUMNS) + 1;
    const col = (at % COLUMNS) + 1;
    const rowSpan = !covered && button?.join === 'below' ? 2 : 1;
    const colSpan = !covered && button?.join === 'right' ? 2 : 1;
    slot.style.gridArea = `${row} / ${col} / ${row + rowSpan} / ${col + colSpan}`;
    if (covered) return;
    const targetName = button && 'layout' in button ? layoutTargetName(button.layout) : '';
    const changed = refill(slot, [button, os, targetName], () => {
      if (!button) return [icon('add')];
      if ('app' in button) return appFace(button);
      const image = button.image ? [thumbnail(button.image)] : [];
      const title = element('span', 'name', button.label);
      if ('text' in button) {
        return [...image, title, element('small', 'first-line', firstLine(button.text))];
      }
      if ('layout' in button) {
        return [...image, title, element('small', '', `配置切替：${targetName}`)];
      }
      const held = button.hold ? [element('small', '', '押している間')] : [];
      return [...image, title, keys(button, os), ...held];
    });
    if (!changed) return;
    slot.classList.toggle('free', !button);
    // The image alone does not say which app it is.
    if (button && 'app' in button) slot.title = button.label;
    else slot.removeAttribute('title');
    const spoken = !button
      ? '空き'
      : 'text' in button
        ? `${button.label}、文章を貼り付け`
        : 'app' in button
          ? `${button.label}、アプリを開く`
          : 'layout' in button
            ? `${button.label}、${targetName}に切り替え`
            : `${button.label}、${format(button, os)}${button.hold ? '、押している間' : ''}`;
    slot.setAttribute('aria-label', `ボタン${at + 1}：${spoken}`);
  }

  face.addEventListener('click', () => {
    dialPanel.hidden = !dialPanel.hidden;
    face.setAttribute('aria-expanded', String(!dialPanel.hidden));
  });

  function quiet(image: string, action: () => void) {
    const button = element('button', 'quiet');
    button.type = 'button';
    button.append(icon(image));
    button.addEventListener('click', action);
    return button;
  }

  // As the slots: a row is refilled, not rebuilt, as a list on its way to
  // saving must not take the focus from the next field.
  const roles = Array.from({ length: MAX_ROLES }, (_, at) => {
    const item = element('li');
    const label = element('input');
    label.maxLength = 20;
    label.autocomplete = 'off';
    label.spellcheck = false;
    label.setAttribute('aria-label', `役割${at + 1}の名前`);
    const field = nameField(label, (value) => setRole(at, { ...layout().dial[at]!, label: value }));

    const kind = element('select');
    kind.setAttribute('aria-label', `役割${at + 1}の種類`);
    kind.append(...Object.entries(KINDS).map(([value, text]) => new Option(text, value)));
    kind.addEventListener('change', () => {
      const old = layout().dial[at]!;
      const type = kind.value as Turn['type'];
      const renamed = old.label === KINDS[old.type] ? KINDS[type] : old.label;
      setRole(at, withImage({ label: renamed, ...turnOf(type) }, old.image));
    });
    const combo = element('span', 'combo');
    const chevron = icon('down');
    chevron.classList.add('chevron');
    combo.append(kind, chevron);

    const picture = createImageField({
      of: `役割${at + 1}の`,
      change: (image) => setRole(at, withImage(layout().dial[at]!, image)),
    });

    const move = (by: -1 | 1) => {
      // A file on its way was chosen for the role that leaves the row.
      picture.reset();
      roles[at + by]!.picture.reset();
      const dial = [...layout().dial];
      [dial[at], dial[at + by]] = [dial[at + by]!, dial[at]!];
      setDial(dial);
      // To the same arrow of the row it went to, or the other one at an end.
      const row = roles[at + by]!;
      const [same, other] = by < 0 ? [row.up, row.down] : [row.down, row.up];
      (same.disabled ? other : same).focus();
    };
    const up = quiet('up', () => move(-1));
    const down = quiet('down', () => move(1));
    const remove = quiet('delete', () => {
      // This row and those under it get other roles.
      for (const row of roles.slice(at)) row.picture.reset();
      setDial(layout().dial.filter((_, i) => i !== at));
      const row = roles[Math.min(at, layout().dial.length - 1)]!;
      (row.remove.disabled ? row.label : row.remove).focus();
    });
    const actions = element('div');
    actions.append(up, down, remove);

    const turns = element('div', 'turns');
    const sides = SIDES.map(([side, text]) => {
      const button = element('button');
      button.type = 'button';
      button.addEventListener('click', () => {
        const to = deck.selected;
        const role = layout().dial[at]!;
        if (role.type !== 'keys') return;
        options.record(
          `${text}に回すキーを登録`,
          { label: '', ...role[side] },
          ({ modifiers, key }) => {
            const now = deck.layouts[to]!.dial[at]!;
            if (now.type === 'keys') setRole(at, { ...now, [side]: { modifiers, key } }, to);
          },
          { noName: true },
        );
      });
      turns.append(button);
      return { side, text, button };
    });

    item.append(label, combo, actions, picture.element, turns);
    // `layoutShown`: the number of the layout whose role the row shows.
    return { item, label, field, kind, up, down, remove, turns, sides, picture, layoutShown: -1 };
  });
  $('deck-roles').append(...roles.map((role) => role.item));

  function showRole(at: number) {
    const row = roles[at]!;
    const { dial } = layout();
    const role = dial[at];
    row.item.hidden = !role;
    // A file on its way was chosen for a role that is not shown here any more.
    if (!role || row.layoutShown !== deck.selected) row.picture.reset();
    row.layoutShown = deck.selected;
    if (!role) return;
    row.picture.show(role.image);
    row.field.show(role.label);
    row.kind.value = role.type;
    row.up.disabled = at === 0;
    row.down.disabled = at === dial.length - 1;
    row.remove.disabled = dial.length === 1;
    for (const [button, action] of [
      [row.up, 'を上へ'],
      [row.down, 'を下へ'],
      [row.remove, 'を削除'],
    ] as const) {
      button.title = `${role.label}${action}`;
      button.setAttribute('aria-label', button.title);
    }
    row.turns.hidden = role.type !== 'keys';
    if (role.type !== 'keys') return;
    for (const { side, text, button } of row.sides) {
      const combo = role[side];
      const spoken = `役割${at + 1}の${text}に回すキー：${format(combo, os)}`;
      button.setAttribute('aria-label', spoken);
      refill(button, [combo, os], () => [`${text}に回す`, keys(combo, os)]);
    }
  }

  add.addEventListener('click', () => {
    const { dial } = layout();
    setDial([...dial, { label: KINDS.scroll, type: 'scroll' }]);
    roles[dial.length]!.label.focus();
    roles[dial.length]!.label.select();
  });

  /** The layout the question is about. */
  let toReset = 0;
  $('deck-reset').addEventListener('click', () => {
    toReset = deck.selected;
    $('layout-title').textContent = `「${layout().name}」を初期状態に戻しますか？`;
    confirm.returnValue = '';
    confirm.showModal();
  });
  confirm.addEventListener('close', () => {
    if (confirm.returnValue !== 'reset') return;
    background.reset();
    for (const row of roles) row.picture.reset();
    resetting = true;
    void options.reset(toReset).finally(() => (resetting = false));
  });

  function show(next: Deck, target: Os) {
    deck = next;
    os = target;
    tabs.forEach((tab, at) => {
      const title = deck.layouts[at]!.name;
      if (tab.textContent !== title) tab.textContent = title;
      tab.setAttribute('aria-selected', String(at === deck.selected));
      tab.tabIndex = at === deck.selected ? 0 : -1;
    });
    panel.setAttribute('aria-labelledby', tabs[deck.selected]!.id);
    name.show(layout().name);
    if (backgroundLayout !== deck.selected) {
      background.reset();
      backgroundLayout = deck.selected;
    }
    background.show(layout().background);
    slots.forEach(fill);
    const nextSignature = JSON.stringify([deck.selected, ...deck.layouts.map((l) => l.name)]);
    if (nextSignature !== dialCenterSignature) {
      dialCenterSignature = nextSignature;
      dialCenter.replaceChildren(
        new Option('ダイヤルの役割を切り替え', ''),
        new Option('次の配置（順番に切り替え）', 'next'),
        ...deck.layouts
          .map((one, index) => ({ one, index }))
          .filter(({ index }) => index !== deck.selected)
          .map(({ one, index }) => new Option(`「${one.name}」に切り替え`, String(index))),
      );
    }
    const center = layout().dialCenter;
    dialCenter.value = center === undefined ? '' : String(center);
    dialCenterNote.hidden = center === undefined || layout().dial.length <= 1;
    const listed = layout().dial.map((role) => role.label);
    const centerSummary = center === undefined ? null : `中央：${layoutTargetName(center)}に切り替え`;
    // The spaces keep the names apart when read aloud.
    refill(face, [listed, centerSummary], () => [
      element('span', 'name', 'ダイヤル'),
      ...listed.flatMap((label) => [' ', element('small', '', label)]),
      ...(centerSummary ? [' ', element('small', '', centerSummary)] : []),
    ]);
    roles.forEach((_, at) => showRole(at));
    add.disabled = layout().dial.length >= MAX_ROLES;
  }

  return {
    show,
    /** True while a name has been typed and not yet sent. */
    editing: (): boolean => name.editing() || roles.some((role) => role.field.editing()),
  };
}
