// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as api from './api';
import type {
  AppButton,
  Deck,
  DeckButton,
  DeckLayout,
  LayoutButton,
  Role,
  Settings,
  TextButton,
} from './api';
import { canJoin, createDeckSettings, move, originOf, withBackground } from './deck';
import { chooseFile, loadPage, standInForDrawing } from './dom';
import type { Named, RecordOptions } from './editor';

vi.mock('./api', () => ({ addImage: vi.fn(), getImage: vi.fn(async () => new ArrayBuffer(4)) }));

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

const button = (label: string, key: string, hold = false): DeckButton => ({
  label,
  modifiers: ['primary'],
  key,
  hold,
});

/** Slot 2 is free, so that there is one. */
const layout = (name: string): DeckLayout => ({
  name,
  dial: [
    { label: 'ズーム', type: 'zoom' },
    {
      label: 'ブラシ',
      type: 'keys',
      right: { modifiers: [], key: 'BracketRight' },
      left: { modifiers: [], key: 'BracketLeft' },
    },
  ],
  buttons: Array.from({ length: 12 }, (_, i) =>
    i === 2 ? null : button(`b${i + 1}`, `F${i + 1}`),
  ),
});

const deckOf = (): Deck => ({
  selected: 0,
  layouts: [layout('お絵かき'), layout('動画編集'), layout('普段使い')],
});

interface Recording {
  title: string;
  initial: Named | TextButton | AppButton | LayoutButton | null;
  save: (saved: Named | TextButton | AppButton | LayoutButton) => void;
  options?: RecordOptions;
}

let sent: Deck[];
let resets: number[];
/** The PC's answer to the last reset. */
let answer: () => Promise<void>;
let recorded: Recording[];
let settings: ReturnType<typeof createDeckSettings>;

/** `echo`: whether the window shows a change at once, as the store does. */
function start(deck = deckOf(), { echo = true } = {}) {
  loadPage();
  sent = [];
  resets = [];
  recorded = [];
  settings = createDeckSettings({
    change(patch: Partial<Settings>) {
      expect(Object.keys(patch)).toEqual(['deck']);
      sent.push(structuredClone(patch.deck!));
      if (echo) settings.show(patch.deck!, 'windows');
    },
    reset(index) {
      resets.push(index);
      return new Promise<void>((done) => {
        answer = async () => done();
      });
    },
    record: (title, initial, save, options) =>
      recorded.push({ title, initial, save: save as Recording['save'], options }),
  });
  settings.show(deck, 'windows');
}

beforeEach(() => start());
afterEach(() => vi.restoreAllMocks());

const tabs = () => [...$('deck-tabs').querySelectorAll<HTMLButtonElement>('[role="tab"]')];
const slots = () => [...$('deck-slots').querySelectorAll<HTMLButtonElement>('button')];
const slot = (i: number) => slots()[i]!;
const nameField = () => $<HTMLInputElement>('deck-name');
const focused = () => document.activeElement;
const last = () => sent.at(-1)!;
const labels = (at = 0) => last().layouts[at]!.buttons.map((b) => b?.label ?? null);

function type(input: HTMLInputElement, value: string) {
  input.focus();
  input.value = value;
  input.dispatchEvent(new Event('input', { bubbles: true }));
}
const commit = (input: HTMLInputElement) =>
  input.dispatchEvent(new Event('change', { bubbles: true }));

function press(target: HTMLElement, key: string, init: KeyboardEventInit = {}) {
  const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event);
  return event;
}

function pointer(
  target: HTMLElement,
  type: string,
  x: number,
  y: number,
  init: PointerEventInit = {},
) {
  target.dispatchEvent(
    new PointerEvent(type, {
      bubbles: true,
      cancelable: true,
      pointerId: 1,
      isPrimary: true,
      button: 0,
      clientX: x,
      clientY: y,
      ...init,
    }),
  );
}
/** The click a mouse makes after letting go, unlike that of the keyboard. */
const mouseClick = (target: HTMLElement) =>
  target.dispatchEvent(new MouseEvent('click', { bubbles: true, detail: 1 }));
const under = (element: Element | null) =>
  vi.spyOn(document, 'elementFromPoint').mockReturnValue(element);

describe('the tabs of the layouts', () => {
  const selected = () => tabs().filter((t) => t.getAttribute('aria-selected') === 'true');
  const shownName = () => nameField().value;

  it('are named after the layouts and open on the one chosen', () => {
    expect(tabs().map((t) => t.textContent)).toEqual(['お絵かき', '動画編集', '普段使い']);
    expect(selected()).toEqual([tabs()[0]]);
    expect(shownName()).toBe('お絵かき');
    const panel = $('deck-panel');
    expect(panel.getAttribute('role')).toBe('tabpanel');
    expect(panel.getAttribute('aria-labelledby')).toBe(tabs()[0]!.id);
    for (const tab of tabs()) expect(tab.getAttribute('aria-controls')).toBe('deck-panel');
  });

  it('say that they choose what the phone shows', () => {
    expect($('deck-tabs').getAttribute('aria-label')).toBe('スマホに出す配置');
    expect($('deck-tabs').nextElementSibling!.textContent).toBe('選んだ配置が、スマホに出ます。');
  });

  it('choose what is edited and what the phone shows', () => {
    tabs()[2]!.click();
    expect(shownName()).toBe('普段使い');
    expect($('deck-panel').getAttribute('aria-labelledby')).toBe(tabs()[2]!.id);
    expect(sent).toEqual([{ ...deckOf(), selected: 2 }]);
  });

  it('send nothing when the one chosen is clicked', () => {
    tabs()[0]!.click();
    expect(sent).toEqual([]);
  });

  it('follow the choice in a state that arrives', () => {
    settings.show({ ...deckOf(), selected: 1 }, 'windows');
    expect(selected()).toEqual([tabs()[1]]);
    expect(shownName()).toBe('動画編集');
  });

  it('move with the arrows, round the ends, and with Home and End', () => {
    tabs()[0]!.focus();
    for (const [key, at] of [
      ['ArrowRight', 1],
      ['ArrowRight', 2],
      ['ArrowRight', 0],
      ['ArrowLeft', 2],
      ['Home', 0],
      ['End', 2],
    ] as const) {
      expect(press(focused() as HTMLElement, key).defaultPrevented, key).toBe(true);
      expect(focused(), key).toBe(tabs()[at]);
      expect(selected(), key).toEqual([tabs()[at]]);
      expect(tabs().map((t) => t.tabIndex)).toEqual([0, 1, 2].map((i) => (i === at ? 0 : -1)));
    }
    expect(press(tabs()[2]!, 'ArrowLeft', { altKey: true }).defaultPrevented).toBe(false);
    expect(sent.map((deck) => deck.selected)).toEqual([1, 2, 0, 2, 0, 2]);
  });
});

