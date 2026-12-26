#!/bin/bash
# Tests a finished image with everything it needs around it:
#
#   bash deploy/pods/two-copies.sh IMAGE [two]           two copies work together
#   bash deploy/pods/two-copies.sh IMAGE one             one copy, its restarts, move-data and the certificate
#   bash deploy/pods/two-copies.sh IMAGE move SESSIONS   only measures how long moving old records takes
#
# It needs only Docker and uses no port of this computer. Postgres, the stand-ins
# for the outside services, both copies and the checks share one network of their own, because the server
# takes plain http only from 127.0.0.1. Everything is removed at the end, also after a failure.
set -euo pipefail
cd "$(dirname "$0")/../.."

image="${1:-}"
mode="${2:-two}"
sessions="${3:-50}"
[ -n "$image" ] || { echo "FAILED: which image? bash deploy/pods/two-copies.sh IMAGE"; exit 1; }
case "$mode" in one | two | move) ;; *) echo "FAILED: I don't know $mode, only one, two and move"; exit 1 ;; esac

run="tos-browser-two-copies-$$"
cleanup() {
    result=$?
    if [ "$result" -ne 0 ]; then
        for name in postgres copy-1 copy-2; do
            echo "--- last lines of $name"; docker logs --tail 15 "$run-$name" 2>&1 || true
        done
    fi
    docker rm --force --volumes "$run-copy-1" "$run-copy-2" "$run-once" "$run-checks" "$run-stand-ins" \
        "$run-postgres" >/dev/null 2>&1 || true
    docker volume rm --force "$run-certificates" "$run-old" >/dev/null 2>&1 || true
    docker network rm "$run" >/dev/null 2>&1 || true
    exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# No way out to the internet: a wrong setting must fail here, and not ask a real service.
docker network create --internal "$run" >/dev/null

# As in the cluster: the database has a certificate, and each pod has a file with the roots that it may trust.
# That file has several there, so it has two here. wrong.pem has only the one that did not sign.
docker run --rm --name "$run-once" --network none --volume "$run-certificates:/certificates" python:3.13-slim sh -ec '
cd /certificates
for name in right other; do
    openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=$name root" -keyout "/tmp/$name.key" -out "/tmp/$name.pem"
done
openssl req -newkey rsa:2048 -nodes -subj "/CN=database.test" -keyout server.key -out /tmp/server.csr
printf "subjectAltName=DNS:database.test\nbasicConstraints=CA:FALSE\n" > /tmp/names
openssl x509 -req -in /tmp/server.csr -CA /tmp/right.pem -CAkey /tmp/right.key -CAcreateserial -days 2 \
    -extfile /tmp/names -out server.pem
cat /tmp/other.pem /tmp/right.pem > rds.pem
cp /tmp/other.pem wrong.pem
chmod 644 ./*' >/dev/null 2>&1 || { echo "FAILED: could not make the certificates"; exit 1; }

# Postgres wants its key for itself, so it gets a copy.
docker run --detach --name "$run-postgres" --network "$run" --add-host database.test:127.0.0.1 \
    --env POSTGRES_PASSWORD=test --env POSTGRES_DB=browser --volume "$run-certificates:/certificates:ro" \
    --entrypoint sh postgres:18-alpine -ec '
install -o postgres -m 600 /certificates/server.key /etc/server.key
exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/certificates/server.pem -c ssl_key_file=/etc/server.key
' >/dev/null
for _ in $(seq 60); do
    docker exec "$run-postgres" pg_isready --quiet --host 127.0.0.1 --username postgres && break
    sleep 1
done
sql() { docker exec "$run-postgres" psql --quiet --tuples-only --no-align --host 127.0.0.1 --username postgres "$@"; }

# Shows what a command said only if it failed.
quiet() { said=$("$@" 2>&1) || { echo "FAILED: $1 $2"; echo "$said" | tail -15; exit 1; }; }
fail() { echo "FAILED $1"; exit 1; }

# As a pod: nothing can be written except /tmp, not an administrator, and no more memory than deploy/pod.yaml gives.
pod=(--network "container:$run-postgres" --volume "$run-certificates:/certificates:ro" --read-only
    --tmpfs /tmp:size=1m --user 65532:65532 --cap-drop ALL --security-opt no-new-privileges --memory 256m)
# The end of the address is the same as in the cluster.
address() { echo "SB_DATABASE_URL=postgres://postgres:test@${3:-database.test}:5432/$1?sslmode=verify-full&sslrootcert=/certificates/${2:-rds.pem}"; }

# Runs one command to its end. Afterwards $code and $said tell how it went.
once() {
    docker run --detach --name "$run-once" "${pod[@]}" "$@" >/dev/null
    memory="" code=""
    end=$((SECONDS + 900))
    [ "$mode" = move ] || end=$((SECONDS + 60))
    while [ "$(docker inspect --format '{{.State.Running}}' "$run-once")" = true ]; do
        [ "$mode" != move ] || memory="$memory $(docker stats --no-stream --format '{{.MemUsage}}' "$run-once" | cut -d/ -f1)"
        [ "$SECONDS" -lt "$end" ] || { code="none, it still runs"; docker kill "$run-once" >/dev/null; break; }
        sleep 0.2
    done
    code="${code:-$(docker inspect --format '{{.State.ExitCode}}' "$run-once")}"
    said=$(docker logs "$run-once" 2>&1)
    docker rm "$run-once" >/dev/null
}
# The old records arrive through the program in the image, from a file on a disk that cannot be written.
move() { # MORE [CERTIFICATE]
    # shellcheck disable=SC2086 # nothing, or one word
    once --volume "$run-old:/old:ro" --env "$(address moved "${2:-}")" --entrypoint /move-data "$image" \
        --from /old/old.db $1
}
prepare_move() {
    rows=$(COPYFILE_DISABLE=1 tar -cf - -C "$PWD/crates/move-data" sqlite-migrations -C "$PWD/deploy/pods" old-records.py |
        docker run --rm --interactive --name "$run-once" --network none --volume "$run-old:/old" python:3.13-slim sh -ec "
            tar -xf - -C /tmp; python3 /tmp/old-records.py $sessions /tmp/sqlite-migrations /old/old.db
            chown 65532 /old/old.db; chmod 400 /old/old.db")   # as in a real move: nobody else may read it
    sql browser --command "CREATE DATABASE moved"
    quiet docker run --rm "${pod[@]}" --env "$(address moved)" --env SB_ENCRYPTION_KEY="$key" "$image" migrate
}
key=00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff   # invented, and gone with this test

if [ "$mode" = move ]; then
    prepare_move
    for again in "" "" --check; do
        move "$again"
        [ "$code" = 0 ] || fail "move-data $again: $said"
        echo "move-data ${again:-(copy and compare)}"; echo "$said" | tail -2; echo "Memory while it ran:$memory"
    done
    exit 0
fi

for name in stand-ins two-copies; do
    [ "$name" = stand-ins ] && container="$run-stand-ins" || container="$run-checks"
    [ "$name" = stand-ins ] && command="python3 -u /stand-ins.py" || command="sleep 3600"
    # shellcheck disable=SC2086
    docker create --init --name "$container" --network "container:$run-postgres" \
        --env "ONE_COPY=$([ "$mode" = one ] && echo 1)" python:3.13-slim $command >/dev/null
    docker cp "deploy/pods/$name.py" "$container:/$name.py" >/dev/null
    docker start "$container" >/dev/null
done
check() { docker exec "$run-checks" python3 -u /two-copies.py "$@"; }

settings=(
    --env "SB_ENCRYPTION_KEY=$key"
    --env SILICON_BROWSER_URL=http://127.0.0.1:3000
    --env SILICON_BROWSER_BACKEND_URL=http://127.0.0.1:8081
    --env SILICON_ACCOUNTS_BACKEND_URL=http://127.0.0.1:9101
    --env ACCOUNTS_APP_SECRET=sa_app_stand-in --env ACCOUNTS_WEBHOOK_SECRET=whsec_stand-in
    --env BROWSER_USE_API_URL=http://127.0.0.1:9102 --env BROWSER_USE_API_KEY=stand-in
    --env TINYFISH_SEARCH_URL=http://127.0.0.1:9103/search --env TINYFISH_FETCH_URL=http://127.0.0.1:9103/fetch
    --env TINYFISH_API_KEYS=stand-in
    --env "SB_STOP_SECONDS=$([ "$mode" = one ] && echo 25 || echo 170)"   # alone, a copy has to leave early
    --env SB_RECORDINGS_BUCKET=stand-in-videos --env SB_RECORDINGS_COMPRESSOR=stand-in-compressor
    --env AWS_ENDPOINT_URL_S3=http://127.0.0.1:9104 --env AWS_ENDPOINT_URL_LAMBDA=http://127.0.0.1:9105
    --env AWS_ACCESS_KEY_ID=stand-in --env AWS_SECRET_ACCESS_KEY=stand-in
)
start() {
    docker run --detach --name "$run-copy-$1" "${pod[@]}" "${settings[@]}" --env "$(address browser)" \
        --env "PORT=808$1" "$image" serve >/dev/null
}

quiet docker run --rm "${pod[@]}" "${settings[@]}" --env "$(address browser)" "$image" migrate
# A second update must not change anything, or an update during work could.
quiet docker run --rm "${pod[@]}" "${settings[@]}" --env "$(address browser)" "$image" migrate
start 1
[ "$mode" = one ] || start 2
check ready
if [ "$mode" = one ]; then
    docker image inspect --format '{{.Architecture}} {{.Size}}' "$image" | awk '{printf "image: %s, %.1f MB\n", $1, $2 / 1000000}'
    docker stats --no-stream --format 'memory with nothing to do: {{.MemUsage}}' "$run-copy-1"
fi

# Runs one part. If it fails, the others are tried all the same, so that one run shows everything.
failed=""
part() {
    set +e
    (set -e; "$@")
    [ $? = 0 ] || failed=1
    set -e
}

part check shared
part check message

timed() {
    # The shortest session lasts 15 minutes, so let these begin 16 minutes earlier, with the same length.
    check timed-start
    earlier() { echo "$1 = to_char(((left($1, 19) || 'Z')::timestamptz - interval '16 minutes') AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS') || substr($1, 20)"; }
    sql browser --command "UPDATE sessions SET $(earlier started_at), $(earlier expires_at) WHERE name LIKE 'timed %'"
    check timed
}
part timed

# Asks copy 1 to end, and wants it to do so by itself.
stop_1() {
    before=$SECONDS
    docker kill --signal TERM "$run-copy-1" >/dev/null
    code=$(docker wait "$run-copy-1")
    took=$((SECONDS - before))
    if [ "$code" -ne 0 ] || [ "$took" -gt 25 ]; then fail "4: copy 1 ended with code $code after $took seconds"; fi
}

if [ "$mode" = two ]; then
    check stop &
    checking=$!
    sleep 6
    stop_1
    wait "$checking" || exit 1
    echo "ok 4. SIGTERM on copy 1 during requests: none failed, copy 2 carried on, copy 1 ended by itself after $took s"
    docker rm --force --volumes "$run-copy-1" "$run-copy-2" >/dev/null
    start 1
    start 2
    check ready
    part check kept
    [ -z "$failed" ] || exit 1
    exit 0
fi

restarts() {
    check restarts &
    checking=$!
    sleep 4
    stop_1
    docker rm --volumes "$run-copy-1" >/dev/null
    start 1
    check ready
    sleep 4
    docker kill --signal KILL "$run-copy-1" >/dev/null
    docker rm --volumes "$run-copy-1" >/dev/null
    start 1
    check ready
    sleep 2
    docker exec "$run-checks" touch /tmp/enough
    wait "$checking" || exit 1
}
part restarts
part check kept

old_records() {
    prepare_move
    for again in "" "" --check; do
        move "$again"
        [ "$code" = 0 ] || fail "6: move-data $again ended with code $code: $said"
        echo "$said" | grep -q "tables with $rows rows, both sides are equal" || fail "6: not all $rows rows arrived: $said"
    done
    echo "ok 6. $rows old records copied from a disk that cannot be written, and nothing doubled by a second run"
}
part old_records

certificates() {
    # Every connection above was encrypted, and a database that cannot prove who it is gets no password.
    open=$(sql browser --command "SELECT count(*) FILTER (WHERE s.ssl) || ' ' || count(*) FILTER (WHERE NOT s.ssl)
        FROM pg_stat_ssl s JOIN pg_stat_activity a USING (pid) WHERE a.application_name = 'silicon-browser'")
    [ "${open% *}" -ge 1 ] && [ "${open#* }" = 0 ] || fail "7: encrypted and open connections of the copies: $open"
    refused() { # WHAT ADDRESS COMMAND
        once "${settings[@]}" --env "$2" "$image" "$3"
        case "$code" in 0 | none*) fail "7: $3 with $1 ended with code $code: $said" ;; esac
        echo "$said" | grep -qi "certificate" || fail "7: $3 with $1 failed for another reason: $said"
    }
    for command in migrate serve; do
        refused "a wrong root certificate" "$(address browser wrong.pem)" "$command"
        refused "a wrong name" "$(address browser rds.pem 127.0.0.1)" "$command"
    done
    move --check wrong.pem
    [ "$code" = 1 ] || fail "7: move-data with a wrong root certificate ended with code $code"
    echo "$said" | grep -q "encrypted connection to Postgres failed" || fail "7: move-data failed for another reason: $said"
    echo "ok 7. All connections to Postgres are encrypted, and a wrong certificate is refused by migrate, serve and move-data"
}
part certificates
[ -z "$failed" ] || exit 1
