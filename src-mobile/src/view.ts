/**
 * The size told to the PC, which shapes the extra monitor to it: the area the
 * picture can have on this device, held wide, as the monitor always is.
 */
import type { ClientConfig } from './protocol';

interface Size {
  width: number;
  height: number;
}

type Bar = Pick<ClientConfig, 'showShortcutBar' | 'shortcutBarPosition' | 'shortcuts'>;

/** A page much narrower or wider than the screen does not have all of it. */
const WIDTH_SLACK = 0.05;

/** The shortcut bar in `monitor` mode, as style.css lays it out. */
const BAR = {
  cell: 80,
  row: 44,
  gap: 6,
  side: 12,
  top: 16,
  bottom: 20,
  toPicture: 8,
  /** A page lying this low has the bar beside the picture, as a column. */
  lowPage: 500,
  column: 188,
  wideColumn: 270,
  columnButtons: 14,
};

/** Element fullscreen on WebKit has an exit gesture and overlay that fight a touchpad. */
export function goesFullscreen(window: object, document: { fullscreenEnabled?: boolean }) {
  return !('ongesturestart' in window) && !!document.fullscreenEnabled;
}

/** What the picture is left with of `area`, the page held wide. */
function besideBar({ width, height }: Size, bar: Bar): Size {
  const count = bar.shortcuts.length;
  if (!bar.showShortcutBar || count === 0) return { width, height };
  if (width > height && height <= BAR.lowPage) {
    const column = count > BAR.columnButtons ? BAR.wideColumn : BAR.column;
    return { width: width - Math.min(0.4 * width, column) - BAR.side - BAR.toPicture, height };
  }
  const columns = Math.floor((width - 2 * BAR.side + BAR.gap) / (BAR.cell + BAR.gap));
  const rows = Math.ceil(count / Math.max(1, columns));
  const margin = bar.shortcutBarPosition === 'top' ? BAR.top : BAR.bottom;
  const taken = rows * BAR.row + (rows - 1) * BAR.gap + margin + BAR.toPicture;
  return { width, height: height - taken };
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
 * the screen; elsewhere the browser, the safe areas and the bar take from it.
 */
export function viewSize(
  screen: Size,
  viewport: Size,
  safe: Size,
  fullscreen: boolean,
  bar: Bar,
): Size {
  const area = fullscreen ? screen : besideBar(within(inBrowser(screen, viewport), safe), bar);
  return { width: side(area.width), height: side(area.height) };
}
