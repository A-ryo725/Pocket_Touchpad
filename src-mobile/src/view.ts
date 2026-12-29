/**
 * The size told to the PC, which shapes the extra monitor to it: the area the
 * picture can have on this device, held wide, as the monitor always is.
 */

interface Size {
  width: number;
  height: number;
}

/** A page much narrower or wider than the screen does not have all of it. */
const WIDTH_SLACK = 0.05;

/** Element fullscreen on WebKit has an exit gesture and overlay that fight a touchpad. */
export function goesFullscreen(window: object, document: { fullscreenEnabled?: boolean }) {
  return !('ongesturestart' in window) && !!document.fullscreenEnabled;
}

/** What the page has of `screen`, held wide, with the browser's bars showing. */
function inBrowser(screen: Size, viewport: Size): Size {
  if (!(viewport.width >= 1 && viewport.height >= 1)) return screen;
  // iOS names the sides as held upright, however it is held. Android swaps them.
  const long = Math.max(screen.width, screen.height);
  const short = Math.min(screen.width, screen.height);
  // Only an upright page is taller than the screen is wide.
  const upright = viewport.height > short;
  const across = upright ? short : long;
  // Beside another app, or zoomed: the page's own shape is what counts.
  if (!(Math.abs(viewport.width - across) <= across * WIDTH_SLACK)) return viewport;
  const bars = Math.max(0, (upright ? long : short) - viewport.height);
  return { width: long, height: short - bars };
}

/** A side as the PC takes it, which refuses all but 1 to 16384. */
const side = (length: number) => Math.min(16384, Math.max(1, Math.round(length) || 1));

/** What the safe areas leave of `area`: a home indicator, a notch. */
const within = (area: Size, safe: Size): Size => ({
  width: area.width - (safe.width || 0),
  height: area.height - (safe.height || 0),
});

/**
 * `screen` is what the browser says of the screen, `viewport` the layout
 * viewport, which no keyboard or pinch changes, and `safe` what the safe areas
 * take of its width and height. Where the page goes fullscreen the picture has
 * the screen; elsewhere the browser and the safe areas take from it.
 */
export function viewSize(
  screen: Size,
  viewport: Size,
  safe: Size,
  fullscreen: boolean,
): Size {
  const area = fullscreen ? screen : within(inBrowser(screen, viewport), safe);
  return { width: side(area.width), height: side(area.height) };
}
