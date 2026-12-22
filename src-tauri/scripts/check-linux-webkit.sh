#!/usr/bin/env bash
# desktop-build.yml, Linux: starts the built AppImage on a virtual display and fails unless its web
# process runs, carries libkition-keep-errno.so from inside the AppImage, and WebKit's sigaction()
# goes to it (.github/ci-image/keep-errno.c says why the app ships it).
#
#   check-linux-webkit.sh <AppImage>
set -euo pipefail
image="$(realpath "$1")"
library=libkition-keep-errno.so
work="$(mktemp -d)"
# The build machine's own copy would hide one missing from the AppImage.
sudo rm -f "/usr/lib/x86_64-linux-gnu/$library"
sudo ldconfig
chmod +x "$image"
mkdir -p "$work/home" "$work/ld"
# LD_DEBUG writes one file per process: which library each symbol was taken from.
env HOME="$work/home" XDG_DATA_HOME="$work/home/data" XDG_CONFIG_HOME="$work/home/config" XDG_CACHE_HOME="$work/home/cache" \
  APPIMAGE_EXTRACT_AND_RUN=1 LD_DEBUG=bindings LD_DEBUG_OUTPUT="$work/ld/bindings" \
  setsid xvfb-run -a dbus-run-session -- "$image" >"$work/app.log" 2>&1 &
app=$!
stop() { kill -- "-$app" 2>/dev/null || true; }
trap stop EXIT
fail() { echo "::error::$1"; tail -n 40 "$work/app.log"; exit 1; }

pid=""
for _ in $(seq 60); do
  pid="$(pgrep -f 'WebKitWebProcess' | head -n 1 || true)"
  [ -z "$pid" ] || break
  sleep 1
done
[ -n "$pid" ] || fail "the AppImage started no web process in 60 seconds"
sleep 10
[ -d "/proc/$pid" ] || fail "the web process ended by itself"
loaded="$(grep -oE "/[^ ]*$library" "/proc/$pid/maps" | sort -u || true)"
[ -n "$loaded" ] || fail "the web process does not carry $library"
bound="$(grep -hE "to [^ ]*$library .*sigaction'" "$work/ld/bindings.$pid" | grep -E 'webkit|javascriptcore' | sort -u || true)"
[ -n "$bound" ] || fail "WebKit's sigaction() does not go to $library"
echo "web process $pid carries $loaded"
echo "$bound" | head -n 4
