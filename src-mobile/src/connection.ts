import {
  Button,
  ButtonState,
  encodeButton,
  encodeDeckButton,
  encodeDial,
  encodeDialCenter,
  encodeGesture,
  encodeMove,
  encodePen,
  encodePinch,
  encodeScroll,
  encodeShortcut,
  encodeTouch,
  encodeView,
  isPing,
  MAX_STEPS,
  PenPhase,
  parseConfig,
  parseOffer,
  TouchPhase,
  type ClientConfig,
  type Gesture,
  type Offer,
} from './protocol';
import type { Output } from './touchpad';

export const linkTuning = {
  sendIntervalMs: 8,
  maxBufferedBytes: 256,
  silenceMs: 3000,
  retryMinMs: 250,
  retryMaxMs: 2000,
  /** An attempt older than this is restarted when the page wakes. */
  staleAttemptMs: 1000,
};

const OPEN = 1;
const SUBPIXELS = 16;
/** A pinch travels as thousandths of the natural log of the spacing. */
const PINCH_UNITS = 1000;

export interface SocketLike {
  readonly readyState: number;
  readonly bufferedAmount: number;
  binaryType: string;
  onopen: ((...args: any[]) => void) | null;
  onclose: ((...args: any[]) => void) | null;
  onmessage: ((event: any) => void) | null;
  send(data: ArrayBuffer | string): void;
  close(): void;
}

/** Turns gesture output into frames, coalescing motion between sends. */
export class Sender implements Output {
  /** Unsent motion in 1/16 px; fractions stay here for the next frame. */
  private moveX = 0;
  private moveY = 0;
  private scrollX = 0;
  private scrollY = 0;
  private zoom = 0;
  /** Unsent steps of the dial, of one role of one layout. */
  private turned: { layout: number; role: number; steps: number } | null = null;
  /** The pen's newest unsent motion, and the phase last sent. */
  private penMotion: [x: number, y: number, pressure: number] | null = null;
  private penPhase = PenPhase.Leave;
  /** The newest unsent position of each finger that has moved, by its id. */
  private fingerMotion = new Map<number, [x: number, y: number]>();
  private lastSend = -Infinity;
  private framePending = false;

  constructor(
    private socket: () => SocketLike | null,
    private now: () => number,
    private requestFrame: (callback: () => void) => void,
  ) {}

  move(dx: number, dy: number): void {
    if (!this.openSocket()) return;
    this.moveX += dx * SUBPIXELS;
    this.moveY += dy * SUBPIXELS;
    this.schedule();
  }

  scroll(dx: number, dy: number): void {
    if (!this.openSocket()) return;
    this.scrollX += dx * SUBPIXELS;
    this.scrollY += dy * SUBPIXELS;
    this.schedule();
  }

  /** `ratio` is the change of ln(finger spacing). */
  pinch(ratio: number): void {
    if (!this.openSocket()) return;
    this.zoom += ratio * PINCH_UNITS;
    this.schedule();
  }

  gesture(id: Gesture): void {
    this.flush();
    this.openSocket()?.send(encodeGesture(id));
  }

  /** Returns false when disconnected, as nothing is queued. */
  button(b: Button, s: ButtonState): boolean {
    this.flush();
    const socket = this.openSocket();
    socket?.send(encodeButton(b, s));
    return socket !== null;
  }

  shortcut(id: number): void {
    this.flush();
    this.openSocket()?.send(encodeShortcut(id));
  }

  deckButton(layout: number, slot: number, down: boolean): void {
    this.flush();
    this.openSocket()?.send(encodeDeckButton(layout, slot, down));
  }

  dial(layout: number, role: number, steps: number): void {
    if (!this.openSocket()) return;
    if (this.turned && (this.turned.layout !== layout || this.turned.role !== role)) this.flush();
    this.turned ??= { layout, role, steps: 0 };
    this.turned.steps += steps;
    this.schedule();
  }

  dialCenter(layout: number): void {
    this.flush();
    this.openSocket()?.send(encodeDialCenter(layout));
  }

  /** Motion within a phase may be skipped; a change of phase is always sent. */
  pen(phase: PenPhase, x: number, y: number, pressure: number): void {
    const socket = this.openSocket();
    if (!socket) return;
    if (phase === this.penPhase) {
      this.penMotion = [x, y, pressure];
      this.schedule();
      return;
    }
    this.flush();
    this.penPhase = phase;
    socket.send(encodePen(phase, x, y, pressure));
    this.lastSend = this.now();
  }

  /** As with the pen; a finger lands, lifts or is taken back without waiting. */
  touch(id: number, phase: TouchPhase, x: number, y: number): void {
    const socket = this.openSocket();
    if (!socket) return;
    if (phase === TouchPhase.Move) {
      this.fingerMotion.set(id, [x, y]);
      this.schedule();
      return;
    }
    this.flush();
    socket.send(encodeTouch(id, phase, x, y));
    this.lastSend = this.now();
  }

