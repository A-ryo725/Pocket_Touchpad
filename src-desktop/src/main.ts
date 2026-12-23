import * as api from './api';
import type { AppState } from './api';
import { createShortcutEditor } from './editor';
import { createGestureSettings } from './gestures';
import { icon } from './icon';
import { bindControls, createStore, showSettings } from './settings';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const form = $<HTMLFormElement>('settings');
const qr = $<HTMLImageElement>('qr');
const network = $<HTMLSelectElement>('network');

let latest: AppState | null = null;
let failure: string | null = null;
let shownNetworks = '';
let shownNotices = '';

function setText(id: string, text: string) {
  const element = $(id);
  if (element.textContent !== text) element.textContent = text;
}

function showNotices() {
  const messages = (latest?.notices ?? []).map((text) => ({ text, kind: 'warning' }));
  if (failure) messages.push({ text: failure, kind: 'error' });
  // Unchanged text must stay, or a screen reader announces it again.
  const signature = JSON.stringify(messages);
  if (signature === shownNotices) return;
  shownNotices = signature;
  $('notices').replaceChildren(
    ...messages.map(({ text, kind }) => {
      const line = document.createElement('p');
      line.className = kind;
      line.append(icon(kind), text);
      return line;
    }),
  );
}

function showConnection(state: AppState) {
  const { problem, url, qrSvg, status } = state;
  qr.hidden = !qrSvg;
  if (qrSvg && qr.dataset.url !== url) {
    qr.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(qrSvg)}`;
    qr.dataset.url = url ?? '';
  }
  $('problem').hidden = !problem;
  setText('problem-title', problem?.title ?? '');
  setText('problem-detail', problem?.detail ?? '');

  $('status').classList.toggle('connected', status.connected);
  $('status').classList.toggle('failed', !status.connected && !!problem);
  setText('status', status.connected ? 'スマホ接続中' : problem ? '接続できません' : '接続待ち');
  setText(
    'hint',
    status.connected
      ? '別のスマホをつなぐには、\n「切断してQRを更新」を押します。'
      : url
        ? 'PCと同じWi-Fiのスマホで\nQRコードを読み取ってください。'
        : '',
  );
  setText('url', url ?? '');
  $('firewall').hidden = status.connected || !url;

  const ms = (value: number | null) => (value === null ? '–' : `${value.toFixed(1)} ms`);
  $('rtt').hidden = !status.connected;
  setText('rtt-median', ms(status.rttMedianMs));
  setText('rtt-p95', ms(status.rttP95Ms));
}

function showNetworks(state: AppState) {
  const { candidates, ip, settings } = state;
  const chosen = settings.preferredIp;
  const signature = JSON.stringify([candidates, ip, chosen]);
  // An open list must not be rebuilt under the pointer; `blur` catches up.
  if (signature !== shownNetworks && document.activeElement !== network) {
    shownNetworks = signature;
    rebuildNetworks(state);
  }
  // Also when focused, so a refused choice does not stay on screen.
  const value = chosen ?? '';
  if (network.value !== value) network.value = value;
}

function rebuildNetworks({ candidates, ip, settings }: AppState) {
  const chosen = settings.preferredIp;
  const options = [
    new Option(!chosen && ip ? `自動（${ip}）` : '自動', ''),
    ...candidates.map(
      (c) => new Option(`${c.name}（${c.ip}）${c.isVirtual ? '・仮想' : ''}`, c.ip),
    ),
  ];
  if (chosen && !candidates.some((c) => c.ip === chosen)) {
    options.push(new Option(`${chosen}（見つかりません）`, chosen));
  }
  network.replaceChildren(...options);
}

function render(state: AppState) {
  latest = state;
  showConnection(state);
  showNetworks(state);
  showSettings(form, state.settings);
  shortcuts.show(state.settings.shortcuts, state.os);
  gestures.show(state.settings.gestures, state.settings.shortcuts, state.os);
  showNotices();
}

const store = createStore({
  update: api.updateSettings,
  reload: api.getState,
  show: render,
  fail(message) {
    failure = message;
    showNotices();
  },
});

const shortcuts = createShortcutEditor({
  change: store.change,
  reset: () => store.run(api.resetShortcuts),
});

const gestures = createGestureSettings({ change: store.change, record: shortcuts.record });

bindControls(form, store.change);
network.addEventListener('change', () => {
  const ip = network.value || null;
  store.run(() => api.selectIp(ip));
});
network.addEventListener('blur', () => latest && showNetworks(latest));
$('regenerate').addEventListener('click', () => store.run(api.regenerate));

async function start() {
  await api.onState(store.receive);
  // As a command, so that its settings are taken.
  store.run(api.getState);
}

start().catch((error) => {
  failure = `設定を表示できませんでした。(${error})`;
  showNotices();
});
