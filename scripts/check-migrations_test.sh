#!/usr/bin/env bash
# Tests for scripts/check-migrations.sh. Builds throwaway repositories and
# runs the check against one branch per case.
set -euo pipefail

script="$(cd "$(dirname "$0")" && pwd)/check-migrations.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mig=crates/signxline-store/migrations
fails=0

# new_repo <dir> [files in the base commit...]
new_repo() {
	local dir=$1
	shift
	mkdir -p "$dir"
	cd "$dir"
	git init -q -b main .
	git config user.email t@example.invalid
	git config user.name t
	git config commit.gpgsign false
	echo base > README.md
	for f in "$@"; do
		mkdir -p "$(dirname "$f")"
		echo "-- base" > "$f"
	done
	git add -A && git commit -qm base
}

# run_case <name> <base-ref> <want-exit> <must-contain> <must-not-contain> -- <files to add...>
run_case() {
	local name=$1 base=$2 want=$3 has=$4 hasnt=$5
	shift 6
	git checkout -q -b "$name" main
	for f in "$@"; do
		mkdir -p "$(dirname "$f")"
		echo "-- $name" > "$f"
	done
	git add -A && git commit -qm "$name"
	local out got=0
	out=$("$script" "$base" "$name" 2>&1) || got=$?
	git checkout -q main
	if [ "$got" -ne "$want" ]; then
		echo "FAIL $name (exit $got, want $want)"; echo "$out" | sed 's/^/  | /'; fails=$((fails + 1)); return
	fi
	if [ -n "$has" ] && ! grep -qF -- "$has" <<<"$out"; then
		echo "FAIL $name (output lacks $has)"; echo "$out" | sed 's/^/  | /'; fails=$((fails + 1)); return
	fi
	if [ -n "$hasnt" ] && grep -qF -- "$hasnt" <<<"$out"; then
		echo "FAIL $name (output names $hasnt)"; echo "$out" | sed 's/^/  | /'; fails=$((fails + 1)); return
	fi
	echo "ok $name"
}

# A repository whose main already has migration 0002 in both driver folders.
new_repo "$tmp/with" "$mig/sqlite/0001_foundation.sql" "$mig/postgres/0001_foundation.sql" \
	"$mig/sqlite/0002_jobs.sql" "$mig/postgres/0002_jobs.sql"

run_case no-migration main 0 "0 new migration(s)" "" -- docs/x.md
run_case next-number main 0 "2 new migration(s)" "" -- "$mig/sqlite/0003_a.sql" "$mig/postgres/0003_a.sql"
run_case stale-number main 1 "0002_b.sql" "" -- "$mig/sqlite/0002_b.sql"
run_case one-stale-of-two main 1 "0001_c.sql" "0003_d.sql" -- "$mig/sqlite/0001_c.sql" "$mig/sqlite/0003_d.sql"
# Each driver folder is compared with its own latest.
run_case stale-postgres-only main 1 "postgres/0002_e.sql" "sqlite/0003_e.sql" -- "$mig/sqlite/0003_e.sql" "$mig/postgres/0002_e.sql"
# A base that was never fetched must be an error, not "ok".
run_case missing-ref nosuchref 2 "nosuchref" "" -- docs/y.md

# Run from a subdirectory: the answer must not depend on the current directory.
git checkout -q -b from-subdir main
echo "-- from-subdir" > "$mig/sqlite/0002_s.sql"
git add -A && git commit -qm from-subdir
got=0
out=$(cd "$mig" && "$script" main from-subdir 2>&1) || got=$?
git checkout -q main
if [ "$got" -eq 1 ] && grep -qF -- "0002_s.sql" <<<"$out"; then
	echo "ok from-subdir"
else
	echo "FAIL from-subdir (exit $got, want 1)"; echo "$out" | sed 's/^/  | /'; fails=$((fails + 1))
fi

# A repository with no migrations folder yet (signxline before Plan 1.1 Task 3).
new_repo "$tmp/without"
run_case first-migration main 0 "2 new migration(s)" "" -- "$mig/sqlite/0001_foundation.sql" "$mig/postgres/0001_foundation.sql"

if [ "$fails" -gt 0 ]; then
	echo "$fails case(s) failed"
	exit 1
fi
echo "all cases passed"
