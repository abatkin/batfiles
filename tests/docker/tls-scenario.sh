#!/usr/bin/env bash
# Linux's trust store, on a machine of its own: a server whose certificate a
# fresh private CA issued is refused until the machine trusts that CA the way an
# administrator trusts one, and then the identical fetch succeeds, with no
# batfiles setting and no SSL_CERT_* variable. The server, its certificate, and
# the release binary are the same in both runs. This runs as root, which
# trusting a CA needs; the container is the disposable machine.
set -euo pipefail

batfiles=/srv/releases/latest/download/batfiles-$(uname -m)-unknown-linux-musl
work=$(mktemp -d)
checks=0

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

ok() {
    checks=$((checks + 1))
}

step() {
    echo "== $*"
}

# Neither run may name its own certificates, and both must reach the loopback
# server rather than a proxy the container runtime passed in.
unset SSL_CERT_FILE SSL_CERT_DIR
unset HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy

step "a private CA issues a certificate for localhost"

cd "$work"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 30 \
    -subj "/CN=batfiles test CA $$" -keyout ca.key -out ca.crt \
    -addext basicConstraints=critical,CA:TRUE \
    -addext keyUsage=critical,keyCertSign,cRLSign 2>/dev/null
openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
    -subj /CN=localhost -keyout server.key -out server.csr 2>/dev/null
printf 'subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n' >server.ext
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
    -days 30 -extfile server.ext -out server.crt 2>/dev/null

step "a loopback server serves a file with that certificate"

mkdir www
printf 'fetched over TLS\n' >www/tool.conf
(cd www && exec openssl s_server -quiet -accept 8443 \
    -cert ../server.crt -key ../server.key -WWW) &
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
for _ in $(seq 50); do
    (exec 3<>/dev/tcp/127.0.0.1/8443) 2>/dev/null && break
    sleep 0.1
done

mkdir repo
cat >repo/batfiles.toml <<'EOF'
[[actions]]
type = "fetch-file"
source = "https://localhost:8443/tool.conf"
dest = "~/tool.conf"
EOF
export BATFILES_DIR=$work/repo

step "the machine does not trust the CA, so the fetch fails validation"

if "$batfiles" sync >refused.log 2>&1; then
    cat refused.log
    fail "a certificate from an untrusted CA was accepted"
fi
cat refused.log
grep -q 'invalid peer certificate' refused.log ||
    fail "the fetch failed, but not on the certificate"
ok
[ ! -e "$HOME/tool.conf" ] || fail "a refused fetch installed a file"
ok

step "an administrator trusts the CA, and the same fetch succeeds"

cp ca.crt /etc/pki/ca-trust/source/anchors/batfiles-test-ca.crt
update-ca-trust
"$batfiles" sync || fail "a certificate from a trusted CA was refused"
ok
[ "$(sha256sum <"$HOME/tool.conf")" = "$(sha256sum <www/tool.conf)" ] ||
    fail "the fetched bytes differ"
ok

echo "trust-store acceptance: $checks checks passed"
