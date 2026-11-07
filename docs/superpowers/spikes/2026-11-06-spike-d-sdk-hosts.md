# Spike D: DocuSign example suites against a stub on isolated DNS

- Date: 2026-11-06
- Plan: 1.0 (spikes), Task 5
- Code: `spikes/sdkstub` (throwaway): an axum + rustls HTTPS stub,
  `gen-ca.sh`, `compose.yaml`, one Dockerfile and one `run-<lang>.sh` per
  language, `common.sh`, `TlsCheck.java` and the host wrapper `run-spike.sh`
- Runtime: podman 6.1.4 behind the `docker` CLI, Docker Compose 5.7.0,
  netavark/aardvark-dns. Images: `node:22` (v22.23.3), `python:3.12`
  (3.12.16), `maven:3-eclipse-temurin-17` (17.0.21), `mcr.microsoft.com/dotnet/sdk:8.0`
  (8.0.427), stub built in `rust:1-bookworm` and run on `debian:bookworm-slim`
- Example repositories (MIT), pinned and mounted read-only at `/repo`:
  node `079c5eb2`, python `1795aa63`, java `e9aa39ed`, csharp `523695c8`
- Logs (git-ignored): `spikes/.cache/logs/{node,python,python-certifi,java,csharp}.log`
  and the matching `stub-*.log`

## Verdict: PASS (Python and Java with trust/runner deviations; see rulings)

Under the brief's criterion, all four suites' embedded-signing tests
reached `POST …/views/recipient` on the stub, and every one of those tests
passed. None of the example source was changed. No call reached the
internet. Every JWT `aud` was the bare host `account-d.docusign.com`, with
no scheme and no port.

Two of the brief's prescribed steps did not work as written. Both
problems sit in the harness, not in SDK compatibility. Each is recorded
below as a FAIL of that step, along with what made the language work:

1. **Python trust: the prescribed step failed.** `REQUESTS_CA_BUNDLE` /
   `SSL_CERT_FILE` do not reach the SDK. `docusign-esign` 5.4.0
   (`client/api_response.py`) builds its urllib3 pool with
   `ca_certs=certifi.where()` unless code sets
   `Configuration.ssl_ca_cert`. The suite then failed at
   `POST /oauth/token` with `CERTIFICATE_VERIFY_FAILED`. Appending the
   test CA to the runner image's certifi bundle
   (`site-packages/certifi/cacert.pem` in the container, not the repo)
   fixed it. This is roadmap §9.1 fallback 3 (local DNS/TLS), applied
   through the runner environment. Design §15.2 lists the wrong Python
   mechanism and needs correcting.
2. **Java runner: the prescribed step failed.**
   `mvn -Dtest=EmbeddedSigningTest test` runs **0 tests** on any network.
   The pinned pom has `junit-jupiter-api` but no `junit-jupiter-engine`,
   so surefire 2.22.2 falls back to its JUnit 3 provider and reports
   `Tests run: 0` / `No tests were executed!`. This is a defect in the
   pinned suite, not a host or TLS issue. The same compiled
   `tests.eSignature.EmbeddedSigningTest` class was run instead with the
   JUnit Platform Console Launcher 1.8.2 (matching the managed
   jupiter-api 5.8.2). All 4 of its tests passed. None of §9.1's three
   fallbacks covers this: it changes the test runner, not the
   configuration. It needs a §15.2 note, or a `decisions.md` entry if the
   controller treats it as leaving "runs as-is".

If the controller reads "Mostly works is FAIL" as covering these
deviations, Python and Java become FAIL on the prescribed mechanism. The
blockers and fallbacks would stay as stated above.

## Results

