//! The bundled driver and what installing it comes to, as far as that needs no
//! OS: the files, the exit codes of the helper, the record of what it did.

use std::borrow::Cow;
use std::ffi::OsString;

use rust_embed::RustEmbed;
use serde::Serialize;

/// Virtual Display Driver 26.12.3, byte for byte but for the settings.
#[derive(RustEmbed)]
#[folder = "driver/"]
struct Embedded;

/// The id of the driver's device.
pub const HARDWARE_ID: &str = "Root\\MttVDD";

/// What is put into the folder, and nothing else is.
pub const FILES: [&str; 5] = [
    "MttVDD.inf",
    "MttVDD.dll",
    "MttVDD.cat",
    "vdd_settings.xml",
    "LICENSE",
];

/// The record, in the same folder, of what PocketPad installed.
pub const MARKER: &str = "installed-by-pocketpad.txt";

/// One of `FILES`, out of the exe.
pub fn file(name: &str) -> Option<Cow<'static, [u8]>> {
    Embedded::get(name).map(|file| file.data)
}

/// What there is of the driver on this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Driver {
    None,
    /// Installed by PocketPad.
    Ours,
    /// Installed some other way, so it is left as it is.
    Other,
    /// PocketPad's record is there but its device is not.
    Unfinished,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    Done,
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Declined,
    Existing,
    Folder,
    /// Windows' error number.
    Failed(u32),
    Screens,
}

impl Problem {
    /// Why, for the window to show.
    pub fn text(&self) -> String {
        match *self {
            Self::Declined => "確認で許可されなかったので、中止しました。".into(),
            Self::Existing => "同じドライバがすでに入っています。何も変えていません。".into(),
            Self::Folder => {
                "ドライバを置く場所に、前の残りかほかのファイル、設定があります。何も変えていません。"
                    .into()
            }
            Self::Screens => "ほかの画面の設定が変わり、元に戻せませんでした。\
                 Windowsの設定の「ディスプレイ」で確かめてください。"
                .into(),
            // Small numbers are what people search for, large ones are codes.
            Self::Failed(code @ ..0x1_0000) => {
                format!("うまくいきませんでした（Windowsのエラー {code}）。")
            }
            Self::Failed(code) => format!("うまくいきませんでした（Windowsのエラー 0x{code:08X}）。"),
        }
    }

    /// What an error of Windows stands for.
    pub fn from_windows(code: u32) -> Self {
        const ERROR_CANCELLED: u32 = 1223;
        const ERROR_AUTHENTICODE_TRUST_NOT_ESTABLISHED: u32 = 0xE000_0242;
        const ERROR_AUTHENTICODE_PUBLISHER_NOT_TRUSTED: u32 = 0xE000_0243;
        match code {
            ERROR_CANCELLED
            | ERROR_AUTHENTICODE_TRUST_NOT_ESTABLISHED
            | ERROR_AUTHENTICODE_PUBLISHER_NOT_TRUSTED => Self::Declined,
            _ => Self::Failed(code),
        }
    }
}

const RESTART: u32 = 10;
const EXISTING: u32 = 11;
const FOLDER: u32 = 12;
const SCREENS: u32 = 13;
const DECLINED: u32 = 14;
/// Marks an error of Windows whose number means something else here.
const AS_HRESULT: u32 = 0x8007_0000;

/// Whether an exit code says something of our own.
fn ours(code: u32) -> bool {
    matches!(code, 0 | RESTART..=DECLINED)
}

/// What the helper ends with.
pub fn exit_code(outcome: Result<Installed, Problem>) -> i32 {
    let code = match outcome {
        Ok(Installed::Done) => 0,
        Ok(Installed::Restart) => RESTART,
        Err(Problem::Existing) => EXISTING,
        Err(Problem::Folder) => FOLDER,
        Err(Problem::Screens) => SCREENS,
        Err(Problem::Declined) => DECLINED,
        Err(Problem::Failed(code)) if ours(code) => AS_HRESULT | code,
        Err(Problem::Failed(code)) => code,
    };
    // Windows reads the same bits back as an unsigned number.
    code as i32
}

