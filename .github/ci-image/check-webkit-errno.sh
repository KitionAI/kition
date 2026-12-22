#!/usr/bin/env bash
# Runs in the kit CI image (ci-image.yml, before the image is pushed): shows that WebKit's thread
# suspend spoils errno and that libkeep-errno.so (keep-errno.c) stops it. The same pages run twice
# with slow-strtoull.c, without the library and with it, while JavaScriptCore collects garbage all the
# time (its own option), which is what suspends the threads. With it no errno may change and no shader
# may be refused, else this fails. Without it at least one change is expected; none is only a
# warning: the run proves nothing, or WebKit restores errno now and the library can go.
#
#   check-webkit-errno.sh <playwright version>
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
library=/usr/local/lib/kit-ci/libkeep-errno.so
test -f "$library"
work="$(mktemp -d)"
cp "$here/check-webkit-errno.mjs" "$work/check.mjs"
gcc -O2 -Wall -Werror -shared -fPIC -o "$work/slow.so" "$here/slow-strtoull.c" -ldl
cd "$work"
npm init -y >/dev/null
PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 npm install --silent --no-audit --no-fund "playwright@$1"

count() { grep -cE "$1" "$2" || true; }
run() { # <name> <libraries to preload>
  # Set on the script alone, which hands it to the browser.
  timeout 600 env DEBUG=pw:browser JSC_collectContinuously=1 JSC_collectContinuouslyPeriodMS=1 LD_PRELOAD="$2" node check.mjs >"$1.out" 2>"$1.log"
  loaded="$(count 'slow-strtoull: loaded' "$1.log")"
  slowed="$(count 'slow-strtoull: slowed' "$1.log")"
  suspended="$(count 'slow-strtoull: suspended' "$1.log")"
  changed="$(count 'slow-strtoull: errno changed' "$1.log")"
  refused="$(count 'integer is too large' "$1.log")"
  echo "$1: $(cat "$1.out") web_processes=$loaded integers_slowed=$slowed suspends_seen=$suspended errno_changed=$changed shaders_refused=$refused"
  grep -E 'errno changed|integer is too large|fatal error' "$1.log" | head -n 6 || true
  echo "$1: threads that parsed integers:"
  grep -oE 'slowed in .*' "$1.log" | sort | uniq -c | sort -rn | head -n 8 || true
  if [ "$loaded" -eq 0 ]; then echo "::error::$1: no web process loaded the check's library"; tail -n 40 "$1.log"; exit 1; fi
}

run without "$work/slow.so"
if [ "$changed" -eq 0 ]; then echo "::warning::WebKit $1 did not spoil errno in this run: see .github/ci-image/check-webkit-errno.sh"; fi
run with "$library:$work/slow.so"
if [ "$changed" -ne 0 ] || [ "$refused" -ne 0 ]; then echo "::error::errno still changes with $library"; exit 1; fi
