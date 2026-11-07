#!/usr/bin/env bash
# Spike D, C#: EmbeddedSigningCeremonyUnitTests against the stub.
source /spike/common.sh csharp

# 2. Trust: the system store, which .NET on Linux reads through OpenSSL.
cp /ca/ca.pem /usr/local/share/ca-certificates/spike-ca.crt
update-ca-certificates
precheck

step "runtime TLS check: curl with the system store only (what .NET/OpenSSL reads)"
curl -sS -o /dev/null -w 'system-store ok, HTTP %{http_code}\n' https://account-d.docusign.com/oauth/userinfo \
  || { echo "SYSTEM STORE TLS FAILED"; exit 3; }

scratch_copy
# Config: none. TestConfig reads IMPERSONATED_USER_ID, CLIENT_ID,
# SIGNER_EMAIL, SIGNER_NAME, PRIVATE_KEY from the environment when
# launcher-csharp/appsettings.json is absent.
show_added

export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1 DOTNET_SKIP_FIRST_TIME_EXPERIENCE=1
step "test: $(cat /deps/SDK_VERSION), dotnet $(dotnet --version)"
dotnet test launcher-csharp.Tests --filter EmbeddedSigning --logger "console;verbosity=normal"
echo "DOTNET TEST EXIT $?"
