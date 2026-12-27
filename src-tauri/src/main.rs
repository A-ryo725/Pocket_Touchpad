// No console window beside the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// The executable is named after the product.
#![allow(non_snake_case)]

fn main() {
    // Before Tauri, whose single instance would turn the helper away while the
    // app that started it is running.
    if let Some(code) = pocketpad_lib::display::helper(std::env::args_os()) {
        std::process::exit(code);
    }
    pocketpad_lib::run();
}
