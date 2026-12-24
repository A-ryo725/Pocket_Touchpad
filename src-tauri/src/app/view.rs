//! What the settings window shows.

use std::fmt;
use std::net::Ipv4Addr;

use serde::Serialize;

use super::startup::Autostart;
use crate::config::{KeyCombo, Settings};
use crate::input::TargetOs;
use crate::network::{base64url, qr_svg, Candidate};
use crate::protocol::text::Key;
use crate::server::Status;

/// Why there is no QR code to show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub url: Option<String>,
    pub qr_svg: Option<String>,
    /// The address in the URL.
    pub ip: Option<Ipv4Addr>,
    pub candidates: Vec<Candidate>,
    pub problem: Option<Problem>,
}

/// The URL and its QR code hold the token and the key, so neither is shown.
impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("ip", &self.ip)
            .field("candidates", &self.candidates)
            .field("problem", &self.problem)
            .finish_non_exhaustive()
    }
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
    (token, key): &(String, Key),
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
        (Ok(port), Ok(_), Some(ip)) => {
            // A browser never sends what follows the #.
            let key = base64url(key.as_bytes());
            (Some(format!("http://{ip}:{port}/?t={token}#k={key}")), None)
        }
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
    use crate::protocol::text::Key;

    fn candidate(last: u8) -> Candidate {
        Candidate {
            ip: Ipv4Addr::new(192, 168, 1, last),
            name: format!("eth{last}"),
            is_virtual: false,
        }
    }

    fn pairing() -> (String, Key) {
        ("abc".into(), Key::new([9; 32]))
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
        let shown = connection(
            &Ok(47800),
            &found(),
            None,
            &pairing(),
            &mut QrCache::default(),
        );
        // The key is after the #, which a browser never sends.
        let url = "http://192.168.1.2:47800/?t=abc#k=CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk";
        assert_eq!(shown.url.as_deref(), Some(url));
        assert_eq!(shown.qr_svg, Some(crate::network::qr_svg(url)));
        assert_eq!(shown.ip, Some(candidate(2).ip));
        assert_eq!(shown.candidates, [candidate(2), candidate(3)]);
        assert_eq!(shown.problem, None);
    }

    #[test]
    fn debug_output_holds_neither_the_url_nor_the_qr_code() {
        let shown = connection(
            &Ok(47800),
            &found(),
            None,
            &pairing(),
            &mut QrCache::default(),
        );
        let text = format!("{shown:?}");
        assert!(!text.contains("abc") && !text.contains("CQkJ"), "{text}");
        assert!(!text.contains("<svg"), "{text}");
    }

    #[test]
    fn the_chosen_address_is_used_while_it_exists() {
        let chosen = Some(candidate(3).ip);
        let shown = connection(
            &Ok(5000),
            &found(),
            chosen,
            &pairing(),
            &mut QrCache::default(),
        );
        let url = shown.url.unwrap();
        assert!(
            url.starts_with("http://192.168.1.3:5000/?t=abc#k="),
            "{url}"
        );

        let gone = Some(candidate(9).ip);
        let shown = connection(
            &Ok(5000),
            &found(),
            gone,
            &pairing(),
            &mut QrCache::default(),
        );
        assert_eq!(shown.ip, Some(candidate(2).ip));
    }

    fn without_qr(
        server: Result<u16, String>,
        network: Result<Vec<Candidate>, String>,
    ) -> (Connection, Problem) {
        let shown = connection(&server, &network, None, &pairing(), &mut QrCache::default());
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
    fn serializes_with_the_names_the_window_reads() {
        let state = AppState {
            connection: connection(
                &Ok(47800),
                &found(),
                None,
                &pairing(),
                &mut QrCache::default(),
            ),
            settings: Settings::default(),
            status: Status::default(),
            os: TargetOs::Windows,
            notices: Vec::new(),
            hotkeys: Default::default(),
            launch: Default::default(),
        };
        let value = serde_json::to_value(state).unwrap();
        let mut names: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        names.sort();
        assert_eq!(
            names,
            [
                "candidates",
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
        for name in ["pause", "open"] {
            let hotkey = &value["hotkeys"][name];
            assert_eq!(hotkey["active"], Value::from(false), "{name}");
            assert_eq!(hotkey["refused"], Value::Null, "{name}");
            assert_eq!(hotkey["clash"], Value::from(false), "{name}");
        }
    }
}
