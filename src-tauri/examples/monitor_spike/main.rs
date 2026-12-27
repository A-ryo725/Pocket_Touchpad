//! THROWAWAY, never for main: tries out the Virtual Display Driver as a second
//! screen. Every step is printed with Windows' error number, for the person who
//! runs it to read.
//!
//!     monitor_spike install | uninstall      as administrator
//!     monitor_spike status | attach | detach | touch | pen | probe | land | release | real

#[cfg(windows)]
mod devices;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod land;
#[cfg(any(windows, test))]
mod logic;
#[cfg(windows)]
mod pen;
#[cfg(windows)]
mod release;
#[cfg(windows)]
mod report;
#[cfg(windows)]
mod screens;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod timing;
#[cfg(windows)]
mod touch;

#[cfg(windows)]
fn main() {
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    // SAFETY: a plain value. Without it Windows scales the positions it tells.
    let aware =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(error) = &aware {
        println!("画面の拡大率への対応を設定できませんでした: {error}");
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command: fn() -> report::Outcome = match args.iter().map(String::as_str).collect::<Vec<_>>()
        [..]
    {
        ["install"] => install::install,
        ["uninstall"] => install::uninstall,
        ["status"] => screens::status,
        ["attach"] => screens::attach,
        ["detach"] => screens::detach,
        ["touch"] if aware.is_ok() => touch::touch,
        ["pen"] if aware.is_ok() => pen::pen,
        ["land"] if aware.is_ok() => land::land,
        ["probe"] => touch::probe,
        ["release"] if aware.is_ok() => release::release,
        ["real"] if aware.is_ok() => release::real,
        ["drag"] if aware.is_ok() => timing::drag,
        ["latency"] if aware.is_ok() => timing::latency,
        ["gaps"] if aware.is_ok() => timing::gaps,
        ["session"] if aware.is_ok() => session::session,
        ["touch" | "pen" | "land" | "release" | "real"] => || {
            Err(report::Failure::refused(
                "位置がずれるおそれがあるので、touch と pen はしません。",
            ))
        },
        _ => {
            println!(
                "使い方: monitor_spike <install|uninstall|status|attach|detach|touch|pen|probe|land|release|real>"
            );
            println!("  install と uninstall は、管理者のターミナルで実行します。");
            std::process::exit(2);
        }
    };
    println!(
        "管理者: {}",
        if report::is_admin() {
            "はい"
        } else {
            "いいえ"
        }
    );
    match command() {
        Ok(()) => println!("結果: 成功"),
        Err(failure) => {
            println!("{failure}");
            println!("結果: 失敗");
            std::process::exit(failure.exit_code());
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("monitor_spike runs on Windows only");
    std::process::exit(2);
}
