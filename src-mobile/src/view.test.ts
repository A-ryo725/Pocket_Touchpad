import { describe, expect, it } from 'vitest';
import { goesFullscreen, viewSize } from './view';

type Config = Parameters<typeof viewSize>[4];

const noBar: Config = { showShortcutBar: false, shortcutBarPosition: 'bottom', shortcuts: [] };
const bar = (count: number, shortcutBarPosition: 'top' | 'bottom' = 'bottom'): Config => ({
  showShortcutBar: true,
  shortcutBarPosition,
  shortcuts: Array.from({ length: count }, (_, id) => ({ id, label: `${id}` })),
});

const size = (width: number, height: number) => ({ width, height });

const noInsets = size(0, 0);

/** A page with the browser's bars, on a device that does not go fullscreen. */
const inBrowser = (
  screen: [number, number],
  viewport: [number, number],
  config = noBar,
  insets = noInsets,
) => viewSize(size(...screen), size(...viewport), insets, false, config);

/** The monitor the PC picks: `nearest` of `SIZES` in src-tauri/src/display/layout.rs. */
function monitor({ width, height }: { width: number; height: number }) {
  const shape = (w: number, h: number) => Math.max(w, h) / Math.min(w, h);
  const off = ([w, h]: number[]) => Math.abs(shape(w!, h!) - shape(width, height));
  const sizes = [
    [1440, 1080],
    [1544, 1080],
    [1616, 1080],
    [1728, 1080],
    [1920, 1080],
    [1920, 888],
  ];
  return sizes.reduce((best, next) => (off(next) < off(best) ? next : best)).join('x');
}

describe('viewSize, where the browser keeps its bars', () => {
  // iPad Air 4 in Safari. iOS says 820x1180 whichever way it is held.
  it('is the screen less the bars, on a tablet held wide', () => {
    const view = inBrowser([820, 1180], [1180, 746]);
    expect(view).toEqual(size(1180, 746));
    expect(monitor(view)).toBe('1728x1080');
  });

  it('is the same on a tablet held upright, as the monitor is wide all the same', () => {
    expect(inBrowser([820, 1180], [820, 1106])).toEqual(size(1180, 746));
  });

  it('does not care which way round the screen is reported', () => {
    expect(inBrowser([1180, 820], [1180, 746])).toEqual(size(1180, 746));
    expect(inBrowser([1180, 820], [820, 1106])).toEqual(size(1180, 746));
  });

  it('is the whole screen for a home-screen page without bars', () => {
    expect(inBrowser([820, 1180], [1180, 820])).toEqual(size(1180, 820));
    expect(inBrowser([820, 1180], [820, 1180])).toEqual(size(1180, 820));
  });

  it('is the viewport beside another app, held either way', () => {
    // Half and two thirds of a wide screen, and half of an upright one.
    expect(inBrowser([820, 1180], [585, 746])).toEqual(size(585, 746));
    expect(inBrowser([820, 1180], [781, 746])).toEqual(size(781, 746));
    expect(inBrowser([820, 1180], [405, 1106])).toEqual(size(405, 1106));
    // Upright in shape, but wider than the screen is when upright.
    expect(inBrowser([1024, 1366], [900, 950])).toEqual(size(900, 950));
  });

  it('is the viewport when the page is zoomed, which keeps its shape', () => {
    expect(inBrowser([820, 1180], [1026, 649])).toEqual(size(1026, 649));
    expect(inBrowser([820, 1180], [1388, 878])).toEqual(size(1388, 878));
  });

  it('takes off the safe areas, which the picture does not get either', () => {
    // The home indicator of an iPad Air 4, with the browser's bars and without.
    const indicator = size(0, 20);
    const view = inBrowser([820, 1180], [1180, 746], noBar, indicator);
    expect(view).toEqual(size(1180, 726));
    expect(monitor(view)).toBe('1728x1080');
    expect(inBrowser([820, 1180], [820, 1106], noBar, indicator)).toEqual(view);
    // With a row of tabs as well, the 20 are what decide.
    const tabbed = inBrowser([820, 1180], [1180, 712], noBar, indicator);
    expect(tabbed).toEqual(size(1180, 692));
    expect(monitor(tabbed)).toBe('1920x1080');
    expect(inBrowser([820, 1180], [1180, 746], bar(11), indicator)).toEqual(size(1180, 654));
    // A notch at each side of a phone, and beside another app.
    expect(inBrowser([390, 844], [844, 340], noBar, size(94, 21))).toEqual(size(750, 319));
    expect(inBrowser([820, 1180], [585, 746], noBar, indicator)).toEqual(size(585, 726));
  });

  it('takes off the shortcut bar, which the picture does not get', () => {
    // One row of 44, its margin from the edge and the gap to the picture.
    expect(inBrowser([820, 1180], [1180, 746], bar(11))).toEqual(size(1180, 674));
    expect(inBrowser([820, 1180], [1180, 746], bar(11, 'top'))).toEqual(size(1180, 678));
    // Held upright it is still the bar of the wide page that counts.
    expect(inBrowser([820, 1180], [820, 1106], bar(11))).toEqual(size(1180, 674));
    // 14 do not fit across 1180.
    expect(inBrowser([820, 1180], [1180, 746], bar(14))).toEqual(size(1180, 624));
  });

  it('takes the bar off the side of a phone, where it stands beside the picture', () => {
    expect(inBrowser([390, 844], [844, 340], bar(11))).toEqual(size(636, 340));
    expect(inBrowser([390, 844], [844, 340], bar(24))).toEqual(size(554, 340));
  });
});

