//! The bundled driver and what installing it comes to, as far as that needs no
//! OS: the files, the exit codes of the helper, the record of what it did.

use std::borrow::Cow;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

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

/// The licences to show, each with the name of what it covers. The second is of
/// the sample of Microsoft that the driver was made from: it is only shown, and
/// not one of `FILES`.
pub const LICENSES: [(&str, &str); 2] = [
    ("Virtual Display Driver 26.12.3", "LICENSE"),
    ("Windows-driver-samples（Microsoft）", "LICENSE-Microsoft"),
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
    /// An install failed and not all of it could be taken back.
    Leftover,
    /// Another helper is at work.
    Busy,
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
            Self::Screens => "ほかの画面の設定が変わり、元に戻しきれませんでした。\
                 Windowsの設定の「ディスプレイ」で確かめてください。"
                .into(),
            Self::Leftover => "ドライバを入れませんでしたが、途中の分が残っています。\
                 PCを再起動してから、もう一度片付けてください。"
                .into(),
            Self::Busy => "ほかの導入か削除が終わっていません。\
                 Windowsの確認画面が残っていないか見てください。"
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
const LEFTOVER: u32 = 15;
const BUSY: u32 = 16;
/// Marks an error of Windows whose number means something else here.
const AS_HRESULT: u32 = 0x8007_0000;

/// Whether an exit code says something of our own.
fn ours(code: u32) -> bool {
    matches!(code, 0 | RESTART..=BUSY)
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
        Err(Problem::Leftover) => LEFTOVER,
        Err(Problem::Busy) => BUSY,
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
        LEFTOVER => Problem::Leftover,
        BUSY => Problem::Busy,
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

/// The record while it is being written.
pub const MARKER_TMP: &str = "installed-by-pocketpad.tmp";

/// What installing leaves behind, so that removing takes that and no more.
#[derive(Debug, PartialEq, Eq)]
pub struct Marker {
    /// The instance id of the device that was made.
    pub device: Option<String>,
    /// Copies of the same INF that Windows held before, which are not ours.
    /// Not known if the record is not whole, and then no copy is deleted.
    pub before: Option<Vec<String>>,
    /// Whether Windows already had a key for the driver among its user mode
    /// drivers.
    pub umdf_was_there: bool,
}

impl Marker {
    pub fn to_text(&self) -> String {
        let device = self.device.iter().map(|id| format!("device={id}\n"));
        let before = self.before.iter().flatten();
        let before = before.map(|inf| format!("before={inf}\n"));
        let umdf = if self.umdf_was_there { "yes" } else { "no" };
        let umdf = std::iter::once(format!("umdf={umdf}\n"));
        // The last line says that nothing is missing above it.
        let end = self.before.iter().map(|_| "end\n".to_string());
        device.chain(before).chain(umdf).chain(end).collect()
    }

    pub fn from_text(text: &str) -> Self {
        let whole = text.lines().next_back() == Some("end");
        let mut device = None;
        let mut before = Vec::new();
        let mut umdf = None;
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            match name {
                "device" => device = Some(value.into()),
                "before" => before.push(value.into()),
                "umdf" => umdf = Some(value != "no"),
                _ => {}
            }
        }
        Self {
            device,
            before: whole.then_some(before),
            // Nothing is deleted that is not known to have come with us.
            umdf_was_there: umdf.filter(|_| whole).unwrap_or(true),
        }
    }

    /// Whether the id is the one of the device that was made.
    fn made(&self, id: &str) -> bool {
        let made = self.device.as_ref();
        made.is_some_and(|made| made.eq_ignore_ascii_case(id))
    }

    /// Whether a device is the one PocketPad made.
    pub fn owns(&self, device: &Seen) -> bool {
        // Both: the id alone passes to whatever device comes after ours.
        device.marked && self.made(&device.id)
    }
}

/// A device with the driver's hardware id, as far as telling it apart goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// The instance id, which Windows gives out again once a device is gone.
    pub id: String,
    /// Whether it carries PocketPad's mark.
    pub marked: bool,
    /// Whether it got a driver.
    pub bound: bool,
}

