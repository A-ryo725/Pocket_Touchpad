// End to end: a Chromium of phone and tablet sizes drives the page served by dev_server with
// real touch events, and the input calls dev_server prints are checked.
// Needs `pnpm build:web` and a globally installed Playwright with Chromium.
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { networkInterfaces } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

// One step sits out the 10s the PC keeps an extra monitor for a lost tablet.
const TIME_LIMIT_MS = 75_000;
const WAIT_MS = 5_000;
const CLOSE_MS = 5_000;
/** The phone is dropped after 2s of silence, which would release as well. */
const RELEASE_AT_ONCE_MS = 1000;

const primary = process.platform === 'darwin' ? 'MetaLeft' : 'ControlLeft';
const meta = 'MetaLeft';
/** What three fingers do by default: [modifier, key], or the key alone. */
const SWIPES =
  process.platform === 'darwin'
    ? { up: ['ControlLeft', 'ArrowUp'], down: ['F11'], side: [meta, 'Tab'] }
    : { up: [meta, 'Tab'], down: [meta, 'KeyD'], side: ['AltLeft', 'Tab'] };
const pressed = (keys) => [
  ...keys.map((key) => `key ${key} down`),
  ...keys.toReversed().map((key) => `key ${key} up`),
];
const COPY = [`key ${primary} down`, 'key KeyC down', 'key KeyC up', `key ${primary} up`];
const LABELS = [
  'コピー',
  '貼り付け',
  '元に戻す',
  '戻る',
  '進む',
  '次のタブ',
  'アプリ切替',
  'デスクトップ',
  '音量＋',
  '音量−',
  '再生/停止',
];

const require = createRequire(import.meta.url);
let chromium;
try {
  ({ chromium } = require('playwright'));
} catch {
  console.error('Playwright が見つかりません。グローバルに入れて NODE_PATH を通してください。');
  process.exit(1);
}

/** A phone opens the page by LAN address, so the page is not a secure context. */
function lanAddress() {
  const found = Object.values(networkInterfaces())
    .flat()
    .find((i) => i.family === 'IPv4' && !i.internal && !i.address.startsWith('169.254.'));
  assert.ok(found, 'LAN の IPv4 アドレスがありません');
  return found.address;
}

function buildServer() {
  const crate = fileURLToPath(new URL('../src-tauri', import.meta.url));
  const built = spawnSync('cargo', ['build', '--example', 'dev_server'], {
    cwd: crate,
    stdio: 'inherit',
  });
  assert.equal(built.status, 0, 'dev_server をビルドできません');
  const target = resolve(crate, process.env.CARGO_TARGET_DIR ?? 'target');
  const name = process.platform === 'win32' ? 'dev_server.exe' : 'dev_server';
  return join(target, 'debug', 'examples', name);
}

/** Resolves once `check` returns something other than undefined. */
async function until(check, what, ms = WAIT_MS) {
  const end = performance.now() + ms;
  for (;;) {
    const found = check();
    if (found !== undefined) return found;
    assert.ok(performance.now() < end, `timed out waiting for ${what}`);
    await sleep(5);
  }
}

const children = [];
process.on('exit', () => children.forEach((child) => child.kill()));
// Without a handler these signals skip 'exit' and would leave the servers behind.
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => process.exit(1));

