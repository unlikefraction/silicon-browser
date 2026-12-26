#!/bin/bash
# Proves that Browser runs as two copies: bash deploy/pods/two-copies.sh [IMAGE]
#
# Without IMAGE it builds one first. It needs only Docker and uses no port of this computer. Postgres, the
# stand-ins for the outside services, both copies and the checks share one network of their own, because the
# server takes plain http only from 127.0.0.1. Everything is removed at the end, also after a failure.
set -euo pipefail
cd "$(dirname "$0")/../.."

run="tos-browser-two-copies-$$"
image="${1:-}"
cleanup() {
    result=$?
    if [ "$result" -ne 0 ]; then
        for name in copy-1 copy-2; do
            echo "--- last lines of $name"; docker logs --tail 15 "$run-$name" 2>&1 || true
        done
    fi
    docker rm --force --volumes "$run-copy-1" "$run-copy-2" "$run-checks" "$run-stand-ins" "$run-postgres" >/dev/null 2>&1 || true
    docker network rm "$run" >/dev/null 2>&1 || true
    exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

if [ -z "$image" ]; then
    image=tos-browser-pod
    docker build --quiet --tag "$image" . >/dev/null
fi

# No way out to the internet: a wrong setting must fail here, and not ask a real service.
docker network create --internal "$run" >/dev/null
docker run --detach --name "$run-postgres" --network "$run" --env POSTGRES_PASSWORD=test --env POSTGRES_DB=browser \
    postgres:17-alpine >/dev/null
for name in stand-ins two-copies; do
    [ "$name" = stand-ins ] && container="$run-stand-ins" || container="$run-checks"
    [ "$name" = stand-ins ] && command="python3 -u /stand-ins.py" || command="sleep 3600"
    # shellcheck disable=SC2086
    docker create --init --name "$container" --network "container:$run-postgres" python:3.13-alpine $command >/dev/null
    docker cp "deploy/pods/$name.py" "$container:/$name.py" >/dev/null
    docker start "$container" >/dev/null
done
# Shows what a command said only if it failed.
quiet() { said=$("$@" 2>&1) || { echo "FAILED: $1 $2"; echo "$said" | tail -15; exit 1; }; }
check() { docker exec "$run-checks" python3 -u /two-copies.py "$@"; }

# Invented values. The key encrypts what this test writes, and is gone with it.
settings=(
    --env SB_DATABASE_URL=postgres://postgres:test@127.0.0.1:5432/browser
    --env SB_ENCRYPTION_KEY=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff
    --env SILICON_BROWSER_URL=http://127.0.0.1:3000
    --env SILICON_BROWSER_BACKEND_URL=http://127.0.0.1:8081
    --env SILICON_ACCOUNTS_BACKEND_URL=http://127.0.0.1:9101
    --env ACCOUNTS_APP_SECRET=sa_app_stand-in --env ACCOUNTS_WEBHOOK_SECRET=whsec_stand-in
    --env BROWSER_USE_API_URL=http://127.0.0.1:9102 --env BROWSER_USE_API_KEY=stand-in
    --env TINYFISH_SEARCH_URL=http://127.0.0.1:9103/search --env TINYFISH_FETCH_URL=http://127.0.0.1:9103/fetch
    --env TINYFISH_API_KEYS=stand-in
    --env SB_STOP_SECONDS=170
    --env SB_RECORDINGS_BUCKET=recordings --env SB_RECORDINGS_COMPRESSOR=compressor
    --env AWS_ENDPOINT_URL_S3=http://127.0.0.1:9104 --env AWS_ENDPOINT_URL_LAMBDA=http://127.0.0.1:9105
    --env AWS_ACCESS_KEY_ID=stand-in --env AWS_SECRET_ACCESS_KEY=stand-in
)
# As a pod: nothing can be written except /tmp, not an administrator, and no more memory than deploy/pod.yaml gives.
pod=(--network "container:$run-postgres" --read-only --tmpfs /tmp:size=1m --user 65532:65532
    --cap-drop ALL --security-opt no-new-privileges --memory 256m "${settings[@]}")
start() {
    docker run --detach --name "$run-copy-$1" "${pod[@]}" --env "PORT=808$1" "$image" serve >/dev/null
}

for _ in $(seq 60); do
    docker exec "$run-postgres" pg_isready --quiet --host 127.0.0.1 --username postgres && break
    sleep 1
done
quiet docker run --rm --network none --entrypoint /move-data "$image" --help
quiet docker run --rm "${pod[@]}" "$image" migrate
# A second update must not change anything, or an update during work could.
quiet docker run --rm "${pod[@]}" "$image" migrate
start 1
start 2
check ready
echo "image: $(docker image inspect --format '{{.Architecture}} {{.Size}}' "$image" | awk '{printf "%s, %.1f MB", $1, $2 / 1000000}')"

check shared
check message
docker stats --no-stream --format 'memory of {{.Name}}: {{.MemUsage}}' "$run-copy-1" "$run-copy-2" | sed "s/$run-//"

# The shortest session lasts 15 minutes, so end the time of these in the database.
check timed-start
docker exec "$run-postgres" psql --quiet --host 127.0.0.1 --username postgres browser --command \
    "UPDATE sessions SET expires_at = to_char(now() AT TIME ZONE 'UTC' - interval '1 minute', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') WHERE name LIKE 'timed %'"
check timed

check stop &
checking=$!
sleep 6
before=$(date +%s)
docker kill --signal TERM "$run-copy-1" >/dev/null
code=$(docker wait "$run-copy-1")
took=$(($(date +%s) - before))
if ! wait "$checking"; then exit 1; fi
if [ "$code" -ne 0 ] || [ "$took" -gt 25 ]; then
    echo "FAILED 4: copy 1 ended with code $code after $took seconds"
    exit 1
fi
echo "ok 4. SIGTERM on copy 1 during requests: none failed, copy 2 carried on, copy 1 ended by itself after $took s"

docker rm --force --volumes "$run-copy-1" "$run-copy-2" >/dev/null
start 1
start 2
check ready
check kept
