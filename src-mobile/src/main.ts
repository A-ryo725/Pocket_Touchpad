import { createBackground } from './background';
import { ButtonArbiter } from './buttons';
import { Connection, Sender, checkAuth, clientId } from './connection';
import { createDeck } from './deck';
import { retry } from './face';
import { lostLiftCheck } from './lifts';
import { createPalmFilter } from './palm';
import { createPen } from './pen';
import { ButtonState, type ClientConfig } from './protocol';
import { createScreen } from './screen';
import { createTouch } from './touch';
import { TouchpadMachine, defaultTuning } from './touchpad';
import { createUi } from './ui';
import { goesFullscreen, viewSize } from './view';

let config: ClientConfig | undefined;
/** A connection has closed since the last config, and images may have gone with it. */
let dropped = false;

const token = new URLSearchParams(location.search).get('t') ?? '';
const id = clientId(sessionStorage, (bytes) => crypto.getRandomValues(bytes));

const link = new Connection(
  `t=${encodeURIComponent(token)}&c=${id}`,
  (path) => new WebSocket(`ws://${location.host}${path}`),
  checkAuth,
  {
    status: (text) => ui.status(text),
    config(next) {
      const switched = next.mode !== (config?.mode ?? 'touchpad');
      config = next;
      // The PC has let go of everything. Nothing that is still under way here
      // may be sent, now or after it resumes.
      if (next.paused || switched) {
        lostLifts.clear();
        lostPenLift.clear();
        // But what was sent just before it let go may have reached it after, and
        // been taken. These arrive behind that: the pen is said to be away, the
        // fingers are cancelled and the buttons let go, which the PC ignores
        // where nothing is.
        sender.penAway();
        touch.cancelAll();
        arbiter.releaseAll();
        deck.letGo();
        pen.reset();
      }
      if (switched) machine.reset();
      pen.setMode(next.mode);
      machine.setOptions(next);
      palms.setMode(next.palmRejection);
      ui.apply(next);
      deck.apply(next);
      background.apply(next);
      // Not with every config: a slider on the PC would ask for a missing file again and again.
      if (dropped) {
        retry();
        background.retry();
      }
      dropped = false;
      if (!next.screen) screenView.stop();
      lockOrientation();
    },
    offer: (offer) => void screenView.offer(offer),
    size() {
      const page = document.documentElement;
      // Named in style.css, as `env()` cannot be read from here.
      const style = getComputedStyle(page);
      const safe = (edge: string) => parseFloat(style.getPropertyValue(`--safe-${edge}`)) || 0;
      return viewSize(
        screen,
        { width: page.clientWidth, height: page.clientHeight },
        { width: safe('left') + safe('right'), height: safe('top') + safe('bottom') },
        goesFullscreen(window, document),
      );
    },
    closed() {
      dropped = true;
      screenView.stop();
      lostLifts.clear();
      lostPenLift.clear();
      machine.reset();
      pen.reset();
      touch.reset();
      sender.clear();
      arbiter.clear();
      ui.reset();
      deck.reset();
    },
  },
  () => document.visibilityState === 'hidden',
);

const screenView = createScreen(document.querySelector('video')!, (text) => link.sendText(text));
const background = createBackground(document.getElementById('background')!);

const sender = new Sender(
  () => link.socket,
  () => performance.now(),
  (callback) => requestAnimationFrame(callback),
);

const arbiter = new ButtonArbiter((button, state) => sender.button(button, state));

const machine = new TouchpadMachine({
  move: (dx, dy) => sender.move(dx, dy),
  scroll: (dx, dy) => sender.scroll(dx, dy),
  pinch: (ratio) => sender.pinch(ratio),
  gesture: (id) => sender.gesture(id),
  button: (button, state) => arbiter.set('pad', button, state),
  buttonHeld: () => arbiter.holds('zone'),
});

const ui = createUi({
  shortcut(shortcutId) {
    machine.stopInertia();
    sender.shortcut(shortcutId);
  },
  press(button) {
    machine.stopInertia();
    arbiter.set('zone', button, ButtonState.Down);
  },
  release: (button) => arbiter.set('zone', button, ButtonState.Up),
});

const deck = createDeck({
  button: (layout, slot, down) => sender.deckButton(layout, slot, down),
  dial: (layout, role, steps) => sender.dial(layout, role, steps),
  dialCenter: (layout) => sender.dialCenter(layout),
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
  deck.lift(pointerId);
  touch.cancel(pointerId);
  pump();
}, screen);

