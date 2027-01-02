import type { AppState, Driver, License, Settings } from './api';
import { showSettings } from './settings';

export interface MonitorOptions {
  /** Sends a change of settings. */
  change(patch: Partial<Settings>): void;
  install(): Promise<unknown>;
  remove(): Promise<unknown>;
  /** Asks the PC for all it has, the settings too. Done once that is shown. */
  reload(): Promise<void>;
}

/** What is said of the driver. */
const STATUS: Record<Driver, string> = {
  none: 'ドライバ：無し',
  ours: 'ドライバ：あり',
  // There is no button to remove this one, so it says why.
  other: 'ドライバ：あり（ほかの方法で導入）',
  unfinished: 'ドライバ：途中で止まっています',
  unsupported: 'このPCではサブモニターを使えません。',
};

const WORKING = 'ドライバの作業をしています。Windowsの確認が出たら、答えてください。';
const RESTART = 'PCを再起動すると終わります。';
/** What is selected is not what the tablet is used as yet. */
const WAITING = 'ドライバを入れるまで、今の使い方のまま動きます';

/**
 * The part of the window for the sub-monitor, which needs a driver. Nothing is
 * installed or removed but on the press of its button.
 */
export function createMonitorSettings(form: HTMLFormElement, options: MonitorOptions) {
  const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
  const modes = [...form.querySelectorAll<HTMLInputElement>('[name="mode"]')];
  const install = $<HTMLButtonElement>('driver-install');
  const remove = $<HTMLButtonElement>('driver-remove');
  const cleanup = $<HTMLButtonElement>('driver-cleanup');
  const confirm = $<HTMLDialogElement>('confirm-remove');
  const section = $('monitor');
  /** The settings that are shown only while the tablet is a touchpad. */
  const padOnly = [...document.querySelectorAll<HTMLElement>('[data-touchpad-only]')];

  let state: AppState | null = null;
  /** The sub-monitor is chosen, but not for the PC to save until there is a driver. */
  let waiting = false;
  /** A button of this window has been pressed and not yet answered. */
  let pressed = false;
  /** Why the last press failed, as its answer said. */
  let failure: string | null = null;
  /** A result the user has moved on from. */
  let read: string | null = null;
  /** The driver has been worked on since a use was last chosen. */
  let recent = false;

  const result = () => failure ?? state?.display.message ?? null;

  function setText(element: HTMLElement, text: string) {
    // The note is read out when it changes, and a state comes twice a second.
    if (element.textContent !== text) element.textContent = text;
  }

  function render() {
    if (!state) return;
    const { driver, busy, restart } = state.display;
    const working = busy || pressed;
    if (working) recent = true;
    if (state.settings.mode === 'monitor') {
      waiting = false;
    } else if (waiting && !working && (driver === 'ours' || driver === 'other')) {
      // The driver has come some other way, so what waited for it is sent,
      // once this state is shown.
      queueMicrotask(() => options.change({ mode: 'monitor' }));
    }
    const shown: Settings = waiting ? { ...state.settings, mode: 'monitor' } : state.settings;
    const chosen = shown.mode === 'monitor';
    const unsupported = driver === 'unsupported';
    showSettings(form, shown);
    // Where it cannot be chosen, why not is to be seen without choosing it.
    section.hidden = !chosen && !unsupported;
    // Hidden, they keep their values and go on working.
    const hide = shown.mode !== 'touchpad';
    const focusLost = hide && padOnly.some((part) => part.contains(document.activeElement));
    for (const part of padOnly) part.hidden = hide;
    // What an install turns the use to would be undone by a choice made now.
    for (const mode of modes) {
      mode.disabled = working || (unsupported && mode.value === 'monitor');
    }
    // The focus must not go with what had it.
    if (focusLost) modes.find((mode) => mode.checked)?.focus();

    setText($('driver-status'), STATUS[driver]);
    remove.hidden = driver !== 'ours';
    cleanup.hidden = driver !== 'unfinished';
    $('driver-setup').hidden = driver !== 'none';
    for (const button of [install, remove, cleanup]) button.disabled = working;

    const said = result() === read ? null : result();
    const held = waiting && (driver === 'none' || driver === 'unfinished') ? WAITING : null;
    const ended = [said, restart ? RESTART : null, held].filter(Boolean);
    // A removal leaves the tablet a touchpad, and what came of it is said there.
    const lines = working ? [WORKING] : chosen || recent ? ended : [];
    setText($('driver-note'), lines.join('\n'));
    $('driver-note').hidden = lines.length === 0;
  }

  /** The button that was pressed may be gone, or have lost the focus. */
  function refocus(from: HTMLButtonElement) {
    const active = document.activeElement;
    // The user may have gone elsewhere meanwhile.
    if (active && active !== document.body && active !== from) return;
    const usable = (element: HTMLButtonElement | HTMLInputElement | undefined) =>
      element && !element.disabled && !element.closest('[hidden]');
    [from, install, cleanup, modes.find((mode) => mode.checked)].find(usable)?.focus();
  }

  function press(button: HTMLButtonElement, work: () => Promise<unknown>) {
    if (pressed || state?.display.busy) return;
    pressed = true;
    failure = null;
    read = null;
    render();
    work()
      .catch((error) => {
        failure = String(error);
      })
      // Whatever came of it, the PC may have saved another use.
      .then(() => options.reload())
      .then(() => {
        pressed = false;
        render();
        refocus(button);
      });
  }

  install.addEventListener('click', () => press(install, options.install));
  // What was half done is taken out as an install is, with nothing to lose.
  cleanup.addEventListener('click', () => press(cleanup, options.remove));
  remove.addEventListener('click', () => {
    confirm.returnValue = '';
    confirm.showModal();
  });
  confirm.addEventListener('close', () => {
    if (confirm.returnValue === 'remove') press(remove, options.remove);
  });

  return {
    /** A change made with a control of the window. */
    change(patch: Partial<Settings>): void {
      if (!state || !('mode' in patch)) {
        options.change(patch);
        return;
      }
      read = result();
      recent = false;
      const { driver } = state.display;
      waiting = patch.mode === 'monitor' && (driver === 'none' || driver === 'unfinished');
      if (waiting) render();
      else options.change(patch);
    },
    show(next: AppState): void {
      const was = state?.display.busy;
      state = next;
      if (next.display.busy) {
        failure = null;
        read = null;
      }
      render();
      // Work that this window did not ask for has ended: what it saved is not
      // among the settings shown.
      if (was && !next.display.busy && !pressed) void options.reload();
    },
  };
}

/** The licences of what comes with PocketPad, each to be opened. */
export function showLicenses(licenses: License[]): void {
  const section = document.getElementById('licenses')!;
  section.hidden = licenses.length === 0;
  section.append(
    ...licenses.map(({ name, text }) => {
      const details = document.createElement('details');
      const summary = document.createElement('summary');
      const body = document.createElement('pre');
      details.className = 'card';
      summary.textContent = name;
      body.textContent = text;
      details.append(summary, body);
      return details;
    }),
  );
}
