//! Names, dates and numbers as shown on screen.

use super::*;

pub(super) fn trash_name() -> &'static str {
    if MAC { "Trash" } else { "Recycle Bin" }
}

pub(super) fn file_manager() -> &'static str {
    if MAC { "Finder" } else if cfg!(windows) { "Explorer" } else { "file manager" }
}

pub(super) fn cat_name(cat: Category) -> &'static str {
    match cat {
        Category::Dependencies => "Dependencies",
        Category::BuildOutput => "Build output",
        Category::Cache => "Project cache",
        Category::GlobalCache => "Package cache",
        Category::Installer => "Installer",
        Category::Docker => "Docker",
        Category::Emulator => "Simulators and emulators",
        Category::Toolchain => "Old toolchains",
    }
}

/// What brings a folder back after it's cleared.
pub(super) fn regen(it: &Item) -> &'static str {
    match it.category {
        Category::GlobalCache => return "refills on next install",
        Category::Installer => return "download it again",
        Category::Docker => return "pulled or built again when needed",
        Category::Emulator => return "create it again when needed",
        Category::Toolchain => return "install that version again",
        _ => {}
    }
    match it.label.as_str() {
        "node_modules" => "npm install",
        "target" if it.ecosystem == "Rust" => "cargo build",
        "target" => "mvn package",
        ".next" => "next build",
        ".nuxt" => "nuxt build",
        "dist" | "build" if it.ecosystem.contains("JS") || it.ecosystem.contains("Node") => "npm run build",
        "build" | ".gradle" => "gradle build",
        "__pycache__" | ".pytest_cache" | ".mypy_cache" => "automatic",
        ".venv" | "venv" => "python -m venv",
        "bin" | "obj" => "dotnet build",
        "Pods" => "pod install",
        "DerivedData" | ".build" => "build in Xcode",
        "vendor" => "composer install",
        ".dart_tool" => "flutter pub get",
        "Library" | "Temp" => "reopen in Unity",
        "Intermediate" | "Saved" | "DerivedDataCache" => "reopen in Unreal",
        _ => "rebuild the project",
    }
}

pub(super) fn ago(days: Option<u64>) -> String {
    match days {
        None => String::new(),
        Some(0) => "used today".into(),
        Some(1) => "used yesterday".into(),
        Some(d) if d < 60 => format!("idle {d} days"),
        Some(d) if d < 730 => format!("idle {} months", d / 30),
        Some(d) => format!("idle {} years", d / 365),
    }
}

pub(super) fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub(super) fn fmt_date(t: u64) -> String {
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (y, m, d, h, mi, _) = time::civil(t);
    format!("{} {d}, {y} · {h:02}:{mi:02} UTC", M[(m as usize).saturating_sub(1).min(11)])
}
