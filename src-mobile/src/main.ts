import { ButtonArbiter } from './buttons';
import { Connection, Sender, checkAuth, clientId } from './connection';
import { lostLiftCheck } from './lifts';
import { createPalmFilter } from './palm';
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
      // The PC has let go of everything. Nothing that is still under way here
      // may be sent, now or after it resumes.
      if (next.paused) {
        lostLifts.clear();
        sender.clear();
        arbiter.clear();
      }
      machine.setOptions(next);
      palms.setMode(next.palmRejection);
      ui.apply(next);
      lockOrientation();
    },
    closed() {
      lostLifts.clear();
      machine.reset();
      sender.clear();
      arbiter.clear();
      ui.reset();
    },
  },
  () => document.visibilityState === 'hidden',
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
  pinch: (ratio) => sender.pinch(ratio),
  gesture(id) {
    sender.gesture(id);
    vibrate();
  },
  button(button, state) {
    if (arbiter.set('pad', button, state) && state !== ButtonState.Up) vibrate();
  },
  dragStart: vibrate,
  buttonHeld: () => arbiter.holds('zone'),
});

const ui = createUi({
  shortcut(shortcutId) {
    machine.stopInertia();
    sender.shortcut(shortcutId);
    vibrate();
  },
  press(button) {
    machine.stopInertia();
    if (arbiter.set('zone', button, ButtonState.Down)) vibrate();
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

/** A touch that has turned out to be a palm lets go of whatever it was doing. */
const palms = createPalmFilter((pointerId) => {
  machine.cancel(pointerId, performance.now());
  ui.lift(pointerId);
  pump();
}, screen);

// Ahead of the pad's and the buttons' own listeners, which never hear of a touch
// that lands as a palm; what follows from it they do not know, and ignore.
addEventListener('pointerdown', (e) => palms.down(e) || e.stopPropagation(), true);
addEventListener('pointermove', (e) => palms.move(e), true);
addEventListener('pointerup', (e) => palms.up(e), true);
addEventListener('pointercancel', (e) => palms.up(e), true);
for (const type of ['touchstart', 'touchmove'] as const) {
  addEventListener(type, (e) => palms.touch(e.changedTouches), { capture: true, passive: true });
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
  machine.up(e.pointerId, performance.now(), e.clientX, e.clientY);
  pump();
});
pad.addEventListener('pointercancel', (e) => {
  machine.cancel(e.pointerId, performance.now());
  pump();
});

const lostLifts = lostLiftCheck(
  [() => machine.snapshot(), () => ui.snapshot()],
  defaultTuning.lostLiftMs,
);
for (const type of ['touchend', 'touchcancel'] as const) {
  addEventListener(type, (e) => {
    if (palms.touchesEnded(e.changedTouches, e.touches)) lostLifts.touchesEnded();
  });
}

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
  // Element fullscreen on WebKit has an exit gesture and overlay that fight a touchpad.
  if ('ongesturestart' in window) return;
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

// A hidden page lets go of the PC at once. wake() does nothing while still hidden.
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'hidden') link.suspend();
  else link.wake();
});
addEventListener('pagehide', () => link.suspend());
addEventListener('online', () => link.wake());
addEventListener('pageshow', () => link.wake());

link.start();
