import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Connection, Sender, checkAuth, clientId, type SocketLike } from './connection';
import { Button, ButtonState, Gesture, PenPhase, TouchPhase } from './protocol';

class FakeSocket implements SocketLike {
  readyState = 0;
  bufferedAmount = 0;
  binaryType = 'blob';
  sent: number[][] = [];
  texts: string[] = [];
  closed = false;
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onmessage: ((e: { data: unknown }) => void) | null = null;

  send(data: ArrayBuffer | string) {
    if (typeof data === 'string') return void this.texts.push(data);
    this.sent.push([...new Uint8Array(data)]);
  }
  close() {
    this.closed = true;
    this.readyState = 3;
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  drop() {
    this.readyState = 3;
    this.onclose?.();
  }
  receive(data: unknown) {
    this.onmessage?.({ data });
  }
}

const layouts = Array(3).fill({ dial: [{ label: 'ズーム' }], buttons: Array(12).fill(null) });

const ping = () => new Uint8Array([0x05, 1, 2, 3, 4]).buffer;

/** Decodes move and scroll frames back to their i16 payload. */
const units = (frames: number[][]) =>
  frames.map((f) => {
    const view = new DataView(new Uint8Array(f).buffer);
    return [view.getInt16(1, true), view.getInt16(3, true)];
  });

describe('Sender', () => {
  let socket: FakeSocket;
  let current: FakeSocket | null;
  let time: number;
  let frames: (() => void)[];
  let sender: Sender;

  const nextFrame = () => frames.splice(0).forEach((f) => f());

  beforeEach(() => {
    socket = new FakeSocket();
    socket.open();
    current = socket;
    time = 1000;
    frames = [];
    sender = new Sender(
      () => current,
      () => time,
      (f) => frames.push(f),
    );
  });

  it('sends at once, then coalesces until the next frame', () => {
    sender.move(1, 0);
    expect(units(socket.sent)).toEqual([[16, 0]]);
    time += 3;
    sender.move(1, 0);
    sender.move(2, -1);
    expect(socket.sent).toHaveLength(1);
    expect(frames).toHaveLength(1);
    nextFrame();
    expect(units(socket.sent)).toEqual([
      [16, 0],
      [48, -16],
    ]);
    time += 8;
    sender.scroll(0, 2);
    expect(socket.sent[2]).toEqual([0x03, 0, 0, 32, 0]);
  });

  it('largeDeltaIsSplit', () => {
    sender.move(5000, -5000);
    const sent = units(socket.sent);
    expect(sent.length).toBeGreaterThan(1);
    expect(sent.reduce((s, [x]) => s + x!, 0)).toBe(80000);
    expect(sent.reduce((s, [, y]) => s + y!, 0)).toBe(-80000);
    expect(sent.every(([x, y]) => x! <= 32767 && y! >= -32768)).toBe(true);
  });

  it('flushesMotionBeforeButton', () => {
    sender.move(1, 0);
    sender.move(2, 0);
    sender.button(Button.Left, ButtonState.Down);
    sender.scroll(0, 1);
    sender.shortcut(7);
    expect(socket.sent.map((f) => f[0])).toEqual([0x01, 0x01, 0x02, 0x03, 0x06]);
    nextFrame();
    expect(socket.sent).toHaveLength(5);
  });

  it('keepsSubpixelRemainder', () => {
    for (let i = 0; i < 16; i++) {
      time += 10;
      sender.move(1 / 32, -1 / 32);
    }
    const sent = units(socket.sent);
    expect(sent.reduce((s, [x]) => s + x!, 0)).toBe(8);
    expect(sent.reduce((s, [, y]) => s + y!, 0)).toBe(-8);
    expect(sent.every(([x, y]) => x !== 0 || y !== 0)).toBe(true);
  });

  it('dropsMotionWhenBuffered', () => {
    socket.bufferedAmount = 257;
    sender.move(10, 0);
    sender.scroll(0, 10);
    sender.button(Button.Left, ButtonState.Up);
    sender.shortcut(1);
    expect(socket.sent.map((f) => f[0])).toEqual([0x02, 0x06]);
    socket.bufferedAmount = 256;
    time += 10;
    sender.move(1, 0);
    expect(units(socket.sent.slice(2))).toEqual([[16, 0]]);
  });

  it('neither sends nor queues while disconnected', () => {
    current = null;
    sender.move(10, 0);
    sender.button(Button.Left, ButtonState.Down);
    current = socket;
    socket.readyState = 0;
    sender.move(10, 0);
    socket.readyState = 1;
    nextFrame();
    time += 10;
    sender.move(1, 0);
    expect(units(socket.sent)).toEqual([[16, 0]]);
  });

  const values = (frames: number[][]) =>
    frames.map((f) => new DataView(new Uint8Array(f).buffer).getInt16(2, true));

  it('sends a pinch as thousandths, coalesced, keeping the fractions', () => {
    sender.pinch(0.01);
    expect(socket.sent).toEqual([[0x04, 0, 10, 0]]);
    time += 3;
    for (let i = 0; i < 8; i++) sender.pinch(0.00025);
    expect(socket.sent).toHaveLength(1);
    nextFrame();
    expect(values(socket.sent)).toEqual([10, 2]);
    time += 10;
    sender.pinch(-0.0125);
    expect(values(socket.sent)).toEqual([10, 2, -12]);
    time += 10;
    sender.pinch(-0.0006);
    expect(values(socket.sent)).toEqual([10, 2, -12, -1]);
  });

  it('splits a pinch too large for one frame', () => {
    sender.pinch(70);
    const sent = values(socket.sent);
    expect(sent.length).toBeGreaterThan(1);
    expect(sent.reduce((a, b) => a + b)).toBe(70000);
  });

  it('drops a pinch when buffered or disconnected, and forgets it on clear', () => {
    socket.bufferedAmount = 257;
    sender.pinch(0.5);
    socket.bufferedAmount = 0;
    time += 10;
    current = null;
    sender.pinch(0.5);
    current = socket;
    expect(socket.sent).toEqual([]);
    sender.move(1, 0);
    sender.pinch(0.5);
    sender.clear();
    nextFrame();
    expect(socket.sent.map((f) => f[0])).toEqual([0x01]);
  });

  it('sends scroll, then the pinch, before a gesture or a button', () => {
    sender.move(1, 0);
    sender.scroll(0, 1);
    sender.pinch(0.1);
    sender.gesture(Gesture.SwipeLeft);
    sender.pinch(0.1);
    sender.button(Button.Left, ButtonState.Down);
    expect(socket.sent.map((f) => f[0])).toEqual([0x01, 0x03, 0x04, 0x04, 0x04, 0x02]);
    expect(socket.sent[3]).toEqual([0x04, 3, 0, 0]);
  });

  it('forgets pending motion on clear', () => {
    sender.move(1, 0);
    sender.move(5, 0);
    sender.clear();
    nextFrame();
    expect(socket.sent).toHaveLength(1);
  });

  /** Phase, x and pressure of every pen frame. */
  const penFrames = () =>
    socket.sent.map((f) => {
      const view = new DataView(new Uint8Array(f).buffer);
      expect(f).toHaveLength(8);
      return [f[1], view.getUint16(2, true), view.getUint16(6, true)];
    });

  it('sends the newest of the pen samples between two frames', () => {
    sender.pen(PenPhase.Contact, 1, 0, 10);
    for (const x of [2, 3, 4]) sender.pen(PenPhase.Contact, x, 0, 10 * x);
    expect(penFrames()).toEqual([[PenPhase.Contact, 1, 10]]);
    time += 8;
    nextFrame();
    nextFrame();
    expect(penFrames()).toEqual([
      [PenPhase.Contact, 1, 10],
      [PenPhase.Contact, 4, 40],
    ]);
  });

  it('sends a change of phase at once, after the motion before it', () => {
    sender.pen(PenPhase.Contact, 1, 0, 10);
    sender.pen(PenPhase.Contact, 2, 0, 20);
    sender.pen(PenPhase.Hover, 3, 0, 0);
    sender.pen(PenPhase.Leave, 3, 0, 0);
    expect(penFrames()).toEqual([
      [PenPhase.Contact, 1, 10],
      [PenPhase.Contact, 2, 20],
      [PenPhase.Hover, 3, 0],
      [PenPhase.Leave, 3, 0],
    ]);
  });

  it('drops pen motion but never a lift while the socket is backed up', () => {
    sender.pen(PenPhase.Contact, 1, 0, 10);
    socket.bufferedAmount = 1000;
    time += 100;
    sender.pen(PenPhase.Contact, 2, 0, 10);
    expect(penFrames()).toHaveLength(1);
    sender.pen(PenPhase.Leave, 2, 0, 0);
    expect(penFrames().at(-1)).toEqual([PenPhase.Leave, 2, 0]);
  });

  it('forgets the pen when cleared, so that it touches down anew at once', () => {
    sender.pen(PenPhase.Contact, 1, 0, 10);
    sender.pen(PenPhase.Contact, 2, 0, 10);
    sender.clear();
    time += 8;
    nextFrame();
    expect(penFrames()).toHaveLength(1);
    time += 1;
    sender.pen(PenPhase.Contact, 5, 0, 10);
    expect(penFrames()).toHaveLength(2);
  });

  it('keeps no pen for a connection to come', () => {
    current = null;
    sender.pen(PenPhase.Contact, 1, 0, 10);
    current = socket;
    sender.pen(PenPhase.Contact, 2, 0, 10);
    expect(penFrames()).toEqual([[PenPhase.Contact, 2, 10]]);
  });

  it('says the pen is away at once, even when it last said so, and backed up or not', () => {
    sender.penAway();
    socket.bufferedAmount = 1000;
    sender.penAway();
    expect(penFrames()).toEqual([
      [PenPhase.Leave, 0, 0],
      [PenPhase.Leave, 0, 0],
    ]);
    expect(frames).toEqual([]);
  });

  it('drops what waits rather than send it ahead of the pen leaving', () => {
    sender.pen(PenPhase.Contact, 1, 0, 10);
    sender.pen(PenPhase.Contact, 2, 0, 10);
    sender.touch(0, TouchPhase.Move, 3, 0);
    sender.move(1, 0);
    sender.penAway();
    time += 8;
    nextFrame();
    expect(socket.sent.map((f) => f[0])).toEqual([0x08, 0x08]);
    expect(penFrames().at(-1)).toEqual([PenPhase.Leave, 0, 0]);
    // Down again is a change of phase, sent without waiting.
    sender.pen(PenPhase.Contact, 4, 0, 10);
    expect(penFrames().at(-1)).toEqual([PenPhase.Contact, 4, 10]);
  });

  it('says nothing of the pen while disconnected, then or later', () => {
    current = null;
    sender.penAway();
    current = socket;
    nextFrame();
    expect(socket.sent).toEqual([]);
  });

  /** Layout, role and steps of every frame of the dial. */
  const dialFrames = () =>
    socket.sent.map((f) => {
      expect(f).toHaveLength(5);
      expect(f[0]).toBe(0x0c);
      return [f[1], f[2], new DataView(new Uint8Array(f).buffer).getInt16(3, true)];
    });

  it('sums the steps of the dial into one frame each 8ms', () => {
    sender.dial(0, 1, 1);
    expect(dialFrames()).toEqual([[0, 1, 1]]);
    time += 3;
    sender.dial(0, 1, 1);
    sender.dial(0, 1, 2);
    expect(socket.sent).toHaveLength(1);
    expect(frames).toHaveLength(1);
    nextFrame();
    expect(dialFrames()).toEqual([
      [0, 1, 1],
      [0, 1, 3],
    ]);
  });

  it('sends the steps of one layout and role before taking those of another', () => {
    sender.dial(0, 0, 1);
    sender.dial(0, 0, 2);
    sender.dial(0, 1, -1);
    sender.dial(1, 1, -2);
    expect(dialFrames()).toEqual([
      [0, 0, 1],
      [0, 0, 2],
      [0, 1, -1],
    ]);
    nextFrame();
    expect(dialFrames().at(-1)).toEqual([1, 1, -2]);
  });

  it('splits more steps than a frame takes, either way', () => {
    sender.dial(2, 3, 40);
    time += 8;
    sender.dial(2, 3, -70);
    expect(dialFrames().map(([, , steps]) => steps)).toEqual([32, 8, -32, -32, -6]);
  });

  it('sends nothing for steps that undo each other', () => {
    sender.dial(0, 0, 1);
    sender.dial(0, 0, 1);
    sender.dial(0, 0, -1);
    time += 8;
    nextFrame();
    expect(dialFrames()).toEqual([[0, 0, 1]]);
  });

  it('sends a button of the deck at once, after the steps that wait', () => {
    sender.dial(1, 0, 1);
    sender.dial(1, 0, 1);
    sender.deckButton(1, 9, true);
    sender.deckButton(1, 9, false);
    expect(socket.sent).toEqual([
      [0x0c, 1, 0, 1, 0],
      [0x0c, 1, 0, 1, 0],
      [0x0b, 1, 9, 1],
      [0x0b, 1, 9, 0],
    ]);
  });

  it('drops steps but never a button while the socket is backed up', () => {
    socket.bufferedAmount = 257;
    sender.dial(0, 0, 3);
    sender.deckButton(0, 2, true);
    socket.bufferedAmount = 0;
    time += 8;
    nextFrame();
    expect(socket.sent).toEqual([[0x0b, 0, 2, 1]]);
  });

  it('flushes dial steps and sends dialCenter even while the socket is backed up', () => {
    sender.dial(1, 0, 2);
    sender.dialCenter(1);
    expect(socket.sent).toEqual([
      [0x0c, 1, 0, 2, 0],
      [0x0d, 1],
    ]);

    socket.sent = [];
    socket.bufferedAmount = 257;
    sender.dial(0, 0, 3);
    sender.dialCenter(0);
    socket.bufferedAmount = 0;
    time += 8;
    nextFrame();
    expect(socket.sent).toEqual([[0x0d, 0]]);
  });

  it('forgets the steps that wait when cleared, and keeps none for a connection to come', () => {
    sender.dial(0, 0, 1);
    sender.dial(0, 0, 1);
    sender.clear();
    time += 8;
    nextFrame();
    expect(socket.sent).toHaveLength(1);
    current = null;
    sender.dial(0, 0, 1);
    sender.deckButton(0, 0, true);
    current = socket;
    time += 8;
    sender.dial(0, 0, 2);
    expect(dialFrames()).toEqual([
      [0, 0, 1],
      [0, 0, 2],
    ]);
  });

  const Up = TouchPhase.Up;
  const Down = TouchPhase.Down;
  const Move = TouchPhase.Move;
  const Cancel = TouchPhase.Cancel;

  /** Id, phase and x of every touch frame. */
  const touchFrames = () =>
    socket.sent.map((f) => {
      expect(f).toHaveLength(7);
      expect(f[0]).toBe(0x0a);
      return [f[1], f[2], new DataView(new Uint8Array(f).buffer).getUint16(3, true)];
    });

  it('sends a finger landing at once, however soon after what went before', () => {
    sender.touch(0, Down, 1, 0);
    sender.touch(1, Down, 2, 0);
    expect(touchFrames()).toEqual([
      [0, Down, 1],
      [1, Down, 2],
    ]);
    expect(frames).toEqual([]);
  });

  it('sends the newest motion of each finger between two frames', () => {
    sender.touch(0, Down, 1, 0);
    sender.touch(1, Down, 2, 0);
    for (const x of [3, 4, 5]) {
      sender.touch(0, Move, x, 0);
      sender.touch(1, Move, 10 * x, 0);
    }
    expect(touchFrames()).toHaveLength(2);
    time += 8;
    nextFrame();
    nextFrame();
    expect(touchFrames().slice(2)).toEqual([
      [0, Move, 5],
      [1, Move, 50],
    ]);
  });

  it('sends a move at once when 8ms have passed', () => {
    sender.touch(0, Down, 1, 0);
    time += 8;
    sender.touch(0, Move, 2, 0);
    expect(touchFrames().at(-1)).toEqual([0, Move, 2]);
  });

  it('sends the motion waiting, then a lift, a cancel or a landing at once', () => {
    for (const phase of [Up, Cancel, Down]) {
      socket.sent = [];
      sender.clear();
      sender.touch(0, Down, 1, 0);
      sender.touch(0, Move, 2, 0);
      sender.touch(1, phase, 3, 0);
      expect(touchFrames()).toEqual([
        [0, Down, 1],
        [0, Move, 2],
        [1, phase, 3],
      ]);
      nextFrame();
      expect(touchFrames()).toHaveLength(3);
    }
  });

  it('drops finger motion but never a lift while the socket is backed up', () => {
    sender.touch(0, Down, 1, 0);
    socket.bufferedAmount = 1000;
    time += 100;
    sender.touch(0, Move, 2, 0);
    sender.touch(0, Up, 3, 0);
    sender.touch(1, Cancel, 4, 0);
    socket.bufferedAmount = 0;
    nextFrame();
    expect(touchFrames()).toEqual([
      [0, Down, 1],
      [0, Up, 3],
      [1, Cancel, 4],
    ]);
  });

  it('forgets the motion of fingers when cleared', () => {
    sender.touch(0, Down, 1, 0);
    sender.touch(0, Move, 2, 0);
    sender.clear();
    time += 8;
    nextFrame();
    expect(touchFrames()).toHaveLength(1);
  });

  it('keeps no finger for a connection to come', () => {
    sender.touch(0, Move, 1, 0);
    sender.touch(0, Move, 2, 0);
    current = null;
    sender.touch(0, Move, 3, 0);
    nextFrame();
    current = socket;
    time += 100;
    sender.touch(1, Down, 4, 0);
    expect(touchFrames()).toEqual([
      [0, Move, 1],
      [1, Down, 4],
    ]);
  });
});

describe('Connection', () => {
  let sockets: FakeSocket[];
  let paths: string[];
  let authCalls: string[];
  let authStatus: number | Error | Promise<number>;
  let statuses: string[];
  let configs: unknown[];
  let offers: unknown[];
  /** How often the size of the screen was asked for. */
  let sized: number;
  let closes: number;
  let hidden: boolean;
  let link: Connection;

  const last = () => sockets[sockets.length - 1]!;
  const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms);

  beforeEach(() => {
    vi.useFakeTimers();
    sockets = [];
    paths = [];
    authCalls = [];
    authStatus = 204;
    statuses = [];
    configs = [];
    offers = [];
    sized = 0;
    closes = 0;
    hidden = false;
    link = make();
    link.start();
  });

  afterEach(() => vi.useRealTimers());

  const make = () =>
    new Connection(
      't=abc&c=123',
      (path) => {
        paths.push(path);
        const socket = new FakeSocket();
        sockets.push(socket);
        return socket;
      },
      async (path) => {
        authCalls.push(path);
        if (authStatus instanceof Error) throw authStatus;
        return authStatus;
      },
      {
        status: (s) => statuses.push(s),
        config: (c) => configs.push(c),
        offer: (o) => offers.push(o),
        closed: () => closes++,
        size: () => {
          sized++;
          return { width: 1024.4, height: 768 };
        },
      },
      () => hidden,
    );

  it('opens the socket with the token and client id', () => {
    expect(paths).toEqual(['/ws?t=abc&c=123']);
    expect(last().binaryType).toBe('arraybuffer');
    expect(statuses).toEqual(['接続中…']);
    expect(link.socket).toBeNull();
    last().open();
    expect(link.socket).toBe(last());
    expect(statuses.at(-1)).toBe('');
    expect(authCalls).toEqual([]);
  });

  it('echoesPing', () => {
    last().open();
    last().receive(ping());
    expect(last().sent).toEqual([[0x05, 1, 2, 3, 4]]);
  });

  it('passes on valid config frames only', () => {
    last().open();
    last().receive('garbage');
    last().receive(
      JSON.stringify({
        type: 'config',
        showButtons: false,
        showShortcutBar: false,
        shortcutBarPosition: 'top',
        orientation: 'auto',
        tapClick: true,
        dragLock: true,
        swipeNavigation: true,
        pinchZoom: true,
        palmRejection: 'auto',
        gestures: [1, 2, 3, 4, 5],
        shortcuts: [],
        paused: false,
        mode: 'touchpad',
        screen: false,
        screenAspect: 1.6,
        theme: 'auto',
        layout: 0,
        layouts,
      }),
    );
    expect(configs).toHaveLength(1);
  });

  it('tells the size of its screen once per connection, when first told what it is', async () => {
    const config = JSON.stringify({ type: 'config' });
    const full = JSON.stringify({
      type: 'config',
      showButtons: false,
      showShortcutBar: false,
      shortcutBarPosition: 'top',
      orientation: 'auto',
      tapClick: true,
      dragLock: true,
      swipeNavigation: true,
      pinchZoom: true,
      palmRejection: 'auto',
      gestures: [1, 2, 3, 4, 5],
      shortcuts: [],
      paused: false,
      mode: 'monitor',
      screen: false,
      screenAspect: 1.6,
      theme: 'auto',
      layout: 0,
      layouts,
    });
    const view = '{"type":"view","width":1024,"height":768}';
    last().open();
    last().receive(config);
    expect(last().texts).toEqual([]);
    last().receive(full);
    last().receive(full);
    expect(last().texts).toEqual([view]);

    last().drop();
    await wait(250);
    last().open();
    last().receive(full);
    expect(sockets).toHaveLength(2);
    expect(last().texts).toEqual([view]);
    expect(sized).toBe(2);
  });

  it('passes on offers of video, and sends text only while open', () => {
    link.sendText('early');
    last().open();
    last().receive('{"type":"offer","id":3,"sdp":"v=0"}');
    expect(offers).toEqual([{ id: 3, sdp: 'v=0' }]);
    expect(configs).toEqual([]);
    link.sendText('late');
    expect(last().texts).toEqual(['late']);
  });

  it('reconnects when pings stop for 3s', async () => {
    last().open();
    await wait(2000);
    last().receive(ping());
    await wait(2999);
    expect(sockets[0]!.closed).toBe(false);
    await wait(1);
    expect(sockets[0]!.closed).toBe(true);
    expect(closes).toBe(1);
    expect(link.socket).toBeNull();
    await wait(250);
    expect(authCalls).toEqual(['/auth?t=abc&c=123']);
    expect(sockets).toHaveLength(2);
  });

  it('gives up on a socket that never opens', async () => {
    await wait(3000);
    expect(sockets[0]!.closed).toBe(true);
    await wait(250);
    expect(sockets).toHaveLength(2);
  });

  it('gives a slow opener the full 3s to deliver a ping', async () => {
    await wait(2900);
    const socket = last();
    socket.open();
    await wait(2999);
    expect(socket.closed).toBe(false);
  });

  it('backs off from 250ms doubling to 2s', async () => {
    for (const delay of [250, 500, 1000, 2000, 2000]) {
      const count = sockets.length;
      last().drop();
      await wait(delay - 1);
      expect(sockets).toHaveLength(count);
      await wait(1);
      expect(sockets).toHaveLength(count + 1);
    }
    last().open();
    last().drop();
    await wait(250);
    expect(sockets).toHaveLength(7);
  });

  it('stops on 401', async () => {
    authStatus = 401;
    last().drop();
    await wait(60_000);
    expect(statuses.at(-1)).toBe('QRを再スキャンしてください');
    expect(sockets).toHaveLength(1);
    expect(authCalls).toHaveLength(1);
    link.wake();
    await wait(60_000);
    expect(authCalls).toHaveLength(1);
  });

  it('keeps retrying every 2s on 409', async () => {
    authStatus = 409;
    last().drop();
    await wait(250);
    expect(statuses.at(-1)).toBe('別の端末が接続中です');
    await wait(1999);
    expect(authCalls).toHaveLength(1);
    await wait(1);
    expect(authCalls).toHaveLength(2);
    expect(sockets).toHaveLength(1);
    authStatus = 204;
    await wait(2000);
    expect(sockets).toHaveLength(2);
    expect(statuses.at(-1)).toBe('接続中…');
  });

  it('still tries the socket when the auth check fails to reach the PC', async () => {
    authStatus = new Error('offline');
    last().drop();
    await wait(250);
    expect(sockets).toHaveLength(2);
    expect(statuses.at(-1)).toBe('接続中…');
  });

  it('retries at once on wake while waiting', async () => {
    for (let i = 0; i < 4; i++) {
      last().drop();
      await wait(2000);
    }
    last().drop();
    const count = sockets.length;
    link.wake();
    await wait(0);
    expect(sockets).toHaveLength(count + 1);
    await wait(2000);
    expect(sockets).toHaveLength(count + 1);
  });

  it('leaves a healthy or connecting socket alone on wake', async () => {
    link.wake();
    last().open();
    last().receive(ping());
    link.wake();
    await wait(0);
    expect(sockets).toHaveLength(1);
    expect(sockets[0]!.closed).toBe(false);
  });

  it('replaces a silent socket at once on wake', async () => {
    last().open();
    // The clock jumps while the phone sleeps, before any timer has fired.
    vi.setSystemTime(Date.now() + 10_000);
    link.wake();
    await wait(0);
    expect(sockets[0]!.closed).toBe(true);
    expect(sockets).toHaveLength(2);
    expect(closes).toBe(1);
  });

  it('restarts a socket attempt older than 1s on wake', async () => {
    await wait(1001);
    link.wake();
    await wait(0);
    expect(sockets[0]!.closed).toBe(true);
    expect(sockets).toHaveLength(2);
    expect(authCalls).toHaveLength(1);
  });

  it('leaves a younger attempt alone on wake', async () => {
    await wait(1000);
    link.wake();
    await wait(0);
    expect(sockets).toHaveLength(1);
    expect(sockets[0]!.closed).toBe(false);
  });

  it('opens one socket when several wake events arrive together', async () => {
    await wait(1001);
    link.wake();
    link.wake();
    link.wake();
    await wait(0);
    expect(sockets).toHaveLength(2);
  });

  it('abandons a stale auth check on wake and ignores its late answer', async () => {
    let answer!: (status: number) => void;
    authStatus = new Promise<number>((resolve) => (answer = resolve));
    last().drop();
    await wait(250 + 1001);
    authStatus = 204;
    link.wake();
    await wait(0);
    expect(sockets).toHaveLength(2);
    answer(401);
    await wait(0);
    expect(sockets).toHaveLength(2);
    expect(statuses.at(-1)).toBe('接続中…');
  });

  const hide = () => {
    hidden = true;
    link.suspend();
  };
  const show = () => {
    hidden = false;
    link.wake();
  };

  it('closes when hidden and does not retry', async () => {
    last().open();
    hide();
    expect(sockets[0]!.closed).toBe(true);
    expect(closes).toBe(1);
    expect(link.socket).toBeNull();
    link.wake(); // Back online while still hidden.
    await wait(60_000);
    expect(sockets).toHaveLength(1);
    expect(authCalls).toEqual([]);
  });

  it('cancels a pending retry when hidden', async () => {
    last().drop();
    hide();
    await wait(60_000);
    expect(sockets).toHaveLength(1);
    expect(authCalls).toEqual([]);
  });

  it('reconnects once when shown again', async () => {
    last().open();
    hide();
    hide(); // visibilitychange, then pagehide
    await wait(60_000);
    show();
    link.wake(); // pageshow, after visibilitychange
    await wait(0);
    expect(authCalls).toHaveLength(1);
    expect(sockets).toHaveLength(2);
    expect(statuses.at(-1)).toBe('接続中…');
  });

  it('reconnects a page restored from the back/forward cache', async () => {
    last().open();
    link.suspend(); // pagehide can come while the page still counts as visible
    link.wake();
    await wait(0);
    expect(sockets).toHaveLength(2);
  });

  it('retries as usual after waking', async () => {
    hide();
    show();
    await wait(0);
    last().drop();
    await wait(250);
    expect(sockets).toHaveLength(3);
  });

  it('opens nothing when /auth answers while hidden', async () => {
    let answer!: (status: number) => void;
    authStatus = new Promise<number>((resolve) => (answer = resolve));
    last().drop();
    await wait(250);
    hide();
    answer(204);
    await wait(60_000);
    expect(sockets).toHaveLength(1);
  });

  it('connects a page loaded while hidden once it is shown', async () => {
    link.suspend(); // the instance every test starts with
    sockets = [];
    hidden = true;
    link = make();
    link.start();
    link.wake(); // pageshow also fires in a background tab
    await wait(60_000);
    expect(sockets).toHaveLength(0);
    expect(authCalls).toEqual([]);
    expect(statuses.at(-1)).toBe('接続中…');
    show();
    await wait(0);
    expect(sockets).toHaveLength(1);
  });

  it('ignores a socket it has already dropped', async () => {
    last().open();
    await wait(3250);
    sockets[0]!.receive(ping());
    sockets[0]!.onclose?.();
    expect(sockets[0]!.sent).toEqual([]);
    expect(closes).toBe(1);
  });
});

