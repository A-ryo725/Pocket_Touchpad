import * as api from './api';
import { icon } from './icon';

/** As large as the phone ever draws a button image, on a sharp screen. */
export const BUTTON_SIDE = 256;
/** Long side limit for background images so landscape photos stay sharp in portrait. */
export const BACKGROUND_SIDE = 2560;
const MAX_SOURCE_BYTES = 30 * 1024 * 1024;
const MAX_OUTPUT_BYTES = 4 * 1024 * 1024;
const QUALITIES = [0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2];

const UNUSABLE = 'この画像は使えません。PNGかJPEGの画像を選んでください。';
const TOO_LARGE = '画像が大きすぎます。30MBまでの画像を選んでください。';
const UNSAVED = '画像を保存できませんでした。';

/** A length that does not depend on where the drawing is put. */
const LENGTH = /^\s*(\d+\.?\d*|\.\d+)(px|pt|pc|mm|cm|in|em|ex|Q)?\s*$/i;

/**
 * An SVG that says nothing about its size is given a box of 300 by 150, and
 * what lies outside is lost, at times all of it.
 */
async function hasSize(file: File) {
  const root = new DOMParser().parseFromString(await file.text(), 'image/svg+xml').documentElement;
  const length = (name: string) => LENGTH.test(root.getAttribute(name) ?? '');
  // One that cannot be read counts as none: x, y, width and height.
  const box = (root.getAttribute('viewBox') ?? '').trim().split(/\s*,\s*|\s+/).map(Number);
  const boxed = box.length === 4 && box.every(Number.isFinite) && box[2]! > 0 && box[3]! > 0;
  return boxed || (length('width') && length('height'));
}

// Not a blob URL, which the window's security policy does not let it show.
const dataUrl = (blob: Blob) =>
  new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });

async function draw(file: File, side: number): Promise<Blob> {
  const drawing = file.type === 'image/svg+xml';
  if (drawing && !(await hasSize(file))) throw new Error();
  // An <img> also takes SVG, and turns a photo as its EXIF says.
  const image = document.createElement('img');
  image.src = await dataUrl(file);
  await image.decode();
  const { naturalWidth: width, naturalHeight: height } = image;
  if (!width || !height) throw new Error();
  const fit = side / Math.max(width, height);
  // Only a drawing made of lines gains from being made larger.
  const scale = drawing ? fit : Math.min(fit, 1);
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.round(width * scale));
  canvas.height = Math.max(1, Math.round(height * scale));
  const context = canvas.getContext('2d')!;
  context.imageSmoothingQuality = 'high';
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  return encode(canvas);
}

/** The canvas as WebP, made smaller while it is too large, or as PNG. */
export async function encode(canvas: HTMLCanvasElement): Promise<Blob> {
  let small: Blob | null = null;
  for (const quality of QUALITIES) {
    // A browser that cannot make WebP gives PNG by itself, so retrying quality does nothing.
    small = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/webp', quality));
    if (!small) throw new Error();
    if (small.size <= MAX_OUTPUT_BYTES || small.type !== 'image/webp') return small;
  }
  return small!;
}

/**
 * The image of a file within `side` by `side`, as WebP or PNG. An error carries what
 * to say on the screen.
 */
export async function shrink(file: File, side = BUTTON_SIDE): Promise<Blob> {
  if (file.size > MAX_SOURCE_BYTES) throw new Error(TOO_LARGE);
  let small: Blob;
  try {
    small = await draw(file, side);
  } catch {
    throw new Error(UNUSABLE);
  }
  if (small.size > MAX_OUTPUT_BYTES) throw new Error(UNSAVED);
  return small;
}

/** The images asked of the PC and not refused, which never change. */
const sources = new Map<string, Promise<string>>();

function source(id: string) {
  let found = sources.get(id);
  if (!found) {
    found = api.getImage(id).then((data) => {
      const bytes = new Uint8Array(data);
      const type = bytes[0] === 0x89 ? 'image/png' : 'image/webp';
      return dataUrl(new Blob([bytes], { type }));
    });
    sources.set(id, found);
    // Or one passing error would hide the image until a restart.
    found.catch(() => sources.delete(id));
  }
  return found;
}

/**
 * A small image of the PC's; where it cannot be read, nothing is seen and
 * `lost` is told.
 */
