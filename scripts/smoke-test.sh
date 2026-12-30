#!/usr/bin/env bash
# Start an image as in production (read-only, user 65532, no capability) and do one run
# against the fake model.
#
#   scripts/smoke-test.sh IMAGE
set -euo pipefail

image=${1:?usage: smoke-test.sh IMAGE}
cd "$(dirname "$0")/.."

work=$(mktemp -d)
container=
fake=
cleanup() {
  [[ -z $container ]] || docker rm --force "$container" >/dev/null
  [[ -z $fake ]] || kill "$fake" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "FAILED: $1" >&2
  [[ -z $container ]] || docker logs "$container" >&2
  exit 1
}

cargo build --quiet --locked --example fake_model
target/debug/examples/fake_model 0.0.0.0:0 >"$work/fake.log" &
fake=$!
port=
for _ in $(seq 50); do
  port=$(sed -n 's/.*:\([0-9]*\)$/\1/p' "$work/fake.log")
  [[ -z $port ]] || break
  sleep 0.1
done
[[ -n $port ]] || fail "the fake model did not start"

# The user of the container must be able to read the file.
chmod 755 "$work"
printf 'fake-key\n' >"$work/key"
chmod 444 "$work/key"

container=$(docker run --detach --read-only --user 65532:65532 --cap-drop ALL \
  --security-opt no-new-privileges --publish 127.0.0.1::8080 \
  --add-host host.docker.internal:host-gateway \
  --volume "$work/key:/run/gateway/key:ro" \
  --env MODEL=some-model \
  --env "GATEWAY_URL=http://host.docker.internal:$port" \
  --env GATEWAY_API_KEY_FILE=/run/gateway/key \
  "$image")
url=http://$(docker port "$container" 8080/tcp | head -n 1)

status=
for _ in $(seq 50); do
  status=$(curl --silent --max-time 2 --output /dev/null --write-out '%{http_code}' "$url/healthz" || true)
  [[ $status != 200 ]] || break
  sleep 0.2
done
[[ $status == 200 ]] || fail "GET /healthz gave '$status'"
echo "GET /healthz: 200"

# Do one run with the message $1. Its last event must have the type $2.
run() {
  local answer last
  answer=$(curl --silent --show-error --max-time 30 "$url/ag-ui" \
    --header 'content-type: application/json' --data '{
      "threadId": "thread-1", "runId": "run-1",
      "messages": [{"id": "message-1", "role": "user", "content": "'"$1"'"}]
    }') || fail "the run gave no answer"
  last=$(grep '^data: ' <<<"$answer" | tail -n 1)
  [[ $last == *"\"$2\""* ]] || fail "the last event is: $last"
  echo "the run ended with $2"
}
run smoke-question RUN_FINISHED
# The fake model quotes this message in its error.
run smoke-question-fail RUN_ERROR

logs=$(docker logs "$container" 2>&1)
grep -q 'NO authentication' <<<"$logs" || fail "the log has no warning about the authentication"
grep -q 'the run failed' <<<"$logs" || fail "the log does not show the failed run"
! grep -qE 'fake-key|smoke-question|The sum' <<<"$logs" || fail "the log has a key, a message or an answer"

docker stop --time 10 "$container" >/dev/null
code=$(docker inspect --format '{{.State.ExitCode}}' "$container")
[[ $code == 0 ]] || fail "the exit code after SIGTERM is $code"
echo "SIGTERM: exit code 0"