/// What a helper that ended with `code` came to.
pub fn outcome(code: u32) -> Result<Installed, Problem> {
    Err(match code {
        0 => return Ok(Installed::Done),
        RESTART => return Ok(Installed::Restart),
        EXISTING => Problem::Existing,
        FOLDER => Problem::Folder,
        SCREENS => Problem::Screens,
        DECLINED => Problem::Declined,
        _ if code & 0xFFFF_0000 == AS_HRESULT && ours(code & 0xFFFF) => {
            Problem::Failed(code & 0xFFFF)
        }
        _ => Problem::Failed(code),
    })
}

/// What the helper is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Install,
    Remove,
}

impl Task {
    pub fn flag(self) -> &'static str {
        match self {
            Self::Install => "--install-display",
            Self::Remove => "--remove-display",
        }
    }
}

/// The task in the arguments of a launch, the first of which names the program.
pub fn task(args: impl Iterator<Item = OsString>) -> Option<Result<Task, Problem>> {
    const ERROR_INVALID_PARAMETER: u32 = 87;
    let args: Vec<OsString> = args.skip(1).collect();
    let asked = args.iter().find_map(|arg| {
        [Task::Install, Task::Remove]
            .into_iter()
            .find(|task| arg == task.flag())
    })?;
    // The helper takes nothing from whoever starts it, so anything more is
    // refused. Starting the app instead would leave it running as administrator.
    Some(if args.len() == 1 {
        Ok(asked)
    } else {
        Err(Problem::Failed(ERROR_INVALID_PARAMETER))
    })
}

/// Whether a list of hardware ids, each ended by a zero, holds `id`.
pub fn has_id(list: &[u16], id: &str) -> bool {
    list.split(|&unit| unit == 0)
        .any(|one| String::from_utf16_lossy(one).eq_ignore_ascii_case(id))
}

/// What installing leaves behind, so that removing takes that and no more.
#[derive(Debug, PartialEq, Eq)]
pub struct Marker {
    /// The instance id of the device that was made.
    pub device: Option<String>,
    /// Copies of the same INF that Windows held before, which are not ours.
    pub before: Vec<String>,
    /// Whether Windows already had a key for the driver among its user mode
    /// drivers.
    pub umdf_was_there: bool,
}

impl Marker {
    pub fn to_text(&self) -> String {
        let device = self.device.iter().map(|id| format!("device={id}\n"));
        let before = self.before.iter().map(|inf| format!("before={inf}\n"));
        let umdf = if self.umdf_was_there { "yes" } else { "no" };
        let umdf = std::iter::once(format!("umdf={umdf}\n"));
        device.chain(before).chain(umdf).collect()
    }

    pub fn from_text(text: &str) -> Self {
        let mut marker = Self {
            device: None,
            before: Vec::new(),
            // Nothing is deleted that is not known to have come with us.
            umdf_was_there: true,
        };
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            match name {
                "device" => marker.device = Some(value.into()),
                "before" => marker.before.push(value.into()),
                "umdf" => marker.umdf_was_there = value != "no",
                _ => {}
            }
        }
        marker
    }

    /// Whether this is the device that was made.
    pub fn made(&self, id: &str) -> bool {
        let made = self.device.as_ref();
        made.is_some_and(|made| made.eq_ignore_ascii_case(id))
    }
}

