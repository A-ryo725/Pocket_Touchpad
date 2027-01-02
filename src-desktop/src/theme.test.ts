// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { Settings } from './api';
import { loadPage } from './dom';
import { createThemeSettings } from './theme';

const radio = (value: string) =>
  document.querySelector<HTMLInputElement>(`input[name="theme"][value="${value}"]`)!;

describe('theme settings', () => {
  let changes: Partial<Settings>[];
  let theme: ReturnType<typeof createThemeSettings>;

  beforeEach(() => {
    loadPage();
    delete document.documentElement.dataset.theme;
    changes = [];
    theme = createThemeSettings({ change: (patch) => changes.push(patch) });
  });

  it('shows auto, dark, and light modes and updates data-theme', () => {
    theme.show('auto');
    expect(document.documentElement.dataset.theme).toBe('auto');
    expect(radio('auto').checked).toBe(true);
    expect(radio('dark').checked).toBe(false);
    expect(radio('light').checked).toBe(false);

    theme.show('light');
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(radio('light').checked).toBe(true);

    theme.show('dark');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(radio('dark').checked).toBe(true);
  });

  it('emits a change patch and applies data-theme when a radio is selected', () => {
    theme.show('auto');
    radio('light').click();
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(changes).toEqual([{ theme: 'light' }]);

    radio('dark').click();
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(changes).toEqual([{ theme: 'light' }, { theme: 'dark' }]);

    radio('auto').click();
    expect(document.documentElement.dataset.theme).toBe('auto');
    expect(changes).toEqual([{ theme: 'light' }, { theme: 'dark' }, { theme: 'auto' }]);
  });
});
