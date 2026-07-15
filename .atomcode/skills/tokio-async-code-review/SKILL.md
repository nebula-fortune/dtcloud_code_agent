---
name: tokio-async-code-review
description: Structured async Rust code review with objective gates — checks tokio features, runtime model, blocking APIs, and channel/sync primitives before reporting findings.
---

# Tokio Async Code Review

> Reconstructed locally from the official existential-birds/beagle registry entry
> (60 installs). Original: https://skills.sh/existential-birds/beagle/tokio-async-code-review

## Review Workflow

- **Check Cargo.toml** — Note tokio feature flags (`full`, `rt-multi-thread`, `macros`,
  `sync`, `fs`, `process`, `io-util`, `time`, `net`, `rt`). Missing features cause confusing
  compile errors. For this project: workspace declares
  `tokio = { version = "1", features = ["rt-multi-thread", "macros", "sync", "fs", "process", "io-util", "time", "net", "rt"] }`
  in the root `Cargo.toml` — verify each crate that uses `tokio` inherits the right subset.
- **Check runtime setup** — Is `#[tokio::main]` or manual runtime construction used?
  Multi-thread vs current-thread? This project uses `rt-multi-thread` (flavor in the root
  workspace deps).
- **Scan for blocking** — Search for `std::fs`, `std::net`, `std::thread::sleep`,
  CPU-heavy loops inside `async fn`. These stall the runtime.
- **Check channel usage** — Match channel type to communication pattern:
  `mpsc` (work queue), `broadcast` (fan-out), `oneshot` (request/reply),
  `watch` (latest-value). This project uses `tokio::sync::mpsc` in the TUI event loop
  (`cli/src/tui/event.rs`) and `tokio::sync::mpsc::unbounded_channel` for StreamEvent
  sinks (`core/src/agent/mod.rs`).
- **Check sync primitives** — Verify correct mutex type (`tokio::sync::Mutex` for
  guards held across `.await`, `std::sync::Mutex` only for brief synchronous critical
  sections), proper guard lifetimes, no deadlock potential from holding locks across
  `.await`.

## Gates (objective passes before conclusions)

Complete in order for the review scope. **Do not assert Critical or Major until the
relevant gate passes.** Each gate produces concrete `file:line` evidence before any
finding is reported.

### Gate 1 — Dependency surface
Read the crate (and workspace, if inherited) `Cargo.toml` that supplies `tokio`.
- **Pass**: Written note of `tokio` version and enabled features, OR explicit statement
  that there is no direct `tokio` dependency and where it comes from (workspace/path).

### Gate 2 — Runtime model
Locate runtime construction (`#[tokio::main]`, `Runtime::builder`, tests, or a library
with no owned runtime).
- **Pass**: One line naming flavor (`multi_thread` / `current_thread` / tests-only / none)
  and where it is defined.

### Gate 3 — Blocking inventory
Search reviewed paths for blocking APIs: `std::fs::`, `std::net::` without async wrappers,
`std::thread::sleep`, heavy CPU loops inside `async fn`.
- **Pass**: Each hit listed as `path:line` (or tool output excerpt), OR explicit
  "no blocking patterns found in reviewed async code" after a real search.

### Gate 4 — Protocol
Before any finding is reported, require `file:line` evidence for every asserted issue.
No speculative findings — every claim must point at real code.

## Severity Levels
- **Critical ❌**: Must fix — deadlock, data loss, runtime stall, cancellation unsafety
  that loses data.
- **Major ⚠️**: Should fix — risky pattern exploitable under specific conditions.
- **Minor 💡**: Observation — idiomatic improvement, not blocking.

## When to Auto-run
Run this review when async code in `crates/core/src/agent/`, `crates/provider-openai/`,
`crates/cli/src/tui/`, `crates/plugin/`, or `crates/tool-codegraph/` is edited —
especially changes touching `async fn`, `.await`, `tokio::spawn`, `select!`,
channels, or stream parsing.