describe('the name of a layout', () => {
  it('is sent when committed, and only that of the one chosen', () => {
    tabs()[1]!.click();
    type(nameField(), 'CLIP');
    expect(sent).toHaveLength(1);
    commit(nameField());
    expect(sent).toHaveLength(2);
    const expected = { ...deckOf(), selected: 1 };
    expected.layouts[1]!.name = 'CLIP';
    expect(last()).toEqual(expected);
    expect(tabs()[1]!.textContent).toBe('CLIP');
  });

  it('holds 10 characters', () => {
    expect(nameField().maxLength).toBe(10);
  });

  it('keeps what is being typed while another state comes', () => {
    expect(settings.editing()).toBe(false);
    nameField().focus();
    expect(settings.editing()).toBe(false);
    type(nameField(), 'CL');
    expect(settings.editing()).toBe(true);
    settings.show(deckOf(), 'windows');
    expect(nameField().value).toBe('CL');
    commit(nameField());
    expect(settings.editing()).toBe(false);
  });

  it('stays with its layout when another tab is clicked before the PC answers', () => {
    start(deckOf(), { echo: false });
    type(nameField(), 'CLIP');
    // As a browser does it: leaving the field commits, and then comes the click.
    commit(nameField());
    tabs()[1]!.click();
    const expected = { ...deckOf(), selected: 1 };
    expected.layouts[0]!.name = 'CLIP';
    expect(last()).toEqual(expected);
    expect(nameField().value).toBe('動画編集');
    expect(tabs()[0]!.textContent).toBe('CLIP');
  });

  it('shows what the PC made of it', () => {
    type(nameField(), '  ');
    commit(nameField());
    const answer = deckOf();
    answer.layouts[0]!.name = '配置1';
    settings.show(answer, 'windows');
    expect(nameField().value).toBe('配置1');
    expect(tabs()[0]!.textContent).toBe('配置1');
  });
});

describe('a slot', () => {
  it('says which it is, what it holds and how', () => {
    const deck = deckOf();
    deck.layouts[0]!.buttons[1] = button('手', 'Space', true);
    settings.show(deck, 'windows');
    expect(slots()).toHaveLength(12);
    expect(slot(0).textContent).toContain('b1');
    expect([...slot(0).querySelectorAll('kbd')].map((k) => k.textContent)).toEqual(['Ctrl', 'F1']);
    expect(slot(0).getAttribute('aria-label')).toBe('ボタン1：b1、Ctrl + F1');
    expect(slot(1).textContent).toContain('押している間');
    expect(slot(1).getAttribute('aria-label')).toBe('ボタン2：手、Ctrl + Space、押している間');
    expect(slot(2).getAttribute('aria-label')).toBe('ボタン3：空き');
    for (const one of slots()) expect(one.type).toBe('button');
  });

  it('is edited in the dialog, which starts from what it holds', () => {
    tabs()[1]!.click();
    slot(0).click();
    const { initial, options, save } = recorded[0]!;
    expect(initial).toEqual(button('b1', 'F1'));
    expect(options).toMatchObject({ modifiersAlone: true, asksHold: true });
    expect(options!.clear).toBeTypeOf('function');
    save({ label: '手', modifiers: [], key: 'Space', hold: true });
    const expected = { ...deckOf(), selected: 1 };
    expected.layouts[1]!.buttons[0] = { label: '手', modifiers: [], key: 'Space', hold: true };
    expect(last()).toEqual(expected);
  });

  it('is emptied from the dialog', () => {
    slot(0).click();
    recorded[0]!.options!.clear!();
    const expected = deckOf();
    expected.layouts[0]!.buttons[0] = null;
    expect(last()).toEqual(expected);
  });

  it('that is free starts from nothing and cannot be emptied', () => {
    slot(2).click();
    const { initial, options, save } = recorded[0]!;
    expect(initial).toBeNull();
    expect(options!.clear).toBeUndefined();
    save({ label: 'a', modifiers: [], key: 'KeyA', hold: false });
    expect(labels()[2]).toBe('a');
  });

  it('is saved into the newest deck, not the one the dialog opened on', () => {
    slot(0).click();
    const newer = deckOf();
    newer.layouts[0]!.name = 'new';
    settings.show(newer, 'windows');
    recorded[0]!.save({ label: 'a', modifiers: [], key: 'KeyA', hold: false });
    expect(last().layouts[0]!.name).toBe('new');
  });

  it('keeps its element and the focus when the grid is redrawn', () => {
    const before = slot(0);
    before.focus();
    const deck = deckOf();
    deck.layouts[0]!.buttons[0] = button('z', 'KeyZ');
    settings.show(deck, 'windows');
    expect(slot(0)).toBe(before);
    expect(focused()).toBe(before);
    expect(before.textContent).toContain('z');
  });
});

it('keeps both of two quick edits', () => {
  start(deckOf(), { echo: false });
  type(nameField(), 'a');
  commit(nameField());
  press(slot(0), 'ArrowRight', { ctrlKey: true });
  expect(last().layouts[0]!.name).toBe('a');
  expect(labels().slice(0, 2)).toEqual(['b2', 'b1']);
});

