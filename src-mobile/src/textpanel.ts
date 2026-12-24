/** The box for typing text to the PC, and the buttons beside it. */
import { TextResult, firstPart, parseResult, sealText, type TextInput } from './text';

export const textTuning = {
  /** A result that has not come by now is not coming. */
  resultTimeoutMs: 5000,
  /** The visible height has lost this much: the keyboard is up. */
  keyboardPx: 100,
  /** And is down again once no more than this is missing. */
  restoredPx: 50,
};

const MAX_CHARS = 2000;

const RESCAN = 'QRコードを読み取り直してください';
const FAILED = 'PCに入力できませんでした';
const UNSURE = '送れたかPCで確かめてください';
const EDITED = 'PCに入力しました。直した文字は残しています';

export interface TextDeps {
  /** From the address; null when it has none. */
  key: Uint8Array | null;
  /** 24 bytes that have never been used before. */
  nonce(): Uint8Array;
  /** False when nothing can be sent. */
  send(frame: ArrayBuffer): boolean;
  viewport: VisualViewport | null;
  layoutHeight(): number;
  /** Android can put the keyboard away and leave the box focused. */
  closesWithKeyboard: boolean;
}

/** Whether the browser may do what it does by default with this event. */
export function allowsDefault(type: string, target: EventTarget | null): boolean {
  const element = target as Partial<Element> | null;
  // The box alone has a menu, for pasting.
  if (type === 'contextmenu') return element?.id === 'text-box';
  if (type !== 'touchstart' && type !== 'touchmove') return false;
  return !!element?.closest?.('[data-native]');
}

