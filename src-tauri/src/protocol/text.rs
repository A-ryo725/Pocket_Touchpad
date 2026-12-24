//! The `0x09` text input frame and its result. Must match `src-mobile/src/text.ts`.

use std::fmt;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

const TYPE: u8 = 0x09;
/// The most text one frame carries, in UTF-8 bytes.
pub const MAX_TEXT_BYTES: usize = 900;
/// The type and the number, which are sent in the clear but authenticated.
const HEADER: usize = 3;
const NONCE: usize = 24;
const TAG: usize = 16;

// The first byte of the plaintext.
const TEXT: u8 = 0;
const ENTER: u8 = 1;
const BACKSPACE: u8 = 2;

/// The secret the QR code hands to the phone. Its `Debug` output hides it.
#[derive(Clone)]
pub struct Key([u8; 32]);

impl Key {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(..)")
    }
}

/// What the phone asks to have typed. Its `Debug` output hides the text.
#[derive(Clone, PartialEq, Eq)]
pub enum Input {
    Text(String),
    Enter,
    Backspace,
}

impl fmt::Debug for Input {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Text(..)",
            Self::Enter => "Enter",
            Self::Backspace => "Backspace",
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    /// Matches the result to the frame.
    pub seq: u16,
    /// Never used twice with one key.
    pub nonce: [u8; NONCE],
    pub input: Input,
}

/// What became of a frame, as the result frame numbers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Typed,
    Paused,
    Off,
    Failed,
}

/// `None` for a frame that is not text input, was not sealed with `key` or is
/// badly formed. The caller refuses a nonce it has seen.
pub fn open(key: &Key, frame: &[u8]) -> Option<Frame> {
    let longest = HEADER + NONCE + 1 + MAX_TEXT_BYTES + TAG;
    if frame.first() != Some(&TYPE) || frame.len() > longest {
        return None;
    }
    let (header, rest) = frame.split_first_chunk::<HEADER>()?;
    let (&nonce, sealed) = rest.split_first_chunk::<NONCE>()?;
    let payload = Payload {
        msg: sealed,
        aad: header,
    };
    let plain = XChaCha20Poly1305::new(&key.0.into())
        .decrypt(&XNonce::from(nonce), payload)
        .ok()?;
    let input = match plain.split_first()? {
        (&TEXT, text) if !text.is_empty() => Input::Text(std::str::from_utf8(text).ok()?.into()),
        (&ENTER, []) => Input::Enter,
        (&BACKSPACE, []) => Input::Backspace,
        _ => return None,
    };
    Some(Frame {
        seq: u16::from_le_bytes([header[1], header[2]]),
        nonce,
        input,
    })
}

/// The frame the phone would send; the text must be within `MAX_TEXT_BYTES`.
pub fn seal(key: &Key, seq: u16, nonce: [u8; NONCE], input: &Input) -> Vec<u8> {
    let [low, high] = seq.to_le_bytes();
    let header = [TYPE, low, high];
    let plain = match input {
        Input::Text(text) => [&[TEXT], text.as_bytes()].concat(),
        Input::Enter => vec![ENTER],
        Input::Backspace => vec![BACKSPACE],
    };
    let sealed = encrypt(key, nonce, &header, &plain);
    [&header[..], &nonce, &sealed].concat()
}

/// The ciphertext followed by the tag.
fn encrypt(key: &Key, nonce: [u8; NONCE], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    XChaCha20Poly1305::new(&key.0.into())
        .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad })
        .expect("a text frame is far below the cipher's limit")
}

