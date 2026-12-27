#!/bin/bash
# Builds "EZVIZ Live.app" with libmpv bundled and wraps it in a .dmg.
# Run on an Apple Silicon Mac with Rust and Homebrew installed.
set -euo pipefail

cd "$(dirname "$0")/../.."

[[ "$(uname -s)-$(uname -m)" == "Darwin-arm64" ]] || { echo "Run this on an Apple Silicon Mac." >&2; exit 1; }
for tool in cargo brew; do
    command -v "$tool" >/dev/null || { echo "Missing: $tool" >&2; exit 1; }
done
for formula in mpv dylibbundler cmake; do
    brew list "$formula" >/dev/null 2>&1 || brew install "$formula"
done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/macos
app="$out/EZVIZ Live.app"
dmg="$out/EZVIZ-Live-$version-arm64.dmg"

cargo build --release

rm -rf "$out"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources" "$out/icon.iconset"
cp target/release/ezviz-live "$app/Contents/MacOS/"
cp assets/fonts/OFL.txt "$app/Contents/Resources/Roboto-OFL.txt"

for size in 16 32 128 256 512; do
    sips -z $size $size packaging/macos/icon.png --out "$out/icon.iconset/icon_${size}x${size}.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) packaging/macos/icon.png --out "$out/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$out/icon.iconset" -o "$app/Contents/Resources/ezviz-live.icns"
rm -rf "$out/icon.iconset"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleName</key><string>EZVIZ Live</string>
    <key>CFBundleIdentifier</key><string>io.github.keda87.ezviz-live</string>
    <key>CFBundleExecutable</key><string>ezviz-live</string>
    <key>CFBundleIconFile</key><string>ezviz-live</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF

# The binary loads libmpv with dlopen, so it is not a link dependency: copy it in
# first, then let dylibbundler collect everything libmpv itself needs.
lib="$app/Contents/Frameworks/libmpv.2.dylib"
cp "$(brew --prefix mpv)/lib/libmpv.2.dylib" "$lib"
chmod u+w "$lib"
dylibbundler -of -cd -b -x "$lib" -d "$app/Contents/Frameworks" -p @loader_path/ -s "$(brew --prefix)/lib"
install_name_tool -id @loader_path/libmpv.2.dylib "$lib"

# dylibbundler rewrites every rpath of a library to the same value, and macOS
# 15.4+ refuses to load a library with duplicate rpaths: keep one of each.
rpaths() { otool -l "$1" | awk '$2 == "LC_RPATH" { found = 1 } found && $1 == "path" { print $2; found = 0 }'; }
for dylib in "$app/Contents/Frameworks"/*.dylib; do
    for rpath in $(rpaths "$dylib" | sort | uniq -d); do
        while rpaths "$dylib" | grep -Fx -- "$rpath" >/dev/null; do
            install_name_tool -delete_rpath "$rpath" "$dylib"
        done
        install_name_tool -add_rpath "$rpath" "$dylib"
    done
done

# Ad-hoc signature: arm64 refuses to run modified, unsigned code.
find "$app/Contents/Frameworks" -name '*.dylib' -exec codesign --force -s - {} \;
codesign --force -s - "$app"
codesign --verify --deep --strict "$app"

# Nothing may still point into Homebrew, or the app only works on this Mac.
if otool -L "$app/Contents/Frameworks"/*.dylib | grep -E "^\s+(/opt/homebrew|/usr/local)/"; then
    echo "Unbundled Homebrew dependencies found (listed above)." >&2
    exit 1
fi

mkdir "$out/dmg"
cp -R "$app" "$out/dmg/"
ln -s /Applications "$out/dmg/Applications"
hdiutil create -volname "EZVIZ Live" -srcfolder "$out/dmg" -ov -format UDZO "$dmg" >/dev/null
rm -rf "$out/dmg"

echo "Built $dmg"
echo "Test with a test pattern (no account needed): \"$app/Contents/MacOS/ezviz-live\" --mock"
echo "The log line 'loaded Libmpv' must show a path inside the app's Frameworks folder."
