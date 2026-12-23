//! Using the PC without a mouse: the entry that starts PocketPad at sign-in and
//! the shortcut in the Start menu. Windows holds both, so nothing of them is
//! kept in the settings file.

#[cfg(windows)]
pub mod windows;

use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// The argument of the sign-in entry.
pub const AUTOSTART_FLAG: &str = "--autostart";

/// The entry under the `Run` key of the current user.
pub trait SignIn: Send + Sync {
    fn command(&self) -> io::Result<Option<String>>;
    fn set_command(&self, command: &str) -> io::Result<()>;
    fn remove_command(&self) -> io::Result<()>;
    /// What Windows keeps under `StartupApproved\Run` for the entry, once it
    /// has been turned off or on there.
    fn approval(&self) -> io::Result<Option<Vec<u8>>>;
}

/// The shortcut in the Start menu of the current user.
pub trait StartMenu: Send + Sync {
    /// Where the shortcut points, if there is one.
    fn target(&self) -> io::Result<Option<PathBuf>>;
    fn create(&self, exe: &Path) -> io::Result<()>;
    fn remove(&self) -> io::Result<()>;
}

/// Whether PocketPad starts at sign-in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Autostart {
    #[default]
    Off,
    On,
    /// The entry is there, but Windows has been told not to run it.
    Blocked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchState {
    pub autostart: Autostart,
    pub start_menu: bool,
    /// The exe is in the temporary folder, as one opened inside a zip is.
    pub temporary: bool,
    /// There is something left to switch on, and it can be.
    pub offerable: bool,
}

pub const TEMPORARY: &str = "zipの中や一時フォルダーから起動しているため、登録できません。展開して、消えないフォルダー（「ドキュメント」など）に置いてから起動し直してください。";

/// Said when the entry is there but Windows will not run it.
pub const BLOCKED: &str = "Windows側でオフになっています。タスク マネージャー（Ctrl + Shift + Esc）の「スタートアップ アプリ」で、PocketPadを有効にしてください。";

/// Windows ignores a longer command under `Run`.
const MAX_COMMAND: usize = 260;

pub struct Startup {
    sign_in: Box<dyn SignIn>,
    start_menu: Box<dyn StartMenu>,
    exe: PathBuf,
    temporary: bool,
}

/// Where Windows cannot be asked: reads fail, so nothing is shown as on or
/// offered, and writes say why.
struct Unsupported;

impl Unsupported {
    fn error<T>() -> io::Result<T> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "このPCでは使えません",
        ))
    }
}

impl SignIn for Unsupported {
    fn command(&self) -> io::Result<Option<String>> {
        Self::error()
    }
    fn set_command(&self, _command: &str) -> io::Result<()> {
        Self::error()
    }
    fn remove_command(&self) -> io::Result<()> {
        Self::error()
    }
    fn approval(&self) -> io::Result<Option<Vec<u8>>> {
        Self::error()
    }
}

impl StartMenu for Unsupported {
    fn target(&self) -> io::Result<Option<PathBuf>> {
        Self::error()
    }
    fn create(&self, _exe: &Path) -> io::Result<()> {
        Self::error()
    }
    fn remove(&self) -> io::Result<()> {
        Self::error()
    }
}

/// The name of the `Run` value and of the shortcut.
#[cfg(windows)]
const NAME: &str = "PocketPad";

/// For the running exe. `app_id` is the sender of the app's toasts.
pub fn platform(app_id: &str) -> Startup {
    let temp = std::env::temp_dir();
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        let start_menu: Box<dyn StartMenu> = match windows::Shortcut::in_start_menu(NAME, app_id) {
            Ok(shortcut) => Box::new(shortcut),
            Err(_) => Box::new(Unsupported),
        };
        let sign_in = Box::new(windows::SignInEntry::new(NAME));
        return Startup::new(sign_in, start_menu, exe, &temp);
    }
    // Only Windows is shipped so far.
    #[cfg(not(windows))]
    let _ = app_id;
    Startup::new(
        Box::new(Unsupported),
        Box::new(Unsupported),
        PathBuf::new(),
        &temp,
    )
}

