#!/bin/bash
set -euo pipefail
umask 077
base=${TUTABRIDGE_DATA_DIR:-/data}
export HOME=$base XDG_CONFIG_HOME=$base/config XDG_CACHE_HOME=$base/cache
export GNUPGHOME=$base/gnupg PASSWORD_STORE_DIR=$base/pass
export PASSWORD_STORE_GPG_OPTS='--batch --pinentry-mode error'
export TB_HOST=${TB_HOST:-localhost}
export TUTABRIDGE_DATA_DIR=$base
assets=$(cd -- "$(dirname -- "$0")" && pwd)
[[ -w "$base" && ! -L "$base" ]] || { echo "Check data directory ownership." >&2; exit 12; }
chmod 700 "$base"
exec 9>>"$base/.lock"
flock -n 9 || { echo "Another bridge owns this volume." >&2; exit 12; }
# The CLI uses this same lock. Initialize pass without a graphical keyring.
if [[ -f "$base/.web-initialized" && ! -f "$base/config/tutabridge/config.toml" ]]; then
    echo "Missing account configuration. Restore the volume." >&2; exit 12
fi
if [[ -f "$base/.web-initialized" ]]; then
    bash "$assets/bootstrap.sh" check 9>&-
else
    bash "$assets/bootstrap.sh" init 9>&-
fi
dir="$XDG_CONFIG_HOME/tutabridge"
chmod 700 "$dir"
chmod 600 "$dir/config.toml"
if [[ ${TB_UMBREL_HTTPS:-0} != 1 && ! -s "$base/admin-password" ]]; then
    openssl rand -hex 24 >"$base/admin-password"
fi
"$assets/web-tls.sh" "$dir" 9>&-
touch "$base/.web-initialized"
exec tutabridge-web
