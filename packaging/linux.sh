#!/usr/bin/env bash
# Makes dist/Jirst-linux-x64.AppImage. Usage: packaging/linux.sh target/release/jirst
set -euo pipefail
program=$(realpath "$1")
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
get() { # address, sha256, file
  curl -sSfL "$1" -o "$3"
  echo "$2  $3" | sha256sum --check --quiet
}
releases=https://github.com/AppImage
get $releases/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
  ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 "$work/tool"
get $releases/type2-runtime/releases/download/20251108/runtime-x86_64 \
  2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d "$work/runtime"
chmod +x "$work/tool"
dir="$work/Jirst.AppDir"
mkdir -p "$dir/usr/bin" dist
cp "$program" "$dir/usr/bin/jirst"
cp packaging/jirst.desktop "$dir/"
cp crates/app/assets/logo.svg "$dir/jirst.svg"
ln -s jirst.svg "$dir/.DirIcon"
ln -s usr/bin/jirst "$dir/AppRun"
# Without FUSE, because a build computer often has none.
ARCH=x86_64 "$work/tool" --appimage-extract-and-run --no-appstream --runtime-file "$work/runtime" \
  "$dir" dist/Jirst-linux-x64.AppImage
