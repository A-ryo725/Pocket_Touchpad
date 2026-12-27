const { chromium } = require('playwright');
const { spawn } = require('node:child_process');
(async () => {
  const app = spawn(process.argv[2]);
  let out = '';
  app.stdout.on('data', (d) => (out += d));
  while (!/http\S+/.test(out)) await new Promise((r) => setTimeout(r, 50));
  const browser = await chromium.launch({ channel: 'msedge', args: ['--no-proxy-server'] });
  const page = await browser.newPage();
  await page.goto(/http\S+/.exec(out)[0]);
  await page.evaluate(() => (location.hash = 's=6'));
  await page.click('#go', { timeout: 15000 });
  await page.waitForFunction(() => document.querySelector('#result').textContent, null, { timeout: 15000 });
  const text = await page.textContent('#result');
  console.log(text);
  app.kill();
  process.exit(text.includes('届きませんでした') ? 1 : 0);
})().catch((e) => { console.log(e.message.replace(/t=\w+/g, 't=…')); process.exit(1); });
