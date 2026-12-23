import type { AppState, Settings } from './api';

export interface StoreOptions {
  update(settings: Settings): Promise<AppState>;
  reload(): Promise<AppState>;
  show(state: AppState): void;
  fail(message: string | null): void;
}

/**
 * Keeps what the window shows in step with the PC. Commands run one at a time,
 * changes made while one is on its way are sent together, and until they are
 * answered an incoming state does not undo them.
 */
export function createStore(options: StoreOptions) {
  let current: AppState | null = null;
  /** The settings as the PC last answered. */
  let confirmed: Settings | null = null;
  /** An update that has not been sent yet. */
  let waiting: { patch: Partial<Settings> } | null = null;
  let outstanding = 0;
  let queue = Promise.resolve();

  function adopt(next: AppState) {
    if (outstanding === 0 || !current) {
      confirmed = next.settings;
      current = next;
    } else {
      current = { ...next, settings: current.settings };
    }
    options.show(current);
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
    receive: adopt,
    change(patch: Partial<Settings>): void {
      if (!current) return;
      current = { ...current, settings: { ...current.settings, ...patch } };
      options.show(current);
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
    run(command: () => Promise<AppState>): void {
      waiting = null;
      enqueue(command);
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
    if (control.type === 'checkbox') {
      (control as HTMLInputElement).checked = value === true;
    } else if (control !== document.activeElement) {
      control.value = String(value);
    }
    showAmount(control);
  }
}
