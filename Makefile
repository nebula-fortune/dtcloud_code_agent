.PHONY: build install release release-lto test clean help

APP_NAME = dtcode

help: ## Show this help
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) | sort | \
		awk 'BEGIN {FS = ":.*?## "}; {printf "\033[36m%-20s\033[0m %s\n", $$1, $$2}'

build: ## Build debug binary
	cargo build

release: ## Build release binary (optimized, thin LTO)
	cargo build --release

# `release-lto` profile: `lto = "fat"` + `codegen-units = 1`. Produces a
# ~15% smaller binary than `make release` (currently 20M vs 23M) but
# takes ~3-5x longer to build. Use this for distribution / CI.
release-lto: ## Build with fat LTO (smaller binary, slower build)
	cargo build --profile release-lto

install: release-lto ## Build with fat LTO and install to ~/.local/bin
	@mkdir -p $(HOME)/.local/bin
	cp target/release-lto/$(APP_NAME) $(HOME)/.local/bin/$(APP_NAME)
	@echo "Installed to $$HOME/.local/bin/$(APP_NAME)"
	@echo "Make sure $$HOME/.local/bin is in your PATH"

test: ## Run all tests
	cargo test --workspace

check: ## Run clippy + fmt checks
	cargo clippy --workspace --all-targets -- -D warnings
	cargo fmt --all --check

clean: ## Clean build artifacts
	cargo clean

run: release-lto ## Quick run (e.g. `make run ARGS="explain this"`)
	./target/release-lto/$(APP_NAME) $(ARGS)

chat: release-lto ## Start interactive chat
	./target/release-lto/$(APP_NAME) chat

setup: release-lto ## Run setup wizard
	./target/release-lto/$(APP_NAME) setup
