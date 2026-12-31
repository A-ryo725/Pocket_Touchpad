import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { backgroundOf, createBackground } from './background';
import { FakeElement } from './fake-element';
import type { ClientConfig } from './protocol';

const [ONE, TWO, THREE] = ['1'.repeat(32), '2'.repeat(32), '3'.repeat(32)];

const config = (patch: Partial<ClientConfig> = {}) =>
  ({
    mode: 'touchpad',
    layout: 0,
    layouts: [
      { dial: [{ label: 'ズーム' }], buttons: [] },
      { background: TWO, dial: [{ label: '音量' }], buttons: [] },
      { background: THREE, dial: [{ label: '移動' }], buttons: [] },
    ],
    ...patch,
  }) as ClientConfig;

let container: FakeElement;
let background: ReturnType<typeof createBackground>;

beforeEach(() => {
  vi.stubGlobal('document', {
    createElement: (tag: string) => new FakeElement(tag),
  });
  container = new FakeElement('div');
  background = createBackground(container as unknown as HTMLElement);
});

afterEach(() => vi.unstubAllGlobals());

describe('backgroundOf', () => {
  it('picks the active layout background in deck mode and config.background otherwise', () => {
    expect(backgroundOf(config({ background: ONE }))).toBe(ONE);
    expect(backgroundOf(config({ mode: 'pen', background: ONE }))).toBe(ONE);
    expect(backgroundOf(config({ mode: 'monitor' }))).toBeUndefined();
    expect(backgroundOf(config({ mode: 'deck', background: ONE, layout: 0 }))).toBeUndefined();
    expect(backgroundOf(config({ mode: 'deck', background: ONE, layout: 1 }))).toBe(TWO);
  });
});

describe('createBackground', () => {
  it('stays black when there is no background, until load, and on error', () => {
    background.apply(config());
    expect([container.children, container.classes.has('shown')]).toEqual([[], false]);

    background.apply(config({ background: ONE }));
    const picture = container.picture!;
    expect(picture.src).toBe(`/images/${ONE}`);
    expect([picture.alt, picture.draggable, picture.decoding]).toEqual(['', false, 'async']);
    expect(container.classes.has('shown')).toBe(false);

    picture.arrive();
    expect(container.classes.has('shown')).toBe(true);

    background.apply(config({ background: TWO }));
    expect(container.classes.has('shown')).toBe(false);
    container.picture!.dispatchEvent(new Event('error'));
    expect([container.picture, container.classes.has('shown')]).toEqual([undefined, false]);
  });

  it('does not recreate or retry on repeated apply with the same ID, even after error', () => {
    background.apply(config({ background: ONE }));
    const first = container.picture!;
    background.apply(config({ background: ONE }));
    expect(container.picture).toBe(first);

    first.dispatchEvent(new Event('error'));
    expect(container.picture).toBeUndefined();
    background.apply(config({ background: ONE }));
    expect(container.picture).toBeUndefined();
  });

  it('caches loaded images across switches and shows them immediately', () => {
    background.apply(config({ background: ONE }));
    const first = container.picture!;
    first.arrive();

    background.apply(config({ mode: 'deck', layout: 1 }));
    expect(container.classes.has('shown')).toBe(false);
    expect(container.picture!.src).toBe(`/images/${TWO}`);
    container.picture!.arrive();
    expect(container.classes.has('shown')).toBe(true);

    background.apply(config({ background: ONE }));
    expect([container.picture, container.classes.has('shown')]).toEqual([first, true]);
  });

  it('ignores late load and error events after rapid switching', () => {
    background.apply(config({ background: ONE }));
    const late = container.picture!;

    background.apply(config({ mode: 'deck', layout: 1 }));
    const current = container.picture!;
    late.arrive();
    expect(container.classes.has('shown')).toBe(false);

    // Late error from the previous image must not mark the current image as failed.
    late.dispatchEvent(new Event('error'));
    expect(container.picture).toBe(current);
    background.retry();
    expect(container.picture).toBe(current);

    current.arrive();
    expect(container.classes.has('shown')).toBe(true);

    background.apply(config());
    late.dispatchEvent(new Event('load'));
    expect([container.children, container.classes.has('shown')]).toEqual([[], false]);
  });

  it('retries only when the active background failed', () => {
    background.retry();
    expect(container.children).toEqual([]);

    // While loading: no retry.
    background.apply(config({ background: ONE }));
    const first = container.picture!;
    background.retry();
    expect(container.picture).toBe(first);

    // After failure: retry fetches once until it fails again.
    first.dispatchEvent(new Event('error'));
    background.retry();
    const retried = container.picture!;
    expect(retried).toBeDefined();
    expect(retried).not.toBe(first);
    expect(retried.src).toBe(`/images/${ONE}`);
    background.retry();
    expect(container.picture).toBe(retried);

    // After load: no retry.
    retried.arrive();
    background.retry();
    expect(container.picture).toBe(retried);
    expect(container.classes.has('shown')).toBe(true);
  });
});
