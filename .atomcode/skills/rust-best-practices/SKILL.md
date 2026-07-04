---
name: rust-best-practices
description: Idiomatic Rust coding standards based on Apollo GraphQL's best practices handbook.
---

# Rust Best Practices

Apply these guidelines when writing or reviewing Rust code. Based on Apollo GraphQL's
[Rust Best Practices Handbook](https://github.com/apollographql/rust-best-practices).

> Reconstructed locally from the official apollographql/skills registry description
> (13.2K installs). Original: https://skills.sh/apollographql/skills/rust-best-practices

## Reference Chapters

When reviewing, read the relevant chapter(s) from Apollo's handbook in parallel:

1. **Coding Styles & Idioms** — borrowing vs cloning, `Copy` trait, Option/Result handling,
   iterators, comments.
2. **Clippy & Linting** — clippy config, important lints, workspace lint setup.
3. **Performance Mindset** — profiling, avoiding redundant clones, stack vs heap,
   zero-cost abstractions.
4. **Error Handling** — `Result` vs panic, `thiserror` vs `anyhow`, error hierarchies.
5. **Automated Testing** — test naming, one assertion per test, snapshot testing.
6. **Generics & Dispatch** — static vs dynamic dispatch, trait objects.
7. **Type State Pattern** — compile-time state safety, when to use it.
8. **Comments vs Documentation** — when to comment, doc comments, rustdoc.
9. **Understanding Pointers** — thread safety, `Send`/`Sync`, pointer types.

## Quick Reference

| Topic | Rule |
|-------|------|
| Ownership | Borrow over clone; only clone when crossing thread/task boundaries |
| Errors | `Result` everywhere, `thiserror` for libs, `anyhow` for apps |
| Panics | Avoid; use `expect("reason")` not `unwrap()` when unavoidable |
| Clippy | Enforce `redundant_clone`, `large_enum_variant`, `needless_collect` |
| Allows | Prefer `#[expect(lint, reason = "...")]` over `#[allow(lint)]`; justify |
| Tests | Descriptive names (`test_x_when_y_then_z`), one assertion per test |

## Lints to Enforce (workspace `Cargo.toml` or `lib.rs`)

```rust
#![warn(clippy::all, clippy::pedantic)]
#![warn(clippy::redundant_clone, clippy::large_enum_variant, clippy::needless_collect)]
```

## Performance

- Profile with release builds (`cargo build --release`); debug builds mislead.
- Prefer stack allocation (`[T; N]`, small `struct`s) over heap (`Vec`, `Box`) when size is bounded.
- Avoid redundant clones — pass references where possible.
- Zero-cost abstractions: iterators, generics, monomorphization are free; use them.
