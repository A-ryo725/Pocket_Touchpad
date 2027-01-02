// @vitest-environment happy-dom
import { expect, it } from 'vitest';
import type { AppState, Driver, Settings } from './api';
import { loadPage } from './dom';
import { createMonitorSettings, showLicenses } from './monitor';
import { bindControls, createStore } from './settings';
import { createTabs } from './tabs';

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const button = (id: string) => $<HTMLButtonElement>(id);
const radio = (name: string, value: string) =>
  document.querySelector<HTMLInputElement>(`input[name="${name}"][value="${value}"]`)!;
const visible = (id: string) => !$(id).closest('[hidden]');
const settle = () => new Promise((resolve) => setTimeout(resolve));
const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value));

type Display = AppState['display'];

/** The window on a PC, which keeps what it is sent. */
function open(display: Partial<Display> = {}, settings: Partial<Settings> = {}) {
  loadPage();
  const pc = {
    settings: {
      mode: 'touchpad',
      mirrorScreen: false,
      pointerSpeed: 1,
      ...settings,
    },
    display: { driver: 'none', busy: false, restart: false, message: null, ...display },
  } as AppState;
  const sent: Settings[] = [];
  const asked: string[] = [];
  /** What the next install or removal does on the PC. */
  let answer: () => Promise<void> = async () => {};
  const work = (what: string) => () => {
    asked.push(what);
    return answer();
  };
  const store = createStore({
    update: async (next) => {
      sent.push(copy(next));
      pc.settings = copy(next);
      return copy(pc);
    },
    reload: async () => copy(pc),
    show: (state) => monitor.show(state),
    fail: () => {},
  });
  const form = $<HTMLFormElement>('settings');
  const monitor = createMonitorSettings(form, {
    change: store.change,
    install: work('install'),
    remove: work('remove'),
    reload: () => store.run(async () => copy(pc)),
  });
  bindControls(form, monitor.change);
  /** A `state` event: what the PC has now. */
  const tell = (next: Partial<Display> = {}) => {
    pc.display = { ...pc.display, ...next };
    store.receive(copy(pc));
  };
  tell();
  return {
    pc,
    sent,
    asked,
    tell,
    answers(next: () => Promise<void>) {
      answer = next;
    },
    async choose(value: Settings['mode']) {
      const control = radio('mode', value);
      expect(control.disabled).toBe(false);
      control.checked = true;
      control.dispatchEvent(new Event('input', { bubbles: true }));
      await settle();
    },
    async press(id: string) {
      button(id).click();
      await settle();
    },
  };
}

/** An install or removal that ends when the test says. */
function slow(done: () => void = () => {}, refusal?: string) {
  let end!: () => void;
  const ended = new Promise<void>((resolve, reject) => {
    end = () => {
      done();
      if (refusal) reject(refusal);
      else resolve();
    };
  });
  return { end: () => end(), answer: () => ended };
}

const checked = (name: string) =>
  document.querySelector<HTMLInputElement>(`input[name="${name}"]:checked`)?.value;

it('shows how to widen the desktop, and saves nothing, until there is a driver', async () => {
  const window = open();
  expect(visible('monitor')).toBe(false);

  await window.choose('monitor');
  expect(visible('driver-setup')).toBe(true);
  expect($('driver-status').textContent).toBe('ドライバ：無し');
  expect(button('driver-install').disabled).toBe(false);
  const text = $('driver-setup').textContent!;
  for (const line of [
    'サブモニターには、ドライバが必要です。最初に1回だけ入れます。',
    '入れるもの：Virtual Display Driver 26.12.3（作者：VirtualDrivers、無料）',
    'Windowsの確認が2回出ることがあります。管理者の許可と、発行元「SignPath Foundation」の確認です',
    '「常に信頼する」には、チェックを入れなくてかまいません',
    'いつでもこの画面から削除できます',
    'まれに、入れたあと画面が映らなくなることがあります。直し方はREADMEにあります',
  ]) {
    expect(text).toContain(line);
  }
  expect(window.sent).toEqual([]);
  expect(window.asked).toEqual([]);

  // The PC says its state twice a second, which must not undo the choice.
  window.tell();
  expect(checked('mode')).toBe('monitor');
  expect(visible('driver-setup')).toBe(true);
});

