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
    openHotkey: { enabled: true, modifiers: ['ctrl', 'alt'], key: 'KeyO' },
    theme: 'auto',
    deck: {
      selected: 0,
      layouts: ['お絵かき', '動画編集', '普段使い'].map((name) => ({
        name,
        dial: [{ label: 'ズーム', type: 'zoom' }],
        buttons: Array(12).fill(null),
      })),
    },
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
  hotkey: { active: true, refused: null },
  launch: { autostart: 'off', startMenu: false, temporary: false, offer: false },
  display: { driver: 'none', busy: false, restart: false, message: null },
} as unknown as AppState;

/** What the app would emit, and what it was asked. */
const app = vi.hoisted(() => ({
  emit: (_: unknown) => {},
  emitDeckLayout: (_: number) => {},
  /** The PC asking the window to go. */
  askToHide: () => {},
  hidden: 0,
  touched: 0,
  paused: [] as boolean[],
  recording: [] as boolean[],
  installed: 0,
  reset: [] as number[],
  savedSettings: [] as unknown[],
  addImage: (_bytes: Uint8Array) => Promise.resolve('bg1'),
}));

vi.mock('./api', () => ({
  getState: async () => state,
  onState: async (handler: (state: unknown) => void) => {
    app.emit = handler;
    return () => {};
  },
  onDeckLayout: async (handler: (selected: number) => void) => {
    app.emitDeckLayout = handler;
    return () => {};
  },
  updateSettings: async (settings: unknown) => {
    app.savedSettings.push(settings);
    return { ...state, settings };
  },
  resetShortcuts: async () => state,
  resetLayout: async (index: number) => {
    app.reset.push(index);
    return state;
  },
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
  addImage: (bytes: Uint8Array) => app.addImage(bytes),
  getImage: async () => new ArrayBuffer(4),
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

it('omits the redundant firewall note from the connection pane', () => {
  expect(document.getElementById('firewall')).toBeNull();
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
  expect($('regenerate-label').textContent).toBe('切断してQRを更新');

  button.click();
  await settle();
  expect(app.paused).toEqual([true]);
  app.emit(connected({ paused: true }));
  expect($('status').textContent).toBe('一時停止中');
  expect($('status').classList.contains('paused')).toBe(true);
  expect($('hint').textContent).toBe('入力を停止しています');
  expect(button.textContent).toBe('再開');

  button.click();
  await settle();
  expect(app.paused).toEqual([true, false]);
  app.emit(connected());
  expect($('status').textContent).toBe('接続中');
  expect($('hint').textContent).toBe('');
});

it('says what to read the code with', () => {
  app.emit({ ...state, url: 'http://192.168.1.2:47800/?t=abc' });
  expect($('hint').textContent).toBe('同じWi-Fiの端末で読み取り');
  expect($('regenerate-label').textContent).toBe('QRを更新');
  app.emit(state);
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
  expect($('rtt').textContent).toContain('受信');
  app.emit(connected());
  expect($('rate').textContent).toBe('0 回/秒');
});

it('says at the top that the hotkey was refused', () => {
  app.emit({
    ...state,
    hotkey: { active: false, refused: { modifiers: ['ctrl', 'alt'], key: 'KeyO' } },
  });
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

it('resets a layout of the deck through the PC', async () => {
  app.emit(state);
  $('deck-reset').click();
  (document.getElementById('confirm-layout') as HTMLDialogElement).close('reset');
  await settle();
  expect(app.reset).toEqual([0]);
});

it('stays while a name of the deck is being typed', async () => {
  app.emit(connected());
  await settle();
  const asked = () => {
    const before = app.hidden;
    app.askToHide();
    return app.hidden - before;
  };
  const name = document.getElementById('deck-name') as HTMLInputElement;
  expect(name.value).toBe('お絵かき');
  name.focus();
  expect(asked()).toBe(1);
  name.value = 'CL';
  expect(asked()).toBe(0);
  name.value = 'お絵かき';
  expect(asked()).toBe(1);
});

it('stays while an image is being chosen for a role of the dial', async () => {
  app.emit(connected());
  await settle();
  const asked = () => {
    const before = app.hidden;
    app.askToHide();
    return app.hidden - before;
  };
  const row = $('deck-roles').querySelector('li')!;
  const input = row.querySelector<HTMLInputElement>('input[type="file"]')!;
  // The chooser of a real window; nothing here is to open.
  input.click = () => {};
  expect(asked()).toBe(1);
  // As a screen reader does it, with no press of a pointer or a key.
  [...row.querySelectorAll('button')].find((b) => b.textContent === '画像を選ぶ')!.click();
  expect(document.querySelector('dialog[open]')).toBeNull();
  expect(asked()).toBe(0);
  input.dispatchEvent(new Event('cancel'));
  expect(asked()).toBe(1);
});

it('chooses, removes, and resets touchpad and pen backgrounds and blocks autoHide while saving', async () => {
  const { chooseFile, standInForDrawing } = await import('./dom');
  standInForDrawing();
  let finishAdd!: (id: string) => void;
  app.addImage = () => new Promise<string>((res) => (finishAdd = res));
  app.savedSettings = [];

  $('tab-home').click();
  const asked = () => {
    const before = app.hidden;
    app.askToHide();
    return app.hidden - before;
  };
  const tpBg = $('touchpad-background');
  const penBg = $('pen-background');
  const setMode = (value: string) => {
    const radio = document.querySelector<HTMLInputElement>(`input[name="mode"][value="${value}"]`)!;
    radio.checked = true;
    radio.dispatchEvent(new Event('input', { bubbles: true }));
  };
  setMode('touchpad');
  await settle();
  expect(tpBg.closest('[hidden]')).toBeNull();
  expect(penBg.hidden).toBe(true);

  chooseFile(tpBg);
  expect(asked()).toBe(0);
  await new Promise((res) => setTimeout(res, 20));
  finishAdd('tp1');
  await new Promise((res) => setTimeout(res, 20));
  expect(app.savedSettings.at(-1)).toMatchObject({ touchpadBackground: 'tp1' });
  expect(asked()).toBe(1);

  [...tpBg.querySelectorAll('button')].find((b) => b.textContent === '外す')!.click();
  await settle();
  expect((app.savedSettings.at(-1) as Record<string, unknown>).touchpadBackground).toBeUndefined();

  // Switch to pen mode (mirrorScreen off): penBg visible, choosing and hiding resets pending save.
  setMode('pen');
  await settle();
  expect(penBg.hidden).toBe(false);
  chooseFile(penBg);
  expect(asked()).toBe(0);
  const beforeHide = app.savedSettings.length;
  const mirror = document.querySelector<HTMLInputElement>('[data-setting="mirrorScreen"]')!;
  mirror.checked = true;
  mirror.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  expect(penBg.hidden).toBe(true);
  finishAdd('pen1');
  await new Promise((res) => setTimeout(res, 20));
  expect(app.savedSettings).toHaveLength(beforeHide + 1); // only mirrorScreen: true, no penBackground
  expect((app.savedSettings.at(-1) as Record<string, unknown>).penBackground).toBeUndefined();
  expect(penBg.querySelector('[data-busy]')).toBeNull();
});

it('syncs the active deck tab on deck-layout events unless editing', async () => {
  const mode = document.querySelector<HTMLInputElement>('input[name="mode"][value="deck"]')!;
  mode.checked = true;
  mode.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  const tabs = () => [...document.querySelectorAll<HTMLButtonElement>('#deck-tabs [role="tab"]')];
  expect(tabs()[0]!.getAttribute('aria-selected')).toBe('true');

  app.emitDeckLayout(2);
  await settle();
  expect(tabs()[2]!.getAttribute('aria-selected')).toBe('true');

  // While editing the layout name, do not clobber the tab.
  const nameInput = document.getElementById('deck-name') as HTMLInputElement;
  nameInput.focus();
  nameInput.value = '編集中';
  nameInput.dispatchEvent(new Event('input', { bubbles: true }));
  app.emitDeckLayout(1);
  await settle();
  expect(tabs()[2]!.getAttribute('aria-selected')).toBe('true');
});

it('hides touchpad shortcuts and switches theme mode from その他 tab', async () => {
  expect(document.getElementById('shortcuts')!.hidden).toBe(true);
  const light = document.querySelector<HTMLInputElement>('input[name="theme"][value="light"]')!;
  light.checked = true;
  light.dispatchEvent(new Event('change', { bubbles: true }));
  await settle();
  expect(document.documentElement.dataset.theme).toBe('light');
  expect((app.savedSettings.at(-1) as Record<string, unknown>).theme).toBe('light');
});

