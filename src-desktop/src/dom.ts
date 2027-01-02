/// <reference types="vite/client" />
import { vi } from 'vitest';
import page from '../index.html?raw';

// happy-dom has no `new Option()`.
globalThis.Option ??= function (text: string, value: string) {
  const option = document.createElement('option');
  option.text = text;
  option.value = value;
  return option;
} as unknown as typeof Option;

/** Puts the window's own markup, without its script, into the test DOM. */
export function loadPage(): void {
  document.body.innerHTML = page.split('<body>')[1].split('<script')[0];
}

/**
 * Stands in for the opening and drawing of an image, which happy-dom cannot do.
 * Every file opens at the size given.
 */
export function standInForDrawing(width = 512, height = 512) {
  const image = HTMLImageElement.prototype;
  const canvas = HTMLCanvasElement.prototype;
  return {
    decode: vi.spyOn(image, 'decode').mockResolvedValue(),
    width: vi.spyOn(image, 'naturalWidth', 'get').mockReturnValue(width),
    height: vi.spyOn(image, 'naturalHeight', 'get').mockReturnValue(height),
    draw: vi.fn(),
    toBlob: vi.spyOn(canvas, 'toBlob').mockImplementation(function (done, type) {
      done(new Blob(['small'], { type }));
    }),
    put: vi.fn<(data: ImageData, x: number, y: number) => void>(),
    install() {
      const context = {
        drawImage: this.draw,
        createImageData: (width: number, height: number) => ({
          width,
          height,
          data: new Uint8ClampedArray(width * height * 4),
        }),
        putImageData: this.put,
      } as unknown as CanvasRenderingContext2D;
      vi.spyOn(canvas, 'getContext').mockReturnValue(context as never);
      return this;
    },
  }.install();
}

/** Picks a file, as the chooser of the field's input does. */
export function chooseFile(field: ParentNode, file = new File(['x'], 'a.png', { type: 'image/png' })) {
  const input = field.querySelector<HTMLInputElement>('input[type="file"]')!;
  Object.defineProperty(input, 'files', { configurable: true, value: [file] });
  input.dispatchEvent(new Event('change'));
}