/// What there is, going by the record and the devices with the driver's id.
pub fn told_apart(x64: bool, marker: Option<&Marker>, devices: &[String]) -> Driver {
    let ours = |marker: &Marker| devices.iter().any(|id| marker.made(id));
    match marker {
        _ if !x64 => Driver::Unsupported,
        Some(marker) if ours(marker) => Driver::Ours,
        _ if !devices.is_empty() => Driver::Other,
        Some(_) => Driver::Unfinished,
        None => Driver::None,
    }
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::display::{Size, SIZES};

    fn embedded(name: &str) -> Cow<'static, [u8]> {
        file(name).unwrap_or_else(|| panic!("{name} is not embedded"))
    }

    fn sha256(data: Cow<'static, [u8]>) -> String {
        Sha256::digest(&data)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn the_driver_is_the_one_that_was_released() {
        for (name, hash) in [
            (
                "MttVDD.dll",
                "b0e39e6ea01171f1dca7b047d09100400f40883ce6a4fe1b37eb80ac095d7828",
            ),
            (
                "MttVDD.inf",
                "2cb2bbf71a3174bc37e5e12be245eb8b767b6b3aac0ab2b36da55ccc61f943b9",
            ),
            (
                "MttVDD.cat",
                "ee3501e3120210e16cf198b57cac55b23f4ad41a58f597199d99c47d6a5f5ac8",
            ),
            (
                "LICENSE",
                "c2285c867ddc9b88f43b4f8fa2c77a9eec66207166c1217b37353a2ccd62ac03",
            ),
        ] {
            assert_eq!(sha256(embedded(name)), hash, "{name}");
        }
    }

    #[test]
    fn every_file_to_put_in_place_is_embedded_and_nothing_else_is() {
        for name in FILES {
            assert!(file(name).is_some(), "{name}");
        }
        let extra: Vec<_> = Embedded::iter()
            .filter(|name| !FILES.contains(&name.as_ref()) && name != ".gitattributes")
            .collect();
        assert!(extra.is_empty(), "{extra:?}");
    }

    /// The text of the settings, with the comments taken out.
    fn settings() -> String {
        let text = String::from_utf8(embedded("vdd_settings.xml").into_owned()).unwrap();
        let mut rest = text.as_str();
        let mut bare = String::new();
        while let Some((before, comment)) = rest.split_once("<!--") {
            bare.push_str(before);
            rest = comment.split_once("-->").expect("a comment that ends").1;
        }
        bare + rest
    }

    /// What is between `<tag>` and `</tag>`, each time.
    fn all<'a>(text: &'a str, tag: &str) -> Vec<&'a str> {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        text.split(&open)
            .skip(1)
            .map(|rest| rest.split_once(&close).expect("a closed tag").0.trim())
            .collect()
    }

    #[test]
    fn the_settings_offer_exactly_our_sizes() {
        let settings = settings();
        assert_eq!(all(&settings, "count"), ["1"]);
        let number = |text: &str, tag| all(text, tag)[0].parse::<u32>().unwrap();
        let offered: Vec<(Size, u32)> = all(&settings, "resolution")
            .iter()
            .map(|one| {
                let size = Size {
                    width: number(one, "width"),
                    height: number(one, "height"),
                };
                (size, number(one, "refresh_rate"))
            })
            .collect();
        assert_eq!(offered, SIZES.map(|size| (size, 60)));
    }

    #[test]
    fn every_problem_survives_the_exit_code() {
        use Problem::*;
        let outcomes = [
            Ok(Installed::Done),
            Ok(Installed::Restart),
            Err(Declined),
            Err(Existing),
            Err(Folder),
            Err(Screens),
            Err(Failed(1)),
            Err(Failed(5)),
            // Windows' own numbers that the helper uses for something else.
            Err(Failed(0)),
            Err(Failed(10)),
            Err(Failed(11)),
            Err(Failed(12)),
            Err(Failed(13)),
            Err(Failed(14)),
            Err(Failed(0xE000_0240)),
            Err(Failed(0x8007_0005)),
        ];
        for one in outcomes {
            assert_eq!(outcome(exit_code(one) as u32), one, "{one:?}");
        }
        assert_eq!(exit_code(Ok(Installed::Done)), 0);
        assert_eq!(exit_code(Ok(Installed::Restart)), 10);
        assert_eq!(exit_code(Err(Existing)), 11);
        assert_eq!(exit_code(Err(Folder)), 12);
        assert_eq!(exit_code(Err(Screens)), 13);
        assert_eq!(exit_code(Err(Declined)), 14);
        // A crash, or anything else the helper does not end with itself.
        for unknown in [1, 15, 101, 0xC000_0005] {
            assert_eq!(outcome(unknown), Err(Failed(unknown)));
        }
    }

    #[test]
    fn saying_no_to_windows_is_told_apart_from_a_failure() {
        // The administrator's prompt, and the publisher's.
        for code in [1223, 0xE000_0242, 0xE000_0243] {
            assert_eq!(Problem::from_windows(code), Problem::Declined);
        }
        for code in [5, 0xE000_0240, 0xE000_0241] {
            assert_eq!(Problem::from_windows(code), Problem::Failed(code));
        }
    }

    #[test]
    fn every_problem_has_something_to_say() {
        use Problem::*;
        for problem in [Declined, Existing, Folder, Screens, Failed(5)] {
            assert!(problem.text().ends_with('。'), "{problem:?}");
        }
        assert!(Failed(5).text().contains('5'));
        assert!(Failed(0xE000_0240).text().contains("0xE0000240"));
    }

    #[test]
    fn the_helper_is_asked_with_one_flag_and_nothing_else() {
        let asked = |args: &[&str]| task(args.iter().map(OsString::from));
        assert_eq!(asked(&["p.exe"]), None);
        assert_eq!(asked(&["p.exe", "--autostart"]), None);
        // The program's own name is not an argument.
        assert_eq!(asked(&["--install-display"]), None);
        assert_eq!(
            asked(&["p.exe", "--install-display"]),
            Some(Ok(Task::Install))
        );
        assert_eq!(
            asked(&["p.exe", "--remove-display"]),
            Some(Ok(Task::Remove))
        );
        // Never the app itself instead, which would then run as administrator.
        for more in [
            ["p.exe", "--install-display", "C:\\x"],
            ["p.exe", "C:\\x", "--remove-display"],
        ] {
            assert!(matches!(asked(&more), Some(Err(Problem::Failed(_)))));
        }
        for task_ in [Task::Install, Task::Remove] {
            assert_eq!(asked(&["p.exe", task_.flag()]), Some(Ok(task_)));
        }
    }

    #[test]
    fn a_hardware_id_is_found_whatever_its_case() {
        let list: Vec<u16> = "ROOT\\MTTVDD\0Other\0\0".encode_utf16().collect();
        assert!(has_id(&list, HARDWARE_ID));
        assert!(!has_id(&list, "MttVDD"));
        assert!(!has_id(&[0, 0], HARDWARE_ID));
    }

    fn marker(device: Option<&str>) -> Marker {
        Marker {
            device: device.map(Into::into),
            before: vec!["oem3.inf".into(), "oem7.inf".into()],
            umdf_was_there: false,
        }
    }

    #[test]
    fn the_marker_reads_back() {
        for marker in [
            marker(Some("ROOT\\DISPLAY\\0000")),
            marker(None),
            Marker {
                device: None,
                before: Vec::new(),
                umdf_was_there: true,
            },
        ] {
            assert_eq!(Marker::from_text(&marker.to_text()), marker);
        }
        // Cut short while it was written: the key is not known to be ours.
        assert!(Marker::from_text("").umdf_was_there);
        assert!(marker(Some("ROOT\\DISPLAY\\0000")).made("Root\\Display\\0000"));
        assert!(!marker(Some("ROOT\\DISPLAY\\0000")).made("ROOT\\DISPLAY\\0001"));
        assert!(!marker(None).made(""));
    }

    #[test]
    fn what_is_there_is_told_apart() {
        let ours = marker(Some("ROOT\\DISPLAY\\0000"));
        let made = ["ROOT\\DISPLAY\\0000".to_string()];
        let another = ["ROOT\\DISPLAY\\0001".to_string()];
        assert_eq!(told_apart(true, None, &[]), Driver::None);
        assert_eq!(told_apart(true, Some(&ours), &made), Driver::Ours);
        assert_eq!(told_apart(true, Some(&ours), &[]), Driver::Unfinished);
        assert_eq!(told_apart(true, None, &another), Driver::Other);
        // Ours is gone and someone else's is there, which is left alone.
        assert_eq!(told_apart(true, Some(&ours), &another), Driver::Other);
        assert_eq!(told_apart(false, Some(&ours), &made), Driver::Unsupported);
        assert_eq!(
            serde_json::to_string(&[
                Driver::None,
                Driver::Ours,
                Driver::Other,
                Driver::Unfinished,
                Driver::Unsupported
            ])
            .unwrap(),
            r#"["none","ours","other","unfinished","unsupported"]"#
        );
    }
}
