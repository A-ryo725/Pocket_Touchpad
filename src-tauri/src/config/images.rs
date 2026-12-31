//! The user's own images for buttons, kept as files named by random numbers.

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use rand::rngs::OsRng;
use rand::TryRngCore;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// As large as the settings window makes one, with room to spare.
pub const MAX_IMAGE_BYTES: usize = 512 * 1024;
const ID_DIGITS: usize = 32;

/// The number of an image, which is also the name of its file. Nothing else can
/// be one, so no name from outside reaches another file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId(u128);

impl ImageId {
    pub fn parse(text: &str) -> Option<Self> {
        let digits = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        if text.len() != ID_DIGITS || !text.bytes().all(digits) {
            return None;
        }
        u128::from_str_radix(text, 16).ok().map(Self)
    }

    /// Not to be guessed: a number is all it takes to fetch an image.
    fn random() -> Self {
        let mut bytes = [0u8; 16];
        OsRng
            .try_fill_bytes(&mut bytes)
            .expect("OS random number generator");
        Self(u128::from_le_bytes(bytes))
    }
}

impl fmt::Display for ImageId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

impl Serialize for ImageId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ImageId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("not the number of an image"))
    }
}

/// An `image` in the settings. A broken one is as none, so that it costs
/// nothing else.
pub(super) fn read_image<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ImageId>, D::Error> {
    let given = Value::deserialize(deserializer)?;
    Ok(given.as_str().and_then(ImageId::parse))
}

/// A `hideName` in the settings, likewise.
pub(super) fn read_hide_name<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(deserializer)? == Value::Bool(true))
}

/// What the content says it is, of the two kinds that are kept.
pub fn mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// The folder of the images. Every call but `new` blocks.
#[derive(Default)]
pub struct ImageStore {
    /// None where there is no folder for the settings either.
    dir: Option<PathBuf>,
    /// Added since the start, and so in no list made at the start.
    added: Mutex<HashSet<ImageId>>,
}

