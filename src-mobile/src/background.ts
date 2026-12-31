import type { ClientConfig } from './protocol';

/** The image shown behind the current mode or deck layout, if any. */
export function backgroundOf(config: ClientConfig): string | undefined {
  return config.mode === 'deck' ? config.layouts[config.layout]?.background : config.background;
}

/** Keeps one still background image behind the page without blocking touches. */
export function createBackground(container: HTMLElement) {
  const kept = new Map<string, HTMLImageElement>();
  let wanted: string | undefined;
  let failed = false;

  function show(id: string | undefined): void {
    wanted = id;
    failed = false;
    container.classList.remove('shown');
    if (!id) {
      container.replaceChildren();
      return;
    }
    let picture = kept.get(id);
    if (!picture) {
      picture = document.createElement('img');
      picture.alt = '';
      picture.draggable = false;
      picture.decoding = 'async';
      picture.addEventListener('load', () => {
        // Ignore a picture that finished after another mode or layout replaced it.
        if (wanted === id && picture!.parentNode === container) {
          container.classList.add('shown');
        }
      });
      picture.addEventListener('error', () => {
        kept.delete(id);
        if (wanted === id && picture!.parentNode === container) {
          container.classList.remove('shown');
          picture!.remove();
          failed = true;
        }
      });
      picture.src = `/images/${id}`;
      kept.set(id, picture);
    }
    container.replaceChildren(picture);
    if (picture.complete && picture.naturalWidth > 0) {
      container.classList.add('shown');
    }
  }

  return {
    apply(config: ClientConfig): void {
      const id = backgroundOf(config);
      // Do not recreate or retry on repeated configs for the same background.
      if (id === wanted) return;
      show(id);
    },
    /** Re-fetches the active background only if its last fetch failed. */
    retry(): void {
      if (failed && wanted) show(wanted);
    },
  };
}