impl Startup {
    /// `temp` is the temporary folder of the user, from which nothing is
    /// registered: what runs from there is gone later.
    pub fn new(
        sign_in: Box<dyn SignIn>,
        start_menu: Box<dyn StartMenu>,
        exe: PathBuf,
        temp: &Path,
    ) -> Self {
        // Either may be in the short form of 8.3 names.
        let long = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
        let temporary = is_within(&long(&exe), &long(temp));
        Self {
            sign_in,
            start_menu,
            exe,
            temporary,
        }
    }

    /// What Windows holds now. What cannot be read counts as off.
    pub fn state(&self) -> LaunchState {
        let command = self.sign_in.command();
        let shortcut = self.start_menu.target();
        let autostart = match command {
            Ok(Some(_)) if self.disabled() => Autostart::Blocked,
            Ok(Some(_)) => Autostart::On,
            _ => Autostart::Off,
        };
        let start_menu = matches!(shortcut, Ok(Some(_)));
        let offerable = !self.temporary
            && command.is_ok()
            && shortcut.is_ok()
            && !(autostart == Autostart::On && start_menu);
        LaunchState {
            autostart,
            start_menu,
            temporary: self.temporary,
            offerable,
        }
    }

    pub fn set_autostart(&self, on: bool) -> Result<(), String> {
        if !on {
            return self
                .sign_in
                .remove_command()
                .map_err(|error| format!("自動起動の登録を消せませんでした。({error})"));
        }
        let command = self.command()?;
        let failed = |error| format!("自動起動を登録できませんでした。({error})");
        self.sign_in.set_command(&command).map_err(failed)?;
        match self.sign_in.command().map_err(failed)? {
            Some(held) if held == command => Ok(()),
            _ => Err("自動起動を登録できませんでした。登録した内容が残っていません。".into()),
        }
    }

    pub fn set_start_menu(&self, on: bool) -> Result<(), String> {
        if !on {
            return self
                .start_menu
                .remove()
                .map_err(|error| format!("スタートメニューから消せませんでした。({error})"));
        }
        if self.temporary {
            return Err(TEMPORARY.into());
        }
        self.start_menu
            .create(&self.exe)
            .map_err(|error| format!("スタートメニューに登録できませんでした。({error})"))
    }

    /// Makes what is switched on point here, if the exe has been moved. What is
    /// off stays off. Returns what could not be done.
    pub fn repair(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.temporary {
            return problems;
        }
        if let Ok(Some(held)) = self.sign_in.command() {
            let written = self.command().and_then(|command| {
                if same_text(&held, &command) {
                    return Ok(());
                }
                self.sign_in
                    .set_command(&command)
                    .map_err(|error| error.to_string())
            });
            if let Err(error) = written {
                problems.push(format!(
                    "自動起動の登録を、今の場所に直せませんでした。({error})"
                ));
            }
        }
        if let Ok(Some(target)) = self.start_menu.target() {
            if !same_text(&target.to_string_lossy(), &self.exe.to_string_lossy()) {
                if let Err(error) = self.start_menu.create(&self.exe) {
                    problems.push(format!(
                        "スタートメニューの登録を、今の場所に直せませんでした。({error})"
                    ));
                }
            }
        }
        problems
    }

    /// The entry for where the exe is now.
    fn command(&self) -> Result<String, String> {
        if self.temporary {
            return Err(TEMPORARY.into());
        }
        // A path of Windows cannot hold a quote.
        let command = format!("\"{}\" {AUTOSTART_FLAG}", self.exe.display());
        if command.encode_utf16().count() > MAX_COMMAND {
            return Err("PocketPad.exeを置いた場所の名前が長すぎて、Windowsが起動できません。もっと短い場所に置いてから起動し直してください。".into());
        }
        Ok(command)
    }

    /// Whether Task Manager or Settings has the entry off. The first byte is
    /// then odd.
    fn disabled(&self) -> bool {
        matches!(self.sign_in.approval(), Ok(Some(kept)) if kept.first().is_some_and(|b| b & 1 == 1))
    }
}