describe('swapping', () => {
  const moved = (target: DeckLayout, a: number, b: number): DeckLayout => ({
    ...target,
    buttons: move(target.buttons, a, b)!.buttons,
  });

  it('exchanges two slots, a free one too, and nothing else', () => {
    const before = layout('a');
    const after = moved(before, 0, 2);
    expect(after.buttons[0]).toBeNull();
    expect(after.buttons[2]).toEqual(before.buttons[0]);
    expect(after.buttons.slice(3)).toEqual(before.buttons.slice(3));
    expect(after.name).toBe('a');
    expect(before).toEqual(layout('a'));
  });

  it('goes to the neighbour with Ctrl and an arrow, and the focus with it', () => {
    const rows: [number, string, number][] = [
      [0, 'ArrowRight', 1],
      [1, 'ArrowLeft', 0],
      [1, 'ArrowDown', 4],
      [4, 'ArrowUp', 1],
    ];
    for (const [from, key, to] of rows) {
      start();
      slot(from).focus();
      const expected = moved(layout('お絵かき'), from, to);
      expect(press(slot(from), key, { ctrlKey: true }).defaultPrevented, key).toBe(true);
      expect(last().layouts[0], `${from} ${key}`).toEqual(expected);
      expect(focused(), `${from} ${key}`).toBe(slot(to));
    }
  });

  it('does nothing at an edge', () => {
    for (const [from, key] of [
      [0, 'ArrowLeft'],
      [0, 'ArrowUp'],
      [2, 'ArrowRight'],
      [3, 'ArrowLeft'],
      [11, 'ArrowDown'],
      [11, 'ArrowRight'],
    ] as const) {
      slot(from).focus();
      press(slot(from), key, { ctrlKey: true });
      expect(focused(), `${from} ${key}`).toBe(slot(from));
    }
    expect(sent).toEqual([]);
  });

  it('leaves arrows without Ctrl alone', () => {
    for (const init of [{}, { ctrlKey: true, altKey: true }, { metaKey: true }]) {
      expect(press(slot(0), 'ArrowRight', init).defaultPrevented).toBe(false);
    }
    expect(sent).toEqual([]);
  });

  describe('by dragging', () => {
    function drag(from: number, to: Element | null, distance = 100) {
      under(to);
      pointer(slot(from), 'pointerdown', 10, 10);
      pointer(slot(from), 'pointermove', 10 + distance, 10);
      pointer(slot(from), 'pointerup', 10 + distance, 10);
      mouseClick(slot(from));
    }

    it('exchanges the slot with the one it is let go over, and opens nothing', () => {
      drag(0, slot(2));
      expect(last().layouts[0]).toEqual(moved(layout('お絵かき'), 0, 2));
      expect(recorded).toEqual([]);
    });

    it('finds the slot under the pointer from what lies in it', () => {
      drag(0, null);
      const inside = slot(1).firstElementChild!;
      drag(0, inside);
      expect(sent).toHaveLength(1);
      expect(labels().slice(0, 2)).toEqual(['b2', 'b1']);
    });

    it('starts at 5px; less is a click', () => {
      drag(0, slot(1), 4);
      expect(sent).toEqual([]);
      expect(recorded).toHaveLength(1);
      drag(0, slot(1), 5);
      expect(sent).toHaveLength(1);
      expect(recorded).toHaveLength(1);
    });

    it('changes nothing outside the slots, on itself, or when cancelled', () => {
      drag(0, $('deck-dial-button'));
      drag(0, slot(0));
      under(slot(1));
      pointer(slot(0), 'pointerdown', 10, 10);
      pointer(slot(0), 'pointermove', 100, 10);
      pointer(slot(0), 'pointercancel', 100, 10);
      pointer(slot(0), 'pointerup', 100, 10);
      expect(sent).toEqual([]);
      expect(recorded).toEqual([]);
      // And the next click is one again.
      slot(0).click();
      expect(recorded).toHaveLength(1);
    });

    it('is over once the slot no longer has the pointer', () => {
      under(slot(1));
      pointer(slot(0), 'pointerdown', 10, 10);
      pointer(slot(0), 'pointermove', 100, 10);
      pointer(slot(0), 'lostpointercapture', 100, 10);
      expect($('deck-slots').querySelector('.over, .dragged')).toBeNull();
      pointer(slot(0), 'pointerup', 100, 10);
      expect(sent).toEqual([]);
    });

    it('is not started by another button of the mouse', () => {
      under(slot(1));
      pointer(slot(0), 'pointerdown', 10, 10, { button: 2 });
      pointer(slot(0), 'pointermove', 100, 10);
      pointer(slot(0), 'pointerup', 100, 10);
      expect(sent).toEqual([]);
    });

    it('marks the slot it would go to, and no longer once let go', () => {
      under(slot(1));
      pointer(slot(0), 'pointerdown', 10, 10);
      pointer(slot(0), 'pointermove', 100, 10);
      expect(slot(1).classList.contains('over')).toBe(true);
      expect(slot(0).classList.contains('dragged')).toBe(true);
      pointer(slot(0), 'pointerup', 100, 10);
      expect($('deck-slots').querySelector('.over, .dragged')).toBeNull();
    });

    it('does not take the click of the keyboard that follows', () => {
      under(slot(1));
      pointer(slot(0), 'pointerdown', 10, 10);
      pointer(slot(0), 'pointermove', 100, 10);
      pointer(slot(0), 'pointerup', 100, 10);
      slot(0).click();
      expect(recorded).toHaveLength(1);
    });
  });
});

describe('the dial', () => {
  const open = () => $('deck-dial-button').click();
  const rows = () => [...$('deck-roles').querySelectorAll('li')].filter((li) => !li.hidden);
  const nameOf = (i: number) => rows()[i]!.querySelector('input')!;
  const kindOf = (i: number) => rows()[i]!.querySelector('select')!;
  const named = (name: string) =>
    [...$('deck-dial').querySelectorAll('button')].find(
      // A row or its keys may be hidden; the section itself is left to `monitor.ts`.
      (b) => b.getAttribute('aria-label') === name && !b.closest('li[hidden], .turns[hidden]'),
    )!;
  const add = () => $<HTMLButtonElement>('deck-role-add');
  const dial = () => last().layouts[0]!.dial;
  const roles = () => dial().map((r) => r.label);
  const withRoles = (...dialRoles: Role[]) => {
    const deck = deckOf();
    deck.layouts[0]!.dial = dialRoles;
    start(deck);
    open();
  };
  const zoom = (label: string): Role => ({ label, type: 'zoom' });
  function choose(i: number, value: string) {
    kindOf(i).value = value;
    kindOf(i).dispatchEvent(new Event('change', { bubbles: true }));
  }

  it('names its roles on the face of the dial', () => {
    expect($('deck-dial-button').textContent).toContain('ダイヤル');
    expect($('deck-dial-button').textContent).toContain('ズーム');
    expect($('deck-dial-button').textContent).toContain('ブラシ');
  });

  it('opens and closes the list of its roles', () => {
    const face = $('deck-dial-button');
    expect(face.getAttribute('aria-controls')).toBe('deck-dial');
    expect(face.getAttribute('aria-expanded')).toBe('false');
    expect($('deck-dial').hidden).toBe(true);
    open();
    expect(face.getAttribute('aria-expanded')).toBe('true');
    expect($('deck-dial').hidden).toBe(false);
    expect(rows()).toHaveLength(2);
    expect(rows().map((_, i) => nameOf(i).value)).toEqual(['ズーム', 'ブラシ']);
    expect(rows().map((_, i) => kindOf(i).value)).toEqual(['zoom', 'keys']);
    expect([...kindOf(0).options].map((o) => o.text)).toEqual([
      'スクロール',
      '横スクロール',
      'ズーム',
      'キー',
    ]);
    expect(nameOf(0).maxLength).toBe(20);
    expect(nameOf(0).getAttribute('aria-label')).toBe('役割1の名前');
    expect(kindOf(0).getAttribute('aria-label')).toBe('役割1の種類');
    open();
    expect($('deck-dial').hidden).toBe(true);
    expect(face.getAttribute('aria-expanded')).toBe('false');
    expect(sent).toEqual([]);
  });

  it('adds roles up to four', () => {
    open();
    add().click();
    expect(dial().at(-1)).toEqual({ label: 'スクロール', type: 'scroll' });
    expect(focused()).toBe(nameOf(2));
    add().click();
    expect(dial()).toHaveLength(4);
    expect(add().disabled).toBe(true);
  });

  it('deletes all but the last, and keeps the focus in the list', () => {
    withRoles(zoom('a'), zoom('b'), zoom('c'));
    named('bを削除').focus();
    named('bを削除').click();
    expect(roles()).toEqual(['a', 'c']);
    expect(focused()).toBe(named('cを削除'));
    named('cを削除').click();
    expect(roles()).toEqual(['a']);
    expect(named('aを削除').disabled).toBe(true);
    expect(focused()).toBe(nameOf(0));
    expect(add().disabled).toBe(false);
  });

  it('moves a role up and down, and the focus with it', () => {
    withRoles(zoom('a'), zoom('b'), zoom('c'));
    expect(named('aを上へ').disabled).toBe(true);
    expect(named('cを下へ').disabled).toBe(true);
    named('cを上へ').focus();
    named('cを上へ').click();
    expect(roles()).toEqual(['a', 'c', 'b']);
    expect(focused()).toBe(named('cを上へ'));
    named('cを上へ').click();
    expect(roles()).toEqual(['c', 'a', 'b']);
    // At the end of the list the other arrow takes the focus.
    expect(focused()).toBe(named('cを下へ'));
    named('cを下へ').click();
    expect(roles()).toEqual(['a', 'c', 'b']);
  });

  it('names a role, without losing what is typed to a state', () => {
    open();
    type(nameOf(0), '拡大');
    expect(settings.editing()).toBe(true);
    settings.show(deckOf(), 'windows');
    expect(nameOf(0).value).toBe('拡大');
    commit(nameOf(0));
    expect(settings.editing()).toBe(false);
    expect(roles()).toEqual(['拡大', 'ブラシ']);
  });

  it('starts keys as the arrows right and left', () => {
    open();
    choose(0, 'keys');
    expect(dial()[0]).toEqual({
      label: 'キー',
      type: 'keys',
      right: { modifiers: [], key: 'ArrowRight' },
      left: { modifiers: [], key: 'ArrowLeft' },
    });
    expect(named('役割1の右に回すキー：→').textContent).toContain('右に回す');
  });

  it('renames a role that still has the standard name of its kind, and no other', () => {
    withRoles(zoom('ズーム'), zoom('拡大'));
    for (const [value, label] of [
      ['scroll', 'スクロール'],
      ['scrollSideways', '横スクロール'],
      ['keys', 'キー'],
      ['zoom', 'ズーム'],
    ] as const) {
      choose(0, value);
      expect(dial()[0]!.label).toBe(label);
      expect(dial()[0]!.type).toBe(value);
      choose(1, value);
      expect(dial()[1]!.label).toBe('拡大');
    }
    expect(dial()[0]).toEqual({ label: 'ズーム', type: 'zoom' });
  });

  it('records the keys of turning, which are neither named nor held', () => {
    open();
    for (const [side, key] of [
      ['右', 'right'],
      ['左', 'left'],
    ] as const) {
      const at = recorded.length;
      const now = key === 'right' ? ']' : '[';
      named(`役割2の${side}に回すキー：${now}`).click();
      const { initial, options, save } = recorded[at]!;
      expect(initial).toMatchObject({
        modifiers: [],
        key: key === 'right' ? 'BracketRight' : 'BracketLeft',
      });
      expect(options).toEqual({ noName: true });
      save({ label: 'ignored', modifiers: ['ctrl'], key: 'KeyA' });
      expect(dial()[1]).toMatchObject({
        label: 'ブラシ',
        [key]: { modifiers: ['ctrl'], key: 'KeyA' },
      });
      expect(dial()[1]).not.toHaveProperty(`${key}.label`);
    }
  });

  it('redraws nothing for a state that brings nothing new', () => {
    open();
    // A press that began on one of these must still be a click.
    const drawn = () => [
      $('deck-dial-button').firstChild,
      named('役割2の右に回すキー：]').lastChild,
      slot(0).firstChild,
    ];
    const before = drawn();
    settings.show(deckOf(), 'windows');
    drawn().forEach((node, i) => expect(node, String(i)).toBe(before[i]));
  });

  it('shows the roles of the layout chosen', () => {
    const deck = deckOf();
    deck.layouts[1]!.dial = [zoom('z')];
    start(deck);
    open();
    tabs()[1]!.click();
    expect(rows()).toHaveLength(1);
    expect(nameOf(0).value).toBe('z');
    expect(rows()[0]!.textContent).not.toContain('右に回す');
  });
});

