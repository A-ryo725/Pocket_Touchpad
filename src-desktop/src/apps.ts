import * as api from './api';
import type { App } from './api';
import { icon } from './icon';

const LOADING = '読み込み中…';
const NOT_FOUND = '見つかりません';
const LIST_FAILED = 'アプリの一覧を読み込めませんでした。ファイルから選んでください。';
const UNUSABLE = 'このファイルは使えません。.exeか.lnkのファイルを選んでください。';
/** The side of an icon in the list, in CSS pixels. */
const SIDE = 32;
/** An icon not here by then counts as none: 保存 and the next icons wait for it. */
const LIMIT = 10_000;

interface Pixels {
  width: number;
  height: number;
  data: Uint8Array;
}

function ask(app: App, side: number) {
  return new Promise<ArrayBuffer | number[]>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error()), LIMIT);
    void api
      .appIcon(app, side)
      .then(resolve, reject)
      .finally(() => clearTimeout(timer));
  });
}

/** What the PC answers: width and height (u32, Little Endian), then RGBA. */
async function read(app: App, side: number): Promise<Pixels> {
  const bytes = new Uint8Array(await ask(app, side));
  if (bytes.length >= 8) {
    const view = new DataView(bytes.buffer);
    const width = view.getUint32(0, true);
    const height = view.getUint32(4, true);
    if (width && height && bytes.length === 8 + width * height * 4) {
      return { width, height, data: bytes.subarray(8) };
    }
  }
  throw new Error();
}

function draw({ width, height, data }: Pixels) {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const context = canvas.getContext('2d')!;
  const image = context.createImageData(width, height);
  image.data.set(data);
  context.putImageData(image, 0, 0);
  return canvas;
}

/** The icon of an app, within `side` by `side` pixels. */
export const appIcon = async (app: App, side: number) => draw(await read(app, side));

/** As searched: one case, one width, and katakana as hiragana. */
const fold = (text: string) =>
  text
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[ァ-ヶ]/g, (kana) => String.fromCharCode(kana.charCodeAt(0) - 0x60));

