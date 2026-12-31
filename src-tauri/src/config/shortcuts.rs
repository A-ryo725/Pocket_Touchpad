use serde::{Deserialize, Serialize};

use super::images::{read_hide_name, read_image, ImageId};
use crate::input::{Key, Modifier, TargetOs};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shortcut {
    pub id: u16,
    pub label: String,
    pub modifiers: Vec<Modifier>,
    pub key: Key,
    #[serde(
        default,
        deserialize_with = "read_image",
        skip_serializing_if = "Option::is_none"
    )]
    pub image: Option<ImageId>,
    /// The phone shows the image alone.
    #[serde(
        rename = "hideName",
        default,
        deserialize_with = "read_hide_name",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub hide_name: bool,
}

pub fn default_shortcuts(os: TargetOs) -> Vec<Shortcut> {
    use Key::*;
    use Modifier::{Alt, Ctrl, Meta, Primary};

    let mac = os == TargetOs::MacOs;
    let pick = |windows: (&'static [Modifier], Key), macos: (&'static [Modifier], Key)| {
        if mac {
            macos
        } else {
            windows
        }
    };
    let presets: [(&str, (&[Modifier], Key)); 11] = [
        ("コピー", (&[Primary], KeyC)),
        ("貼り付け", (&[Primary], KeyV)),
        ("元に戻す", (&[Primary], KeyZ)),
        ("戻る", pick((&[Alt], ArrowLeft), (&[Primary], BracketLeft))),
        (
            "進む",
            pick((&[Alt], ArrowRight), (&[Primary], BracketRight)),
        ),
        ("次のタブ", (&[Ctrl], Tab)),
        ("アプリ切替", pick((&[Alt], Tab), (&[Primary], Tab))),
        ("デスクトップ", pick((&[Meta], KeyD), (&[], F11))),
        ("音量＋", (&[], AudioVolumeUp)),
        ("音量−", (&[], AudioVolumeDown)),
        ("再生/停止", (&[], MediaPlayPause)),
    ];
    (1..)
        .zip(presets)
        .map(|(id, (label, (modifiers, key)))| Shortcut {
            id,
            label: label.to_string(),
            modifiers: modifiers.to_vec(),
            key,
            image: None,
            hide_name: false,
        })
        .collect()
}
