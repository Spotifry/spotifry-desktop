#!/usr/bin/env bash
# Usage: build-linux.sh <release binary> <out dir>. Makes <out>/Spotifry-<v>-linux-<arch>.tar.gz.
# <arch> is the CPU of this machine (x86_64 or aarch64); set ARCH to override.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$here/../.."
bin="$(realpath "$1")"; mkdir -p "$2"; out="$(realpath "$2")"
version="$(cd "$root" && sh packaging/version.sh)"
arch="${ARCH:-$(uname -m)}"; [ "$arch" != arm64 ] || arch=aarch64
name="Spotifry-$version-linux-$arch"
stage="$(mktemp -d)"; trap 'rm -rf "$stage"' EXIT
d="$stage/$name"; mkdir -p "$d"
install -m 0755 "$bin" "$d/spotifry"
install -m 0644 "$here/spotifry.desktop" "$d/spotifry.desktop"
install -m 0644 "$root/assets/app-icons/spotifry.png" "$d/spotifry.png"
install -m 0644 "$root/LICENSE" "$d/LICENSE"
cp -r "$root/licenses" "$d/licenses"
tar -C "$stage" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
echo "Built $out/$name.tar.gz"
