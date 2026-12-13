#!/usr/bin/env bash
# No account or real traffic. Only disposable Docker state.
set -euo pipefail
tmp=$(mktemp -d)
image=$1
volume=$(docker volume create)
instance=tb-web-test-$$
cleanup(){
    docker rm -f "$instance" >/dev/null 2>&1 || true
    docker volume rm "$volume" >/dev/null || true
    rm -rf "$tmp"
}
trap cleanup EXIT
for pass in 1 2; do
    docker run -d --name "$instance" --read-only --tmpfs /tmp:mode=1777,noexec,nosuid,nodev \
      --security-opt no-new-privileges --cap-drop ALL -v "$volume:/data" \
      -p 127.0.0.1:8985:8443 -p 127.0.0.1:19993:1143 -p 127.0.0.1:19465:1025 "$image" >/dev/null
    for _ in {1..60};do
        if docker exec "$instance" /usr/local/lib/tutabridge/web-health.sh 2>/dev/null; then break; fi
        sleep 1
    done
    docker exec "$instance" /usr/local/lib/tutabridge/web-health.sh
    docker exec "$instance" sh -ec 'test "$(id -u)" = 10001; test "$(stat -c %a /data/config/tutabridge/key.pem)" = 600; test -s /data/pass/.gpg-id'
    docker cp "$instance:/data/config/tutabridge/ca.pem" "$tmp/ca.pem"
    curl -fsS --cacert "$tmp/ca.pem" https://localhost:8985/ | grep -q TutaBridge
    test "$(curl -sS -o /dev/null -w '%{http_code}' --cacert "$tmp/ca.pem" https://localhost:8985/api/status)" = 401
    docker exec "$instance" sh -ec 'cd /data; sha256sum admin-password config/tutabridge/cert.pem config/tutabridge/key.pem pass/.gpg-id' > "$tmp/$pass" || exit 1
    if timeout 20 docker run --name "$instance-contender" --cap-drop ALL -v "$volume:/data" "$image" > "$tmp/lock" 2>&1; then exit 1; fi
    docker rm -f "$instance-contender" >/dev/null
    grep -q "Another bridge owns this volume" "$tmp/lock"
    docker stop --time 30 "$instance" >/dev/null
    test "$(docker inspect -f '{{.State.ExitCode}}' "$instance")" = 0
    docker rm "$instance" >/dev/null
done
cmp "$tmp/1" "$tmp/2"
