#!/usr/bin/env bash
# Runs in the kit CI image (ci-image.yml, before the image is pushed). It fails unless
# libkeep-errno.so (keep-errno.c) stops a signal handler from spoiling errno in a program that is
# spoiled without it, and WebKit still draws pages with it.
#
#   check-keep-errno.sh <playwright version>
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
library=/usr/local/lib/kit-ci/libkeep-errno.so
work="$(mktemp -d)"
cp "$here/check-keep-errno.mjs" "$work/check.mjs"
cd "$work"

# The library acts in programs named like WebKit's web process only.
gcc -O2 -Wall -Werror -o CheckWebProcess "$here/check-keep-errno.c" -pthread
without="$(./CheckWebProcess)"
with="$(LD_PRELOAD="$library" ./CheckWebProcess 2>with.log)"
echo "without the library: $without"
echo "with the library:    $with"
tail -n 1 with.log
[[ "$without" != *" refused=0" ]] || { echo "::error::the check did not spoil errno, so it proves nothing"; exit 1; }
[[ "$with" == *" refused=0" && "$with" != "signals=0 "* ]] || { echo "::error::errno is still spoiled with $library"; exit 1; }

npm init -y >/dev/null
PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 npm install --silent --no-audit --no-fund "playwright@$1"
timeout 300 env DEBUG=pw:browser LD_PRELOAD="$library" node check.mjs 2>webkit.log || { tail -n 40 webkit.log; exit 1; }
if grep -E 'object .* cannot be preloaded' webkit.log; then exit 1; fi
echo "signals WebKit handled that changed errno:"
grep -oE 'keep-errno: .*' webkit.log | sort | uniq -c | head -n 20 || true
