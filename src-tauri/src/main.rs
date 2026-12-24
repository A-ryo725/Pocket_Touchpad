// No console window beside the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// The executable is named after the product.
#![allow(non_snake_case)]

fn main() {
    pocketpad_lib::run();
}
