#!/usr/bin/env bash
# Prints the folder of a CMake that can build speech recognition: the one that
# is installed, else a pinned copy downloaded once into target/tools.
#
#   PATH="$(scripts/cmake.sh):$PATH" cargo build -p dragent --features local-speech
set -euo pipefail

VERSION=3.31.6
if found="$(command -v cmake)"; then
  dirname "$found"
  exit 0
fi

case "$(uname -s)-$(uname -m)" in
  Darwin-*)
    name=macos-universal inside=CMake.app/Contents/bin
    sum=330b9514f5112e5ed4fb08b8b05803b776fd9b539a6ae12927d14dcc0ee2ba8d ;;
  Linux-x86_64)
    name=linux-x86_64 inside=bin
    sum=5a1133ff103c71eb5120e2cc3de922733e7d8a26a98ae716397e8676adb367bf ;;
  Linux-aarch64)
    name=linux-aarch64 inside=bin
    sum=b4cc788d63112b2749b40627e719eb5d3b8ed8f00c36d77189f4019cfe64bc9e ;;
  *)
    echo "Install CMake to build Dragent: https://cmake.org/download" >&2
    exit 1 ;;
esac

tools="$(cd "$(dirname "$0")/.." && pwd)/target/tools"
folder="$tools/cmake-$VERSION-$name"
if [[ ! -x "$folder/$inside/cmake" ]]; then
  echo "Getting CMake $VERSION, once ..." >&2
  mkdir -p "$tools"
  work="$(mktemp -d "$tools/cmake.XXXXXX")"
  trap 'rm -rf "$work"' EXIT
  curl -fsSL --retry 8 --retry-delay 15 --retry-all-errors -o "$work/cmake.tar.gz" \
    "https://github.com/Kitware/CMake/releases/download/v$VERSION/cmake-$VERSION-$name.tar.gz"
  if command -v sha256sum >/dev/null; then
    got="$(sha256sum "$work/cmake.tar.gz" | cut -d' ' -f1)"
  else
    got="$(shasum -a 256 "$work/cmake.tar.gz" | cut -d' ' -f1)"
  fi
  if [[ "$got" != "$sum" ]]; then
    echo "The downloaded CMake is not the expected one." >&2
    exit 1
  fi
  tar -xzf "$work/cmake.tar.gz" -C "$work"
  rm -rf "$folder"
  mv "$work/cmake-$VERSION-$name" "$folder"
fi
echo "$folder/$inside"
