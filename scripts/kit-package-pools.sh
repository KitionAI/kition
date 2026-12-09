#!/usr/bin/env bash
#
# Builds kits' npm packages in the runner pools and publishes them from the kits' own repositories
# (with npm provenance), so the 32 macOS jobs of a release (darwin-arm64 and darwin-x64 per kit) are
# not held to the five concurrent macOS jobs of one GitHub organization (docs/kits.md, 4b).
#
#   scripts/kit-package-pools.sh build [--to <owner/repo>] <kit>...
#   scripts/kit-package-pools.sh publish [--build-at-home] <kit>...
#   scripts/kit-package-pools.sh status <kit>...
#   scripts/kit-package-pools.sh wait <kit>...
#   scripts/kit-package-pools.sh dispatch --publish --no-provenance [--no-home] [--to <place>] <kit>...
#
# Every command but status and wait takes the kit's origin/main, which must also be the local main
# of <workspace>/kition-<kit>, and refuses the kit when a Package run of it is queued or running
# anywhere (the kit's own package.yml, or a pool run named `package <kit> ...`), when a place does
# not answer, or when npm has @kition/<kit>@<kit.json version> already (finish such a version by
# re-running the failed jobs of its run: gh run rerun <run> -R <repo> --failed).
#
# build: a pool's dry run of the kit (gh workflow run package.yml -R <pool> -f kit=<kit>
#   -f sha=<commit> -f publish=false; scripts/kit-package-pool.yml, copied to every pool as
#   .github/workflows/package.yml), in the least loaded pool (2 per queued or running Package run;
#   the pools in scripts/kit-ci-pools.json order on a tie), or --to <pool>. It builds, packs and
#   checks every package and publishes nothing.
# publish: once a pool's build of that commit passed (a successful run named
#   `package <kit> <sha> dry-run`; --build-at-home: none needed), the kit's own Package workflow,
#   gh workflow run package.yml -R KitionAI/kition-<kit> --ref main. It finds the pool's build,
#   checks it, and publishes it with provenance (kit-package.yml, scripts/kit-package-prebuilt.mjs);
#   without one it builds everything itself, as always.
# dispatch --publish --no-provenance: the whole run in a pool (or at home, whichever is least
#   loaded; --no-home: pools only), publishing from the pool with its NPM_TOKEN and without npm
#   provenance (npm accepts provenance only from KitionAI/kition-<kit>). Only when the owner gives up
#   provenance. `dispatch` without --publish is `build`.
#
# status prints, per kit, the newest Package run in each place; wait waits until the newest run of
# each kit is completed and exits 1 when any did not succeed.
#
# Needs an authenticated gh and npm. GIT names the git executable (default git). KITION_WORKSPACE
# overrides the folder holding the checkouts; KIT_CI_POOLS the pool list (as scripts/kit-ci.sh).

set -euo pipefail

usage() {
  sed -n '7,11p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

GIT="${GIT:-git}"
scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
workspace="${KITION_WORKSPACE:-$(cd "$scripts/../.." && pwd)}"
pools_file="${KIT_CI_POOLS:-$scripts/kit-ci-pools.json}"
poll="${KIT_CI_POLL:-60}"
HOME_ORG=KitionAI
KITS="board cad design doc film html layout motion note pdf photo scene sheet slide table vector"

[ $# -ge 2 ] || usage
command="$1"
shift
publish=false
no_provenance=0
build_at_home=0
use_home=1
to=""
kits=()
while [ $# -gt 0 ]; do
  case "$1" in
    --publish) publish=true ;;
    --no-provenance) no_provenance=1 ;;
    --build-at-home) build_at_home=1 ;;
    --no-home) use_home=0 ;;
    --to) [ $# -ge 2 ] || usage; to="$2"; shift ;;
    -*) usage ;;
    *) case " $KITS " in *" $1 "*) kits+=("$1") ;; *) echo "unknown kit $1; the kits are $KITS" >&2; exit 2 ;; esac ;;
  esac
  shift
