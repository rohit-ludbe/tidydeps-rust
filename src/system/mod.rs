//! Talking to the operating system: schedule, tray icon, updates, clock.

pub mod schedule;
pub mod time;
#[cfg(any(windows, target_os = "macos"))]
pub mod tray;
pub mod update;
