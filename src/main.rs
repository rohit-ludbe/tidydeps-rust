// Windows release builds are GUI-only (no console window). `--features console` builds
// tidydeps-cli.exe, a console version for the command line.
#![cfg_attr(all(windows, not(debug_assertions), not(feature = "console")), windows_subsystem = "windows")]

mod auto;
mod cli;
mod ports;
mod rules;
mod scanner;
mod schedule;
mod storage;
mod time;
mod tools;
#[cfg(any(windows, target_os = "macos"))]
mod tray;
mod ui;
mod update;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // `tidydeps scan|clean ...` (and the older `--scan`): command line, no window.
    if cli::wants(&args) {
        std::process::exit(cli::main(&args));
    }
    // What the OS scheduler launches: one auto-clean pass, then exit.
    if args.get(1).map(String::as_str) == Some("--auto-clean") {
        auto::scheduled_entry(args.iter().any(|a| a == "--force"));
        return;
    }
    // `tidydeps <folder>...` (or dropping folders on the app icon) opens straight into a scan.
    let folders: Vec<std::path::PathBuf> = args[1..].iter().map(std::path::PathBuf::from).filter(|p| p.is_dir()).collect();
    ui::run(folders);
}
