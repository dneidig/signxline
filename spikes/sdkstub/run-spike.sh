#!/usr/bin/env bash
# Spike D host wrapper: fresh stub, one language run, stub log saved.
# Usage: bash spikes/sdkstub/run-spike.sh <node|python|java|csharp>
#   Python certifi re-run: SPIKE_LOG=python-certifi SPIKE_PY_TRUST=certifi bash ... python
set -uo pipefail
lang="$1"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
logs="$here/../.cache/logs"
mkdir -p "$logs"
compose=(docker compose -f "$here/compose.yaml")
"${compose[@]}" down -t 1 >/dev/null 2>&1
"${compose[@]}" up -d stub
# SPIKE_LOG and SPIKE_PY_TRUST pass through for the Python certifi re-run.
"${compose[@]}" run --rm -e SPIKE_LOG="${SPIKE_LOG:-$lang}" -e SPIKE_PY_TRUST="${SPIKE_PY_TRUST:-env}" "$lang" bash "/spike/run-$lang.sh"
rc=$?
"${compose[@]}" logs --no-color --no-log-prefix stub > "$logs/stub-${SPIKE_LOG:-$lang}.log" 2>&1
"${compose[@]}" down -t 1 >/dev/null 2>&1
echo "runner exit $rc; logs: $logs/${SPIKE_LOG:-$lang}.log $logs/stub-${SPIKE_LOG:-$lang}.log"
exit $rc
