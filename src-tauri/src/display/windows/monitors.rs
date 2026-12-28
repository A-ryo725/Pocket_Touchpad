//! The driver's virtual monitor on the desktop and off it. None of this needs
//! an administrator.
//!
//! What may be taken off: with PocketPad's own device alone, every virtual
//! screen. Where the driver was installed some other way, only the monitor that
//! was put on the desktop from here: what its owner put there stays.

use std::cell::RefCell;
use std::io;
use std::time::Instant;

use super::config::{self, Active};
use super::watch::Watcher;
use super::{driver, every_one_ours};
use crate::display::driver::Driver;
use crate::display::{
    fitting, laid_out, nearest, Listed, Look, Monitors, Owned, Shown, Size, SIZES,
};

const UNREADABLE: &str = "画面の構成を読めませんでした。もう一度つないでください。";

pub fn platform_monitors() -> Box<dyn Monitors> {
    Box::new(Desktop::default())
}

#[derive(Default)]
struct Desktop {
    /// Which monitors this has to do with. Kept up at every reading.
    owned: RefCell<Owned>,
    watcher: Option<Watcher>,
}

/// The device paths of the virtual screens among `screens`.
fn virtual_ones(screens: &[Active]) -> Vec<&str> {
    let ours = screens.iter().filter(|screen| screen.ours);
    ours.map(|screen| screen.monitor.as_str()).collect()
}

impl Desktop {
    /// The screens as they are now.
    fn screens(&self) -> io::Result<Vec<Active>> {
        let (_, screens) = config::read()?;
        let there = virtual_ones(&screens);
        self.owned.borrow_mut().seen(&there, Instant::now());
        Ok(screens)
    }

    /// A screen for `size` with the monitor that is not on the desktop yet, which
    /// is known as ours from before Windows is asked.
    fn add(&self, size: Size, at: Option<(i32, i32)>) -> Result<Active, String> {
        config::attach(size, at, |monitor| self.owned.borrow_mut().adding(monitor))
    }

    /// PocketPad's own monitor, in the one of our sizes that suits `view`.
    fn attach_ours(&self, view: Size, at: Option<(i32, i32)>) -> Result<Active, String> {
        // One that is on the desktop already was left there, in whatever size.
        config::detach()?;
        self.add(nearest(view, &SIZES).unwrap_or(SIZES[0]), at)
    }

    /// A monitor of a driver that was installed some other way, whose settings
    /// and sizes are its owner's.
    fn attach_theirs(&self, view: Size, at: Option<(i32, i32)>) -> Result<Active, String> {
        let screens = self.screens().map_err(|_| UNREADABLE)?;
        // Shown as it is, and the first one if there are several.
        if let Some(there) = screens.into_iter().find(|screen| screen.ours) {
            return Ok(there);
        }
        // Its sizes can only be listed while it is on the desktop.
        let preferred = config::preferred_size()?;
        let attached = self.add(preferred, at)?;
        match fitting(view, &config::sizes(&attached.name)) {
            Some(size) if size != preferred => {
                self.take_off(false)?;
                self.add(size, at)
            }
            _ => Ok(attached),
        }
    }

    /// Takes off the virtual screens that are ours to take off.
    fn take_off(&self, every_one_ours: bool) -> Result<(), String> {
        let owned = self.owned.borrow();
        config::detach_where(|screen| owned.takes_off(&screen.monitor, every_one_ours))
    }
}

impl Monitors for Desktop {
    fn attach(&mut self, view: Size, at: Option<(i32, i32)>) -> Result<Shown, String> {
        let screen = if every_one_ours() {
            self.attach_ours(view, at)
        } else {
            match driver() {
                // Ours, with another device of the driver beside it.
                Driver::Ours | Driver::Other => self.attach_theirs(view, at),
                // Read in the settings window itself, below the buttons named.
                Driver::None => {
                    Err("ドライバがありません。［ドライバを入れる］を押してください。".into())
                }
                Driver::Unfinished => Err("ドライバが使える状態ではありません。\
                     ［片付ける］を押してから、入れ直してください。"
                    .into()),
                Driver::Unsupported => Err("このPCでは画面を広げられません。\
                     「メイン画面と同じ」を選んでください。"
                    .into()),
            }
        }?;
        self.owned.get_mut().show(Some(&screen.monitor));
        Ok(Shown {
            name: Some(screen.name),
            area: screen.setting.at,
        })
    }