const pad = document.getElementById('pad')!;
const sheet = document.getElementById('sheet')!;
/** Where the picture of the PC's screen is, to the pen and to fingers. */
const picture = () => sheet.getBoundingClientRect();
const pen = createPen(picture, (phase, x, y, pressure) => {
  if (!config?.paused) sender.pen(phase, x, y, pressure);
});
// Nothing is taken down while the PC is paused, and what was down is cancelled
// when it pauses, which must get through: so no check of that here.
const touch = createTouch(picture, (id, phase, x, y) => sender.touch(id, phase, x, y));

// In pen mode nothing below hears of a finger.
for (const type of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel'] as const) {
  addEventListener(type, (e) => pen.blocks(e) && e.stopPropagation(), true);
}

// Ahead of the pad's and the buttons' own listeners, which never hear of a touch
// that lands as a palm; what follows from it they do not know, and ignore.
addEventListener('pointerdown', (e) => palms.down(e) || e.stopPropagation(), true);
addEventListener('pointermove', (e) => palms.move(e), true);
addEventListener('pointerup', (e) => palms.up(e), true);
addEventListener('pointercancel', (e) => palms.up(e), true);
for (const type of ['touchstart', 'touchmove'] as const) {
  addEventListener(type, (e) => palms.touch(e.changedTouches), { capture: true, passive: true });
}

/**
 * Whether the PC would hear of something landing now. What it would not is not
 * taken down at all, or its later moves would be sent from the middle.
 */
const reaches = () => !config?.paused && link.socket !== null;

// A pen is the pen wherever there is a picture to draw on. Fingers touch that
// picture on a second monitor, and move the cursor otherwise.
pad.addEventListener('pointerdown', (e) => {
  pad.setPointerCapture(e.pointerId);
  if (pen.takes(e)) {
    if (reaches()) pen.down(e);
    return;
  }
  if (config?.mode === 'monitor') {
    if (reaches()) touch.down(e);
    return;
  }
  machine.down(e.pointerId, e.clientX, e.clientY, performance.now());
  pump();
});
pad.addEventListener('pointermove', (e) => {
  if (pen.takes(e)) return pen.move(e);
  if (config?.mode === 'monitor') return touch.move(e);
  machine.move(e.pointerId, e.clientX, e.clientY, performance.now());
});
pad.addEventListener('pointerup', (e) => {
  if (pen.takes(e)) return pen.up(e);
  if (config?.mode === 'monitor') return touch.up(e);
  machine.up(e.pointerId, performance.now(), e.clientX, e.clientY);
  pump();
});
pad.addEventListener('pointercancel', (e) => {
  if (pen.takes(e)) return pen.leave(e);
  if (config?.mode === 'monitor') return touch.cancel(e.pointerId);
  machine.cancel(e.pointerId, performance.now());
  pump();
});
// A finger leaves as well, which must not take the pen away.
pad.addEventListener('pointerleave', (e) => {
  if (pen.takes(e)) pen.leave(e);
});

const lostLifts = lostLiftCheck(
  [() => machine.snapshot(), () => ui.snapshot(), () => deck.snapshot(), touch.snapshot],
  defaultTuning.lostLiftMs,
);
// Apart, as a pen may lift while the hand rests, and the hand while the pen draws.
const lostPenLift = lostLiftCheck([pen.snapshot], defaultTuning.lostLiftMs);
for (const type of ['touchend', 'touchcancel'] as const) {
  addEventListener(type, (e) => {
    const over = palms.touchesEnded(e.changedTouches, e.touches);
    const penLifted = [...e.changedTouches].some((t) => pen.isTouch(t));
    if (penLifted) lostPenLift.touchesEnded();
    // On a pen tablet the hand is left out of it, and only the pen says.
    if (config?.mode === 'pen' ? penLifted : over) lostLifts.touchesEnded();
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

// Capturing, as a finger in pen mode gets no further but may do this.
addEventListener('pointerup', async () => {
  screenView.touched();
  if (!goesFullscreen(window, document) || document.fullscreenElement) return;
  try {
    await document.documentElement.requestFullscreen({ navigationUI: 'hide' });
  } catch {
    return;
  }
  lockOrientation();
}, true);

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