done
[ ${#kits[@]} -gt 0 ] || usage
case "$command" in
  build) { [ "$publish" = false ] && [ "$no_provenance" = 0 ] && [ "$build_at_home" = 0 ] && [ "$use_home" = 1 ]; } || usage
    command=dispatch ;;
  dispatch)
    [ "$build_at_home" = 0 ] || usage
    if [ "$publish" = true ] && [ "$no_provenance" = 0 ]; then
      echo "dispatch --publish publishes from a pool without npm provenance: say --no-provenance, or use build then publish (with provenance)" >&2
      exit 2
    fi ;;
  publish) { [ "$publish" = false ] && [ "$no_provenance" = 0 ] && [ "$use_home" = 1 ] && [ -z "$to" ]; } || usage ;;
  status | wait) { [ "$publish" = false ] && [ "$no_provenance" = 0 ] && [ "$build_at_home" = 0 ] && [ "$use_home" = 1 ] && [ -z "$to" ]; } || usage ;;
  *) usage ;;
esac

read_pools() {
  [ "$pools_file" != none ] || return 0
  [ -f "$pools_file" ] || return 0
  node -e '
    const pools = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")).pools ?? []
    for (const pool of pools) {
      if (!/^[\w.-]+\/[\w.-]+$/.test(pool.repo ?? "")) throw new Error(`a pool needs "repo": "<owner>/<repo>", not ${JSON.stringify(pool)}`)
      console.log(pool.repo)
    }
  ' "$pools_file"
}
pools="$(read_pools)"

# Queued or running runs of <workflow> in <repo> whose name starts with <prefix> (empty: any), or
# nothing when GitHub does not answer.
active_count() {
  gh run list -R "$1" --workflow "$2" --limit 50 --json status,displayTitle \
    -q "map(select(.status != \"completed\" and (.displayTitle | startswith(\"$3\")))) | length" 2>/dev/null || true
}

# The newest Package run of <kit> in <place>: "<id> <status> <conclusion> <createdAt> <title>", or nothing.
newest_run() {
  local kit="$1" place="$2"
  if [ "$place" = "$HOME_ORG" ]; then
    gh run list -R "$HOME_ORG/kition-$kit" --workflow package.yml --limit 20 --json databaseId,status,conclusion,createdAt,displayTitle,headSha \
      -q 'sort_by(.createdAt, .databaseId) | last // empty | "\(.databaseId) \(.status) \(.conclusion) \(.createdAt) home \(.headSha)"' 2>/dev/null || true
  else
    gh run list -R "$place" --workflow package.yml --limit 50 --json databaseId,status,conclusion,createdAt,displayTitle \
      -q "map(select(.displayTitle | startswith(\"package $kit \"))) | sort_by(.createdAt, .databaseId) | last // empty | \"\\(.databaseId) \\(.status) \\(.conclusion) \\(.createdAt) \\(.displayTitle)\"" 2>/dev/null || true
  fi
}

run_url() {
  if [ "$1" = "$HOME_ORG" ]; then echo "https://github.com/$HOME_ORG/kition-$2/actions/runs/$3"; else echo "https://github.com/$1/actions/runs/$3"; fi
}

places() {
  echo "$HOME_ORG"
  [ -z "$pools" ] || echo "$pools"
}

# The guards of every command that starts a run. Sets sha and version for <kit>, or prints why
# not and returns 1.
check_kit() {
  local kit="$1" slug="$HOME_ORG/kition-$1" repo="$workspace/kition-$1" local_sha n busy npm_out
  sha="$(gh api "repos/$slug/commits/main" -q .sha 2>/dev/null || true)"
  local_sha="$("$GIT" -C "$repo" rev-parse --verify -q refs/heads/main 2>/dev/null || true)"
  if [ -z "$sha" ] || [ "$sha" != "$local_sha" ]; then
    echo "$kit: refused: origin/main is ${sha:-unknown}, local main of $repo is ${local_sha:-missing}" >&2
    return 1
  fi
  version="$(gh api "repos/$slug/contents/kit.json?ref=$sha" -q .content 2>/dev/null | base64 --decode | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>console.log(JSON.parse(s).version))' 2>/dev/null || true)"
  [ -n "$version" ] || { echo "$kit: refused: cannot read kit.json at ${sha:0:12}" >&2; return 1; }
  # Any Package run of this kit queued or running anywhere: refuse (one Package run of a kit at a time).
  busy=""
  n="$(active_count "$slug" package.yml '')"
  [ -n "$n" ] || { echo "$kit: refused: $slug did not answer" >&2; return 1; }
  [ "$n" = 0 ] || busy="$slug"
  while IFS= read -r pool; do
    [ -n "$pool" ] || continue
    n="$(active_count "$pool" package.yml "package $kit ")"
    if [ -z "$n" ]; then busy="$busy $pool(no answer)"; elif [ "$n" != 0 ]; then busy="$busy $pool"; fi
  done <<<"$pools"
  if [ -n "$busy" ]; then
    echo "$kit: refused: a Package run of $kit is queued or running (or the place did not answer): $busy" >&2
    return 1
  fi
  npm_out="$(npm view "@kition/$kit@$version" version 2>&1 || true)"
  if [ "$npm_out" = "$version" ]; then
    echo "$kit: refused: npm has @kition/$kit@$version already (finish its run with gh run rerun <run> --failed)" >&2
    return 1
  elif ! grep -q 'E404' <<<"$npm_out"; then
    echo "$kit: refused: npm did not answer for @kition/$kit@$version: $npm_out" >&2
    return 1
  fi
}

