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
  settings: { preferredIp: null, shortcuts: [] },
  status: { connected: false, rttMedianMs: null, rttP95Ms: null },
  os: 'windows',
  notices: [],
} as unknown as AppState;

vi.mock('./api', () => ({
  getState: async () => state,
  onState: async () => () => {},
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
