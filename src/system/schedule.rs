//! Registers `tidydeps --auto-clean` with the operating system's own scheduler,
//! so cleaning happens with the app closed and nothing stays resident:
//! - Windows: a per-user Task Scheduler task (daily, catches up after sleep/shutdown),
//! - macOS: a LaunchAgent in ~/Library/LaunchAgents (daily + at login),
//! - Linux: a systemd user timer (daily, persistent).

use std::path::PathBuf;
use std::process::Command;

pub const RUN_TIME: &str = "12:00";

/// Plain-language steps shown in the app for the current OS.
pub fn how_it_works() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        &[
            "Turning this on adds a task named \u{201c}TidyDeps Auto-clean\u{201d} to Windows Task Scheduler.",
            "It runs every day at 12:00 with the app closed. If the PC was off, it runs as soon as it's back on.",
            "Each run takes one quick scan, clears what matches your rules, then exits. Nothing stays running.",
            "To check or remove it by hand: open Task Scheduler \u{2192} Task Scheduler Library \u{2192} TidyDeps Auto-clean.",
        ]
    } else if cfg!(target_os = "macos") {
        &[
            "Turning this on adds a LaunchAgent (com.tidydeps.autoclean) to ~/Library/LaunchAgents.",
            "macOS runs it every day at 12:00 and at login, with the app closed. Missed runs happen after wake.",
            "Each run takes one quick scan, clears what matches your rules, then exits. Nothing stays running.",
            "Give TidyDeps Full Disk Access (System Settings \u{2192} Privacy & Security) so it can reach every folder.",
            "It appears under System Settings \u{2192} General \u{2192} Login Items \u{2192} Allow in the Background.",
        ]
    } else {
        &[
            "Turning this on adds a systemd user timer (tidydeps-autoclean.timer).",
            "It runs daily with the app closed; missed runs happen at next boot.",
            "Check it with: systemctl --user list-timers",
        ]
    }
}

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let out = quiet(cmd).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if msg.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { msg })
    }
}

// ---------------- Windows ----------------
#[cfg(windows)]
const TASK: &str = "TidyDeps Auto-clean";

#[cfg(windows)]
pub fn install() -> Result<(), String> {
    let exe = exe()?.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>TidyDeps: clears unused build output and dependency folders.</Description></RegistrationInfo>
  <Triggers>
    <CalendarTrigger>
      <StartBoundary>2026-01-01T{RUN_TIME}:00</StartBoundary>
      <Enabled>true</Enabled>
      <ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>
    </CalendarTrigger>
  </Triggers>
  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <Enabled>true</Enabled>
    <ExecutionTimeLimit>PT2H</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>--auto-clean</Arguments></Exec></Actions>
</Task>
"#
    );
    // Task Scheduler wants UTF-16 LE with a BOM.
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let file = std::env::temp_dir().join("tidydeps-task.xml");
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    let r = run(Command::new("schtasks").args(["/Create", "/TN", TASK, "/F", "/XML"]).arg(&file));
    let _ = std::fs::remove_file(&file);
    r
}

#[cfg(windows)]
pub fn uninstall() -> Result<(), String> {
    if !is_installed() {
        return Ok(());
    }
    run(Command::new("schtasks").args(["/Delete", "/TN", TASK, "/F"]))
}

#[cfg(windows)]
pub fn is_installed() -> bool {
    quiet(Command::new("schtasks").args(["/Query", "/TN", TASK])).output().is_ok_and(|o| o.status.success())
}

// ---------------- macOS ----------------
#[cfg(target_os = "macos")]
const LABEL: &str = "com.tidydeps.autoclean";

#[cfg(target_os = "macos")]
fn plist_path() -> Result<PathBuf, String> {
    Ok(dirs::home_dir().ok_or("no home folder")?.join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
}

#[cfg(target_os = "macos")]
pub fn install() -> Result<(), String> {
    let exe = exe()?.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
    let (h, m) = RUN_TIME.split_once(':').unwrap_or(("12", "00"));
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array><string>{exe}</string><string>--auto-clean</string></array>
  <key>StartCalendarInterval</key><dict><key>Hour</key><integer>{h}</integer><key>Minute</key><integer>{m}</integer></dict>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Background</string>
  <key>LowPriorityIO</key><true/>
  <key>Nice</key><integer>10</integer>
</dict>
</plist>
"#,
        h = h.trim_start_matches('0').parse::<u32>().unwrap_or(0),
        m = m.trim_start_matches('0').parse::<u32>().unwrap_or(0),
    );
    let path = plist_path()?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let _ = run(Command::new("launchctl").arg("unload").arg(&path));
    std::fs::write(&path, plist).map_err(|e| e.to_string())?;
    run(Command::new("launchctl").args(["load", "-w"]).arg(&path))
}

#[cfg(target_os = "macos")]
pub fn uninstall() -> Result<(), String> {
    let path = plist_path()?;
    if path.exists() {
        let _ = run(Command::new("launchctl").args(["unload", "-w"]).arg(&path));
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn is_installed() -> bool {
    plist_path().is_ok_and(|p| p.exists())
}

// ---------------- Linux / other unix ----------------
#[cfg(all(unix, not(target_os = "macos")))]
fn unit_dir() -> Result<PathBuf, String> {
    Ok(dirs::config_dir().ok_or("no config folder")?.join("systemd/user"))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn install() -> Result<(), String> {
    let d = unit_dir()?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let service = format!(
        "[Unit]\nDescription=TidyDeps auto-clean\n\n[Service]\nType=oneshot\nNice=10\nExecStart=\"{}\" --auto-clean\n",
        exe()?.display()
    );
    let timer = format!(
        "[Unit]\nDescription=Daily TidyDeps auto-clean\n\n[Timer]\nOnCalendar=*-*-* {RUN_TIME}:00\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n"
    );
    std::fs::write(d.join("tidydeps-autoclean.service"), service).map_err(|e| e.to_string())?;
    std::fs::write(d.join("tidydeps-autoclean.timer"), timer).map_err(|e| e.to_string())?;
    run(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
    run(Command::new("systemctl").args(["--user", "enable", "--now", "tidydeps-autoclean.timer"]))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn uninstall() -> Result<(), String> {
    let _ = run(Command::new("systemctl").args(["--user", "disable", "--now", "tidydeps-autoclean.timer"]));
    let d = unit_dir()?;
    let _ = std::fs::remove_file(d.join("tidydeps-autoclean.service"));
    let _ = std::fs::remove_file(d.join("tidydeps-autoclean.timer"));
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn is_installed() -> bool {
    unit_dir().is_ok_and(|d| d.join("tidydeps-autoclean.timer").exists())
}