  /**
   * Says the pen is away, whether or not it was last said to be: a frame sent
   * just before the PC let go may have pressed again after, and this lands
   * behind it. What still waits is dropped.
   */
  penAway(): void {
    this.clear();
    this.openSocket()?.send(encodePen(PenPhase.Leave, 0, 0, 0));
  }

  /** The PC has let go of everything, the pen and fingers included. */
  clear(): void {
    this.dropMotion();
    this.penPhase = PenPhase.Leave;
  }

  private dropMotion(): void {
    this.moveX = this.moveY = this.scrollX = this.scrollY = this.zoom = 0;
    this.turned = null;
    this.penMotion = null;
    this.fingerMotion.clear();
  }

  private openSocket(): SocketLike | null {
    const socket = this.socket();
    return socket?.readyState === OPEN ? socket : null;
  }

  private schedule(): void {
    if (this.now() - this.lastSend >= linkTuning.sendIntervalMs) {
      this.flush();
    } else if (!this.framePending) {
      this.framePending = true;
      this.requestFrame(() => {
        this.framePending = false;
        this.flush();
      });
    }
  }

  private flush(): void {
    const socket = this.openSocket();
    // A backed-up socket would replay old motion late, so it is dropped instead.
    if (!socket || socket.bufferedAmount > linkTuning.maxBufferedBytes) {
      this.dropMotion();
      return;
    }
    [this.moveX, this.moveY] = this.sendMotion(socket, encodeMove, this.moveX, this.moveY);
    [this.scrollX, this.scrollY] = this.sendMotion(socket, encodeScroll, this.scrollX, this.scrollY);
    this.sendZoom(socket);
    this.sendDial(socket);
    if (this.penMotion) {
      socket.send(encodePen(this.penPhase, ...this.penMotion));
      this.penMotion = null;
      this.lastSend = this.now();
    }
    for (const [id, [x, y]] of this.fingerMotion) {
      socket.send(encodeTouch(id, TouchPhase.Move, x, y));
      this.lastSend = this.now();
    }
    this.fingerMotion.clear();
  }

  /** As `sendMotion`, for the single value of a pinch. */
  private sendZoom(socket: SocketLike): void {
    let whole = Math.trunc(this.zoom);
    this.zoom -= whole;
    while (whole !== 0) {
      const value = Math.max(-32768, Math.min(32767, whole));
      socket.send(encodePinch(value));
      this.lastSend = this.now();
      whole -= value;
    }
  }

  /** Steps that undo each other leave nothing to send. */
  private sendDial(socket: SocketLike): void {
    if (!this.turned) return;
    const { layout, role } = this.turned;
    let { steps } = this.turned;
    this.turned = null;
    while (steps !== 0) {
      const value = Math.max(-MAX_STEPS, Math.min(MAX_STEPS, steps));
      socket.send(encodeDial(layout, role, value));
      this.lastSend = this.now();
      steps -= value;
    }
  }

  /** Sends the whole units, split to fit i16, and returns the fractions left. */
  private sendMotion(
    socket: SocketLike,
    encode: (dx: number, dy: number) => ArrayBuffer,
    x: number,
    y: number,
  ): [number, number] {
    let wholeX = Math.trunc(x);
    let wholeY = Math.trunc(y);
    const rest: [number, number] = [x - wholeX, y - wholeY];
    while (wholeX !== 0 || wholeY !== 0) {
      const dx = Math.max(-32768, Math.min(32767, wholeX));
      const dy = Math.max(-32768, Math.min(32767, wholeY));
      socket.send(encode(dx, dy));
      this.lastSend = this.now();
      wholeX -= dx;
      wholeY -= dy;
    }
    return rest;
  }
}

export interface LinkEvents {
  /** Text to show the user; empty while connected. */
  status(text: string): void;
  config(config: ClientConfig): void;
  /** The PC wants to send video. */
  offer(offer: Offer): void;
  closed(): void;
  /** How large the picture of a second monitor can be here. */
  size(): { width: number; height: number };
}

const CONNECTING = '接続中…';
const BUSY = '別の端末が接続中です';
const RESCAN = 'QRコードを読み取り直してください';

export class Connection {
  private current: SocketLike | null = null;
  private retryTimer: ReturnType<typeof setTimeout> | undefined;
  private watchdog: ReturnType<typeof setTimeout> | undefined;
  private delay = linkTuning.retryMinMs;
  private lastHeard = 0;
  private attemptStarted = 0;
  /** Counts auth checks, so an abandoned one is ignored when it answers. */
  private attempt = 0;
  private stopped = false;
  /** The PC has been told the size of the picture over this socket. */
  private sized = false;
  /** The page is hidden: nothing is opened until it is shown again. */
  private asleep = false;

