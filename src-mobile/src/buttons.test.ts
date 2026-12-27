import { beforeEach, describe, expect, it } from 'vitest';
import { ButtonArbiter } from './buttons';
import { Button, ButtonState } from './protocol';
import { TouchpadMachine } from './touchpad';

const Left = Button.Left;
const Right = Button.Right;
const Down = ButtonState.Down;
const Up = ButtonState.Up;
const Click = ButtonState.Click;

let sent: [Button, ButtonState][];
let connected: boolean;
let arbiter: ButtonArbiter;
let pad: TouchpadMachine;

beforeEach(() => {
  sent = [];
  connected = true;
  arbiter = new ButtonArbiter((button, state) => {
    if (connected) sent.push([button, state]);
    return connected;
  });
  pad = new TouchpadMachine({
    move: () => {},
    scroll: () => {},
    button: (button, state) => arbiter.set('pad', button, state),
  });
});

function tap(t: number) {
  pad.down(1, 100, 100, t);
  pad.up(1, t + 50);
}

describe('ButtonArbiter', () => {
  it.each([
    ['pad', 'zone'],
    ['zone', 'pad'],
  ] as const)('keeps the button down until both let go (%s first)', (first, second) => {
    arbiter.set(first, Left, Down);
    arbiter.set(second, Left, Down);
    expect(sent).toEqual([[Left, Down]]);
    arbiter.set(first, Left, Up);
    expect(sent).toEqual([[Left, Down]]);
    arbiter.set(second, Left, Up);
    expect(sent).toEqual([
      [Left, Down],
      [Left, Up],
    ]);
  });

  it('keeps a held left zone button through a pad tap', () => {
    arbiter.set('zone', Left, Down);
    tap(0);
    pad.tick(1000);
    expect(sent).toEqual([[Left, Down]]);
  });

  it('keeps a zone button pressed within the tap release delay', () => {
    tap(0);
    arbiter.set('zone', Left, Down);
    pad.tick(1000);
    expect(sent).toEqual([[Left, Down]]);
  });

  it('ignores a two finger tap while the right zone button is held', () => {
    arbiter.set('zone', Right, Down);
    pad.down(1, 100, 100, 0);
    pad.down(2, 160, 100, 0);
    pad.up(1, 50);
    pad.up(2, 50);
    expect(sent).toEqual([[Right, Down]]);
    arbiter.set('zone', Right, Up);
    arbiter.set('pad', Right, Click);
    expect(sent).toEqual([
      [Right, Down],
      [Right, Up],
      [Right, Click],
    ]);
  });

  it('reports whether a frame went out', () => {
    expect(arbiter.set('pad', Left, Down)).toBe(true);
    // Suppressed while another holds it: a tap or a click of the same button.
    expect(arbiter.set('zone', Left, Down)).toBe(false);
    expect(arbiter.set('pad', Left, Click)).toBe(false);
    expect(arbiter.set('pad', Left, Up)).toBe(false);
    expect(arbiter.set('zone', Left, Up)).toBe(true);
    expect(arbiter.set('zone', Left, Up)).toBe(false);
    expect(arbiter.set('pad', Right, Click)).toBe(true);
    connected = false;
    expect(arbiter.set('pad', Left, Down)).toBe(false);
  });

  it('keeps the two buttons apart', () => {
    arbiter.set('zone', Right, Down);
    arbiter.set('pad', Left, Down);
    arbiter.set('pad', Left, Up);
    expect(sent).toEqual([
      [Right, Down],
      [Left, Down],
      [Left, Up],
    ]);
  });

  it('forgets holders on disconnect', () => {
    arbiter.set('zone', Left, Down);
    arbiter.clear();
    sent = [];
    arbiter.set('zone', Left, Up);
    expect(sent).toEqual([]);
    arbiter.set('pad', Left, Down);
    expect(sent).toEqual([[Left, Down]]);
  });

  it('lets go of every held button once, and forgets who held it', () => {
    arbiter.set('pad', Left, Down);
    arbiter.set('zone', Left, Down);
    arbiter.set('zone', Right, Down);
    // Let go already, so nothing is said of it.
    arbiter.set('pad', Button.Middle, Down);
    arbiter.set('pad', Button.Middle, Up);
    sent = [];
    arbiter.releaseAll();
    expect(sent).toEqual([
      [Left, Up],
      [Right, Up],
    ]);
    sent = [];
    // The fingers lift later, and the next press is a new one.
    arbiter.set('pad', Left, Up);
    arbiter.set('zone', Left, Up);
    arbiter.set('zone', Right, Up);
    arbiter.releaseAll();
    expect(sent).toEqual([]);
    arbiter.set('pad', Left, Down);
    expect(sent).toEqual([[Left, Down]]);
  });

  it('does not remember a press that could not be sent', () => {
    connected = false;
    arbiter.set('zone', Left, Down);
    connected = true;
    arbiter.set('pad', Left, Down);
    arbiter.set('zone', Left, Up);
    arbiter.set('pad', Left, Up);
    expect(sent).toEqual([
      [Left, Down],
      [Left, Up],
    ]);
  });

  it('says whether a holder has any button down', () => {
    expect(arbiter.holds('zone')).toBe(false);
    arbiter.set('zone', Right, Down);
    expect(arbiter.holds('zone')).toBe(true);
    expect(arbiter.holds('pad')).toBe(false);
    arbiter.set('zone', Right, Up);
    expect(arbiter.holds('zone')).toBe(false);
  });

  it('passes a double tap through as two pairs', () => {
    tap(0);
    tap(100);
    pad.tick(1000);
    expect(sent).toEqual([
      [Left, Down],
      [Left, Up],
      [Left, Down],
      [Left, Up],
    ]);
  });
});
