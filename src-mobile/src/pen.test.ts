import { beforeEach, describe, expect, it } from 'vitest';
import { createPen } from './pen';
import { PenPhase } from './protocol';

const Leave = PenPhase.Leave;
const Hover = PenPhase.Hover;
const Contact = PenPhase.Contact;
const frame = { left: 100, top: 50, width: 800, height: 450 };
const at = (clientX: number, clientY: number, pressure = 0.5, pointerId = 1) => ({
  pointerId,
  pointerType: 'pen',
  clientX,
  clientY,
  pressure,
});

let sent: number[][];
let pen: ReturnType<typeof createPen>;

beforeEach(() => {
  sent = [];
  pen = createPen(() => frame, (...sample) => sent.push(sample));
  pen.setMode('pen');
});

const phases = () => sent.map(([phase]) => phase);

describe('where the pen is', () => {
  it('maps the frame to the whole range', () => {
    pen.down(at(100, 50));
    pen.move(at(900, 500));
    pen.move(at(500, 275));
    expect(sent.map(([, x, y]) => [x, y])).toEqual([
      [0, 0],
      [65535, 65535],
      [32768, 32768],
    ]);
  });

  it('scales pressure, which is never 0 in contact and always 0 in the air', () => {
    pen.move(at(500, 275, 0.3));
    for (const pressure of [0.5, 1, 0]) pen.down(at(500, 275, pressure)), pen.up(at(500, 275, 0));
    expect(sent.map(([phase, , , pressure]) => [phase, pressure])).toEqual([
      [Hover, 0],
      [Contact, 512],
      [Hover, 0],
      [Contact, 1024],
      [Hover, 0],
      [Contact, 1],
      [Hover, 0],
    ]);
  });

  it('ignores a stroke that starts outside the frame', () => {
    pen.down(at(50, 275));
    pen.move(at(500, 275));
    pen.up(at(500, 275));
    pen.leave(at(500, 275));
    expect(sent).toEqual([]);
    pen.down(at(500, 275));
    expect(phases()).toEqual([Contact]);
  });

  it('holds a stroke at the edge until it comes back', () => {
    pen.down(at(500, 275));
    pen.move(at(950, 20));
    pen.move(at(900, 275));
    expect(sent.slice(1).map(([phase, x, y]) => [phase, x, y])).toEqual([
      [Contact, 65535, 0],
      [Contact, 65535, 32768],
    ]);
  });

  it('leaves once when it hovers out of the frame', () => {
    pen.move(at(500, 275));
    pen.move(at(950, 275));
    pen.move(at(960, 275));
    expect(phases()).toEqual([Hover, Leave]);
  });
});

describe('strokes', () => {
  it('ends in the air, and leaves with the pen', () => {
    pen.down(at(500, 275));
    pen.up(at(500, 275));
    pen.leave(at(500, 275));
    pen.leave(at(500, 275));
    expect(phases()).toEqual([Contact, Hover, Leave]);
  });

  it('leaves when it is cancelled', () => {
    pen.down(at(500, 275));
    pen.leave(at(500, 275));
    pen.move(at(500, 275));
    expect(phases()).toEqual([Contact, Leave, Hover]);
  });

  it('ignores a second pen', () => {
    pen.down(at(500, 275));
    pen.down(at(300, 275, 1, 2));
    pen.move(at(310, 275, 1, 2));
    pen.up(at(310, 275, 1, 2));
    pen.leave(at(310, 275, 1, 2));
    expect(phases()).toEqual([Contact]);
  });

  it('are forgotten when the mode changes, without a word to the PC', () => {
    pen.down(at(500, 275));
    pen.setMode('touchpad');
    pen.setMode('pen');
    expect(phases()).toEqual([Contact]);
    pen.move(at(510, 275));
    expect(phases()).toEqual([Contact, Hover]);
  });

  it('are forgotten between a pen tablet and a second monitor too', () => {
    pen.down(at(500, 275));
    pen.setMode('monitor');
    pen.move(at(510, 275));
    expect(phases()).toEqual([Contact, Hover]);
  });

  it('go on when the same mode is set again', () => {
    pen.down(at(500, 275));
    pen.setMode('pen');
    pen.move(at(510, 275));
    expect(phases()).toEqual([Contact, Contact]);
  });
});

describe('a lift that never arrived', () => {
  it('ends the stroke that was there at the check', () => {
    pen.down(at(500, 275));
    pen.snapshot()();
    expect(phases()).toEqual([Contact, Leave]);
  });

  it('spares a stroke begun since', () => {
    pen.down(at(500, 275));
    const release = pen.snapshot();
    pen.up(at(500, 275));
    pen.down(at(500, 275));
    release();
    expect(phases()).toEqual([Contact, Hover, Contact]);
  });
});

it('knows its own touch from that of a hand', () => {
  const touch = (clientX: number, clientY: number, touchType?: string) => ({ clientX, clientY, touchType });
  expect(pen.isTouch(touch(500, 275))).toBe(false);
  pen.down(at(500, 275));
  pen.move(at(550, 275));
  expect(pen.isTouch(touch(553, 275))).toBe(true);
  expect(pen.isTouch(touch(500, 275))).toBe(false);
  // Safari says which it is.
  expect(pen.isTouch(touch(550, 275, 'direct'))).toBe(false);
  expect(pen.isTouch(touch(500, 275, 'stylus'))).toBe(true);
  pen.up(at(550, 275));
  expect(pen.isTouch(touch(550, 275))).toBe(false);
});

const finger = { pointerType: 'touch' };
const mouse = { pointerType: 'mouse' };
const stylus = { pointerType: 'pen' };

it('blocks everything but a pen as a pen tablet', () => {
  expect([finger, mouse, stylus].map(pen.blocks)).toEqual([true, true, false]);
  expect([finger, mouse, stylus].map(pen.takes)).toEqual([false, false, true]);
});

it('takes a pen and blocks nothing as a second monitor', () => {
  pen.setMode('monitor');
  expect([finger, mouse, stylus].map(pen.blocks)).toEqual([false, false, false]);
  expect([finger, mouse, stylus].map(pen.takes)).toEqual([false, false, true]);
});

it('neither takes nor blocks anything as a touchpad', () => {
  pen.setMode('touchpad');
  expect([finger, mouse, stylus].map(pen.blocks)).toEqual([false, false, false]);
  expect([finger, mouse, stylus].map(pen.takes)).toEqual([false, false, false]);
});
