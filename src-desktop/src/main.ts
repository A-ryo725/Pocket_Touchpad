import * as api from './api';
import type { AppState } from './api';
import { watchAutoHide } from './autohide';
import { createDeckSettings } from './deck';
import { createDiagnosis } from './diagnosis';
import { createShortcutEditor } from './editor';
import { TOUCHPAD_SHORTCUTS_ENABLED } from './features';
import { createGestureSettings } from './gestures';
import { createHotkeySettings, hotkeyWarning } from './hotkey';
import { icon } from './icon';
import { BACKGROUND_SIDE, createImageField } from './image';
import { createMonitorSettings, showLicenses } from './monitor';
import { bindControls, createStore, showScreenProblem } from './settings';
import { createStartup } from './startup';
import { createTabs } from './tabs';
import { createThemeSettings } from './theme';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const form = $<HTMLFormElement>('settings');
const qr = $<HTMLImageElement>('qr');
const network = $<HTMLSelectElement>('network');
const pause = $<HTMLButtonElement>('pause');

let latest: AppState | null = null;
let failure: string | null = null;
let shownNetworks = '';
let shownNotices = '';

function setText(id: string, text: string) {
  const element = $(id);
  if (element.textContent !== text) element.textContent = text;
}

function showNotices() {
  const warnings = [...(latest?.notices ?? [])];
  const refused = latest && hotkeyWarning(latest);
  if (refused) warnings.push(refused);
  const messages = warnings.map((text) => ({ text, kind: 'warning' }));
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

  const { connected, paused } = status;
  $('connection').classList.toggle('connected', connected && !problem);
  $('connection').classList.toggle('paused', paused);
  $('status').classList.toggle('connected', connected && !paused);
  $('status').classList.toggle('failed', !connected && !!problem);
  $('status').classList.toggle('paused', paused && (connected || !problem));
  setText(
    'status',
    !connected && problem
      ? '接続できません'
      : paused
        ? '一時停止中'
        : connected
          ? '接続中'
          : '接続待ち',
  );
  pause.disabled = false;
  pause.classList.toggle('primary', paused);
  const action = paused ? '再開' : '一時停止';
  if (pause.textContent !== action) pause.textContent = action;
  setText(
    'hint',
    paused && (connected || url)
      ? '入力を停止しています'
      : !connected && url
        ? '同じWi-Fiの端末で読み取り'
        : '',
  );
  setText('regenerate-label', connected ? '切断してQRを更新' : 'QRを更新');

  const ms = (value: number | null) => (value === null ? '–' : `${value.toFixed(1)} ms`);
  $('rtt').hidden = !status.connected;
  setText('rtt-median', ms(status.rttMedianMs));
  setText('rtt-p95', ms(status.rttP95Ms));
  setText('rate', `${status.receiveRate} 回/秒`);
}

function showNetworks(state: AppState) {
  const { candidates, settings } = state;
  const chosen = settings.preferredIp;
  const signature = JSON.stringify([candidates, chosen]);
  // An open list must not be rebuilt under the pointer; `blur` catches up.
  if (signature !== shownNetworks && document.activeElement !== network) {
    shownNetworks = signature;
    rebuildNetworks(state);
  }
  // Also when focused, so a refused choice does not stay on screen.
  const value = chosen ?? '';
  if (network.value !== value) network.value = value;
}

