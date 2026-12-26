#!/bin/bash
# Calls every API route of the backend over HTTP, on two copies of the server with one Postgres.
#
#   bash deploy/pods/api-test.sh IMAGE [--quick]
#
# IMAGE is a finished image of the server. It needs only Docker: no ports on this computer, no outside
# service and no keys. Everything it starts is named tos-browser-api-… and removed at the end.
# It ends with 0 only if something was checked and every check passed.
# RELEASED_CLI="3.2.0 3.1.0" also uses these versions of the `browser` command, which come from npm. That takes
# about three minutes for each. With ONLY_CLI=1 as well, nothing else is tested.
# The whole test takes about ten minutes, because the archive is looked at every five. --quick takes four.
set -euo pipefail
cd "$(dirname "$0")/../.."

name="tos-browser-api-$$"
image="${1:?which image? bash deploy/pods/api-test.sh IMAGE [--quick]}"
shift

cleanup() {
    docker rm -fv "$name-one" "$name-two" "$name-download" "$name-migrate" "$name-postgres" "$name-net" >/dev/null 2>&1 || true
    docker network rm "$name-network" >/dev/null 2>&1 || true
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP

settings=(
    -e SB_DATABASE_URL=postgres://postgres@127.0.0.1:5432/postgres
    -e SB_DATABASE_CONNECTIONS=5
    -e SB_ENCRYPTION_KEY=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
    -e SILICON_BROWSER_URL=https://browser.stand-in.test
    -e SILICON_BROWSER_BACKEND_URL=https://backend.browser.stand-in.test
    -e SILICON_ACCOUNTS_BACKEND_URL=http://127.0.0.1:9101
    -e ACCOUNTS_APP_ID=browser
    -e ACCOUNTS_APP_SECRET=sa_app_stand-in
    -e ACCOUNTS_WEBHOOK_SECRET=whsec_stand-in
    -e BROWSER_USE_API_URL=http://127.0.0.1:9102
    -e BROWSER_USE_API_KEY=stand-in
    -e TINYFISH_SEARCH_URL=http://127.0.0.1:9103/search
    -e TINYFISH_FETCH_URL=http://127.0.0.1:9103/fetch
    -e TINYFISH_API_KEYS=stand-in-one,stand-in-two
    -e SB_RECORDINGS_BUCKET=stand-in-videos
    -e SB_RECORDINGS_COMPRESSOR=stand-in-compressor
    -e SB_RECORDINGS_REGION=us-east-1
    -e AWS_ENDPOINT_URL_S3=http://127.0.0.1:9104
    -e AWS_ENDPOINT_URL_LAMBDA=http://127.0.0.1:9105
    -e AWS_ACCESS_KEY_ID=stand-in
    -e AWS_SECRET_ACCESS_KEY=stand-in
    -e SSL_CERT_FILE=/certificates/ca.crt
)

# One container owns the network, and all others join it: the server takes plain HTTP only from 127.0.0.1.
# It also runs the stand-ins and the test. Its certificates give the remote browsers a trusted address.
# There is no way out to the internet: a wrong setting must fail here, and not ask a real service.
docker network create --internal "$name-network" >/dev/null
docker run -d --name "$name-net" --init --network "$name-network" --add-host cdp.stand-in.test:127.0.0.1 \
    -v /certificates -v /released \
    -v "$PWD/deploy/pods:/pods:ro" -v "$PWD/crates/backend/src:/source:ro" \
    "${settings[@]}" --entrypoint sh python:3.13-slim -c '
set -e
cd /certificates
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Stand-in" -keyout ca.key -out ca.crt 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=cdp.stand-in.test" -keyout cdp.key -out cdp.csr 2>/dev/null
printf "subjectAltName=DNS:cdp.stand-in.test\nbasicConstraints=CA:FALSE\n" > cdp.ext
openssl x509 -req -in cdp.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 2 -extfile cdp.ext -out cdp.crt 2>/dev/null
exec python3 /pods/stand-ins.py --issuer https://accounts.stand-in.test --cdp-cert cdp.crt --cdp-key cdp.key
' >/dev/null

docker run -d --name "$name-postgres" --network "container:$name-net" -e POSTGRES_HOST_AUTH_METHOD=trust \
    --tmpfs /var/lib/postgresql postgres:18-alpine >/dev/null

pod=(--network "container:$name-net" --volumes-from "$name-net:ro" --read-only --tmpfs /tmp --cap-drop ALL)

wait_until() { # WHAT COMMAND...
    local what="$1"
    shift
    for _ in $(seq 60); do "$@" >/dev/null 2>&1 && return; sleep 1; done
    echo "$what did not start"
    docker logs --tail 40 "$name-net" || true
    return 1
}
inside() { docker exec "$name-net" "$@"; }
answers() { inside python3 -c 'import sys, urllib.request as u; u.urlopen(sys.argv[1], timeout=2)' "$1"; }

wait_until "the database" docker exec "$name-postgres" pg_isready -h 127.0.0.1 -U postgres
wait_until "the stand-ins" answers http://127.0.0.1:9100/healthz
docker run --name "$name-migrate" "${pod[@]}" "${settings[@]}" "$image" migrate
docker run -d --name "$name-one" "${pod[@]}" "${settings[@]}" -e PORT=8081 "$image" serve >/dev/null
docker run -d --name "$name-two" "${pod[@]}" "${settings[@]}" -e PORT=8082 "$image" serve >/dev/null
show_servers() {
    for copy in one two; do
        echo "--- the last lines of copy $copy"
        docker logs --tail "${1:-40}" "$name-$copy" 2>&1 || true
        echo "--- its errors, and requests which ended with 500"
        docker logs "$name-$copy" 2>&1 | grep -E '"level":"ERROR"|"status":"?500' | tail -40 || true
    done
}
for port in 8081 8082; do
    wait_until "the server on port $port" answers "http://127.0.0.1:$port/readyz" || { show_servers; exit 1; }
done

# The test starts and stops this one by itself.
program="$(docker inspect -f '{{index .Config.Entrypoint 0}}' "$image")"
docker cp "$name-one:$program" - | docker cp - "$name-net:/"

result=0
[ -n "${ONLY_CLI:-}" ] || inside python3 /pods/api-test.py --copy http://127.0.0.1:8081 --copy http://127.0.0.1:8082 \
    --database postgres://postgres@127.0.0.1:5432/postgres --source /source \
    --backend https://backend.browser.stand-in.test --program "/$(basename "$program")" "$@" || result=$?
cause="unsupported time between sessions.started_at and expires_at"
if [ -n "${ONLY_CLI:-}" ]; then
    :
elif { docker logs "$name-one"; docker logs "$name-two"; } 2>&1 | grep "$cause" > /dev/null; then
    echo "ok    the log names the cause of an answer with 500"
else
    echo "FAIL  the log names the cause of an answer with 500: expected \"$cause\""
    result=1
fi
if [ -n "${RELEASED_CLI:-}" ]; then
    # shellcheck disable=SC2086 # several versions, several words
    docker run --rm --name "$name-download" --volumes-from "$name-net" python:3.13-slim \
        python3 /pods/api-test-cli.py --folder /released --download $RELEASED_CLI || result=1
    # shellcheck disable=SC2086
    inside python3 /pods/api-test-cli.py --folder /released --copy http://127.0.0.1:8081 --copy http://127.0.0.1:8082 \
        --slow-pages $RELEASED_CLI || result=1
fi
[ "$result" = 0 ] || show_servers 60
exit "$result"
