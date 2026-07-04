---
name: rust-testing
description: Comprehensive Rust testing patterns for writing reliable, maintainable tests following TDD methodology — unit, integration, property-based, and benchmark.
---

# Rust Testing Patterns

Comprehensive Rust testing patterns for writing reliable, maintainable tests following
TDD methodology.

> Reconstructed locally from the official affaan-m/everything-claude-code registry entry
> (5.2K installs). Original: https://skills.sh/affaan-m/everything-claude-code/rust-testing

## When to Use

- Writing new Rust functions, methods, or traits
- Adding test coverage to existing code
- Creating benchmarks for performance-critical code
- Implementing property-based tests for input validation
- Following TDD workflow in Rust projects

## Test Categories

### 1. Unit Tests — `#[cfg(test)] mod tests`
Co-locate with the module under test. Private items are reachable from the inline
`tests` module (Rust's inline test module can access private items).

```rust
pub fn clean_editor_output(input: &str) -> String {
    input.lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_editor_strips_lines_starting_with_hash() {
        let input = "# top comment\nactual line\n# another comment\n";
        assert_eq!(clean_editor_output(input), "actual line");
    }
}
```
*(Pattern used in this project — see `crates/cli/tests/cli_helpers.rs`.)*

### 2. Integration Tests — `tests/` directory
Live in `<crate>/tests/`. Access only the **public** API of the crate. Each file is a
separate crate; share helpers via a `tests/common/` module.

```rust
// crates/cli/tests/file_picker_e2e.rs
use dtcloud_code_cli::tui::state::App;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[test]
fn typing_opens_picker_with_anchor_at_at() {
    let mut app = App::new();
    app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('@'), KeyModifiers::NONE));
    assert_eq!(app.picker_anchor, Some(1));
}
```
*(Pattern used in this project — see `crates/cli/tests/file_picker_e2e.rs`, which drives
`App::handle_key` directly without a real TTY.)*

### 3. Doc Tests — `///` comments with fenced code
Rust runs code blocks in doc comments as tests via `cargo test`. Use for
illustrative API usage.

### 4. Property-Based Tests
Use the `proptest` crate for input-validation functions. Generate many random inputs
and assert invariants hold.

### 5. Benchmarks — `#[bench]` / `criterion`
For performance-critical code. Use `criterion` (stable) rather than the nightly
`test::Bencher`.

## TDD Workflow in Rust

1. **Red** — Write a failing test first (`cargo test` fails to compile or assertion fails).
2. **Green** — Write the minimum code to make it pass.
3. **Refactor** — Improve the code with the test as a safety net.

## Naming Conventions

This project follows the convention in existing tests:
- Descriptive names describing the input + expected behavior:
  `clean_editor_strips_lines_starting_with_hash`
  `clean_editor_preserves_internal_blank_lines`
  `typing_opens_picker_with_anchor_at_at`
- One logical assertion per test (see `cli_helpers.rs`).

## Project-Specific Test Commands

From `Makefile` and `justfile`:
- `cargo test --workspace` — run all tests across the 11-crate workspace
- `cargo test -p dtcloud-code-cli` — scope to one crate
- `cargo test --test file_picker_e2e` — single integration test file
- `cargo test clean_editor` — filter by test name substring

## Coverage & Lint Gates

This project enforces in CI (`RUSTFLAGS="-D warnings"`):
- `cargo clippy --all-targets` — includes test code
- `cargo machete --with-metadata` — unused deps
- `codespell` — spelling

Test code must pass clippy just like production code.

## Common Pitfalls to Test For

- **Async tests**: use `#[tokio::test]` not `#[test]` for async fns.
- **Flaky tests**: avoid real time/sockets; use `wiremock` (see
  `crates/provider-openai/tests/sse_integration.rs` for the pattern).
- **State leakage**: each test gets a fresh process, but module-level `static`/`lazy_static`
  can leak within a process — prefer per-test setup.
- **Unwrap in tests**: acceptable in test setup, but prefer `expect("reason")` for
  diagnostic clarity.
