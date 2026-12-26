const { chromium } = require('playwright');
const { spawn } = require('node:child_process');
const { readFileSync } = require('node:fs');
const { networkInterfaces, tmpdir } = require('node:os');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
(async () => {
  const file = tmpdir() + '/pp-token';
  const app = spawn(process.argv[2], [], { stdio: 'inherit', env: { ...process.env, POCKETPAD_CI_TOKEN: file } });
  let alive = true, token;
  app.on('exit', (code) => { alive = false; console.log('APP EXIT', code); });
  for (let i = 0; i < 40 && !token; i++) { await sleep(500); try { token = readFileSync(file, 'utf8'); } catch {} }
  console.log('token', !!token);
  const edge = await chromium.launch({ channel: 'msedge', args: ['--no-proxy-server'] });
  const lan = Object.values(networkInterfaces()).flat().find((i) => i.family === 'IPv4' && !i.internal).address;
  for (const host of [lan, '127.0.0.1']) {
    const page = await (await edge.newContext({ hasTouch: true })).newPage();
    page.on('pageerror', (e) => console.log('pageerror', e.message));
    page.on('websocket', (w) => { console.log('ws open'); w.on('close', () => console.log('ws close')); });
    await page.goto(`http://${host}:47800/?t=${token}`);
    for (let i = 0; i < 6; i++) { await sleep(1000); console.log('plain', alive, JSON.stringify(await page.locator('#status').textContent())); }
    await page.close();
    await sleep(500);
  }
  app.kill(); process.exit(0);
})().catch((e) => { console.log('SCRIPT', e.message.replace(/t=\w+/g, 't=…')); process.exit(1); });
