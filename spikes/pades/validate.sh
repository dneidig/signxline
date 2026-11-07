#!/usr/bin/env bash
# Spike C: validate a sealed PDF with pyHanko in a throwaway venv.
# usage: bash spikes/pades/validate.sh <sealed.pdf> <ca.pem>
# Controller ruling: pyHanko + pyhanko-cli (the CLI is a separate package since
# pyHanko 0.29), no extras, pinned.
set -euo pipefail
PYHANKO_VERSION=0.38.1
PYHANKO_CLI_VERSION=0.6.0
here="$(cd "$(dirname "$0")" && pwd)"
venv="$here/../.cache/venv"
if [ ! -x "$venv/bin/pyhanko" ]; then
  python3 -m venv "$venv"
  "$venv/bin/pip" install --quiet "pyHanko==$PYHANKO_VERSION" "pyhanko-cli==$PYHANKO_CLI_VERSION"
fi
"$venv/bin/pip" show pyHanko pyhanko-cli pyhanko-certvalidator 2>/dev/null | grep -E '^(Name|Version):'
"$venv/bin/pyhanko" sign validate --pretty-print --trust "$2" "$1"
echo "--- summary line (pyhanko sign validate --trust-replace)"
"$venv/bin/pyhanko" sign validate --trust "$2" --trust-replace "$1"
echo "--- AdES / PAdES level (pades/ades_check.py)"
"$venv/bin/python" -I "$here/ades_check.py" "$1" "$2"
