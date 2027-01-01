# TidyDeps

Finds regenerable developer junk (`node_modules`, Rust `target`, Xcode DerivedData, package caches,
Docker leftovers, old toolchains and installers) on every drive and clears it to the Trash.
A desktop app and a command line, written in Rust with [GPUI](https://www.gpui.rs).
Website: [clean.ufer.app](https://clean.ufer.app)

- **Careful by default.** A folder only counts when a marker file proves what it is (`node_modules`
  needs a `package.json`). Projects with uncommitted changes are never suggested.
- **Auto-clean** on a daily schedule, limited to safe items in projects you haven't touched for a while.
- **Storage** and **Ports** pages: what fills a drive, and what is listening on your machine.
- **Private.** No account, no telemetry. The app's only request to the internet is the update check
  on GitHub, which you can turn off in Settings › About.

## Install

macOS 11 or later (Apple silicon and Intel), or Linux x86-64:

```bash
curl -fsSL https://github.com/rohit-ludbe/tidydeps-rust/releases/latest/download/install.sh | bash
```

Windows, in PowerShell:

```powershell
irm https://github.com/rohit-ludbe/tidydeps-rust/releases/latest/download/install.ps1 | iex
```

Or download a file from the [latest release](https://github.com/rohit-ludbe/tidydeps-rust/releases/latest).
The macOS app is signed but not notarized, so macOS blocks the first launch of a browser download.
Allow it in **System Settings → Privacy & Security → Open Anyway**, or run
`xattr -dr com.apple.quarantine /Applications/TidyDeps.app`.

## Command line

```bash
tidydeps scan ~/code                            # list what was found
tidydeps clean ~/code --older-than 90d          # preview only
tidydeps clean ~/code --older-than 90d --yes    # clear it
tidydeps --help
```

On Windows the command is `tidydeps-cli`.

## Build

Needs a current stable [Rust](https://rustup.rs). On macOS also Xcode with its Metal toolchain
(`xcodebuild -downloadComponent MetalToolchain`); on Linux the packages listed in
[release.yml](.github/workflows/release.yml).

```bash
cargo run                      # debug build
cargo test
scripts/build-macos.sh         # tests, then a universal dist/TidyDeps-macos.zip (needs cargo-bundle)
scripts/build-windows.ps1      # tests, then dist\TidyDeps.exe and dist\tidydeps-cli.exe
```

## Release

1. Set `version` in `Cargo.toml` and commit.
2. Push a matching tag: `git tag v1.2.3 && git push origin v1.2.3`.

[release.yml](.github/workflows/release.yml) tests and builds all three platforms and publishes a GitHub
Release. Installed apps see it the next time they open. No secrets to set up: in a fork, change
`repository` in `Cargo.toml` and the address in the two install scripts.

## Project layout

| Path | What it holds |
|---|---|
| `src/clean/` | Detection rules, the scanner, tool caches (Docker, simulators, toolchains), auto-clean |
| `src/inspect/` | Drive usage and listening ports |
| `src/system/` | OS scheduler, tray icon, updates, clock |
| `src/ui/` | The app's window, one file per page or part |
| `src/cli.rs` | The command line |
| `tests/` | Tests that run the built program |
| `scripts/` | Build scripts and the two installers |
| `packaging/`, `assets/` | Linux menu entry, icons and fonts |

## License

[MIT](LICENSE). The bundled fonts, Geist and Geist Mono, are under the
[SIL Open Font License](assets/fonts).
