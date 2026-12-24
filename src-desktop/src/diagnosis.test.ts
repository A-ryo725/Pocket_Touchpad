// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { AppState } from './api';
import { createDiagnosis } from './diagnosis';
import { loadPage } from './dom';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const url = 'http://192.168.1.2:47800/?t=abc';

let diagnosis: ReturnType<typeof createDiagnosis>;

function show(status: Partial<AppState['status']> = {}, address: string | null = url) {
  diagnosis.show({
    url: address,
    status: { connected: false, pageReached: false, phoneSeen: false, ...status },
  } as AppState);
}

const stands = () => $('diagnose').classList.contains('attention');
const wait = (seconds: number) => vi.advanceTimersByTime(seconds * 1000);

beforeEach(() => {
  vi.useFakeTimers();
  loadPage();
  diagnosis = createDiagnosis();
});
afterEach(() => vi.useRealTimers());

it('opens at any time, with the steps for a page that never arrived', () => {
  show({ connected: true, phoneSeen: true });
  $('diagnose').click();
  expect($<HTMLDialogElement>('diagnosis').open).toBe(true);
  expect($('diagnosis-unreached').hidden).toBe(false);
  expect($('diagnosis-reached').hidden).toBe(true);
});

it('gives the steps of the design in order', () => {
  const steps = (id: string) => [...$(id).querySelectorAll('li')].map((li) => li.textContent!);
  const [wifi, firewall, network, tether, ...more] = steps('diagnosis-unreached');
  expect(more).toEqual([]);
  expect(wifi).toContain('同じWi-Fi');
  expect(firewall).toContain('ファイアウォール');
  expect(network).toContain('使うネットワーク');
  expect(network).toContain('VPN');
  expect(tether).toContain('テザリング');
  const [reload, rescan, other, ...rest] = steps('diagnosis-reached');
  expect(rest).toEqual([]);
  expect(reload).toContain('再読み込み');
  expect(rescan).toContain('QRコード');
  expect(other).toContain('別のスマホ');
  // Nothing leads out of the PC.
  expect($('diagnosis').querySelectorAll('a, [href]:not(use)')).toHaveLength(0);
});

it('gives other steps once the page has been asked for, also while open', () => {
  show();
  $('diagnose').click();
  show({ pageReached: true });
  expect($('diagnosis-unreached').hidden).toBe(true);
  expect($('diagnosis-reached').hidden).toBe(false);
});

it('stands out after 30 seconds of a QR code, without opening or taking focus', () => {
  show();
  wait(20);
  show(); // States keep coming; they must not put the time off.
  wait(9.9);
  expect(stands()).toBe(false);
  expect($('diagnose-note').textContent).toBe('');
  wait(0.2);
  expect(stands()).toBe(true);
  expect($('diagnose-note').textContent).toContain('つながらないとき');
  expect($<HTMLDialogElement>('diagnosis').open).toBe(false);
  expect(document.activeElement).toBe(document.body);
});

it('counts only while a QR code is shown', () => {
  show({}, null);
  wait(60);
  expect(stands()).toBe(false);
  show();
  wait(20);
  show({}, null);
  show();
  wait(20);
  expect(stands()).toBe(false);
  wait(10);
  expect(stands()).toBe(true);
  show({}, null);
  expect(stands()).toBe(false);
});

it('is quiet for the rest of the run once a phone has connected', () => {
  show();
  wait(31);
  show({ connected: true, phoneSeen: true });
  expect(stands()).toBe(false);
  expect($('diagnose-note').textContent).toBe('');
  show({ phoneSeen: true });
  wait(60);
  expect(stands()).toBe(false);
});