describe('初期状態に戻す', () => {
  const dialog = () => $<HTMLDialogElement>('confirm-layout');

  it('asks first, and resets the layout shown', () => {
    tabs()[2]!.click();
    $('deck-reset').click();
    expect(dialog().open).toBe(true);
    expect(dialog().textContent).toContain('普段使い');
    expect(resets).toEqual([]);
    dialog().close('reset');
    expect(resets).toEqual([2]);
  });

  it('does nothing on キャンセル', () => {
    $('deck-reset').click();
    dialog().close('cancel');
    $('deck-reset').click();
    // Escape leaves no answer.
    dialog().close();
    expect(resets).toEqual([]);
  });

  it('keeps the layout when Enter is pressed', () => {
    const buttons = [...dialog().querySelectorAll('button')];
    expect(buttons.map((b) => [b.value, b.textContent])).toEqual([
      ['reset', '戻す'],
      ['cancel', 'キャンセル'],
    ]);
    expect(buttons[1]!.hasAttribute('autofocus')).toBe(true);
  });
});

describe('a button of a text', () => {
  const greeting: TextButton = { label: 'あいさつ', text: '\n \n  お世話になっております。\n二行目' };
  const withText = () => {
    const deck = deckOf();
    deck.layouts[0]!.buttons[4] = { ...greeting };
    return deck;
  };

  beforeEach(() => start(withText()));

  it('shows its name and the first line that says something', () => {
    const parts = [...slot(4).children].map((part) => part.textContent);
    expect(parts).toEqual(['あいさつ', 'お世話になっております。']);
    expect(slot(4).querySelector('kbd')).toBeNull();
    expect(slot(4).getAttribute('aria-label')).toBe('ボタン5：あいさつ、文章を貼り付け');
    expect(slot(4).classList.contains('free')).toBe(false);
  });

  it('is edited in the dialog, which takes a text for any button', () => {
    slot(4).click();
    const { initial, options } = recorded[0]!;
    expect(initial).toEqual(greeting);
    expect(options).toMatchObject({ takesText: true, modifiersAlone: true, asksHold: true });
    slot(0).click();
    expect(recorded[1]!.options).toMatchObject({ takesText: true });
    slot(2).click();
    recorded[2]!.save({ label: 'a', text: 'b' });
    expect(last().layouts[0]!.buttons[2]).toEqual({ label: 'a', text: 'b' });
    recorded[0]!.save({ label: '手', modifiers: [], key: 'Space', hold: true });
    expect(last().layouts[0]!.buttons[4]).toEqual({
      label: '手',
      modifiers: [],
      key: 'Space',
      hold: true,
    });
  });

  it('is swapped and emptied as any other', () => {
    press(slot(4), 'ArrowRight', { ctrlKey: true });
    expect(last().layouts[0]!.buttons[5]).toEqual(greeting);
    expect(slot(5).getAttribute('aria-label')).toBe('ボタン6：あいさつ、文章を貼り付け');
    slot(5).click();
    recorded[0]!.options!.clear!();
    expect(last().layouts[0]!.buttons[5]).toBeNull();
    expect(slot(5).getAttribute('aria-label')).toBe('ボタン6：空き');
  });

  it('goes with 初期状態に戻す', () => {
    $('deck-reset').click();
    $<HTMLDialogElement>('confirm-layout').close('reset');
    expect(resets).toEqual([0]);
    settings.show(deckOf(), 'windows');
    expect(slot(4).getAttribute('aria-label')).toBe('ボタン5：b5、Ctrl + F5');
  });

  it('is not what the dial asks for', () => {
    $('deck-dial-button').click();
    $('deck-roles').querySelector<HTMLButtonElement>('li:nth-child(2) .turns button')!.click();
    expect(recorded[0]!.options).not.toHaveProperty('takesText');
  });
});

