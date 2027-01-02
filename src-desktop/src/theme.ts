import type { Settings, Theme } from './api';

export interface ThemeOptions {
  change(patch: Partial<Settings>): void;
}

/** Sets `data-theme` on `<html>` so CSS switches between auto, dark, and light. */
export function applyTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme;
}

/** Controls the appearance mode segmented selector on the その他 tab. */
export function createThemeSettings(options: ThemeOptions) {
  const picker = document.getElementById('theme-picker');
  const radios = picker
    ? [...picker.querySelectorAll<HTMLInputElement>('input[name="theme"]')]
    : [];

  for (const radio of radios) {
    radio.addEventListener('change', () => {
      if (!radio.checked) return;
      const next = radio.value as Theme;
      applyTheme(next);
      options.change({ theme: next });
    });
  }

  return {
    show(theme: Theme) {
      const current: Theme = theme ?? 'auto';
      applyTheme(current);
      for (const radio of radios) {
        radio.checked = radio.value === current;
      }
    },
  };
}
