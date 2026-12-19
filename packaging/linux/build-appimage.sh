#!/usr/bin/env bash
# Usage: build-appimage.sh <release binary> <out dir>. Makes <out>/Spotifry-<v>-<arch>.AppImage.
# <arch> is the CPU of this machine (x86_64 or aarch64); set ARCH to override.
# Needs curl, sha256sum and squashfs-tools (mksquashfs, which appimagetool calls).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$here/../.."
bin="$(realpath "$1")"; mkdir -p "$2"; out="$(realpath "$2")"
arch="${ARCH:-$(uname -m)}"; [ "$arch" != arm64 ] || arch=aarch64
version="$(cd "$root" && sh packaging/version.sh)"
dir="$out/AppDir"
rm -rf "$dir"; mkdir -p "$dir/usr/bin"
install -m 0755 "$bin" "$dir/usr/bin/spotifry"
cat > "$dir/AppRun" <<'RUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/spotifry" "$@"
RUN
chmod +x "$dir/AppRun"
cp "$here/spotifry.desktop" "$dir/spotifry.desktop"
cp "$root/assets/app-icons/spotifry.png" "$dir/spotifry.png"
cp "$root/assets/app-icons/spotifry.png" "$dir/.DirIcon"

# fixed releases of the tool and of the runtime it puts in front of the app, checked before use
cache="${APPIMAGETOOL_CACHE:-$out/tools}"; mkdir -p "$cache"
tool="$cache/appimagetool-1.9.1-$arch.AppImage"
runtime="$cache/runtime-20251108-$arch"
[ -f "$tool" ] || curl -L --fail -o "$tool" "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-$arch.AppImage"
[ -f "$runtime" ] || curl -L --fail -o "$runtime" "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$arch"
case "$arch" in
x86_64) tool_sum=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0; runtime_sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
aarch64) tool_sum=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158; runtime_sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
*) echo "no AppImage tools pinned for $arch"; exit 1 ;;
esac
sha256sum -c - > /dev/null <<SUMS || { echo "appimagetool or its runtime is not the expected file"; rm -f "$tool" "$runtime"; exit 1; }
$tool_sum  $tool
$runtime_sum  $runtime
SUMS
chmod +x "$tool"
# --appimage-extract-and-run: works without FUSE; zstd at its strongest with 1 MB blocks packs tighter than the default
ARCH=$arch "$tool" --appimage-extract-and-run --runtime-file "$runtime" --mksquashfs-opt -b --mksquashfs-opt 1M --mksquashfs-opt -Xcompression-level --mksquashfs-opt 19 "$dir" "$out/Spotifry-$version-$arch.AppImage"
rm -rf "$dir"
echo "Built $out/Spotifry-$version-$arch.AppImage"
