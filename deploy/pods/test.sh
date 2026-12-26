#!/bin/bash
# Runs all tests of the backend against a finished image: bash deploy/pods/test.sh IMAGE [--quick]
#
# It ends with 0 only if every test ran and passed. A missing file, no image, or a test that checked nothing is a
# failure. The deploy workflow calls it before anything goes live, always without --quick: that leaves out what the
# API test only sees by waiting.
set -euo pipefail
cd "$(dirname "$0")/../.."

image="${1:-}"
[ -n "$image" ] || { echo "FAILED: which image? bash deploy/pods/test.sh IMAGE"; exit 1; }
docker image inspect "$image" >/dev/null || { echo "FAILED: there is no image $image here"; exit 1; }

quick="${2:-}"
case "$quick" in "" | --quick) ;; *) echo "FAILED: I don't know $quick"; exit 1 ;; esac

# These versions of the `browser` command must keep working: people have them installed. They come from npm.
[ -n "$quick" ] || export RELEASED_CLI="${RELEASED_CLI-3.2.0 3.1.0}"

lines=$(mktemp)
trap 'rm -f "$lines"' EXIT
results="" failed=""
# NAME CHECKS SCRIPT [MORE]: it must pass, and print at least so many lines that start with "ok". A failure does not
# hide the results of the others.
run() {
    name="$1" wanted="$2" script="$3"
    shift 3
    printf '\n== %s\n' "$name"
    result=passed
    if [ ! -s "deploy/pods/$script" ]; then
        result="FAILED, because deploy/pods/$script is missing"
    elif ! bash "deploy/pods/$script" "$image" "$@" 2>&1 | tee "$lines"; then
        result=FAILED
    elif [ "$(grep -c '^ok ' "$lines")" -lt "$wanted" ]; then
        result="FAILED, because it checked less than $wanted things"
    fi
    [ "$result" = passed ] || failed=1
    results="$results$name: $result"$'\n'
}

# shellcheck disable=SC2086 # nothing, or one word
run "One copy" 7 two-copies.sh one
run "API" 400 api-test.sh $quick
needed="$failed"
run "Two copies" 5 two-copies.sh two
if grep -q '^update: stop_first' deploy/pod.yaml; then
    # Two copies never run together then, so this result is only reported.
    failed="$needed"
    results="${results}Two copies are not needed while deploy/pod.yaml says update: stop_first."$'\n'
fi
printf '\n== Results\n%s' "$results"
[ -z "$failed" ] || { echo "The tests FAILED."; exit 1; }
echo "All needed tests passed${quick:+, but only the quick ones}."
