# /check

Run the full local CI gate before committing — mirrors `.github/workflows/ci.yml`.

Execute these in order, stop on first failure and report it:

1. `cargo fmt --all -- --check` — formatting
2. `cargo clippy --all-targets -- -D warnings` — lint (warnings = errors, matches CI `RUSTFLAGS=-D warnings`)
3. `cargo machete --with-metadata` — unused dependencies
4. `codespell -S "*.lock" -L "ratatui,serde"` — spell check

Report each step as ✅/❌ with a one-line summary. If any step fails, show the relevant
error lines and suggest the fix. Do NOT auto-commit — just report status.
