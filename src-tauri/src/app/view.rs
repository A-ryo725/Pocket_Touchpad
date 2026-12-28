//! What the settings window shows.

use std::net::Ipv4Addr;

use serde::Serialize;

use super::startup::Autostart;
use crate::config::{KeyCombo, Settings};
use crate::display::driver::{file, Driver, LICENSES};
use crate::input::TargetOs;
use crate::network::{qr_svg, Candidate};
use crate::server::Status;

/// Why there is no QR code to show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub url: Option<String>,
    pub qr_svg: Option<String>,
    /// The address in the URL.
    pub ip: Option<Ipv4Addr>,
    pub candidates: Vec<Candidate>,
    pub problem: Option<Problem>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AppState {
    #[serde(flatten)]
    pub connection: Connection,
    pub settings: Settings,
    pub status: Status,
    pub os: TargetOs,
    /// Settings file trouble.
    pub notices: Vec<String>,
    pub hotkeys: Hotkeys,
    pub launch: Launch,
    pub display: DisplayState,
}

/// The driver of the extra monitor, and what was last done with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DisplayState {
    /// As last read, which is not for twice a second.
    pub driver: Driver,
    /// It is being installed or removed.
    pub busy: bool,
    /// Windows has to restart to finish that.
    pub restart: bool,
    /// What came of it, in words for the user, where there is something to say.
    pub message: Option<String>,
}

impl Default for DisplayState {
    fn default() -> Self {
        Self {
            driver: Driver::None,
            busy: false,
            restart: false,
            message: None,
        }
    }
}

/// Starting without a mouse.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Launch {
    pub autostart: Autostart,
    pub start_menu: bool,
    pub temporary: bool,
    /// The question of the first run is still to be asked.
    pub offer: bool,
}

/// The hotkeys of the settings, as the OS has them.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Hotkeys {
    pub pause: HotkeyState,
    pub open: HotkeyState,
}

/// Whether a hotkey is at work.
#[derive(Clone, Debug, Default, Serialize)]
pub struct HotkeyState {
    /// Registered with the OS.
    pub active: bool,
    /// The combination that was not registered at the last attempt.
    pub refused: Option<KeyCombo>,
    /// It was refused for being the other hotkey's, not by the OS.
    pub clash: bool,
}

/// The licence of a piece of software that comes with PocketPad.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct License {
    pub name: &'static str,
    pub text: String,
}

/// As the exe has them, so that they go wherever it goes.
pub fn licenses() -> Vec<License> {
    LICENSES
        .into_iter()
        .filter_map(|(name, path)| {
            let text = String::from_utf8_lossy(&file(path)?).into_owned();
            Some(License { name, text })
        })
        .collect()
}

/// The QR image of the last URL, which is asked for twice a second.
#[derive(Default)]
pub struct QrCache(Option<(String, String)>);

impl QrCache {
    pub fn svg(&mut self, url: &str, render: impl FnOnce(&str) -> String) -> String {
        match &self.0 {
            Some((drawn, svg)) if drawn == url => svg.clone(),
            _ => {
                let svg = render(url);
                self.0 = Some((url.into(), svg.clone()));
                svg
            }
        }
    }
}

