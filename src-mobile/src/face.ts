import type { Face } from './protocol';

/** The images each element has had, so that one shown before is back at once. */
const kept = new WeakMap<HTMLElement, Map<string, HTMLImageElement>>();

/** The name stays up until the image has arrived, and where it never does. */
export function paint(
  target: HTMLElement,
  { label, image, hideName }: Face & { hideName?: boolean },
): void {
  target.classList.remove('pictured', 'alone');
  target.removeAttribute('aria-label');
  if (image === undefined) {
    target.textContent = label;
    return;
  }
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
    picture.remove();
    had.delete(id);
  });
  picture.src = `/images/${id}`;
  had.set(id, picture);
  return picture;
}
