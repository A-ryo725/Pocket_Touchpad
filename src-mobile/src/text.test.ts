import { xchacha20poly1305 } from '@noble/ciphers/chacha.js';
import { describe, expect, it } from 'vitest';
// Shared with the tests of the PC.
import vectors from '../../test-vectors/text-input.json';
import { MAX_TEXT_BYTES, TextResult, firstPart, parseKey, parseResult, sealText, type TextInput } from './text';

const unhex = (hex: string) => Uint8Array.from(hex.match(/../g)!, (b) => parseInt(b, 16));
const hex = (data: ArrayBuffer) =>
  Array.from(new Uint8Array(data), (b) => b.toString(16).padStart(2, '0')).join('');
const bytes = (text: string) => new TextEncoder().encode(text).length;

const key = unhex(vectors.key);

describe('the text frame', () => {
  it('is byte for byte the shared vectors', () => {
    expect(vectors.frames.length).toBe(5);
    for (const v of vectors.frames) {
      const sealed = sealText(key, v.seq, unhex(v.nonce), v as TextInput);
      expect(hex(sealed), v.name).toBe(v.frame);
    }
  });

  it('opens again with the key, the number being authenticated', () => {
    const nonce = new Uint8Array(24).fill(5);
    const sealed = new Uint8Array(sealText(key, 0x0203, nonce, { kind: 'text', text: 'ok' }));
    expect([...sealed.slice(0, 3)]).toEqual([0x09, 0x03, 0x02]);
    const open = (aad: Uint8Array) => xchacha20poly1305(key, nonce, aad).decrypt(sealed.slice(27));
    expect([...open(sealed.slice(0, 3))]).toEqual([0, 111, 107]);
    expect(() => open(Uint8Array.of(0x09, 0x04, 0x02))).toThrow();
  });

  it('holds the longest text within the message limit', () => {
    const longest = vectors.frames[2]!;
    expect(bytes(longest.text)).toBe(MAX_TEXT_BYTES);
    expect(longest.frame.length / 2).toBeLessThanOrEqual(1024);
  });
});

describe('the result frame', () => {
  it('reads the shared vectors', () => {
    const names = { typed: TextResult.Typed, paused: TextResult.Paused, off: TextResult.Off, failed: TextResult.Failed };
    expect(vectors.results.length).toBe(4);
    for (const v of vectors.results) {
      expect(parseResult(unhex(v.frame).buffer)).toEqual({
        seq: v.seq,
        result: names[v.result as keyof typeof names],
      });
    }
  });

  it('ignores anything else', () => {
    for (const frame of [[], [9, 1, 0], [9, 1, 0, 4], [9, 1, 0, 0, 0], [5, 1, 0, 0]]) {
      expect(parseResult(Uint8Array.from(frame).buffer), String(frame)).toBeNull();
    }
  });
});

describe('the key in the address', () => {
  it('is read from the fragment', () => {
    expect(parseKey(`#k=${vectors.keyInUrl}`)).toEqual(key);
  });

  it('is nothing if missing or not 32 bytes of base64url', () => {
    for (const hash of [
      '',
      '#',
      '#k=',
      `#t=${vectors.keyInUrl}`,
      `#k=${vectors.keyInUrl.slice(1)}`,
      `#k=${vectors.keyInUrl}AA`,
      `#k=${vectors.keyInUrl.slice(1)}!`,
      `#k=${vectors.keyInUrl.slice(1)}+`,
    ]) {
      expect(parseKey(hash), hash).toBeNull();
    }
  });
});

describe('a long text', () => {
  it('goes whole when it fits', () => {
    for (const text of ['', 'a', 'a'.repeat(900), 'あ'.repeat(300), '😀'.repeat(225)]) {
      expect(firstPart(text)).toBe(text);
    }
  });

  it('is cut between characters, never inside one', () => {
    for (const [unit, size] of [
      ['a', 1],
      ['é', 2],
      ['あ', 3],
      ['😀', 4],
    ] as const) {
      // One byte of head room short, so that the last character does not fit.
      const text = 'x' + unit.repeat(1000);
      const part = firstPart(text);
      expect(part).toBe('x' + unit.repeat(Math.floor(899 / size)));
      expect(bytes(part)).toBeLessThanOrEqual(900);
    }
  });

  it('comes back together from its parts', () => {
    let rest = '日本語と😀と abc 👨‍👩‍👧‍👦 '.repeat(100);
    const whole = rest;
    const parts: string[] = [];
    while (rest) {
      const part = firstPart(rest);
      expect(part.length).toBeGreaterThan(0);
      expect(bytes(part)).toBeLessThanOrEqual(900);
      expect(part).not.toContain('\ufffd');
      // A lone half of a surrogate pair would not survive UTF-8.
      expect(new TextDecoder().decode(new TextEncoder().encode(part))).toBe(part);
      parts.push(part);
      rest = rest.slice(part.length);
    }
    expect(parts.join('')).toBe(whole);
    expect(parts.length).toBeGreaterThan(2);
  });
});
