// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as api from './api';
import { chooseFile, loadPage, standInForDrawing } from './dom';
import { createImageField, shrink, thumbnail } from './image';

vi.mock('./api', () => ({ addImage: vi.fn(), getImage: vi.fn() }));

const UNUSABLE = 'この画像は使えません。PNGかJPEGの画像を選んでください。';
const TOO_LARGE = '画像が大きすぎます。30MBまでの画像を選んでください。';
const UNSAVED = '画像を保存できませんでした。';
const MB_30 = 30 * 1024 * 1024;

const file = (name = 'a.png', type = 'image/png', content = 'x') =>
  new File([content], name, { type });
const svg = (attributes: string) =>
  file('a.svg', 'image/svg+xml', `<svg xmlns="http://www.w3.org/2000/svg" ${attributes}/>`);

/** A promise the test settles when it likes. */
function later<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, failed) => {
    resolve = done;
    reject = failed;
  });
  return { promise, resolve, reject };
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

let drawing: ReturnType<typeof standInForDrawing>;
let adds: ReturnType<typeof later<string>>[];

beforeEach(() => {
  loadPage();
  drawing = standInForDrawing();
  adds = [];
  vi.mocked(api.addImage).mockReset().mockImplementation(() => {
    const add = later<string>();
    adds.push(add);
    return add.promise;
  });
  vi.mocked(api.getImage).mockReset();
});
afterEach(() => vi.restoreAllMocks());

/** The size of the canvas that was encoded. */
const made = () => {
  const canvas = drawing.toBlob.mock.contexts.at(-1) as HTMLCanvasElement;
  return [canvas.width, canvas.height];
};

describe('shrinking', () => {
  const sized = (width: number, height: number) => {
    drawing.width.mockReturnValue(width);
    drawing.height.mockReturnValue(height);
  };

  it('fits a large image into 256 by 256, keeping its shape', async () => {
    sized(4000, 3000);
    const small = await shrink(file());
    expect(made()).toEqual([256, 192]);
    expect(drawing.draw).toHaveBeenLastCalledWith(expect.anything(), 0, 0, 256, 192);
    expect(small.type).toBe('image/webp');
    sized(3000, 4000);
    await shrink(file());
    expect(made()).toEqual([192, 256]);
  });

  it('leaves a small one its size', async () => {
    sized(100, 50);
    await shrink(file());
    expect(made()).toEqual([100, 50]);
  });

  it('keeps a line at least one pixel wide', async () => {
    sized(10000, 2);
    await shrink(file());
    expect(made()).toEqual([256, 1]);
  });

  it('brings a small SVG up to 256, with a size or only a viewBox', async () => {
    sized(24, 12);
    for (const attributes of ['width="24" height="12"', 'width="6mm" height="3mm"', 'viewBox="0 0 2 1"']) {
      await shrink(svg(attributes));
      expect(made(), attributes).toEqual([256, 128]);
    }
  });

  it('refuses an SVG that says nothing about its size, which would come out empty', async () => {
    // What Chromium makes up for one.
    sized(300, 150);
    for (const attributes of ['', 'width="24"', 'height="24"', 'width="100%" height="100%"']) {
      await expect(shrink(svg(attributes)), attributes).rejects.toThrow(UNUSABLE);
    }
    expect(drawing.toBlob).not.toHaveBeenCalled();
  });

  it('counts a viewBox as a size only if it is four numbers with a width and a height', async () => {
    sized(300, 150);
    for (const box of ['', '0 0 10', '0 0 10 10 10', '0 0 0 10', '0 0 10 0', '0 0 -10 10', 'a b 10 10', '0 0 10px 10px']) {
      await expect(shrink(svg(`viewBox="${box}"`)), box).rejects.toThrow(UNUSABLE);
    }
    for (const box of ['0,0,2,1', ' -1, -1 2e1 .5 ']) {
      await expect(shrink(svg(`viewBox="${box}"`)), box).resolves.toBeDefined();
    }
    // Width and height are a size of their own.
    await expect(shrink(svg('viewBox="0 0" width="2" height="1"'))).resolves.toBeDefined();
  });

  it('refuses more than 30MB without opening it', async () => {
    const large = file();
    Object.defineProperty(large, 'size', { value: MB_30 + 1 });
    await expect(shrink(large)).rejects.toThrow(TOO_LARGE);
    expect(drawing.decode).not.toHaveBeenCalled();
    const most = file();
    Object.defineProperty(most, 'size', { value: MB_30 });
    await shrink(most);
    expect(drawing.decode).toHaveBeenCalled();
  });

  it('refuses what cannot be opened, has no size, or cannot be encoded', async () => {
    drawing.decode.mockRejectedValueOnce(new Error('EncodingError'));
    await expect(shrink(file())).rejects.toThrow(UNUSABLE);
    sized(0, 0);
    await expect(shrink(file())).rejects.toThrow(UNUSABLE);
    sized(10, 10);
    drawing.toBlob.mockImplementationOnce((done) => done(null));
    await expect(shrink(file())).rejects.toThrow(UNUSABLE);
  });
});

