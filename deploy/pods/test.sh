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

lines=$(mktemp)
trap 'rm -f "$lines"' EXIT
# SCRIPT CHECKS [MORE]: it must pass, and print at least so many lines that start with "ok".
passes() {
    echo "== $1"
    [ -s "deploy/pods/$1" ] || { echo "FAILED: deploy/pods/$1 is missing"; exit 1; }
    # shellcheck disable=SC2086 # nothing, or one word
    bash "deploy/pods/$1" "$image" ${3:-} 2>&1 | tee "$lines" || { echo "FAILED: $1"; exit 1; }
    count=$(grep -c '^ok ' "$lines" || true)
    [ "$count" -ge "$2" ] || { echo "FAILED: $1 passed only $count checks, and at least $2 are expected"; exit 1; }
}

passes two-copies.sh 7
passes api-test.sh 100 "$quick"
echo "All tests passed${quick:+, but only the quick ones}."
