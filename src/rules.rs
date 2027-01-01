//! Detection rules: which folders count as regenerable build output,
//! dependency installs or caches, and how we prove it (marker files).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Dependencies,
    BuildOutput,
    Cache,
    GlobalCache,
    Installer,
    /// Docker images, build cache, containers and volumes.
    Docker,
    /// iOS simulators, Android emulators and system images.
    Emulator,
    /// Old versions of Rust, Node.js or Python toolchains.
    Toolchain,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Dependencies => "DEPS",
            Category::BuildOutput => "BUILD",
            Category::Cache => "CACHE",
            Category::GlobalCache => "GLOBAL",
            Category::Installer => "INSTALLER",
            Category::Docker => "DOCKER",
            Category::Emulator => "EMULATOR",
            Category::Toolchain => "TOOLCHAIN",
        }
    }

    /// Lives inside a project folder (as opposed to a shared cache, tool or download).
    pub fn is_project(self) -> bool {
        matches!(self, Category::Dependencies | Category::BuildOutput | Category::Cache)
    }
}

/// How safe it is to delete without thinking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Fully regenerable (install / build / cache again).
    Safe,
    /// Regenerable but worth a look (generic names like `build`, `dist`, archives).
    Review,
}

/// A rule that matches a folder *inside a project*.
pub struct ProjectRule {
    /// Folder name to match (exact), or a prefix if it ends with `*`.
    pub dir: &'static str,
    /// At least one of these must exist next to the folder (in the parent).
    /// `*.ext` matches any file with that extension. Empty = no check.
    pub sibling_any: &'static [&'static str],
    /// All of these must exist inside the folder. Empty = no check.
    pub inside_all: &'static [&'static str],
    pub ecosystem: &'static str,
    pub category: Category,
    pub risk: Risk,
}

const fn r(
    dir: &'static str,
    sibling_any: &'static [&'static str],
    ecosystem: &'static str,
    category: Category,
    risk: Risk,
) -> ProjectRule {
    ProjectRule { dir, sibling_any, inside_all: &[], ecosystem, category, risk }
}

use Category::*;
use Risk::*;

const JS: &[&str] = &["package.json"];
const DOTNET: &[&str] = &["*.csproj", "*.fsproj", "*.vbproj", "*.sln"];
const GRADLE: &[&str] = &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"];

