#!/usr/bin/env bash
# Spike D: generate a throwaway test CA, a leaf certificate for the two
# DocuSign demo host names, and the RSA key the example suites sign their JWT
# with. Everything goes to spikes/.cache/ca/ (git-ignored) and is regenerated
# on every run. Only the spike's runner containers ever trust ca.pem; it is
# never installed on the host.
set -euo pipefail

out="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/.cache/ca"
rm -rf "$out"
mkdir -p "$out"
cd "$out"

openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 30 \
  -keyout ca.key -out ca.pem \
  -subj "/CN=signxline Spike D throwaway test CA" \
  -addext "basicConstraints=critical,CA:TRUE" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null

openssl req -newkey rsa:2048 -nodes -sha256 \
  -keyout stub.key -out stub.csr \
  -subj "/CN=demo.docusign.net" 2>/dev/null

cat > leaf.ext <<'EXT'
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature,keyEncipherment
extendedKeyUsage=serverAuth
subjectAltName=DNS:account-d.docusign.com,DNS:demo.docusign.net
EXT

openssl x509 -req -in stub.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
  -days 30 -sha256 -extfile leaf.ext -out stub.pem 2>/dev/null
cat stub.pem ca.pem > stub-chain.pem

# RSA key for the JWT grant, PKCS#1 ("BEGIN RSA PRIVATE KEY") as DocuSign's
# admin UI issues it.
openssl genrsa -traditional -out jwt-rsa.key 2048 2>/dev/null

chmod 644 ./*.pem ./*.key   # read by non-root users inside the containers
openssl x509 -in stub.pem -noout -subject -issuer -ext subjectAltName
echo "wrote $out"