it('forgets the sub-monitor that waited on moving to another use', async () => {
  const window = open();
  await window.choose('monitor');
  await window.choose('pen');
  expect(visible('monitor')).toBe(false);
  expect(visible('driver-note')).toBe(false);
  expect(window.sent.map(({ mode }) => mode)).toEqual(['pen']);
  // Nor is it turned to once there is a driver.
  window.tell({ driver: 'ours' });
  await settle();
  expect(window.sent).toHaveLength(1);
  expect(checked('mode')).toBe('pen');
});

it('has one kind of sub-monitor', () => {
  open({ driver: 'ours' }, { mode: 'monitor' });
  expect(document.querySelectorAll('#monitor input')).toHaveLength(0);
  expect(document.body.textContent).not.toContain('メイン画面と同じ');
});

it('offers the driver to whoever had it removed elsewhere', () => {
  open({}, { mode: 'monitor' });
  expect(visible('driver-setup')).toBe(true);
});

it('says what there is of the driver, with what can be done about it', () => {
  const rows: [Driver, string, string[]][] = [
    ['none', 'ドライバ：無し', []],
    ['ours', 'ドライバ：あり', ['driver-remove']],
    ['other', 'ドライバ：あり（ほかの方法で導入）', []],
    ['unfinished', 'ドライバ：途中で止まっています', ['driver-cleanup']],
    ['unsupported', 'このPCではサブモニターを使えません。', []],
  ];
  for (const [driver, text, buttons] of rows) {
    open({ driver }, { mode: 'monitor' });
    expect($('driver-status').textContent, driver).toBe(text);
    expect(visible('driver'), driver).toBe(true);
    expect(visible('driver-setup'), driver).toBe(driver === 'none');
    const shown = ['driver-remove', 'driver-cleanup'].filter(visible);
    expect(shown, driver).toEqual(buttons);
  }
});

it('widens the desktop at once where the driver is there', async () => {
  for (const driver of ['ours', 'other'] as const) {
    const window = open({ driver });
    await window.choose('monitor');
    expect(window.sent).toHaveLength(1);
    expect(window.sent[0]).toMatchObject({ mode: 'monitor' });
  }
});

it('says why there is no sub-monitor on a PC the driver is not for', async () => {
  const window = open({ driver: 'unsupported' });
  const reason = () => visible('driver-status') && $('driver-status').textContent;
  expect(radio('mode', 'monitor').disabled).toBe(true);
  expect(reason()).toBe('このPCではサブモニターを使えません。');
  expect(visible('driver-setup')).toBe(false);
  // The other uses are to be had as ever.
  await window.choose('pen');
  expect(window.sent[0]).toMatchObject({ mode: 'pen' });
  expect(radio('mode', 'monitor').disabled).toBe(true);
  expect(reason()).toBe('このPCではサブモニターを使えません。');
});

it('takes no press while the driver is being worked on', async () => {
  for (const driver of ['none', 'ours', 'unfinished'] as const) {
    const window = open({ driver, busy: true }, { mode: 'monitor' });
    for (const id of ['driver-install', 'driver-remove', 'driver-cleanup']) {
      expect(button(id).disabled, id).toBe(true);
      await window.press(id);
    }
    expect($<HTMLDialogElement>('confirm-remove').open).toBe(false);
    expect(window.asked).toEqual([]);
    expect($('driver-note').textContent).toContain('Windowsの確認が出たら');
  }
});

it('installs once however often it is pressed, then shows what the PC saved', async () => {
  const window = open();
  await window.choose('monitor');
  const install = slow(() => {
    window.pc.settings.mode = 'monitor';
    window.pc.display.driver = 'ours';
  });
  window.answers(install.answer);
  button('driver-install').focus();
  await window.press('driver-install');
  expect(button('driver-install').disabled).toBe(true);
  await window.press('driver-install');
  // Events go on while it is at work, also before the PC has heard of it.
  window.tell();
  expect(button('driver-install').disabled).toBe(true);
  expect(window.asked).toEqual(['install']);

  install.end();
  await settle();
  expect(visible('driver-setup')).toBe(false);
  expect($('driver-status').textContent).toBe('ドライバ：あり');
  expect(button('driver-remove').disabled).toBe(false);
  expect(checked('mode')).toBe('monitor');
  expect($('driver-note').hidden).toBe(true);
  // The button has gone; the keyboard is left on the choice it was for.
  expect(document.activeElement).toBe(radio('mode', 'monitor'));
  // The PC saved it, so the window sends nothing.
  expect(window.sent).toEqual([]);

  // A later change goes with what the PC saved, not with what was there before.
  window.tell();
  const speed = document.querySelector<HTMLInputElement>('[data-setting="pointerSpeed"]')!;
  speed.value = '2';
  speed.dispatchEvent(new Event('input'));
  await settle();
  expect(window.sent[0]).toMatchObject({ mode: 'monitor', pointerSpeed: 2 });
});