pub static PROJECT_RULES: &[ProjectRule] = &[
    // JavaScript / TypeScript
    r("node_modules", JS, "Node.js", Dependencies, Safe),
    r("bower_components", &["bower.json"], "Bower", Dependencies, Safe),
    r(".next", JS, "Next.js", BuildOutput, Safe),
    r(".nuxt", JS, "Nuxt", BuildOutput, Safe),
    r(".output", JS, "Nuxt/Nitro", BuildOutput, Safe),
    r(".svelte-kit", JS, "SvelteKit", BuildOutput, Safe),
    r(".angular", JS, "Angular", Cache, Safe),
    r(".turbo", JS, "Turborepo", Cache, Safe),
    r(".parcel-cache", JS, "Parcel", Cache, Safe),
    r(".expo", JS, "Expo", Cache, Safe),
    r(".docusaurus", JS, "Docusaurus", Cache, Safe),
    r(".astro", JS, "Astro", Cache, Safe),
    r(".vercel", JS, "Vercel", BuildOutput, Safe),
    r(".serverless", &["serverless.yml", "serverless.ts"], "Serverless", BuildOutput, Safe),
    r("dist", JS, "JS bundle", BuildOutput, Review),
    r("out", JS, "JS export", BuildOutput, Review),
    // Rust / JVM
    r("target", &["Cargo.toml"], "Rust", BuildOutput, Safe),
    r("target", &["pom.xml"], "Maven", BuildOutput, Safe),
    r(".gradle", GRADLE, "Gradle", Cache, Safe),
    r("build", GRADLE, "Gradle/Android", BuildOutput, Safe),
    r(".cxx", GRADLE, "Android NDK", BuildOutput, Safe),
    r(".kotlin", GRADLE, "Kotlin", Cache, Safe),
    // Apple
    r("Pods", &["Podfile"], "CocoaPods", Dependencies, Safe),
    r(".build", &["Package.swift"], "SwiftPM", BuildOutput, Safe),
    r("DerivedData", &["*.xcodeproj", "*.xcworkspace"], "Xcode", BuildOutput, Safe),
    // Flutter / Dart
    r(".dart_tool", &["pubspec.yaml"], "Dart", Cache, Safe),
    r("build", &["pubspec.yaml"], "Flutter", BuildOutput, Safe),
    // Python
    r("__pycache__", &[], "Python", Cache, Safe),
    r(".pytest_cache", &[], "pytest", Cache, Safe),
    r(".mypy_cache", &[], "mypy", Cache, Safe),
    r(".ruff_cache", &[], "Ruff", Cache, Safe),
    r(".tox", &[], "tox", Dependencies, Safe),
    r(".nox", &[], "nox", Dependencies, Safe),
    ProjectRule { dir: ".venv", sibling_any: &[], inside_all: &["pyvenv.cfg"], ecosystem: "Python venv", category: Dependencies, risk: Review },
    ProjectRule { dir: "venv", sibling_any: &[], inside_all: &["pyvenv.cfg"], ecosystem: "Python venv", category: Dependencies, risk: Review },
    // .NET
    r("bin", DOTNET, ".NET", BuildOutput, Safe),
    r("obj", DOTNET, ".NET", BuildOutput, Safe),
    // PHP / Ruby / Elixir / Haskell / Elm / Zig / Go
    r("vendor", &["composer.json"], "Composer", Dependencies, Safe),
    r(".bundle", &["Gemfile"], "Bundler", Dependencies, Safe),
    r("_build", &["mix.exs"], "Elixir", BuildOutput, Safe),
    r("deps", &["mix.exs"], "Elixir", Dependencies, Safe),
    r(".stack-work", &["stack.yaml"], "Haskell", BuildOutput, Safe),
    r("dist-newstyle", &["*.cabal", "cabal.project"], "Haskell", BuildOutput, Safe),
    r("elm-stuff", &["elm.json"], "Elm", BuildOutput, Safe),
    r("zig-cache", &["build.zig"], "Zig", Cache, Safe),
    r(".zig-cache", &["build.zig"], "Zig", Cache, Safe),
    r("zig-out", &["build.zig"], "Zig", BuildOutput, Safe),
    // C / C++
    r("cmake-build-*", &["CMakeLists.txt"], "CMake", BuildOutput, Safe),
    r("CMakeFiles", &["CMakeCache.txt"], "CMake", BuildOutput, Safe),
    // Infra
    r(".terraform", &["*.tf"], "Terraform", Dependencies, Safe),
    // Game engines
    ProjectRule { dir: "Library", sibling_any: &["ProjectSettings"], inside_all: &[], ecosystem: "Unity", category: Cache, risk: Safe },
    ProjectRule { dir: "Temp", sibling_any: &["ProjectSettings"], inside_all: &[], ecosystem: "Unity", category: Cache, risk: Safe },
    r("Intermediate", &["*.uproject"], "Unreal", BuildOutput, Safe),
    r("DerivedDataCache", &["*.uproject"], "Unreal", Cache, Safe),
    r("Binaries", &["*.uproject"], "Unreal", BuildOutput, Review),
];

/// Global package-manager / toolchain caches, resolved per OS.
pub struct GlobalCache {
    pub path: PathBuf,
    pub ecosystem: &'static str,
    pub risk: Risk,
}

