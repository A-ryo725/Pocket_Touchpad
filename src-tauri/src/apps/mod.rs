//! The apps a button may open, and what opens them. What is particular to an
//! OS stays in this folder.

mod icon;
mod opener;
#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod windows;

use serde::{Deserialize, Serialize};

#[cfg(windows)]
pub use self::windows::{choose, icon, list, platform_launcher};
pub use icon::{from_bgra, Icon};
pub use opener::Opener;
#[cfg(not(windows))]
pub use unsupported::{choose, icon, list, platform_launcher};

/// Of an `id` and of a `path`, in characters.
const MAX_PLACE_CHARS: usize = 1000;
const MAX_NAME_CHARS: usize = 100;

/// An app a button opens: by `id` as Windows lists it, or by the place of its
/// file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The button's image is the icon of this app, and goes when another is
    /// chosen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub icon: bool,
}

impl App {
    /// Cleans the name; false if there is nothing that may be opened.
    pub fn tidy(&mut self) -> bool {
        let name: String = self.name.chars().filter(|c| !c.is_control()).collect();
        let cut: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
        self.name = match cut.trim_end() {
            "" => "アプリ".to_string(),
            cut => cut.to_string(),
        };
        match (&self.id, &self.path) {
            (Some(id), _) => {
                self.path = None;
                is_place(id) && !is_web(id)
            }
            (None, Some(path)) => is_place(path) && is_program(path),
            (None, None) => false,
        }
    }

    /// Of a file the user chose: the name is that of the file without its
    /// extension.
    pub fn of_file(path: &str) -> Option<App> {
        let file = path.rsplit('\\').next()?;
        let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
        let mut app = App {
            name: name.to_string(),
            id: None,
            path: Some(path.to_string()),
            icon: false,
        };
        app.tidy().then_some(app)
    }

    /// The same app, whatever it is called.
    pub fn is_same(&self, other: &App) -> bool {
        self.id == other.id && self.path == other.path
    }
}

/// An `id` or a `path` with a control character is refused, not cleaned, as it
/// would then be another place.
fn is_place(place: &str) -> bool {
    (1..=MAX_PLACE_CHARS).contains(&place.chars().count()) && !place.chars().any(char::is_control)
}

/// Some apps are listed under the address of a web page, which is not to be
/// opened.
fn is_web(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    id.starts_with("http://") || id.starts_with("https://")
}

/// Whether `path` says in full where a program or a shortcut to one is. Told
/// from the text alone, as Windows would, so that it is the same on every OS.
fn is_program(path: &str) -> bool {
    let on_a_drive =
        matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic());
    // A server, a share on it and something in that. `?` and `.` are no servers
    // but ways to devices and the like.
    let on_a_server = path.strip_prefix(r"\\").is_some_and(|rest| {
        let mut parts = rest.split('\\');
        let server = parts.next().is_some_and(|s| !matches!(s, "" | "?" | "."));
        server && parts.next().is_some_and(|s| !s.is_empty()) && parts.next().is_some()
    });
    let lower = path.to_ascii_lowercase();
    // Windows takes `/` for `\`, which would slip past the look at the parts.
    (on_a_drive || on_a_server)
        && !path.contains('/')
        && (lower.ends_with(".exe") || lower.ends_with(".lnk"))
}

/// Why an app was not opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The user said no to Windows.
    Refused,
    /// With the error Windows gave, an HRESULT, where it gave one.
    Failed(Option<u32>),
}

/// What opens apps. It may take as long as it likes, so it is only ever asked
/// by an `Opener`.
pub trait Launcher: Send {
    fn open(&mut self, app: &App) -> Result<(), Failure>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of_id(id: &str) -> App {
        App {
            name: "n".into(),
            id: Some(id.into()),
            path: None,
            icon: false,
        }
    }

    fn of_path(path: &str) -> App {
        App {
            name: "n".into(),
            id: None,
            path: Some(path.into()),
            icon: false,
        }
    }

