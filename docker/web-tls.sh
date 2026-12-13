#!/bin/bash
# Keep the CA out of the web root. Sign only for the configured LAN name.
set -euo pipefail
umask 077
cd "$1"
host=${TB_HOST,,}
[[ $host =~ ^[a-z0-9][a-z0-9.-]{0,252}$ && $host != *..* ]] || { echo "Invalid server name" >&2; exit 12; }
if [[ $host =~ ^[0-9.]+$ ]]; then
    san="IP:$host"
    constraints="permitted;IP:$host/255.255.255.255,excluded;DNS:."
else
    san="DNS:$host"
    constraints="permitted;DNS:$host,excluded;IP:0.0.0.0/0.0.0.0,excluded;IP:0:0:0:0:0:0:0:0/0:0:0:0:0:0:0:0"
fi
if [[ -e ca.pem || -e ca.key || -e web-host ]]; then
    [[ -s ca.pem && -s ca.key && -s web-host && $(cat web-host) == "$host" ]] ||
        { echo "Incomplete CA or changed hostname. See the certificate rotation guide." >&2; exit 12; }
    openssl x509 -in ca.pem -checkend 604800 -noout >/dev/null ||
        { echo "Renew the TutaBridge CA." >&2; exit 12; }
else
    if [[ -e cert.pem || -e key.pem ]]; then
        echo "Existing CLI certificate detected. Back it up before migrating." >&2; exit 12
    fi
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1825 -sha256 \
        -subj '/CN=TutaBridge local mail CA' -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' \
        -addext 'keyUsage=critical,keyCertSign,cRLSign' -addext "nameConstraints=critical,$constraints" \
        -keyout ca.key -out ca.pem 2>/dev/null
    printf '%s\n' "$host" >web-host
fi
if [[ -s cert.pem && -s key.pem ]] && openssl x509 -in cert.pem -checkend 2592000 -noout >/dev/null &&
    openssl verify -CAfile ca.pem cert.pem >/dev/null; then
    exit 0
fi
tmp=$(mktemp -d .tls.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj '/CN=TutaBridge' \
    -keyout "$tmp/key.pem" -out "$tmp/server.csr" 2>/dev/null
printf '%s\n' 'basicConstraints=critical,CA:FALSE' 'keyUsage=critical,digitalSignature' \
    'extendedKeyUsage=serverAuth' "subjectAltName=$san" >"$tmp/ext"
openssl x509 -req -in "$tmp/server.csr" -CA ca.pem -CAkey ca.key -set_serial "0x$(openssl rand -hex 16)" \
    -days 365 -sha256 -extfile "$tmp/ext" -out "$tmp/cert.pem" 2>/dev/null
openssl verify -CAfile ca.pem "$tmp/cert.pem" >/dev/null
mv "$tmp/key.pem" key.pem
mv "$tmp/cert.pem" cert.pem
