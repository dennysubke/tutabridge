#!/usr/bin/env bash
# No account or real traffic. Only disposable Docker state.
set -euo pipefail
tmp=$(mktemp -d)
image=$1
previous=${2:-$image}
volume=$(docker volume create)
instance=tb-web-test-$$
cleanup(){
    docker rm -f "$instance" >/dev/null 2>&1 || true
    docker volume rm "$volume" >/dev/null || true
    rm -rf "$tmp"
}
trap cleanup EXIT
for pass in 1 2 3; do
    candidate=$image
    if [[ $pass == 1 ]]; then candidate=$previous; fi
    docker run -d --name "$instance" --read-only --tmpfs /tmp:mode=1777,noexec,nosuid,nodev \
      --security-opt no-new-privileges --cap-drop ALL -v "$volume:/data" \
      -p 127.0.0.1:8985:8443 -p 127.0.0.1:19993:1143 -p 127.0.0.1:19465:1025 "$candidate" >/dev/null
    for _ in {1..60};do
        if docker exec "$instance" /usr/local/lib/tutabridge/web-health.sh 2>/dev/null; then break; fi
        sleep 1
    done
    docker exec "$instance" /usr/local/lib/tutabridge/web-health.sh
    docker exec "$instance" sh -ec 'test "$(id -u)" = 10001; test "$(stat -c %a /data/config/tutabridge/key.pem)" = 600; test -s /data/pass/.gpg-id'
    if [[ $pass == 1 ]]; then
        docker exec "$instance" sh -ec 'printf "disposable\n" | pass insert -m -f Test/upgrade >/dev/null; echo test-data > /data/cache/upgrade-marker'
    fi
    docker exec "$instance" sh -ec 'test "$(pass show Test/upgrade)" = disposable; grep -qx test-data /data/cache/upgrade-marker'
    docker cp "$instance:/data/config/tutabridge/ca.pem" "$tmp/ca.pem"
    curl -fsS --cacert "$tmp/ca.pem" https://localhost:8985/ | grep -q TutaBridge
    test "$(curl -sS -o /dev/null -w '%{http_code}' --cacert "$tmp/ca.pem" https://localhost:8985/api/status)" = 401
    docker exec "$instance" sh -ec 'cd /data; sha256sum config/tutabridge/config.toml pass/Test/upgrade.gpg admin-password config/tutabridge/cert.pem config/tutabridge/key.pem pass/.gpg-id' > "$tmp/$pass" || exit 1
    if timeout 20 docker run --name "$instance-contender" --cap-drop ALL -v "$volume:/data" "$image" > "$tmp/lock" 2>&1; then exit 1; fi
    docker rm -f "$instance-contender" >/dev/null
    grep -q "Another bridge owns this volume" "$tmp/lock"
    docker stop --time 30 "$instance" >/dev/null
    test "$(docker inspect -f '{{.State.ExitCode}}' "$instance")" = 0
    docker rm "$instance" >/dev/null
done
cmp "$tmp/1" "$tmp/2"
cmp "$tmp/2" "$tmp/3"
# Only damage the disposable test volume. Refuse silent reinitialization after data loss.
docker run --rm --entrypoint sh -v "$volume:/data" "$image" -ec 'mv /data/config/tutabridge/config.toml /data/config.toml.saved'
if timeout 20 docker run --rm -v "$volume:/data" "$image" > "$tmp/missing" 2>&1; then exit 1;fi
grep -q "Missing account configuration" "$tmp/missing"
echo "Verified replacement, recreation, pass decryption, permissions, lock, clean exits and missing data"
