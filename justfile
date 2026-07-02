# DeepSeek-Rust development tasks

# Default recipe — show help
default:
    @just --list

# Format code
fmt:
    cargo fmt --all

# Check formatting
fmt-check:
    cargo fmt --all -- --check

# Lint with clippy
clippy:
    cargo clippy --all-targets --all-features -- -D warnings

# Build release
build:
    cargo build --release

# Build dev
build-dev:
    cargo build

# Run tests
test:
    cargo test --all

# Run tests for specific crate, e.g. `just test-p core`
test-p crate:
    cargo test -p {{crate}}

# Run all checks (CI simulation)
check: fmt-check clippy build test

# Install dev dependencies
install-deps:
    cargo install cargo-deny
    cargo install cargo-machete
    pip install codespell

# Audit dependencies
audit:
    cargo deny check advisories licenses bans sources

# Spell check
spell:
    codespell -S "*.lock" -L "ratatui,serde"

# Clean build artifacts
clean:
    cargo clean

# Watch mode (requires cargo-watch)
watch cmd:
    cargo watch -x check -x test -s "{{cmd}}"
