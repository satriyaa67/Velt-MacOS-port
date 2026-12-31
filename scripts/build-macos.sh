#!/usr/bin/env bash
# Builds Velt natively on macOS (pure Rust) and packages a Velt.app bundle.
#
# Usage:
#   ./scripts/build-macos.sh [--edition standard|fluent|neutral|theme-all|plus]
#                            [--profile release|debug] [--out DIR] [--dmg] [--open]
#
# Examples:
#   ./scripts/build-macos.sh                         # Velt+ (all themes + Plus), release
#   ./scripts/build-macos.sh --edition standard      # Velt Paper standard edition
#   ./scripts/build-macos.sh --edition theme-all      # Three themes + switcher, no Plus
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "This script builds the native macOS edition and must run on macOS." >&2
  exit 2
fi

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

EDITION="plus"
PROFILE="release"
OUT_BASE=""
MAKE_DMG=0
OPEN_AFTER=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --edition)
      EDITION="${2:-}"; shift 2 ;;
    --profile)
      PROFILE="${2:-}"; shift 2 ;;
    --out)
      OUT_BASE="${2:-}"; shift 2 ;;
    --dmg)
      MAKE_DMG=1; shift ;;
    --open)
      OPEN_AFTER=1; shift ;;
    -h|--help)
      sed -n '2,15p' "$0"
      exit 0 ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 2 ;;
  esac
done

FEATURES=""
case "$EDITION" in
  standard) FEATURES="" ;;
  fluent)   FEATURES="theme-fluent" ;;
  neutral)  FEATURES="theme-neutral" ;;
  theme-all) FEATURES="theme-all" ;;
  plus)     FEATURES="plus" ;;
  *)
    echo "Unsupported edition: $EDITION (use standard, fluent, neutral, theme-all, or plus)" >&2
    exit 2 ;;
esac

case "$PROFILE" in
  release|debug) ;;
  *) echo "Unsupported profile: $PROFILE" >&2; exit 2 ;;
esac

if [[ -z "$OUT_BASE" ]]; then
  OUT_BASE="$ROOT_DIR/dist/macos/$EDITION"
fi
mkdir -p "$OUT_BASE"

VERSION="$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')"

cargo_args=(build -p velt-app)
if [[ "$PROFILE" == "release" ]]; then
  cargo_args+=(--release)
fi
if [[ -n "$FEATURES" ]]; then
  cargo_args+=(--features "$FEATURES")
fi

echo "==> Building Velt ($EDITION, $PROFILE)..."
cargo "${cargo_args[@]}"

BIN_SRC="$ROOT_DIR/target/$PROFILE/velt"
if [[ ! -f "$BIN_SRC" ]]; then
  echo "Built binary not found at $BIN_SRC" >&2
  exit 1
fi

APP_DIR="$OUT_BASE/Velt.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

echo "==> Generating Velt.icns from assets/velt-icon.svg..."
WORK_ICON="$(mktemp -d)"
trap 'rm -rf "$WORK_ICON"' EXIT
MASTER_PNG="$WORK_ICON/master.png"
sips -s format png -z 1024 1024 "$ROOT_DIR/assets/velt-icon.svg" --out "$MASTER_PNG" >/dev/null

ICONSET="$WORK_ICON/Velt.iconset"
mkdir -p "$ICONSET"
for spec in \
  "16:icon_16x16.png" "32:icon_16x16@2x.png" \
  "32:icon_32x32.png" "64:icon_32x32@2x.png" \
  "128:icon_128x128.png" "256:icon_128x128@2x.png" \
  "256:icon_256x256.png" "512:icon_256x256@2x.png" \
  "512:icon_512x512.png" "1024:icon_512x512@2x.png"; do
  px="${spec%%:*}"
  name="${spec#*:}"
  sips -s format png -z "$px" "$px" "$MASTER_PNG" --out "$ICONSET/$name" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP_DIR/Contents/Resources/Velt.icns"

cp "$BIN_SRC" "$APP_DIR/Contents/MacOS/Velt"
chmod 755 "$APP_DIR/Contents/MacOS/Velt"
printf 'APPL????' > "$APP_DIR/Contents/PkgInfo"

sed -e "s|@EXECUTABLE@|Velt|g" \
    -e "s|@VERSION@|$VERSION|g" \
    -e "s|@BUNDLE_ID@|com.velt.taskmanager|g" \
    "$ROOT_DIR/packaging/macos/Info.plist.in" > "$APP_DIR/Contents/Info.plist"

plutil -lint "$APP_DIR/Contents/Info.plist" >/dev/null

echo "==> Ad-hoc code signing Velt.app..."
codesign --force --deep --sign - --timestamp=none "$APP_DIR" >/dev/null 2>&1 || \
  codesign --force --sign - --timestamp=none "$APP_DIR"

echo "Built: $APP_DIR"

if [[ "$MAKE_DMG" == "1" ]]; then
  DMG_PATH="$OUT_BASE/Velt-${VERSION}-${EDITION}-macos.dmg"
  rm -f "$DMG_PATH"
  DMG_STAGE="$WORK_ICON/dmg-stage"
  mkdir -p "$DMG_STAGE"
  cp -R "$APP_DIR" "$DMG_STAGE/Velt.app"
  ln -s /Applications "$DMG_STAGE/Applications"
  hdiutil create -volname "Velt" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DMG_PATH" >/dev/null
  echo "Built DMG: $DMG_PATH"
fi

if [[ "$OPEN_AFTER" == "1" ]]; then
  open "$APP_DIR"
fi