function rebuildNetworks({ candidates, settings }: AppState) {
  const chosen = settings.preferredIp;
  const options = [
    new Option('自動', ''),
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
  diagnosis.show(state);
  monitor.show(state);
  if ($('touchpad-background').closest<HTMLElement>('[data-touchpad-only]')!.hidden) {
    touchpadBg.reset();
  } else {
    touchpadBg.show(state.settings.touchpadBackground);
  }
  if ($('pen-background').hidden) penBg.reset();
  else penBg.show(state.settings.penBackground);
  showScreenProblem(state.status.screenProblem);
  hotkey.show(state);
  startup.show(state);
  theme.show(state.settings.theme);
  if (TOUCHPAD_SHORTCUTS_ENABLED) shortcuts.show(state.settings.shortcuts, state.os);
  gestures.show(
    state.settings.gestures,
    TOUCHPAD_SHORTCUTS_ENABLED ? state.settings.shortcuts : [],
    state.os,
  );
  deck.show(state.settings.deck, state.os);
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

/** One after the other, so that taking the hotkey back cannot overtake letting go. */
let told = Promise.resolve();

const shortcuts = createShortcutEditor({
  change: store.change,
  reset: () => store.run(api.resetShortcuts),
  recording(on) {
    told = told
      .then(() => api.setRecording(on))
      .catch((error) => {
        failure = `操作を完了できませんでした。(${error})`;
        showNotices();
      });
  },
});

const gestures = createGestureSettings({ change: store.change, record: shortcuts.record });

const deck = createDeckSettings({
  change: store.change,
  reset: (index) => store.run(() => api.resetLayout(index)),
  record: shortcuts.record,
});

const hotkey = createHotkeySettings({
  set: (chosen) => store.run(() => api.setHotkey(chosen)),
  record: shortcuts.record,
});

const startup = createStartup({
  setAutostart: (on) => store.run(() => api.setAutostart(on)),
  setStartMenu: (on) => store.run(() => api.setStartMenu(on)),
  answer: (autostart, startMenu) => store.run(() => api.answerOffer(autostart, startMenu)),
});

const theme = createThemeSettings({ change: store.change });

const diagnosis = createDiagnosis();

createTabs();

const monitor = createMonitorSettings(form, {
  change: store.change,
  install: api.installDisplay,
  remove: api.removeDisplay,
  reload: () => store.run(api.getState),
});

const touchpadBg = createImageField({
  of: 'タッチパッドの背景の',
  side: BACKGROUND_SIDE,
  change: (touchpadBackground) => store.change({ touchpadBackground }),
});
$('touchpad-background').append(touchpadBg.element);

const penBg = createImageField({
  of: 'ペンタブの背景の',
  side: BACKGROUND_SIDE,
  change: (penBackground) => store.change({ penBackground }),
});
$('pen-background').append(penBg.element);

const autoHide = watchAutoHide({
  // Left to close, the window is at worst one the user opens again.
  touched: () => void api.touched().catch(() => {}),
  hide: () => void api.autoHide().catch(() => {}),
  keep: () =>
    !latest ||
    store.unsaved() ||
    deck.editing() ||
    // A file being chosen or kept; a role of the dial asks with no dialog open.
    document.querySelector('[data-busy]') !== null ||
    latest.display.busy ||
    latest.status.paused ||
    latest.launch.temporary ||
    !$('problem').hidden ||
    $('notices').childElementCount > 0 ||
    document.querySelector('dialog[open]') !== null,
});

bindControls(form, monitor.change);
network.addEventListener('change', () => {
  const ip = network.value || null;
  store.run(() => api.selectIp(ip));
});
network.addEventListener('blur', () => latest && showNetworks(latest));
$('regenerate').addEventListener('click', () => store.run(api.regenerate));
pause.addEventListener('click', () => {
  const paused = !latest?.status.paused;
  store.run(() => api.setPaused(paused));
});
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && document.activeElement instanceof HTMLElement && document.activeElement.matches('.tip')) {
    document.activeElement.blur();
  }
});

async function start() {
  await api.onAutoHide(autoHide.ask);
  await api.onState(store.receive);
  await api.onDeckLayout((selected) => {
    if (!deck.editing()) store.selectLayout(selected);
  });
  // As a command, so that its settings are taken.
  store.run(api.getState);
  // Without them the window works all the same.
  api.licenses().then(showLicenses, () => {});
}

start().catch((error) => {
  failure = `設定を表示できませんでした。(${error})`;
  showNotices();
});
