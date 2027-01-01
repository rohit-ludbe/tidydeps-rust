//! Starts the app, its main window and the tray icon.

use super::*;

/// The main window, while it's open (the tray reopens it after it's closed).
pub(super) struct MainWindow(Option<WindowHandle<TidyDeps>>);

impl Global for MainWindow {}

/// Bring the main window forward, or open a new one if it was closed.
pub(super) fn show_main(cx: &mut App, folders: Vec<PathBuf>, scan_all: bool) {
    if let Some(h) = cx.try_global::<MainWindow>().and_then(|m| m.0) {
        let shown = h.update(cx, |view, window, cx| {
            window.activate_window();
            if scan_all && !view.scanning {
                view.page = Page::Results;
                view.scan_all(cx);
            }
        });
        if shown.is_ok() {
            cx.activate(true);
            return;
        }
    }
    let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
    let handle = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(580.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("TidyDeps".into()),
                    appears_transparent: MAC,
                    traffic_light_position: MAC.then(|| point(px(18.), px(22.))),
                }),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| {
                    cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                    let mut app = TidyDeps::new(cx);
                    if let (Some(p), Some(folder)) = (dev_page().filter(|p| p.starts_with("storage")), folders.first()) {
                        app.storage_tab_named(p.split(':').nth(1).unwrap_or_default());
                        app.analyze(folder.clone(), cx);
                    } else if !folders.is_empty() {
                        app.start_scan(folders, false, cx);
                    } else if scan_all {
                        app.scan_all(cx);
                    }
                    app
                });
                let focus = view.read(cx).focus.clone();
                window.focus(&focus, cx);
                view
            },
        );
    cx.spawn(async move |cx| match handle.await {
        Ok(h) => cx.update(|cx| cx.set_global(MainWindow(Some(h)))),
        Err(e) => eprintln!("couldn't open the window: {e}"),
    })
    .detach();
    cx.activate(true);
}

pub fn run(initial_folders: Vec<PathBuf>) {
    let app = application();
    // macOS: clicking the Dock icon with no window open brings one back.
    app.on_reopen(|cx| show_main(cx, Vec::new(), false));
    app.run(|cx: &mut App| {
        load_fonts(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new(if MAC { "cmd-q" } else { "ctrl-q" }, Quit, None)]);
        cx.set_menus(vec![Menu::new("TidyDeps").items([MenuItem::action("Quit TidyDeps", Quit)])]);

        show_main(cx, initial_folders, false);
        // With the tray on, closing the window keeps TidyDeps running there; otherwise it quits.
        let in_tray = start_tray(cx);
        // GPUI quits on Windows when the last window closes; with the tray we decide instead.
        cx.set_quit_mode(QuitMode::Explicit);
        cx.on_window_closed(move |cx, _| {
            if !in_tray {
                cx.quit();
            }
        })
        .detach();
    });
}

/// Start the menu bar / tray icon and its low-disk checks. Returns whether it's running.
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn start_tray(cx: &mut App) -> bool {
    let settings = auto::load();
    if !settings.tray {
        return false;
    }
    let Some(mut tray) = crate::system::tray::Tray::new(settings.disk_alerts) else { return false };
    cx.spawn(async move |cx| {
        // Free space is checked shortly after launch, then every 15 minutes.
        let mut next_disk_check = Instant::now() + Duration::from_secs(5);
        loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            for action in tray.poll() {
                match action {
                    crate::system::tray::Action::Open => cx.update(|cx| show_main(cx, Vec::new(), false)),
                    crate::system::tray::Action::ScanAll => cx.update(|cx| show_main(cx, Vec::new(), true)),
                    crate::system::tray::Action::Alerts(on) => {
                        let mut s = auto::load();
                        s.disk_alerts = on;
                        auto::save(&s);
                    }
                    crate::system::tray::Action::Quit => {
                        cx.update(|cx| cx.quit());
                        return;
                    }
                }
            }
            if Instant::now() >= next_disk_check {
                next_disk_check = Instant::now() + Duration::from_secs(15 * 60);
                let vols = cx.background_executor().spawn(async { scanner::volumes() }).await;
                tray.update_disks(&vols);
            }
        }
    })
    .detach();
    true
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn start_tray(_: &mut App) -> bool {
    false
}
