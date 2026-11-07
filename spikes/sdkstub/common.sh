# Spike D: shared setup sourced by run-<lang>.sh inside a runner container.
# Usage: source /spike/common.sh <lang>
set -uo pipefail
SPIKE_LANG="$1"
exec > >(tee "/logs/${SPIKE_LOG:-$SPIKE_LANG}.log") 2>&1

step() { echo; echo "=== $* ==="; }

# 1. Credentials, as the suites read them from the environment. Values are the
#    brief's fixed spike values; the key is the throwaway one from gen-ca.sh.
export CLIENT_ID=22222222-2222-2222-2222-222222222222
export USER_ID=33333333-3333-3333-3333-333333333333            # node, python
export IMPERSONATED_USER_ID=33333333-3333-3333-3333-333333333333 # java, csharp
export SIGNER_EMAIL=signer@example.test
export SIGNER_NAME="Spike Signer"
export APP_URL=http://localhost:3000
PRIVATE_KEY="$(cat /ca/jwt-rsa.key)"
export PRIVATE_KEY

step "isolation: name resolution and no outside route"
getent hosts account-d.docusign.com demo.docusign.net
if curl -sS -m 5 -o /dev/null https://example.com 2>/dev/null; then
  echo "ISOLATION BROKEN: reached example.com"; exit 4
else
  echo "ok: example.com unreachable from spikenet"
fi

# 3. TLS pre-check (Review Focus 5), independent of the SDK and its runtime.
precheck() {
  step "TLS pre-check: curl --cacert /ca/ca.pem"
  if ! curl -sS --retry 10 --retry-connrefused --retry-delay 1 \
      --cacert /ca/ca.pem https://account-d.docusign.com/oauth/userinfo; then
    echo; echo "TLS PRE-CHECK FAILED (account-d.docusign.com): trust/DNS problem, not an SDK result"; exit 3
  fi
  echo
  if ! curl -sS --cacert /ca/ca.pem -o /dev/null -w 'demo.docusign.net handshake ok, HTTP %{http_code}\n' \
      https://demo.docusign.net/restapi/; then
    echo "TLS PRE-CHECK FAILED (demo.docusign.net)"; exit 3
  fi
}

# Copy the read-only repo into the writable scratch dir /work. Only config
# files are added afterwards; show_added lists every difference.
scratch_copy() {
  step "scratch copy /repo -> /work"
  cp -a /repo/. /work/
}
show_added() {
  step "files in /work that differ from the pinned repo (/repo)"
  diff -rq /repo /work || true
}
