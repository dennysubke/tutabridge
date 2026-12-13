#!/usr/bin/env bash
# The privileged systemd host is a disposable CI VM fixture. The app drops all capabilities.
set -euo pipefail
umask 077
app=denny-tutabridge
container=denny-tutabridge_web_1
fixture=$(mktemp -d)
repo=$fixture/repositories/umbrel-apps.git
host() { docker exec tb-host "$@"; }
umbrel() { host umbreld client "$@"; }
web() { host docker exec "$container" "$@"; }
trap 'docker rm -f tb-host tb-registry >/dev/null 2>&1 || true; rm -rf "$fixture"' EXIT

# This registry is restricted to loopback on this runner. Nothing goes to a public registry.
docker run -d --name tb-registry -p 127.0.0.1:5098:5000 registry:2.8.3 >/dev/null
ref=127.0.0.1:5098/tb-web
docker tag tb-web:check "$ref:check"
docker push "$ref:check"
digest=$(docker image inspect "$ref:check" | jq -r '.[0].RepoDigests[]' | grep -F "$ref@" | head -1)
[[ $digest =~ @sha256:[0-9a-f]{64}$ ]]
docker run -d --name tb-host --hostname umbrel --privileged --network host --cgroupns host \
  --tmpfs /run --tmpfs /run/lock -v /sys/fs/cgroup:/sys/fs/cgroup:rw \
  -v /home/umbrel/umbrel -v /var/lib/docker -v /var/lib/containerd \
  ghcr.io/getumbrel/umbrelos:2.0.1@sha256:beced44fb3b31f44330785619d93b7ee34ceb6c8e638e765375f1d3ab406a299 /sbin/init
mkdir -p "$repo"
cp -r "packaging/umbrel/$app" "$repo/"
sed -i "s|^    image: .*|    image: $digest|" "$repo/$app/docker-compose.yml"
printf 'id: "denny"\nname: "Bridge tests"\n' >"$repo/umbrel-app-store.yml"
git -C "$repo" init -q --initial-branch=main
git -C "$repo" add .
git -C "$repo" -c user.name=CI -c user.email=ci@example.invalid commit -qm 'Test a disposable package'
npm install --prefix "$fixture" --ignore-scripts --no-audit --no-fund node-git-server@1.0.0
node tests/umbrel-git-server.cjs "$fixture" &
for i in {1..100}; do
    if [[ -s $fixture/url ]] && umbrel user.exists.query >/dev/null 2>&1; then break; fi
    sleep 2
done
umbrel user.register.mutate --name Owner --password "$(openssl rand -hex 18)" >/dev/null
umbrel appStore.addRepository.mutate --url "$(cat "$fixture/url")" >/dev/null
umbrel apps.install.mutate --appId "$app"
umbrel apps.details.query --appId "$app" >"$fixture/details.json"
jq -e '.requiresHttps and .port==8986 and (.credentials.password|length>=12)' "$fixture/details.json" >/dev/null
domain=$(host busctl call org.freedesktop.Avahi / org.freedesktop.Avahi.Server GetHostNameFqdn | cut -d '"' -f2)
[[ $domain =~ ^[A-Za-z0-9.-]+\.local$ ]]
umbrel lanIngress.getCertificateStatus.query | jq -er .caCertificate >"$fixture/ca.crt"
origin=https://$domain:8986
request() { curl --fail --silent --show-error --max-time 10 --resolve "$domain:8986:127.0.0.1" --cacert "$fixture/ca.crt" -H "Origin: $origin" "$@"; }
for round in install restart;do
    for i in {1..80}; do
        if host docker inspect "$container" 2>/dev/null | jq -e '.[0].State.Health.Status=="healthy"' >/dev/null;then break;fi
        sleep 2
    done
    host docker inspect "$container" | jq -e '.[0] | .State.Health.Status=="healthy" and .Config.User=="1000:1000" and (.HostConfig.Privileged|not) and (.HostConfig.PortBindings|keys==["1025/tcp","1143/tcp"]) and any(.Mounts[]; .Destination=="/data" and .RW)' >/dev/null
    web /usr/local/lib/tutabridge/web-health.sh
    test "$(web uname -m)" = "$(uname -m)"
    request "$origin/" | grep -q TutaBridge
    jq -c '{password:.credentials.password}' "$fixture/details.json" | request -c "$fixture/cookies" -H 'Content-Type: application/json' --data-binary @- "$origin/api/login"
    request -b "$fixture/cookies" "$origin/api/status" | jq -e --arg host "$domain" '.phase=="setup" and .host==$host and .imap_port==19993 and .smtp_port==19465' >/dev/null
    request -b "$fixture/cookies" "$origin/api/certificate" >"$fixture/mail-$round.crt"
    openssl x509 -in "$fixture/mail-$round.crt" -noout
    if [[ $round == install ]];then
        umbrel apps.stop.mutate --appId "$app"
        umbrel apps.start.mutate --appId "$app"
    fi
done
cmp "$fixture/mail-install.crt" "$fixture/mail-restart.crt"
echo 'Verified Umbrel HTTPS, admin login, setup, ports, identity and restart'