pub fn global_caches() -> Vec<GlobalCache> {
    let mut v = Vec::new();
    let Some(home) = dirs::home_dir() else { return v };
    let mut add = |p: PathBuf, eco: &'static str, risk: Risk| {
        if p.is_dir() {
            // Rebuilt from its parts so Windows paths don't mix slashes ("Yarn/Cache").
            v.push(GlobalCache { path: p.components().collect(), ecosystem: eco, risk });
        }
    };

    // Cross-platform, home-relative.
    for (rel, eco) in [
        (".npm/_cacache", "npm cache"),
        (".gradle/caches", "Gradle cache"),
        (".gradle/wrapper/dists", "Gradle wrappers"),
        (".m2/repository", "Maven repo"),
        (".cargo/registry", "Cargo registry"),
        (".cargo/git", "Cargo git deps"),
        (".nuget/packages", "NuGet packages"),
        ("go/pkg/mod", "Go modules"),
        (".bun/install/cache", "Bun cache"),
        (".pnpm-store", "pnpm store"),
        (".pub-cache", "Dart pub cache"),
        (".cocoapods/repos", "CocoaPods specs"),
        (".ivy2/cache", "Ivy cache"),
        (".conda/pkgs", "Conda pkgs"),
        (".composer/cache", "Composer cache"),
        (".cache/pip", "pip cache"),
        (".cache/yarn", "Yarn cache"),
        (".cache/go-build", "Go build cache"),
        (".cache/ms-playwright", "Playwright browsers"),
        (".cache/Cypress", "Cypress binaries"),
        (".cache/node-gyp", "node-gyp headers"),
    ] {
        add(home.join(rel), eco, Safe);
    }

    if cfg!(target_os = "macos") {
        let lib = home.join("Library");
        for (rel, eco, risk) in [
            ("Developer/Xcode/DerivedData", "Xcode DerivedData", Safe),
            ("Developer/Xcode/iOS DeviceSupport", "iOS DeviceSupport", Safe),
            ("Developer/Xcode/watchOS DeviceSupport", "watchOS DeviceSupport", Safe),
            ("Developer/Xcode/Archives", "Xcode Archives", Review),
            ("Developer/CoreSimulator/Caches", "Simulator caches", Safe),
            ("Caches/Yarn", "Yarn cache", Safe),
            ("Caches/pip", "pip cache", Safe),
            ("Caches/CocoaPods", "CocoaPods cache", Safe),
            ("Caches/go-build", "Go build cache", Safe),
            ("Caches/pnpm", "pnpm cache", Safe),
            ("Caches/Homebrew", "Homebrew downloads", Safe),
            ("Caches/ms-playwright", "Playwright browsers", Safe),
            ("Caches/Cypress", "Cypress binaries", Safe),
            ("Caches/electron", "Electron cache", Safe),
            ("Caches/node-gyp", "node-gyp headers", Safe),
            ("Caches/deno", "Deno cache", Safe),
            ("Caches/com.apple.dt.Xcode", "Xcode cache", Safe),
            ("pnpm/store", "pnpm store", Safe),
        ] {
            add(lib.join(rel), eco, risk);
        }
    }

    if cfg!(target_os = "windows") {
        if let Some(local) = dirs::data_local_dir() {
            for (rel, eco) in [
                ("npm-cache", "npm cache"),
                ("Yarn/Cache", "Yarn cache"),
                ("pnpm/store", "pnpm store"),
                ("pnpm-cache", "pnpm cache"),
                ("pip/Cache", "pip cache"),
                ("go-build", "Go build cache"),
                ("NuGet/v3-cache", "NuGet HTTP cache"),
                ("ms-playwright", "Playwright browsers"),
                ("Cypress/Cache", "Cypress binaries"),
                ("electron/Cache", "Electron cache"),
                ("node-gyp/Cache", "node-gyp headers"),
                ("deno", "Deno cache"),
                ("Microsoft/VisualStudio/Packages", "VS installer packages"),
            ] {
                add(local.join(rel), eco, Safe);
            }
        }
        if let Some(roaming) = dirs::data_dir() {
            add(roaming.join("npm-cache"), "npm cache", Safe);
        }
    }

    v
}

/// Installer files worth sweeping out of Downloads / Desktop.
pub const INSTALLER_EXTS: &[&str] = &["dmg", "pkg", "mpkg", "msi", "msix", "appx", "appxbundle", "exe", "iso"];

pub fn installer_dirs() -> Vec<PathBuf> {
    [dirs::download_dir(), dirs::desktop_dir()].into_iter().flatten().filter(|p| p.is_dir()).collect()
}

/// Does `name` match a rule's `dir` pattern?
pub fn name_matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => pattern == name,
    }
}

/// Check that `parent` contains at least one of `markers`.
pub fn has_any_marker(parent: &Path, markers: &[&str], parent_listing: &[String]) -> bool {
    if markers.is_empty() {
        return true;
    }
    markers.iter().any(|m| match m.strip_prefix("*.") {
        Some(ext) => parent_listing.iter().any(|n| {
            Path::new(n).extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
        }),
        None => parent.join(m).exists(),
    })
}