it('says why an install did not happen, and can be pressed again', async () => {
  const no = 'ドライバを入れませんでした。使い方は前のままです。';
  const held = 'ドライバを入れるまで、今の使い方のまま動きます';
  const window = open();
  await window.choose('monitor');
  const install = slow(() => {
    window.pc.display.message = no;
  }, no);
  window.answers(install.answer);
  button('driver-install').focus();
  await window.press('driver-install');
  install.end();
  await settle();

  expect($('driver-note').textContent).toBe(`${no}\n${held}`);
  expect(visible('driver-setup')).toBe(true);
  expect(button('driver-install').disabled).toBe(false);
  expect(document.activeElement).toBe(button('driver-install'));
  expect(window.sent).toEqual([]);
  window.tell();
  expect($('driver-note').textContent).toBe(`${no}\n${held}`);

  window.answers(async () => {});
  await window.press('driver-install');
  expect(window.asked).toEqual(['install', 'install']);

  // Chosen anew, it is not said any more.
  await window.choose('pen');
  await window.choose('monitor');
  expect($('driver-note').textContent).toBe(held);
});

it('says why even where the PC could not', async () => {
  const window = open({}, { mode: 'monitor' });
  window.answers(async () => {
    throw 'no answer';
  });
  await window.press('driver-install');
  expect($('driver-note').textContent).toBe('no answer');
});

it('tells what came of it and of a restart that is due', () => {
  const existing = '同じドライバがすでに入っています。そのまま使います。';
  const window = open({ driver: 'ours', message: existing }, { mode: 'monitor' });
  expect($('driver-note').textContent).toBe(existing);
  window.tell({ message: null, restart: true });
  expect($('driver-note').textContent).toBe('PCを再起動すると終わります。');
  window.tell({ message: existing });
  expect($('driver-note').textContent).toBe(`${existing}\nPCを再起動すると終わります。`);
  window.tell({ message: null, restart: false });
  expect($('driver-note').hidden).toBe(true);
});

it('asks once before removing', async () => {
  const window = open({ driver: 'ours' }, { mode: 'monitor' });
  const dialog = $<HTMLDialogElement>('confirm-remove');
  const answer = (value: string) =>
    dialog.querySelector<HTMLButtonElement>(`[value="${value}"]`)!;

  await window.press('driver-remove');
  expect(dialog.open).toBe(true);
  expect(window.asked).toEqual([]);
  answer('cancel').click();
  await settle();
  expect(dialog.open).toBe(false);
  expect(window.asked).toEqual([]);

  const removal = slow(() => {
    window.pc.settings.mode = 'touchpad';
    window.pc.display.driver = 'none';
    window.pc.display.message = 'ドライバを削除しました。';
  });
  window.answers(removal.answer);
  button('driver-remove').focus();
  await window.press('driver-remove');
  answer('remove').click();
  await settle();
  expect(window.asked).toEqual(['remove']);
  expect(button('driver-remove').disabled).toBe(true);
  removal.end();
  await settle();

  expect($('driver-status').textContent).toBe('ドライバ：無し');
  // Without the driver it is a touchpad, and what came of it is said all the same.
  expect(checked('mode')).toBe('touchpad');
  expect(visible('monitor')).toBe(false);
  expect(visible('driver-note')).toBe(true);
  expect($('driver-note').textContent).toBe('ドライバを削除しました。');
  expect(document.activeElement).toBe(radio('mode', 'touchpad'));
  window.tell();
  expect(visible('driver-note')).toBe(true);

  await window.choose('pen');
  expect(visible('driver-note')).toBe(false);
});