export function createTextPanel(deps: TextDeps) {
  const app = document.getElementById('app')!;
  const panel = document.getElementById('text')!;
  const note = document.getElementById('text-note')!;
  const box = document.getElementById('text-box') as HTMLInputElement;
  const remove = document.getElementById('text-delete')!;
  const submitButton = document.getElementById('text-send')!;
  const root = document.documentElement;

  let enabled = false;
  let paused = false;
  let composing = false;
  /** The box is blurred only to end a composition. */
  let committing = false;
  let seq = 0;
  /** The one frame on its way, and the text it holds. */
  let pending: { seq: number; text: string; typed?: boolean } | null = null;
  /** What of a long text is still to follow it. */
  let rest = '';
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** The visible screen: its height with no keyboard, and whether one is up. */
  let full = 0;
  let width = 0;
  let keyboard = false;

  const isOpen = () => !panel.hidden;

  function show() {
    const empty = box.value === '';
    submitButton.textContent = empty ? 'Enter' : '送信';
    remove.hidden = !empty;
  }

  function fit() {
    const view = deps.viewport;
    if (!view || !isOpen()) return;
    if (view.width !== width) {
      // Turned: what was known of the height no longer holds.
      width = view.width;
      full = 0;
      keyboard = false;
    }
    full = Math.max(full, view.height, deps.layoutHeight());
    root.style.setProperty('--visible-top', `${view.offsetTop}px`);
    root.style.setProperty('--visible-height', `${view.height}px`);
    const missing = full - view.height;
    if (missing > textTuning.keyboardPx) {
      keyboard = true;
    } else if (keyboard && missing <= textTuning.restoredPx) {
      keyboard = false;
      if (deps.closesWithKeyboard) return close();
    }
    app.classList.toggle('keyboard', keyboard);
  }

  function open() {
    if (!enabled || isOpen()) return;
    panel.hidden = false;
    app.classList.add('typing');
    if (!deps.key) note.textContent = RESCAN;
    // Within the tap, or iOS shows no keyboard.
    box.focus();
    width = 0;
    fit();
    show();
  }

  function close() {
    if (!isOpen()) return;
    panel.hidden = true;
    app.classList.remove('typing');
    app.classList.remove('keyboard');
    box.blur();
  }

  /** Sends one frame; false if it could not go. */
  function transmit(input: TextInput): boolean {
    const frame = sealText(deps.key!, seq, deps.nonce(), input);
    if (!deps.send(frame)) return false;
    pending = { seq, text: input.kind === 'text' ? input.text : '' };
    seq = (seq + 1) & 0xffff;
    note.textContent = '';
    timer = setTimeout(lost, textTuning.resultTimeoutMs);
    return true;
  }

  /** Sends the first part of `text` and keeps the rest for later. */
  function sendText(text: string) {
    const part = firstPart(text);
    if (transmit({ kind: 'text', text: part })) rest = text.slice(part.length);
  }

  /** Takes what the PC has typed out of the box, and sends what follows. */
  function settle() {
    if (!pending?.typed || composing) return;
    const { text } = pending;
    pending = null;
    const at = box.value.indexOf(text);
    if (at < 0) note.textContent = EDITED;
    else if (text) box.setRangeText('', at, at + text.length, 'preserve');
    show();
    const next = rest;
    rest = '';
    // Only what is still there as it was when sent.
    if (next && at >= 0 && !paused && box.value.startsWith(next)) sendText(next);
  }

  /** Ends a composition, keeping the keyboard. */
  function commit() {
    committing = true;
    box.blur();
    box.focus();
    committing = false;
    composing = false;
  }

  const ready = () => !paused && !!deps.key;

  function submit() {
    if (!ready()) return;
    if (composing) commit();
    settle();
    if (pending) return;
    if (box.value === '') transmit({ kind: 'enter' });
    else sendText(box.value);
  }

  function backspace() {
    settle();
    if (ready() && !pending) transmit({ kind: 'backspace' });
  }

  /** The result will not come, or the connection that would bring it is gone. */
  function lost() {
    rest = '';
    // A text already known to be typed only waits for its composition to end.
    if (!pending || pending.typed) return;
    clearTimeout(timer);
    pending = null;
    note.textContent = UNSURE;
  }

  /** The pointer each button was pressed by. */
  const armed = new Map<HTMLElement, number>();
  function onTap(button: HTMLElement, action: () => void) {
    button.addEventListener('pointerdown', (e) => {
      e.preventDefault();
      armed.set(button, e.pointerId);
    });
    // A mouse would take the focus, and with it the keyboard.
    button.addEventListener('mousedown', (e) => e.preventDefault());
    button.addEventListener('pointercancel', () => armed.delete(button));
    button.addEventListener('pointerup', (e) => {
      if (armed.get(button) !== e.pointerId) return;
      armed.delete(button);
      action();
    });
  }
  onTap(document.getElementById('text-close')!, close);
  onTap(remove, backspace);
  onTap(submitButton, submit);

  box.addEventListener('input', () => {
    note.textContent = deps.key ? '' : RESCAN;
    show();
  });
  box.addEventListener('compositionstart', () => (composing = true));
  box.addEventListener('compositionend', () => {
    composing = false;
    // Not from inside the event, while the input method still holds the box.
    setTimeout(settle);
  });
  box.addEventListener('keydown', (e) => {
    // 229 is the input method's: Safari ends the composition before this key.
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Enter') {
      e.preventDefault();
      if (!e.repeat) submit();
    } else if (e.key === 'Backspace' && box.value === '' && !composing) {
      e.preventDefault();
      if (!e.repeat) backspace();
    }
  });
  // A one line box drops line breaks, joining the words on either side.
  box.addEventListener('paste', (e) => {
    e.preventDefault();
    const text = (e.clipboardData?.getData('text/plain') ?? '').replace(/\r\n?|\n/g, ' ');
    const start = box.selectionStart ?? box.value.length;
    const end = box.selectionEnd ?? start;
    const room = Math.max(0, MAX_CHARS - box.value.length + (end - start));
    let part = text.slice(0, room);
    if (/[\ud800-\udbff]$/.test(part)) part = part.slice(0, -1);
    box.setRangeText(part, start, end, 'end');
    show();
  });
  box.addEventListener('blur', () => {
    // A window that loses the focus leaves it on the box.
    if (!committing && document.activeElement !== box) close();
  });
  deps.viewport?.addEventListener('resize', fit);
  deps.viewport?.addEventListener('scroll', fit);

  return {
    open,
    isOpen,
    lost,
    apply(config: { textInput: boolean; paused: boolean }) {
      enabled = config.textInput;
      paused = config.paused;
      if (!enabled) close();
    },
    /** A binary frame from the PC that is not a ping. */
    result(data: ArrayBuffer) {
      const answer = parseResult(data);
      if (!answer || !pending || answer.seq !== pending.seq) return;
      clearTimeout(timer);
      if (answer.result === TextResult.Typed) {
        pending.typed = true;
        settle();
        return;
      }
      pending = null;
      rest = '';
      if (answer.result === TextResult.Failed) note.textContent = FAILED;
    },
    /** Gives up a pointer that has turned out to be a palm. */
    lift(pointerId: number) {
      for (const [button, pointer] of armed) {
        if (pointer === pointerId) armed.delete(button);
      }
    },
  };
}