/// What there is, going by the record and the devices with the driver's id.
/// Either may have failed to be read.
pub fn told_apart(
    x64: bool,
    marker: Result<Option<&Marker>, ()>,
    devices: Result<&[Seen], ()>,
) -> Driver {
    if !x64 {
        return Driver::Unsupported;
    }
    // Not known is neither absent nor someone else's. Unfinished only offers to
    // clean up, and the helper looks again before it touches anything.
    let (Ok(marker), Ok(devices)) = (marker, devices) else {
        return Driver::Unfinished;
    };
    let made: Vec<&Seen> = devices
        .iter()
        .filter(|device| marker.is_some_and(|marker| marker.owns(device)))
        .collect();
    if made.iter().any(|device| device.bound) {
        Driver::Ours
    } else if !made.is_empty() {
        Driver::Unfinished
    } else if !devices.is_empty() {
        Driver::Other
    } else if marker.is_some() {
        Driver::Unfinished
    } else {
        Driver::None
    }
}

/// Whether every device of the driver is one PocketPad made and it works, so
/// that any virtual screen on the desktop is ours to take off.
pub fn every_one_ours(marker: Option<&Marker>, devices: &[Seen]) -> bool {
    let owned = |device: &Seen| marker.is_some_and(|marker| marker.owns(device));
    devices.iter().all(owned) && devices.iter().any(|device| device.bound)
}

/// Whether a device keeps an install from going ahead.
pub fn stands_in_the_way(marker: Option<&Marker>, devices: &[Seen]) -> bool {
    devices.iter().any(|device| {
        let ours = marker.is_some_and(|marker| marker.owns(device));
        !ours || device.bound
    })
}

/// What taking the driver out came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removal {
    /// Why something is still there.
    pub failed: Option<Problem>,
    pub restart: bool,
    /// The other screens are not as they were.
    pub screens_left: bool,
}

impl Removal {
    /// What a removal that was asked for ends with.
    pub fn outcome(self) -> Result<Installed, Problem> {
        match self {
            Self {
                failed: Some(_),
                restart: true,
                ..
            } => Ok(Installed::Restart),
            Self {
                failed: Some(problem),
                ..
            } => Err(problem),
            Self {
                screens_left: true, ..
            } => Err(Problem::Screens),
            Self { restart: true, .. } => Ok(Installed::Restart),
            _ => Ok(Installed::Done),
        }
    }
}

/// What an install ends with that failed for `why` and was then taken back.
pub fn after_rollback(why: Problem, rollback: Result<Removal, Problem>) -> Problem {
    match rollback {
        Ok(Removal {
            failed: None,
            restart: false,
            screens_left,
        }) => {
            if screens_left {
                Problem::Screens
            } else {
                why
            }
        }
        _ => Problem::Leftover,
    }
}

