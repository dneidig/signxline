#!/usr/bin/env bash
# Spike D, Python: app/tests/esign_tests.py -k embedded against the stub.
source /spike/common.sh python

# 2. Trust: REQUESTS_CA_BUNDLE and SSL_CERT_FILE.
export REQUESTS_CA_BUNDLE=/ca/ca.pem SSL_CERT_FILE=/ca/ca.pem
# docusign-esign's client/api_response.py builds its urllib3 pool with
# ca_certs=certifi.where() unless code sets Configuration.ssl_ca_cert, so the
# two variables above do not reach it. SPIKE_PY_TRUST=certifi is the second,
# config-only attempt: append the CA to the runner image's certifi bundle
# (site-packages in the container, not the repo).
if [ "${SPIKE_PY_TRUST:-env}" = certifi ]; then
  bundle="$(python -c 'import certifi; print(certifi.where())')"
  cat /ca/ca.pem >> "$bundle"
  echo "trust: appended /ca/ca.pem to $bundle"
fi
precheck

step "runtime TLS check: requests, and urllib3 with the SDK's default CA (certifi)"
python - <<'PY'
import requests, urllib3, certifi
try:
    print("requests ok, HTTP", requests.get("https://account-d.docusign.com/oauth/userinfo").status_code)
except Exception as e:
    print("REQUESTS TLS FAILED:", e)
try:
    pm = urllib3.PoolManager(cert_reqs="CERT_REQUIRED", ca_certs=certifi.where(), retries=False)
    print("urllib3+certifi ok, HTTP", pm.request("GET", "https://account-d.docusign.com/oauth/userinfo").status)
except Exception as e:
    print("URLLIB3+CERTIFI TLS FAILED:", type(e).__name__, e)
PY

scratch_copy
# Config: test_config.py reads CLIENT_ID, USER_ID, SIGNER_EMAIL, SIGNER_NAME
# from the environment but always loads the key from ./app/private.key, and
# the app package imports app/ds_config.py, which the repo ships only as
# ds_config_sample.py. Both files are added to the scratch copy.
cp /ca/jwt-rsa.key /work/app/private.key
cp /work/app/ds_config_sample.py /work/app/ds_config.py
show_added

step "test: $(cat /deps/SDK_VERSION), $(python --version)"
python -m pytest app/tests/esign_tests.py -k embedded -p no:cacheprovider
echo "PYTEST EXIT $?"
