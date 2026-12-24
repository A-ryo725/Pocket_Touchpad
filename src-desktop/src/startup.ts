import type { AppState } from './api';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export interface StartupOptions {
  setAutostart(on: boolean): void;
  setStartMenu(on: boolean): void;
  /** The answer to the offer of the first run. */
  answer(autostart: boolean, startMenu: boolean): void;
}

/** Starting without a mouse: the offer of the first run and the two switches. */
export function createStartup(options: StartupOptions) {
  const offer = $('offer');
  const autostart = $<HTMLInputElement>('autostart');
  const startMenu = $<HTMLInputElement>('start-menu');
  const offerAutostart = $<HTMLInputElement>('offer-autostart');
  const offerMenu = $<HTMLInputElement>('offer-menu');

  $('offer-yes').addEventListener('click', () =>
    options.answer(offerAutostart.checked, offerMenu.checked),
  );
  $('offer-no').addEventListener('click', () => options.answer(false, false));
  autostart.addEventListener('change', () => options.setAutostart(autostart.checked));
  startMenu.addEventListener('change', () => options.setStartMenu(startMenu.checked));
  $('unregister').addEventListener('click', () => options.setAutostart(false));

  /** Shows or hides `part`; the focus must not vanish with it. */
  function reveal(part: HTMLElement, shown: boolean, next: HTMLElement) {
    const focused = part.contains(document.activeElement);
    part.hidden = !shown;
    if (!shown && focused) next.focus();
  }

  return {
    show({ launch }: AppState) {
      const { temporary } = launch;
      const blocked = launch.autostart === 'blocked';
      reveal(offer, launch.offer, document.querySelector('main')!);
      $('temporary').hidden = !temporary;

      autostart.checked = launch.autostart === 'on';
      startMenu.checked = launch.startMenu;
      // From the temporary folder only switching off is possible.
      autostart.disabled = temporary && !autostart.checked;
      startMenu.disabled = temporary && !startMenu.checked;
      reveal($('blocked'), blocked, autostart);

      const note = (id: string, on: boolean, usual: string) => {
        const text = temporary && !on ? '一時フォルダーから起動しているため、オンにできません' : usual;
        if ($(id).textContent !== text) $(id).textContent = text;
      };
      note(
        'autostart-state',
        autostart.checked,
        blocked ? 'Windows側でオフになっています' : 'サインインすると、QRコードの画面が開きます',
      );
      note('start-menu-state', launch.startMenu, 'Winキーを押して「PocketPad」と入力すると開けます');
    },
  };
}
