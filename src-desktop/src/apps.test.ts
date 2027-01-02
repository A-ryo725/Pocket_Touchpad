// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as api from './api';
import type { App } from './api';
import { appIcon, createAppPicker } from './apps';
import { loadPage, standInForDrawing } from './dom';

vi.mock('./api', () => ({ listApps: vi.fn(), appIcon: vi.fn(), chooseApp: vi.fn() }));

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const settle = () => new Promise((resolve) => setTimeout(resolve, 10));

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

/** As the PC answers `app_icon`: the size, then straight RGBA. */
function reply(width: number, height: number, fill = 9): ArrayBuffer {
  const bytes = new Uint8Array(8 + width * height * 4).fill(fill);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, width, true);
  view.setUint32(4, height, true);
  return bytes.buffer;
}

const app = (name: string): App => ({ name, id: `id.${name}` });
const notepad = app('メモ帳');

const dialog = () => $<HTMLDialogElement>('app-picker');
const search = () => $<HTMLInputElement>('app-search');
const items = () => [...$('app-list').querySelectorAll('button')];
const shown = () => items().filter((item) => !item.closest('[hidden]'));
const names = () => shown().map((item) => item.textContent);
const item = (name: string) => items().find((one) => one.textContent === name)!;
const focused = () => document.activeElement;
const said = (id: string) => ($(id).closest('[hidden]') ? '' : $(id).textContent);
/** The apps asked for an icon, in order. */
const asked = () => vi.mocked(api.appIcon).mock.calls.map(([of]) => of.name);

function type(value: string) {
  search().value = value;
  search().dispatchEvent(new Event('input', { bubbles: true }));
}

function press(key: string, init: KeyboardEventInit = {}) {
  const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init });
  focused()!.dispatchEvent(event);
  return event;
}

