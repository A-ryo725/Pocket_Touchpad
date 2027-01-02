import type { AppState, Driver, License, Settings } from './api';
import { TOUCHPAD_SHORTCUTS_ENABLED } from './features';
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
  unsupported: 'このPCでは画面を広げられません。',
};

const WORKING = '導入中… Windowsの確認画面を許可してください。';
const RESTART = 'PCを再起動すると完了します。';
/** What is selected is not what the tablet is used as yet. */
const WAITING = 'ドライバ導入後に切り替わります';

type Choice = Pick<Settings, 'mode' | 'monitorKind'>;

/**
 * The part of the window for the sub-monitor: what the tablet is to show, and
 * the driver that widening the desktop needs. Nothing is installed or removed
 * but on the press of its button.
 */
export function createMonitorSettings(form: HTMLFormElement, options: MonitorOptions) {
  const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
  const kind = (value: string) =>
    form.querySelector<HTMLInputElement>(`[name="monitorKind"][value="${value}"]`)!;
  const [extend, mirror] = [kind('extend'), kind('mirror')];
  const modes = form.querySelectorAll<HTMLInputElement>('[name="mode"]');
  const install = $<HTMLButtonElement>('driver-install');
  const remove = $<HTMLButtonElement>('driver-remove');
  const cleanup = $<HTMLButtonElement>('driver-cleanup');
  const confirm = $<HTMLDialogElement>('confirm-remove');
  const section = $('monitor');
  /** The settings that are shown only while the tablet is a touchpad. */
  const padOnly = [...document.querySelectorAll<HTMLElement>('[data-touchpad-only]')];
  /** Touchpad shortcut controls kept hidden while the feature is disabled. */
  const shortcutParts = [...document.querySelectorAll<HTMLElement>('[data-touchpad-shortcuts]')];
  /** And those only while it is the left-hand device. */
  const deckOnly = [...document.querySelectorAll<HTMLElement>('[data-deck-only]')];

  let state: AppState | null = null;
  /** Chosen, but not for the PC to save until there is a driver for it. */
  let waiting: Choice | null = null;
  /** A button of this window has been pressed and not yet answered. */
  let pressed = false;
  /** Why the last press failed, as its answer said. */
  let failure: string | null = null;
  /** A result the user has moved on from. */
  let read: string | null = null;

  const result = () => failure ?? state?.display.message ?? null;

  function setText(element: HTMLElement, text: string) {
    // The note is read out when it changes, and a state comes twice a second.
    if (element.textContent !== text) element.textContent = text;
  }

  function render() {
    if (!state) return;
    const { driver, busy, restart } = state.display;
    const working = busy || pressed;
    if (waiting) {
      const { mode, monitorKind } = state.settings;
      if (mode === waiting.mode && monitorKind === waiting.monitorKind) {
        waiting = null;
      } else if (!working && (driver === 'ours' || driver === 'other')) {
        // The driver has come some other way, so what waited for it is sent,
        // once this state is shown.
        const choice = waiting;
        queueMicrotask(() => options.change(choice));
      }
    }
    const shown = { ...state.settings, ...waiting };
    const penOptions = document.getElementById('pen-options');
    const penBg = document.getElementById('pen-background');
    const penOptionsHiding =
      (shown.mode !== 'pen' && !!penOptions?.contains(document.activeElement)) ||
      ((shown.mode !== 'pen' || shown.mirrorScreen) && !!penBg?.contains(document.activeElement));
    showSettings(form, shown);
    section.hidden = shown.mode !== 'monitor';
    // Hidden, they keep their values and go on working.
    let focusLost = penOptionsHiding;
    for (const [parts, mode] of [
      [padOnly, 'touchpad'],
      [deckOnly, 'deck'],
    ] as const) {
      const hide = shown.mode !== mode;
      for (const part of parts) {
        const hidePart =
          hide ||
          (mode === 'touchpad' &&
            !TOUCHPAD_SHORTCUTS_ENABLED &&
            part.hasAttribute('data-touchpad-shortcuts'));
        focusLost ||= hidePart && part.contains(document.activeElement);
        part.hidden = hidePart;
      }
    }
    for (const part of shortcutParts) {
      if (part.hasAttribute('data-touchpad-only')) continue;
      const hidePart = !TOUCHPAD_SHORTCUTS_ENABLED;
      focusLost ||= hidePart && part.contains(document.activeElement);
      part.hidden = hidePart;
    }
    extend.disabled = working || driver === 'unsupported';
    mirror.disabled = working;
    // What an install turns the use to would be undone by a choice made now.
    for (const mode of modes) mode.disabled = working;
    // The focus must not go with what had it.
    if (focusLost) [...modes].find((mode) => mode.checked)?.focus();

    setText($('driver-status'), STATUS[driver]);
    remove.hidden = driver !== 'ours';
    cleanup.hidden = driver !== 'unfinished';
    $('driver-setup').hidden = driver !== 'none' || shown.monitorKind !== 'extend';
    for (const button of [install, remove, cleanup]) button.disabled = working;

    const said = result() === read ? null : result();
    const held = waiting && (driver === 'none' || driver === 'unfinished') ? WAITING : null;
    const lines = working ? [WORKING] : [said, restart ? RESTART : null, held].filter(Boolean);
    setText($('driver-note'), lines.join('\n'));
    $('driver-note').hidden = lines.length === 0;
  }

  /** The button that was pressed may be gone, or have lost the focus. */
  function refocus(from: HTMLButtonElement) {
    const active = document.activeElement;
    // The user may have gone elsewhere meanwhile.
    if (active && active !== document.body && active !== from) return;
    const usable = (element: HTMLButtonElement | HTMLInputElement) =>
      !element.disabled && !element.closest('[hidden]');
    [from, install, cleanup, extend.checked ? extend : mirror].find(usable)?.focus();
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
      if (!state || !('mode' in patch || 'monitorKind' in patch)) {
        options.change(patch);
        return;
      }
      read = result();
      const before = waiting;
      waiting = null;
      const wanted = { ...state.settings, ...before, ...patch };
      // Another use takes nothing along of what was waiting.
      if (wanted.mode !== 'monitor') {
        options.change(patch);
        return;
      }
      const { driver } = state.display;
      if (wanted.monitorKind === 'extend' && (driver === 'none' || driver === 'unfinished')) {
        waiting = { mode: 'monitor', monitorKind: 'extend' };
        render();
        return;
      }
      const send: Partial<Settings> = { ...before, ...patch };
      // Widening cannot be chosen there, so the main screen is what there is.
      if (driver === 'unsupported') send.monitorKind = 'mirror';
      options.change(send);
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