describe('a thumbnail', () => {
  const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47]);

  it('asks the PC once for each number, and shows nothing until it has it', async () => {
    const answer = later<ArrayBuffer>();
    vi.mocked(api.getImage).mockReturnValue(answer.promise);
    const [one, two] = [thumbnail('a1'), thumbnail('a1')] as HTMLImageElement[];
    expect(one.hidden).toBe(true);
    answer.resolve(png.slice().buffer);
    await vi.waitFor(() => expect(two.hidden).toBe(false));
    expect(one.src).toBe('data:image/png;base64,iVBORw==');
    expect(two.src).toBe(one.src);
    const third = thumbnail('a1') as HTMLImageElement;
    await vi.waitFor(() => expect(third.src).toBe(one.src));
    expect(api.getImage).toHaveBeenCalledTimes(1);
    expect(api.getImage).toHaveBeenCalledWith('a1');
  });

  it('asks again at the next drawing for one the PC could not give', async () => {
    vi.mocked(api.getImage).mockRejectedValueOnce(null).mockResolvedValue(png.slice().buffer);
    thumbnail('a6');
    await settle();
    // Not by itself.
    expect(api.getImage).toHaveBeenCalledTimes(1);
    const again = thumbnail('a6') as HTMLImageElement;
    await vi.waitFor(() => expect(again.hidden).toBe(false));
    expect(api.getImage).toHaveBeenCalledTimes(2);
  });

  it('takes a list of numbers, as comes without the custom protocol', async () => {
    vi.mocked(api.getImage).mockResolvedValue([...'RIFF'].map((c) => c.charCodeAt(0)));
    const image = thumbnail('a2') as HTMLImageElement;
    await vi.waitFor(() => expect(image.src).toBe('data:image/webp;base64,UklGRg=='));
  });

  it('shows nothing for one that cannot be read or drawn', async () => {
    vi.mocked(api.getImage).mockRejectedValue(null);
    const lost = thumbnail('a3') as HTMLImageElement;
    await settle();
    expect(lost.hidden).toBe(true);
    expect(lost.getAttribute('src')).toBeNull();
    vi.mocked(api.getImage).mockResolvedValue(png.slice().buffer);
    const broken = thumbnail('a4') as HTMLImageElement;
    await vi.waitFor(() => expect(broken.hidden).toBe(false));
    broken.dispatchEvent(new Event('error'));
    expect(broken.hidden).toBe(true);
  });

  it('is not dragged by itself, and is read as nothing', () => {
    vi.mocked(api.getImage).mockRejectedValue(null);
    const image = thumbnail('a5') as HTMLImageElement;
    expect(image.draggable).toBe(false);
    expect(image.alt).toBe('');
  });
});

