//! Menu bar icon (macOS) / system tray icon (Windows) and low-disk alerts.
//! While it's on, closing the window keeps TidyDeps running here.

use crate::clean::scanner::{Volume, fmt_bytes};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// What the user picked in the tray.
pub enum Action {
    Open,
    ScanAll,
    Alerts(bool),
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    status: MenuItem,
    alerts: CheckMenuItem,
    open: MenuItem,
    scan: MenuItem,
    quit: MenuItem,
    /// When each drive was last alerted about, so it's at most once a day.
    alerted: HashMap<PathBuf, Instant>,
}

/// A drive counts as low when it's under 10% free, or under 5 GB on a drive of 64 GB or more.
pub fn is_low(v: &Volume) -> bool {
    v.total > 0 && !v.external && (v.free * 10 < v.total || (v.total >= 64 << 30 && v.free < 5 << 30))
}

fn pct_free(v: &Volume) -> u64 {
    if v.total == 0 { 0 } else { v.free * 100 / v.total }
}

fn drive_name(v: &Volume) -> String {
    if cfg!(windows) { v.mount.display().to_string().trim_end_matches('\\').to_string() } else { v.name.clone() }
}

impl Tray {
    /// Create the icon. Must run on the main thread. None if the OS refuses.
    pub fn new(alerts_on: bool) -> Option<Tray> {
        let open = MenuItem::new("Open TidyDeps", true, None);
        let scan = MenuItem::new("Scan all drives", true, None);
        let status = MenuItem::new("Checking free space…", false, None);
        let alerts = CheckMenuItem::new("Warn when a drive is almost full", true, alerts_on, None);
        let quit = MenuItem::new("Quit TidyDeps", true, None);
        let menu = Menu::with_items(&[
            &open,
            &scan,
            &PredefinedMenuItem::separator(),
            &status,
            &alerts,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .ok()?;
        let icon = TrayIconBuilder::new()
            .with_icon(load_icon()?)
            .with_tooltip("TidyDeps")
            .with_menu(Box::new(menu))
            // Windows: left click opens the app, right click shows the menu (the usual tray behaviour).
            .with_menu_on_left_click(cfg!(target_os = "macos"))
            .build()
            .ok()?;
        Some(Tray { icon, status, alerts, open, scan, quit, alerted: HashMap::new() })
    }

    /// Drain clicks since the last call.
    pub fn poll(&self) -> Vec<Action> {
        let mut out = Vec::new();
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            if e.id == *self.open.id() {
                out.push(Action::Open);
            } else if e.id == *self.scan.id() {
                out.push(Action::ScanAll);
            } else if e.id == *self.alerts.id() {
                out.push(Action::Alerts(self.alerts.is_checked()));
            } else if e.id == *self.quit.id() {
                out.push(Action::Quit);
            }
        }
        while let Ok(e) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                if cfg!(windows) {
                    out.push(Action::Open);
                }
            }
        }
        out
    }

    /// Show the fullest internal drive in the menu and tooltip, and alert about low ones.
    pub fn update_disks(&mut self, vols: &[Volume]) {
        let internal: Vec<&Volume> = vols.iter().filter(|v| v.total > 0 && !v.external).collect();
        let Some(fullest) = internal.iter().min_by_key(|v| pct_free(v)) else { return };
        let line = format!("{} · {} free ({}%)", drive_name(fullest), fmt_bytes(fullest.free), pct_free(fullest));
        self.status.set_text(&line);
        let _ = self.icon.set_tooltip(Some(format!("TidyDeps · {line}")));
        if !self.alerts.is_checked() {
            return;
        }
        for v in internal.into_iter().filter(|v| is_low(v)) {
            let recent = self.alerted.get(&v.mount).is_some_and(|t| t.elapsed() < Duration::from_secs(24 * 3600));
            if recent {
                continue;
            }
            self.alerted.insert(v.mount.clone(), Instant::now());
            notify(
                format!("{} is almost full", drive_name(v)),
                format!("Only {} free ({}%). Open TidyDeps to clear build folders and caches.", fmt_bytes(v.free), pct_free(v)),
            );
        }
    }
}

/// System notification, sent from a thread so a slow notification service can't stall the UI.
fn notify(summary: String, body: String) {
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        let _ = notify_rust::set_application("com.tidydeps.app");
        let _ = notify_rust::Notification::new().summary(&summary).body(&body).appname("TidyDeps").show();
    });
}

fn load_icon() -> Option<Icon> {
    let decoder = png::Decoder::new(std::io::Cursor::new(include_bytes!("../../assets/tray.png")));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    Icon::from_rgba(buf, info.width, info.height).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(total_gb: u64, free_gb: u64, external: bool) -> Volume {
        Volume { mount: PathBuf::from("C:\\"), name: "Local".into(), external, total: total_gb << 30, free: free_gb << 30 }
    }

    #[test]
    fn low_disk_rule() {
        assert!(is_low(&vol(500, 40, false)), "8% free");
        assert!(!is_low(&vol(500, 60, false)), "12% free");
        assert!(is_low(&vol(2000, 4, false)), "under 5 GB on a big drive");
        assert!(!is_low(&vol(32, 4, false)), "12% of a small drive is fine");
        assert!(!is_low(&vol(500, 10, true)), "external drives never alert");
    }

    #[test]
    fn icon_decodes() {
        assert!(load_icon().is_some());
    }
}
