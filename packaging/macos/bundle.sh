#!/usr/bin/env bash
# Build an ad-hoc signed Typelessless.app. Run on macOS from anywhere in the repo.
set -euo pipefail

cd "$(dirname "$0")/../.."
VERSION="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)}"

cargo build --release

APP="dist/Typelessless.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/typelessless "$APP/Contents/MacOS/Typelessless"
cp packaging/macos/Info.plist "$APP/Contents/Info.plist"
cp assets/icon.icns "$APP/Contents/Resources/AppIcon.icns"
chmod +x "$APP/Contents/MacOS/Typelessless"

# Keep the bundle version in step with Cargo.toml.
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" "$APP/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $VERSION" "$APP/Contents/Info.plist"

# Sign the whole bundle ad-hoc. The linker only signs the Mach-O executable, so
# without this step the bundle has no resource seal and Gatekeeper rejects the
# download as "damaged" instead of showing the usual unidentified-developer
# prompt. Must be the last step: any change to the bundle breaks the seal.
xattr -cr "$APP"
codesign --force --sign - "$APP"
codesign --verify --deep --strict "$APP"

echo "bundled $APP ($VERSION)"
