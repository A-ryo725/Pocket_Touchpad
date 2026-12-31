import type { Face } from './protocol';

/** The images each element has had, so that one shown before is back at once. */
const kept = new WeakMap<HTMLElement, Map<string, HTMLImageElement>>();
/** What each element with an image was last painted with. */
const faces = new WeakMap<HTMLElement, Face & { hideName?: boolean }>();

/** The name stays up until the image has arrived, and where it never does. */
export function paint(target: HTMLElement, face: Face & { hideName?: boolean }): void {
  const { label, image, hideName } = face;
  target.classList.remove('pictured', 'alone', 'failed');
  target.removeAttribute('aria-label');
  if (image === undefined) {
    target.textContent = label;
    return;
  }
  faces.set(target, face);
  const name = document.createElement('span');
  name.className = 'name';
  name.textContent = label;
  if (hideName) {
    target.classList.add('alone');
    // A name that is not displayed is not read out.
    target.setAttribute('aria-label', label);
  }
  const picture = pictureOf(target, image);
  target.replaceChildren(picture, name);
  if (picture.complete && picture.naturalWidth > 0) target.classList.add('pictured');
}

/** Asks again for the images that did not arrive, which a lost connection may have caused. */
export function retry(): void {
  for (const target of document.querySelectorAll<HTMLElement>('.failed')) {
    paint(target, faces.get(target)!);
  }
}

function pictureOf(target: HTMLElement, id: string): HTMLImageElement {
  let had = kept.get(target);
  if (!had) kept.set(target, (had = new Map()));
  const known = had.get(id);
  if (known) return known;
  const picture = document.createElement('img');
  picture.className = 'image';
  picture.alt = '';
  picture.draggable = false;
  picture.decoding = 'async';
  // Before `src`, or what is not on the screen is fetched all the same.
  picture.loading = 'lazy';
  picture.addEventListener('load', () => {
    // It may have made way for another by now.
    if (picture.parentNode === target) target.classList.add('pictured');
  });
  picture.addEventListener('error', () => {
    // Marked for `retry`, unless it has made way for another by now.
    if (picture.parentNode === target) target.classList.add('failed');
    picture.remove();
    had.delete(id);
  });
  picture.src = `/images/${id}`;
  had.set(id, picture);
  return picture;
}