/** `selected` can move back under a dialog, when saving the choice of a tab fails. */
describe('a dialog opened for a layout', () => {
  const moved = () => ({ ...deckOf(), selected: 1 });

  it('saves and empties the button of that layout', () => {
    slot(0).click();
    settings.show(moved(), 'windows');
    recorded[0]!.save({ label: 'a', modifiers: [], key: 'KeyA', hold: false });
    expect(last().selected).toBe(1);
    expect(labels(0)[0]).toBe('a');
    expect(labels(1)[0]).toBe('b1');
    settings.show(deckOf(), 'windows');
    slot(1).click();
    settings.show(moved(), 'windows');
    recorded[1]!.options!.clear!();
    expect(labels(0)[1]).toBeNull();
    expect(labels(1)[1]).toBe('b2');
  });

  it('saves the key of the dial of that layout', () => {
    $('deck-dial-button').click();
    $('deck-roles').querySelectorAll<HTMLButtonElement>('li')[1]!.querySelector<HTMLButtonElement>(
      '.turns button',
    )!.click();
    const newer = moved();
    newer.layouts[1]!.dial = [{ label: 'z', type: 'zoom' }];
    settings.show(newer, 'windows');
    recorded[0]!.save({ label: '', modifiers: [], key: 'KeyA' });
    expect(last().layouts[0]!.dial[1]).toMatchObject({ right: { modifiers: [], key: 'KeyA' } });
    expect(last().layouts[1]!.dial).toEqual([{ label: 'z', type: 'zoom' }]);
  });

  it('resets that layout', () => {
    $('deck-reset').click();
    settings.show(moved(), 'windows');
    $<HTMLDialogElement>('confirm-layout').close('reset');
    expect(resets).toEqual([0]);
  });
});

it('sends nothing made of the old layouts while a reset is unanswered', async () => {
  $('deck-reset').click();
  $<HTMLDialogElement>('confirm-layout').close('reset');
  tabs()[1]!.click();
  type(nameField(), 'CL');
  commit(nameField());
  press(slot(0), 'ArrowRight', { ctrlKey: true });
  expect(sent).toEqual([]);
  expect(tabs()[0]!.getAttribute('aria-selected')).toBe('true');
  await answer();
  await Promise.resolve();
  tabs()[1]!.click();
  expect(sent).toHaveLength(1);
});

describe('the images', () => {
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
  const rows = () => [...$('deck-roles').querySelectorAll('li')];
  const chooser = (i: number) => rows()[i]!.querySelector<HTMLElement>('.image-field')!;
  const inRow = (i: number, name: string) =>
    [...chooser(i).querySelectorAll('button')].find((b) => b.textContent === name)!;
  const dial = (at = 0) => last().layouts[at]!.dial;
  const images = (at = 0) => dial(at).map((role) => role.image);

  let adds: ((id: string | null) => void)[];
  async function choose(row: number) {
    const before = adds.length;
    chooseFile(chooser(row));
    await vi.waitFor(() => expect(adds).toHaveLength(before + 1));
  }
  const answerReset = () => answer();
  async function answerImage(id: string | null = 'ff') {
    adds.at(-1)!(id);
    await settle();
  }

  /** Both roles and the first button of the first layout have one. */
  const withImages = () => {
    const deck = deckOf();
    const [first] = deck.layouts;
    first!.dial[0]!.image = 'a0';
    first!.dial[1]!.image = 'a1';
    first!.buttons[0] = { ...button('b1', 'F1'), image: 'b0' };
    return deck;
  };

  beforeEach(() => {
    standInForDrawing();
    adds = [];
    vi.mocked(api.addImage)
      .mockReset()
      .mockImplementation(
        () =>
          new Promise((resolve, reject) => adds.push((id) => (id ? resolve(id) : reject(null)))),
      );
    start(withImages());
    $('deck-dial-button').click();
  });

  it('writes the image after the name, as the PC does, so that its answer draws nothing anew', () => {
    const answers = [
      { label: '手', image: 'b9', modifiers: [], key: 'Space', hold: true },
      { label: 'a', image: 'b8', text: 'b' },
    ];
    answers.forEach((answered, at) => {
      start();
      slot(at).click();
      // A key's parts come from the dialog in any order; a text goes on as it is.
      const { image, ...rest } = answered;
      const saved = 'text' in answered ? answered : { ...rest, image };
      recorded[0]!.save(saved as Named | TextButton);
      expect(Object.keys(last().layouts[0]!.buttons[at]!)).toEqual(Object.keys(answered));
      const drawn = [...slot(at).childNodes];
      const next = structuredClone(last());
      next.layouts[0]!.buttons[at] = answered;
      settings.show(next, 'windows');
      drawn.forEach((node, i) => expect(slot(at).childNodes[i]).toBe(node));
    });
  });

  it('show in the slots that have them, and are not dragged by themselves', () => {
    const image = slot(0).querySelector('img')!;
    expect(image.draggable).toBe(false);
    // Beside the name, which the settings window goes on showing.
    expect(slot(0).textContent).toContain('b1');
    expect(slot(1).querySelector('img')).toBeNull();
    expect(slot(0).getAttribute('aria-label')).toBe('ボタン1：b1、Ctrl + F1');
    // A press on the image is one on the slot: the style sheet sees to it.
    expect(image.parentElement).toBe(slot(0));
  });

  it('are asked for by a slot, and saved with what the dialog gives back', () => {
    slot(0).click();
    expect(recorded[0]!.initial).toMatchObject({ image: 'b0' });
    expect(recorded[0]!.options).toMatchObject({ takesImage: true });
    recorded[0]!.save({ label: '手', modifiers: [], key: 'Space', hold: true, image: 'b9' });
    const keys = { label: '手', modifiers: [], key: 'Space', hold: true };
    expect(last().layouts[0]!.buttons[0]).toEqual({ ...keys, image: 'b9' });
    slot(0).click();
    recorded[1]!.save({ label: '手', modifiers: [], key: 'Space', hold: true });
    expect(last().layouts[0]!.buttons[0]).not.toHaveProperty('image');
    expect(slot(0).querySelector('img')).toBeNull();
    slot(2).click();
    recorded[2]!.save({ label: 'a', text: 'b', image: 'b8' });
    expect(last().layouts[0]!.buttons[2]).toEqual({ label: 'a', text: 'b', image: 'b8' });
    expect(slot(2).querySelector('img')).not.toBeNull();
  });

  it('are not asked for by the keys of the dial', () => {
    rows()[1]!.querySelector<HTMLButtonElement>('.turns button')!.click();
    expect(recorded[0]!.options).toEqual({ noName: true });
  });

  it('go with their button as it is swapped', () => {
    press(slot(0), 'ArrowRight', { ctrlKey: true });
    expect(last().layouts[0]!.buttons[1]).toMatchObject({ label: 'b1', image: 'b0' });
    expect(slot(1).querySelector('img')).not.toBeNull();
    expect(slot(0).querySelector('img')).toBeNull();
  });

  it('stay through a change of name, kind and keys of a role, and go with it', () => {
    const name = rows()[0]!.querySelector('input')!;
    type(name, '拡大');
    commit(name);
    const kind = rows()[0]!.querySelector('select')!;
    for (const value of ['keys', 'scroll']) {
      kind.value = value;
      kind.dispatchEvent(new Event('change', { bubbles: true }));
      expect(dial()[0]).toMatchObject({ label: '拡大', type: value, image: 'a0' });
    }
    rows()[1]!.querySelector<HTMLButtonElement>('.turns button')!.click();
    recorded[0]!.save({ label: '', modifiers: [], key: 'KeyA' });
    expect(images()).toEqual(['a0', 'a1']);
    rows()[0]!.querySelector<HTMLButtonElement>('[aria-label="拡大を下へ"]')!.click();
    expect(images()).toEqual(['a1', 'a0']);
  });

  it('of a role are chosen and taken off in its row', async () => {
    const name = (b: HTMLElement) => b.getAttribute('aria-label');
    expect(name(inRow(1, '画像を選ぶ'))).toBe('役割2の画像を選ぶ');
    expect(name(inRow(1, '外す'))).toBe('役割2の画像を外す');
    await choose(1);
    expect(sent).toEqual([]);
    await answerImage();
    expect(images()).toEqual(['a0', 'ff']);
    inRow(0, '外す').click();
    expect(dial()[0]).toEqual({ label: 'ズーム', type: 'zoom' });
    expect(inRow(0, '外す').hidden).toBe(true);
    expect(focused()).toBe(inRow(0, '画像を選ぶ'));
  });

  it('of a role go to it under whatever name it has by then', async () => {
    await choose(0);
    const name = rows()[0]!.querySelector('input')!;
    type(name, '拡大');
    commit(name);
    await answerImage();
    expect(dial()[0]).toEqual({ label: '拡大', type: 'zoom', image: 'ff' });
  });

  it.each([
    ['is moved', () => rows()[0]!.querySelector<HTMLButtonElement>('[aria-label="ズームを下へ"]')!.click()],
    ['another is moved over', () => rows()[1]!.querySelector<HTMLButtonElement>('[aria-label="ブラシを上へ"]')!.click()],
    ['is removed', () => rows()[0]!.querySelector<HTMLButtonElement>('[aria-label="ズームを削除"]')!.click()],
    ['is of a layout no longer shown', () => tabs()[1]!.click()],
    ['is of a layout the PC has turned from', () => settings.show({ ...withImages(), selected: 1 }, 'windows')],
  ])('that comes late goes nowhere when the role %s', async (_, change) => {
    await choose(0);
    change();
    const before = sent.length;
    await answerImage();
    expect(sent).toHaveLength(before);
    expect(chooser(0).hasAttribute('data-busy')).toBe(false);
  });

  it('that comes late goes nowhere after a reset', async () => {
    await choose(0);
    $('deck-reset').click();
    $<HTMLDialogElement>('confirm-layout').close('reset');
    await answerReset();
    settings.show(deckOf(), 'windows');
    await answerImage();
    expect(sent).toEqual([]);
  });

  it('that cannot be kept leaves the one before, and says so in its row', async () => {
    await choose(0);
    await answerImage(null);
    expect(chooser(0).textContent).toContain('画像を保存できませんでした。');
    expect(chooser(1).textContent).not.toContain('画像を保存できませんでした。');
    expect(sent).toEqual([]);
    expect(chooser(0).querySelector('img')).not.toBeNull();
    // Not of the role that is shown there next.
    tabs()[1]!.click();
    expect(chooser(0).textContent).not.toContain('画像を保存できませんでした。');
    expect(chooser(0).querySelector('img')).toBeNull();
  });
});