it('tells of the restart that a removal needs, until another use is chosen', async () => {
  const window = open({ driver: 'ours' }, { mode: 'monitor' });
  window.answers(async () => {
    window.pc.settings.mode = 'touchpad';
    window.pc.display = { ...window.pc.display, driver: 'none', restart: true };
  });
  await window.press('driver-remove');
  $('confirm-remove').querySelector<HTMLButtonElement>('[value="remove"]')!.click();
  await settle();
  expect(checked('mode')).toBe('touchpad');
  expect(visible('driver-note')).toBe(true);
  expect($('driver-note').textContent).toBe('PCを再起動すると終わります。');

  await window.choose('pen');
  expect(visible('driver-note')).toBe(false);
  // Still due, and said where the driver is.
  await window.choose('monitor');
  expect($('driver-note').textContent).toContain('PCを再起動すると終わります。');
});

it('says nothing of an old result while the tablet is used otherwise', () => {
  open({ message: 'ドライバを削除しました。', restart: true });
  expect(visible('driver-note')).toBe(false);
});

it('tidies what was left without asking first', async () => {
  const window = open({ driver: 'unfinished' }, { mode: 'monitor' });
  window.answers(async () => {
    window.pc.display.driver = 'none';
  });
  button('driver-cleanup').focus();
  await window.press('driver-cleanup');
  expect(window.asked).toEqual(['remove']);
  expect(visible('driver-setup')).toBe(true);
  expect(document.activeElement).toBe(button('driver-install'));
});

it('leaves the focus where the user has taken it', async () => {
  const window = open({}, { mode: 'monitor' });
  const install = slow(() => {
    window.pc.display.driver = 'ours';
  });
  window.answers(install.answer);
  await window.press('driver-install');
  $('regenerate').focus();
  install.end();
  await settle();
  expect(document.activeElement).toBe($('regenerate'));
});

it('does not take the focus into a tab that is not shown', async () => {
  const window = open({}, { mode: 'monitor' });
  createTabs();
  const install = slow(() => {
    window.pc.display.driver = 'ours';
  });
  window.answers(install.answer);
  await window.press('driver-install');
  // Gone to another tab, and then a click on nothing in particular.
  $('tab-other').click();
  (document.activeElement as HTMLElement).blur();
  install.end();
  await settle();
  expect(document.activeElement).toBe(document.body);
  expect($('tab-other').getAttribute('aria-selected')).toBe('true');
});

it('takes the settings again once work that it did not start is done', async () => {
  // Opened anew while an install was at work.
  const window = open({ busy: true });
  window.pc.settings.mode = 'monitor';
  window.tell({ busy: false, driver: 'ours' });
  await settle();
  expect(checked('mode')).toBe('monitor');
  expect(visible('driver')).toBe(true);
  expect(window.sent).toEqual([]);
});

it('saves what was waiting once the driver is there by another way', async () => {
  const window = open();
  await window.choose('monitor');
  window.tell({ driver: 'other' });
  await settle();
  expect(window.sent).toHaveLength(1);
  expect(window.sent[0]).toMatchObject({ mode: 'monitor' });
});

it('shows the licences of what comes with it', () => {
  loadPage();
  showLicenses([]);
  // The section itself: the tab that holds it is not the one shown first.
  expect($('licenses').hidden).toBe(true);
  showLicenses([
    { name: 'A driver', text: 'MIT License\n<b>as written</b>' },
    { name: 'A sample', text: 'MS-PL' },
  ]);
  expect($('licenses').hidden).toBe(false);
  const names = [...$('licenses').querySelectorAll('summary')].map((one) => one.textContent);
  expect(names).toEqual(['A driver', 'A sample']);
  expect($('licenses').querySelector('pre')!.textContent).toBe('MIT License\n<b>as written</b>');
  expect($('licenses').querySelector('b')).toBeNull();
});

it('says that the use stays as it is while a driver is waited for', async () => {
  const line = 'ドライバを入れるまで、今の使い方のまま動きます';
  const refused = 'ドライバを入れませんでした。使い方は前のままです。';
  const window = open();
  const note = () => ($('driver-note').hidden ? '' : $('driver-note').textContent);
  await window.choose('monitor');
  expect(note()).toBe(line);

  const install = slow(() => {}, refused);
  window.answers(install.answer);
  await window.press('driver-install');
  expect(note()).not.toContain(line);
  install.end();
  await settle();
  expect(note()).toBe(`${refused}\n${line}`);

  await window.choose('touchpad');
  expect(note()).toBe('');
  await window.choose('monitor');
  expect(note()).toBe(line);
  window.tell({ driver: 'ours' });
  expect(note()).not.toContain(line);
  await settle();
  expect(note()).not.toContain(line);
});