describe('viewSize, where the page goes fullscreen', () => {
  it('is the whole screen, whatever the viewport, the safe areas and the bar', () => {
    const full = (screen: [number, number]) =>
      viewSize(size(...screen), size(800, 1180), size(0, 20), true, bar(11));
    // Android swaps the two with the way it is held.
    expect(full([800, 1280])).toEqual(size(800, 1280));
    expect(full([1280, 800])).toEqual(size(1280, 800));
  });
});

describe('viewSize, odd values', () => {
  /** What the PC takes, as src-tauri/src/protocol/screen.rs has it. */
  const taken = (n: number) => Number.isInteger(n) && n >= 1 && n <= 16384;
  const odd: [number, number][] = [
    [0, 0],
    [-1, -1],
    [NaN, NaN],
    [Infinity, Infinity],
    [1e9, 1],
    [1180.4, 745.6],
    [1, 1],
  ];

  it('never leaves what the PC takes', () => {
    for (const screen of [...odd, [820, 1180] as [number, number]]) {
      for (const viewport of [...odd, [1180, 746] as [number, number]]) {
        for (const fullscreen of [true, false]) {
          for (const config of [noBar, bar(24)]) {
            for (const insets of [noInsets, size(NaN, -1), size(Infinity, 5000)]) {
              const view = viewSize(size(...screen), size(...viewport), insets, fullscreen, config);
              const what = `${screen} ${viewport} ${fullscreen}: ${view.width}x${view.height}`;
              expect(taken(view.width) && taken(view.height), what).toBe(true);
            }
          }
        }
      }
    }
  });

  it('is the screen while the page has no size', () => {
    expect(inBrowser([820, 1180], [0, 0])).toEqual(size(820, 1180));
  });

  it('rounds', () => {
    expect(inBrowser([820, 1180], [1180.4, 745.6])).toEqual(size(1180, 746));
  });
});

describe('goesFullscreen', () => {
  const enabled = { fullscreenEnabled: true };

  it('is where the browser allows it, but not on WebKit', () => {
    expect(goesFullscreen({}, enabled)).toBe(true);
    expect(goesFullscreen({}, { fullscreenEnabled: false })).toBe(false);
    expect(goesFullscreen({}, {})).toBe(false);
    expect(goesFullscreen({ ongesturestart: null }, enabled)).toBe(false);
  });
});