export function thumbnail(id: string, lost?: (image: HTMLElement) => void): HTMLElement {
  const image = document.createElement('img');
  image.className = 'thumb';
  image.alt = '';
  // Or a drag of what it lies on would become one of the image.
  image.draggable = false;
  image.hidden = true;
  const fail = () => {
    image.hidden = true;
    lost?.(image);
  };
  image.addEventListener('error', fail);
  source(id).then(
    (url) => {
      image.src = url;
      image.hidden = false;
    },
    fail,
  );
  return image;
}

interface ImageFieldOptions {
  /** What the image is of, for the buttons' names, where nothing around says it. */
  of?: string;
  /** Maximum side length passed to shrink(); defaults to BUTTON_SIDE. */
  side?: number;
  /** Another image has been chosen and kept, or none. */
  change(image: string | undefined): void;
  /** `saving()` has turned. */
  saving?(on: boolean): void;
}

/** The image of a button or background, and the choosing of another. */
export function createImageField(options: ImageFieldOptions) {
  const element = document.createElement('div');
  element.className = 'image-field';
  const preview = document.createElement('span');
  preview.className = 'image-preview';
  const button = (text: string, name: string) => {
    const made = document.createElement('button');
    made.type = 'button';
    made.textContent = text;
    if (options.of) made.setAttribute('aria-label', `${options.of}${name}`);
    return made;
  };
  const choose = button('画像を選ぶ', '画像を選ぶ');
  const remove = button('外す', '画像を外す');
  const error = document.createElement('p');
  error.className = 'image-error';
  error.setAttribute('role', 'status');
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = 'image/*';
  input.hidden = true;
  element.append(preview, choose, remove, error, input);

  /** The image shown; `null` before the first. */
  let shown: string | undefined | null = null;
  /** The image shown could not be read. */
  let missing = false;
  /** Counts the files taken and dropped, so that only the last one counts. */
  let latest = 0;
  let saving = false;
  let choosing = false;
  /** The open chooser is for what the field no longer stands for. */
  let stale = false;

  /** Marked for as long as the window must not close by itself. */
  const mark = () => element.toggleAttribute('data-busy', saving || choosing);

  function setSaving(on: boolean) {
    if (on === saving) return;
    saving = on;
    mark();
    options.saving?.(on);
  }

  /** Drops the file on its way. */
  function reset() {
    latest++;
    stale = choosing;
    // The next showing is a new drawing, which asks the PC again.
    if (missing) shown = null;
    error.textContent = '';
    setSaving(false);
  }

  async function keep(file: File) {
    const mine = ++latest;
    error.textContent = '';
    setSaving(true);
    let image: string | undefined;
    let failure = '';
    try {
      const small = await shrink(file, options.side);
      // Not worth keeping in the PC if it is no longer wanted.
      if (mine !== latest) return;
      const bytes = new Uint8Array(await small.arrayBuffer());
      image = await api.addImage(bytes).catch(() => {
        throw new Error(UNSAVED);
      });
    } catch (thrown) {
      failure = (thrown as Error).message;
    }
    if (mine !== latest) return;
    setSaving(false);
    error.textContent = failure;
    if (image) options.change(image);
  }

  choose.addEventListener('click', () => {
    choosing = true;
    stale = false;
    mark();
    input.click();
  });
  input.addEventListener('cancel', (event) => {
    // It would reach a dialog around, as if that were being cancelled.
    event.stopPropagation();
    choosing = false;
    mark();
  });
  input.addEventListener('change', () => {
    const file = input.files?.[0];
    // Or choosing the same file again would not be a change.
    input.value = '';
    const wanted = file && !stale;
    choosing = stale = false;
    if (wanted) void keep(file);
    mark();
  });
  remove.addEventListener('click', () => {
    reset();
    options.change(undefined);
    choose.focus();
  });

  return {
    element,
    /** Shows the image; a file on its way is still awaited. */
    show(image: string | undefined) {
      remove.hidden = !image;
      if (image === shown) return;
      shown = image;
      missing = false;
      if (!image) return preview.replaceChildren(icon('image'));
      const drawn = thumbnail(image, (failed) => {
        // Told late, it may be of an image no longer shown.
        if (!preview.contains(failed)) return;
        missing = true;
        failed.replaceWith(icon('image'));
      }) as HTMLImageElement;
      drawn.alt = '画像の見本';
      preview.replaceChildren(drawn);
    },
    /** As the field comes to stand for something else. */
    reset,
    saving: () => saving,
  };
}