    fn detach(&mut self) -> Result<(), String> {
        // What was added stays known until it is seen to be gone, as Windows may
        // bring it right back.
        self.take_off(every_one_ours())?;
        self.owned.get_mut().show(None);
        Ok(())
    }

    fn tidy(&mut self) -> Result<(), String> {
        if every_one_ours() {
            config::detach()
        } else {
            Ok(())
        }
    }

    fn look(&self) -> Option<Look> {
        let screens = self.screens().ok()?;
        let listed: Vec<Listed> = screens
            .iter()
            .map(|screen| Listed {
                at: screen.setting.at,
                name: &screen.name,
                monitor: &screen.monitor,
                is_virtual: screen.ours,
            })
            .collect();
        let owned = self.owned.borrow();
        let there = virtual_ones(&screens);
        // The devices are only asked about where there is something to take off.
        let all = !there.is_empty() && every_one_ours();
        Some(Look {
            layout: laid_out(&listed, owned.shown()),
            ours: there.iter().any(|monitor| owned.takes_off(monitor, all)),
        })
    }

    fn watch(&mut self, changed: Box<dyn Fn() + Send>) {
        // Without the window a loss is only seen at the next connection.
        self.watcher = Watcher::start(changed);
    }
}

/// Run by CI only, on its disposable machine with the driver installed: they
/// change its screens.
#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;
    use std::sync::Arc;
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use windows::Win32::Devices::Display::{
        SetDisplayConfig, SDC_APPLY, SDC_TOPOLOGY_EXTEND, SDC_USE_DATABASE_CURRENT,
        SET_DISPLAY_CONFIG_FLAGS,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    use super::super::{install, landing};
    use super::*;
    use crate::display::driver::MARKER;
    use crate::display::{place, Area, Display, News, Rate, GONE_AFTER};
    use crate::input::{main_aim, platform_backend, Aim, InputBackend};
    use windows::Win32::UI::WindowsAndMessaging::{PT_PEN, PT_TOUCH};

    /// The screens of the machine as they were before a test.
    fn begin(expected: Driver) -> Vec<Active> {
        assert!(
            std::env::var_os("POCKETPAD_CI_DISPLAY").is_some(),
            "this changes the screens of the PC it runs on, so it is for CI only"
        );
        // As the app is, so that places are in pixels.
        // SAFETY: a plain value.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert_eq!(driver(), expected);
        let before = screens();
        println!("before: {before:#?}");
        assert!(before.iter().all(|screen| !screen.ours), "{before:?}");
        before
    }

    fn screens() -> Vec<Active> {
        config::read().unwrap().1
    }

    fn looked(desktop: &Desktop) -> Look {
        desktop.look().expect("readable screens")
    }

    fn virtual_one() -> Option<Active> {
        screens().into_iter().find(|screen| screen.ours)
    }

    fn others_stayed(before: &[Active]) {
        let after = screens();
        assert!(config::stayed(before, &after), "{before:#?}\n{after:#?}");
    }

    fn gone(before: &[Active]) {
        assert_eq!(virtual_one(), None);
        others_stayed(before);
    }

    fn set_display(flags: SET_DISPLAY_CONFIG_FLAGS) {
        // SAFETY: no arrays go with these flags.
        let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | flags) };
        assert_eq!(code, 0, "{flags:?}");
    }

    /// As after a restart of the PC: what Windows has saved for these monitors.
    fn as_saved() {
        set_display(SDC_USE_DATABASE_CURRENT);
        sleep(Duration::from_secs(2));
    }

    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < until, "{what}");
            sleep(Duration::from_millis(200));
        }
    }

    /// Where a new monitor of `size` goes, which is right of the others.
    fn right_of(screens: &[Active], size: Size) -> Area {
        let others: Vec<Area> = screens.iter().map(|screen| screen.setting.at).collect();
        let (x, y) = place(size, &others, None);
        Area {
            x,
            y,
            width: size.width,
            height: size.height,
        }
    }

    /// The extra monitor can be filmed by its name, and a finger or a pen aimed
    /// at it arrives there. Gives where it was aimed.
    fn filmed_and_touched(desktop: &Desktop, backend: &mut dyn InputBackend) -> Aim {
        let layout = looked(desktop).layout;
        let extra = layout.extra.expect("an extra monitor");
        let size = (extra.area.width, extra.area.height);
        let main = (layout.main.width, layout.main.height);
        assert_ne!(size, main, "the sizes are what tell the screens apart");
        let name = extra.name.expect("a name");
        assert_eq!(crate::screen::filmed(&name), size);
        let aim = Aim {
            screen: extra.area,
            origin: layout.origin,
        };
        landing::lands(backend, aim);
        aim
    }

    #[test]
    #[ignore = "needs the installed driver and changes the screens: CI only"]
    fn the_monitor_comes_and_goes() {
        let before = begin(Driver::Ours);
        let mut desktop = Desktop::default();
        let words = Arc::new(AtomicUsize::new(0));
        let count = words.clone();
        desktop.watch(Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        assert!(desktop.watcher.is_some(), "no window");
        let without = looked(&desktop);
        println!("without: {without:?}");
        assert_eq!((&without.layout.extra, without.ours), (&None, false));

        for size in SIZES {
            let shown = desktop.attach(size, None).unwrap();
            let screen = virtual_one().expect("on the desktop");
            println!("asked {size:?}: {shown:?} {:?}", screen.setting);
            assert_eq!(shown.area, right_of(&before, size));
            assert_eq!(screen.setting.at, shown.area);
            assert_eq!(screen.setting.rate, Rate(60, 1));
            assert_eq!(shown.name.as_deref(), Some(screen.name.as_str()));
            assert!(screen.name.starts_with(r"\\.\DISPLAY"), "{}", screen.name);
            others_stayed(&before);
            let mut with = without.clone();
            with.layout.extra = Some(shown);
            with.ours = true;
            assert_eq!(looked(&desktop), with);
            desktop.detach().unwrap();
            gone(&before);
            assert_eq!(looked(&desktop), without);
        }
        println!("nothing there: {:?}", desktop.detach());
        assert_eq!(desktop.detach(), Ok(()));
        eventually("no word of a change", || words.load(Ordering::SeqCst) > 0);
        println!("words of a change: {}", words.load(Ordering::SeqCst));

        // One backend for all of it, as the app has, aimed again and again.
        let mut backend = platform_backend();

        // Right of the main screen, where it goes by itself.
        desktop.attach(SIZES[0], None).unwrap();
        filmed_and_touched(&desktop, backend.as_mut());
        desktop.detach().unwrap();
        gone(&before);

        // Left of the main screen, where the user may have it.
        let shown = desktop.attach(SIZES[0], Some((-1440, 0))).unwrap();
        println!("on the left: {shown:?}");
        let left = Area {
            x: -1440,
            y: 0,
            width: 1440,
            height: 1080,
        };
        assert_eq!(shown.area, left);
        assert_eq!(looked(&desktop).layout.origin, (-1440, 0));
        others_stayed(&before);
        let extra = filmed_and_touched(&desktop, backend.as_mut());
        // The main screen no longer starts where the desktop does.
        let main = main_aim().expect("a main screen");
        assert_eq!(main.origin, (-1440, 0));
        landing::lands(backend.as_mut(), main);
        // A change of screen while a pen is down, then while a finger is too,
        // and the next taps after it.
        landing::held_through(backend.as_mut(), main, extra, &[PT_PEN]);
        landing::held_through(backend.as_mut(), extra, main, &[PT_TOUCH, PT_PEN]);
        landing::lands(backend.as_mut(), extra);
        desktop.detach().unwrap();
        gone(&before);

        // Adding is not saved.
        desktop.attach(SIZES[0], None).unwrap();
        as_saved();
        assert_eq!(virtual_one(), None, "saved as attached");
        others_stayed(&before);
        println!("adding was not saved");

        // Taking it off is, also from being the main screen.
        desktop.attach(SIZES[0], None).unwrap();
        let at = virtual_one().unwrap().setting.at;
        config::rearrange(|s| (s.setting.at.x - at.x, s.setting.at.y - at.y));
        sleep(Duration::from_secs(1));
        let main = virtual_one().unwrap().setting.at;
        assert_eq!((main.x, main.y), (0, 0));
        desktop.detach().unwrap();
        gone(&before);
        as_saved();
        gone(&before);
        println!("removed from being the main screen, and saved so");

        // What a run that was cut short left behind.
        desktop.attach(SIZES[1], None).unwrap();
        drop(desktop);
        let mut desktop = Desktop::default();
        desktop.tidy().unwrap();
        gone(&before);
        println!("tidied up");
    }

    #[test]
    #[ignore = "needs the installed driver and changes the screens: CI only"]
    fn the_worker_drives_the_real_monitors() {
        let before = begin(Driver::Ours);
        let (tell, news) = channel();
        let tell = move |told: News| {
            println!("told: {told:?}");
            let _ = tell.send(told);
        };
        let linger = Duration::from_secs(1);
        let hold = Duration::from_secs(10);
        let display = Display::start(platform_monitors(), linger, hold, Box::new(tell));
        let mut layout = None;
        let mut until = |what: &str, wanted: &dyn Fn(&News) -> bool| loop {
            let told = news.recv_timeout(Duration::from_secs(20)).expect(what);
            if let News::Moved(now) = &told {
                layout = Some(now.clone());
            }
            if wanted(&told) {
                break (told, layout.clone().expect("a layout first"));
            }
            assert!(!matches!(told, News::Failed(_)), "{what}: {told:?}");
        };
        let extra = |told: &News| matches!(told, News::Extra(_));
        let view = Size {
            width: 1024,
            height: 768,
        };

        until("the start", &|told| matches!(told, News::Moved(_)));
        display.want(view, None);
        let (News::Extra(shown), now) = until("the monitor", &extra) else {
            unreachable!()
        };
        assert_eq!(now.extra.as_ref(), Some(&shown));
        assert_eq!((shown.area.width, shown.area.height), (1440, 1080));

        // Moved by the user in Windows' settings.
        let lower = shown.area.y + 100;
        config::rearrange(|s| {
            let at = s.setting.at;
            (at.x, if s.ours { lower } else { at.y })
        });
        until("the move", &|told| {
            matches!(told, News::Moved(now)
                if now.extra.as_ref().is_some_and(|extra| extra.area.y == lower))
        });

        // Taken away by someone else.
        config::detach().unwrap();
        let why = "仮想モニターが外れました。つなぎ直すとまた出ます。";
        until("the loss", &|told| *told == News::Failed(why.into()));
        gone(&before);

        // Brought back by Windows' own "extend" while none is wanted.
        set_display(SDC_TOPOLOGY_EXTEND);
        until(
            "brought back",
            &|told| matches!(told, News::Moved(now) if now.extra.is_some()),
        );
        until(
            "taken off again",
            &|told| matches!(told, News::Moved(now) if now.extra.is_none()),
        );
        sleep(Duration::from_secs(2));
        gone(&before);

        display.want(view, None);
        until("for the next tablet", &extra);
        let lost = Instant::now();
        display.lost();
        until("after the wait", &|told| *told == News::Gone);
        assert!(lost.elapsed() >= linger);
        gone(&before);

        // Held, as while the driver is installed or removed.
        let hold = display.hold().expect("held");
        display.want(view, None);
        sleep(Duration::from_secs(3));
        gone(&before);
        println!("nothing came while held");
        drop(hold);
        until("once more", &extra);
        let asked = Instant::now();
        display.close();
        println!("closed after {:?}", asked.elapsed());
        gone(&before);
    }

    /// The screens as they were, and saved so, should the test fail.
    struct Back(config::Snapshot);

    impl Drop for Back {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                return;
            }
            // SAFETY: no arrays go with these flags.
            let _ = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
            sleep(Duration::from_secs(2));
            println!("put back: {:?}", config::restore(&self.0, true));
        }
    }

    #[test]
    #[ignore = "needs the installed driver and changes the screens: CI only"]
    fn a_resolution_that_only_holds_for_now_is_not_saved() {
        let before = begin(Driver::Ours);
        let _back = Back(config::snapshot().unwrap());
        let mut desktop = Desktop::default();
        // As when a game fills the screen while the monitor goes.
        desktop.attach(SIZES[0], None).unwrap();
        // Adding was not saved, which is what the detach goes by.
        config::print_saved();
        assert!(!config::saved_with_virtual());
        config::shrink_owners();
        let during = screens();
        assert!(!config::stayed(&before, &during), "nothing was changed");
        desktop.detach().unwrap();
        assert_eq!(virtual_one(), None);
        as_saved();
        gone(&before);

        // Saved with the monitor on, as after a change in Windows' settings: it
        // is saved off all the same.
        desktop.attach(SIZES[0], None).unwrap();
        config::save_current();
        assert!(config::saved_with_virtual());
        desktop.detach().unwrap();
        config::print_saved();
        assert!(!config::saved_with_virtual());
        gone(&before);
        as_saved();
        gone(&before);
    }

    /// Windows saves "Second screen only", so a restart does not end it.
    #[test]
    #[ignore = "needs the installed driver and changes the screens: CI only"]
    fn the_owners_monitor_comes_back_when_the_virtual_one_is_alone() {
        let before = begin(Driver::Ours);
        let _back = Back(config::snapshot().unwrap());
        type TakeOff = fn(&mut Desktop) -> Result<(), String>;
        let ways: [(&str, TakeOff); 2] = [
            ("at the start", <Desktop as Monitors>::tidy),
            ("when the tablet goes", <Desktop as Monitors>::detach),
        ];
        for (what, take_off) in ways {
            Desktop::default().attach(SIZES[0], None).unwrap();
            config::only_ours_saved();
            assert!(config::saved_with_virtual());
            as_saved();
            let alone = screens();
            assert!(
                !alone.is_empty() && alone.iter().all(|screen| screen.ours),
                "{alone:?}"
            );
            assert_eq!(take_off(&mut Desktop::default()), Ok(()), "{what}");
            println!("{what}: {:#?}", screens());
            config::print_saved();
            assert!(!config::saved_with_virtual());
            gone(&before);
            as_saved();
            gone(&before);
        }
    }

    /// Puts our record back however the test ends.
    struct Aside(PathBuf, PathBuf);

    impl Drop for Aside {
        fn drop(&mut self) {
            fs::rename(&self.1, &self.0).unwrap();
        }
    }

    /// Without its record our own device counts as installed some other way.
    #[test]
    #[ignore = "needs the installed driver and changes the screens: CI only"]
    fn a_driver_installed_otherwise_keeps_its_monitor() {
        let before = begin(Driver::Ours);
        let record = install::folder().unwrap().join(MARKER);
        let aside = record.with_extension("aside");
        fs::rename(&record, &aside).unwrap();
        let back = Aside(record, aside);
        assert_eq!(driver(), Driver::Other);
        assert!(!every_one_ours());
        let mut desktop = Desktop::default();

        // Not on the desktop: put there in a size of its own list, and taken off.
        let view = Size {
            width: 412,
            height: 915,
        };
        println!("preferred: {:?}", config::preferred_size());
        let shown = desktop.attach(view, None).unwrap();
        let listed = config::sizes(shown.name.as_deref().unwrap());
        println!("listed: {listed:?}\nshown: {shown:?}");
        let size = Size {
            width: shown.area.width,
            height: shown.area.height,
        };
        assert_eq!(Some(size), fitting(view, &listed));
        others_stayed(&before);
        desktop.tidy().unwrap();
        assert!(virtual_one().is_some(), "tidied away what is not ours");
        desktop.detach().unwrap();
        gone(&before);

        // Added from here again, then taken off and put back by its owner: it
        // is the owner's from then on.
        let added = desktop.attach(view, None).unwrap();
        assert!(looked(&desktop).ours);
        config::detach().unwrap();
        // As the worker does when told of it, and once more a moment later.
        assert!(!looked(&desktop).ours);
        sleep(GONE_AFTER + Duration::from_millis(200));
        assert!(!looked(&desktop).ours);
        println!("added {added:?}, then taken off by its owner");

        // Put there by its owner: shown as it is, and left.
        set_display(SDC_TOPOLOGY_EXTEND);
        eventually("not brought by extend", || virtual_one().is_some());
        sleep(Duration::from_secs(1));
        let theirs = virtual_one().unwrap().setting.at;
        let shown = desktop.attach(view, None).unwrap();
        println!("there already at {theirs:?}: {shown:?}");
        assert_eq!(shown.area, theirs);
        let now = looked(&desktop);
        assert_eq!((now.layout.extra.as_ref(), now.ours), (Some(&shown), false));
        desktop.detach().unwrap();
        desktop.tidy().unwrap();
        assert_eq!(virtual_one().map(|screen| screen.setting.at), Some(theirs));
        println!("left where its owner put it");

        config::detach().unwrap();
        gone(&before);
        drop(back);
        assert_eq!(driver(), Driver::Ours);
    }
}