# Starts the kit's own Package workflow on main and prints its run id; warns when the run is not of <sha>.
dispatch_home() {
  local kit="$1" sha="$2" slug="$HOME_ORG/kition-$1" before run=""
  before="$(gh run list -R "$slug" --workflow package.yml --limit 20 --json databaseId -q 'map(.databaseId) | max // 0' 2>/dev/null || echo 0)"
  gh workflow run package.yml -R "$slug" --ref main >/dev/null
  for _ in $(seq 1 20); do
    run="$(gh run list -R "$slug" --workflow package.yml --limit 20 --json databaseId,headSha \
      -q "map(select(.databaseId > $before)) | sort_by(.databaseId) | last // empty | \"\\(.databaseId) \\(.headSha)\"" 2>/dev/null || true)"
    [ -n "$run" ] && break
    sleep 6
  done
  [ -n "$run" ] || { echo "$kit: dispatched at home but the run did not show up: gh run list -R $slug --workflow package.yml" >&2; return 1; }
  [ "${run#* }" = "$sha" ] || echo "$kit: WARNING: the home run builds ${run#* }, not $sha (main moved)" >&2
  echo "${run%% *}"
}

# The newest successful pool build of <kit> at <sha>: "<pool> <run>", or nothing.
pool_build() {
  local kit="$1" sha="$2" pool id
  while IFS= read -r pool; do
    [ -n "$pool" ] || continue
    id="$(gh run list -R "$pool" --workflow package.yml --status success --limit 50 --json databaseId,displayTitle \
      -q "map(select(.displayTitle == \"package $kit $sha dry-run\")) | sort_by(.databaseId) | last // empty | .databaseId" 2>/dev/null || true)"
    if [ -n "$id" ]; then echo "$pool $id"; return; fi
  done <<<"$pools"
}

lock_dispatch() {
  # One dispatcher at a time on this machine: the checks and the dispatch are one step.
  lock="${TMPDIR:-/tmp}/kit-package-pools.lock"
  mkdir "$lock" 2>/dev/null || { echo "another kit-package-pools.sh is starting runs (or $lock was left behind: remove it)" >&2; exit 2; }
  trap 'rmdir "$lock"' EXIT
}

case "$command" in
  publish)
    lock_dispatch
    failed=0
    for kit in "${kits[@]}"; do
      check_kit "$kit" || { failed=1; continue; }
      built="$(pool_build "$kit" "$sha")"
      if [ -z "$built" ] && [ "$build_at_home" = 0 ]; then
        echo "$kit: refused: no successful pool build of ${sha:0:12} (scripts/kit-package-pools.sh build $kit, then wait; or --build-at-home)" >&2
        failed=1; continue
      fi
      id="$(dispatch_home "$kit" "$sha")" || { failed=1; continue; }
      echo "$kit $version ${sha:0:12} publish at home${built:+ from the pool build $built}: run $id $(run_url "$HOME_ORG" "$kit" "$id")"
    done
    exit "$failed"
    ;;

  dispatch)
    lock_dispatch

    # macOS load per place: 2 per queued or running Package run; at home also Kition's Desktop
    # builds and kition-sdk's release (2 macOS jobs each).
    # Bash 3 (macOS): two indexed arrays, the places and their loads.
    candidates=()
    loads=()
    if [ -n "$to" ]; then
      candidates=("$to")
      loads=(0)
    else
      if [ "$publish" = true ] && [ "$use_home" = 1 ]; then
        home=0
        for name in $KITS; do
          n="$(active_count "$HOME_ORG/kition-$name" package.yml '')"
          [ -n "$n" ] || { echo "$HOME_ORG/kition-$name did not answer; refusing (try again)" >&2; exit 1; }
          home=$((home + 2 * n))
        done
        for pair in "kition publish-release.yml" "kition test-package.yml" "kition-sdk release.yml"; do
          n="$(active_count "$HOME_ORG/${pair% *}" "${pair#* }" '')"
          home=$((home + 2 * ${n:-0}))
        done
        candidates+=("$HOME_ORG")
        loads+=("$home")
        echo "load: $home macOS jobs queued or running at home ($HOME_ORG)"
      fi
      while IFS= read -r pool; do
        [ -n "$pool" ] || continue
        n="$(active_count "$pool" package.yml '')"
        if [ -z "$n" ]; then echo "load: $pool did not answer; not used" >&2; continue; fi
        candidates+=("$pool")
        loads+=($((2 * n)))
        echo "load: $((2 * n)) macOS jobs queued or running in $pool"
      done <<<"$pools"
    fi
    [ ${#candidates[@]} -gt 0 ] || { echo "no place to run (no pool answered; home takes only --publish runs)" >&2; exit 1; }

    failed=0
    for kit in "${kits[@]}"; do
      slug="$HOME_ORG/kition-$kit"
      check_kit "$kit" || { failed=1; continue; }

      # The least loaded place, home first on a tie (candidates are in that order).
      bi=0
      for i in "${!candidates[@]}"; do
        if [ "${loads[$i]}" -lt "${loads[$bi]}" ]; then bi=$i; fi
      done
      best="${candidates[$bi]}"
      mode=$([ "$publish" = true ] && echo publish || echo dry-run)

      if [ "$best" = "$HOME_ORG" ]; then
        [ "$publish" = true ] || { echo "$kit: home has no dry run; use a pool (--to <pool>)" >&2; failed=1; continue; }
        id="$(dispatch_home "$kit" "$sha")" || { failed=1; continue; }
      else
        before="$(gh run list -R "$best" --workflow package.yml --limit 20 --json databaseId -q 'map(.databaseId) | max // 0' 2>/dev/null || echo 0)"
        gh workflow run package.yml -R "$best" -f kit="$kit" -f sha="$sha" -f publish="$publish" >/dev/null
        id=""
        for _ in $(seq 1 20); do
          id="$(gh run list -R "$best" --workflow package.yml --limit 20 --json databaseId,displayTitle \
            -q "map(select(.displayTitle == \"package $kit $sha $mode\" and .databaseId > $before)) | sort_by(.databaseId) | last // empty | .databaseId" 2>/dev/null || true)"
          [ -n "$id" ] && break
          sleep 6
        done
        [ -n "$id" ] || { echo "$kit: dispatched to $best but the run did not show up: gh run list -R $best --workflow package.yml" >&2; failed=1; continue; }
      fi
      loads[$bi]=$((loads[$bi] + 2))
      echo "$kit $version ${sha:0:12} $mode: $best run $id $(run_url "$best" "$kit" "$id")"
    done
    exit "$failed"
    ;;

  status | wait)
    failed=0
    for kit in "${kits[@]}"; do
      newest="" newest_place=""
      while IFS= read -r place; do
        [ -n "$place" ] || continue
        line="$(newest_run "$kit" "$place")"
        [ -n "$line" ] || continue
        read -r id state conclusion created rest <<<"$line"
        [ "$command" = wait ] || echo "$kit: $place run $id $state ${conclusion} $created $rest $(run_url "$place" "$kit" "$id")"
        if [ -z "$newest" ] || [[ "$created" > "$(cut -d' ' -f4 <<<"$newest")" ]]; then newest="$line"; newest_place="$place"; fi
      done < <(places)
      if [ -z "$newest" ]; then echo "$kit: no Package run anywhere"; failed=1; continue; fi
      [ "$command" = wait ] || continue
      id="${newest%% *}"
      url="$(run_url "$newest_place" "$kit" "$id")"
      api_repo="$newest_place"; [ "$newest_place" = "$HOME_ORG" ] && api_repo="$HOME_ORG/kition-$kit"
      echo "$kit: waiting for $url"
      while :; do
        state="$(gh api "repos/$api_repo/actions/runs/$id" -q '"\(.status) \(.conclusion)"' 2>/dev/null || true)"
        case "$state" in
          "completed success") echo "$kit: PASSED: $url"; break ;;
          completed\ *) echo "$kit: FAILED (${state#completed }): $url"; failed=1; break ;;
        esac
        sleep "$poll"
      done
    done
    exit "$failed"
    ;;

  *) usage ;;
esac
