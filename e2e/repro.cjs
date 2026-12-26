const { chromium, webkit } = require('playwright');
const { spawn } = require('node:child_process');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function run(name, launch) {
  console.log('=====', name);
  const app = spawn(process.argv[2], ['--pen', '--port', '0'], { stdio: ['pipe', 'pipe', 'inherit'] });
  let alive = true, out = '';
  app.on('exit', (code) => { alive = false; console.log('APP EXIT', code); });
  app.stdout.on('data', (d) => (out += d));
  while (!/URL (\S+)/.test(out)) await sleep(50);
  const url = /URL (\S+)/.exec(out)[1];
  const browser = await launch();
  const page = await (await browser.newContext({ hasTouch: true, viewport: { width: 1180, height: 820 } })).newPage();
  page.on('console', (m) => console.log('console', m.text()));
  page.on('pageerror', (e) => console.log('pageerror', e.message));
  page.on('websocket', (w) => { console.log('ws open'); w.on('close', () => console.log('ws close')); for (const d of ['framereceived', 'framesent']) w.on(d, (f) => typeof f.payload === 'string' && console.log(d, f.payload.slice(0, 50))); });
  await page.goto(url);
  const look = async (what, n) => { for (let i = 0; i < n; i++) { await sleep(1000); console.log(what, alive, JSON.stringify([await page.locator('#status').textContent(), await page.locator('video').evaluate((v) => [v.hidden, v.videoWidth, v.videoHeight, v.currentTime, typeof RTCPeerConnection])])); } };
  await look('plain', 3);
  app.stdin.write('screen on\n');
  await look('screen', 10);
  await page.reload();
  await look('reloaded', 6);
  await browser.close(); app.kill();
}
(async () => {
  await run('edge', () => chromium.launch({ channel: 'msedge', args: ['--no-proxy-server'] }));
  await run('webkit', () => webkit.launch());
  process.exit(0);
})().catch((e) => { console.log('SCRIPT', e); process.exit(1); });