describe('the field', () => {
  let changed: (string | undefined)[];
  let saving: boolean[];
  let field: ReturnType<typeof createImageField>;

  beforeEach(() => {
    changed = [];
    saving = [];
    vi.mocked(api.getImage).mockRejectedValue(null);
    field = createImageField({
      change: (image) => changed.push(image),
      saving: (on) => saving.push(on),
    });
    document.body.append(field.element);
    field.show(undefined);
  });

  const button = (name: string) =>
    [...field.element.querySelectorAll('button')].find((b) => b.textContent === name)!;
  const input = () => field.element.querySelector<HTMLInputElement>('input[type="file"]')!;
  const error = () => field.element.querySelector('[role="status"]')!.textContent;
  const busy = () => field.element.hasAttribute('data-busy');

  it('opens the chooser from a button that submits no form', () => {
    const opened = vi.spyOn(input(), 'click').mockImplementation(() => {});
    expect(button('画像を選ぶ').type).toBe('button');
    expect(button('外す').type).toBe('button');
    expect(input().accept).toBe('image/*');
    expect(input().hidden).toBe(true);
    button('画像を選ぶ').click();
    expect(opened).toHaveBeenCalledTimes(1);
  });

  it('offers to take off only an image that is there', () => {
    expect(button('外す').hidden).toBe(true);
    expect(field.element.querySelector('img')).toBeNull();
    field.show('b1');
    expect(button('外す').hidden).toBe(false);
    expect(field.element.querySelector('img')!.alt).toBe('画像の見本');
    const drawn = field.element.querySelector('img');
    // A state comes twice a second.
    field.show('b1');
    expect(field.element.querySelector('img')).toBe(drawn);
    field.show(undefined);
    expect(button('外す').hidden).toBe(true);
    expect(field.element.querySelector('img')).toBeNull();
  });

  it('shows the icon of an image where one cannot be read or drawn', async () => {
    const icon = () => field.element.querySelector('.image-preview use')?.getAttribute('href');
    field.show('g1');
    await settle();
    expect(icon()).toBe('#i-image');
    expect(field.element.querySelector('img')).toBeNull();
    expect(button('外す').hidden).toBe(false);
    vi.mocked(api.getImage).mockResolvedValue(new ArrayBuffer(4));
    field.show('g2');
    const drawn = field.element.querySelector('img')!;
    await vi.waitFor(() => expect(drawn.hidden).toBe(false));
    drawn.dispatchEvent(new Event('error'));
    expect(icon()).toBe('#i-image');
    expect(field.element.querySelector('img')).toBeNull();
  });

  it('asks again for a lost preview only when it is drawn anew', async () => {
    field.show('g3');
    await settle();
    // A state comes twice a second.
    field.show('g3');
    field.show('g3');
    expect(api.getImage).toHaveBeenCalledTimes(1);
    vi.mocked(api.getImage).mockResolvedValue(new ArrayBuffer(4));
    // As when its dialog is opened again.
    field.reset();
    field.show('g3');
    await vi.waitFor(() => expect(field.element.querySelector('img')?.hidden).toBe(false));
    expect(api.getImage).toHaveBeenCalledTimes(2);
    // One that is there is left as it is.
    const drawn = field.element.querySelector('img');
    field.reset();
    field.show('g3');
    expect(field.element.querySelector('img')).toBe(drawn);
  });

  it('keeps the small image in the PC and gives its number', async () => {
    chooseFile(field.element);
    expect(field.saving()).toBe(true);
    await vi.waitFor(() => expect(adds).toHaveLength(1));
    const sent = vi.mocked(api.addImage).mock.calls[0]![0];
    expect(sent).toBeInstanceOf(Uint8Array);
    expect(new TextDecoder().decode(sent)).toBe('small');
    expect(changed).toEqual([]);
    adds[0]!.resolve('c1');
    await settle();
    expect(changed).toEqual(['c1']);
    expect(saving).toEqual([true, false]);
    expect(field.saving()).toBe(false);
  });

  it('empties the input, so that the same file can be chosen again', async () => {
    const emptied = vi.spyOn(input(), 'value', 'set');
    chooseFile(field.element);
    expect(emptied).toHaveBeenLastCalledWith('');
    await vi.waitFor(() => expect(adds).toHaveLength(1));
  });

  it('says what went wrong, and changes nothing', async () => {
    chooseFile(field.element);
    await vi.waitFor(() => expect(adds).toHaveLength(1));
    adds[0]!.reject(null);
    await settle();
    expect(error()).toBe(UNSAVED);
    expect(field.saving()).toBe(false);
    drawing.decode.mockRejectedValueOnce(new Error('no'));
    chooseFile(field.element);
    // The last message is not of this file.
    expect(error()).toBe('');
    await settle();
    expect(error()).toBe(UNUSABLE);
    const large = file();
    Object.defineProperty(large, 'size', { value: MB_30 + 1 });
    chooseFile(field.element, large);
    await settle();
    expect(error()).toBe(TOO_LARGE);
    expect(changed).toEqual([]);
    field.reset();
    expect(error()).toBe('');
  });

  it('takes the later of two, whichever is done first', async () => {
    for (const first of [0, 1]) {
      adds = [];
      changed = [];
      chooseFile(field.element);
      await vi.waitFor(() => expect(adds).toHaveLength(1));
      chooseFile(field.element);
      await vi.waitFor(() => expect(adds).toHaveLength(2));
      adds[first]!.resolve(`d${first}`);
      await settle();
      adds[1 - first]!.resolve(`d${1 - first}`);
      await settle();
      expect(changed, String(first)).toEqual(['d1']);
      expect(field.saving()).toBe(false);
    }
  });

  it('does not show what went wrong with the earlier one', async () => {
    chooseFile(field.element);
    await vi.waitFor(() => expect(adds).toHaveLength(1));
    chooseFile(field.element);
    await vi.waitFor(() => expect(adds).toHaveLength(2));
    adds[0]!.reject(null);
    await settle();
    expect(error()).toBe('');
    expect(field.saving()).toBe(true);
  });

  it('drops what is on its way when reset, or taken off', async () => {
    for (const drop of [() => field.reset(), () => button('外す').click()]) {
      adds = [];
      changed = [];
      saving = [];
      field.show('e0');
      chooseFile(field.element);
      await vi.waitFor(() => expect(adds).toHaveLength(1));
      drop();
      expect(field.saving()).toBe(false);
      expect(saving).toEqual([true, false]);
      adds[0]!.resolve('e1');
      await settle();
      expect(changed).not.toContain('e1');
      expect(error()).toBe('');
    }
    expect(changed).toEqual([undefined]);
    expect(document.activeElement).toBe(button('画像を選ぶ'));
  });

  it('takes nothing from a chooser that was open when it was reset', async () => {
    vi.spyOn(input(), 'click').mockImplementation(() => {});
    button('画像を選ぶ').click();
    field.reset();
    chooseFile(field.element);
    await settle();
    expect(adds).toHaveLength(0);
    // And the next time it does.
    button('画像を選ぶ').click();
    chooseFile(field.element);
    await vi.waitFor(() => expect(adds).toHaveLength(1));
  });

  it('is marked busy while the chooser is open and while saving', async () => {
    vi.spyOn(input(), 'click').mockImplementation(() => {});
    const parent = vi.fn();
    document.body.addEventListener('cancel', parent);
    expect(busy()).toBe(false);
    button('画像を選ぶ').click();
    expect(busy()).toBe(true);
    input().dispatchEvent(new Event('cancel', { bubbles: true }));
    expect(busy()).toBe(false);
    // Or a dialog around it would hear of its own closing.
    expect(parent).not.toHaveBeenCalled();
    button('画像を選ぶ').click();
    chooseFile(field.element);
    await vi.waitFor(() => expect(adds).toHaveLength(1));
    expect(busy()).toBe(true);
    // Opened again while saving, and given up.
    button('画像を選ぶ').click();
    input().dispatchEvent(new Event('cancel', { bubbles: true }));
    expect(busy()).toBe(true);
    adds[0]!.resolve('f1');
    await settle();
    expect(busy()).toBe(false);
    // Opened while saving, and still open when that is done.
    chooseFile(field.element);
    await vi.waitFor(() => expect(adds).toHaveLength(2));
    button('画像を選ぶ').click();
    adds[1]!.resolve('f2');
    await settle();
    expect(busy()).toBe(true);
    input().dispatchEvent(new Event('cancel', { bubbles: true }));
    expect(busy()).toBe(false);
    document.body.removeEventListener('cancel', parent);
  });

  it('names its buttons after what it is of, where that is not said around it', () => {
    const of = createImageField({ of: '役割2の', change() {} });
    const names = [...of.element.querySelectorAll('button')].map((b) => b.getAttribute('aria-label'));
    expect(names).toEqual(['役割2の画像を選ぶ', '役割2の画像を外す']);
    expect(button('画像を選ぶ').hasAttribute('aria-label')).toBe(false);
  });

  it('passes side option through to shrink', async () => {
    const bgField = createImageField({ side: 2560, change() {} });
    document.body.append(bgField.element);
    bgField.show(undefined);
    drawing.width.mockReturnValue(4000);
    drawing.height.mockReturnValue(3000);
    chooseFile(bgField.element);
    await vi.waitFor(() => expect(adds).toHaveLength(1));
    expect(made()).toEqual([2560, 1920]);
  });
});

