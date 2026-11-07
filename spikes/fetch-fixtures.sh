#!/usr/bin/env bash
# Clone the pinned DocuSign code-examples repositories (MIT) into
# spikes/.cache/<name>. Idempotent: skips a checkout already at the pinned SHA.
set -euo pipefail

cache="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/.cache"
mkdir -p "$cache"

repos=(
  "code-examples-node 079c5eb22f931932bc4480d14843071d3a3f2d01"
  "code-examples-python 1795aa630c9159c6138f67cdf9a4405a5547aea1"
  "code-examples-java e9aa39ed167cc743486cf0138a1270b884a0cbc5"
  "code-examples-csharp 523695c846123b74ba4deefbef1715c5022414ff"
)

for entry in "${repos[@]}"; do
  read -r name sha <<<"$entry"
  dir="$cache/$name"
  if [ -d "$dir/.git" ] && [ "$(git -C "$dir" rev-parse HEAD 2>/dev/null || true)" = "$sha" ]; then
    echo "$name: already at $sha"
    continue
  fi
  if [ ! -d "$dir/.git" ]; then
    git clone --filter=blob:none "https://github.com/docusign/$name.git" "$dir"
  fi
  git -C "$dir" fetch --filter=blob:none origin "$sha" 2>/dev/null || git -C "$dir" fetch origin
  git -C "$dir" checkout --quiet "$sha"
  echo "$name: checked out $sha"
done