describe('checkAuth', () => {
  const timeout = AbortSignal.timeout;

  beforeEach(() => {
    vi.useFakeTimers();
    // Chrome 100 to 102 has no AbortSignal.timeout.
    Object.assign(AbortSignal, { timeout: undefined });
  });

  afterEach(() => {
    Object.assign(AbortSignal, { timeout });
    vi.useRealTimers();
  });

  it('returns the status without AbortSignal.timeout', async () => {
    const request = async () => ({ status: 204 }) as Response;
    await expect(checkAuth('/auth', request)).resolves.toBe(204);
  });

  it('gives up after 3s', async () => {
    const request = (_: unknown, init?: RequestInit) =>
      new Promise<Response>((_resolve, reject) => {
        init!.signal!.addEventListener('abort', () => reject(new Error('aborted')));
      });
    const result = expect(checkAuth('/auth', request)).rejects.toThrow('aborted');
    await vi.advanceTimersByTimeAsync(3000);
    await result;
  });
});

describe('clientId', () => {
  it('is 128 random bits kept for the tab', () => {
    const data = new Map<string, string>();
    const storage = {
      getItem: (k: string) => data.get(k) ?? null,
      setItem: (k: string, v: string) => void data.set(k, v),
    };
    const fill = (a: Uint8Array) => a.fill(0xab);
    expect(clientId(storage, fill)).toBe('ab'.repeat(16));
    expect(clientId(storage, (a) => a.fill(1))).toBe('ab'.repeat(16));
  });
});