async function startServer(binary, host, flags) {
  const child = spawn(binary, ['--port', '0', '--host', host, ...flags], {
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  children.push(child);
  const lines = [];
  createInterface({ input: child.stdout }).on('line', (text) => {
    lines.push({ text, at: performance.now() });
  });
  const url = await until(() => lines[0]?.text.match(/^URL (.+)$/)?.[1], 'the URL line');
  return {
    url,
    lines,
    /** Types a line into dev_server, which pauses and resumes on it. */
    tell: (command) => child.stdin.write(`${command}\n`),
    mark: () => lines.length,
    since: (from) => lines.slice(from).map((l) => l.text),
    /** Index of the first line from `from` on that matches. */
    wait(from, match, what, ms) {
      const test = typeof match === 'string' ? (text) => text === match : match;
      return until(
        () => {
          const at = lines.findIndex((l, i) => i >= from && test(l.text));
          return at < 0 ? undefined : at;
        },
        what ?? `"${match}"`,
        ms,
      );
    },
  };
}

const isMove = (text) => text.startsWith('move ');
const isScroll = (text) => text.startsWith('scroll ');
const isZoom = (text) => text.startsWith('zoom ');
const others = (lines, skip) => lines.filter((text) => !skip(text));

function total(lines, kind) {
  return lines
    .filter((text) => text.startsWith(`${kind} `))
    .map((text) => text.split(' ').slice(1).map(Number))
    .reduce(([x, y], [dx, dy]) => [x + dx, y + dy], [0, 0]);
}

async function newContext(browser, size = { width: 390, height: 760 }, screen = size) {
  const context = await browser.newContext({
    viewport: size,
    screen,
    hasTouch: true,
    isMobile: true,
    colorScheme: 'dark',
  });
  // Lets a step keep the PC's word from the page for a while, so that what the
  // page sends meanwhile is as sent before it heard. Pings are not text.
  await context.addInitScript(() => {
    window.held = null;
    window.WebSocket = class extends WebSocket {
      set onmessage(handle) {
        super.onmessage =
          handle &&
          ((event) => {
            if (typeof event.data !== 'string') return handle(event);
            if (window.held) window.held.push({ text: event.data, hear: () => handle(event) });
            else handle(event);
          });
      }
    };
  });
  return context;
}

/**
 * An iPad Air 4 in Safari, held one way: no fullscreen there, so the browser's
 * bars stay and take 74px of the screen's height.
 */
async function openIpad(browser, url, held) {
  const [viewport, screen] =
    held === 'wide'
      ? [{ width: 1180, height: 746 }, { width: 1180, height: 820 }]
      : [{ width: 820, height: 1106 }, { width: 820, height: 1180 }];
  const context = await newContext(browser, viewport, screen);
  // The page tells WebKit by its gesture events.
  await context.addInitScript(() => (window.ongesturestart = null));
  return openPhone(context, url);
}

/** The sizes of screen the page has told the PC, once there are `count`. */
const viewsSent = (phone, count) =>
  until(() => {
    const views = phone.sent
      .filter((frame) => typeof frame === 'string' && frame.includes('"type":"view"'))
      .map((frame) => JSON.parse(frame))
      .map(({ width, height }) => ({ width, height }));
    return views.length >= count ? views : undefined;
  }, `${count} sizes of screen`);

/** A new tab in `context`, which is a phone of its own to the PC. */
async function openPhone(context, url) {
  const page = await context.newPage();
  const phone = { page, context, sockets: [], sent: [], received: [], errors: [] };
  page.on('pageerror', (error) => phone.errors.push(String(error)));
  page.on('websocket', (socket) => {
    phone.sockets.push(socket);
    socket.on('framesent', ({ payload }) => phone.sent.push(payload));
    socket.on('framereceived', ({ payload }) => phone.received.push(payload));
  });
  await page.goto(url);
  const cdp = await context.newCDPSession(page);

  /**
   * Points are [x, y, id] or, for a contact of another size, [x, y, id, radius].
   * `touchEnd` lifts the fingers it names, or all.
   */
  phone.touch = (type, ...points) =>
    cdp.send('Input.dispatchTouchEvent', {
      type,
      touchPoints: points.map(([x, y, id, radius]) => ({
        x,
        y,
        id,
        ...(radius && { radiusX: radius, radiusY: radius }),
      })),
    });
  phone.start = (...points) => phone.touch('touchStart', ...points);
  phone.move = (...points) => phone.touch('touchMove', ...points);
  phone.end = (...points) => phone.touch('touchEnd', ...points);
  phone.tap = async (...points) => {
    await phone.start(...points);
    await phone.end();
  };
  /**
   * A tap followed by a finger that stays down. A tap releases after 180ms, so
   * the lift and the second touch are sent without waiting in between.
   */
  phone.tapAndHold = async (point) => {
    await phone.start(point);
    await Promise.all([phone.end(), phone.start(point)]);
  };
  /** One finger sliding right in 10px steps; it stays down. */
  phone.slide = async ([x, y, id], steps) => {
    for (let i = 1; i <= steps; i++) await phone.move([x + i * 10, y, id]);
  };
  phone.center = async (selector) => {
    const box = await page.locator(selector).boundingBox();
    assert.ok(box, `${selector} is not on the screen`);
    return [box.x + box.width / 2, box.y + box.height / 2, 9];
  };
  /** A headless page is never really hidden, so its visibility is faked. */
  phone.setHidden = (hidden) =>
    page.evaluate((hidden) => {
      Object.defineProperty(document, 'visibilityState', {
        configurable: true,
        get: () => (hidden ? 'hidden' : 'visible'),
      });
      document.dispatchEvent(new Event('visibilitychange'));
    }, hidden);
  /** The next pointerup never reaches the page's handlers. */
  phone.loseNextLift = () =>
    page.evaluate(() =>
      addEventListener('pointerup', (event) => event.stopImmediatePropagation(), {
        capture: true,
        once: true,
      }),
    );
  /** Keeps what the PC says from the page, until `letThrough`. */
  phone.holdBack = () => page.evaluate(() => (window.held = []));
  phone.letThrough = () =>
    page.evaluate(() => {
      const waiting = window.held;
      window.held = null;
      for (const { hear } of waiting) hear();
    });
  /** Has dev_server do something, and waits for the config that is held back. */
  phone.tellUnheard = async (server, command) => {
    const configs = () =>
      page.evaluate(
        () => window.held.filter(({ text }) => text.includes('"type":"config"')).length,
      );
    const before = await configs();
    server.tell(command);
    for (let waited = 0; (await configs()) === before; waited += 10) {
      assert.ok(waited < WAIT_MS, `no config after ${command}`);
      await sleep(10);
    }
  };
  phone.status = (text) =>
    page.waitForFunction(
      (wanted) => document.getElementById('status').textContent === wanted,
      text,
      { timeout: WAIT_MS },
    );
  phone.controls = () =>
    page.evaluate(() =>
      [...document.querySelectorAll('button, input, select, textarea, a, dialog, [role=button]')]
        .filter((element) => element.checkVisibility())
        .map((element) => element.textContent),
    );
  return phone;
}

async function main(browser, binary, host) {
  const server = await startServer(binary, host, ['--show-buttons', '--show-bar', '--ignore-palms']);
  const phone = await openPhone(await newContext(browser), server.url);
  const pad = [80, 300, 1];
  const [x, y] = pad;

  async function connected() {
    await phone.status('');
    await phone.page.locator('#bar button').first().waitFor();
  }

  /**
   * Presses the copy shortcut and returns what was printed before it. Frames
   * arrive in order, so nothing sent earlier can still be on the way.
   */
  async function settle(from, by = phone, of = server) {
    await by.tap(await by.center('#bar button >> nth=0'));
    const end = await of.wait(from, COPY[3], 'the copy shortcut');
    const printed = of.since(from).slice(0, end - from + 1);
    assert.deepEqual(printed.slice(-COPY.length), COPY);
    return printed.slice(0, -COPY.length);
  }

  async function step(name, run, watched = server) {
    const from = watched.mark();
    try {
      await run(from);
    } catch (error) {
      console.error(`FAIL - ${name}\n  dev_server printed: ${JSON.stringify(watched.since(from))}`);
      throw error;
    }
    console.log(`ok - ${name}`);
  }

  await step('connects in an insecure context', async () => {
    await connected();
    assert.equal(await phone.page.evaluate(() => window.isSecureContext), false);
  });

  await step('the only controls are the shortcuts and click buttons', async () => {
    assert.deepEqual(await phone.controls(), [...LABELS, 'L', 'R']);
  });

  await step('one finger moves the cursor as soon as it passes 4px', async (from) => {
    await phone.start(pad);
    const moved = performance.now();
    await phone.move([x + 6, y, 1]);
    const first = await server.wait(from, isMove, 'a move while the finger has travelled 6px');
    // Waiting to rule out a tap (250ms) would show up here.
    const delay = server.lines[first].at - moved;
    assert.ok(delay < 200, `the first move took ${delay.toFixed(0)}ms`);
    await phone.slide([x + 6, y, 1], 8);
    await phone.end();
    const printed = await settle(from);
    assert.deepEqual(others(printed, isMove), []);
    const [dx, dy] = total(printed, 'move');
    // 86px of travel at gain 1.5 and the slowest to fastest acceleration.
    assert.ok(dx >= 100 && dx <= 220, `dx ${dx}`);
    assert.equal(dy, 0);
  });

  await step('tap clicks, releasing a moment later', async (from) => {
    await phone.tap(pad);
    const up = await server.wait(from, 'button left up');
    const down = await server.wait(from, 'button left down');
    const held = server.lines[up].at - server.lines[down].at;
    assert.ok(held >= 120, `released after ${held.toFixed(0)}ms`);
    assert.deepEqual(await settle(from), ['button left down', 'button left up']);
  });

  await step('tap-drag holds one Down, and drag lock keeps it', async (from) => {
    await phone.tapAndHold(pad);
    await phone.slide(pad, 5);
    await server.wait(from, isMove);
    await phone.end();
    // Longer than a tap's release (180ms), inside the drag lock (400ms).
    await sleep(250);
    const again = server.mark();
    await phone.start(pad);
    await phone.slide(pad, 5);
    await server.wait(again, isMove, 'a move after touching again');
    await phone.end();
    const lifted = performance.now();
    const up = await server.wait(from, 'button left up');
    const locked = server.lines[up].at - lifted;
    assert.ok(locked >= 300, `released ${locked.toFixed(0)}ms after the last lift`);
    const printed = await settle(from);
    assert.deepEqual(others(printed, isMove), ['button left down', 'button left up']);
    assert.equal(printed[0], 'button left down');
    assert.equal(printed.at(-1), 'button left up', 'every move is part of the drag');
  });

  await step('two-finger tap right-clicks', async (from) => {
    await phone.tap(pad, [x + 80, y, 2]);
    await server.wait(from, 'button right up');
    assert.deepEqual(await settle(from), ['button right down', 'button right up']);
  });

  await step('two fingers scroll, and the finger left behind moves nothing', async (from) => {
    const both = (dy) => [
      [x, y - dy, 1],
      [x + 80, y - dy, 2],
    ];
    await phone.start(...both(0));
    for (let dy = 10; dy <= 100; dy += 10) await phone.move(...both(dy));
    await server.wait(from, isScroll);
    // The fingers rest before lifting, so there is no speed to coast on.
    await sleep(150);
    // Finger 2 lifts; finger 1 carries on alone.
    await phone.end([x + 80, y - 100, 2]);
    await phone.slide([x, y - 100, 1], 6);
    await phone.end();
    const printed = await settle(from);
    assert.deepEqual(others(printed, isScroll), []);
    const [dx, dy] = total(printed, 'scroll');
    assert.equal(dx, 0);
    // Natural scrolling: fingers up is wheel down. 100px at 2.5 units per px,
    // up to 2.2x that with acceleration, which depends on how fast CDP ran.
    assert.ok(dy >= -555 && dy <= -245, `dy ${dy}`);
  });

  await step('a brief touch right after a short scroll clicks nothing', async (from) => {
    const both = (dy) => [
      [x, y - dy, 1],
      [x + 80, y - dy, 2],
    ];
    await phone.start(...both(0));
    for (const dy of [10, 20]) await phone.move(...both(dy));
    await server.wait(from, isScroll);
    // Rested, so there is no glide whose stopping would explain the silence.
    await sleep(150);
    await phone.end();
    await phone.tap(pad);
    assert.deepEqual(others(await settle(from), isScroll), []);
    // Past the guard after a scroll (300ms) a tap clicks again, and the next
    // step's taps are not covered by it.
    await sleep(350);
    const again = server.mark();
    await phone.tap(pad);
    await server.wait(again, 'button left up');
    assert.deepEqual(await settle(again), ['button left down', 'button left up']);
  });

  const pair = (dx) => [
    [x + dx, y, 1],
    [x + 80 + dx, y, 2],
  ];

  for (const [name, start, end, button] of [
    ['right goes back', 0, 96, 'back'],
    ['left goes forward', 96, 0, 'forward'],
  ]) {
    await step(`a quick two-finger swipe ${name}`, async (from) => {
      await phone.start(...pair(start));
      const by = (end - start) / 8;
      for (let i = 1; i <= 8; i++) await phone.move(...pair(start + by * i));
      await phone.end();
      await server.wait(from, `button ${button} up`);
      const printed = await settle(from);
      assert.deepEqual(others(printed, isScroll), [`button ${button} down`, `button ${button} up`]);
      assert.ok(printed.some(isScroll), 'no scroll during the swipe');
      // Past the guard after a scroll (300ms).
      await sleep(350);
    });
  }

  await step('a slow two-finger movement sideways only scrolls', async (from) => {
    await phone.start(...pair(0));
    for (let dx = 8; dx <= 96; dx += 8) {
      await sleep(40);
      await phone.move(...pair(dx));
    }
    await phone.end();
    await server.wait(from, isScroll);
    const printed = await settle(from);
    assert.deepEqual(others(printed, isScroll), []);
    assert.notEqual(total(printed, 'scroll')[0], 0);
    await sleep(350);
  });

  for (const [name, from_, to] of [
    ['apart zooms in', 80, 200],
    ['together zooms out', 200, 80],
  ]) {
    await step(`two fingers moving ${name}, a notch at a time`, async (from) => {
      const spread = (width) => [
        [195 - width / 2, y, 1],
        [195 + width / 2, y, 2],
      ];
      await phone.start(...spread(from_));
      for (let i = 1; i <= 8; i++) await phone.move(...spread(from_ + ((to - from_) / 8) * i));
      await phone.end();
      await server.wait(from, isZoom);
      const printed = await settle(from);
      // The two fingers are heard one at a time, so a little may scroll first.
      assert.deepEqual(
        others(printed, (l) => isZoom(l) || isScroll(l)),
        [],
      );
      const notches = printed.filter(isZoom).map((l) => Number(l.split(' ')[1]));
      const sign = Math.sign(to - from_);
      assert.ok(
        notches.every((n) => n === sign * 120),
        `notches ${notches}`,
      );
      // 2.5 times the spacing is 794 units, of which whole notches are sent.
      assert.ok(notches.length >= 5 && notches.length <= 7, `${notches.length} notches`);
      await sleep(350);
    });
  }

  await step('two fingers one above the other scroll without zooming', async (from) => {
    const both = (dy) => [
      [x + 80, y - dy, 1],
      [x + 80, y + 90 - dy, 2],
    ];
    await phone.start(...both(0));
    for (let dy = 10; dy <= 100; dy += 10) await phone.move(...both(dy));
    await sleep(150);
    await phone.end();
    await server.wait(from, isScroll);
    assert.deepEqual(others(await settle(from), isScroll), []);
    await sleep(350);
  });

  const three = (dx, dy) => [1, 2, 3].map((id) => [x * id + dx, y + dy, id]);

  for (const [name, dx, dy, keys] of [
    ['up', 0, -100, SWIPES.up],
    ['down', 0, 100, SWIPES.down],
    ['left', -70, 0, SWIPES.side],
    ['right', 70, 0, SWIPES.side],
  ]) {
    await step(`three fingers ${name} press their keys once`, async (from) => {
      await phone.start(...three(0, 0));
      for (let i = 1; i <= 8; i++) await phone.move(...three((dx / 8) * i, (dy / 8) * i));
      await phone.end();
      await server.wait(from, `key ${keys[0]} up`);
      assert.deepEqual(await settle(from), pressed(keys));
      await sleep(350);
    });
  }

  await step('a three-finger tap middle-clicks', async (from) => {
    await phone.tap(...three(0, 0));
    await server.wait(from, 'button middle up');
    assert.deepEqual(await settle(from), ['button middle down', 'button middle up']);
  });

  await step('the left button holds while another finger moves and taps', async (from) => {
    const left = await phone.center('#zone [data-button=left]');
    await phone.start(left);
    await server.wait(from, 'button left down');
    await phone.start(left, pad);
    for (let i = 1; i <= 5; i++) await phone.move(left, [x + i * 10, y, 1]);
    await server.wait(from, isMove);
    await phone.end([x + 50, y, 1]);
    // A tap of a button that is already held does nothing.
    await phone.start(left, [x, y, 3]);
    await phone.end([x, y, 3]);
    await phone.end();
    await server.wait(from, 'button left up');
    const printed = await settle(from);
    assert.deepEqual(others(printed, isMove), ['button left down', 'button left up']);
    assert.equal(printed[0], 'button left down');
    assert.equal(printed.at(-1), 'button left up');
  });

  await step('the right button clicks', async (from) => {
    await phone.tap(await phone.center('#zone [data-button=right]'));
    await server.wait(from, 'button right up');
    assert.deepEqual(await settle(from), ['button right down', 'button right up']);
  });

  await step('a shortcut presses its keys in order', async (from) => {
    const [modifier, key] =
      process.platform === 'darwin' ? [primary, 'BracketLeft'] : ['AltLeft', 'ArrowLeft'];
    await phone.tap(await phone.center(`#bar button:text-is("戻る")`));
    assert.deepEqual(await settle(from), [
      `key ${modifier} down`,
      `key ${key} down`,
      `key ${key} up`,
      `key ${modifier} up`,
    ]);
  });

  await step('pings are echoed and keep an idle phone connected', async () => {
    const isPing = (frame) => typeof frame !== 'string' && frame.length === 5 && frame[0] === 5;
    const before = phone.received.filter(isPing).length;
    // Six pings are 3s of silence from the user; the PC gives up after 2s.
    const pings = await until(() => {
      const found = phone.received.filter(isPing).slice(before, before + 6);
      return found.length === 6 ? found : undefined;
    }, 'six pings');
    await until(
      () => pings.every((ping) => phone.sent.some((f) => isPing(f) && f.equals(ping))) || undefined,
      'every ping to be echoed unchanged',
    );
    assert.equal(phone.sockets.length, 1, 'the connection was not reopened');
    assert.equal(phone.sockets[0].isClosed(), false);
    await phone.status('');
  });

  await step('a second phone is told the PC is in use', async (from) => {
    const other = await openPhone(await newContext(browser), server.url);
    await other.status('別の端末が接続中です');
    await other.tap(pad);
    assert.deepEqual(other.sent, []);
    assert.deepEqual(other.received, []);
    await other.context.close();
    // The first phone still has control.
    await phone.start(pad);
    await phone.slide(pad, 3);
    await phone.end();
    const printed = await settle(from);
    assert.deepEqual(others(printed, isMove), []);
    assert.ok(printed.length > 0, 'no move from the first phone');
  });

  await step('a pause drops everything until the resume, held fingers and all', async (from) => {
    // A frame a phone sends for input; a ping's echo starts with 5.
    const input = () => phone.sent.filter((f) => typeof f !== 'string' && f[0] !== 5).length;
    // In the middle of a drag.
    await phone.tapAndHold(pad);
    await phone.slide(pad, 5);
    await server.wait(from, isMove);
    server.tell('pause');
    await server.wait(from, 'button left up', 'the release on pausing', RELEASE_AT_ONCE_MS);
    await phone.status('一時停止中');
    assert.deepEqual(others(server.since(from), isMove), ['button left down', 'button left up']);
    const paused = server.mark();
    const sent = input();

    // The finger of the drag goes on, then lifts. New touches do nothing either.
    await phone.slide([x + 50, y, 1], 5);
    await phone.end();
    await phone.tap(pad);
    await phone.tap(pad, [x + 80, y, 2]);
    await phone.tap(await phone.center('#bar button >> nth=0'));
    await phone.tap(await phone.center('#zone [data-button=left]'));
    // This one stays down over the resume.
    await phone.start(pad);
    await phone.slide(pad, 3);
    // Past a ping, so the phone was not dropped for its silence.
    await sleep(700);
    assert.deepEqual(server.since(paused), []);
    assert.equal(input(), sent, 'the paused phone sent input');

    server.tell('resume');
    await phone.status('');
    await phone.slide([x + 30, y, 1], 5);
    await phone.end();
    await sleep(100);
    assert.deepEqual(server.since(paused), [], 'the finger held over the resume counted');
    assert.equal(input(), sent);

    // Lifted and back, everything works, the left button too.
    const again = server.mark();
    await phone.start(pad);
    await phone.slide(pad, 3);
    await phone.end();
    const moved = await settle(again);
    assert.deepEqual(others(moved, isMove), []);
    assert.ok(moved.length > 0, 'no move after the resume');
    const pressed = server.mark();
    await phone.tap(await phone.center('#zone [data-button=left]'));
    await server.wait(pressed, 'button left up');
    assert.deepEqual(await settle(pressed), ['button left down', 'button left up']);
    assert.equal(phone.sockets.length, 1, 'the connection was not reopened');
  });

  await step(
    'a button pressed before the phone hears of a pause and resume is let go once it does',
    async () => {
      const button = await phone.center('#zone [data-button=left]');
      for (const press of [() => phone.start(button), () => phone.tapAndHold(pad)]) {
        const since = server.mark();
        await phone.holdBack();
        await phone.tellUnheard(server, 'pause');
        await phone.tellUnheard(server, 'resume');
        // The PC takes it; the phone has yet to hear that it let go of everything.
        await press();
        await server.wait(since, 'button left down');
        // The finger is still down, so only the news can let go.
        await sleep(300);
        assert.deepEqual(server.since(since), ['button left down']);
        await phone.letThrough();
        await server.wait(since, 'button left up', 'the release on hearing of the pause');
        // Lifting now says nothing, as the phone has forgotten the press.
        await phone.end();
        await sleep(100);
        assert.deepEqual(server.since(since), ['button left down', 'button left up']);
      }
      const again = server.mark();
      await phone.tap(pad);
      await server.wait(again, 'button left up');
      assert.deepEqual(await settle(again), ['button left down', 'button left up']);
      assert.deepEqual(phone.errors, []);
    },
  );

  await step('reload reconnects', async (from) => {
    const sockets = phone.sockets.length;
    await phone.page.reload();
    await connected();
    assert.equal(phone.sockets.length, sockets + 1);
    await phone.start(pad);
    await phone.slide(pad, 3);
    await phone.end();
    const printed = await settle(from);
    assert.deepEqual(others(printed, isMove), []);
    assert.ok(printed.length > 0, 'no move after the reload');
  });

  await step('a lost pointerup is cleaned up once no finger is left', async (from) => {
    await phone.loseNextLift();
    await phone.start(await phone.center('#zone [data-button=left]'));
    await server.wait(from, 'button left down');
    await phone.end();
    await server.wait(from, 'button left up', 'the release of the lost button');
    await phone.loseNextLift();
    await phone.tap(pad);
    // Past the wait for a late pointerup (50ms). A finger left over would then
    // turn this into a two-finger scroll.
    await sleep(150);
    await phone.start(pad);
    await phone.slide(pad, 3);
    await phone.end();
    const printed = await settle(from);
    assert.deepEqual(others(printed, isMove), ['button left down', 'button left up']);
    assert.ok(printed.some(isMove), 'no move after the lost lift');
  });

  await step('hiding the page releases a held button and frees the PC', async (from) => {
    await phone.start(await phone.center('#zone [data-button=left]'));
    await server.wait(from, 'button left down');
    await phone.setHidden(true);
    await server.wait(from, 'button left up', 'the release after hiding', RELEASE_AT_ONCE_MS);
    await phone.end();
    const sockets = phone.sockets.length;
    const other = await openPhone(phone.context, server.url);
    await other.status('');
    // Longer than the first retry (250ms).
    await sleep(500);
    assert.equal(phone.sockets.length, sockets, 'the hidden page reconnected');
    await other.page.close();
    await phone.setHidden(false);
    await connected();
    assert.equal(phone.sockets.length, sockets + 1);
    assert.deepEqual(await settle(from), ['button left down', 'button left up']);
  });

  await step('closing the page mid-drag releases the button', async (from) => {
    assert.deepEqual(phone.errors, []);
    await phone.tapAndHold(pad);
    await phone.slide(pad, 5);
    await server.wait(from, isMove);
    // Past every release timer of the phone: the button stays down by itself.
    await sleep(600);
    assert.deepEqual(others(server.since(from), isMove), ['button left down']);
    await phone.page.close();
    await server.wait(from, 'button left up', 'the release after closing', RELEASE_AT_ONCE_MS);
    assert.deepEqual(others(server.since(from), isMove), ['button left down', 'button left up']);
  });

  /** A screen of another size, which has the main server to itself. */
  async function screenOf(size, of = server, init) {
    const context = await newContext(browser, size);
    if (init) await context.addInitScript(init);
    const other = await openPhone(context, of.url);
    await other.status('');
    await other.page.locator('#bar button').first().waitFor();
    return other;
  }

  /** Where the parts of the page are, and what of them does not fit. */
  const layout = ({ page }) =>
    page.evaluate(() => {
      const box = (element) => element.getBoundingClientRect().toJSON();
      const [pad, bar, zone] = ['pad', 'bar', 'zone'].map((id) => document.getElementById(id));
      const keys = [...bar.children];
      const root = document.documentElement;
      return {
        pad: box(pad),
        bar: box(bar),
        zone: box(zone),
        keys: keys.map(box),
        cut: [...keys, ...zone.children]
          .filter((e) => e.scrollHeight > e.clientHeight || e.scrollWidth > e.clientWidth)
          .map((e) => e.textContent),
        scrolls: root.scrollWidth > innerWidth || root.scrollHeight > innerHeight,
      };
    });

  /** Everything is on the screen, readable, and inside the dead zones. */
  function assertFits({ pad, bar, zone, keys, cut, scrolls }, { width, height }) {
    assert.equal(scrolls, false, 'the page scrolls');
    assert.deepEqual(cut, [], 'labels cut off');
    assert.equal(keys.length, LABELS.length);
    for (const key of keys) {
      const inside =
        key.top >= bar.top - 0.5 &&
        key.bottom <= bar.bottom + 0.5 &&
        key.left >= bar.left - 0.5 &&
        key.right <= bar.right + 0.5;
      assert.ok(inside, `a shortcut reaches out of the bar: ${JSON.stringify({ key, bar })}`);
      assert.ok(key.height >= 32 && key.width >= 60, `a small shortcut ${key.width}x${key.height}`);
    }
    for (const part of [pad, bar, zone]) {
      assert.ok(part.left >= 12 && part.right <= width - 12, 'in the side dead zone');
      assert.ok(part.top >= 16 && part.bottom <= height - 20, 'in the top or bottom dead zone');
    }
    assert.ok(zone.height >= 56 && zone.height <= 110, `buttons ${zone.height}px high`);
    assert.ok(zone.top >= pad.bottom, 'the buttons are below the pad');
    const area = (part) => part.width * part.height;
    assert.ok(area(pad) > area(bar) && area(pad) > area(zone), 'the pad is not the largest');
  }

  async function clickButtons(on, from) {
    for (const side of ['left', 'right']) {
      await on.tap(await on.center(`#zone [data-button=${side}]`));
      await server.wait(from, `button ${side} up`);
    }
  }
  const clicks = ['left', 'right'].flatMap((b) => [`button ${b} down`, `button ${b} up`]);

  for (const [width, height] of [
    [390, 760],
    [820, 1180],
    [1180, 820],
  ]) {
    await step(`at ${width}x${height} the bar is a row and the buttons at most 110px`, async () => {
      const screen = await screenOf({ width, height });
      const found = await layout(screen);
      assertFits(found, { width, height });
      assert.equal(found.bar.width, found.pad.width);
      assert.ok(found.bar.top >= found.pad.bottom, 'the bar is below the pad');
      await screen.context.close();
    });
  }

  const landscape = { width: 844, height: 390 };
  const barTop = await startServer(binary, host, ['--show-buttons', '--show-bar', '--bar-top']);
  for (const [side, of] of [
    ['right', server],
    ['left', barTop],
  ]) {
    await step(
      `a phone on its side has the bar as a column on the ${side}`,
      async (from) => {
        const sideways = await screenOf(landscape, of);
        const found = await layout(sideways);
        assertFits(found, landscape);
        const { pad: area, bar, zone, keys } = found;
        assert.ok(bar.width <= 0.4 * landscape.width, `the bar is ${bar.width}px wide`);
        assert.ok(new Set(keys.map((key) => key.top)).size >= 5, 'the bar is not a column');
        for (const part of [area, zone]) {
          assert.ok(side === 'right' ? part.right <= bar.left : part.left >= bar.right);
        }
        assert.ok(bar.height > area.height, 'the bar has the whole height');
        for (const button of ['left', 'right']) {
          await sideways.tap(await sideways.center(`#zone [data-button=${button}]`));
          await of.wait(from, `button ${button} up`);
        }
        assert.deepEqual(await settle(from, sideways, of), clicks);
        await sideways.context.close();
      },
      of,
    );
  }

  await step('rotating with a button held and a finger down leaves nothing held', async (from) => {
    const turned = await screenOf(landscape);
    const left = await turned.center('#zone [data-button=left]');
    const finger = [200, 150, 1];
    await turned.start(left);
    await server.wait(from, 'button left down');
    await turned.start(left, finger);
    await turned.move(left, [220, 150, 1]);
    await server.wait(from, isMove);
    await turned.page.setViewportSize({ width: 390, height: 844 });
    await turned.move(left, [230, 160, 1]);
    assert.deepEqual(others(server.since(from), isMove), ['button left down']);
    await turned.end();
    await server.wait(from, 'button left up');
    assert.deepEqual(others(await settle(from, turned), isMove), ['button left down', 'button left up']);
    assert.equal(turned.sockets.length, 1, 'the connection was not reopened');
    assert.equal(turned.sockets[0].isClosed(), false);
    const after = server.mark();
    await turned.start([200, 400, 1]);
    await turned.slide([200, 400, 1], 3);
    await turned.end();
    const printed = await settle(after, turned);
    assert.deepEqual(others(printed, isMove), []);
    assert.ok(printed.length > 0, 'no move after the rotation');
    assert.deepEqual(turned.errors, []);
    await turned.context.close();
  });

  const tablet = { width: 820, height: 1180 };
  const finger = [200, 400, 1];
  const [fx, fy] = finger;
  /** 150px across, where a palm begins at 135. */
  const palm = [600, 800, 2, 75];

  await step('on a tablet a resting palm is ignored while a finger works', async (from) => {
    const slate = await screenOf(tablet);
    const resting = (dx) => [palm[0] + dx, palm[1], 2, 75];
    await slate.start(palm);
    await slate.start(palm, finger);
    for (let i = 1; i <= 5; i++) await slate.move(resting(i * 10), [fx + i * 10, fy, 1]);
    await slate.end([fx + 50, fy, 1]);
    await server.wait(from, isMove);
    // A tap beside it clicks left: the palm is not counted.
    await slate.start(resting(50), finger);
    await slate.end(finger);
    await server.wait(from, 'button left up');
    // Nor does it press a button or a shortcut.
    for (const selector of ['#zone [data-button=right]', '#bar button >> nth=1']) {
      const [x, y] = await slate.center(selector);
      await slate.start(resting(50), [x, y, 9, 75]);
      await slate.end([x, y, 9, 75]);
    }
    await slate.end();
    const printed = await settle(from, slate);
    assert.deepEqual(others(printed, isMove), ['button left down', 'button left up']);
    assert.ok(printed.some(isMove), 'no move beside the palm');
    await slate.context.close();
  });

  await step('a contact that grows into a palm is cancelled', async (from) => {
    const slate = await screenOf(tablet);
    await slate.start(finger);
    await slate.slide(finger, 3);
    const moved = [fx + 30, fy, 1];
    await slate.start(moved, [600, 800, 2, 10]);
    await slate.move(moved, [601, 800, 2, 75]);
    await slate.slide(moved, 3);
    await slate.end(moved.with(0, fx + 60));
    await slate.end();
    const printed = await settle(from, slate);
    assert.deepEqual(others(printed, isMove), []);
    // The cursor goes on: two moves of 10px each way round the palm.
    assert.ok(printed.length >= 4, `moves ${printed}`);
    await slate.context.close();
  });

  await step('a lift lost beside a resting palm is still cleaned up', async (from) => {
    const slate = await screenOf(tablet);
    const left = await slate.center('#zone [data-button=left]');
    await slate.start(palm);
    await slate.loseNextLift();
    await slate.start(palm, left);
    await server.wait(from, 'button left down');
    await slate.end(left);
    await server.wait(from, 'button left up', 'the release of the lost button');
    await slate.end();
    await slate.context.close();
  });

  await step('a palm known only by the touch events is ignored too', async (from) => {
    // As a browser whose pointer events report no size.
    const slate = await screenOf(tablet, server, () => {
      for (const side of ['width', 'height']) {
        Object.defineProperty(PointerEvent.prototype, side, { get: () => 1 });
      }
    });
    await slate.start(palm);
    await slate.start(palm, finger);
    for (let i = 1; i <= 5; i++) await slate.move(palm, [fx + i * 10, fy, 1]);
    await slate.end([fx + 50, fy, 1]);
    await slate.end();
    const printed = await settle(from, slate);
    assert.deepEqual(others(printed, isMove), []);
    assert.ok(printed.length > 0, 'no move beside the palm');
    // Known only after the press, a click button lets go at once.
    const again = server.mark();
    const [x, y] = await slate.center('#zone [data-button=left]');
    await slate.start([x, y, 9, 75]);
    await server.wait(again, 'button left up', 'the release of a palm', RELEASE_AT_ONCE_MS);
    await slate.end();
    assert.deepEqual(await settle(again, slate), ['button left down', 'button left up']);
    await slate.context.close();
  });

  await step('on a phone the same broad contact works as a finger', async (from) => {
    const small = await screenOf({ width: 390, height: 760 });
    const broad = [80, 300, 1, 75];
    await small.start(broad);
    for (let i = 1; i <= 5; i++) await small.move([80 + i * 10, 300, 1, 75]);
    await small.end();
    await server.wait(from, isMove);
    const printed = await settle(from, small);
    assert.deepEqual(others(printed, isMove), []);
    await sleep(350);
    const again = server.mark();
    await small.tap(broad);
    await server.wait(again, 'button left up');
    await small.context.close();
  });

  /** A pen on the screen of `on`: in contact while there is `force`. */
  const penOf =
    (on) =>
    async (type, [x, y], force = 0) => {
      const cdp = await on.page.context().newCDPSession(on.page);
      await cdp.send('Input.dispatchMouseEvent', {
        type,
        x,
        y,
        force,
        pointerType: 'pen',
        button: force || type === 'mouseReleased' ? 'left' : 'none',
        buttons: force ? 1 : 0,
        clickCount: 1,
      });
    };

  const desk = await startServer(binary, host, ['--pen', '--show-bar', '--show-buttons']);
  await step(
    'in pen mode a pen draws with pressure and fingers do nothing',
    async () => {
      const size = { width: 1180, height: 820 };
      const slate = await openPhone(await newContext(browser, size), desk.url);
      await slate.status('');
      await slate.page.locator('#sheet').waitFor();
      const pen = penOf(slate);
      const contact = (text) => text.startsWith('pen contact ');
      const near = (text, wanted) => {
        const got = text.split(' ').slice(2).map(Number);
        got.forEach((value, i) => assert.ok(Math.abs(value - wanted[i]) <= 200, text));
      };
      // Neither the shortcuts nor the click buttons, though the PC has both on.
      assert.deepEqual(await slate.controls(), []);
      const box = await slate.page.locator('#sheet').boundingBox();
      assert.ok(Math.abs(box.width / box.height - 16 / 9) < 0.01, 'the shape of the screen');
      const middle = await slate.center('#sheet');
      const [x, y] = middle;

      // Fingers on the pad.
      let from = desk.mark();
      await slate.start([x, y, 1]);
      await slate.slide([x, y, 1], 5);
      await slate.end();
      await slate.tap([x, y, 1]);
      await sleep(300);
      assert.deepEqual(desk.since(from), []);

      // A hand rests there first and lifts in the middle of the stroke.
      await slate.start([x - 300, y + 100, 5]);
      await pen('mousePressed', middle, 0.5);
      const down = await desk.wait(from, contact, 'a pen in contact');
      near(desk.lines[down].text, [32768, 32768, 512]);
      await slate.end();
      await pen('mouseMoved', [box.x + box.width - 1, y], 1);
      const edge = (text) => contact(text) && text.endsWith(' 1024');
      near(desk.lines[await desk.wait(down, edge)].text, [65535, 32768, 1024]);
      // Longer than a lift that never came would take to be given up.
      await sleep(150);
      assert.ok(desk.since(down).every(contact), 'the stroke goes on without the hand');
      await pen('mouseReleased', middle);
      await desk.wait(down, (text) => text.startsWith('pen hover '));

      // In the dead zone at the edge the pen is off the pad.
      from = desk.mark();
      await pen('mouseMoved', [4, y]);
      await desk.wait(from, 'pen leave', 'the pen to leave the pad');

      // A pause in the middle of a stroke lifts the pen, and it stays away.
      from = desk.mark();
      await pen('mousePressed', middle, 0.5);
      await desk.wait(from, contact);
      desk.tell('pause');
      const left = await desk.wait(from, 'pen leave');
      await slate.status('一時停止中');
      await pen('mouseMoved', [x + 50, y], 0.5);
      await sleep(150);
      assert.deepEqual(desk.since(left), ['pen leave']);
      await pen('mouseReleased', middle);

      // Nor does a pen that lands during the pause draw after it.
      await pen('mousePressed', middle, 0.5);
      desk.tell('resume');
      await slate.status('');
      from = desk.mark();
      await pen('mouseMoved', [x + 50, y], 0.5);
      const after = await desk.wait(from, (text) => text.startsWith('pen '), 'the pen resumed');
      assert.match(desk.lines[after].text, /^pen hover /);
      await pen('mouseReleased', middle);
      assert.deepEqual(slate.errors, []);
      await slate.context.close();
    },
    desk,
  );

  const film = fileURLToPath(new URL('./screen.h264', import.meta.url));
  const cinema = await startServer(binary, host, ['--pen', '--screen', film]);
  await step(
    'the screen is shown in the frame, and a pen draws whether or not it is',
    async () => {
      const context = await newContext(browser, { width: 1180, height: 820 });
      // Lets the test break the video off.
      await context.addInitScript(() => {
        const Peer = window.RTCPeerConnection;
        window.peers = [];
        window.RTCPeerConnection = function (...args) {
          const peer = new Peer(...args);
          window.peers.push(peer);
          return peer;
        };
      });
      const slate = await openPhone(context, cinema.url);
      const { page } = slate;
      const video = page.locator('#sheet video');
      const shown = () => video.waitFor({ state: 'visible', timeout: WAIT_MS });
      const gone = () => video.waitFor({ state: 'hidden', timeout: 1000 });
      const cdp = await page.context().newCDPSession(page);
      const box = await page.locator('#sheet').boundingBox();
      const [x, y] = [box.x + box.width / 4, box.y + box.height / 2];
      const drawn = async () => {
        const from = cinema.mark();
        for (const [type, force] of [['mousePressed', 0.5], ['mouseReleased', 0]]) {
          await cdp.send('Input.dispatchMouseEvent', {
            type,
            x,
            y,
            force,
            pointerType: 'pen',
            button: 'left',
            buttons: force ? 1 : 0,
            clickCount: 1,
          });
        }
        const at = await cinema.wait(from, (text) => text.startsWith('pen contact '));
        const [across, down] = cinema.lines[at].text.split(' ').slice(2).map(Number);
        assert.ok(Math.abs(across - 16384) <= 100 && Math.abs(down - 32768) <= 100, `${across} ${down}`);
      };

      await shown();
      const frame = await video.boundingBox();
      for (const side of ['x', 'y', 'width', 'height']) {
        assert.ok(Math.abs(frame[side] - box[side]) < 1, `${side}: ${frame[side]} ${box[side]}`);
      }
      const colours = await video.evaluate((element) => {
        const canvas = document.createElement('canvas');
        [canvas.width, canvas.height] = [100, 100];
        const ink = canvas.getContext('2d');
        ink.drawImage(element, 0, 0, 100, 100);
        return [25, 75].map((left) => [...ink.getImageData(left, 50, 1, 1).data]);
      });
      const [left, right] = colours;
      assert.ok(left[0] > 200 && left[2] < 50, `left: ${left}`);
      assert.ok(right[2] > 200 && right[0] < 50, `right: ${right}`);
      await drawn();

      cinema.tell('pause');
      await gone();
      cinema.tell('resume');
      await shown();
      cinema.tell('screen off');
      await gone();
      await drawn();
      cinema.tell('screen on');
      await shown();

      // Lost behind the back of the page, as when the network drops packets.
      const lost = await page.evaluate(() => {
        const peer = window.peers.at(-1);
        Object.defineProperty(peer, 'connectionState', { value: 'failed' });
        peer.dispatchEvent(new Event('connectionstatechange'));
        return window.peers.length;
      });
      await gone();
      await drawn();
      await shown();
      assert.equal(await page.evaluate(() => window.peers.length), lost + 1);
      assert.deepEqual(slate.errors, []);
      await slate.context.close();
    },
    cinema,
  );

  const second = await startServer(binary, host, [
    '--monitor',
    '--ignore-palms',
    '--show-bar',
    '--screen',
    film,
  ]);
  let monitor;
  /** The id and phase of every touch from `from` on. */
  const touched = (from) =>
    second
      .since(from)
      .filter((text) => text.startsWith('touch '))
      .map((text) => text.split(' ').slice(1, 3).join(' '));
  const touchLine = (id, phase) => (text) => text.startsWith(`touch ${id} ${phase} `);
  const monitorStep = (name, run) =>
    step(
      name,
      async (from) => run(from, await monitor.center('#sheet')),
      second,
    );

  /** Waits for two new pictures, so that the video is not one left standing. */
  const picturesArrive = (video) =>
    video.evaluate(
      (video) =>
        new Promise((resolve, reject) => {
          setTimeout(reject, 1000, new Error('no new picture'));
          video.requestVideoFrameCallback(() => video.requestVideoFrameCallback(() => resolve()));
        }),
    );
  /** After the pen left, longer than several repeats of a contact still held. */
  async function stayedAway(left) {
    await sleep(150);
    const after = second.lines.slice(left + 1).map(({ text }) => text);
    assert.deepEqual(after.filter((text) => text.startsWith('pen ')), []);
  }

  await step(
    'the size a WebKit tablet tells is that of the picture as a wide monitor, the whole page',
    async () => {
      const wide = await openIpad(browser, second.url, 'wide');
      await wide.page.locator('#app[data-mode="monitor"]').waitFor();
      const [view] = await viewsSent(wide, 1);
      const { width, height } = await wide.page.locator('#pad').boundingBox();
      // The PC has the bar on, which takes nothing here.
      assert.deepEqual([width, height], [1180, 746]);
      assert.deepEqual(view, { width, height });

      // With a home indicator below, as that iPad has.
      const cdp = await wide.context.newCDPSession(wide.page);
      await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { bottom: 20 } });
      await wide.setHidden(true);
      await wide.status('接続中…');
      await wide.setHidden(false);
      const [, indicated] = await viewsSent(wide, 2);
      const less = await wide.page.locator('#pad').boundingBox();
      assert.equal(less.height, height - 20);
      assert.deepEqual(indicated, { width: less.width, height: less.height });
      assert.deepEqual(wide.errors, []);
      await wide.context.close();

      const upright = await openIpad(browser, second.url, 'upright');
      assert.deepEqual(await viewsSent(upright, 1), [view]);
      assert.deepEqual(upright.errors, []);
      await upright.context.close();
    },
    second,
  );

  await step(
    'as a second monitor a finger touches the picture, and one from the margin does not',
    async (from) => {
      const size = { width: 1180, height: 820 };
      const context = await newContext(browser, size);
      monitor = await openPhone(context, second.url);
      await monitor.status('');
      await monitor.page.locator('#app[data-mode="monitor"]').waitFor();
      assert.deepEqual(await monitor.controls(), []);
      const box = await monitor.page.locator('#sheet').boundingBox();
      const [x, y] = await monitor.center('#sheet');
      assert.ok(box.y >= 20, `no margin above the picture: ${box.y}`);
      // The picture reaches the sides.
      assert.equal(box.width, size.width);

      await monitor.start([x, box.y / 2, 2]);
      await monitor.move([x, y, 2]);
      await monitor.end();
      await monitor.start([x, y, 1]);
      await monitor.move([x + box.width / 4, y, 1]);
      await monitor.end();
      await second.wait(from, touchLine(0, 'up'));

      const touches = second.since(from).map((line) => line.split(' '));
      assert.deepEqual(touched(from), ['0 down', '0 move', '0 up']);
      const near = (got, wanted) => assert.ok(Math.abs(got - wanted) <= 200, `${got} ${wanted}`);
      for (const [i, across] of [32768, 49151, 49151].entries()) {
        near(Number(touches[i][3]), across);
        near(Number(touches[i][4]), 32768);
      }
    },
    second,
  );

  await monitorStep(
    'the picture is there whatever the screen switch says, and a tap touches without a click',
    async (from, middle) => {
      const video = monitor.page.locator('#sheet video');
      await video.waitFor({ state: 'visible', timeout: WAIT_MS });
      assert.deepEqual(await video.boundingBox(), await monitor.page.locator('#sheet').boundingBox());
      // 「PCの画面を映す」is for the pen tablet; a second monitor shows the screen without it.
      second.tell('screen off');
      await second.wait(from, 'set screen off');
      // A stop would follow at once, and what was on its way is shown by now.
      await sleep(100);
      assert.equal(await video.isVisible(), true);
      await picturesArrive(video);
      second.tell('screen on');
      await second.wait(from, 'set screen on');

      const tapped = second.mark();
      await monitor.tap(middle);
      await second.wait(tapped, touchLine(0, 'up'));
      // Every line, so no click button and no move of the cursor either.
      assert.deepEqual(
        second.since(tapped).map((line) => line.split(' ').slice(0, 3).join(' ')),
        ['touch 0 down', 'touch 0 up'],
      );
    },
  );

  await monitorStep(
    'two fingers are two touches, and one goes on after the other lifts',
    async (from, [x, y]) => {
      const [first, other] = [
        [x - 200, y, 1],
        [x + 200, y, 2],
      ];
      await monitor.start(first);
      await monitor.start(first, other);
      await monitor.end(first);
      await second.wait(from, touchLine(0, 'up'));
      await monitor.move([x + 300, y, 2]);
      await monitor.end();
      await second.wait(from, touchLine(1, 'up'));
      assert.deepEqual(touched(from), ['0 down', '1 down', '0 up', '1 move', '1 up']);
    },
  );

  await monitorStep(
    'a finger of two that grows into a palm is cancelled, and the other goes on',
    async (from, [x, y]) => {
      const first = [x - 200, y, 1];
      const resting = (dx, radius) => [x + 200 + dx, y, 2, radius];
      await monitor.start(first);
      await monitor.start(first, resting(0, 10));
      await monitor.move(first, resting(1, 75));
      await monitor.move([x - 150, y, 1], resting(30, 75));
      await monitor.end();
      await second.wait(from, touchLine(0, 'up'));
      assert.deepEqual(touched(from), ['0 down', '1 down', '1 cancel', '0 move', '0 up']);
    },
  );

  await monitorStep('a touch the browser cancels is not lifted', async (from, middle) => {
    // Without the check for lost lifts, which would cancel it a moment later anyway.
    await monitor.page.evaluate(() =>
      addEventListener('touchcancel', (event) => event.stopImmediatePropagation(), {
        capture: true,
        once: true,
      }),
    );
    await monitor.start(middle);
    await monitor.touch('touchCancel');
    await second.wait(from, touchLine(0, 'cancel'));
    assert.deepEqual(touched(from), ['0 down', '0 cancel']);
  });

  await monitorStep('a finger whose lift never arrived is cancelled', async (from, middle) => {
    await monitor.loseNextLift();
    await monitor.tap(middle);
    await second.wait(from, touchLine(0, 'cancel'));
    assert.deepEqual(touched(from), ['0 down', '0 cancel']);
  });

  await monitorStep('a finger that lands while disconnected is not down', async (from, [x, y]) => {
    const early = [x - 200, y, 1];
    await monitor.setHidden(true);
    await monitor.status('接続中…');
    await monitor.start(early);
    await monitor.setHidden(false);
    await monitor.status('');
    // The next one is the first the PC or the phone knows of.
    await monitor.start(early, [x, y, 2]);
    await monitor.end();
    await second.wait(from, (text) => /^touch \d up /.test(text));
    assert.deepEqual(touched(from), ['0 down', '0 up']);
  });

  await monitorStep(
    'a finger lifting beside a drawing pen leaves it drawing, and its own touch ending does not',
    async (from, [x, y]) => {
      const pen = penOf(monitor);
      await pen('mousePressed', [x, y], 0.5);
      await second.wait(from, (text) => text.startsWith('pen contact '));
      await monitor.tap([x - 300, y, 1]);
      await second.wait(from, touchLine(0, 'up'));
      // Longer than a lift that never came would take to be given up.
      await sleep(150);
      await pen('mouseMoved', [x + 100, y], 0.5);
      await second.wait(from, (text) => text.startsWith('pen contact 3832'));
      const lifted = second.since(from).filter((text) => /^pen (leave|hover)/.test(text));
      assert.deepEqual(lifted, []);
      // The browser ends the pen's touch, and its pointerup never comes.
      await monitor.page.evaluate(([clientX, clientY]) => {
        const target = document.getElementById('pad');
        const touch = new Touch({ identifier: 99, target, clientX, clientY });
        dispatchEvent(new TouchEvent('touchend', { changedTouches: [touch] }));
      }, [x + 100, y]);
      await second.wait(from, 'pen leave');
      await pen('mouseReleased', [x + 100, y]);
    },
  );

  await monitorStep('a pen that lands while paused does not draw after', async (from, [x, y]) => {
    const pen = penOf(monitor);
    second.tell('pause');
    await monitor.status('一時停止中');
    await pen('mousePressed', [x, y], 0.5);
    second.tell('resume');
    await monitor.status('');
    const resumed = second.mark();
    await pen('mouseMoved', [x + 100, y], 0.5);
    const at = await second.wait(resumed, (text) => text.startsWith('pen '), 'the pen resumed');
    assert.match(second.lines[at].text, /^pen hover /);
    await pen('mouseReleased', [x + 100, y]);
  });

  await monitorStep(
    'a pause keeps the picture and takes no touch, and forgets the fingers held over it',
    async (from, [x, y]) => {
      const [held, landed, next] = [
        [x - 200, y, 1],
        [x, y, 2],
        [x + 200, y, 3],
      ];
      // Gone with the connection that the steps before broke off, and back by now or soon.
      const video = monitor.page.locator('#sheet video');
      await video.waitFor({ state: 'visible', timeout: WAIT_MS });
      await monitor.start(held);
      await second.wait(from, touchLine(0, 'down'));
      second.tell('pause');
      await monitor.status('一時停止中');
      // Pictures still arrive, so it is not the last one left standing.
      await picturesArrive(video);
      // This one lands during the pause, and stays.
      await monitor.start(held, landed);
      second.tell('resume');
      await monitor.status('');
      // Neither is known to the PC or the phone, so the next one is the first.
      await monitor.start(held, landed, next);
      await monitor.end();
      await monitor.tap(next);
      await until(() => touched(from).filter((t) => t === '0 up')[1], 'the second lift');
      assert.deepEqual(touched(from), ['0 down', 'cancel', '0 down', '0 up', '0 down', '0 up']);
    },
  );

  await monitorStep('a finger held over a disconnect is forgotten', async (from, [x, y]) => {
    const [held, next] = [
      [x - 200, y, 1],
      [x, y, 2],
    ];
    await monitor.start(held);
    await second.wait(from, touchLine(0, 'down'));
    await monitor.setHidden(true);
    await monitor.status('接続中…');
    await second.wait(from, 'touch cancel');
    await monitor.setHidden(false);
    await monitor.status('');
    await monitor.start(held, next);
    await monitor.end();
    await monitor.tap(next);
    await until(() => touched(from).filter((t) => t === '0 up')[1], 'the second lift');
    assert.deepEqual(touched(from), ['0 down', 'cancel', '0 down', '0 up', '0 down', '0 up']);
  });

  await monitorStep(
    'what lands before the phone hears of a pause and resume is let go once it does',
    async (from, [x, y]) => {
      const pen = penOf(monitor);
      await monitor.holdBack();
      await monitor.tellUnheard(second, 'pause');
      await monitor.tellUnheard(second, 'resume');
      // The PC takes these; the phone has yet to hear that it let go of everything.
      await pen('mousePressed', [x, y], 0.5);
      await monitor.start([x - 300, y, 1]);
      await second.wait(from, (text) => text.startsWith('pen contact '));
      await second.wait(from, touchLine(0, 'down'));
      await monitor.letThrough();
      const left = await second.wait(from, 'pen leave');
      await second.wait(from, touchLine(0, 'cancel'));
      // Lifting now says nothing, as the phone has forgotten both.
      await pen('mouseReleased', [x, y]);
      await monitor.end();
      await stayedAway(left);
      assert.deepEqual(touched(from), ['0 down', '0 cancel']);
    },
  );

  await monitorStep(
    'a contact that lands before the phone hears of a change of use is let go',
    async (from, [x, y]) => {
      const pen = penOf(monitor);
      // To a pen tablet and back: both take a pen, so the PC takes the late one.
      for (const mode of ['pen', 'monitor']) {
        const since = second.mark();
        await monitor.holdBack();
        await monitor.tellUnheard(second, `mode ${mode}`);
        await pen('mousePressed', [x, y], 0.5);
        await second.wait(since, (text) => text.startsWith('pen contact '));
        await monitor.letThrough();
        const left = await second.wait(since, 'pen leave', `the pen to leave as ${mode}`);
        await pen('mouseReleased', [x, y]);
        await stayedAway(left);
        await monitor.page.locator(`#app[data-mode='${mode}']`).waitFor();
      }
      assert.deepEqual(touched(from), []);
    },
  );

  await monitorStep('closing the page lets go of a finger at once', async (from, middle) => {
    await monitor.start(middle);
    await second.wait(from, touchLine(0, 'down'));
    assert.deepEqual(monitor.errors, []);
    await monitor.page.close();
    await second.wait(from, 'touch cancel', 'the release on closing', RELEASE_AT_ONCE_MS);
    assert.deepEqual(touched(from), ['0 down', 'cancel']);
    await monitor.context.close();
  });

  const wider = await startServer(binary, host, ['--extend', '--screen', film]);
  await step(
    'as a wider desktop the monitor comes with the tablet, takes its touches and goes after it',
    async (from) => {
      const context = await newContext(browser, { width: 1024, height: 768 });
      const tablet = await openPhone(context, wider.url);
      const video = tablet.page.locator('#sheet video');
      const shown = () => video.waitFor({ state: 'visible', timeout: WAIT_MS });
      const displays = () => wider.since(from).filter((text) => text.startsWith('display '));
      // 4:3, so the 1440x1080 one, to the right of the main screen.
      const attach = 'display attach 1440x1080 at 1920,0';
      await wider.wait(from, attach);
      await shown();
      const box = await tablet.page.locator('#sheet').boundingBox();
      assert.ok(Math.abs(box.width / box.height - 4 / 3) < 0.01, `${box.width}x${box.height}`);
      await tablet.tap(await tablet.center('#sheet'));
      await wider.wait(from, (text) => text.startsWith('touch 0 up '));

      // Back before the time is up, it stays. Long enough apart that the first
      // wait, were it still running, would end well before the second.
      await tablet.setHidden(true);
      await tablet.status('接続中…');
      await tablet.setHidden(false);
      await shown();
      await sleep(1000);
      const lost = performance.now();
      await tablet.setHidden(true);
      const gone = await wider.wait(from, 'display detach', 'the detach', 12_000);
      const after = wider.lines[gone].at - lost;
      assert.ok(after >= 9900, `detached after ${after.toFixed(0)}ms`);
      assert.deepEqual(displays(), [attach, 'display detach']);

      const again = wider.mark();
      await tablet.setHidden(false);
      await wider.wait(again, attach);
      await shown();
      // Another use takes it away at once.
      wider.tell('mode pen');
      await wider.wait(again, 'display detach', 'the detach at once', 1000);
      assert.deepEqual(tablet.errors, []);
      await context.close();
    },
    wider,
  );

  await step(
    'a WebKit tablet with its bars showing gets a monitor of the shape that is left',
    async (from) => {
      // Not the 1544x1080 that its screen would get: that leaves black at the sides.
      const attach = 'display attach 1728x1080 at 1920,0';
      // The step before left the pen tablet chosen.
      wider.tell('mode monitor');
      const tablet = await openIpad(browser, wider.url, 'wide');
      const at = await wider.wait(from, attach);
      assert.deepEqual(await viewsSent(tablet, 1), [{ width: 1180, height: 746 }]);
      // The same again on reconnecting, so the monitor stays.
      await tablet.setHidden(true);
      await tablet.status('接続中…');
      await tablet.setHidden(false);
      await tablet.status('');
      assert.deepEqual(await viewsSent(tablet, 2), Array(2).fill({ width: 1180, height: 746 }));
      await tablet.page.locator('#sheet video').waitFor({ state: 'visible', timeout: WAIT_MS });
      assert.deepEqual(wider.since(at + 1).filter((text) => text.startsWith('display ')), []);
      wider.tell('mode pen');
      await wider.wait(at, 'display detach', 'the detach', 1000);
      assert.deepEqual(tablet.errors, []);
      await tablet.context.close();
    },
    wider,
  );

  const plain = await startServer(binary, host, []);
  await step(
    'by default the phone shows no control at all',
    async () => {
      const bare = await openPhone(await newContext(browser), plain.url);
      await bare.status('');
      await until(() => bare.received.find((f) => typeof f === 'string'), 'the config');
      assert.deepEqual(await bare.controls(), []);
      await bare.tap(pad);
      await bare.page.waitForFunction(() => document.fullscreenElement, null, { timeout: WAIT_MS });
      assert.deepEqual(bare.errors, []);
      await bare.context.close();
    },
    plain,
  );

  await step(
    'a WebKit phone stays out of fullscreen',
    async (from) => {
      const context = await newContext(browser);
      // The page tells WebKit by its gesture events.
      await context.addInitScript(() => {
        window.ongesturestart = null;
        window.fullscreenRequests = 0;
        const request = Element.prototype.requestFullscreen;
        Element.prototype.requestFullscreen = function (...args) {
          window.fullscreenRequests++;
          return request.apply(this, args);
        };
      });
      const webkit = await openPhone(context, plain.url);
      await webkit.status('');
      await webkit.tap(pad);
      await plain.wait(from, 'button left up');
      assert.equal(await webkit.page.evaluate(() => window.fullscreenRequests), 0);
      assert.deepEqual(webkit.errors, []);
    },
    plain,
  );

  const hand = await startServer(binary, host, ['--deck', '--ignore-palms']);
  /** A button that only one layout has, by which it is told from the others. */
  const OWN_BUTTONS = ['ブラシ', '削除', '切り取り'];
  const DRAWING = [
    '元に戻す',
    'やり直す',
    '保存',
    'コピー',
    '貼り付け',
    '選択解除',
    'ブラシ',
    '消しゴム',
    'Alt',
    'Space',
    'Shift',
    'Ctrl',
  ];
  let deck;

  const deckStep = (name, run) => step(name, run, hand);
  /** A finger on the button of the layout shown that is named `label`. */
  const on = async (label, id) => {
    const [x, y] = await deck.center(`#deck-buttons button:text-is("${label}"):visible`);
    return [x, y, id];
  };
  const roleName = () => deck.page.locator('#dial-name').textContent();
  /** Chooses a layout on the PC and waits for the phone to show it. */
  async function choose(layout) {
    hand.tell(`layout ${layout}`);
    const own = `#deck-buttons button:text-is("${OWN_BUTTONS[layout - 1]}"):visible`;
    await deck.page.locator(own).waitFor({ timeout: WAIT_MS });
  }
  /** A finger going round on the ring of the dial, clockwise from the top. */
  async function turnDial(degrees, moves = 12) {
    const box = await deck.page.locator('#dial').boundingBox();
    const at = (angle) => {
      const rad = ((angle - 90) * Math.PI) / 180;
      const radius = box.width * 0.35;
      const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
      return [x + radius * Math.cos(rad), y + radius * Math.sin(rad), 7];
    };
    await deck.start(at(0));
    for (let i = 1; i <= moves; i++) await deck.move(at((degrees / moves) * i));
    await deck.end();
  }

  await deckStep('as a left-hand device the only controls are the buttons', async () => {
    deck = await openPhone(await newContext(browser), hand.url);
    await deck.status('');
    await deck.page.locator('#deck').waitFor();
    assert.deepEqual(await deck.controls(), DRAWING);
    assert.equal(await roleName(), 'ズーム');
  });

  /**
   * The dial and twelve buttons are on the screen, readable, and well apart. The
   * dial and the height of a button are as given; a button is up to 8px narrower
   * than `width`, for the room between them.
   */
  async function assertDeckFits({ page }, screen, sizes) {
    const near = (got, wanted, what) =>
      assert.ok(Math.abs(got - wanted) <= 2, `${what} ${got}, not ${wanted}`);
    for (const layout of [1, 2, 3]) {
      await choose(layout);
      const found = await page.evaluate(() => {
        const box = (element) => element.getBoundingClientRect().toJSON();
        const keys = [...document.querySelectorAll('#deck-buttons button')].filter((e) =>
          e.checkVisibility(),
        );
        const dial = document.getElementById('dial');
        const root = document.documentElement;
        return {
          dial: box(dial),
          keys: keys.map(box),
          cut: [...keys, document.getElementById('dial-name')]
            .filter((e) => e.scrollHeight > e.clientHeight || e.scrollWidth > e.clientWidth)
            .map((e) => e.textContent),
          scrolls: root.scrollWidth > innerWidth || root.scrollHeight > innerHeight,
        };
      });
      const { dial, keys, cut, scrolls } = found;
      assert.equal(scrolls, false, 'the page scrolls');
      assert.deepEqual(cut, [], 'labels cut off');
      assert.equal(keys.length, 12);
      assert.equal(new Set(keys.map((key) => Math.round(key.top))).size, 4, 'not four rows');
      assert.ok(Math.abs(dial.width - dial.height) < 1, `dial ${dial.width}x${dial.height}`);
      near(dial.width, sizes.dial, 'dial');
      const [first, beside, below] = [keys[0], keys[1], keys[3]];
      near(first.height, sizes.height, 'button height');
      assert.ok(
        first.width <= sizes.width + 0.5 && first.width >= sizes.width - 8,
        `button width ${first.width}, not ${sizes.width}`,
      );
      const fromDial =
        screen.width > screen.height ? first.left - dial.right : dial.top - keys.at(-1).bottom;
      for (const gap of [beside.left - first.right, below.top - first.bottom, fromDial]) {
        assert.ok(Math.abs(gap - 16) <= 1, `${gap}px apart`);
      }
      const parts = [dial, ...keys];
      for (const [i, a] of parts.entries()) {
        const inside =
          a.left >= 12 &&
          a.right <= screen.width - 11.5 &&
          a.top >= 16 &&
          a.bottom <= screen.height - 19.5;
        assert.ok(inside, `outside the margins: ${JSON.stringify(a)}`);
        for (const b of parts.slice(i + 1)) {
          const apart =
            a.right <= b.left + 0.5 ||
            b.right <= a.left + 0.5 ||
            a.bottom <= b.top + 0.5 ||
            b.bottom <= a.top + 0.5;
          assert.ok(apart, `overlapping: ${JSON.stringify([a, b])}`);
        }
      }
    }
    await choose(1);
  }

  /** Where a touch on a shown button would land on something else. */
  const coveredPoints = () =>
    deck.page.evaluate(() =>
      [...document.querySelectorAll('#deck-buttons button')]
        .filter((element) => element.checkVisibility())
        .flatMap((element) => {
          const { left, top, right, bottom } = element.getBoundingClientRect();
          // Near the corners, inside their rounding.
          const [x, y] = [[left + 6, right - 6], [top + 6, bottom - 6]];
          const points = x.flatMap((across) => y.map((down) => [across, down]));
          points.push([(left + right) / 2, (top + bottom) / 2]);
          return points
            .filter((point) => !element.contains(document.elementFromPoint(...point)))
            .map((point) => `${element.textContent} at ${point}`);
        }),
    );

  /**
   * What turns with the dial is wider than the dial at an angle, and must not
   * take the touches meant for what lies beside it.
   */
  async function assertTurnedDialCoversNothing(tapped) {
    const from = hand.mark();
    const mark = deck.page.locator('#dial-mark');
    let lines = 0;
    for (const [degrees, steps, angle] of [
      [33, 2, 30],
      [18, 1, 45],
    ]) {
      await turnDial(degrees, 3);
      lines += steps;
      await until(() => hand.since(from).length >= lines || undefined, `the mark at ${angle}`);
      assert.equal(await mark.evaluate((e) => e.style.getPropertyValue('--turn')), `${angle}deg`);
      assert.deepEqual(await coveredPoints(), [], `covered at ${angle} degrees`);
    }
    if (tapped) {
      const before = hand.mark();
      await deck.tap(await on(tapped, 1));
      await hand.wait(before, 'key ShiftLeft up');
      assert.deepEqual(hand.since(before), ['key ShiftLeft down', 'key ShiftLeft up']);
    }
    const back = hand.mark();
    await turnDial(-48, 3);
    await until(() => hand.since(back).length >= 3 || undefined, 'the mark back at the top');
    // A touch takes the page fullscreen, where it cannot be resized for the next size.
    await deck.page.waitForFunction(() => document.fullscreenElement, null, { timeout: WAIT_MS });
    await deck.page.evaluate(() => document.exitFullscreen());
  }

  for (const [name, size, sizes, tapped] of [
    ['a phone held upright', { width: 390, height: 760 }, { dial: 333, width: 117, height: 78 }, 'Shift'],
    ['a phone on its side', { width: 760, height: 390 }, { dial: 306, width: 134, height: 71 }],
    ['an iPad on its side', { width: 1180, height: 746 }, { dial: 578, width: 183, height: 160 }],
  ]) {
    await deckStep(`the left-hand device fits ${name}`, async () => {
      await deck.page.setViewportSize(size);
      await assertDeckFits(deck, size, sizes);
      await assertTurnedDialCoversNothing(tapped);
    });
  }
  await deck.page.setViewportSize({ width: 390, height: 760 });

  await deckStep('Shift held on the deck goes with a button tapped beside it', async (from) => {
    const shift = await on('Shift', 1);
    const undo = await on('元に戻す', 2);
    await deck.start(shift);
    await hand.wait(from, 'key ShiftLeft down');
    await deck.start(shift, undo);
    await deck.end(undo);
    await hand.wait(from, `key ${primary} up`);
    await deck.end();
    await hand.wait(from, 'key ShiftLeft up');
    assert.deepEqual(hand.since(from), [
      'key ShiftLeft down',
      ...pressed([primary, 'KeyZ']),
      'key ShiftLeft up',
    ]);
  });

  await deckStep('the dial zooms, and after a tap in its centre sizes the brush', async (from) => {
    await turnDial(93);
    await until(() => hand.since(from).length >= 6 || undefined, 'six notches of zoom');
    await sleep(100);
    assert.deepEqual(hand.since(from), Array(6).fill('zoom 120'));

    await deck.tap(await deck.center('#dial'));
    assert.equal(await roleName(), 'ブラシサイズ');
    const sized = hand.mark();
    await turnDial(33);
    await until(() => hand.since(sized).length >= 4 || undefined, 'two presses');
    await sleep(100);
    assert.deepEqual(hand.since(sized), Array(2).fill(pressed(['BracketRight'])).flat());
  });

  await deckStep('a pen presses a button of the deck as a finger does', async (from) => {
    const pen = penOf(deck);
    const at = await on('元に戻す', 1);
    await pen('mousePressed', at, 0.5);
    await pen('mouseReleased', at);
    await hand.wait(from, `key ${primary} up`);
    assert.deepEqual(hand.since(from), pressed([primary, 'KeyZ']));
  });

  await deckStep('a text button puts its text in the clipboard and pastes it', async (from) => {
    await choose(3);
    await deck.tap(await on('あいさつ', 1));
    await hand.wait(from, `key ${primary} up`);
    assert.deepEqual(hand.since(from), [
      'clipboard "お世話になっております。\\nよろしくお願いします。"',
      ...pressed([primary, 'KeyV']),
    ]);
    await choose(1);
  });

  await deckStep('another layout chosen on the PC lets go of Shift', async (from) => {
    const shift = await on('Shift', 1);
    await deck.start(shift);
    await hand.wait(from, 'key ShiftLeft down');
    await choose(2);
    await hand.wait(from, 'key ShiftLeft up', 'the release on switching', RELEASE_AT_ONCE_MS);
    // The finger still down is on a button of the new layout, which it does not press.
    await deck.move([shift[0] + 1, shift[1], 1]);
    await deck.end();
    await sleep(100);
    assert.deepEqual(hand.since(from), ['key ShiftLeft down', 'key ShiftLeft up']);
    await choose(1);
  });

  const SPACE = ['key Space down', 'key Space up'];
  /** Space held with a finger, which `lose` must have let go of while it is still down. */
  async function holdSpace(from, lose) {
    await deck.start(await on('Space', 1));
    await hand.wait(from, SPACE[0]);
    await lose();
    await hand.wait(from, SPACE[1], 'the release of Space', RELEASE_AT_ONCE_MS);
  }

  await deckStep('a pause lets go of Space, and still shows the layout chosen', async (from) => {
    await holdSpace(from, () => hand.tell('pause'));
    await deck.status('一時停止中');
    await deck.end();
    await deck.tap(await on('Space', 1));
    await turnDial(93);
    await choose(2);
    await choose(1);
    hand.tell('resume');
    await deck.status('');
    assert.deepEqual(hand.since(from), SPACE);
  });

  await deckStep(
    'Space pressed before the phone hears of a pause, use or layout is let go once it does',
    async () => {
      for (const [away, back] of [
        ['pause', 'resume'],
        ['mode pen', 'mode deck'],
        ['layout 2', 'layout 1'],
      ]) {
        const from = hand.mark();
        await deck.holdBack();
        await deck.tellUnheard(hand, away);
        await deck.tellUnheard(hand, back);
        await deck.start(await on('Space', 1));
        await hand.wait(from, SPACE[0]);
        // The finger is still down, so only the news can let go.
        await sleep(300);
        assert.deepEqual(hand.since(from), [SPACE[0]]);
        await deck.letThrough();
        await hand.wait(from, SPACE[1], `the release on hearing of ${away}`);
        await deck.end();
        await sleep(100);
        assert.deepEqual(hand.since(from), SPACE);
      }
    },
  );

  await deckStep('on a tablet a contact that grows into a palm lets go of its button', async (from) => {
    await deck.context.close();
    deck = await openPhone(await newContext(browser, { width: 820, height: 1180 }), hand.url);
    await deck.status('');
    await deck.page.locator('#deck').waitFor();
    const [x, y] = await on('Space', 1);
    await deck.start([x, y, 1, 10]);
    await hand.wait(from, SPACE[0]);
    await deck.move([x + 1, y, 1, 75]);
    await hand.wait(from, SPACE[1], 'the release of a palm', RELEASE_AT_ONCE_MS);
    await deck.end();
    assert.deepEqual(hand.since(from), SPACE);
  });

  await deckStep('a lost pointerup on the deck is cleaned up', async (from) => {
    await deck.loseNextLift();
    await holdSpace(from, () => deck.end());
    assert.deepEqual(hand.since(from), SPACE);
  });

  await deckStep('another use lets go of Space', async (from) => {
    await holdSpace(from, () => hand.tell('mode pen'));
    await deck.page.locator('#sheet').waitFor();
    assert.equal(await deck.page.locator('#deck').isVisible(), false);
    await deck.end();
    hand.tell('mode deck');
    await deck.page.locator('#deck').waitFor();
    assert.deepEqual(hand.since(from), SPACE);
  });

  await deckStep('hiding the page lets go of Space', async (from) => {
    await holdSpace(from, () => deck.setHidden(true));
    await deck.end();
    await deck.setHidden(false);
    await deck.status('');
    await deck.page.locator('#deck').waitFor();
    assert.deepEqual(hand.since(from), SPACE);
  });

  await deckStep('closing the page lets go of Space', async (from) => {
    assert.deepEqual(deck.errors, []);
    await holdSpace(from, () => deck.page.close());
    assert.deepEqual(hand.since(from), SPACE);
    await deck.context.close();
  });

  // Last, as the row stays free.
  await deckStep('with the bottom row free the buttons are no taller than before', async () => {
    deck = await openPhone(await newContext(browser), hand.url);
    await deck.status('');
    await choose(2);
    hand.tell('rows 3');
    const keys = deck.page.locator('#deck-buttons button:visible');
    await keys.nth(9).waitFor({ state: 'hidden', timeout: WAIT_MS });
    const heights = await keys.evaluateAll((found) =>
      found.map((key) => key.getBoundingClientRect().height),
    );
    assert.equal(heights.length, 9);
    // What three rows had with 8px between them, from the 78px of four above.
    const wanted = ((78 + 8) * 4) / 3 - 8;
    assert.ok(Math.abs(heights[0] - wanted) <= 1, `${heights[0]}px tall, not ${wanted}`);
    await deck.context.close();
  });

  // The user's images, last: they stay, and are then lost.

  /** Has dev_server do something to the images, and waits until it has. */
  async function told(of, command) {
    const from = of.mark();
    of.tell(command);
    await of.wait(from, `set ${command}`);
  }
  /** Where the buttons, the dial and the bar that are shown are, and how large. */
  const boxes = ({ page }) =>
    page.evaluate(() =>
      [...document.querySelectorAll('#deck-buttons button, #dial, #bar, #bar button')]
        .filter((element) => element.checkVisibility())
        .map((element) => element.getBoundingClientRect())
        .flatMap(({ x, y, width, height }) => [x, y, width, height]),
    );
  function assertUnmoved(after, before) {
    assert.equal(after.length, before.length);
    after.forEach((got, i) => assert.ok(Math.abs(got - before[i]) <= 1, `${got}, not ${before[i]}`));
  }
  /** Waits until `count` images are on the screen, all of them arrived. */
  const pictures = ({ page }, count) =>
    page.waitForFunction(
      (count) => {
        const shown = [...document.querySelectorAll('.image')].filter((image) =>
          image.parentElement.checkVisibility(),
        );
        return shown.length === count && shown.every((i) => i.checkVisibility() && i.naturalWidth);
      },
      count,
      { timeout: WAIT_MS },
    );
  /** Of each button shown with an image: what the image leaves of it, and its name. */
  const pictured = ({ page }) =>
    page.evaluate(() =>
      [...document.querySelectorAll('button.pictured')]
        .filter((button) => button.checkVisibility())
        .map((button) => {
          const [outer, image, name] = [
            button,
            button.querySelector('.image'),
            button.querySelector('.name'),
          ].map((element) => element.getBoundingClientRect());
          return {
            left: [outer.width - image.width, outer.height - image.height].map(Math.round),
            height: Math.round(image.height),
            named: name.width > 1,
          };
        }),
    );
  const nameWidth = async (page, selector) =>
    (await page.locator(`${selector} >> .name`).boundingBox()).width;
  /** The `nth` button of the layout shown, counted from 0. */
  const slot = (nth) => `#deck-buttons button:visible >> nth=${nth}`;
  const undo = pressed([primary, 'KeyZ']);

  await deckStep('images show on the layout shown, which alone is fetched', async () => {
    // The third layout has its images before there is a phone.
    hand.tell('layout 3');
    await told(hand, 'images');
    hand.tell('layout 1');
    const context = await newContext(browser);
    const fetched = [];
    context.on('request', (request) => {
      const [, image] = request.url().split('/images/');
      if (image) fetched.push(image);
    });
    deck = await openPhone(context, hand.url);
    await deck.status('');
    await deck.page.locator(slot(0)).waitFor();
    const before = await boxes(deck);
    await told(hand, 'images');
    // Three buttons and the dial.
    await pictures(deck, 4);
    assertUnmoved(await boxes(deck), before);
    // The image alone, with 8px round it inside the border.
    const faces = await pictured(deck);
    assert.deepEqual(
      faces.map(({ left, named }) => ({ left, named })),
      Array(3).fill({ left: [18, 18], named: false }),
    );
    // A touch lands on the button or the dial: what is drawn there may be replaced
    // under the finger, whose lift would then not be heard.
    const targets = await deck.page.evaluate(() =>
      [...document.querySelectorAll('.image, .name')]
        .filter((element) => getComputedStyle(element).pointerEvents !== 'none')
        .map((element) => `${element.tagName} ${element.textContent}`),
    );
    assert.deepEqual(targets, []);

    const config = JSON.parse(
      deck.received.findLast((f) => typeof f === 'string' && f.includes('"type":"config"')),
    );
    const { buttons, dial } = config.layouts[2];
    const unseen = [...buttons, ...dial].flatMap((face) => face?.image ?? []);
    assert.ok(unseen.length > 0);
    assert.equal(fetched.length, 4);
    assert.ok(!fetched.some((image) => unseen.includes(image)), 'fetched before it was shown');
    const shows = (image) =>
      deck.page.locator(`img[src="/images/${image}"]`).waitFor({ timeout: WAIT_MS });
    hand.tell('layout 3');
    await shows(unseen[0]);
    await pictures(deck, unseen.length);
    assert.equal(fetched.length, 4 + unseen.length);
    hand.tell('layout 1');
    await shows(config.layouts[0].buttons[0].image);
    await pictures(deck, 4);
  });

  await deckStep('a button is pressed and held on its image as anywhere', async (from) => {
    await deck.tap(await deck.center(`${slot(0)} >> img`));
    await hand.wait(from, `key ${primary} up`);
    await sleep(100);
    assert.deepEqual(hand.since(from), undo);
    // Still called by its name, which is not seen.
    assert.equal(await deck.page.getByRole('button', { name: 'Space', exact: true }).count(), 1);
    const held = hand.mark();
    const [x, y] = await deck.center(`${slot(9)} >> img`);
    await deck.start([x, y, 1]);
    await hand.wait(held, SPACE[0]);
    await deck.slide([x, y, 1], 5);
    await sleep(200);
    assert.deepEqual(hand.since(held), [SPACE[0]]);
    await deck.end();
    await hand.wait(held, SPACE[1]);
    assert.deepEqual(hand.since(held), SPACE);
    assert.deepEqual(deck.errors, []);
    await deck.context.close();
  });

  await step('images show on the bar, which is no larger for them', async () => {
    const bar = await screenOf({ width: 390, height: 760 });
    const before = await boxes(bar);
    await told(server, 'images');
    await pictures(bar, 2);
    assertUnmoved(await boxes(bar), before);
    const faces = await pictured(bar);
    assert.deepEqual(
      faces.map(({ height, named }) => ({ height, named })),
      Array(2).fill({ height: 32, named: false }),
    );
    assert.equal(await bar.page.getByRole('button', { name: '貼り付け', exact: true }).count(), 1);
    assert.deepEqual(bar.errors, []);
    await bar.context.close();
  });

  await deckStep('an image that did not arrive is asked for again on reconnecting', async () => {
    const context = await newContext(browser);
    let asked = 0;
    context.on('request', (request) => request.url().includes('/images/') && asked++);
    const cut = (route) => route.abort();
    await context.route('**/images/*', cut);
    deck = await openPhone(context, hand.url);
    await deck.status('');
    await deck.page.locator(slot(0)).waitFor();
    await pictures(deck, 0);
    await context.unroute('**/images/*', cut);
    // Heard of again without a reconnect, nothing is asked for.
    hand.tell('pause');
    await deck.status('一時停止中');
    hand.tell('resume');
    await deck.status('');
    await sleep(100);
    assert.equal(asked, 4);
    const button = await deck.page.locator(slot(0)).elementHandle();
    await deck.setHidden(true);
    await deck.status('接続中…');
    await deck.setHidden(false);
    await pictures(deck, 4);
    assert.equal(await button.evaluate((e) => e.matches(':scope.pictured') && e.isConnected), true);

    // A long name of a role stays in the centre of the dial, image and dots with it.
    for (const [width, height] of [
      [390, 760],
      [640, 320],
      [1180, 746],
    ]) {
      await deck.page.setViewportSize({ width, height });
      // Its height against the centre, and how far a corner of its text is out of it.
      const [used, centre, out] = await deck.page.evaluate(() => {
        const name = document.querySelector('#dial-name > .name');
        name.textContent = 'ブラシの不透明度をなめらかに調整する役割';
        const box = (element) => element.getBoundingClientRect();
        const [dial, holder, dots] = ['dial', 'dial-name', 'dial-dots'].map((id) =>
          box(document.getElementById(id)),
        );
        const [x, y, radius] = [dial.x + dial.width / 2, dial.y + dial.height / 2, dial.width * 0.175];
        const cut = box(name);
        const range = document.createRange();
        range.selectNodeContents(name);
        const lines = [...range.getClientRects()].filter((line) => line.top < cut.bottom - 4);
        // The "…" follows the last line, by about a character, and is cut off with it.
        const ellipsis = parseFloat(getComputedStyle(name).fontSize);
        const corners = lines.flatMap((line, i) => {
          const right = line.right + (i === lines.length - 1 ? ellipsis : 0);
          const across = [Math.max(line.left, cut.left), Math.min(right, cut.right)];
          const down = [Math.max(line.top, cut.top), Math.min(line.bottom, cut.bottom)];
          return across.flatMap((a) => down.map((d) => Math.hypot(a - x, d - y) - radius));
        });
        return [dots.bottom - holder.top, radius * 2, Math.max(...corners)];
      });
      const at = `at ${width}x${height}`;
      assert.ok(used <= centre, `${used}px in a centre of ${centre}px ${at}`);
      assert.ok(out <= 0.5, `the name is ${out}px out of the centre ${at}`);
      // The narrow name must not split the roles the app comes with, where the
      // dial is large enough for them.
      if (Math.min(width, height) > 320) {
        const lines = await deck.page.evaluate(() => {
          const name = document.querySelector('#dial-name > .name');
          name.textContent = 'ブラシサイズ';
          return Math.round(name.offsetHeight / parseFloat(getComputedStyle(name).lineHeight));
        });
        assert.equal(lines, 1, `ブラシサイズ on ${lines} lines ${at}`);
      }
    }
    assert.deepEqual(deck.errors, []);
    await deck.context.close();
  });

  await deckStep('where the images are lost the names show, and the buttons work', async () => {
    await told(hand, 'images lost');
    await told(server, 'images lost');
    // Contexts of their own, as a browser keeps the images it has had.
    const bar = await screenOf({ width: 390, height: 760 });
    await pictures(bar, 0);
    assert.equal(await bar.page.locator('#bar button >> nth=1').innerText(), '貼り付け');
    assert.ok((await nameWidth(bar.page, '#bar button >> nth=1')) > 1, 'the name is not seen');
    await bar.context.close();
    deck = await openPhone(await newContext(browser), hand.url);
    await deck.status('');
    await deck.page.locator(slot(0)).waitFor();
    await pictures(deck, 0);
    assert.equal(await deck.page.locator(slot(9)).innerText(), 'Space');
    assert.ok((await nameWidth(deck.page, slot(9))) > 1, 'the name is not seen');
    const tapped = hand.mark();
    await deck.tap(await deck.center(slot(0)));
    await hand.wait(tapped, `key ${primary} up`);
    assert.deepEqual(hand.since(tapped), undo);
    assert.deepEqual(deck.errors, []);
    await deck.context.close();
  });

  const extra = await startServer(binary, host, ['--deck', '--ignore-palms']);
  const extraStep = (name, run) => step(name, run, extra);

  await extraStep('joined buttons span the 16px gap, keep others unmoved, and keep lower rows', async () => {
    const viewports = [
      [760, 390],
      [640, 320],
      [1180, 746],
      [390, 760],
    ];
    deck = await openPhone(await newContext(browser, { width: 390, height: 760 }), extra.url);
    await deck.status('');
    await deck.page.locator(slot(0)).waitFor();
    await told(extra, 'images');
    await pictures(deck, 4);

    const readButtons = () =>
      deck.page.evaluate(() =>
        [...document.querySelectorAll('#deck-buttons button')]
          .filter((el) => el.checkVisibility())
          .map((el) => {
            const r = el.getBoundingClientRect();
            const img = el.querySelector('.image');
            const ir = img ? img.getBoundingClientRect() : null;
            return {
              label: el.textContent,
              x: r.x,
              y: r.y,
              left: r.left,
              top: r.top,
              right: r.right,
              bottom: r.bottom,
              width: r.width,
              height: r.height,
              img: img
                ? {
                    fit: getComputedStyle(img).objectFit,
                    inside:
                      ir.left >= r.left - 0.5 &&
                      ir.right <= r.right + 0.5 &&
                      ir.top >= r.top - 0.5 &&
                      ir.bottom <= r.bottom + 0.5,
                  }
                : null,
            };
          }),
      );

    const baseline = new Map();
    for (const [width, height] of viewports) {
      await deck.page.setViewportSize({ width, height });
      baseline.set(`${width}x${height}`, await readButtons());
    }

    await told(extra, 'joined');
    await deck.page.waitForFunction(
      () => [...document.querySelectorAll('#deck-buttons button')].filter((el) => el.checkVisibility()).length === 10,
      null,
      { timeout: WAIT_MS },
    );

    for (const [width, height] of viewports) {
      await deck.page.setViewportSize({ width, height });
      const now = await readButtons();
      const before = new Map(baseline.get(`${width}x${height}`).map((b) => [b.label, b]));
      const single = before.get('コピー');
      const wide = now.find((b) => b.label === '元に戻す');
      const tall = now.find((b) => b.label === '保存');
      const at = `${width}x${height}`;
      assert.ok(Math.abs(wide.width - (2 * single.width + 16)) <= 1, `wide width ${wide.width} at ${at}`);
      assert.ok(Math.abs(wide.height - single.height) <= 1, `wide height ${wide.height} at ${at}`);
      assert.ok(Math.abs(tall.height - (2 * single.height + 16)) <= 1, `tall height ${tall.height} at ${at}`);
      assert.ok(Math.abs(tall.width - single.width) <= 1, `tall width ${tall.width} at ${at}`);
      assert.ok(wide.img && wide.img.fit === 'contain' && wide.img.inside, `wide image crop at ${at}`);
      for (const item of now) {
        if (item.label === '元に戻す' || item.label === '保存') continue;
        const orig = before.get(item.label);
        for (const k of ['x', 'y', 'width', 'height']) {
          assert.ok(Math.abs(item[k] - orig[k]) <= 0.5, `${item.label}.${k} moved at ${at}`);
        }
      }
      for (let i = 0; i < now.length; i++) {
        for (let j = i + 1; j < now.length; j++) {
          const [a, b] = [now[i], now[j]];
          const apart =
            a.right <= b.left + 0.5 ||
            b.right <= a.left + 0.5 ||
            a.bottom <= b.top + 0.5 ||
            b.bottom <= a.top + 0.5;
          assert.ok(apart, `${a.label} overlaps ${b.label} at ${at}`);
        }
      }
      const fits = await deck.page.evaluate(
        () =>
          document.documentElement.scrollWidth <= document.documentElement.clientWidth &&
          document.documentElement.scrollHeight <= document.documentElement.clientHeight,
      );
      assert.ok(fits, `scrollbars at ${at}`);
    }

    const tapped = extra.mark();
    await deck.tap(await deck.center(slot(0)));
    await extra.wait(tapped, `key ${primary} up`);
    assert.deepEqual(extra.since(tapped), undo);

    await told(extra, 'joined tall');
    await deck.page.waitForFunction(
      () => document.getElementById('deck').style.getPropertyValue('--rows') === '4' &&
        [...document.querySelectorAll('#deck-buttons button')].filter((el) => el.checkVisibility()).length === 9,
      null,
      { timeout: WAIT_MS },
    );
    const tallInfo = await readButtons();
    const rowSingle = tallInfo.find((b) => b.label === 'コピー');
    const rowTall = tallInfo.find((b) => b.label === 'ブラシ');
    assert.ok(Math.abs(rowTall.height - (2 * rowSingle.height + 16)) <= 1, `joined tall height ${rowTall.height}`);
    assert.deepEqual(deck.errors, []);
  });

  // With the phone of the step before, as a new one takes time.
  await extraStep('a button opens its app once, of which the phone is told nothing', async () => {
    await told(extra, 'app');
    await deck.page.locator('#deck-buttons button:text-is("メモ帳"):visible').waitFor();
    const from = extra.mark();
    const app = await on('メモ帳', 1);
    await deck.tap(app);
    await deck.tap(app);
    await extra.wait(from, 'open "メモ帳"');
    await deck.tap(await deck.center(slot(0)));
    await extra.wait(from, `key ${primary} up`);
    assert.deepEqual(extra.since(from), ['open "メモ帳"', ...undo]);
    const configs = deck.received.filter((frame) => typeof frame === 'string');
    assert.ok(configs.at(-1).includes('メモ帳'), 'the button has no name');
    assert.ok(!configs.some((config) => config.includes('WindowsNotepad')), 'the app was sent');
    assert.deepEqual(deck.errors, []);
    await deck.context.close();
  });

  await extraStep('backgrounds cover lazily, obey pen mirrorScreen, and retry on reconnect', async () => {
    await told(extra, 'backgrounds');
    extra.tell('mode touchpad');
    const context = await newContext(browser, { width: 390, height: 760 });
    const fetched = [];
    context.on('request', (request) => {
      const [, id] = request.url().split('/images/');
      if (id) fetched.push(id);
    });
    const bg = await openPhone(context, extra.url);
    await bg.status('');
    const waitShown = (id) =>
      bg.page.waitForFunction(
        (wanted) => {
          const box = document.getElementById('background');
          const img = box?.querySelector('img');
          return box?.classList.contains('shown') && !!img && img.getAttribute('src') === `/images/${wanted}`;
        },
        id,
        { timeout: WAIT_MS },
      );
    const lastConfig = () =>
      JSON.parse(bg.received.findLast((f) => typeof f === 'string' && f.includes('"type":"config"')));
    await bg.page.waitForFunction(
      () => document.getElementById('background')?.classList.contains('shown'),
      null,
      { timeout: WAIT_MS },
    );
    const touchpadBg = lastConfig().background;
    assert.ok(touchpadBg);
    assert.deepEqual(fetched, [touchpadBg]);
    const bgStyle = await bg.page.evaluate(() => {
      const img = document.querySelector('#background img');
      const r = img.getBoundingClientRect();
      const cs = getComputedStyle(img);
      return {
        full: r.width === innerWidth && r.height === innerHeight,
        fit: cs.objectFit,
        pe: cs.pointerEvents,
      };
    });
    assert.deepEqual(bgStyle, { full: true, fit: 'cover', pe: 'none' });

    const moved = extra.mark();
    await bg.start([195, 380, 1]);
    await bg.slide([195, 380, 1], 4);
    await bg.end();
    await extra.wait(moved, (line) => line.startsWith('move '));

    extra.tell('pause');
    await bg.status('一時停止中');
    assert.equal(
      await bg.page.evaluate(() => getComputedStyle(document.getElementById('status')).backgroundColor),
      'rgba(18, 19, 22, 0.88)',
    );
    extra.tell('resume');
    await bg.status('');

    extra.tell('mode pen');
    await bg.page.waitForFunction(
      () => document.getElementById('app')?.dataset.mode === 'pen' &&
        document.getElementById('background')?.classList.contains('shown'),
      null,
      { timeout: WAIT_MS },
    );
    const penBg = lastConfig().background;
    assert.ok(penBg && penBg !== touchpadBg);
    assert.deepEqual(fetched, [touchpadBg, penBg]);
    const penUi = await bg.page.evaluate(() => {
      const sheet = getComputedStyle(document.getElementById('sheet'));
      const name = getComputedStyle(document.getElementById('sheet-name'));
      return { border: sheet.borderColor, shadow: sheet.boxShadow, nameBg: name.backgroundColor };
    });
    assert.equal(penUi.border, 'rgba(255, 255, 255, 0.75)');
    assert.notEqual(penUi.shadow, 'none');
    assert.equal(penUi.nameBg, 'rgba(18, 19, 22, 0.88)');

    const pen = penOf(bg);
    const penFrom = extra.mark();
    await pen('mousePressed', await bg.center('#sheet'), 0.5);
    await extra.wait(penFrom, (t) => t.startsWith('pen contact '));
    await pen('mouseReleased', await bg.center('#sheet'));

    // With screen on, background stays hidden even while paused.
    extra.tell('pause');
    await bg.status('一時停止中');
    await told(extra, 'screen on');
    await bg.page.waitForFunction(
      () => !document.getElementById('background')?.classList.contains('shown'),
      null,
      { timeout: WAIT_MS },
    );
    await told(extra, 'screen off');
    await waitShown(penBg);
    assert.equal(fetched.filter((id) => id === penBg).length, 1);
    extra.tell('resume');
    await bg.status('');

    extra.tell('mode monitor');
    await bg.page.waitForFunction(
      () => document.getElementById('app')?.dataset.mode === 'monitor' &&
        !document.getElementById('background')?.classList.contains('shown'),
      null,
      { timeout: WAIT_MS },
    );

    extra.tell('mode deck');
    await bg.page.waitForFunction(
      () => document.getElementById('app')?.dataset.mode === 'deck',
      null,
      { timeout: WAIT_MS },
    );
    const deckCfg = lastConfig();
    const [bg0, bg1] = [deckCfg.layouts[0].background, deckCfg.layouts[1].background];
    await waitShown(bg0);
    assert.ok(!fetched.includes(bg1), 'layout 2 background fetched before showing');
    const opaque = await bg.page.evaluate(() => [
      getComputedStyle(document.querySelector('#deck-buttons button')).backgroundColor,
      getComputedStyle(document.getElementById('dial')).backgroundColor,
    ]);
    assert.deepEqual(opaque, ['rgb(18, 19, 22)', 'rgb(18, 19, 22)']);

    extra.tell('layout 2');
    await waitShown(bg1);
    extra.tell('layout 3');
    await bg.page.waitForFunction(
      () => !document.getElementById('background')?.classList.contains('shown') &&
        !document.querySelector('#background img'),
      null,
      { timeout: WAIT_MS },
    );
    extra.tell('layout 1');
    await waitShown(bg0);
    assert.deepEqual(bg.errors, []);
    await bg.context.close();

    // Failed background stays black and retries once on reconnect.
    const retryCtx = await newContext(browser, { width: 390, height: 760 });
    let bgAsked = 0;
    retryCtx.on('request', (request) => {
      if (request.url().endsWith(`/images/${bg0}`)) bgAsked++;
    });
    const cut = (route) => route.abort();
    await retryCtx.route(`**/images/${bg0}`, cut);
    const retryBg = await openPhone(retryCtx, extra.url);
    await retryBg.status('');
    await retryBg.page.locator(slot(0)).waitFor();
    await sleep(100);
    assert.equal(
      await retryBg.page.evaluate(() => document.getElementById('background').classList.contains('shown')),
      false,
    );
    await retryCtx.unroute(`**/images/${bg0}`, cut);
    extra.tell('pause');
    await retryBg.status('一時停止中');
    extra.tell('resume');
    await retryBg.status('');
    await sleep(100);
    assert.equal(bgAsked, 1);
    await retryBg.setHidden(true);
    await retryBg.status('接続中…');
    await retryBg.setHidden(false);
    await retryBg.page.waitForFunction(
      (wanted) => {
        const box = document.getElementById('background');
        const img = box?.querySelector('img');
        return box?.classList.contains('shown') && !!img && img.getAttribute('src') === `/images/${wanted}`;
      },
      bg0,
      { timeout: WAIT_MS },
    );
    assert.equal(bgAsked, 2);
    assert.deepEqual(retryBg.errors, []);
    await retryBg.context.close();
  });
}