| | Node | Python | Java | C# |
|---|---|---|---|---|
| SDK version | `docusign-esign` 8.5.0 (npm) | `docusign-esign` 5.4.0 (PyPI) | `docusign-esign-java` 6.4.0 (Jersey 3.0.9, HttpUrlConnection) | `DocuSign.eSign.dll` 8.5.0 (the test project's ref; launcher refs 8.4.0) |
| Token call URL | `https://account-d.docusign.com/oauth/token` | same | same | same |
| Raw `aud` | `"account-d.docusign.com"` | `"account-d.docusign.com"` | `"account-d.docusign.com"` | `"account-d.docusign.com"` |
| JWT header `alg` | `RS256` | `RS256` | `RS256` | **`http://www.w3.org/2001/04/xmldsig-more#rsa-sha256`** |
| `scope` | `"signature impersonation"` | `"signature impersonation"` | **`"signature"`** | `"signature impersonation"` |
| REST base for envelopes | hard-coded `BASE_PATH` (`test/constants.js`) | userinfo `base_uri` + `/restapi` (`test_helper.py`) | hard-coded `TestConfig.BasePath` + `/restapi` | userinfo `base_uri` (default account) + `/restapi` |
| Trust that worked | `NODE_EXTRA_CA_CERTS` | CA appended to certifi's `cacert.pem` (prescribed env vars: **FAIL**) | PKCS12 truststore via `-Djavax.net.ssl.trustStore` (JVM flag on the test JVM) | `update-ca-certificates` (system store) |
| Test runner | `npx mocha test/envelopeTests.js -g "sendEnvelopeForEmbeddedSigning"` | `python -m pytest app/tests/esign_tests.py -k embedded` | JUnit Console Launcher on the compiled class (prescribed `mvn` runs 0 tests: **FAIL**) | `dotnet test launcher-csharp.Tests --filter EmbeddedSigning` |
| Tests | 1 passing | 2 passed | 4 successful | 3 passed |
| Reached `views/recipient` | yes | yes | yes | yes |
| Result | **PASS** | **PASS** (with the certifi trust) | **PASS** (with the console launcher) | **PASS** |

Every JWT signature was checked against the generated public key
(`openssl dgst -sha256 -verify` over `header.payload`): `Verified OK` for
all four. So C#'s `alg` is only a different label for RSASSA-PKCS1-v1_5
with SHA-256.

The REST-base row is read from the code, since the stub's `base_uri`
equals the hard-coded host and the logs alone can't tell the two apart.
Node and Java need `demo.docusign.net` to resolve to signxline. Python and
C# follow `base_uri`, so for them only the OAuth host has to be mapped.

## Findings for the signxline design

- **`aud`:** all four send the bare host `account-d.docusign.com`.
  signxline's token endpoint must accept that value in the test network.
  This spike didn't see `https://host` or `host:443` from any SDK, but
  Review Focus 4 stands for other SDK versions.
- **`alg`:** the C# SDK labels RS256 as
  `http://www.w3.org/2001/04/xmldsig-more#rsa-sha256` (the
  System.IdentityModel URI). A JWT verifier that accepts only `RS256` would
  reject every C# client. signxline must treat that URI as an alias for
  RS256 and must never fall back to "none".
- **Header key order and typ:** Java sends `{"typ":"JWT","alg":"RS256"}`;
  the others put `alg` first. All send `typ: "JWT"`.
- **`scope`:** Java's ESIGNATURE scopes are just `signature`, without
  `impersonation`. The token endpoint must not require `impersonation` in
  the JWT grant.
- **Token request:** `application/x-www-form-urlencoded`, carrying
  `assertion` and `grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer`
  (C# adds `; charset=utf-8`).
- **Token and userinfo frequency:** the Java suite requests a token and
  userinfo once per test-class instance (5 times for 4 tests). C# does
  this 3 times for 3 tests.
- **Field types:** `pingFrequency` arrives as the number `600` from Node
  and as the string `"600"` from Java and C#. Python doesn't send it. The
  request parser must accept both. `documentId` is the number `1` from
  Python and the string `"3"` from the others.
- **Python `authenticationMethod`** is `"None"` (capital N); the others send
  `"none"`. C# sends the user GUID as `clientUserId` (the test passes
  `ImpersonatedUserId`), while the others send `"1000"`.

## What the stub needed

Only the brief's endpoints. No suite called anything else: no envelope
read-back and no `/oauth/userinfo` variant. The only 404 in each stub log
is the harness's own TLS pre-check `GET https://demo.docusign.net/restapi/`.

## Isolation and trust checks (Review Focus 5)

Each run first shows that both names resolve to the stub (`getent`) and
that `https://example.com` can't be reached from `spikenet`. It then runs:

1. `curl --cacert /ca/ca.pem https://account-d.docusign.com/oauth/userinfo`
   (prints the userinfo JSON), plus a handshake to `demo.docusign.net`;
2. a runtime-native check without `--cacert`:
   - Node: `https.get`
   - Python: `requests`, and urllib3 with `certifi.where()`, which is what
     the SDK uses
   - Java: `TlsCheck.java` (HttpsURLConnection) with the truststore flags
   - .NET: curl against the system store, which .NET reads through
     OpenSSL on Linux

Check 2 caught the Python problem before the suite ran. In the first
Python run it printed `requests ok, HTTP 200` but
`URLLIB3+CERTIFI TLS FAILED: ... self-signed certificate in certificate chain`.
The suite then failed with the same TLS error at `/oauth/token`. That run
is recorded as a trust FAIL, not as SDK incompatibility.

The test CA, the leaf (`SAN DNS:account-d.docusign.com, DNS:demo.docusign.net`)
and the JWT RSA key (PKCS#1) are generated per run into
`spikes/.cache/ca/` by `gen-ca.sh`. They are mounted only into the
containers. The host's `/etc/hosts` and trust store were not touched.

## Configuration added to scratch copies

Each runner copies `/repo` (read-only) to `/work`. The `diff -rq /repo /work`
in each log shows that only these were added:

- Node: `node_modules`, a symlink to the image's `npm ci` install. No config
  file: `test/testConfig.js` reads `SIGNER_EMAIL`, `SIGNER_NAME`, `APP_URL`,
  `CLIENT_ID`, `USER_ID` and `PRIVATE_KEY` from the environment.
- Python:
  - `app/private.key`: `test_config.py` always reads `./app/private.key`
  - `app/ds_config.py`, a verbatim copy of the repo's
    `app/ds_config_sample.py`: the `app` package imports it
  - Credentials come from the environment (`CLIENT_ID`, `USER_ID`,
    `SIGNER_EMAIL`, `SIGNER_NAME`).
- Java: nothing. `TestConfig` reads `IMPERSONATED_USER_ID`, `CLIENT_ID`,
  `SIGNER_EMAIL`, `SIGNER_NAME` and `PRIVATE_KEY` from the environment.
  Build output (`target/`) is created by Maven.
- C#: nothing. `TestConfig` reads the same variables as Java. `bin/` and
  `obj/` are created by `dotnet`.

The values used: integration key `22222222-2222-2222-2222-222222222222`,
user GUID `33333333-3333-3333-3333-333333333333`, signer
`signer@example.test` (name "Spike Signer").

## Proof per language (verbatim log lines)

Each language's final run, quoted verbatim. No secrets appear: the only
bearer token is the stub's literal `stub`, and the JWT assertions aren't
quoted. In every run, the TLS pre-check printed the same userinfo JSON.

### Node

From `spikes/.cache/logs/node.log` (TLS pre-check, then the runtime-native check):

```
=== TLS pre-check: curl --cacert /ca/ca.pem ===
{"accounts":[{"account_id":"00000000-0000-0000-0000-000000000001","account_name":"Spike","base_uri":"https://demo.docusign.net","is_default":true}],"email":"signer@example.test","family_name":"User","given_name":"Spike","name":"Spike User","sub":"33333333-3333-3333-3333-333333333333"}
demo.docusign.net handshake ok, HTTP 404
node https ok, HTTP 200
```

From `spikes/.cache/logs/stub-node.log`:

```
REQ POST host=demo.docusign.net /restapi/v2.1/accounts/00000000-0000-0000-0000-000000000001/envelopes/11111111-1111-1111-1111-111111111111/views/recipient content-type=application/json user-agent=Swagger-Codegen/v2.1/8.5.0/node/v22.23.3 authorization=Bearer stub
RES 201
```

Test-runner pass line(s), from `spikes/.cache/logs/node.log`:

```
  1 passing (137ms)
MOCHA EXIT 0
```

### Python (certifi run)

From `spikes/.cache/logs/python-certifi.log` (TLS pre-check, then the runtime-native check):

```
=== TLS pre-check: curl --cacert /ca/ca.pem ===
{"accounts":[{"account_id":"00000000-0000-0000-0000-000000000001","account_name":"Spike","base_uri":"https://demo.docusign.net","is_default":true}],"email":"signer@example.test","family_name":"User","given_name":"Spike","name":"Spike User","sub":"33333333-3333-3333-3333-333333333333"}
demo.docusign.net handshake ok, HTTP 404
requests ok, HTTP 200
urllib3+certifi ok, HTTP 200
```

From `spikes/.cache/logs/stub-python-certifi.log`:

```
REQ POST host=demo.docusign.net /restapi/v2.1/accounts/00000000-0000-0000-0000-000000000001/envelopes/11111111-1111-1111-1111-111111111111/views/recipient content-type=application/json user-agent=Swagger-Codegen/v2.1/5.4.0/python3/3.12.16 authorization=Bearer stub
RES 201
```

Test-runner pass line(s), from `spikes/.cache/logs/python-certifi.log`:

```
2 passed, 20 deselected, 3 warnings in 0.62s
PYTEST EXIT 0
```

### Java (console launcher run)

From `spikes/.cache/logs/java.log` (TLS pre-check, then the runtime-native check):

```
=== TLS pre-check: curl --cacert /ca/ca.pem ===
{"accounts":[{"account_id":"00000000-0000-0000-0000-000000000001","account_name":"Spike","base_uri":"https://demo.docusign.net","is_default":true}],"email":"signer@example.test","family_name":"User","given_name":"Spike","name":"Spike User","sub":"33333333-3333-3333-3333-333333333333"}
demo.docusign.net handshake ok, HTTP 404
java HttpsURLConnection ok, HTTP 200
```

From `spikes/.cache/logs/stub-java.log`:

```
REQ POST host=demo.docusign.net /restapi/v2.1/accounts/00000000-0000-0000-0000-000000000001/envelopes/11111111-1111-1111-1111-111111111111/views/recipient content-type=application/json user-agent=Swagger-Codegen/v2.1/6.4.0/Java/17.0.21 authorization=Bearer stub
RES 201
```

Test-runner pass line(s), from `spikes/.cache/logs/java.log`:

```
[         4 tests found           ]
[         4 tests successful      ]
[         0 tests failed          ]
JUNIT CONSOLE EXIT 0
```

### C#

From `spikes/.cache/logs/csharp.log` (TLS pre-check, then the runtime-native check):

```
=== TLS pre-check: curl --cacert /ca/ca.pem ===
{"accounts":[{"account_id":"00000000-0000-0000-0000-000000000001","account_name":"Spike","base_uri":"https://demo.docusign.net","is_default":true}],"email":"signer@example.test","family_name":"User","given_name":"Spike","name":"Spike User","sub":"33333333-3333-3333-3333-333333333333"}
demo.docusign.net handshake ok, HTTP 404
system-store ok, HTTP 200
```

From `spikes/.cache/logs/stub-csharp.log`:

```
REQ POST host=demo.docusign.net /restapi/v2.1/accounts/00000000-0000-0000-0000-000000000001/envelopes/11111111-1111-1111-1111-111111111111/views/recipient content-type=application/json; charset=utf-8 user-agent=Swagger-Codegen/v2.1/8.5.0/C#/.NET 8.0.3 authorization=Bearer stub
RES 201
```

Test-runner pass line(s), from `spikes/.cache/logs/csharp.log`:

```
Test Run Successful.
Total tests: 3
     Passed: 3
DOTNET TEST EXIT 0
```

With `--logger "console;verbosity=normal"`, dotnet prints
`Test Run Successful.` / `Total tests: 3` / `Passed: 3` rather than the
minimal-verbosity `Passed! … 3` line.

## Key log excerpts

Stub, Node (token call):

```
REQ POST host=account-d.docusign.com /oauth/token content-type=application/x-www-form-urlencoded user-agent=Swagger-Codegen/v2.1/8.5.0/node/v22.23.3
TOKEN jwt header (raw): {"alg":"RS256","typ":"JWT"}
TOKEN jwt payload (raw): {"iss":"22222222-2222-2222-2222-222222222222","aud":"account-d.docusign.com","iat":1794020394,"exp":1794023994,"scope":"signature impersonation","sub":"33333333-3333-3333-3333-333333333333"}
```

Stub, Python (certifi run):

```
TOKEN jwt payload (raw): {"iss":"22222222-2222-2222-2222-222222222222","sub":"33333333-3333-3333-3333-333333333333","aud":"account-d.docusign.com","iat":1794020435,"exp":1794024035,"scope":"signature impersonation"}
REQ POST host=demo.docusign.net /restapi/v2.1/accounts/00000000-0000-0000-0000-000000000001/envelopes/11111111-1111-1111-1111-111111111111/views/recipient content-type=application/json user-agent=Swagger-Codegen/v2.1/5.4.0/python3/3.12.16
```

Stub, Java:

```
REQ POST host=account-d.docusign.com /oauth/token content-type=application/x-www-form-urlencoded user-agent=Jersey/3.0.9 (HttpUrlConnection 17.0.21)
TOKEN jwt header (raw): {"typ":"JWT","alg":"RS256"}
TOKEN jwt payload (raw): {"aud":"account-d.docusign.com","sub":"33333333-3333-3333-3333-333333333333","scope":"signature","iss":"22222222-2222-2222-2222-222222222222","exp":1794024150,"iat":1794020550}
```

Stub, C#:

```
REQ POST host=account-d.docusign.com /oauth/token content-type=application/x-www-form-urlencoded; charset=utf-8 user-agent=Swagger-Codegen/v2.1/8.5.0/C#/.NET 8.0.3
TOKEN jwt header (raw): {"alg":"http://www.w3.org/2001/04/xmldsig-more#rsa-sha256","typ":"JWT"}
TOKEN jwt payload (raw): {"exp":1794024250,"iat":1794020650,"scope":"signature impersonation","aud":"account-d.docusign.com","iss":"22222222-2222-2222-2222-222222222222","sub":"33333333-3333-3333-3333-333333333333"}
```

Python, first run (prescribed trust):

```
requests ok, HTTP 200
URLLIB3+CERTIFI TLS FAILED: SSLError [SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: self-signed certificate in certificate chain (_ssl.c:1011)
E urllib3.exceptions.MaxRetryError: HTTPSConnectionPool(host='account-d.docusign.com', port=443): Max retries exceeded with url: /oauth/token (Caused by SSLError(SSLCertVerificationError(1, '[SSL: CERTIFICATE_VERIFY_FAILED] certificate verify failed: self-signed certificate in certificate chain (_ssl.c:1011)')))
ERROR app/tests/esign_tests.py::Testing::test_embedded_signing_worker - urlli...
```

Java, prescribed command (A), then the console launcher (B):

```
[ERROR] Failed to execute goal org.apache.maven.plugins:maven-surefire-plugin:2.22.2:test (default-test) on project code-examples-java: No tests were executed!
Tests run: 0, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: 0.003 s - in tests.eSignature.EmbeddedSigningTest
...
│  └─ EmbeddedSigningTest ✔
│     ├─ MakeRecipientViewRequest_CorrectInputValues_RecipientViewRequest() ✔
│     ├─ CreateEnvelope_CorrectInputValues_EnvelopeId() ✔
│     ├─ MakeEnvelope_CorrectInputValues_EnvelopeDefinition() ✔
│     └─ EmbeddedSigning_CorrectInputValues_ViewUrl() ✔
[         4 tests successful      ]
```

## How to reproduce

```bash
bash spikes/fetch-fixtures.sh
bash spikes/sdkstub/gen-ca.sh
docker compose -f spikes/sdkstub/compose.yaml build          # needs the internet
bash spikes/sdkstub/run-spike.sh node                        # likewise python, java, csharp
SPIKE_LOG=python-certifi SPIKE_PY_TRUST=certifi bash spikes/sdkstub/run-spike.sh python
```

`run-spike.sh` starts a fresh stub, runs
`docker compose run --rm <lang> bash /spike/run-<lang>.sh`, saves the
stub's log and takes the project down. With podman, the user socket must
be running (`systemctl --user start podman.socket`).

## Notes

- Each image's build stage runs on the default network and only installs
  dependencies. For Java, the build stage resolves surefire with a
  `-Dtest` pattern that matches nothing. No example test ran with internet
  access, so no live DocuSign call was ever made.
- The Java runner was built three times. The second build dropped the
  surefire plugin from the offline cache, so that run's step A failed on
  plugin resolution instead (`java-attempt2.log`). The third build fixed
  this, and its run is the one recorded.
- The C# suite's JWT helper catches every non-consent exception and
  carries on. A TLS failure there would surface later, as a null account
  and a request to `…/accounts/null/…`. This is another reason the
  separate pre-check matters.
- FluentAssertions 8.x prints a non-commercial licence notice during the
  C# run. It is a dependency of DocuSign's test project, not of signxline.