pub fn result_frame(seq: u16, outcome: Outcome) -> [u8; 4] {
    let [low, high] = seq.to_le_bytes();
    [TYPE, low, high, outcome as u8]
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// Shared with the tests of the phone.
    const VECTORS: &str = include_str!("../../../test-vectors/text-input.json");

    fn vectors() -> Value {
        serde_json::from_str(VECTORS).unwrap()
    }

    fn unhex(value: &Value) -> Vec<u8> {
        let text = value.as_str().unwrap();
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    fn key() -> Key {
        Key::new(unhex(&vectors()["key"]).try_into().unwrap())
    }

    fn frames() -> Vec<(String, Vec<u8>, Frame)> {
        let all = vectors()["frames"].as_array().unwrap().clone();
        all.iter()
            .map(|v| {
                let text = v["text"].as_str().unwrap().to_string();
                let input = match v["kind"].as_str().unwrap() {
                    "text" => Input::Text(text),
                    "enter" => Input::Enter,
                    "backspace" => Input::Backspace,
                    kind => panic!("{kind}"),
                };
                let frame = Frame {
                    seq: v["seq"].as_u64().unwrap().try_into().unwrap(),
                    nonce: unhex(&v["nonce"]).try_into().unwrap(),
                    input,
                };
                (v["name"].to_string(), unhex(&v["frame"]), frame)
            })
            .collect()
    }

    fn sample() -> (Vec<u8>, Frame) {
        let (_, bytes, frame) = frames().remove(0);
        (bytes, frame)
    }

    /// A frame around any plaintext, to reach what `seal` cannot make.
    fn sealed_raw(plain: &[u8]) -> Vec<u8> {
        let mut frame = vec![0x09, 1, 0];
        let nonce = [7; 24];
        frame.extend_from_slice(&nonce);
        frame.extend(encrypt(&key(), nonce, &[0x09, 1, 0], plain));
        frame
    }

    #[test]
    fn the_shared_vectors_are_sealed_and_opened_byte_for_byte() {
        let all = frames();
        assert_eq!(all.len(), 5);
        for (name, bytes, frame) in all {
            let sealed = seal(&key(), frame.seq, frame.nonce, &frame.input);
            assert_eq!(sealed, bytes, "{name}");
            assert_eq!(open(&key(), &bytes), Some(frame), "{name}");
        }
    }

    #[test]
    fn the_longest_text_fits_the_message_limit() {
        let (_, bytes, frame) = frames().remove(2);
        assert_eq!(frame.input, Input::Text("あ".repeat(300)));
        assert_eq!(bytes.len(), 944);
    }

    #[test]
    fn rejects_a_tampered_frame() {
        let (bytes, _) = sample();
        // The type, both halves of the number, the nonce, the text and the tag.
        for at in [0, 1, 2, 3, 26, 27, bytes.len() - 1] {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            assert_eq!(open(&key(), &changed), None, "byte {at}");
        }
    }

    #[test]
    fn rejects_another_key() {
        let (bytes, _) = sample();
        assert_eq!(open(&Key::new([0; 32]), &bytes), None);
    }

    #[test]
    fn rejects_short_and_empty_frames() {
        let (bytes, _) = sample();
        for len in [0, 1, 3, 27, 43, bytes.len() - 1] {
            assert_eq!(open(&key(), &bytes[..len]), None, "{len} bytes");
        }
    }

    #[test]
    fn rejects_what_authenticates_but_is_badly_formed() {
        assert!(open(&key(), &sealed_raw(&[0, b'a'])).is_some());
        let too_long = [vec![0], vec![b'a'; MAX_TEXT_BYTES + 1]].concat();
        for plain in [
            &[][..],
            &[0],
            &[0, 0xff],
            &[0, 0xe3, 0x81],
            &[1, b'a'],
            &[2, b'a'],
            &[3],
            &too_long,
        ] {
            assert_eq!(open(&key(), &sealed_raw(plain)), None, "{plain:?}");
        }
    }

    #[test]
    fn result_frames_match_the_vectors() {
        let outcomes = [
            Outcome::Typed,
            Outcome::Paused,
            Outcome::Off,
            Outcome::Failed,
        ];
        let expected = vectors()["results"].as_array().unwrap().clone();
        assert_eq!(expected.len(), outcomes.len());
        for (v, outcome) in expected.iter().zip(outcomes) {
            let seq = v["seq"].as_u64().unwrap().try_into().unwrap();
            assert_eq!(result_frame(seq, outcome).to_vec(), unhex(&v["frame"]));
        }
    }

    #[test]
    fn neither_the_key_nor_the_text_shows_in_debug_output() {
        let shown = format!(
            "{:?} {:?}",
            Key::new([0xab; 32]),
            Frame {
                seq: 3,
                nonce: [0; 24],
                input: Input::Text("secret".into()),
            }
        );
        assert!(!shown.contains("secret"), "{shown}");
        assert!(!shown.contains("171") && !shown.contains("ab, "), "{shown}");
    }
}
