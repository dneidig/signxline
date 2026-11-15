#!/usr/bin/env bash
# Usage: scripts/check-migrations.sh <base> <head>
# Fails if a migration added in base..head is numbered at or below the highest
# migration in the same driver folder at <base>. Migrations take their number
# when the branch merges (CONTRIBUTING.md, "Migration numbers"): the store
# applies only versions above the highest one a database has recorded, so a
# lower number merged later would be skipped.
set -euo pipefail

base=${1:?usage: check-migrations.sh <base> <head>}
head=${2:?usage: check-migrations.sh <base> <head>}
root=crates/signxline-store/migrations

# The pathspecs below are relative to the repository root, so run from there
# whatever directory the script was called from.
cd "$(git rev-parse --show-toplevel)"

for ref in "$base" "$head"; do
	if ! git rev-parse --verify --quiet "$ref^{commit}" >/dev/null; then
		echo "::error::$ref is not a commit in this clone; fetch it first (e.g. git fetch upstream)"
		exit 2
	fi
done

bad=0
added=0
for driver in sqlite postgres; do
	dir=$root/$driver

	latest=0
	while IFS= read -r path; do
		name=${path##*/}
		[[ $name =~ ^([0-9]{4})_ ]] || continue
		n=$((10#${BASH_REMATCH[1]}))
		((n > latest)) && latest=$n
	done < <(git ls-tree -r --name-only "$base" -- "$dir/")

	while IFS= read -r path; do
		[ -n "$path" ] || continue
		name=${path##*/}
		[[ $name =~ ^([0-9]{4})_ ]] || continue
		added=$((added + 1))
		n=$((10#${BASH_REMATCH[1]}))
		if ((n <= latest)); then
			printf '::error file=%s::migration %s is numbered at or below the base branch latest (%04d) in %s; renumber it to %04d or higher\n' \
				"$path" "$name" "$latest" "$dir" "$((latest + 1))"
			bad=$((bad + 1))
		fi
	done < <(git diff --diff-filter=A --name-only "$base" "$head" -- "$dir/")
done

if [ "$bad" -gt 0 ]; then
	echo "$bad of $added new migration(s) are out of order. See CONTRIBUTING.md, \"Migration numbers\"."
	exit 1
fi
echo "Migration order ok: $added new migration(s)."
