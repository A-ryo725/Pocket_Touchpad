import type { AppState } from './api';

/** A phone that could get through would have by then. */
const PATIENCE_MS = 30_000;

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

/**
 * The help for a phone that does not connect. It opens only when asked, but
 * stands out once a QR code has been shown for a while to no avail.
 */
export function createDiagnosis() {
  const button = $<HTMLButtonElement>('diagnose');
  const dialog = $<HTMLDialogElement>('diagnosis');
  const note = $('diagnose-note');
  let timer: ReturnType<typeof setTimeout> | undefined;
  let standing = false;

  function stand(out: boolean) {
    if (standing === out) return;
    standing = out;
    button.classList.toggle('attention', out);
    // Colour alone would not reach a screen reader.
    note.textContent = out
      ? 'まだ接続がありません。「つながらないとき」で確認できます。'
      : '';
  }

  button.addEventListener('click', () => dialog.showModal());

  return {
    show({ url, status }: AppState) {
      $('diagnosis-unreached').hidden = status.pageReached;
      $('diagnosis-reached').hidden = !status.pageReached;
      const waiting = !!url && !status.connected && !status.phoneSeen;
      if (!waiting) {
        clearTimeout(timer);
        timer = undefined;
        stand(false);
      } else if (timer === undefined) {
        timer = setTimeout(() => stand(true), PATIENCE_MS);
      }
    },
  };
}
