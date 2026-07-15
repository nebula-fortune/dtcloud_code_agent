---
name: project-conventions
description: Code style, build commands, and project conventions for the dtcloud-code/DeepSeek-Rust workspace. Apply when writing or reviewing code.
user-invocable: false
---

## Build & Test Commands

- **Full build**: `cargo build --workspace`
- **Full test**: `cargo test --workspace`
- **Lint (0 warning policy)**: `cargo clippy --workspace --all-targets -- -D warnings`
- **Format**: `cargo fmt` (must run before every commit)
- **Single crate**: `cargo test -p <crate-name>` (e.g. `-p dtcloud-code-core`)

## Code Style

- Rust 2021 edition
- Libraries use `thiserror` for error types, applications use `anyhow`
- Use `map_err` + `?` over `.unwrap()` / `.expect()` (except in tests)
- All public items must have `///` doc comments
- User-facing errors must **never panic** — use `eprintln!` + return
- `unreachable!()` / `todo!()` are considered technical debt

## Module Organization

- 11 crates in workspace: core, memory, config, provider-openai, provider-claude, secrets, tool-builtin, tool-codegraph, permission, plugin, cli
- Each crate in `crates/<name>/`
- All provider crates registered in 4 places: `commands/mod.rs`, `serve.rs`, `chat/mod.rs` ×2
- New tools go in `tool-builtin/src/<name>.rs` and registered in `lib.rs::all_builtins`

## Testing

- All new code must have unit tests
- Test naming: descriptive snake_case (e.g. `test_parse_skill_without_frontmatter`)
- For provider tests, use `wiremock` for SSE integration tests
- Run `cargo test --workspace` before considering any task "done"

## Commit Convention

- End commit messages with:
  ```
  Co-Authored-By: AtomCode (deepseek-v4-flash) <noreply@atomgit.com>
  ```
- Describe **what** and **why**, not just the file changed