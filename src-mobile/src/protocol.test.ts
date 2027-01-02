import { describe, expect, it } from 'vitest';
import {
  Button,
  ButtonState,
  Gesture,
  RETRY,
  encodeAnswer,
  encodeButton,
  encodeDeckButton,
  encodeDial,
  encodeDialCenter,
  encodeGesture,
  encodePen,
  encodePinch,
  encodeMove,
  encodeScroll,
  encodeShortcut,
  encodeTouch,
  encodeView,
  isPing,
  MAX_STEPS,
  PenPhase,
  TouchPhase,
  parseConfig,
  parseOffer,
} from './protocol';

const bytes = (b: ArrayBuffer) => [...new Uint8Array(b)];

describe('binary frames', () => {
  it('encodes move as little endian i16 pairs', () => {
    expect(bytes(encodeMove(-1, 300))).toEqual([0x01, 0xff, 0xff, 0x2c, 0x01]);
  });

  it('keeps the i16 limits', () => {
    expect(bytes(encodeMove(-32768, 32767))).toEqual([0x01, 0x00, 0x80, 0xff, 0x7f]);
    expect(bytes(encodeScroll(32767, -32768))).toEqual([0x03, 0xff, 0x7f, 0x00, 0x80]);
  });

  it('encodes buttons and shortcuts', () => {
    expect(bytes(encodeButton(Button.Right, ButtonState.Click))).toEqual([0x02, 1, 2]);
    expect(bytes(encodeButton(Button.Middle, ButtonState.Down))).toEqual([0x02, 2, 1]);
    expect(bytes(encodeButton(Button.Back, ButtonState.Click))).toEqual([0x02, 3, 2]);
    expect(bytes(encodeButton(Button.Forward, ButtonState.Click))).toEqual([0x02, 4, 2]);
    expect(bytes(encodeShortcut(0x1234))).toEqual([0x06, 0x34, 0x12]);
    expect(bytes(encodeShortcut(65535))).toEqual([0x06, 0xff, 0xff]);
  });

  it('encodes a pinch as gesture 0 with a little endian i16', () => {
    expect(bytes(encodePinch(693))).toEqual([0x04, 0, 0xb5, 0x02]);
    expect(bytes(encodePinch(-693))).toEqual([0x04, 0, 0x4b, 0xfd]);
    expect(bytes(encodePinch(32767))).toEqual([0x04, 0, 0xff, 0x7f]);
    expect(bytes(encodePinch(-32768))).toEqual([0x04, 0, 0x00, 0x80]);
  });

  it('encodes the three finger gestures with no value', () => {
    const all = [
      Gesture.SwipeUp,
      Gesture.SwipeDown,
      Gesture.SwipeLeft,
      Gesture.SwipeRight,
      Gesture.Tap,
    ];
    expect(all.map((g) => bytes(encodeGesture(g)))).toEqual(
      [1, 2, 3, 4, 5].map((id) => [0x04, id, 0, 0]),
    );
  });

  it('has fixed frame lengths', () => {
    expect(encodeMove(0, 0).byteLength).toBe(5);
    expect(encodeScroll(0, 0).byteLength).toBe(5);
    expect(encodeButton(Button.Left, ButtonState.Up).byteLength).toBe(3);
    expect(encodeShortcut(1).byteLength).toBe(3);
    expect(encodePinch(1).byteLength).toBe(4);
    expect(encodeGesture(Gesture.Tap).byteLength).toBe(4);
  });

  it('encodes a pen in 8 bytes, as the PC reads them', () => {
    expect([...new Uint8Array(encodePen(PenPhase.Contact, 0x1234, 65535, 1024))]).toEqual([
      0x08, 2, 0x34, 0x12, 0xff, 0xff, 0x00, 0x04,
    ]);
    expect([...new Uint8Array(encodePen(PenPhase.Leave, 0, 1, 0))]).toEqual([8, 0, 0, 0, 1, 0, 0, 0]);
  });

  it('encodes a touch in 7 bytes, as the PC reads them', () => {
    expect(bytes(encodeTouch(9, TouchPhase.Down, 0x1234, 65535))).toEqual([
      0x0a, 9, 1, 0x34, 0x12, 0xff, 0xff,
    ]);
  });

  it('numbers the phases of a touch and keeps the u16 limits', () => {
    const all = [TouchPhase.Up, TouchPhase.Down, TouchPhase.Move, TouchPhase.Cancel];
    expect(all.map((phase) => bytes(encodeTouch(0, phase, 0, 65535)))).toEqual(
      [0, 1, 2, 3].map((phase) => [0x0a, 0, phase, 0, 0, 0xff, 0xff]),
    );
    expect(bytes(encodeTouch(0, TouchPhase.Up, 65535, 0))).toEqual([0x0a, 0, 0, 0xff, 0xff, 0, 0]);
  });

  it('encodes a button of the deck in 4 bytes, as the PC reads them', () => {
    expect(bytes(encodeDeckButton(2, 11, true))).toEqual([0x0b, 2, 11, 1]);
    expect(bytes(encodeDeckButton(0, 0, false))).toEqual([0x0b, 0, 0, 0]);
  });

  it('encodes steps of the dial as a little endian i16, up to 32 each way', () => {
    expect(MAX_STEPS).toBe(32);
    expect(bytes(encodeDial(1, 3, -32))).toEqual([0x0c, 1, 3, 0xe0, 0xff]);
    expect(bytes(encodeDial(0, 0, 32))).toEqual([0x0c, 0, 0, 0x20, 0x00]);
  });

  it('encodes tapping the centre of the dial in 2 bytes', () => {
    expect(bytes(encodeDialCenter(0))).toEqual([0x0d, 0]);
    expect(bytes(encodeDialCenter(2))).toEqual([0x0d, 2]);
  });

  it('recognises only 5 byte ping frames', () => {
    expect(isPing(new Uint8Array([0x05, 1, 2, 3, 4]).buffer)).toBe(true);
    expect(isPing(new Uint8Array([0x05, 1, 2]).buffer)).toBe(false);
    expect(isPing(new Uint8Array([0x01, 1, 2, 3, 4]).buffer)).toBe(false);
    expect(isPing(new ArrayBuffer(0))).toBe(false);
  });
});

