// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { watchAutoHide } from './autohide';

let touched: number;
let hidden: number;
let busy: boolean;
let watch: ReturnType<typeof watchAutoHide>;

beforeEach(() => {
  touched = 0;
  hidden = 0;
  busy = false;
  document.body.innerHTML = '<div id="list"><button></button></div>';
  watch = watchAutoHide({
    touched: () => touched++,
    hide: () => hidden++,
    keep: () => busy,
  });
});

afterEach(() => watch.stop());

const list = () => document.getElementById('list')!;
const key = (code: string, repeat = false) =>
  list().dispatchEvent(new KeyboardEvent('keydown', { code, repeat, bubbles: true }));

describe('hiding the window by itself', () => {
  it('happens when the PC asks and nothing stands in the way', () => {
    watch.ask();
    expect(hidden).toBe(1);
    expect(touched).toBe(0);
  });

  it('does not while something is showing', () => {
    busy = true;
    watch.ask();
    expect(hidden).toBe(0);
  });

  it.each([
    ['a click', () => list().dispatchEvent(new Event('pointerdown', { bubbles: true }))],
    ['a key press', () => key('Tab')],
    ['the wheel', () => list().dispatchEvent(new Event('wheel', { bubbles: true }))],
    // Scrolling does not bubble.
    ['scrolling', () => list().dispatchEvent(new Event('scroll'))],
  ])('is off for good after %s, which the PC is told once', (_, use) => {
    use();
    use();
    expect(touched).toBe(1);
    watch.ask();
    expect(hidden).toBe(0);
  });

  it('is not put off by the keys that opened the window', () => {
    for (const code of ['ControlLeft', 'AltRight', 'ShiftLeft', 'MetaLeft']) key(code);
    key('KeyO', true);
    list().dispatchEvent(new KeyboardEvent('keyup', { code: 'KeyO', bubbles: true }));
    list().dispatchEvent(new Event('pointermove', { bubbles: true }));
    expect(touched).toBe(0);
    watch.ask();
    expect(hidden).toBe(1);
  });
});
