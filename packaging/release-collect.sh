#!/usr/bin/env bash
# release-collect.sh <stable|preview> <cargo output folder> [aarch64|x64, macOS only]
# Checks what was built and puts the packages into release/. Used by release.yml, and by
# updater-ci.yml as a rehearsal.
set -euo pipefail
channel=$1 out=$2 arch=${3:-}
app=$out/trinetra; [ "$RUNNER_OS" = Windows ] && app=$app.exe
other=stable; [ "$channel" = stable ] && other=preview
has() { grep -aq -- "$1" "$app"; }
has "/updates-$channel/latest.json" || { echo "::error::the $channel feed is not in the program"; exit 1; }
! has "/updates-$other/latest.json" || { echo "::error::the $other feed is in the program"; exit 1; }
has "This build has no update key" || { echo "::error::the updater is not in the program"; exit 1; }
! has "trinetra-update-test-control" || { echo "::error::the program contains test code"; exit 1; }
mkdir release
version=$(node -p "require('./desktop/src-tauri/tauri.conf.json').version")
case "$RUNNER_OS" in
  Windows)
    cp "$out"/bundle/nsis/*-setup.exe "$out"/bundle/nsis/*-setup.exe.sig release/
    dir="Trinetra-$version-portable"; mkdir "$dir"
    cp "$out/trinetra.exe" "$dir/"; cp packaging/windows/README-portable.txt "$dir/README.txt"
    7z a "release/Trinetra_${version}_x64-portable.zip" "$dir" > /dev/null ;;
  Linux)
    cp "$out"/bundle/deb/*.deb "$out"/bundle/appimage/*.AppImage "$out"/bundle/appimage/*.AppImage.sig release/ ;;
  macOS)
    cp "$out"/bundle/dmg/*.dmg release/
    # both architectures' archives have the same name
    cp "$out/bundle/macos/Trinetra.app.tar.gz" "release/Trinetra_${version}_$arch.app.tar.gz"
    cp "$out/bundle/macos/Trinetra.app.tar.gz.sig" "release/Trinetra_${version}_$arch.app.tar.gz.sig" ;;
esac
ls -l release