describe('parseConfig', () => {
  const config = {
    showButtons: true,
    showShortcutBar: false,
    shortcutBarPosition: 'bottom',
    orientation: 'landscape',
    tapClick: true,
    dragLock: false,
    swipeNavigation: false,
    pinchZoom: true,
    palmRejection: 'auto',
    gestures: [1, 5],
    shortcuts: [
      { id: 3, label: 'コピー' },
      { id: 4, label: '保存', image: '0123456789abcdef0123456789abcdef' },
    ],
    paused: false,
    mode: 'touchpad',
    screen: false,
    screenAspect: 1.6,
    theme: 'auto',
    layout: 1,
    layouts: [
      {
        dial: [
          { label: 'ズーム', image: '0123456789abcdef0123456789abcdef' },
          { label: 'ブラシサイズ' },
          { label: '元に戻す／やり直す' },
          { label: 'スクロール' },
        ],
        buttons: [
          { label: 'Shift', hold: true },
          { label: 'x', hold: false, image: 'f'.repeat(32) },
          ...Array(10).fill(null),
        ],
      },
      { dial: [{ label: 'コマ送り' }], buttons: Array(12).fill(null) },
      { dial: [{ label: '音量' }], buttons: Array(12).fill({ label: 'x', hold: false }) },
    ],
  };
  const frame = (patch: object = {}) => JSON.stringify({ type: 'config', ...config, ...patch });

  it('reads a config frame without its type', () => {
    expect(parseConfig(frame())).toEqual(config);
    expect(parseConfig(frame({ paused: true }))).toEqual({ ...config, paused: true });
    for (const palmRejection of ['on', 'off']) {
      expect(parseConfig(frame({ palmRejection }))).toEqual({ ...config, palmRejection });
    }
    for (const mode of ['pen', 'monitor', 'deck']) {
      expect(parseConfig(frame({ mode }))).toEqual({ ...config, mode });
    }
    for (const theme of ['auto', 'dark', 'light']) {
      expect(parseConfig(frame({ theme }))).toEqual({ ...config, theme });
    }
  });

  it('returns null for malformed input', () => {
    expect(parseConfig('{nope')).toBeNull();
    expect(parseConfig('null')).toBeNull();
    expect(parseConfig(frame({ type: 'other' }))).toBeNull();
    expect(parseConfig(frame({ shortcuts: {} }))).toBeNull();
    expect(parseConfig(frame({ shortcuts: [{ id: '3', label: 'x' }] }))).toBeNull();
    expect(parseConfig(frame({ shortcuts: [null] }))).toBeNull();
    expect(parseConfig(frame({ tapClick: 'yes' }))).toBeNull();
    expect(parseConfig(frame({ swipeNavigation: undefined }))).toBeNull();
    expect(parseConfig(frame({ pinchZoom: undefined }))).toBeNull();
    expect(parseConfig(frame({ paused: undefined }))).toBeNull();
    expect(parseConfig(frame({ palmRejection: undefined }))).toBeNull();
    expect(parseConfig(frame({ palmRejection: true }))).toBeNull();
    for (const mode of [undefined, 'extend', true]) {
      expect(parseConfig(frame({ mode }))).toBeNull();
    }
    for (const theme of [undefined, 'sepia', true]) {
      expect(parseConfig(frame({ theme }))).toBeNull();
    }
    expect(parseConfig(frame({ screen: undefined }))).toBeNull();
    for (const screenAspect of [undefined, 0, -1, '1.6']) {
      expect(parseConfig(frame({ screenAspect }))).toBeNull();
    }
    expect(parseConfig(frame({ gestures: undefined }))).toBeNull();
    expect(parseConfig(frame({ gestures: ['1'] }))).toBeNull();
    expect(parseConfig(frame({ orientation: 'sideways' }))).toBeNull();
    expect(parseConfig(frame({ shortcutBarPosition: 'left' }))).toBeNull();
  });

  it('returns null unless the layout to show is one of the 3', () => {
    for (const layout of [0, 1, 2]) {
      expect(parseConfig(frame({ layout }))).toEqual({ ...config, layout });
    }
    for (const layout of [undefined, null, -1, 3, 1.5, '1']) {
      expect(parseConfig(frame({ layout })), String(layout)).toBeNull();
    }
  });

  it('takes for an image 32 lower case hex digits and nothing else', () => {
    const [first, second, third] = config.layouts;
    const places = (patch: object) => [
      frame({ shortcuts: [{ id: 1, label: 'x', ...patch }] }),
      frame({ layouts: [{ ...first, dial: [{ label: 'x', ...patch }] }, second, third] }),
      frame({
        layouts: [
          { ...first, buttons: [{ label: 'x', hold: false, ...patch }, ...Array(11).fill(null)] },
          second,
          third,
        ],
      }),
    ];
    for (const text of places({ image: 'a0'.repeat(16) })) {
      expect(parseConfig(text), text).not.toBeNull();
    }
    const not = ['', '../settings.json', 'a'.repeat(31), 'a'.repeat(33), 'A'.repeat(32),
      'g'.repeat(32), `${'a'.repeat(32)}\n`, 5, null];
    for (const image of not) {
      for (const text of places({ image })) expect(parseConfig(text), text).toBeNull();
    }
  });

  it('returns null unless there are 3 layouts of 12 buttons and 1 to 4 roles', () => {
    const [first, second, third] = config.layouts;
    const withFirst = (patch: object) =>
      parseConfig(frame({ layouts: [{ ...first, ...patch }, second, third] }));
    expect(withFirst({})).not.toBeNull();
    for (const layouts of [undefined, {}, [first, second], [first, second, third, first]]) {
      expect(parseConfig(frame({ layouts }))).toBeNull();
    }
    expect(parseConfig(frame({ layouts: [first, second, null] }))).toBeNull();
    for (const patch of [
      { dial: [] },
      { dial: Array(5).fill({ label: 'a' }) },
      // Names alone, as an earlier version sent them.
      { dial: ['a'] },
      { dial: [null] },
      { dial: [{ label: 1 }] },
      { dial: 'ab' },
      { buttons: Array(11).fill(null) },
      { buttons: Array(13).fill(null) },
      { buttons: [{ label: 'x' }, ...Array(11).fill(null)] },
      { buttons: [{ hold: true }, ...Array(11).fill(null)] },
      { buttons: [false, ...Array(11).fill(null)] },
    ]) {
      expect(withFirst(patch), JSON.stringify(patch)).toBeNull();
    }
  });

  it('validates join and background fields', () => {
    const id = '0123456789abcdef0123456789abcdef';
    const [first, second, third] = config.layouts;
    for (const join of ['right', 'below'] as const) {
      const parsed = parseConfig(
        frame({
          background: id,
          layouts: [
            {
              ...first,
              background: id,
              buttons: [{ label: 'x', hold: false, join }, ...Array(11).fill(null)],
            },
            second,
            third,
          ],
        }),
      );
      expect(parsed?.background).toBe(id);
      expect(parsed?.layouts[0]?.background).toBe(id);
      expect(parsed?.layouts[0]?.buttons[0]?.join).toBe(join);
    }
    for (const bad of ['', 'A'.repeat(32), '../x', 5, null]) {
      expect(parseConfig(frame({ background: bad })), String(bad)).toBeNull();
      expect(
        parseConfig(frame({ layouts: [{ ...first, background: bad }, second, third] })),
        String(bad),
      ).toBeNull();
    }
    for (const bad of ['', 'left', 'above', 5, null]) {
      expect(
        parseConfig(
          frame({
            layouts: [
              { ...first, buttons: [{ label: 'x', hold: false, join: bad }, ...Array(11).fill(null)] },
              second,
              third,
            ],
          }),
        ),
        String(bad),
      ).toBeNull();
    }
  });

  it('validates dialSwitch on layouts', () => {
    const [first, second, third] = config.layouts;
    const withSwitch = (dialSwitch: unknown) =>
      parseConfig(frame({ layouts: [{ ...first, dialSwitch }, second, third] }));
    expect(withSwitch('次の配置')?.layouts[0]!.dialSwitch).toBe('次の配置');
    expect(withSwitch(undefined)?.layouts[0]!.dialSwitch).toBeUndefined();
    for (const bad of [null, 1, true, {}]) {
      expect(withSwitch(bad), String(bad)).toBeNull();
    }
  });
});

describe('setting up the video', () => {
  it('reads an offer', () => {
    expect(parseOffer('{"type":"offer","id":3,"sdp":"v=0"}')).toEqual({ id: 3, sdp: 'v=0' });
  });

  it('takes nothing else for one', () => {
    for (const text of ['', '{', 'null', '{"type":"config","id":3,"sdp":"v=0"}',
      '{"type":"offer","id":3}', '{"type":"offer","id":"3","sdp":"v=0"}']) {
      expect(parseOffer(text), text).toBeNull();
    }
  });

  it('writes an answer and a request to start over', () => {
    expect(JSON.parse(encodeAnswer(3, 'v=0\r\n'))).toEqual({ type: 'answer', id: 3, sdp: 'v=0\r\n' });
    expect(JSON.parse(RETRY)).toEqual({ type: 'retry' });
  });

  it('says how large the picture can be, in whole pixels', () => {
    expect(JSON.parse(encodeView(1024.4, 767.6))).toEqual({
      type: 'view',
      width: 1024,
      height: 768,
    });
  });
});
