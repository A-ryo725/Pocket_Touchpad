// Text input frames. Must match `src-tauri/src/protocol/text.rs`.
import { xchacha20poly1305 } from '@noble/ciphers/chacha.js';

/** The most text one frame carries, in UTF-8 bytes. */
export const MAX_TEXT_BYTES = 900;

const TEXT_FRAME = 0x09;

/** What became of a frame, as the PC numbers it. */
export const enum TextResult {
  Typed,
  Paused,
  Off,
  Failed,
}

export type TextInput = { kind: 'text'; text: string } | { kind: 'enter' | 'backspace' };

/** The first byte of the plaintext. */
const KINDS = { text: 0, enter: 1, backspace: 2 } as const;

/**
 * Encrypts `input`, whose text must fit `MAX_TEXT_BYTES`. `seq` matches the
 * result to the frame, and a nonce must never be used twice.
 */
export function sealText(key: Uint8Array, seq: number, nonce: Uint8Array, input: TextInput): ArrayBuffer {
  const header = Uint8Array.of(TEXT_FRAME, seq & 0xff, (seq >> 8) & 0xff);
  const text = input.kind === 'text' ? new TextEncoder().encode(input.text) : [];
  const plain = Uint8Array.of(KINDS[input.kind], ...text);
  // The header travels in the clear, but cannot be changed.
  const sealed = xchacha20poly1305(key, nonce, header).encrypt(plain);
  const frame = new Uint8Array(header.length + nonce.length + sealed.length);
  frame.set(header);
  frame.set(nonce, header.length);
  frame.set(sealed, header.length + nonce.length);
  return frame.buffer;
}

export function parseResult(data: ArrayBuffer): { seq: number; result: TextResult } | null {
  if (data.byteLength !== 4) return null;
  const view = new DataView(data);
  const result = view.getUint8(3);
  if (view.getUint8(0) !== TEXT_FRAME || result > TextResult.Failed) return null;
  return { seq: view.getUint16(1, true), result };
}

/** The key from the fragment of the address, which the browser never sends. */
export function parseKey(hash: string): Uint8Array | null {
  // 32 bytes are 43 characters of base64url.
  const encoded = /^#k=([A-Za-z0-9_-]{43})$/.exec(hash)?.[1];
  if (!encoded) return null;
  const binary = atob(encoded.replaceAll('-', '+').replaceAll('_', '/'));
  return Uint8Array.from(binary, (c) => c.charCodeAt(0));
}

/** As much of `text` as one frame carries, cut between characters. */
export function firstPart(text: string): string {
  let bytes = 0;
  let length = 0;
  // By code point, so a surrogate pair stays together.
  for (const character of text) {
    const point = character.codePointAt(0)!;
    bytes += point < 0x80 ? 1 : point < 0x800 ? 2 : point < 0x10000 ? 3 : 4;
    if (bytes > MAX_TEXT_BYTES) break;
    length += character.length;
  }
  return text.slice(0, length);
}