beforeEach(() => {
  loadPage();
  standInForDrawing();
  vi.stubGlobal('IntersectionObserver', undefined);
  vi.mocked(api.listApps).mockReset().mockResolvedValue([notepad]);
  vi.mocked(api.appIcon)
    .mockReset()
    .mockImplementation(async () => reply(2, 2));
  vi.mocked(api.chooseApp).mockReset().mockResolvedValue(null);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('the icon of an app', () => {
  it('is a canvas of the size and pixels the PC answers', async () => {
    const drawn = standInForDrawing();
    vi.mocked(api.appIcon).mockResolvedValue(reply(3, 2, 7));
    const canvas = await appIcon(notepad, 48);
    expect(api.appIcon).toHaveBeenCalledWith(notepad, 48);
    expect([canvas.width, canvas.height]).toEqual([3, 2]);
    const [data] = drawn.put.mock.lastCall!;
    expect([...data.data]).toEqual(Array(24).fill(7));
  });

  it('is also taken as a list of numbers', async () => {
    vi.mocked(api.appIcon).mockResolvedValue([...new Uint8Array(reply(1, 2))]);
    const canvas = await appIcon(notepad, 32);
    expect([canvas.width, canvas.height]).toEqual([1, 2]);
  });

  it('fails where no answer has come for 10 seconds', async () => {
    vi.useFakeTimers();
    try {
      vi.mocked(api.appIcon).mockReturnValue(new Promise(() => {}));
      let failed = false;
      appIcon(notepad, 32).catch(() => (failed = true));
      await vi.advanceTimersByTimeAsync(9_999);
      expect(failed).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      expect(failed).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it('fails where the answer is broken', async () => {
    const short = new Uint8Array(reply(2, 2));
    for (const answer of [
      new ArrayBuffer(0),
      new ArrayBuffer(7),
      reply(0, 2),
      reply(2, 0),
      short.slice(0, -1).buffer,
      new Uint8Array([...short, 0]).buffer,
    ]) {
      vi.mocked(api.appIcon).mockResolvedValue(answer);
      await expect(appIcon(notepad, 32), String(answer.byteLength)).rejects.toThrow();
    }
  });
});

describe('the list of apps', () => {
  let choose: ReturnType<typeof createAppPicker>['choose'];
  /** What the last `choose()` has come to; `undefined` while it is open. */
  let result: App | null | undefined;

  function open() {
    result = undefined;
    void choose().then((chosen) => (result = chosen));
  }

  async function opened(...apps: App[]) {
    if (apps.length) vi.mocked(api.listApps).mockResolvedValue(apps);
    open();
    await settle();
  }

  beforeEach(() => {
    choose = createAppPicker().choose;
  });

  it('opens over the window, with the search field ready while it loads', () => {
    vi.mocked(api.listApps).mockReturnValue(new Promise(() => {}));
    const shows = vi.spyOn(dialog(), 'showModal');
    open();
    expect(shows).toHaveBeenCalled();
    expect($(dialog().getAttribute('aria-labelledby')!).textContent).toBe('アプリを選ぶ');
    expect(focused()).toBe(search());
    expect(search().getAttribute('aria-label')).toBe('検索');
    expect(said('app-status')).toBe('読み込み中…');
    expect(items()).toEqual([]);
  });

  it('lists the apps by name, as Japanese is sorted', async () => {
    const mixed = ['電卓', 'Zoom', 'メモ帳', 'あ', 'edge', 'アプリ', 'Blender', 'ペイント'];
    await opened(...mixed.map(app));
    expect(names()).toEqual([...mixed].sort(new Intl.Collator('ja').compare));
    expect(said('app-status')).toBe('');
    for (const one of items()) {
      expect(one.type).toBe('button');
      expect(one.parentElement!.tagName).toBe('LI');
    }
  });

  it('searches whatever the case, the width or the kind of kana', async () => {
    const all = ['Visual Studio Code', 'メモ帳', 'ﾍﾟｲﾝﾄ', 'Ｅｄｇｅ', 'でんたく'];
    await opened(...all.map(app));
    for (const [query, found] of [
      ['visual', ['Visual Studio Code']],
      ['CODE  studio', ['Visual Studio Code']],
      ['ｓｔｕｄｉｏ　ｃｏｄｅ', ['Visual Studio Code']],
      ['めも', ['メモ帳']],
      ['ﾒﾓ', ['メモ帳']],
      ['ペイント', ['ﾍﾟｲﾝﾄ']],
      ['edge', ['Ｅｄｇｅ']],
      ['デンタク', ['でんたく']],
      ['studio edge', []],
    ] as const) {
      type(query);
      expect(names(), query).toEqual(found);
    }
    type(' 　');
    expect(shown()).toHaveLength(all.length);
  });

  it('says when nothing matches', async () => {
    await opened(notepad);
    type('zzz');
    expect(said('app-status')).toBe('見つかりません');
    type('');
    expect(said('app-status')).toBe('');
  });

  it('keeps what was typed while the list was on its way', async () => {
    const list = deferred<App[]>();
    vi.mocked(api.listApps).mockReturnValue(list.promise);
    open();
    type('めも');
    expect(said('app-status')).toBe('読み込み中…');
    list.resolve([app('電卓'), notepad]);
    await settle();
    expect(names()).toEqual(['メモ帳']);
  });

  it('moves with the arrows between the search field and what it shows', async () => {
    await opened(app('a1'), app('b'), app('a2'));
    type('a');
    expect(press('ArrowDown').defaultPrevented).toBe(true);
    expect(focused()).toBe(item('a1'));
    press('ArrowDown');
    expect(focused()).toBe(item('a2'));
    // The last one stays.
    expect(press('ArrowDown').defaultPrevented).toBe(true);
    expect(focused()).toBe(item('a2'));
    press('ArrowUp');
    expect(focused()).toBe(item('a1'));
    press('ArrowUp');
    expect(focused()).toBe(search());
  });

  it('chooses with a click, or with the keyboard on an item', async () => {
    await opened(app('a'), notepad);
    item('メモ帳').click();
    await settle();
    expect(result).toEqual(notepad);
    expect(dialog().open).toBe(false);
  });

  it('takes Enter in the search field only when one app matches', async () => {
    await opened(app('a1'), app('a2'), notepad);
    for (const query of ['', 'a', 'zzz']) {
      type(query);
      expect(press('Enter').defaultPrevented, query).toBe(true);
      await settle();
      expect(result, query).toBeUndefined();
      expect(dialog().open).toBe(true);
    }
    type('a2');
    press('Enter');
    await settle();
    expect(result).toEqual(app('a2'));
  });

  it('leaves alone the keys of a conversion of Japanese input', async () => {
    await opened(notepad);
    type('めも');
    press('Enter', { isComposing: true });
    press('ArrowDown', { isComposing: true });
    await settle();
    expect(result).toBeUndefined();
    expect(focused()).toBe(search());
  });

  it('gives nothing on キャンセル or Escape', async () => {
    for (const leave of [
      () => $('app-cancel').click(),
      () => {
        dialog().dispatchEvent(new Event('cancel', { cancelable: true }));
        dialog().close();
      },
    ]) {
      await opened(notepad);
      leave();
      await settle();
      expect(result, String(leave)).toBeNull();
      expect(dialog().open).toBe(false);
    }
  });

  it('opens afresh the next time', async () => {
    await opened(notepad);
    type('zzz');
    dialog().close();
    await settle();
    vi.mocked(api.listApps).mockReturnValue(new Promise(() => {}));
    open();
    expect(search().value).toBe('');
    expect(items()).toEqual([]);
    expect(said('app-status')).toBe('読み込み中…');
  });

  it('says what it has to say outside what scrolls, where it is always seen', () => {
    const scrolling = $('app-list').parentElement!;
    for (const id of ['app-status', 'app-error']) {
      expect(scrolling.contains($(id)), id).toBe(false);
      expect(dialog().contains($(id)), id).toBe(true);
    }
  });

  it('shows the first of what is searched for, from wherever it was scrolled to', async () => {
    await opened(app('a'), app('b'));
    const scrolling = $('app-list').parentElement!;
    scrolling.scrollTop = 80;
    type('b');
    expect(scrolling.scrollTop).toBe(0);
  });

  it('says that the list could not be read', async () => {
    vi.mocked(api.listApps).mockRejectedValue(undefined);
    await opened();
    expect(said('app-error')).toBe(
      'アプリの一覧を読み込めませんでした。ファイルから選んでください。',
    );
    expect($('app-error').getAttribute('role')).toBe('status');
    expect(said('app-status')).toBe('');
    dialog().close();
    vi.mocked(api.listApps).mockResolvedValue([notepad]);
    await opened();
    expect(said('app-error')).toBe('');
  });

  it('takes an app from a file', async () => {
    const file = { name: 'tool', path: 'C:\\Tools\\tool.exe' };
    vi.mocked(api.chooseApp).mockResolvedValue(file);
    await opened(notepad);
    expect($('app-file').textContent).toBe('ファイルから選ぶ');
    $('app-file').click();
    await settle();
    expect(result).toEqual(file);
    expect(dialog().open).toBe(false);
  });

  it('stays on the list when no file is chosen, and lets nothing else be pressed', async () => {
    const box = deferred<App | null>();
    vi.mocked(api.chooseApp).mockReturnValue(box.promise);
    await opened(notepad);
    $('app-file').click();
    const buttons = () => [...dialog().querySelectorAll('button')];
    expect(buttons().every((button) => button.disabled)).toBe(true);
    search().focus();
    press('Enter');
    item('メモ帳').click();
    await settle();
    expect(result).toBeUndefined();
    expect(api.chooseApp).toHaveBeenCalledTimes(1);
    box.resolve(null);
    await settle();
    expect(result).toBeUndefined();
    expect(dialog().open).toBe(true);
    expect(buttons().every((button) => !button.disabled)).toBe(true);
    expect(focused()).toBe($('app-file'));
  });

  it('keeps the items of a list that arrives meanwhile unpressable too', async () => {
    const list = deferred<App[]>();
    vi.mocked(api.listApps).mockReturnValue(list.promise);
    vi.mocked(api.chooseApp).mockReturnValue(new Promise(() => {}));
    open();
    $('app-file').click();
    list.resolve([notepad]);
    await settle();
    expect(item('メモ帳').disabled).toBe(true);
    // The next opening can be used all the same.
    dialog().close();
    await settle();
    vi.mocked(api.listApps).mockResolvedValue([notepad]);
    await opened();
    expect(item('メモ帳').disabled).toBe(false);
    expect($<HTMLButtonElement>('app-file').disabled).toBe(false);
    expect($<HTMLButtonElement>('app-cancel').disabled).toBe(false);
  });

  it('says that a file will not do, and takes it back at the next try', async () => {
    vi.mocked(api.chooseApp).mockRejectedValueOnce(undefined);
    await opened(notepad);
    $('app-file').click();
    await settle();
    expect(said('app-error')).toBe(
      'このファイルは使えません。.exeか.lnkのファイルを選んでください。',
    );
    expect(names()).toEqual(['メモ帳']);
    expect(dialog().open).toBe(true);
    $('app-file').click();
    await settle();
    expect(said('app-error')).toBe('');
  });

  it('keeps saying that there is no list after a file is given up', async () => {
    vi.mocked(api.listApps).mockRejectedValue(undefined);
    await opened();
    $('app-file').click();
    await settle();
    expect(said('app-error')).toBe(
      'アプリの一覧を読み込めませんでした。ファイルから選んでください。',
    );
  });

  it('drops a list and a file that come after it has closed', async () => {
    const list = deferred<App[]>();
    const box = deferred<App | null>();
    vi.mocked(api.listApps).mockReturnValueOnce(list.promise);
    vi.mocked(api.chooseApp).mockReturnValueOnce(box.promise);
    open();
    $('app-file').click();
    dialog().close();
    await settle();
    expect(result).toBeNull();
    vi.mocked(api.listApps).mockReturnValue(new Promise(() => {}));
    open();
    list.resolve([app('old')]);
    box.resolve(app('old file'));
    await settle();
    expect(items()).toEqual([]);
    expect(said('app-status')).toBe('読み込み中…');
    expect(result).toBeUndefined();
    expect(dialog().open).toBe(true);
  });

  it('drops a failure of an earlier opening too', async () => {
    const list = deferred<App[]>();
    vi.mocked(api.listApps).mockReturnValueOnce(list.promise);
    open();
    dialog().close();
    await settle();
    await opened(notepad);
    list.reject();
    await settle();
    expect(said('app-error')).toBe('');
  });

  describe('its icons', () => {
    it('are asked for at 32px of the screen, one after the other, from the top', async () => {
      vi.stubGlobal('devicePixelRatio', 1.25);
      const answers: ((data: ArrayBuffer) => void)[] = [];
      vi.mocked(api.appIcon).mockImplementation(
        () => new Promise((resolve) => answers.push(resolve)),
      );
      await opened(app('b'), app('a'), app('c'));
      expect(asked()).toEqual(['a']);
      expect(vi.mocked(api.appIcon).mock.calls[0]![1]).toBe(40);
      answers[0]!(reply(2, 2));
      await settle();
      expect(asked()).toEqual(['a', 'b']);
      expect(item('a').querySelector('canvas')).not.toBeNull();
      expect(item('b').querySelector('canvas')).toBeNull();
    });

    it('show a mark where they cannot be read, and are tried again another time', async () => {
      vi.mocked(api.appIcon).mockRejectedValueOnce(undefined);
      await opened(app('a'), app('b'));
      const mark = (name: string) => item(name).querySelector('use')?.getAttribute('href');
      expect(mark('a')).toBe('#i-app');
      expect(document.getElementById('i-app')).not.toBeNull();
      expect(item('b').querySelector('canvas')).not.toBeNull();
      expect(mark('b')).toBeUndefined();
      expect(asked()).toEqual(['a', 'b']);
      dialog().close();
      await settle();
      await opened();
      // Only the one that failed is asked for again.
      expect(asked()).toEqual(['a', 'b', 'a']);
      expect(item('a').querySelector('canvas')).not.toBeNull();
      expect(item('b').querySelector('canvas')).not.toBeNull();
    });

    it('are not asked for after it has closed', async () => {
      const answer = deferred<ArrayBuffer>();
      vi.mocked(api.appIcon).mockReturnValue(answer.promise);
      await opened(app('a'), app('b'));
      dialog().close();
      answer.resolve(reply(2, 2));
      await settle();
      expect(asked()).toEqual(['a']);
    });

    it('of a new opening wait for the one still being read', async () => {
      const answer = deferred<ArrayBuffer>();
      vi.mocked(api.appIcon).mockReturnValueOnce(answer.promise);
      await opened(app('a'), app('b'));
      dialog().close();
      await settle();
      await opened(app('c'));
      expect(asked()).toEqual(['a']);
      answer.resolve(reply(2, 2));
      await settle();
      expect(asked()).toEqual(['a', 'c']);
      expect(item('c').querySelector('canvas')).not.toBeNull();
    });

    it('are read for what is searched for first', async () => {
      const answer = deferred<ArrayBuffer>();
      vi.mocked(api.appIcon).mockReturnValueOnce(answer.promise);
      await opened(app('a'), app('b'), app('c'));
      type('c');
      answer.resolve(reply(2, 2));
      await settle();
      expect(asked()).toEqual(['a', 'c']);
    });

    it('count as none after 10 seconds, and the next one is read', async () => {
      vi.useFakeTimers();
      try {
        vi.mocked(api.appIcon).mockReturnValueOnce(new Promise(() => {}));
        vi.mocked(api.listApps).mockResolvedValue([app('a'), app('b')]);
        open();
        await vi.advanceTimersByTimeAsync(9_000);
        expect(asked()).toEqual(['a']);
        await vi.advanceTimersByTimeAsync(1_000);
        expect(asked()).toEqual(['a', 'b']);
        expect(item('a').querySelector('canvas')).toBeNull();
        expect(item('b').querySelector('canvas')).not.toBeNull();
      } finally {
        vi.useRealTimers();
      }
    });

    describe('in a browser that tells what is in sight', () => {
      class Observer {
        static latest: Observer;
        watched = new Set<Element>();
        constructor(
          readonly told: (entries: { target: Element; isIntersecting: boolean }[]) => void,
        ) {
          Observer.latest = this;
        }
        observe(target: Element) {
          this.watched.add(target);
        }
        unobserve(target: Element) {
          this.watched.delete(target);
        }
        disconnect() {
          this.watched.clear();
        }
      }
      const see = (isIntersecting: boolean, ...names: string[]) =>
        Observer.latest.told(names.map((name) => ({ target: item(name), isIntersecting })));

      let answers: ((data: ArrayBuffer) => void)[];
      beforeEach(() => {
        vi.stubGlobal('IntersectionObserver', Observer);
        answers = [];
        vi.mocked(api.appIcon).mockImplementation(
          () => new Promise((resolve) => answers.push(resolve)),
        );
      });

      it('reads only those, one at a time, and drops what has left sight', async () => {
        await opened(...['a', 'b', 'c', 'd'].map(app));
        expect(Observer.latest.watched.size).toBe(4);
        expect(asked()).toEqual([]);
        see(true, 'b', 'c', 'd');
        expect(asked()).toEqual(['b']);
        see(false, 'c');
        answers[0]!(reply(2, 2));
        await settle();
        expect(asked()).toEqual(['b', 'd']);
        // Read once, it is not watched any more.
        expect(Observer.latest.watched.has(item('b'))).toBe(false);
      });
    });
  });
});