/// The record in `folder`, if there is one.
pub fn read_record(folder: &Path) -> io::Result<Option<Marker>> {
    match fs::read_to_string(folder.join(MARKER)) {
        Ok(text) => Ok(Some(Marker::from_text(&text))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Puts the record into `folder`, whole or not at all.
pub fn write_record(folder: &Path, marker: &Marker) -> io::Result<()> {
    let temporary = folder.join(MARKER_TMP);
    let mut file = fs::File::create(&temporary)?;
    file.write_all(marker.to_text().as_bytes())?;
    // On the disk before it takes the old record's place, so that after a crash
    // there is the one or the other.
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, folder.join(MARKER))
}

/// Runs `first`, which is to make `folder` and write the first thing there. If
/// it fails, what it made is taken away again.
pub fn in_new_folder<E>(folder: &Path, first: impl FnOnce() -> Result<(), E>) -> Result<(), E> {
    let missing: Vec<&Path> = [Some(folder), folder.parent()]
        .into_iter()
        .flatten()
        .filter(|path| !path.exists())
        .collect();
    first().inspect_err(|_| {
        for name in [MARKER_TMP, MARKER] {
            let _ = fs::remove_file(folder.join(name));
        }
        for made in &missing {
            let _ = fs::remove_dir(made);
        }
    })
}

/// The names of the `oem*.inf` files in `folder` that are byte for byte `inf`,
/// and the first failure to read one, as that one may be a copy too.
pub fn copies_of(inf: &[u8], folder: &Path) -> io::Result<(Vec<String>, Option<io::Error>)> {
    let mut copies = Vec::new();
    let mut unread = None;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if !(lower.starts_with("oem") && lower.ends_with(".inf")) {
            continue;
        }
        match fs::read(entry.path()) {
            Ok(bytes) if bytes == inf => copies.push(name),
            Ok(_) => {}
            Err(error) => {
                unread.get_or_insert(error);
            }
        }
    }
    Ok((copies, unread))
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::display::{Size, SIZES};
    use crate::testing::TempDir;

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
    fn virtual_screens_are_ours_only_while_no_other_device_is_there() {
        let marker = Marker {
            device: Some("A".into()),
            before: None,
            umdf_was_there: false,
        };
        let seen = |id: &str, marked, bound| Seen {
            id: id.into(),
            marked,
            bound,
        };
        let ours = seen("A", true, true);
        let theirs = seen("B", false, true);
        for (marker, devices, all) in [
            (Some(&marker), vec![ours.clone()], true),
            (Some(&marker), vec![ours.clone(), theirs.clone()], false),
            (Some(&marker), vec![theirs], false),
            // Without a driver it has no screen.
            (Some(&marker), vec![seen("A", true, false)], false),
            (Some(&marker), vec![], false),
            (None, vec![ours], false),
        ] {
            assert_eq!(every_one_ours(marker, &devices), all, "{devices:?}");
        }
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
            // As microsoft/Windows-driver-samples has it.
            (
                "LICENSE-Microsoft",
                "07639618c7b94ab9953cc61715f6325877e1854dca611ed9b1bd54497cf5e93a",
            ),
        ] {
            assert_eq!(sha256(embedded(name)), hash, "{name}");
        }
    }

    #[test]
    fn every_file_to_put_in_place_or_show_is_embedded_and_nothing_else_is() {
        let shown = LICENSES.map(|(_, name)| name);
        for name in FILES.into_iter().chain(shown) {
            assert!(file(name).is_some(), "{name}");
        }
        let extra: Vec<_> = Embedded::iter()
            .filter(|name| {
                let name = name.as_ref();
                !FILES.contains(&name) && !shown.contains(&name) && name != ".gitattributes"
            })
            .collect();
        assert!(extra.is_empty(), "{extra:?}");
        // Only shown: what is installed stays as it was.
        assert!(!FILES.contains(&"LICENSE-Microsoft"));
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
            Err(Leftover),
            Err(Busy),
            Err(Failed(1)),
            Err(Failed(5)),
            // Windows' own numbers that the helper uses for something else.
            Err(Failed(0)),
            Err(Failed(10)),
            Err(Failed(11)),
            Err(Failed(12)),
            Err(Failed(13)),
            Err(Failed(14)),
            Err(Failed(15)),
            Err(Failed(16)),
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
        assert_eq!(exit_code(Err(Leftover)), 15);
        assert_eq!(exit_code(Err(Busy)), 16);
        // A crash, or anything else the helper does not end with itself.
        for unknown in [1, 17, 101, 0xC000_0005] {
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
        for problem in [
            Declined,
            Existing,
            Folder,
            Screens,
            Leftover,
            Busy,
            Failed(5),
        ] {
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

    const OURS: &str = "ROOT\\DISPLAY\\0000";
    const ANOTHER: &str = "ROOT\\DISPLAY\\0001";

    fn marker(device: Option<&str>) -> Marker {
        Marker {
            device: device.map(Into::into),
            before: Some(vec!["oem3.inf".into(), "oem7.inf".into()]),
            umdf_was_there: false,
        }
    }

    #[test]
    fn the_marker_reads_back() {
        for marker in [
            marker(Some(OURS)),
            marker(None),
            Marker {
                device: None,
                before: Some(Vec::new()),
                umdf_was_there: true,
            },
        ] {
            assert_eq!(Marker::from_text(&marker.to_text()), marker);
        }
    }

    #[test]
    fn a_record_that_was_cut_short_deletes_nothing_it_is_not_sure_of() {
        let text = marker(Some(OURS)).to_text();
        assert!(text.ends_with("\nend\n"));
        // Cut anywhere before its last line is whole.
        for cut in 0..text.len() - 1 {
            let read = Marker::from_text(&text[..cut]);
            assert_eq!(read.before, None, "cut at {cut}");
            assert!(read.umdf_was_there, "cut at {cut}");
        }
    }

    fn seen(id: &str, marked: bool, bound: bool) -> Seen {
        Seen {
            id: id.into(),
            marked,
            bound,
        }
    }

    #[test]
    fn a_device_is_ours_only_with_both_the_id_and_the_mark() {
        let marker = marker(Some(OURS));
        assert!(marker.owns(&seen(OURS, true, true)));
        assert!(marker.owns(&seen(&OURS.to_lowercase(), true, false)));
        // Windows gives the id of a device that is gone to the next one.
        assert!(!marker.owns(&seen(OURS, false, true)));
        assert!(!marker.owns(&seen(ANOTHER, true, true)));
        assert!(!self::marker(None).owns(&seen("", true, true)));
    }

    #[test]
    fn what_is_there_is_told_apart() {
        let ours = marker(Some(OURS));
        let tell =
            |marker: Option<&Marker>, devices: &[Seen]| told_apart(true, Ok(marker), Ok(devices));
        let made = seen(OURS, true, true);
        let another = seen(ANOTHER, false, true);
        assert_eq!(tell(None, &[]), Driver::None);
        assert_eq!(tell(Some(&ours), std::slice::from_ref(&made)), Driver::Ours);
        assert_eq!(
            tell(Some(&ours), &[another.clone(), made.clone()]),
            Driver::Ours
        );
        assert_eq!(tell(Some(&ours), &[]), Driver::Unfinished);
        assert_eq!(tell(None, std::slice::from_ref(&another)), Driver::Other);
        // Ours is gone and someone else's is there, which is left alone, even
        // under the id that ours had.
        assert_eq!(
            tell(Some(&ours), std::slice::from_ref(&another)),
            Driver::Other
        );
        let reused = seen(OURS, false, true);
        assert_eq!(tell(Some(&ours), &[reused]), Driver::Other);
        // Made, but it never got its driver.
        let unbound = seen(OURS, true, false);
        assert_eq!(tell(Some(&ours), &[unbound]), Driver::Unfinished);
        assert_eq!(
            told_apart(false, Ok(Some(&ours)), Ok(&[made])),
            Driver::Unsupported
        );
    }

    #[test]
    fn what_cannot_be_read_offers_to_clean_up() {
        let ours = marker(Some(OURS));
        let another = [seen(ANOTHER, false, true)];
        for told in [
            told_apart(true, Err(()), Ok(&[])),
            told_apart(true, Err(()), Ok(&another)),
            told_apart(true, Ok(None), Err(())),
            told_apart(true, Ok(Some(&ours)), Err(())),
            told_apart(true, Err(()), Err(())),
        ] {
            assert_eq!(told, Driver::Unfinished);
        }
        assert_eq!(told_apart(false, Err(()), Err(())), Driver::Unsupported);
    }

    #[test]
    fn only_a_device_of_ours_without_a_driver_lets_an_install_go_on() {
        let ours = marker(Some(OURS));
        let unbound = seen(OURS, true, false);
        let in_the_way = |marker, devices: &[Seen]| stands_in_the_way(marker, devices);
        assert!(!in_the_way(Some(&ours), &[]));
        // It goes on to find the record there, which is what stops it.
        assert!(!in_the_way(Some(&ours), std::slice::from_ref(&unbound)));
        assert!(in_the_way(Some(&ours), &[seen(OURS, true, true)]));
        assert!(in_the_way(Some(&ours), &[seen(OURS, false, false)]));
        assert!(in_the_way(None, std::slice::from_ref(&unbound)));
        let both = [unbound, seen(ANOTHER, false, false)];
        assert!(in_the_way(Some(&ours), &both));
    }

    fn removal(failed: Option<Problem>, restart: bool, screens_left: bool) -> Removal {
        Removal {
            failed,
            restart,
            screens_left,
        }
    }

    #[test]
    fn a_removal_ends_with_what_matters_most() {
        let failed = Some(Problem::Failed(5));
        let cases = [
            (removal(None, false, false), Ok(Installed::Done)),
            (removal(None, true, false), Ok(Installed::Restart)),
            (removal(failed, true, false), Ok(Installed::Restart)),
            (removal(failed, false, false), Err(Problem::Failed(5))),
            (removal(failed, false, true), Err(Problem::Failed(5))),
            (removal(None, false, true), Err(Problem::Screens)),
            // Only one code: the screens are what the user has to look at.
            (removal(None, true, true), Err(Problem::Screens)),
        ];
        for (removal, ends) in cases {
            assert_eq!(removal.outcome(), ends, "{removal:?}");
        }
    }

    #[test]
    fn a_rollback_that_leaves_something_is_told() {
        use Problem::*;
        let why = Declined;
        let after = |rollback| after_rollback(why, rollback);
        assert_eq!(after(Ok(removal(None, false, false))), Declined);
        assert_eq!(after(Ok(removal(None, false, true))), Screens);
        assert_eq!(after(Ok(removal(None, true, false))), Leftover);
        assert_eq!(after(Ok(removal(None, true, true))), Leftover);
        assert_eq!(after(Ok(removal(Some(Failed(5)), false, false))), Leftover);
        assert_eq!(after(Err(Failed(5))), Leftover);
    }

    #[test]
    fn the_record_is_written_whole_over_the_old_one() {
        let dir = TempDir::new();
        assert_eq!(read_record(&dir.0).unwrap(), None);
        write_record(&dir.0, &marker(None)).unwrap();
        // Left by a write that was cut short.
        fs::write(dir.0.join(MARKER_TMP), "dev").unwrap();
        write_record(&dir.0, &marker(Some(OURS))).unwrap();
        assert_eq!(read_record(&dir.0).unwrap(), Some(marker(Some(OURS))));
        assert_eq!(dir.files(), [MARKER]);
    }

    #[test]
    fn folders_made_for_a_first_write_that_failed_are_taken_away() {
        let dir = TempDir::new();
        let folder = dir.0.join("PocketPad").join("display");
        let fail = |folder: &Path| {
            in_new_folder(folder, || {
                fs::create_dir_all(folder)?;
                fs::write(folder.join(MARKER_TMP), "half")?;
                Err(io::Error::other("the disk is full"))
            })
        };
        assert!(fail(&folder).is_err());
        assert!(dir.files().is_empty());
        // What was there stays.
        fs::create_dir(dir.0.join("PocketPad")).unwrap();
        assert!(fail(&folder).is_err());
        assert_eq!(dir.files(), ["PocketPad"]);
        assert!(!folder.exists());
        let made = in_new_folder(&folder, || {
            fs::create_dir_all(&folder)?;
            write_record(&folder, &marker(None))
        });
        assert!(made.is_ok() && folder.join(MARKER).exists());
    }

    #[test]
    fn a_copy_of_the_inf_that_cannot_be_read_is_not_passed_over() {
        let dir = TempDir::new();
        for (name, content) in [
            ("oem1.inf", "ours"),
            ("OEM2.INF", "ours"),
            ("oem3.inf", "another"),
            ("oem4.txt", "ours"),
            ("usb.inf", "ours"),
        ] {
            fs::write(dir.0.join(name), content).unwrap();
        }
        let read = || {
            let (mut names, unread) = copies_of(b"ours", &dir.0).unwrap();
            names.sort();
            (names, unread)
        };
        let (names, unread) = read();
        assert_eq!(names, ["OEM2.INF", "oem1.inf"]);
        assert!(unread.is_none(), "{unread:?}");
        // A folder cannot be read as a file.
        fs::create_dir(dir.0.join("oem5.inf")).unwrap();
        let (names, unread) = read();
        assert_eq!(names, ["OEM2.INF", "oem1.inf"]);
        assert!(unread.is_some());
        assert!(copies_of(b"ours", &dir.0.join("gone")).is_err());
    }
}
