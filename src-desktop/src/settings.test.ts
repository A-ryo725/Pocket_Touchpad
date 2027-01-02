import { beforeEach, describe, expect, it } from 'vitest';
import type { AppState, Settings } from './api';
import { createStore } from './settings';

const state = (pointerSpeed: number, connected = false, orientation = 'auto'): AppState =>
  ({
    settings: { pointerSpeed, orientation } as Settings,
    status: { connected },
  }) as AppState;

/** A command whose answer the test gives later. */
function deferred() {
  let resolve!: (value: AppState) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<AppState>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

const settle = () => new Promise((resolve) => setTimeout(resolve));

let shown: AppState[];
let sent: { settings: Settings; answer: ReturnType<typeof deferred> }[];
let errors: (string | null)[];
let reloaded: AppState;
let store: ReturnType<typeof createStore>;

const last = () => shown[shown.length - 1];

beforeEach(() => {
  shown = [];
  sent = [];
  errors = [];
  reloaded = state(1);
  store = createStore({
    update: (settings) => {
      const answer = deferred();
      sent.push({ settings, answer });
      return answer.promise;
    },
    reload: async () => reloaded,
    show: (next) => shown.push(next),
    fail: (message) => errors.push(message),
  });
  store.receive(state(1));
});

describe('store', () => {
  it('shows a change at once and sends all settings', async () => {
    store.change({ pointerSpeed: 2 });
    expect(last().settings).toEqual({ pointerSpeed: 2, orientation: 'auto' });
    await settle();
    expect(sent.map((s) => s.settings.pointerSpeed)).toEqual([2]);
  });

  it('keeps the edited value when a state arrives meanwhile, but takes the status', async () => {
    store.change({ pointerSpeed: 2 });
    store.receive(state(1, true));
    expect(last().settings.pointerSpeed).toBe(2);
    expect(last().status.connected).toBe(true);
  });

  it('sends only the latest of the changes made while one is on its way', async () => {
    store.change({ pointerSpeed: 2 });
    await settle();
    store.change({ pointerSpeed: 3 });
    store.change({ pointerSpeed: 4 });
    sent[0].answer.resolve(state(2));
    await settle();
    expect(last().settings.pointerSpeed).toBe(4);
    expect(sent.map((s) => s.settings.pointerSpeed)).toEqual([2, 4]);
    sent[1].answer.resolve(state(4));
    await settle();
    expect(last().settings.pointerSpeed).toBe(4);
    expect(sent).toHaveLength(2);
  });

  it('takes the answer, as the PC may have adjusted it', async () => {
    store.change({ pointerSpeed: 9 });
    await settle();
    sent[0].answer.resolve(state(5));
    await settle();
    expect(last().settings.pointerSpeed).toBe(5);
  });

  it('keeps a saved setting when an older state arrives late', async () => {
    store.change({ pointerSpeed: 2 });
    await settle();
    sent[0].answer.resolve(state(2));
    await settle();
    store.receive(state(1, true));
    expect(last().settings.pointerSpeed).toBe(2);
    expect(last().status.connected).toBe(true);
    // And the next change builds on it.
    store.change({ orientation: 'portrait' });
    await settle();
    expect(sent[1].settings).toEqual({ pointerSpeed: 2, orientation: 'portrait' });
  });

  it('takes the settings of the first load, even after an early event', async () => {
    shown = [];
    store = createStore({
      update: async () => state(0),
      reload: async () => state(0),
      show: (next) => shown.push(next),
      fail: () => {},
    });
    store.receive(state(1));
    store.run(async () => state(4));
    await settle();
    expect(last().settings.pointerSpeed).toBe(4);
  });

  it('keeps working after the window fails to show a state', async () => {
    let broken = true;
    store = createStore({
      update: async (settings) => ({ ...state(0), settings }),
      reload: async () => reloaded,
      show: (next) => {
        if (broken && next.status.connected) throw new Error('drawing failed');
        shown.push(next);
      },
      fail: (message) => errors.push(message),
    });
    store.receive(state(1));

    store.run(async () => state(2, true));
    await settle();
    expect(errors.at(-1)).toContain('drawing failed');

    broken = false;
    store.run(async () => state(3));
    await settle();
    expect(last().settings.pointerSpeed).toBe(3);
    expect(errors.at(-1)).toBeNull();
  });

  it('runs commands and updates in the order they were made', async () => {
    const order: string[] = [];
    store.change({ pointerSpeed: 2 });
    const command = deferred();
    store.run(() => {
      order.push('command');
      return command.promise;
    });
    store.change({ orientation: 'portrait' });
    await settle();
    expect(order).toEqual([]);
    sent[0].answer.resolve(state(2));
    await settle();
    expect(order).toEqual(['command']);
    expect(sent).toHaveLength(1);
    command.resolve(state(2));
    await settle();
    expect(sent[1].settings).toEqual({ pointerSpeed: 2, orientation: 'portrait' });
  });

  it('reports a failure and goes back to what the PC has', async () => {
    reloaded = state(1.5);
    store.change({ pointerSpeed: 2 });
    await settle();
    sent[0].answer.reject('no');
    await settle();
    expect(errors.at(-1)).toContain('no');
    expect(last().settings.pointerSpeed).toBe(1.5);

    store.change({ pointerSpeed: 3 });
    await settle();
    sent[1].answer.resolve(state(3));
    await settle();
    expect(errors.at(-1)).toBeNull();
  });

  it('selectLayout updates deck.selected when idle and ignores while an edit is in flight', async () => {
    const withDeck = (selected: number, pointerSpeed = 1, connected = false): AppState =>
      ({
        settings: { pointerSpeed, orientation: 'auto', deck: { selected, layouts: [] } } as unknown as Settings,
        status: { connected },
      }) as AppState;
    store.receive(withDeck(0));
    store = createStore({
      update: (settings) => {
        const answer = deferred();
        sent.push({ settings, answer });
        return answer.promise;
      },
      reload: async () => withDeck(0),
      show: (next) => shown.push(next),
      fail: (message) => errors.push(message),
    });
    sent = [];
    store.receive(withDeck(0));

    store.selectLayout(2);
    expect(last().settings.deck.selected).toBe(2);

    // Late stale state event keeps the switched layout.
    store.receive(withDeck(0, 1, true));
    expect(last().settings.deck.selected).toBe(2);
    expect(last().status.connected).toBe(true);

    // Subsequent edit builds on the switched layout.
    store.change({ pointerSpeed: 2 });
    await settle();
    expect(sent[0].settings.deck.selected).toBe(2);

    // While an update is in flight, selectLayout does not overwrite.
    store.selectLayout(1);
    expect(last().settings.deck.selected).toBe(2);

    sent[0].answer.resolve(withDeck(2, 2));
    await settle();
    expect(last().settings.deck.selected).toBe(2);
  });
});
