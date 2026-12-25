#!/usr/bin/env bash
# Construit dist/Ferrite.app (binaire release optimisé, Info.plist, icône,
# signature ad hoc) ainsi que les binaires ferrite-server et ferrite dans dist/.
#
#   scripts/bundle-macos.sh            # release (LTO, le plus rapide)
#   PROFILE=debug scripts/bundle-macos.sh   # compilation rapide pour tester
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${PROFILE:-release}"
DIST="$ROOT/dist"
APP="$DIST/Ferrite.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"

cd "$ROOT"
if [ "$PROFILE" = "release" ]; then
  cargo build --release -p ferrite-app -p ferrite-server -p ferrite-cli
  TARGET_DIR="$ROOT/target/release"
else
  cargo build -p ferrite-app -p ferrite-server -p ferrite-cli
  TARGET_DIR="$ROOT/target/debug"
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$TARGET_DIR/ferrite-app" "$APP/Contents/MacOS/Ferrite"
cp "$TARGET_DIR/ferrite-server" "$DIST/ferrite-server"
cp "$TARGET_DIR/ferrite" "$DIST/ferrite"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Ferrite</string>
  <key>CFBundleDisplayName</key><string>Ferrite</string>
  <key>CFBundleIdentifier</key><string>fr.ferrite.app</string>
  <key>CFBundleExecutable</key><string>Ferrite</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleIconFile</key><string>Ferrite</string>
  <key>CFBundleDevelopmentRegion</key><string>fr</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key><string>Ferrite — MIT OR Apache-2.0</string>
</dict>
</plist>
PLIST

# Icône : un dossier bleu stylisé généré à la volée (aucun fichier binaire dans le dépôt).
ICON_SRC="$DIST/.icon.png"
if /usr/bin/python3 - "$ICON_SRC" <<'PY' 2>/dev/null
import struct, sys, zlib
S = 1024
def px(x, y):
    # fond arrondi sombre
    r = 220
    cx, cy = min(max(x, r), S - r), min(max(y, r), S - r)
    if (x - cx) ** 2 + (y - cy) ** 2 > r * r:
        return (0, 0, 0, 0)
    t = y / S
    bg = (int(28 + 20 * t), int(32 + 24 * t), int(48 + 40 * t), 255)
    # dossier
    if 300 <= y <= 360 and 200 <= x <= 470:
        return (60, 140, 235, 255)
    if 340 <= y <= 780 and 200 <= x <= 824:
        k = (y - 340) / 440
        return (int(84 - 30 * k), int(166 - 40 * k), int(247 - 30 * k), 255)
    return bg
rows = b"".join(b"\x00" + b"".join(struct.pack("4B", *px(x, y)) for x in range(S)) for y in range(S))
def chunk(t, d):
    return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", S, S, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b"")
open(sys.argv[1], "wb").write(png)
PY
then
  ICONSET="$DIST/Ferrite.iconset"
  rm -rf "$ICONSET" && mkdir -p "$ICONSET"
  for s in 16 32 128 256 512; do
    sips -z $s $s "$ICON_SRC" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) "$ICON_SRC" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Ferrite.icns" || true
  rm -rf "$ICONSET" "$ICON_SRC"
fi

# Signature ad hoc : l'app se lance localement sans avertissement « endommagée ».
codesign --force --deep --sign - "$APP" >/dev/null
codesign --force --sign - "$DIST/ferrite-server" "$DIST/ferrite" >/dev/null

echo "✔ $APP"
echo "✔ $DIST/ferrite-server"
echo "✔ $DIST/ferrite"
du -sh "$APP" | awk '{print "  taille de l’app : " $1}'
