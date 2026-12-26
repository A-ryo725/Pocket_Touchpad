// @vitest-environment happy-dom
import { beforeEach, expect, it } from 'vitest';
import type { Settings } from './api';
import { loadPage } from './dom';
import { bindControls, showSettings } from './settings';

beforeEach(loadPage);

it('shows the value of the PC even in the focused control', () => {
  const form = document.getElementById('settings') as HTMLFormElement;
  const speed = form.querySelector<HTMLInputElement>('[data-setting="pointerSpeed"]')!;
  const orientation = form.querySelector<HTMLSelectElement>('[data-setting="orientation"]')!;
  const settings = { pointerSpeed: 1, orientation: 'auto' } as Settings;
  for (const [control, tried] of [
    [speed, '3'],
    [orientation, 'landscape'],
  ] as const) {
    showSettings(form, settings);
    control.focus();
    control.value = tried;
    // The update failed, so the PC still has the old value.
    showSettings(form, settings);
    expect(control.value).toBe(control === speed ? '1' : 'auto');
  }
});

it('keeps the filled part of a slider under its thumb', () => {
  const form = document.getElementById('settings') as HTMLFormElement;
  const speed = form.querySelector<HTMLInputElement>('[data-setting="pointerSpeed"]')!;
  const fill = () => Number(speed.style.getPropertyValue('--fill'));
  bindControls(form, () => {});

  showSettings(form, { pointerSpeed: 2.6 } as Settings);
  expect(fill()).toBeCloseTo(0.5);

  speed.value = '5';
  speed.dispatchEvent(new Event('input'));
  expect(fill()).toBe(1);
});

it('chooses when a resting palm is ignored', () => {
  const form = document.getElementById('settings') as HTMLFormElement;
  const palm = form.querySelector<HTMLSelectElement>('[data-setting="palmRejection"]')!;
  const changes: Partial<Settings>[] = [];
  bindControls(form, (patch) => changes.push(patch));

  showSettings(form, { palmRejection: 'auto' } as Settings);
  expect(palm.value).toBe('auto');
  expect([...palm.options].map((o) => o.value)).toEqual(['auto', 'on', 'off']);
  expect(palm.closest('fieldset')!.querySelector('legend')!.textContent).toBe('操作感');
  palm.value = 'off';
  palm.dispatchEvent(new Event('input'));
  expect(changes.at(-1)).toEqual({ palmRejection: 'off' });
});

it('switches pinch to zoom', () => {
  const form = document.getElementById('settings') as HTMLFormElement;
  const pinch = form.querySelector<HTMLInputElement>('[data-setting="pinchZoom"]')!;
  const changes: Partial<Settings>[] = [];
  bindControls(form, (patch) => changes.push(patch));

  showSettings(form, { pinchZoom: true } as Settings);
  expect(pinch.checked).toBe(true);
  pinch.click();
  pinch.dispatchEvent(new Event('input'));
  expect(changes.at(-1)).toEqual({ pinchZoom: false });
});

it('switches pen tablet mode', () => {
  const form = document.getElementById('settings') as HTMLFormElement;
  const pen = form.querySelector<HTMLInputElement>('[data-setting="penMode"]')!;
  const changes: Partial<Settings>[] = [];
  bindControls(form, (patch) => changes.push(patch));

  showSettings(form, { penMode: false } as Settings);
  expect(pen.checked).toBe(false);
  pen.click();
  pen.dispatchEvent(new Event('input'));
  expect(changes.at(-1)).toEqual({ penMode: true });
});