describe('joined buttons', () => {
  const joined = (label: string, key: string, join: 'right' | 'below'): DeckButton => ({
    label,
    join,
    modifiers: [],
    key,
    hold: false,
  });

  function isValid(buttons: (DeckButton | null)[]): boolean {
    const used = new Set<number>();
    for (let at = 0; at < 12; at++) {
      const b = buttons[at];
      if (!b?.join) continue;
      const other = at + (b.join === 'right' ? 1 : 3);
      if (other >= 12 || (b.join === 'right' && other % 3 === 0)) return false;
      if (buttons[other]?.join) return false;
      if (used.has(at) || used.has(other)) return false;
      used.add(at);
      used.add(other);
    }
    return true;
  }

  it('handles edge fallback, collision fallback, swaps, delegation, and opposite-direction refusal', () => {
    const base = layout('t').buttons;
    // Right-joined at 0 moved to right edge (2) falls back to origin 1, pushing 2 -> 0.
    const edge = [...base];
    edge[0] = joined('W', 'F1', 'right');
    const edgeMoved = move(edge, 0, 2)!;
    expect(edgeMoved.at).toBe(1);
    expect(edgeMoved.buttons[1]?.label).toBe('W');
    expect(edgeMoved.buttons[2]?.label).toBe('b2'); // hidden partner moved with W
    expect(edgeMoved.buttons[0]).toBeNull(); // slot 2 was null

    // Below-joined at 0 moved to bottom row (9) falls back to origin 6.
    const tall = [...base];
    tall[0] = joined('T', 'F1', 'below');
    const tallMoved = move(tall, 0, 9)!;
    expect(tallMoved.at).toBe(6);
    expect([tallMoved.buttons[6]?.label, tallMoved.buttons[9]?.label]).toEqual(['T', 'b4']);

    // Same-orientation swap exchanges both buttons and their hidden partners.
    const same = [...base];
    same[0] = joined('A', 'F1', 'right');
    same[3] = joined('B', 'F4', 'right');
    const swapped = move(same, 0, 3)!;
    expect(swapped.at).toBe(3);
    expect([swapped.buttons[3]?.label, swapped.buttons[4]?.label]).toEqual(['A', 'b2']);
    expect([swapped.buttons[0]?.label, swapped.buttons[1]?.label]).toEqual(['B', 'b5']);

    // Opposite orientation returns null.
    const opp = [...base];
    opp[0] = joined('A', 'F1', 'right');
    opp[3] = joined('B', 'F4', 'below');
    expect(move(opp, 0, 3)).toBeNull();
    expect(move(opp, 3, 0)).toBeNull();

    // Small button onto joined button moves the joined button to the small one's place.
    const small = move(same, 6, 0)!;
    expect(small.buttons[6]?.label).toBe('A');
    expect(small.buttons[7]?.label).toBe('b2');
    expect(small.buttons[small.at]?.label).toBe('b7');

    // Collision fallback: W(0, right) moved to 3 when B(4, right) occupies 4..5 cannot fit.
    const blocked = [...base];
    blocked[0] = joined('W', 'F1', 'right');
    blocked[4] = joined('B', 'F5', 'right');
    expect(move(blocked, 0, 3)).toBeNull();
  });

  it('keeps invariants across 1000 seeded random layouts and moves', () => {
    let seed = 0x9e3779b9;
    const rand = (n: number) => {
      seed = (seed * 1664525 + 1013904223) >>> 0;
      return seed % n;
    };
    const pairs = (list: (DeckButton | null)[]) => {
      const map = new Map<string, string>();
      for (let at = 0; at < 12; at++) {
        const b = list[at];
        if (b?.join) {
          map.set(b.label, list[at + (b.join === 'right' ? 1 : 3)]?.label ?? 'null');
        }
      }
      return map;
    };
    for (let trial = 0; trial < 1000; trial++) {
      const buttons: (DeckButton | null)[] = Array.from({ length: 12 }, (_, i) =>
        rand(5) === 0 ? null : button(`k${i}`, `F${i + 1}`),
      );
      const count = rand(4);
      for (let k = 0; k < count; k++) {
        const at = rand(12);
        if (!buttons[at] || originOf(buttons, at) !== at || buttons[at]?.join) continue;
        const ok = canJoin(buttons, at);
        const dir = rand(2) === 0 ? 'right' : 'below';
        if (ok[dir]) buttons[at] = { ...buttons[at]!, join: dir };
      }
      expect(isValid(buttons)).toBe(true);
      const origins = buttons.map((_, i) => i).filter((i) => originOf(buttons, i) === i);
      const from = origins[rand(origins.length)]!;
      const to = origins[rand(origins.length)]!;
      const result = move(buttons, from, to);
      if (!result) continue;
      expect(isValid(result.buttons)).toBe(true);
      expect(originOf(result.buttons, result.at)).toBe(result.at);
      // No button lost or duplicated.
      const beforeLabels = buttons.map((b) => b?.label ?? null).sort();
      const afterLabels = result.buttons.map((b) => b?.label ?? null).sort();
      expect(afterLabels).toEqual(beforeLabels);
      // Every hidden partner stayed paired with its origin.
      expect(pairs(result.buttons)).toEqual(pairs(buttons));
    }
  });

  it('computes canJoin respecting edges, occupied/covered partners, and current direction', () => {
    const buttons = layout('c').buttons;
    buttons[0] = joined('A', 'F1', 'right');
    buttons[4] = joined('B', 'F5', 'below');
    expect(canJoin(buttons, 0)).toEqual({ right: true, below: true });
    expect(canJoin(buttons, 2)).toEqual({ right: false, below: true });
    expect(canJoin(buttons, 3)).toEqual({ right: false, below: true }); // right is joined B
    expect(canJoin(buttons, 6)).toEqual({ right: false, below: true }); // right is covered by B
    expect(canJoin(buttons, 9)).toEqual({ right: true, below: false });
    expect(canJoin(buttons, 11)).toEqual({ right: false, below: false });
  });

  it('sets gridArea, hides covered slots, blocks unplaceable drag, moves with Ctrl+arrows, and reveals hidden on clear', () => {
    const deck = deckOf();
    deck.layouts[0]!.buttons[0] = joined('A', 'F1', 'right');
    deck.layouts[0]!.buttons[3] = joined('B', 'F4', 'below');
    start(deck);

    expect(slot(0).style.gridArea).toBe('1 / 1 / 2 / 3');
    expect(slot(0).hidden).toBe(false);
    expect(slot(1).hidden).toBe(true);
    expect(slot(3).style.gridArea).toBe('2 / 1 / 4 / 2');
    expect(slot(6).hidden).toBe(true);

    // Opposite orientation drag shows no .over and makes no change.
    under(slot(3));
    pointer(slot(0), 'pointerdown', 10, 10);
    pointer(slot(0), 'pointermove', 100, 10);
    expect($('deck-slots').querySelector('.over')).toBeNull();
    pointer(slot(0), 'pointerup', 100, 10);
    expect(sent).toEqual([]);

    // Ctrl+ArrowRight on right-joined slot 0 jumps past its own cell (+2 -> 2).
    slot(0).focus();
    press(slot(0), 'ArrowRight', { ctrlKey: true });
    expect(last().layouts[0]!.buttons[1]?.label).toBe('A');
    expect(focused()).toBe(slot(1));

    // Ctrl+ArrowDown on below-joined slot 3 jumps to 3 + 6 = 9.
    slot(3).focus();
    press(slot(3), 'ArrowDown', { ctrlKey: true });
    expect(last().layouts[0]!.buttons[6]?.label).toBe('B');
    expect(focused()).toBe(slot(6));

    // Clearing slot 6 reveals hidden partner b7 at slot 9.
    slot(6).click();
    recorded[0]!.options!.clear!();
    expect(last().layouts[0]!.buttons[6]).toBeNull();
    expect(slot(9).hidden).toBe(false);
    expect(slot(9).textContent).toContain('b7');
  });

  it('writes key buttons with join in exact PC field order so refill does not redraw', () => {
    start();
    slot(0).click();
    recorded[0]!.save({
      label: '手',
      hold: true,
      modifiers: [],
      key: 'Space',
      join: 'right',
      image: 'b9',
    });
    const saved = last().layouts[0]!.buttons[0]!;
    expect(Object.keys(saved)).toEqual(['label', 'image', 'join', 'modifiers', 'key', 'hold']);
    const drawn = [...slot(0).childNodes];
    settings.show(structuredClone(last()), 'windows');
    drawn.forEach((node, i) => expect(slot(0).childNodes[i]).toBe(node));
  });
});

