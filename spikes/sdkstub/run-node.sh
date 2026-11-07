#!/usr/bin/env bash
# Spike D, Node: test/envelopeTests.js embedded-signing test against the stub.
source /spike/common.sh node

# 2. Trust: NODE_EXTRA_CA_CERTS.
export NODE_EXTRA_CA_CERTS=/ca/ca.pem
precheck

step "runtime TLS check: node https with NODE_EXTRA_CA_CERTS only"
node -e "require('https').get('https://account-d.docusign.com/oauth/userinfo', r => { console.log('node https ok, HTTP', r.statusCode); r.resume(); }).on('error', e => { console.log('NODE TLS FAILED', e.message); process.exit(3); })" || exit 3

scratch_copy
# Config: none. testConfig.js reads SIGNER_EMAIL, SIGNER_NAME, APP_URL,
# CLIENT_ID, USER_ID, PRIVATE_KEY from the environment when
# config/appsettings.json is absent. node_modules is the image's install.
ln -s /deps/node_modules /work/node_modules
show_added

step "test: $(cat /deps/SDK_VERSION), node $(node --version)"
npx mocha test/envelopeTests.js -g "sendEnvelopeForEmbeddedSigning"
echo "MOCHA EXIT $?"
