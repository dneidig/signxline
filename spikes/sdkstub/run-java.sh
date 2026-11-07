#!/usr/bin/env bash
# Spike D, Java: EmbeddedSigningTest against the stub.
source /spike/common.sh java

# 2. Trust: keytool -importcert into a temporary truststore.
TS=/tmp/spike-truststore.p12
keytool -importcert -noprompt -alias spike-ca -file /ca/ca.pem \
  -keystore "$TS" -storetype PKCS12 -storepass spikepass
TRUST="-Djavax.net.ssl.trustStore=$TS -Djavax.net.ssl.trustStorePassword=spikepass -Djavax.net.ssl.trustStoreType=PKCS12"
precheck

step "runtime TLS check: JVM HttpsURLConnection with the truststore"
# shellcheck disable=SC2086
java $TRUST /spike/TlsCheck.java https://account-d.docusign.com/oauth/userinfo || { echo "JVM TLS FAILED"; exit 3; }

scratch_copy
# Config: none. TestConfig reads IMPERSONATED_USER_ID, CLIENT_ID,
# SIGNER_EMAIL, SIGNER_NAME, PRIVATE_KEY from the environment when
# src/main/resources/application.json and private.key are absent.
show_added

step "test (A, as prescribed): $(cat /deps/SDK_VERSION), $(java -version 2>&1 | head -1)"
# The truststore goes to the forked surefire JVM through argLine, and is also
# set on the Maven JVM itself.
# shellcheck disable=SC2086
mvn -o -B -q $TRUST -DargLine="$TRUST" -Dtest=EmbeddedSigningTest test
rc=$?
echo "MVN EXIT $rc"
step "surefire report"
cat target/surefire-reports/*EmbeddedSigningTest.txt 2>/dev/null || echo "(no surefire report)"

# B: the pom has no JUnit 5 engine, so surefire cannot run these tests. Run
# the same compiled class with the JUnit Platform Console Launcher instead
# (test runner only; no source or pom change).
step "test (B, JUnit Platform Console Launcher 1.8.2)"
mvn -o -B -q test-compile dependency:build-classpath -Dmdep.outputFile=/tmp/cp.txt
# shellcheck disable=SC2086
java $TRUST -jar /deps/junit-console.jar \
  -cp "target/test-classes:target/classes:$(cat /tmp/cp.txt)" \
  --select-class tests.eSignature.EmbeddedSigningTest --details=tree --disable-banner
echo "JUNIT CONSOLE EXIT $?"
