mod app;
pub mod apps;
pub mod config;
pub mod display;
pub mod input;
pub mod network;
pub mod protocol;
pub mod screen;
pub mod server;
#[cfg(test)]
mod testing;

pub use app::run;
