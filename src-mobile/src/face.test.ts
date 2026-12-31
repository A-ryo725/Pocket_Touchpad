import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { paint } from './face';
import { FakeElement } from './fake-element';

const [ONE, TWO] = ['1'.repeat(32), '2'.repeat(32)];

beforeEach(() => {
  vi.stubGlobal('document', { createElement: (tag: string) => new FakeElement(tag) });
});

afterEach(() => vi.unstubAllGlobals());

const element = () => new FakeElement('button');
const draw = (
  target: FakeElement,
  face: { label: string; image?: string; hideName?: boolean },
) => paint(target as unknown as HTMLElement, face);
const name = (target: FakeElement) => target.children.find((child) => child.className === 'name')!;

describe('a face without an image', () => {
  it('is the name and nothing else, as before there were images', () => {
    const target = element();
    draw(target, { label: 'コピー' });
    expect([target.textContent, target.children]).toEqual(['コピー', []]);
    expect([target.classes.size, target.attributes]).toEqual([0, {}]);
  });

  it('takes away what an image had brought', () => {
    const target = element();
    draw(target, { label: 'コピー', image: ONE, hideName: true });
    target.picture!.arrive();
    draw(target, { label: '貼り付け' });
    expect([target.textContent, target.children]).toEqual(['貼り付け', []]);
    expect([target.classes.size, target.attributes]).toEqual([0, {}]);
  });
});

describe('a face with an image', () => {
  it('asks for it so that it is neither dragged nor read out, nor fetched before it shows', () => {
    const target = element();
    draw(target, { label: 'コピー', image: ONE });
    const picture = target.picture!;
    expect(picture.src).toBe(`/images/${ONE}`);
    expect([picture.alt, picture.draggable, picture.decoding, picture.loading]).toEqual([
      '',
      false,
      'async',
      'lazy',
    ]);
    expect(picture.className).toBe('image');
  });

  it('keeps the name up until the image has arrived', () => {
    const target = element();
    draw(target, { label: 'コピー', image: ONE });
    expect([name(target).textContent, target.classes.has('pictured')]).toEqual(['コピー', false]);
    target.picture!.arrive();
    expect(target.classes.has('pictured')).toBe(true);
    expect([name(target).textContent, target.classes.has('alone')]).toEqual(['コピー', false]);
    // The name in the page names the button.
    expect(target.attributes).toEqual({});
  });

  it('is told apart by its name where the image is to be alone', () => {
    const target = element();
    draw(target, { label: 'コピー', image: ONE, hideName: true });
    expect(target.attributes['aria-label']).toBe('コピー');
    target.picture!.arrive();
    expect([...target.classes]).toEqual(['alone', 'pictured']);
    expect(target.attributes['aria-label']).toBe('コピー');
  });

  it('is the name alone where the image cannot be had', () => {
    const target = element();
    draw(target, { label: 'コピー', image: ONE, hideName: true });
    target.picture!.dispatchEvent(new Event('error'));
    expect([target.picture, target.textContent]).toEqual([undefined, 'コピー']);
    expect(target.classes.has('pictured')).toBe(false);
  });

  it('does not show an image that arrives after another face has taken its place', () => {
    const target = element();
    draw(target, { label: 'ズーム', image: ONE });
    const late = target.picture!;
    draw(target, { label: '音量', image: TWO });
    late.arrive();
    expect(target.classes.has('pictured')).toBe(false);
    draw(target, { label: '音量' });
    target.picture?.arrive();
    late.dispatchEvent(new Event('load'));
    expect([target.classes.has('pictured'), target.textContent]).toEqual([false, '音量']);
  });

  it('has an image that was there before back at once', () => {
    const target = element();
    draw(target, { label: 'ズーム', image: ONE });
    const first = target.picture!;
    first.arrive();
    draw(target, { label: '音量', image: TWO });
    expect(target.classes.has('pictured')).toBe(false);
    draw(target, { label: 'ズーム', image: ONE });
    expect([target.picture, target.classes.has('pictured')]).toEqual([first, true]);
  });

  it('asks again for one that could not be had, the next time it is drawn', () => {
    const target = element();
    draw(target, { label: 'ズーム', image: ONE });
    const failed = target.picture!;
    failed.dispatchEvent(new Event('error'));
    draw(target, { label: 'ズーム', image: ONE });
    expect(target.picture).toBeDefined();
    expect(target.picture).not.toBe(failed);
  });
});