/// `server` is the port being served and `network` the address lookup, each
/// with the error text if it failed.
pub fn connection(
    server: &Result<u16, String>,
    network: &Result<Vec<Candidate>, String>,
    preferred: Option<Ipv4Addr>,
    token: &str,
    qr: &mut QrCache,
) -> Connection {
    let candidates = network.as_ref().map_or_else(|_| Vec::new(), Vec::clone);
    let ip = candidates
        .iter()
        .find(|c| Some(c.ip) == preferred)
        .or(candidates.first())
        .map(|c| c.ip);
    let problem = |title: &str, detail: String| {
        Some(Problem {
            title: title.into(),
            detail,
        })
    };
    let (url, problem) = match (server, network, ip) {
        (Err(error), ..) => (
            None,
            problem(
                "サーバーを起動できません",
                format!("PocketPadを終了して、もう一度起動してください。({error})"),
            ),
        ),
        (_, Err(error), _) => (
            None,
            problem(
                "ネットワーク情報を取得できません",
                format!("数秒ごとに再試行しています。({error})"),
            ),
        ),
        (Ok(_), Ok(_), None) => (
            None,
            problem(
                "ネットワークが見つかりません",
                "PCをWi-Fiか有線LANに接続してください。".into(),
            ),
        ),
        (Ok(port), Ok(_), Some(ip)) => (Some(format!("http://{ip}:{port}/?t={token}")), None),
    };
    Connection {
        qr_svg: url.as_deref().map(|url| qr.svg(url, qr_svg)),
        ip: url.as_ref().and(ip),
        url,
        candidates,
        problem,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn candidate(last: u8) -> Candidate {
        Candidate {
            ip: Ipv4Addr::new(192, 168, 1, last),
            name: format!("eth{last}"),
            is_virtual: false,
        }
    }

    fn found() -> Result<Vec<Candidate>, String> {
        Ok(vec![candidate(2), candidate(3)])
    }

    #[test]
    fn the_qr_is_drawn_once_per_url() {
        let mut cache = QrCache::default();
        let mut drawn = Vec::new();
        for url in ["a", "a", "b", "b", "a"] {
            let svg = cache.svg(url, |url| {
                drawn.push(url.to_string());
                format!("<svg>{url}</svg>")
            });
            assert_eq!(svg, format!("<svg>{url}</svg>"));
        }
        assert_eq!(drawn, ["a", "b", "a"]);
    }

    #[test]
    fn url_and_qr_use_the_best_address() {
        let shown = connection(&Ok(47800), &found(), None, "abc", &mut QrCache::default());
        let url = "http://192.168.1.2:47800/?t=abc";
        assert_eq!(shown.url.as_deref(), Some(url));
        assert_eq!(shown.qr_svg, Some(crate::network::qr_svg(url)));
        assert_eq!(shown.ip, Some(candidate(2).ip));
        assert_eq!(shown.candidates, [candidate(2), candidate(3)]);
        assert_eq!(shown.problem, None);
    }

    #[test]
    fn the_chosen_address_is_used_while_it_exists() {
        let chosen = Some(candidate(3).ip);
        let shown = connection(&Ok(5000), &found(), chosen, "abc", &mut QrCache::default());
        assert_eq!(shown.url.as_deref(), Some("http://192.168.1.3:5000/?t=abc"));

        let gone = Some(candidate(9).ip);
        let shown = connection(&Ok(5000), &found(), gone, "abc", &mut QrCache::default());
        assert_eq!(shown.ip, Some(candidate(2).ip));
    }

    fn without_qr(
        server: Result<u16, String>,
        network: Result<Vec<Candidate>, String>,
    ) -> (Connection, Problem) {
        let shown = connection(&server, &network, None, "abc", &mut QrCache::default());
        assert_eq!((&shown.url, &shown.qr_svg, shown.ip), (&None, &None, None));
        let problem = shown.problem.clone().expect("a problem");
        (shown, problem)
    }

    #[test]
    fn no_address_and_failed_lookup_are_told_apart() {
        let (_, none) = without_qr(Ok(47800), Ok(Vec::new()));
        assert_eq!(none.title, "ネットワークが見つかりません");

        let (_, failed) = without_qr(Ok(47800), Err("denied".into()));
        assert_eq!(failed.title, "ネットワーク情報を取得できません");
        assert!(failed.detail.contains("denied"));
    }

    #[test]
    fn a_server_that_cannot_start_shows_no_qr() {
        let (shown, problem) = without_qr(Err("in use".into()), found());
        assert_eq!(problem.title, "サーバーを起動できません");
        assert!(problem.detail.contains("in use"));
        assert_eq!(shown.candidates.len(), 2);
    }

    #[test]
    fn the_licences_of_what_comes_along_are_read_from_the_exe() {
        let all = licenses();
        let names: Vec<&str> = all.iter().map(|license| license.name).collect();
        assert_eq!(
            names,
            [
                "Virtual Display Driver 26.12.3",
                "Windows-driver-samples（Microsoft）"
            ]
        );
        assert!(all[0].text.starts_with("MIT License"), "{}", all[0].text);
        assert!(all[0].text.contains("Copyright (c) 2024 Virtual Display"));
        assert!(all[1]
            .text
            .starts_with("The Microsoft Public License (MS-PL)"));
        assert!(all[1].text.contains("Copyright (c) 2015 Microsoft"));
    }

    #[test]
    fn serializes_with_the_names_the_window_reads() {
        let state = AppState {
            connection: connection(&Ok(47800), &found(), None, "abc", &mut QrCache::default()),
            settings: Settings::default(),
            status: Status::default(),
            os: TargetOs::Windows,
            notices: Vec::new(),
            hotkeys: Default::default(),
            launch: Default::default(),
            display: Default::default(),
        };
        let value = serde_json::to_value(state).unwrap();
        let mut names: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        names.sort();
        assert_eq!(
            names,
            [
                "candidates",
                "display",
                "hotkeys",
                "ip",
                "launch",
                "notices",
                "os",
                "problem",
                "qrSvg",
                "settings",
                "status",
                "url"
            ]
        );
        assert_eq!(value["os"], Value::from("windows"));
        assert_eq!(value["candidates"][0]["isVirtual"], Value::from(false));
        assert_eq!(value["status"]["rttMedianMs"], Value::Null);
        for name in ["paused", "receiveRate", "pageReached", "phoneSeen"] {
            assert!(value["status"].get(name).is_some(), "{name}");
        }
        assert_eq!(value["launch"]["autostart"], Value::from("off"));
        for name in ["startMenu", "temporary", "offer"] {
            assert_eq!(value["launch"][name], Value::from(false), "{name}");
        }
        assert_eq!(value["display"]["driver"], Value::from("none"));
        assert_eq!(value["display"]["message"], Value::Null);
        for name in ["busy", "restart"] {
            assert_eq!(value["display"][name], Value::from(false), "{name}");
        }
        for name in ["pause", "open"] {
            let hotkey = &value["hotkeys"][name];
            assert_eq!(hotkey["active"], Value::from(false), "{name}");
            assert_eq!(hotkey["refused"], Value::Null, "{name}");
            assert_eq!(hotkey["clash"], Value::from(false), "{name}");
        }
    }
}
