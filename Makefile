.PHONY: dev test test-pg lint deny desktop-lint desktop-test desktop-deny desktop-dev

PG_CONTAINER := signxline-test-pg
PG_PORT ?= 55432
PG_URL := postgres://postgres:signxline@127.0.0.1:$(PG_PORT)/postgres

# Run the server with the development configuration.
dev:
	cargo run -p signxline -- serve --config examples/dev.yaml

# Run all tests. PostgreSQL tests are skipped unless SIGNXLINE_TEST_PG_URL is set.
test:
	cargo test --workspace

# Run all tests, including PostgreSQL ones, against a throwaway postgres:15.
test-pg:
	@docker rm -f $(PG_CONTAINER) >/dev/null 2>&1 || true
	docker run --rm -d --name $(PG_CONTAINER) -e POSTGRES_PASSWORD=signxline \
		-p 127.0.0.1:$(PG_PORT):5432 postgres:15
	@trap 'docker stop $(PG_CONTAINER) >/dev/null' EXIT; \
	until docker exec $(PG_CONTAINER) pg_isready -U postgres >/dev/null 2>&1; do sleep 1; done; \
	SIGNXLINE_TEST_PG_URL=$(PG_URL) cargo test --workspace

lint:
	cargo fmt --check
	cargo clippy --workspace --all-targets -- -D warnings

deny:
	cargo deny check

# The desktop app is a workspace of its own. Only the targets below need Node
# and, on Linux, the development packages of GTK and WebKitGTK.
DESKTOP := apps/desktop
DESKTOP_NPM := $(DESKTOP)/node_modules/.package-lock.json
DESKTOP_PAGE := $(DESKTOP)/dist/index.html
DESKTOP_PAGE_SOURCES := $(filter-out %.test.ts,$(wildcard $(DESKTOP)/src/*.* $(DESKTOP)/src/*/*.*)) \
	$(addprefix $(DESKTOP)/,index.html package.json tsconfig.json vite.config.ts)

# npm writes this file last, so an installation that broke off is repeated.
# After a change of package.json, `npm ci` checks that the lock file still fits.
$(DESKTOP_NPM): $(DESKTOP)/package-lock.json $(DESKTOP)/package.json
	cd $(DESKTOP) && npm ci --ignore-scripts --no-audit --no-fund
	touch $@

# Tauri puts the built page into the app at compile time, so it must exist first.
$(DESKTOP_PAGE): $(DESKTOP_NPM) $(DESKTOP_PAGE_SOURCES)
	cd $(DESKTOP) && npm run build

desktop-lint: $(DESKTOP_NPM) $(DESKTOP_PAGE)
	cd $(DESKTOP)/src-tauri && cargo fmt --check
	cd $(DESKTOP)/src-tauri && cargo clippy --all-targets -- -D warnings
	cd $(DESKTOP) && npm run check

desktop-test: $(DESKTOP_NPM) $(DESKTOP_PAGE)
	cd $(DESKTOP)/src-tauri && cargo test
	cd $(DESKTOP) && npm run test
	cd $(DESKTOP) && node --test release/*.test.mjs

# Both checks always run, so that one failure doesn't hide the other.
desktop-deny:
	@status=0; \
	(cd $(DESKTOP)/src-tauri && cargo deny check) || status=1; \
	(cd $(DESKTOP) && node release/npm-licences.mjs package-lock.json) || status=1; \
	exit $$status

# Run the desktop app with live reload of the page.
desktop-dev: $(DESKTOP_NPM)
	cd $(DESKTOP) && npm run tauri -- dev