it('takes no other use while the driver is being worked on', async () => {
  const modes = () => [...document.querySelectorAll<HTMLInputElement>('input[name="mode"]')];
  const window = open();
  await window.choose('monitor');
  expect(modes()).toHaveLength(3);

  const install = slow();
  window.answers(install.answer);
  await window.press('driver-install');
  expect(modes().map((mode) => mode.disabled)).toEqual([true, true, true]);
  install.end();
  await settle();
  expect(modes().map((mode) => mode.disabled)).toEqual([false, false, false]);

  // Work that something else asked for, too.
  window.tell({ busy: true });
  expect(modes().map((mode) => mode.disabled)).toEqual([true, true, true]);
  window.tell({ busy: false });
  await settle();
  expect(modes().map((mode) => mode.disabled)).toEqual([false, false, false]);
});

/** The headings of ホーム that are shown. */
const groups = () =>
  [...document.querySelectorAll('#panel-home :is(legend, h2)')]
    .filter((heading) => !heading.closest('[hidden]'))
    .map((heading) => heading.textContent);
const ALL_GROUPS = [
  '使い方',
  '操作感',
  '3本指の操作',
  'スマホの画面',
  'ショートカット',
];
const ALWAYS = ['使い方'];

it('shows the settings of the touchpad only while it is the use chosen', async () => {
  const window = open();
  expect(groups()).toEqual(ALL_GROUPS);
  await window.choose('pen');
  expect(groups()).toEqual(ALWAYS);
  await window.choose('touchpad');
  expect(groups()).toEqual(ALL_GROUPS);
  for (const mode of ['pen', 'monitor'] as const) {
    open({}, { mode });
    expect(groups(), mode).toEqual(ALWAYS);
  }
});

it('counts a choice that waits for the driver as the sub-monitor', async () => {
  const window = open();
  await window.choose('monitor');
  // Nothing is saved: the PC still has the touchpad.
  expect(window.pc.settings.mode).toBe('touchpad');
  expect(groups()).toEqual(ALWAYS);
  window.tell();
  expect(groups()).toEqual(ALWAYS);
  await window.choose('touchpad');
  expect(groups()).toEqual(ALL_GROUPS);
});

it('keeps the values of the settings it hides', async () => {
  const window = open({}, { pointerSpeed: 2.5 });
  const speed = () => document.querySelector<HTMLInputElement>('[data-setting="pointerSpeed"]')!;
  await window.choose('pen');
  expect(window.sent.at(-1)).toMatchObject({ mode: 'pen', pointerSpeed: 2.5 });
  await window.choose('touchpad');
  expect(speed().value).toBe('2.5');
});

it('leaves the focus on the use when the PC hides what had it', async () => {
  // Opened anew while an install was at work, which turns the use when done.
  const window = open({ busy: true });
  const speed = document.querySelector<HTMLInputElement>('[data-setting="pointerSpeed"]')!;
  for (const focused of [speed, $('add')]) {
    window.pc.settings.mode = 'touchpad';
    window.tell({ busy: true });
    await settle();
    focused.focus();
    expect(document.activeElement).toBe(focused);
    window.pc.settings.mode = 'monitor';
    window.tell({ busy: false, driver: 'ours' });
    await settle();
    expect(groups()).toEqual(ALWAYS);
    expect(document.activeElement).toBe(radio('mode', 'monitor'));
    window.pc.settings.mode = 'touchpad';
    window.tell({ busy: true });
    window.tell({ busy: false });
    await settle();
  }
});

it('does not move a focus that stays in sight when it hides the rest', async () => {
  const window = open({ busy: true });
  $('regenerate').focus();
  window.pc.settings.mode = 'monitor';
  window.tell({ busy: false, driver: 'ours' });
  await settle();
  expect(groups()).toEqual(ALWAYS);
  expect(document.activeElement).toBe($('regenerate'));
});