/// The same file or folder name? Windows and macOS ignore letter case.
fn same_name(a: &OsStr, b: &OsStr) -> bool {
    if a == b {
        return true;
    }
    if !cfg!(any(windows, target_os = "macos")) {
        return false;
    }
    let (a, b) = (a.to_string_lossy(), b.to_string_lossy());
    a.chars().flat_map(char::to_lowercase).eq(b.chars().flat_map(char::to_lowercase))
}

/// The same path, by the system's own rules for letter case.
pub fn same_path(a: &Path, b: &Path) -> bool {
    // From the end, where paths differ soonest.
    let (mut a, mut b) = (a.components().rev(), b.components().rev());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if same_name(x.as_os_str(), y.as_os_str()) => {}
            _ => return false,
        }
    }
}

/// Is `path` this folder or something inside it? Like `Path::starts_with`, but by the
/// system's own rules for letter case.
pub fn within(path: &Path, folder: &Path) -> bool {
    let mut path = path.components();
    folder.components().all(|f| path.next().is_some_and(|p| same_name(p.as_os_str(), f.as_os_str())))
}

/// Inside an installed app or its data, where a `node_modules` is part of a program that
/// needs it. Only reached when someone scans such a folder directly. The temp folder is fair game.
pub fn app_owned(path: &Path) -> bool {
    const NAMES: &[&str] = &["AppData", "Program Files", "Program Files (x86)", "ProgramData", "WindowsApps", "Applications"];
    let named = path.components().any(|c| NAMES.iter().any(|n| same_name(c.as_os_str(), OsStr::new(n))));
    let mac_library = cfg!(target_os = "macos") && dirs::home_dir().is_some_and(|h| within(path, &h.join("Library")));
    (named || mac_library) && !within(path, &std::env::temp_dir())
}

/// Directory names never worth descending into (system areas, VCS, app bundles,
/// installed-app data where a `node_modules` belongs to a running program).
pub fn skip_dir(name: &str, path: &Path) -> bool {
    const ALWAYS: &[&str] = &[
        ".git", ".hg", ".svn", "$Recycle.Bin", "$RECYCLE.BIN", "System Volume Information",
        ".Trash", ".Trashes", ".Spotlight-V100", ".fseventsd", ".DocumentRevisions-V100",
        ".TemporaryItems", "AppData", "Application Data", "steamapps", "SteamLibrary",
        "Epic Games", "WindowsApps", "Applications",
    ];
    if ALWAYS.contains(&name) {
        return true;
    }
    // System folders: only at the root of a drive (e.g. C:\Windows), not inside projects.
    const ROOT_ONLY: &[&str] = &[
        "Windows", "Program Files", "Program Files (x86)", "ProgramData", "Recovery", "PerfLogs",
        "$WinREAgent", "MSOCache", "$SysReset", "$Windows.~BT", "$Windows.~WS",
    ];
    let at_root = path.parent().is_some_and(|p| p.parent().is_none());
    if at_root && ROOT_ONLY.contains(&name) {
        return true;
    }
    // .app / .framework bundles ship their own node_modules etc.
    if name.ends_with(".app") || name.ends_with(".framework") || name.ends_with(".bundle") && name != ".bundle" {
        return true;
    }
    if cfg!(unix) {
        let s = path.to_string_lossy();
        const UNIX_SKIP: &[&str] = &[
            "/System", "/Library", "/private", "/dev", "/proc", "/sys", "/usr", "/bin", "/sbin",
            "/etc", "/var", "/opt", "/cores", "/Volumes", "/nix", "/snap", "/boot", "/run",
            // Linux mount points: drives there are listed (and scanned) on their own.
            "/media", "/mnt", "/lost+found",
        ];
        if UNIX_SKIP.contains(&s.as_ref()) {
            return true;
        }
        // ~/Library holds app containers; its dev caches are covered by global_caches().
        if let Some(home) = dirs::home_dir() {
            if path == home.join("Library") {
                return true;
            }
        }
    }
    false
}
