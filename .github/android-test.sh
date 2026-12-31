#!/usr/bin/env bash
# Cargo runner for the two test binaries on a disposable Android emulator.
set -euo pipefail

binary=$1
shift
dir=/data/local/tmp/ytmusic-tests
adb -e shell mkdir -p "$dir"
adb -e push "$binary" "$dir/test"
adb -e shell chmod 700 "$dir/test"
adb -e shell "cd $dir && TMPDIR=$dir ./test" "$@"