describe('background shrinking and 4MB quality loop', () => {
  const sized = (width: number, height: number) => {
    drawing.width.mockReturnValue(width);
    drawing.height.mockReturnValue(height);
  };
  const MB_4 = 4 * 1024 * 1024;

  it('scales large photos to 2560, keeps small photos, and scales SVG up to 2560', async () => {
    sized(4000, 3000);
    await shrink(file(), 2560);
    expect(made()).toEqual([2560, 1920]);

    sized(1920, 1080);
    await shrink(file(), 2560);
    expect(made()).toEqual([1920, 1080]);

    sized(24, 12);
    await shrink(svg('viewBox="0 0 2 1"'), 2560);
    expect(made()).toEqual([2560, 1280]);
  });

  it('lowers WebP quality until output is at most 4MB', async () => {
    sized(2560, 1440);
    const qualities: number[] = [];
    drawing.toBlob.mockImplementation((done, type, quality) => {
      qualities.push(Number(quality));
      const size = Number(quality) <= 0.5 ? MB_4 : MB_4 + 1;
      const blob = new Blob(['x'], { type: type ?? 'image/webp' });
      Object.defineProperty(blob, 'size', { value: size });
      done(blob);
    });
    const out = await shrink(file(), 2560);
    expect(qualities).toEqual([0.9, 0.8, 0.7, 0.6, 0.5]);
    expect(out.size).toBe(MB_4);
  });

  it('stops retrying when the browser encodes PNG instead of WebP', async () => {
    sized(2560, 1440);
    drawing.toBlob.mockImplementation((done) => {
      const blob = new Blob(['x'], { type: 'image/png' });
      Object.defineProperty(blob, 'size', { value: MB_4 + 1 });
      done(blob);
    });
    await expect(shrink(file(), 2560)).rejects.toThrow(UNSAVED);
    expect(drawing.toBlob).toHaveBeenCalledTimes(1);
  });

  it('throws UNSAVED (not UNUSABLE) when still above 4MB at quality 0.2', async () => {
    sized(2560, 1440);
    const qualities: number[] = [];
    drawing.toBlob.mockImplementation((done, type, quality) => {
      qualities.push(Number(quality));
      const blob = new Blob(['x'], { type: type ?? 'image/webp' });
      Object.defineProperty(blob, 'size', { value: MB_4 + 10 });
      done(blob);
    });
    await expect(shrink(file(), 2560)).rejects.toThrow(UNSAVED);
    expect(qualities).toEqual([0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2]);
  });
});

