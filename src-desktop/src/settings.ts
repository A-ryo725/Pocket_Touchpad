import type { AppState, Settings } from './api';

export interface StoreOptions {
  update(settings: Settings): Promise<AppState>;
  reload(): Promise<AppState>;
  show(state: AppState): void;
  fail(message: string | null): void;
}

/**
 * Keeps what the window shows in step with the PC. Commands run one at a time
 * and changes made while one is on its way are sent together. Settings come
 * from command answers only: an event may be older than what was saved since.
 */
export function createStore(options: StoreOptions) {
  let current: AppState | null = null;
  /** The settings as the PC last answered. */
  let confirmed: Settings | null = null;
  /** An update that has not been sent yet. */
  let waiting: { patch: Partial<Settings> } | null = null;
  let outstanding = 0;
  let queue = Promise.resolve();

  function show() {
    // A window that cannot draw one state must still send the next change.
    try {
      options.show(current!);
    } catch (error) {
      options.fail(`画面を更新できませんでした。(${error})`);
    }
  }

  /** The answer to a command. */
  function adopt(next: AppState) {
    // The user's own edits stay until every command has been answered.
    current =
      outstanding === 0 || !current ? next : { ...next, settings: current.settings };
    show();
  }

  /** A `state` event: everything but the settings, once there are some. */
  function receive(event: AppState) {
    if (current) {
      current = { ...event, settings: current.settings };
    } else {
      confirmed = event.settings;
      current = event;
    }
    show();
  }

  function enqueue(command: () => Promise<AppState>) {
    outstanding++;
    queue = queue.then(async () => {
      let next: AppState;
      try {
        next = await command();
        options.fail(null);
      } catch (error) {
        options.fail(`操作を完了できませんでした。(${error})`);
        try {
          next = await options.reload();
        } catch {
          outstanding--;
          return;
        }
      }
      outstanding--;
      confirmed = next.settings;
      adopt(next);
    });
  }

  return {
    receive,
    /** True while a change is on its way to the PC. */
    unsaved: (): boolean => outstanding > 0,
    change(patch: Partial<Settings>): void {
      if (!current) return;
      current = { ...current, settings: { ...current.settings, ...patch } };
      show();
      if (waiting) {
        Object.assign(waiting.patch, patch);
        return;
      }
      const update = (waiting = { patch: { ...patch } });
      enqueue(() => {
        if (waiting === update) waiting = null;
        return options.update({ ...confirmed!, ...update.patch });
      });
    },
    /** Done once the command's answer has been shown, or it has failed. */
    run(command: () => Promise<AppState>): Promise<void> {
      waiting = null;
      enqueue(command);
      return queue;
    },
    /** The phone chose another deck layout: adopt it unless an edit is in flight. */
    selectLayout(selected: number): void {
      if (!current || !confirmed || outstanding > 0) return;
      if (current.settings.deck.selected === selected) return;
      confirmed = { ...confirmed, deck: { ...confirmed.deck, selected } };
      current = {
        ...current,
        settings: { ...current.settings, deck: { ...current.settings.deck, selected } },
      };
      show();
    },
  };
}

type Control = HTMLInputElement | HTMLSelectElement;
type Key = keyof Settings;

const controls = (form: HTMLFormElement) =>
  form.querySelectorAll<Control>('[data-setting]');

function describe(key: Key, value: number): string {
  return key === 'acceleration' ? `${Math.round(value * 100)}%` : `${value.toFixed(1)}倍`;
}

function showAmount(control: Control): void {
  if (control.type === 'range') {
    // The style sheet colours the track up to the thumb from this.
    const { value, min, max } = control as HTMLInputElement;
    const fill = (Number(value) - Number(min)) / (Number(max) - Number(min));
    control.style.setProperty('--fill', String(fill));
  }
  const output = control.parentElement?.querySelector('output');
  if (output) output.value = describe(control.dataset.setting as Key, Number(control.value));
}

/** Every control applies as soon as it moves. */
export function bindControls(
  form: HTMLFormElement,
  change: (patch: Partial<Settings>) => void,
): void {
  form.addEventListener('submit', (event) => event.preventDefault());
  for (const control of controls(form)) {
    control.addEventListener('input', () => {
      const value =
        control.type === 'checkbox'
          ? (control as HTMLInputElement).checked
          : control.type === 'range'
            ? Number(control.value)
            : control.value;
      showAmount(control);
      change({ [control.dataset.setting as Key]: value });
    });
  }
}

export function showSettings(form: HTMLFormElement, settings: Settings): void {
  for (const control of controls(form)) {
    const value = settings[control.dataset.setting as Key];
    // The focused control too: the store holds what the user is editing, so
    // anything else here is what the PC really has.
    if (control.type === 'checkbox') {
      (control as HTMLInputElement).checked = value === true;
    } else if (control.type === 'radio') {
      (control as HTMLInputElement).checked = control.value === value;
    } else {
      control.value = String(value);
    }
    // A pen tablet may show the screen in its frame; a second monitor always does.
    if (control.dataset.setting === 'mirrorScreen') control.disabled = settings.mode !== 'pen';
    showAmount(control);
  }
  const penOptions = document.getElementById('pen-options');
  if (penOptions) penOptions.hidden = settings.mode !== 'pen';
  const penBg = document.getElementById('pen-background');
  if (penBg) penBg.hidden = settings.mode !== 'pen' || settings.mirrorScreen;
  const tapRow = document.getElementById('gesture-tap-row');
  if (tapRow) tapRow.classList.toggle('muted', !settings.tapClick);
}

export function showScreenProblem(problem: string | null): void {
  const note = document.getElementById('screen-problem')!;
  const text = problem ? `画面を映せません。${problem}` : '';
  // It is read out when it changes, and a state comes twice a second.
  if (note.textContent !== text) note.textContent = text;
  note.hidden = !problem;
}
