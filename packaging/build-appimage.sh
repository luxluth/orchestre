#!/usr/bin/env bash
# Builds build/orchestre-<version>-linux-<arch>.AppImage for the host arch
# (x86_64 or aarch64).
# Pass --no-build to package an existing target/release/orchestre
# (e.g. one compiled in an older-glibc container).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

build=build
tools="$build/tools"
appdir="$build/AppDir"
arch="$(uname -m)"
version="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n1)"

if [[ "${1:-}" != "--no-build" ]]; then
  cargo build --release
fi
[[ -x target/release/orchestre ]] || { echo "target/release/orchestre not found" >&2; exit 1; }

mkdir -p "$tools"
for tool in linuxdeploy/linuxdeploy linuxdeploy/linuxdeploy-plugin-appimage; do
  name="$(basename "$tool")-$arch.AppImage"
  if [[ ! -x "$tools/$name" ]]; then
    curl -fL --progress-bar -o "$tools/$name" \
      "https://github.com/$tool/releases/download/continuous/$name"
    chmod +x "$tools/$name"
  fi
done

rm -rf "$appdir" "$build/icons"

icon_args=()
for f in 16x16 32x32 48x48 32x32@2x 128x128 128x128@2x 256x256@2x; do
  mkdir -p "$build/icons/$f"
  cp "assets/icons/$f.png" "$build/icons/$f/orchestre.png"
  icon_args+=(--icon-file "$build/icons/$f/orchestre.png")
done

install -Dm644 assets/icons/icon-symbolic.svg \
  "$appdir/usr/share/icons/hicolor/symbolic/apps/orchestre-symbolic.svg"

export OUTPUT="$build/orchestre-$version-linux-$arch.AppImage"
# Lets the linuxdeploy AppImages run where FUSE is unavailable (containers, CI).
export APPIMAGE_EXTRACT_AND_RUN=1
export PATH="$root/$tools:$PATH"

"linuxdeploy-$arch.AppImage" \
  --appdir "$appdir" \
  --executable target/release/orchestre \
  --desktop-file packaging/orchestre.desktop \
  "${icon_args[@]}" \
  --output appimage

echo "Built $OUTPUT"