interface Item {
  app: App;
  folded: string;
  row: HTMLLIElement;
  button: HTMLButtonElement;
  picture: HTMLSpanElement;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

/** The dialog that lists the PC's apps. */
export function createAppPicker() {
  const dialog = $<HTMLDialogElement>('app-picker');
  const search = $<HTMLInputElement>('app-search');
  const list = $<HTMLUListElement>('app-list');
  const content = list.parentElement!;
  const status = $('app-status');
  const error = $('app-error');
  const file = $<HTMLButtonElement>('app-file');
  const collator = new Intl.Collator('ja');
  /** The icons asked for and not refused. */
  const icons = new Map<string, Promise<Pixels>>();

  let items: Item[] = [];
  /** Takes the choice of the open dialog. */
  let done: ((app: App | null) => void) | null = null;
  /** Counts the openings, so that what was asked for one does not reach another. */
  let opening = 0;
  let loading = false;
  let failed = false;
  /** Windows' box for a file is open. */
  let busy = false;
  /** Those whose icon is still to be read and may be seen. */
  const wanted = new Set<Item>();
  let reading = false;
  let observer: IntersectionObserver | null = null;

  const found = () => items.filter((item) => !item.row.hidden);

  /** One at a time: a burst of them would keep the PC's shell busy. */
  async function readIcons() {
    if (reading) return;
    reading = true;
    let next: Item | undefined;
    while ((next = [...wanted].find((item) => !item.row.hidden))) {
      wanted.delete(next);
      observer?.unobserve(next.button);
      const { app, picture } = next;
      const side = Math.ceil(SIDE * (window.devicePixelRatio || 1));
      const key = JSON.stringify([app.id, app.path, side]);
      let pixels = icons.get(key);
      if (!pixels) {
        pixels = read(app, side);
        icons.set(key, pixels);
        // Or one passing error would hide the icon until a restart.
        pixels.catch(() => icons.delete(key));
      }
      try {
        picture.replaceChildren(draw(await pixels));
      } catch {
        // The mark stays.
      }
    }
    reading = false;
  }

  /** Reads the icons of what comes into sight, or else of all from the top. */
  function watch() {
    if (typeof IntersectionObserver !== 'function') {
      for (const item of items) wanted.add(item);
      void readIcons();
      return;
    }
    const of = new Map<Element, Item>(items.map((item) => [item.button, item]));
    observer = new IntersectionObserver(
      (entries) => {
        for (const { target, isIntersecting } of entries) {
          if (isIntersecting) wanted.add(of.get(target)!);
          else wanted.delete(of.get(target)!);
        }
        void readIcons();
      },
      { root: content },
    );
    for (const item of items) observer.observe(item.button);
  }

  function filter() {
    const words = fold(search.value).split(/\s+/).filter(Boolean);
    for (const item of items) {
      item.row.hidden = !words.every((word) => item.folded.includes(word));
    }
    status.textContent = loading ? LOADING : failed || found().length ? '' : NOT_FOUND;
    void readIcons();
  }

  function setBusy(on: boolean) {
    busy = on;
    for (const button of dialog.querySelectorAll('button')) button.disabled = on;
  }

  function finish(app: App | null) {
    if (!done) return;
    const give = done;
    done = null;
    opening++;
    observer?.disconnect();
    observer = null;
    wanted.clear();
    if (dialog.open) dialog.close();
    give(app);
  }

  function itemOf(app: App): Item {
    const row = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    button.disabled = busy;
    const picture = document.createElement('span');
    picture.className = 'app-icon';
    picture.append(icon('app'));
    const name = document.createElement('span');
    name.textContent = app.name;
    button.append(picture, name);
    button.addEventListener('click', () => {
      if (!busy) finish(app);
    });
    row.append(button);
    return { app, folded: fold(app.name), row, button, picture };
  }

  search.addEventListener('input', () => {
    // Or the first of what is found could be above what is seen.
    content.scrollTop = 0;
    filter();
  });
  dialog.addEventListener('keydown', (event) => {
    // These keys are the input method's while it converts.
    if (event.isComposing) return;
    const buttons = found().map((item) => item.button);
    if (event.target === search) {
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        buttons[0]?.focus();
      } else if (event.key === 'Enter') {
        event.preventDefault();
        if (buttons.length === 1) buttons[0]!.click();
      }
      return;
    }
    const at = buttons.indexOf(event.target as HTMLButtonElement);
    if (at < 0 || (event.key !== 'ArrowDown' && event.key !== 'ArrowUp')) return;
    // Or the list would scroll as well.
    event.preventDefault();
    const to = event.key === 'ArrowDown' ? buttons[at + 1] : at ? buttons[at - 1] : search;
    to?.focus();
  });

  file.addEventListener('click', async () => {
    const mine = opening;
    setBusy(true);
    error.textContent = failed ? LIST_FAILED : '';
    let app: App | null = null;
    let refused = false;
    try {
      app = await api.chooseApp();
    } catch {
      refused = true;
    }
    if (mine !== opening) return;
    setBusy(false);
    if (app) return finish(app);
    if (refused) error.textContent = UNUSABLE;
    file.focus();
  });

  $('app-cancel').addEventListener('click', () => finish(null));
  // Escape. It comes late, so it may be of an opening before this one.
  dialog.addEventListener('close', () => {
    if (!dialog.open) finish(null);
  });

  return {
    /** The app the user chooses, or null. */
    choose(): Promise<App | null> {
      finish(null);
      const mine = ++opening;
      items = [];
      list.replaceChildren();
      search.value = '';
      error.textContent = '';
      loading = true;
      failed = false;
      setBusy(false);
      filter();
      dialog.showModal();
      content.scrollTop = 0;
      search.focus();
      api.listApps().then(
        (apps) => {
          if (mine !== opening) return;
          loading = false;
          items = apps.sort((a, b) => collator.compare(a.name, b.name)).map(itemOf);
          list.replaceChildren(...items.map((item) => item.row));
          filter();
          watch();
        },
        () => {
          if (mine !== opening) return;
          loading = false;
          failed = true;
          error.textContent = LIST_FAILED;
          filter();
        },
      );
      return new Promise((resolve) => (done = resolve));
    },
  };
}