    #[test]
    fn an_id_or_a_full_path_to_a_program_may_be_opened() {
        for id in [
            "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe",
            "steam://rungameid/10",
        ] {
            let mut app = of_id(id);
            assert!(app.tidy(), "{id}");
            assert_eq!(app, of_id(id));
        }
        for path in [r"C:\Tools\a.EXE", r"c:\x\b.lnk", r"\\server\share\a.exe"] {
            let mut app = of_path(path);
            assert!(app.tidy(), "{path}");
            assert_eq!(app, of_path(path));
        }
    }

    #[test]
    fn nothing_else_may_be_opened() {
        let mut nothing = App {
            id: None,
            ..of_id("x")
        };
        assert!(!nothing.tidy(), "neither an id nor a path");
        for id in [
            "",
            "a\nb",
            "a\0",
            "http://example.com",
            "HTTPS://example.com",
            "Http://x",
        ] {
            assert!(!of_id(id).tidy(), "id {id:?}");
        }
        for path in [
            "",
            "C:\\a\n.exe",
            "a.exe",
            r"\a.exe",
            "C:a.exe",
            "C:/a.exe",
            r"1:\a.exe",
            r"\\?\C:\a.exe",
            r"\\.\pipe\a.exe",
            r"\\server\a.exe",
            r"\\\share\a.exe",
            r"\\?/C:\x\a.exe",
            r"\\./pipe\x\a.exe",
            r"C:\a.bat",
            r"C:\a.exe.txt",
            r"C:\a",
        ] {
            assert!(!of_path(path).tidy(), "path {path:?}");
        }
    }

    #[test]
    fn an_id_and_a_path_are_1000_characters_at_most() {
        let id = "あ".repeat(1000);
        assert!(of_id(&id).tidy());
        assert!(!of_id(&format!("{id}a")).tidy());
        let path = format!(r"C:\{}.exe", "あ".repeat(993));
        assert_eq!(path.chars().count(), 1000);
        assert!(of_path(&path).tidy());
        assert!(!of_path(&format!(r"C:\{}.exe", "あ".repeat(994))).tidy());
    }

    #[test]
    fn the_id_is_used_where_there_is_a_path_too() {
        let mut app = App {
            path: Some(r"C:\a.exe".into()),
            ..of_id("x")
        };
        assert!(app.tidy());
        assert_eq!(app, of_id("x"));
    }

    #[test]
    fn a_name_is_trimmed_to_100_characters_and_never_nothing() {
        let named = |name: &str| {
            let mut app = App {
                name: name.into(),
                ..of_id("x")
            };
            assert!(app.tidy());
            app.name
        };
        assert_eq!(named(" \u{7}メモ\n帳\0 \u{3000}"), "メモ帳");
        assert_eq!(named(&"あ".repeat(101)), "あ".repeat(100));
        assert_eq!(named(&format!("{} b", "a".repeat(99))), "a".repeat(99));
        assert_eq!(named(""), "アプリ");
        assert_eq!(named(" \u{1b} "), "アプリ");
    }

    #[test]
    fn a_chosen_file_is_named_without_its_extension() {
        assert_eq!(
            App::of_file(r"C:\Tools\My Tool.lnk"),
            Some(App {
                name: "My Tool".into(),
                ..of_path(r"C:\Tools\My Tool.lnk")
            })
        );
        let name = |path| App::of_file(path).map(|app| app.name);
        assert_eq!(name(r"\\server\share\v1.2.EXE"), Some("v1.2".into()));
        assert_eq!(name(r"C:\.exe"), Some("アプリ".into()));
        assert_eq!(App::of_file(r"C:\a.txt"), None);
        assert_eq!(App::of_file("a.exe"), None);
    }

    #[test]
    fn an_app_is_the_same_whatever_it_is_called() {
        let renamed = App {
            name: "other".into(),
            icon: true,
            ..of_id("x")
        };
        assert!(renamed.is_same(&of_id("x")));
        assert!(!of_id("x").is_same(&of_id("y")));
        assert!(!of_path(r"C:\a.exe").is_same(&of_path(r"C:\b.exe")));
        assert!(!of_id("x").is_same(&of_path(r"C:\a.exe")));
    }
}
