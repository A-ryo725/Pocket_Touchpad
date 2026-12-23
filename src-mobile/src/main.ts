import { ButtonArbiter } from './buttons';
import { Connection, Sender, checkAuth, clientId } from './connection';
import { ButtonState, type ClientConfig } from './protocol';
import { TouchpadMachine, defaultTuning } from './touchpad';
import { createUi } from './ui';

let config: ClientConfig | undefined;

const token = new URLSearchParams(location.search).get('t') ?? '';
const id = clientId(sessionStorage, (bytes) => crypto.getRandomValues(bytes));

const link = new Connection(
  `t=${encodeURIComponent(token)}&c=${id}`,
  (path) => new WebSocket(`ws://${location.host}${path}`),
  checkAuth,
  {
    status: (text) => ui.status(text),
    config(next) {
      config = next;
      machine.setOptions(next);
      ui.apply(next);
      lockOrientation();
    },
    closed() {
      machine.reset();
      sender.clear();
      arbiter.clear();
      ui.reset();
    },
  },
);

const sender = new Sender(
  () => link.socket,
  () => performance.now(),
  (callback) => requestAnimationFrame(callback),
);

const arbiter = new ButtonArbiter((button, state) => sender.button(button, state));

function vibrate() {
  if (config?.haptics && link.socket) navigator.vibrate?.(defaultTuning.vibrateMs);
}

const machine = new TouchpadMachine({
  move: (dx, dy) => sender.move(dx, dy),
  scroll: (dx, dy) => sender.scroll(dx, dy),
  button(button, state) {
    arbiter.set('pad', button, state);
    if (state !== ButtonState.Up) vibrate();
  },
  dragStart: vibrate,
});

const ui = createUi({
  shortcut(shortcutId) {
    machine.stopInertia();
    sender.shortcut(shortcutId);
    vibrate();
  },
  press(button) {
    machine.stopInertia();
    arbiter.set('zone', button, ButtonState.Down);
    vibrate();
  },
  release: (button) => arbiter.set('zone', button, ButtonState.Up),
});

// A timer rather than animation frames: a pending button Up must still go out
// when the page has just been hidden.
let ticking = false;
function pump() {
  if (ticking || !machine.needsTick()) return;
  ticking = true;
  setTimeout(() => {
    ticking = false;
    machine.tick(performance.now());
    pump();
  }, defaultTuning.tickMs);
}

const pad = document.getElementById('pad')!;
pad.addEventListener('pointerdown', (e) => {
  pad.setPointerCapture(e.pointerId);
  machine.down(e.pointerId, e.clientX, e.clientY, performance.now());
  pump();
});
pad.addEventListener('pointermove', (e) => {
  machine.move(e.pointerId, e.clientX, e.clientY, performance.now());
});
pad.addEventListener('pointerup', (e) => {
  machine.up(e.pointerId, performance.now());
  pump();
});
pad.addEventListener('pointercancel', (e) => {
  machine.cancel(e.pointerId, performance.now());
  pump();
});

function lockOrientation() {
  if (!document.fullscreenElement) return;
  const orientation = screen.orientation as ScreenOrientation & {
    lock?(to: string): Promise<void>;
  };
  const wanted = config?.orientation ?? 'auto';
  try {
    if (wanted === 'auto') orientation.unlock();
    else orientation.lock?.(wanted).catch(() => {});
  } catch {
    // Not supported here.
  }
}

addEventListener('pointerup', async () => {
  if (!document.fullscreenEnabled || document.fullscreenElement) return;
  try {
    await document.documentElement.requestFullscreen({ navigationUI: 'hide' });
  } catch {
    return;
  }
  lockOrientation();
});

for (const type of ['touchstart', 'touchmove', 'gesturestart', 'contextmenu']) {
  // Touches that arrive while the browser is busy cannot be cancelled.
  document.addEventListener(type, (e) => e.cancelable && e.preventDefault(), { passive: false });
}

document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') link.wake();
});
addEventListener('online', () => link.wake());
addEventListener('pageshow', () => link.wake());

link.start();
