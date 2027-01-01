#!/usr/bin/env bash
# Builds TidyDeps.app as one universal binary (Apple silicon + Intel), signs it
# ad hoc (no Apple Developer account, no notarization) and zips it.
#
#   scripts/build-macos.sh            # -> dist/TidyDeps.app, dist/TidyDeps-macos.zip
#
# Needs: rustup targets aarch64-apple-darwin and x86_64-apple-darwin, cargo-bundle,
# and Xcode command line tools (lipo, codesign, ditto). CI runs this on macos-latest.
set -euo pipefail
cd "$(dirname "$0")/.."

ARM=aarch64-apple-darwin
X86=x86_64-apple-darwin
BIN=tidydeps
APP_NAME=TidyDeps.app
DIST=dist

# 0. Tests, in release mode like the build that ships. Any failure stops the build (set -e).
cargo test --release --locked --target "$(rustc -vV | sed -n 's/^host: //p')"

# 1. The .app bundle (Info.plist, icon) around the arm64 binary, plus the Intel binary.
cargo bundle --release --format osx --target "$ARM"
cargo build --release --locked --target "$X86"

rm -rf "$DIST"
mkdir -p "$DIST"
cp -R "target/$ARM/release/bundle/osx/$APP_NAME" "$DIST/"
APP="$DIST/$APP_NAME"

# 2. Merge both architectures into one executable.
lipo -create -output "$APP/Contents/MacOS/$BIN" \
  "target/$ARM/release/$BIN" "target/$X86/release/$BIN"
lipo -info "$APP/Contents/MacOS/$BIN"

# 3. Ad-hoc signature. lipo drops the linker's signature, and Apple silicon
#    refuses to run unsigned code, so this step is required, not cosmetic.
codesign --force --deep -s - "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

# 4. Zip it. --norsrc --noextattr leave out extended attributes (macOS adds
#    com.apple.provenance): ditto would store them as ._ files, which a plain
#    `unzip` puts inside the bundle and so breaks the signature.
(cd "$DIST" && ditto -c -k --norsrc --noextattr --keepParent "$APP_NAME" TidyDeps-macos.zip)
echo "Built $DIST/TidyDeps-macos.zip"