  constructor(
    private query: string,
    private open: (path: string) => SocketLike,
    private auth: (path: string) => Promise<number>,
    private events: LinkEvents,
    private hidden: () => boolean = () => false,
  ) {}

  /** The socket, only while it can carry frames. */
  get socket(): SocketLike | null {
    return this.current?.readyState === OPEN ? this.current : null;
  }

  /** For what is rare, unlike the frames of `Sender`. */
  sendText(text: string): void {
    this.socket?.send(text);
  }

  start(): void {
    this.events.status(CONNECTING);
    if (this.hidden()) this.asleep = true;
    else this.connect();
  }

  /** The page is going out of sight: close at once, so the PC releases all input. */
  suspend(): void {
    this.asleep = true;
    this.attempt++;
    clearTimeout(this.retryTimer);
    this.retryTimer = undefined;
    if (this.current) this.drop();
    else this.events.closed();
  }

  /** The page is visible or online again: stop waiting. */
  wake(): void {
    if (this.stopped || this.hidden()) return;
    const now = Date.now();
    const stale =
      this.asleep ||
      (this.socket
        ? now - this.lastHeard >= linkTuning.silenceMs
        : this.retryTimer !== undefined || now - this.attemptStarted > linkTuning.staleAttemptMs);
    if (!stale) return;
    this.asleep = false;
    this.drop();
    this.delay = linkTuning.retryMinMs;
    void this.retry();
  }

  private connect(): void {
    this.attemptStarted = Date.now();
    const socket = this.open(`/ws?${this.query}`);
    this.current = socket;
    this.sized = false;
    socket.binaryType = 'arraybuffer';
    socket.onopen = () => {
      this.delay = linkTuning.retryMinMs;
      this.lastHeard = Date.now();
      this.events.status('');
      this.watch();
    };
    socket.onmessage = ({ data }: MessageEvent) => this.receive(socket, data);
    socket.onclose = () => this.drop();
    this.watch();
  }

  private receive(socket: SocketLike, data: unknown): void {
    if (typeof data === 'string') {
      const config = parseConfig(data);
      if (config) {
        if (!this.sized) {
          this.sized = true;
          const { width, height } = this.events.size();
          socket.send(encodeView(width, height));
        }
        return this.events.config(config);
      }
      const offer = parseOffer(data);
      if (offer) this.events.offer(offer);
    } else if (data instanceof ArrayBuffer && isPing(data)) {
      socket.send(data);
      this.lastHeard = Date.now();
      this.watch();
    }
  }

  private watch(): void {
    clearTimeout(this.watchdog);
    this.watchdog = setTimeout(() => this.drop(), linkTuning.silenceMs);
  }

  /** Abandons the socket without waiting for a close handshake that may never end. */
  private drop(): void {
    const socket = this.current;
    if (!socket) return;
    this.current = null;
    clearTimeout(this.watchdog);
    socket.onopen = socket.onclose = socket.onmessage = null;
    socket.close();
    this.events.closed();
    this.events.status(CONNECTING);
    if (!this.asleep) this.scheduleRetry();
  }

  private scheduleRetry(): void {
    this.retryTimer = setTimeout(() => void this.retry(), this.delay);
    this.delay = Math.min(this.delay * 2, linkTuning.retryMaxMs);
  }

  private async retry(): Promise<void> {
    clearTimeout(this.retryTimer);
    this.retryTimer = undefined;
    const attempt = ++this.attempt;
    this.attemptStarted = Date.now();
    let code: number | undefined;
    try {
      code = await this.auth(`/auth?${this.query}`);
    } catch {
      // Unreachable for now; the socket attempt will tell.
    }
    if (attempt !== this.attempt) return;
    if (code === 401) {
      this.stopped = true;
      this.events.status(RESCAN);
    } else if (code === 409) {
      this.events.status(BUSY);
      this.delay = linkTuning.retryMaxMs;
      this.scheduleRetry();
    } else {
      this.events.status(CONNECTING);
      this.connect();
    }
  }
}

export async function checkAuth(path: string, request: typeof fetch = fetch): Promise<number> {
  // AbortSignal.timeout is missing before Chrome 103.
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), linkTuning.silenceMs);
  try {
    return (await request(path, { cache: 'no-store', signal: abort.signal })).status;
  } finally {
    clearTimeout(timer);
  }
}

/** A random id kept per tab, so a reload takes over its own old connection. */
export function clientId(
  storage: Pick<Storage, 'getItem' | 'setItem'>,
  random: (bytes: Uint8Array<ArrayBuffer>) => unknown,
): string {
  const key = 'pocketpad.clientId';
  let id = storage.getItem(key);
  if (!id) {
    const bytes = new Uint8Array(16);
    random(bytes);
    id = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
    storage.setItem(key, id);
  }
  return id;
}
