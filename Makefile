.PHONY: build install release test clean help

APP_NAME = dtcloud-code

help: ## Show this help
	@grep -E '^[a-zA-Z_-]+:.*?## .*$$' $(MAKEFILE_LIST) | sort | \
		awk 'BEGIN {FS = ":.*?## "}; {printf "\033[36m%-20s\033[0m %s\n", $$1, $$2}'

build: ## Build debug binary
	cargo build

release: ## Build release binary (optimized)
	cargo build --release

install: release ## Build and install to ~/.local/bin
	@mkdir -p $(HOME)/.local/bin
	cp target/release/$(APP_NAME) $(HOME)/.local/bin/$(APP_NAME)
	@echo "Installed to $$HOME/.local/bin/$(APP_NAME)"
	@echo "Make sure $$HOME/.local/bin is in your PATH"

test: ## Run all tests
	cargo test --workspace

check: ## Run clippy + fmt checks
	cargo clippy --all-targets
	cargo fmt --all --check

clean: ## Clean build artifacts
	cargo clean

run: release ## Quick run (e.g. `make run ARGS="explain this"`)
	./target/release/$(APP_NAME) $(ARGS)

chat: release ## Start interactive chat
	./target/release/$(APP_NAME) chat

setup: release ## Run setup wizard
	./target/release/$(APP_NAME) setup
