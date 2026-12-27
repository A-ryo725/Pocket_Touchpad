//! `0x09`: what sets up the video of the screen. Text, as it is rare and not on
//! the input path. Must match `src-mobile/src/protocol.ts`.

use serde::Deserialize;
use serde_json::json;

/// The longest text taken from the tablet.
pub const MAX_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum FromTablet {
    /// To the offer with this id.
    Answer { id: u32, sdp: String },
    /// The video has broken off.
    Retry,
    /// How large its screen is, in CSS pixels.
    View { width: u32, height: u32 },
}

/// What a side of a tablet's screen can be.
const SIDES: std::ops::RangeInclusive<u32> = 1..=16384;

pub fn parse(text: &str) -> Option<FromTablet> {
    if text.len() > MAX_BYTES {
        return None;
    }
    match serde_json::from_str(text).ok()? {
        FromTablet::View { width, height }
            if !(SIDES.contains(&width) && SIDES.contains(&height)) =>
        {
            None
        }
        said => Some(said),
    }
}

pub fn offer(id: u32, sdp: &str) -> String {
    json!({ "type": "offer", "id": id, "sdp": sdp }).to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    #[test]
    fn reads_what_the_tablet_says() {
        let answer = FromTablet::Answer {
            id: 3,
            sdp: "v=0".into(),
        };
        let text = r#"{"type":"answer","id":3,"sdp":"v=0"}"#;
        assert_eq!(parse(text), Some(answer));
        assert_eq!(parse(r#"{"type":"retry"}"#), Some(FromTablet::Retry));
    }

    #[test]
    fn reads_the_size_of_the_tablet() {
        let view =
            |w: &str, h: &str| parse(&format!(r#"{{"type":"view","width":{w},"height":{h}}}"#));
        let of = |width, height| Some(FromTablet::View { width, height });
        assert_eq!(view("1024", "768"), of(1024, 768));
        assert_eq!(view("1", "16384"), of(1, 16384));
        for (w, h) in [
            ("0", "768"),
            ("1024", "16385"),
            ("-1", "768"),
            ("1.5", "768"),
        ] {
            assert_eq!(view(w, h), None, "{w} {h}");
        }
    }

    #[test]
    fn anything_else_is_nothing() {
        for text in [
            "",
            "{",
            r#"{"type":"offer","id":3,"sdp":"v=0"}"#,
            r#"{"type":"answer","id":-1,"sdp":"v=0"}"#,
            r#"{"type":"answer","id":3}"#,
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_text_that_is_too_long_is_not_read() {
        let of = |length: usize| {
            let around = r#"{"type":"answer","id":3,"sdp":""}"#.len();
            let sdp = "v".repeat(length - around);
            format!(r#"{{"type":"answer","id":3,"sdp":"{sdp}"}}"#)
        };
        assert_eq!(of(MAX_BYTES).len(), MAX_BYTES);
        assert!(parse(&of(MAX_BYTES)).is_some());
        assert_eq!(parse(&of(MAX_BYTES + 1)), None);
    }

    #[test]
    fn writes_an_offer() {
        let value: Value = serde_json::from_str(&offer(7, "v=0\r\n")).unwrap();
        assert_eq!(value, json!({"type": "offer", "id": 7, "sdp": "v=0\r\n"}));
    }
}
