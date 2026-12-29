// @vitest-environment happy-dom
import { expect, it, vi } from 'vitest';
import type { AppState } from './api';
import { loadPage } from './dom';

const state = {
  url: null,
  qrSvg: null,
  ip: '192.168.1.2',
  candidates: [
    { ip: '192.168.1.2', name: 'Wi-Fi', isVirtual: false },
    { ip: '10.0.0.2', name: 'Ethernet', isVirtual: false },
  ],
  problem: null,
  settings: {
    mode: 'touchpad',
    preferredIp: null,
    shortcuts: [],
    gestures: {
      swipeUp: { type: 'none' },
      swipeDown: { type: 'none' },
      swipeLeft: { type: 'none' },
      swipeRight: { type: 'none' },
      tap: { type: 'none' },
    },
    pauseHotkey: { enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyP' },
    openHotkey: { enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyO' },
  },
  status: {
    connected: false,
    paused: false,
    rttMedianMs: null,
    rttP95Ms: null,
    receiveRate: 0,
    pageReached: false,
    phoneSeen: false,
    screenProblem: null,
  },
  os: 'windows',
  notices: [],
  hotkeys: {
    pause: { active: true, refused: null, clash: false },
    open: { active: true, refused: null, clash: false },
  },
  launch: { autostart: 'off', startMenu: false, temporary: false, offer: false },
  display: { driver: 'none', busy: false, restart: false, message: null },
} as unknown as AppState;

/** What the app would emit, and what it was asked. */
const app = vi.hoisted(() => ({
  emit: (_: unknown) => {},
  /** The PC asking the window to go. */
  askToHide: () => {},
  hidden: 0,
  touched: 0,
  paused: [] as boolean[],
  recording: [] as boolean[],
  installed: 0,
}));

vi.mock('./api', () => ({
  getState: async () => state,
  onState: async (handler: (state: unknown) => void) => {
    app.emit = handler;
    return () => {};
  },
  updateSettings: async () => state,
  resetShortcuts: async () => state,
  regenerate: async () => state,
  setPaused: async (paused: boolean) => {
    app.paused.push(paused);
    return { ...state, status: { ...state.status, paused } };
  },
  setHotkey: async () => state,
  onAutoHide: async (handler: () => void) => {
    app.askToHide = handler;
    return () => {};
  },
  touched: async () => {
    app.touched++;
  },
  autoHide: async () => {
    app.hidden++;
  },
  setRecording: async (recording: boolean) => {
    app.recording.push(recording);
  },
  selectIp: async () => {
    throw 'refused';
  },
  installDisplay: async () => {
    app.installed++;
    return state;
  },
  removeDisplay: async () => state,
  licenses: async () => [{ name: 'A driver', text: 'MIT License' }],
}));

const settle = () => new Promise((resolve) => setTimeout(resolve));

it('goes back to the chosen network when choosing another fails', async () => {
  loadPage();
  await import('./main');
  await settle();
  const network = document.getElementById('network') as HTMLSelectElement;
  expect(network.options).toHaveLength(3);

  network.focus();
  network.value = '10.0.0.2';
  network.dispatchEvent(new Event('change'));
  await settle();

  expect(network.value).toBe('');
  expect(document.getElementById('notices')!.textContent).toContain('refused');
});

it('goes when asked, unless something is showing', async () => {
  // A command that works takes away the failure of the test above.
  app.emit(state);
  document.getElementById('regenerate')!.click();
  await settle();
  const connected = { ...state, status: { ...state.status, connected: true } };
  const asked = () => {
    const before = app.hidden;
    app.askToHide();
    return app.hidden - before;
  };
  app.emit(connected);
  expect(asked()).toBe(1);
  app.emit({ ...connected, notices: ['設定を保存できませんでした。'] });
  expect(asked()).toBe(0);
  app.emit({ ...connected, problem: { title: 'x', detail: 'y' } });
  expect(asked()).toBe(0);
  app.emit({ ...connected, status: { ...connected.status, paused: true } });
  expect(asked()).toBe(0);
  app.emit({ ...connected, launch: { ...state.launch, temporary: true } });
  expect(asked()).toBe(0);
  app.emit({ ...connected, display: { ...state.display, busy: true } });
  expect(asked()).toBe(0);
  app.emit(connected);
  // The settings are taken again once the work on the driver is done.
  await settle();
  app.emit(connected);
  const dialog = document.getElementById('diagnosis') as HTMLDialogElement;
  dialog.showModal();
  expect(asked()).toBe(0);
  dialog.close();
  expect(asked()).toBe(1);
  expect(app.touched).toBe(0);
});

it('mentions the firewall only while a phone could be waiting to get through', () => {
  const hint = () => document.getElementById('firewall')!;
  app.emit({ ...state, url: 'http://192.168.1.2:47800/?t=abc' });
  expect(hint().hidden).toBe(false);
  expect(hint().textContent).toBe('ページが開かないときは、ファイアウォールの許可を確認してください。');
  app.emit({ ...state, url: 'http://x/', status: { ...state.status, connected: true } });
  expect(hint().hidden).toBe(true);
  app.emit(state); // No address, so there is no page to open.
  expect(hint().hidden).toBe(true);
});

it('shows no address of this PC beside the code', () => {
  const url = 'http://192.168.1.2:47800/?t=abc';
  // A list in use is left as it is.
  document.getElementById('network')!.blur();
  app.emit({ ...state, url, ip: '192.168.1.2', candidates: [] });
  const auto = document.querySelector<HTMLOptionElement>('#network option[value=""]')!;
  expect(auto.textContent).toBe('自動');
  expect(document.getElementById('connection')!.textContent).not.toContain('192.168.1.2');
  app.emit(state);
});

const $ = (id: string) => document.getElementById(id)!;
const connected = (status: object = {}) => ({
  ...state,
  url: 'http://192.168.1.2:47800/?t=abc',
  status: { ...state.status, connected: true, ...status },
});

it('pauses and resumes, and shows which it is', async () => {
  app.emit(connected());
  const button = $('pause') as HTMLButtonElement;
  expect(button.textContent).toBe('一時停止');

  button.click();
  await settle();
  expect(app.paused).toEqual([true]);
  app.emit(connected({ paused: true }));
  expect($('status').textContent).toBe('一時停止中');
  expect($('status').classList.contains('paused')).toBe(true);
  expect($('hint').textContent).toContain('届きません');
  expect(button.textContent).toBe('再開');

  button.click();
  await settle();
  expect(app.paused).toEqual([true, false]);
  app.emit(connected());
  expect($('status').textContent).toBe('スマホ接続中');
});

it('says it is paused with no phone there too', () => {
  app.emit({ ...state, status: { ...state.status, paused: true } });
  expect($('status').textContent).toBe('一時停止中');
  expect($('pause').textContent).toBe('再開');
  app.emit(state);
  expect($('status').textContent).toBe('接続待ち');
});

it('shows how much comes from the phone', () => {
  app.emit(connected({ receiveRate: 118 }));
  expect($('rate').textContent).toBe('118 回/秒');
  expect($('rtt').textContent).toContain('受信回数');
  app.emit(connected());
  expect($('rate').textContent).toBe('0 回/秒');
});

it('says at the top that the hotkey was refused', () => {
  app.emit({
    ...state,
    hotkeys: {
      pause: { active: false, refused: { modifiers: ['ctrl', 'alt'], key: 'KeyP' }, clash: false },
      open: { active: false, refused: { modifiers: ['ctrl', 'alt'], key: 'KeyO' }, clash: false },
    },
  });
  expect($('notices').textContent).toContain('Ctrl + Alt + P は登録できませんでした');
  expect($('notices').textContent).toContain('Ctrl + Alt + O は登録できませんでした');
  app.emit(state);
  expect($('notices').textContent).not.toContain('登録できません');
});

it('tells the PC when a key is being recorded, in order', async () => {
  app.emit(state);
  $('add').click();
  $('record').click();
  $('record').click();
  $('record').click();
  (document.getElementById('editor') as HTMLDialogElement).close();
  await settle();
  expect(app.recording).toEqual([true, false, true, false]);
});

it('lists the licences and installs only when the button is pressed', async () => {
  expect($('licenses').textContent).toContain('A driver');
  app.emit({ ...state, settings: { ...state.settings, mode: 'monitor' } });
  await settle();
  expect(app.installed).toBe(0);
  $('driver-install').click();
  await settle();
  expect(app.installed).toBe(1);
});

it('keeps the tab, the scroll and the focus while states come', () => {
  const tab = $('tab-startup');
  tab.click();
  tab.focus();
  const main = document.querySelector('main')!;
  main.scrollTop = 40;
  app.emit(state);
  app.emit(connected());
  app.emit({ ...state, launch: { ...state.launch, autostart: 'blocked' } });
  app.emit(state);
  expect(tab.getAttribute('aria-selected')).toBe('true');
  expect($('panel-startup').hidden).toBe(false);
  expect($('panel-home').hidden).toBe(true);
  expect(main.scrollTop).toBe(40);
  expect(document.activeElement).toBe(tab);
});