describe('layout background', () => {
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
  const field = () => $('deck-background').querySelector<HTMLElement>('.image-field')!;
  const remove = () =>
    [...field().querySelectorAll('button')].find((b) => b.textContent === '外す')!;
  let adds: ((id: string | null) => void)[];

  beforeEach(() => {
    standInForDrawing();
    adds = [];
    vi.mocked(api.addImage)
      .mockReset()
      .mockImplementation(
        () =>
          new Promise((resolve, reject) => adds.push((id) => (id ? resolve(id) : reject(null)))),
      );
    start();
  });

  it('orders background between name and dial and removes it cleanly', () => {
    const withBg = withBackground(layout('お絵かき'), 'bg1');
    expect(Object.keys(withBg)).toEqual(['name', 'background', 'dial', 'buttons']);
    expect(Object.keys(withBackground(withBg))).toEqual(['name', 'dial', 'buttons']);
  });

  it('chooses and removes the background of the active layout only', async () => {
    chooseFile(field());
    await vi.waitFor(() => expect(adds).toHaveLength(1));
    adds[0]!('bg1');
    await settle();
    expect(last().layouts[0]!.background).toBe('bg1');
    expect(last().layouts[1]!.background).toBeUndefined();
    expect(Object.keys(last().layouts[0]!)).toEqual(['name', 'background', 'dial', 'buttons']);

    remove().click();
    expect(last().layouts[0]).not.toHaveProperty('background');
  });

  it('discards an in-flight background upload when switching layouts or resetting', async () => {
    chooseFile(field());
    await vi.waitFor(() => expect(adds).toHaveLength(1));
    tabs()[1]!.click();
    const before = sent.length;
    adds[0]!('stale');
    await settle();
    expect(sent).toHaveLength(before);
    expect(field().hasAttribute('data-busy')).toBe(false);

    chooseFile(field());
    await vi.waitFor(() => expect(adds).toHaveLength(2));
    $('deck-reset').click();
    $<HTMLDialogElement>('confirm-layout').close('reset');
    await answer();
    adds[1]!('after-reset');
    await settle();
    expect(sent).toHaveLength(before);
  });

  it('mentions background in the layout reset confirmation dialog', () => {
    expect($('confirm-layout').textContent).toContain(
      '名前、背景、ボタン、ダイヤルが最初の状態になり、変更した内容は失われます。',
    );
  });
});