const binary = buildServer();
const started = performance.now();
const limit = setTimeout(() => {
  console.error(`FAIL - the E2E took more than ${TIME_LIMIT_MS / 1000}s`);
  process.exit(1);
}, TIME_LIMIT_MS);

let browser;
try {
  const host = lanAddress();
  // The headless shell can send WebSockets to a proxy named in the environment
  // even with --no-proxy-server, so the address under test is exempted as well.
  const exempt = [process.env.no_proxy ?? process.env.NO_PROXY, host].filter(Boolean).join(',');
  browser = await chromium.launch({
    args: ['--no-proxy-server'],
    env: { ...process.env, no_proxy: exempt, NO_PROXY: exempt },
  });
  await main(browser, binary, host);
  console.log(`E2E passed in ${((performance.now() - started) / 1000).toFixed(1)}s`);
} catch (error) {
  console.error(error);
  process.exitCode = 1;
} finally {
  children.forEach((child) => child.kill());
  const closed = await Promise.race([
    Promise.resolve(browser?.close()).then(
      () => true,
      () => false,
    ),
    sleep(CLOSE_MS, false, { ref: false }),
  ]);
  clearTimeout(limit);
  if (!closed) {
    console.error('FAIL - the browser did not close');
    process.exit(1);
  }
}
