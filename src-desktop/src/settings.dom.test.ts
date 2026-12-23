// @vitest-environment happy-dom
import { beforeEach, expect, it } from 'vitest';
import type { Settings } from './api';
import { loadPage } from './dom';
import { showSettings } from './settings';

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
