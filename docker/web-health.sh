#!/bin/bash
set -eu
request() { printf 'GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n'; }
if [[ ${TB_UMBREL_HTTPS:-0} == 1 ]]; then
    exec 3<>/dev/tcp/127.0.0.1/8443
    request >&3
    grep -q '^HTTP/1.1 200' <&3
else
    request | openssl s_client -connect 127.0.0.1:8443 -quiet -verify_return_error \
        -CAfile /data/config/tutabridge/ca.pem 2>/dev/null | grep -q '^HTTP/1.1 200'
fi