impl ImageStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: Some(dir.into()),
            added: Mutex::default(),
        }
    }

    fn dir(&self) -> io::Result<&Path> {
        self.dir
            .as_deref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "there is no folder for images"))
    }

    /// Keeps a PNG or a WebP under a new number. An image is never changed.
    pub fn add(&self, bytes: &[u8]) -> io::Result<ImageId> {
        if bytes.len() > MAX_IMAGE_BYTES || mime(bytes).is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a small PNG or WebP",
            ));
        }
        let dir = self.dir()?;
        fs::create_dir_all(dir)?;
        let id = ImageId::random();
        self.added
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
        // Renamed into place, so there is never half an image under a number.
        let temp = dir.join(format!("{id}.tmp"));
        let written = File::create(&temp)
            .and_then(|mut file| {
                file.write_all(bytes)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temp, dir.join(id.to_string())));
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written.map(|()| id)
    }

    pub fn read(&self, id: &ImageId) -> io::Result<Vec<u8>> {
        fs::read(self.dir()?.join(id.to_string()))
    }

    /// Removes the images `keep` does not ask for, and what a write that broke
    /// off has left. Files of other names are not ours. What cannot be removed
    /// now is tried again at the next start.
    pub fn clean(&self, keep: impl Fn(&ImageId) -> bool) {
        let Ok(entries) = self.dir().and_then(fs::read_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let (number, half) = match name.strip_suffix(".tmp") {
                Some(number) => (number, true),
                None => (name, false),
            };
            let Some(id) = ImageId::parse(number) else {
                continue;
            };
            // Held over the removal: `add` notes a number before it writes.
            let added = self.added.lock().unwrap_or_else(PoisonError::into_inner);
            if !added.contains(&id) && (half || !keep(&id)) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::testing::TempDir;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nimage";
    const WEBP: &[u8] = b"RIFF\x04\0\0\0WEBPimage";
    const HEX: &str = "0123456789abcdef0123456789abcdef";

    fn png(length: usize) -> Vec<u8> {
        let mut bytes = PNG.to_vec();
        bytes.resize(length, 0);
        bytes
    }

    #[test]
    fn an_id_is_32_lower_case_hex_digits_and_nothing_else() {
        for text in [HEX, "00000000000000000000000000000000"] {
            assert_eq!(ImageId::parse(text).unwrap().to_string(), text);
        }
        for bad in [
            "",
            "x",
            "../x",
            &HEX[1..],
            &format!("{HEX}0"),
            &HEX.to_uppercase(),
            // A sign is taken by the number parser.
            &format!("+{}", &HEX[1..]),
            &"é".repeat(16),
            "../../../../../../settings.json1",
        ] {
            assert_eq!(ImageId::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_id_is_a_string_to_serde() {
        let id = ImageId::parse(HEX).unwrap();
        assert_eq!(serde_json::to_value(id).unwrap(), serde_json::json!(HEX));
        let read = |text: &str| serde_json::from_str::<ImageId>(text);
        assert_eq!(read(&format!("\"{HEX}\"")).unwrap(), id);
        assert!(read("\"x\"").is_err());
        assert!(read("5").is_err());
    }

    #[test]
    fn a_png_or_a_webp_is_kept_under_a_new_number() {
        let dir = TempDir::new();
        // Not there yet.
        let store = ImageStore::new(dir.0.join("images"));
        let ids = [PNG, WEBP, PNG].map(|bytes| {
            let id = store.add(bytes).unwrap();
            assert_eq!(store.read(&id).unwrap(), bytes);
            id
        });
        assert_ne!(ids[0], ids[2]);
        let mut names: Vec<_> = ids.iter().map(ImageId::to_string).collect();
        names.sort();
        let mut files: Vec<_> = fs::read_dir(dir.0.join("images"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        assert_eq!(files, names);
    }

    #[test]
    fn what_is_no_small_png_or_webp_is_refused_and_leaves_no_file() {
        let dir = TempDir::new();
        let store = ImageStore::new(&dir.0);
        for bytes in [
            &b"GIF89a image"[..],
            b"",
            b"RIFF\x04\0\0\0WAVE",
            b"RIFF",
            &png(MAX_IMAGE_BYTES + 1),
        ] {
            let error = store.add(bytes).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
        assert!(dir.files().is_empty());
        assert_eq!(MAX_IMAGE_BYTES, 512 * 1024);
        store.add(&png(MAX_IMAGE_BYTES)).unwrap();
    }

    #[test]
    fn a_failed_write_leaves_no_half_file() {
        let dir = TempDir::new();
        // A file where the folder should be.
        fs::write(dir.0.join("images"), "x").unwrap();
        assert!(ImageStore::new(dir.0.join("images")).add(PNG).is_err());
        assert_eq!(dir.files(), ["images"]);
    }

    #[test]
    fn a_store_with_no_folder_keeps_nothing() {
        let store = ImageStore::default();
        assert!(store.add(PNG).is_err());
        assert!(store.read(&ImageId::parse(HEX).unwrap()).is_err());
        store.clean(|_| false);
    }

    #[test]
    fn cleaning_removes_only_the_images_not_to_be_kept() {
        let dir = TempDir::new();
        let [kept, unused] = [PNG, WEBP].map(|bytes| ImageStore::new(&dir.0).add(bytes).unwrap());
        let others = [
            "memo.txt".to_string(),
            "memo.tmp".to_string(),
            format!("{unused}.png"),
            HEX.to_uppercase(),
        ];
        for name in &others {
            fs::write(dir.0.join(name), "x").unwrap();
        }
        // The next start.
        ImageStore::new(&dir.0).clean(|id| *id == kept);
        let mut expected = others.to_vec();
        expected.push(kept.to_string());
        expected.sort();
        assert_eq!(dir.files(), expected);
    }

    #[test]
    fn cleaning_removes_what_a_broken_write_left() {
        let dir = TempDir::new();
        let kept = ImageStore::new(&dir.0).add(PNG).unwrap();
        for name in [format!("{kept}.tmp"), format!("{HEX}.tmp")] {
            fs::write(dir.0.join(name), "half").unwrap();
        }
        ImageStore::new(&dir.0).clean(|id| *id == kept);
        assert_eq!(dir.files(), [kept.to_string()]);
    }

    #[test]
    fn cleaning_leaves_the_file_of_an_add_in_progress() {
        let dir = TempDir::new();
        let store = ImageStore::new(&dir.0);
        let id = store.add(PNG).unwrap();
        // As it is while it is written.
        fs::write(dir.0.join(format!("{id}.tmp")), "half").unwrap();
        store.clean(|_| false);
        assert_eq!(dir.files(), [id.to_string(), format!("{id}.tmp")]);
    }

    /// Cleaning runs beside the window, which may be adding one.
    #[test]
    fn cleaning_leaves_what_this_run_has_added() {
        let dir = TempDir::new();
        let store = ImageStore::new(&dir.0);
        let id = store.add(PNG).unwrap();
        store.clean(|_| false);
        assert_eq!(dir.files(), [id.to_string()]);
    }

    #[test]
    fn cleaning_a_folder_that_is_not_there_does_nothing() {
        let dir = TempDir::new();
        ImageStore::new(dir.0.join("images")).clean(|_| false);
        assert!(dir.files().is_empty());
    }

    #[test]
    fn the_kind_is_told_by_the_content() {
        assert_eq!(mime(PNG), Some("image/png"));
        assert_eq!(mime(WEBP), Some("image/webp"));
        assert_eq!(mime(b"GIF89a"), None);
    }
}
