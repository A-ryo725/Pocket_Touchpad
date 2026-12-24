/// <reference types="vite/client" />
import page from '../index.html?raw';

// happy-dom has no `new Option()`.
globalThis.Option ??= function (text: string, value: string) {
  const option = document.createElement('option');
  option.text = text;
  option.value = value;
  return option;
} as unknown as typeof Option;

/** Puts the window's own markup, without its script, into the test DOM. */
export function loadPage(): void {
  document.body.innerHTML = page.split('<body>')[1].split('<script')[0];
}
