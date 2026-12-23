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
    preferredIp: null,
    shortcuts: [],
    gestures: {
      swipeUp: { type: 'none' },
      swipeDown: { type: 'none' },
      swipeLeft: { type: 'none' },
      swipeRight: { type: 'none' },
      tap: { type: 'none' },
    },
  },
  status: { connected: false, rttMedianMs: null, rttP95Ms: null },
  os: 'windows',
  notices: [],
} as unknown as AppState;

/** What the app would emit. */
const app = vi.hoisted(() => ({ emit: (_: unknown) => {} }));

vi.mock('./api', () => ({
  getState: async () => state,
  onState: async (handler: (state: unknown) => void) => {
    app.emit = handler;
    return () => {};
  },
  updateSettings: async () => state,
  resetShortcuts: async () => state,
  regenerate: async () => state,
  selectIp: async () => {
    throw 'refused';
  },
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
