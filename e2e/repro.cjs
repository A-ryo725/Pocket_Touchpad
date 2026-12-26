const { chromium } = require('playwright');
const { spawn } = require('node:child_process');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
(async () => {
  const app = spawn(process.argv[2], [], {
    stdio: 'inherit',
    env: { ...process.env, RUST_BACKTRACE: '1', WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9222' },
  });
  let alive = true;
  app.on('exit', (code, signal) => { alive = false; console.log('APP EXIT', code, signal); });
  let desk;
  for (let i = 0; i < 40 && !desk; i++) { try { desk = await chromium.connectOverCDP('http://127.0.0.1:9222'); } catch { await sleep(500); } }
  const win = desk.contexts()[0].pages()[0];
  await sleep(2000);
  const state = () => win.evaluate(() => window.__TAURI_INTERNALS__.invoke('get_state'));
  const s = await state();
  const url = JSON.stringify(s).match(/http:\/\/[^"]+/)[0];
  console.log('host', new URL(url).host);
  const edge = await chromium.launch({ channel: 'msedge', args: ['--no-proxy-server'] });
  const page = await (await edge.newContext({ hasTouch: true, viewport: { width: 1180, height: 820 } })).newPage();
  page.on('console', (m) => console.log('console', m.text()));
  page.on('pageerror', (e) => console.log('pageerror', e.message));
  page.on('websocket', (w) => { console.log('ws open'); w.on('close', () => console.log('ws close')); w.on('framereceived', (f) => typeof f.payload === 'string' && console.log('got', f.payload.slice(0, 60))); w.on('framesent', (f) => typeof f.payload === 'string' && console.log('sent', f.payload.slice(0, 60))); });
  await page.goto(url);
  const look = async (what, n = 4) => { for (let i = 0; i < n; i++) { await sleep(1000); console.log(what, JSON.stringify({ alive, status: await page.locator('#status').textContent().catch(String), video: await page.locator('video').evaluate((v) => [v.hidden, v.videoWidth, v.videoHeight, v.currentTime]), pc: alive && (await state().catch(String)).status })); } };
  await look('plain', 3);
  for (const name of ['penMode', 'mirrorScreen']) {
    await win.locator(`[data-setting=${name}]`).evaluate((e) => e.click());
    await look(name, name === 'penMode' ? 3 : 10);
  }
  await page.reload();
  await look('reloaded', 8);
  app.kill(); process.exit(0);
})().catch((e) => { console.log('SCRIPT', e); process.exit(1); });