describe('a button of an app', () => {
  const app: DeckButton = {
    label: 'メモ帳',
    image: '40',
    join: 'right',
    app: { name: 'メモ帳', id: 'Microsoft.WindowsNotepad_8wekyb3d8bbwe!App', icon: true },
  };

  function withApp() {
    const deck = deckOf();
    deck.layouts[0]!.buttons[0] = app;
    deck.layouts[0]!.buttons[1] = null;
    settings.show(deck, 'windows');
    return deck;
  }

  /** A slot with an app and no image, or one that cannot be seen. */
  const inWords = (at: number) => {
    expect(slot(at).querySelector('img')).toBeNull();
    expect(slot(at).querySelector('.name')!.textContent).toBe('メモ帳');
    expect(slot(at).querySelector('small')!.textContent).toBe('アプリを開く');
  };

  it('shows its image only, large, and tells its name when pointed at', () => {
    withApp();
    expect(slot(0).children).toHaveLength(1);
    expect(slot(0).firstElementChild!.matches('img.face')).toBe(true);
    expect(slot(0).textContent).toBe('');
    expect(slot(0).title).toBe('メモ帳');
    expect(slot(0).getAttribute('aria-label')).toBe('ボタン1：メモ帳、アプリを開く');
  });

  it('shows its name and what it does where it has no image', () => {
    const deck = deckOf();
    deck.layouts[0]!.buttons[0] = { label: 'メモ帳', app: { name: 'メモ帳', id: 'x' } };
    settings.show(deck, 'windows');
    inWords(0);
    expect(slot(0).title).toBe('メモ帳');
  });

  it('shows them too where the image cannot be read or drawn', async () => {
    vi.mocked(api.getImage).mockRejectedValueOnce(undefined);
    const deck = deckOf();
    deck.layouts[0]!.buttons[0] = { ...app, image: 'unread', join: undefined };
    settings.show(deck, 'windows');
    await vi.waitFor(() => inWords(0));
    withApp();
    await vi.waitFor(() => expect(slot(0).querySelector('img')!.hidden).toBe(false));
    slot(0).querySelector('img')!.dispatchEvent(new Event('error'));
    inWords(0);
  });

  it('is the only kind with a title, and leaves none behind', () => {
    const deck = deckOf();
    deck.layouts[0]!.buttons[3] = { label: 'あ', text: 'あ' };
    for (const next of [button('z', 'KeyZ'), { label: 'あ', text: 'あ' }, null]) {
      withApp();
      const changed = structuredClone(deck);
      changed.layouts[0]!.buttons[0] = next;
      settings.show(changed, 'windows');
      for (const one of slots()) expect(one.hasAttribute('title')).toBe(false);
    }
  });

  it('is edited in the dialog, which offers an app for any button', () => {
    withApp();
    slot(0).click();
    const { initial, options } = recorded[0]!;
    expect(initial).toEqual(app);
    expect(options).toMatchObject({ takesText: true, takesApp: true, takesImage: true });
    slot(2).click();
    expect(recorded[1]!.options!.takesApp).toBe(true);
  });

  it('is kept as the dialog gives it back', () => {
    slot(2).click();
    const made = { label: 'tool', app: { name: 'tool', path: 'C:\\tool.exe' } };
    recorded[0]!.save(made);
    expect(last().layouts[0]!.buttons[2]).toEqual(made);
    expect(slot(2).getAttribute('aria-label')).toBe('ボタン3：tool、アプリを開く');
  });

  it('is swapped, joined and emptied as any other', () => {
    const deck = withApp();
    slot(0).focus();
    press(slot(0), 'ArrowDown', { ctrlKey: true });
    expect(last().layouts[0]!.buttons[3]).toEqual(app);
    expect(slot(3).style.gridArea).toBe('2 / 1 / 3 / 3');
    expect(slot(4).hidden).toBe(true);
    settings.show(deck, 'windows');
    slot(0).click();
    recorded.at(-1)!.options!.clear!();
    expect(labels()[0]).toBeNull();
    expect(slot(1).hidden).toBe(false);
  });

  it('is not what the dial asks for', () => {
    $('deck-dial-button').click();
    $('deck-roles').querySelector<HTMLButtonElement>('li:nth-child(2) .turns button')!.click();
    expect(recorded[0]!.options).not.toHaveProperty('takesApp');
  });
});

describe('layout switch button and dial center', () => {
  it('offers other layouts and next in the button editor, saves and updates when renamed', () => {
    slot(2).click();
    const { options } = recorded[0]!;
    expect(options!.layoutTargets).toEqual([
      { value: 'next', name: '次の配置（順番に切り替え）' },
      { value: 1, name: '動画編集' },
      { value: 2, name: '普段使い' },
    ]);

    const switcher = { label: '動画へ', layout: 1 };
    recorded[0]!.save(switcher);
    expect(last().layouts[0]!.buttons[2]).toEqual(switcher);
    expect(slot(2).textContent).toContain('配置切替：動画編集');
    expect(slot(2).getAttribute('aria-label')).toBe('ボタン3：動画へ、動画編集に切り替え');

    // Renaming the target layout updates the displayed target name on the button.
    const renamed = structuredClone(last());
    renamed.layouts[1]!.name = 'カット編集';
    settings.show(renamed, 'windows');
    expect(slot(2).textContent).toContain('配置切替：カット編集');
    expect(slot(2).getAttribute('aria-label')).toBe('ボタン3：動画へ、カット編集に切り替え');

    // Next target label and aria-label.
    slot(0).click();
    recorded[1]!.save({ label: '次へ', layout: 'next' });
    expect(slot(0).textContent).toContain('配置切替：次の配置');
    expect(slot(0).getAttribute('aria-label')).toBe('ボタン1：次へ、次の配置に切り替え');
  });

  it('does not offer layoutTargets when recording dial keys', () => {
    $('deck-dial-button').click();
    $('deck-roles').querySelector<HTMLButtonElement>('li:nth-child(2) .turns button')!.click();
    expect(recorded[0]!.options).not.toHaveProperty('layoutTargets');
  });

  it('configures dial center action, note visibility, and dial summary', () => {
    const select = $<HTMLSelectElement>('deck-dial-center-action');
    const note = $('deck-dial-center-note');
    expect([...select.options].map((o) => [o.value, o.text])).toEqual([
      ['', 'ダイヤルの役割を切り替え'],
      ['next', '次の配置（順番に切り替え）'],
      ['1', '「動画編集」に切り替え'],
      ['2', '「普段使い」に切り替え'],
    ]);
    expect(select.value).toBe('');
    expect(note.hidden).toBe(true);
    expect($('deck-dial-button').textContent).not.toContain('中央：');

    select.value = 'next';
    select.dispatchEvent(new Event('change'));
    expect(last().layouts[0]!.dialCenter).toBe('next');
    expect(note.hidden).toBe(false);
    expect($('deck-dial-button').textContent).toContain('中央：次の配置に切り替え');

    select.value = '2';
    select.dispatchEvent(new Event('change'));
    expect(last().layouts[0]!.dialCenter).toBe(2);
    expect($('deck-dial-button').textContent).toContain('中央：普段使いに切り替え');

    // Single-role layout hides the note about role 1 staying active.
    const singleRole = structuredClone(last());
    singleRole.layouts[0]!.dial = [{ label: 'ズーム', type: 'zoom' }];
    settings.show(singleRole, 'windows');
    expect(note.hidden).toBe(true);

    // Changing back to role cycling omits dialCenter.
    select.value = '';
    select.dispatchEvent(new Event('change'));
    expect(last().layouts[0]).not.toHaveProperty('dialCenter');
    expect($('deck-dial-button').textContent).not.toContain('中央：');
  });

  it('preserves dialCenter when changing background', () => {
    const base: DeckLayout = { ...layout('お絵かき'), dialCenter: 2 };
    const withBg = withBackground(base, 'bg1');
    expect(withBg.dialCenter).toBe(2);
    expect(withBg.background).toBe('bg1');
    expect(Object.keys(withBg)).toEqual(['name', 'background', 'dial', 'dialCenter', 'buttons']);
  });
});