/// As Windows compares paths.
fn same_text(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn is_within(path: &Path, folder: &Path) -> bool {
    let mut parts = path.components();
    folder.components().next().is_some()
        && folder.components().all(|wanted| {
            parts.next().is_some_and(|part| {
                same_text(
                    &part.as_os_str().to_string_lossy(),
                    &wanted.as_os_str().to_string_lossy(),
                )
            })
        })
}

#[cfg(test)]
pub mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// Stands for what Windows holds.
    #[derive(Default)]
    pub struct Windows {
        pub command: Option<String>,
        pub approval: Option<Vec<u8>>,
        pub shortcut: Option<PathBuf>,
        /// What fails, with every read or write of it.
        pub broken: bool,
        /// How often something was written or removed.
        pub writes: u32,
    }

    #[derive(Clone, Default)]
    pub struct Fake(pub Arc<Mutex<Windows>>);

    impl Fake {
        fn with<T>(&self, run: impl FnOnce(&mut Windows) -> T) -> io::Result<T> {
            let mut windows = self.0.lock().unwrap();
            if windows.broken {
                return Err(io::Error::other("denied"));
            }
            Ok(run(&mut windows))
        }

        fn write(&self, run: impl FnOnce(&mut Windows)) -> io::Result<()> {
            self.with(|windows| {
                windows.writes += 1;
                run(windows);
            })
        }

        pub fn startup(&self, exe: &str) -> Startup {
            Startup::new(
                Box::new(self.clone()),
                Box::new(self.clone()),
                exe.into(),
                Path::new("/Users/me/AppData/Local/Temp"),
            )
        }
    }

    impl SignIn for Fake {
        fn command(&self) -> io::Result<Option<String>> {
            self.with(|windows| windows.command.clone())
        }
        fn set_command(&self, command: &str) -> io::Result<()> {
            self.write(|windows| windows.command = Some(command.into()))
        }
        fn remove_command(&self) -> io::Result<()> {
            self.write(|windows| windows.command = None)
        }
        fn approval(&self) -> io::Result<Option<Vec<u8>>> {
            self.with(|windows| windows.approval.clone())
        }
    }

    impl StartMenu for Fake {
        fn target(&self) -> io::Result<Option<PathBuf>> {
            self.with(|windows| windows.shortcut.clone())
        }
        fn create(&self, exe: &Path) -> io::Result<()> {
            self.write(|windows| windows.shortcut = Some(exe.into()))
        }
        fn remove(&self) -> io::Result<()> {
            self.write(|windows| windows.shortcut = None)
        }
    }

    const EXE: &str = "/Users/me/My Apps/PocketPad.exe";
    const COMMAND: &str = "\"/Users/me/My Apps/PocketPad.exe\" --autostart";
    const IN_TEMP: &str = "/Users/me/AppData/Local/Temp/Temp1_PocketPad.zip/PocketPad.exe";

    fn disabled() -> Option<Vec<u8>> {
        Some(vec![3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8])
    }

    #[test]
    fn nothing_is_on_until_it_is_switched_on() {
        let windows = Fake::default();
        let startup = windows.startup(EXE);
        assert_eq!(
            startup.state(),
            LaunchState {
                offerable: true,
                ..LaunchState::default()
            }
        );
        assert!(startup.repair().is_empty());
        assert_eq!(windows.0.lock().unwrap().writes, 0);
    }

    #[test]
    fn the_sign_in_entry_quotes_the_path() {
        let windows = Fake::default();
        let startup = windows.startup(EXE);
        startup.set_autostart(true).unwrap();
        assert_eq!(windows.0.lock().unwrap().command.as_deref(), Some(COMMAND));
        assert_eq!(startup.state().autostart, Autostart::On);
        assert_eq!(windows.0.lock().unwrap().shortcut, None);
        startup.set_autostart(false).unwrap();
        assert_eq!(windows.0.lock().unwrap().command, None);
        assert_eq!(startup.state().autostart, Autostart::Off);
    }

    #[test]
    fn the_start_menu_shortcut_points_at_the_exe() {
        let windows = Fake::default();
        let startup = windows.startup(EXE);
        startup.set_start_menu(true).unwrap();
        assert_eq!(windows.0.lock().unwrap().shortcut, Some(EXE.into()));
        assert!(startup.state().start_menu);
        assert_eq!(windows.0.lock().unwrap().command, None);
        startup.set_start_menu(false).unwrap();
        assert!(!startup.state().start_menu);
    }

    #[test]
    fn an_entry_windows_disabled_shows_as_blocked_and_is_left_alone() {
        let windows = Fake::default();
        windows.0.lock().unwrap().approval = disabled();
        let startup = windows.startup(EXE);
        // With no entry there is nothing to run, so it is simply off.
        assert_eq!(startup.state().autostart, Autostart::Off);
        // Switching it on writes the entry, which Task Manager then lists, and
        // says that it still will not run.
        startup.set_autostart(true).unwrap();
        assert_eq!(startup.state().autostart, Autostart::Blocked);
        assert_eq!(windows.0.lock().unwrap().approval, disabled());
        startup.set_autostart(false).unwrap();
        assert_eq!(startup.state().autostart, Autostart::Off);
    }

    #[test]
    fn only_an_odd_first_byte_means_disabled() {
        let windows = Fake::default();
        let startup = windows.startup(EXE);
        startup.set_autostart(true).unwrap();
        for (approval, expected) in [
            (None, Autostart::On),
            (Some(vec![]), Autostart::On),
            (Some(vec![2; 12]), Autostart::On),
            (Some(vec![6; 12]), Autostart::On),
            (Some(vec![3; 12]), Autostart::Blocked),
            (Some(vec![7; 12]), Autostart::Blocked),
        ] {
            windows.0.lock().unwrap().approval = approval.clone();
            assert_eq!(startup.state().autostart, expected, "{approval:?}");
        }
    }

    #[test]
    fn a_stale_path_is_repaired_for_what_is_on() {
        let windows = Fake::default();
        {
            let mut held = windows.0.lock().unwrap();
            held.command = Some("\"/old/PocketPad.exe\" --autostart".into());
            held.approval = disabled();
        }
        let startup = windows.startup(EXE);
        assert!(startup.repair().is_empty());
        {
            let held = windows.0.lock().unwrap();
            assert_eq!(held.command.as_deref(), Some(COMMAND));
            assert_eq!(held.approval, disabled(), "Windows's choice stays");
            assert_eq!(held.shortcut, None, "the shortcut was off");
            assert_eq!(held.writes, 1);
        }

        let windows = Fake::default();
        windows.0.lock().unwrap().shortcut = Some("/old/PocketPad.exe".into());
        assert!(windows.startup(EXE).repair().is_empty());
        let held = windows.0.lock().unwrap();
        assert_eq!(held.shortcut, Some(EXE.into()));
        assert_eq!(held.command, None, "starting at sign-in was off");
    }

    #[test]
    fn a_path_that_differs_only_in_case_is_not_stale() {
        let windows = Fake::default();
        {
            let mut held = windows.0.lock().unwrap();
            held.command = Some(COMMAND.to_uppercase().replace("--AUTOSTART", "--autostart"));
            held.shortcut = Some(EXE.to_uppercase().into());
        }
        let startup = windows.startup(EXE);
        assert!(startup.repair().is_empty());
        assert_eq!(windows.0.lock().unwrap().writes, 0);
    }

    #[test]
    fn nothing_is_registered_from_the_temporary_folder() {
        let windows = Fake::default();
        {
            let mut held = windows.0.lock().unwrap();
            held.command = Some("\"/old/PocketPad.exe\" --autostart".into());
            held.shortcut = Some("/old/PocketPad.exe".into());
        }
        let startup = windows.startup(IN_TEMP);
        let state = startup.state();
        assert!(state.temporary && !state.offerable, "{state:?}");
        assert!(startup.repair().is_empty());
        assert_eq!(startup.set_autostart(true), Err(TEMPORARY.to_string()));
        assert_eq!(startup.set_start_menu(true), Err(TEMPORARY.to_string()));
        assert_eq!(windows.0.lock().unwrap().writes, 0);
        // Switching off is always possible.
        startup.set_autostart(false).unwrap();
        startup.set_start_menu(false).unwrap();
    }

    #[test]
    fn the_temporary_folder_is_told_apart_from_its_neighbours() {
        let temp = Path::new("/Users/me/AppData/Local/Temp");
        let within = |exe: &str| is_within(Path::new(exe), temp);
        assert!(within(IN_TEMP));
        assert!(within("/users/ME/appdata/local/temp/PocketPad.exe"));
        assert!(!within(EXE));
        assert!(!within("/Users/me/AppData/Local/Temporary/PocketPad.exe"));
        assert!(!within("/Users/me/AppData/Local/PocketPad.exe"));
        // An empty value of the temporary folder covers nothing.
        assert!(!is_within(Path::new(EXE), Path::new("")));
    }

    #[test]
    fn a_path_too_long_for_windows_to_run_is_refused() {
        let windows = Fake::default();
        let exe = format!("/{}/PocketPad.exe", "長".repeat(250));
        let error = windows.startup(&exe).set_autostart(true).unwrap_err();
        assert!(error.contains("長すぎ"), "{error}");
        assert_eq!(windows.0.lock().unwrap().command, None);
    }

    #[test]
    fn what_cannot_be_read_is_not_offered_and_a_failure_is_told() {
        let windows = Fake::default();
        windows.0.lock().unwrap().broken = true;
        let startup = windows.startup(EXE);
        assert_eq!(startup.state(), LaunchState::default());
        for error in [
            startup.set_autostart(true),
            startup.set_autostart(false),
            startup.set_start_menu(true),
            startup.set_start_menu(false),
        ] {
            let error = error.unwrap_err();
            assert!(error.contains("denied"), "{error}");
        }
    }

    #[test]
    fn a_repair_that_fails_is_told() {
        struct ReadOnly;
        impl SignIn for ReadOnly {
            fn command(&self) -> io::Result<Option<String>> {
                Ok(Some("old".into()))
            }
            fn set_command(&self, _: &str) -> io::Result<()> {
                Err(io::Error::other("denied"))
            }
            fn remove_command(&self) -> io::Result<()> {
                Ok(())
            }
            fn approval(&self) -> io::Result<Option<Vec<u8>>> {
                Ok(None)
            }
        }
        impl StartMenu for ReadOnly {
            fn target(&self) -> io::Result<Option<PathBuf>> {
                Ok(Some("old".into()))
            }
            fn create(&self, _: &Path) -> io::Result<()> {
                Err(io::Error::other("denied"))
            }
            fn remove(&self) -> io::Result<()> {
                Ok(())
            }
        }
        let startup = Startup::new(
            Box::new(ReadOnly),
            Box::new(ReadOnly),
            EXE.into(),
            Path::new("/tmp-of-windows"),
        );
        let problems = startup.repair();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems.iter().all(|p| p.contains("denied")),
            "{problems:?}"
        );
    }

    /// The write succeeds, but the entry is not there afterwards.
    #[test]
    fn an_entry_that_does_not_stay_is_reported() {
        struct Forgetful;
        impl SignIn for Forgetful {
            fn command(&self) -> io::Result<Option<String>> {
                Ok(None)
            }
            fn set_command(&self, _: &str) -> io::Result<()> {
                Ok(())
            }
            fn remove_command(&self) -> io::Result<()> {
                Ok(())
            }
            fn approval(&self) -> io::Result<Option<Vec<u8>>> {
                Ok(None)
            }
        }
        let startup = Startup::new(
            Box::new(Forgetful),
            Box::new(Fake::default()),
            EXE.into(),
            Path::new("/tmp-of-windows"),
        );
        assert!(startup.set_autostart(true).is_err());
    }
}
