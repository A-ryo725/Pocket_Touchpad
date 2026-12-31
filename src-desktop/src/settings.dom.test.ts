// @vitest-environment happy-dom
import { beforeEach, describe, expect, it } from 'vitest';
import type { Settings } from './api';
import { loadPage } from './dom';
import { bindControls, showScreenProblem, showSettings } from './settings';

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

it('offers no vibration of the phone', () => {
  expect(document.querySelector('[data-setting="haptics"]')).toBeNull();
  expect(document.body.textContent).not.toContain('振動');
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

describe('what the phone or tablet is used as', () => {
  const parts = () => {
    const form = document.getElementById('settings') as HTMLFormElement;
    const modes = [...form.querySelectorAll<HTMLInputElement>('[data-setting="mode"]')];
    return { form, modes };
  };

  it('offers the four in one group, each saying what it does', () => {
    const { modes } = parts();
    expect(modes.map((radio) => [radio.type, radio.name, radio.value])).toEqual([
      ['radio', 'mode', 'touchpad'],
      ['radio', 'mode', 'pen'],
      ['radio', 'mode', 'monitor'],
      ['radio', 'mode', 'deck'],
    ]);
    expect(modes[0]!.closest('fieldset')!.querySelector('legend')!.textContent).toBe('使い方');
    const texts = modes.map((radio) => radio.closest('label')!.textContent!.trim());
    for (const [i, [name, does]] of [
      ['タッチパッド', '指でカーソルを動かします'],
      ['ペンタブ（タブレットのみ）', 'ペンだけで描けます'],
      ['サブモニター（タブレットのみ）', '端末の画面をPCの画面として使い、触れて操作できます'],
      ['左手デバイス', 'ダイヤルとボタンでソフトを操作します'],
    ].entries()) {
      expect(texts[i]).toBe(name + does);
    }
  });

  it('chooses the one the PC has and sends the one picked', () => {
    const { form, modes } = parts();
    const changes: Partial<Settings>[] = [];
    bindControls(form, (patch) => changes.push(patch));
    for (const mode of ['pen', 'monitor', 'touchpad'] as const) {
      showSettings(form, { mode } as Settings);
      expect(modes.filter((radio) => radio.checked).map((radio) => radio.value)).toEqual([mode]);
    }
    for (const radio of [modes[2]!, modes[1]!, modes[0]!]) {
      radio.click();
      radio.dispatchEvent(new Event('input'));
      expect(changes.at(-1)).toEqual({ mode: radio.value });
    }
  });
});

describe('showing the screen', () => {
  const parts = () => {
    const form = document.getElementById('settings') as HTMLFormElement;
    const mirror = form.querySelector<HTMLInputElement>('[data-setting="mirrorScreen"]')!;
    return { form, mirror };
  };

  it('comes right after the pen tablet, and says what it does', () => {
    const { form, mirror } = parts();
    const pen = form.querySelector('[data-setting="mode"][value="pen"]')!.closest('label')!;
    const label = mirror.closest('label')!;
    expect(pen.nextElementSibling).toBe(label);
    expect(label.textContent).toContain('PCの画面を映す');
    expect(label.textContent).toContain('タブレットの枠の中に、メインの画面を表示します');
  });

  it('can be switched only for a pen tablet, which the others leave as it is', () => {
    const { form, mirror } = parts();
    const changes: Partial<Settings>[] = [];
    bindControls(form, (patch) => changes.push(patch));
    for (const mode of ['touchpad', 'monitor'] as const) {
      showSettings(form, { mode, mirrorScreen: true } as Settings);
      expect([mirror.disabled, mirror.checked, mirror.closest('label')!.hidden]).toEqual([
        true,
        true,
        false,
      ]);
    }
    showSettings(form, { mode: 'pen', mirrorScreen: false } as Settings);
    expect([mirror.disabled, mirror.checked]).toEqual([false, false]);
    mirror.click();
    mirror.dispatchEvent(new Event('input'));
    expect(changes.at(-1)).toEqual({ mirrorScreen: true });
  });

  it('gives the reason while it cannot', () => {
    const note = document.getElementById('screen-problem')!;
    expect(note.hidden).toBe(true);
    showScreenProblem('理由');
    expect([note.hidden, note.textContent]).toEqual([false, '画面を映せません。理由']);
    showScreenProblem(null);
    expect([note.hidden, note.textContent]).toEqual([true, '']);
  });

  it('shows the pen background field only when pen mode is active and mirrorScreen is off', () => {
    const { form } = parts();
    const bg = document.getElementById('pen-background')!;
    showSettings(form, { mode: 'pen', mirrorScreen: false } as Settings);
    expect(bg.hidden).toBe(false);
    showSettings(form, { mode: 'pen', mirrorScreen: true } as Settings);
    expect(bg.hidden).toBe(true);
    for (const mode of ['touchpad', 'monitor', 'deck'] as const) {
      showSettings(form, { mode, mirrorScreen: false } as Settings);
      expect(bg.hidden, mode).toBe(true);
    }
  });
});
