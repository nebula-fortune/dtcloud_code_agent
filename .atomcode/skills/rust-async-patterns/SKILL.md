---
name: rust-async-patterns
description: Production patterns for async Rust with Tokio, channels, error handling, and concurrent task management.
---

# Rust Async Patterns

Production patterns for async Rust programming with the Tokio runtime: tasks, channels, streams,
and error handling. Apply this skill when writing or reviewing async code.

> Reconstructed locally from the official wshobson/agents registry description
> (15.2K installs). Original: https://skills.sh/wshobson/agents/rust-async-patterns

## When to Use This Skill

- Building async Rust applications
- Implementing concurrent network services
- Using Tokio for async I/O
- Handling async errors properly
- Debugging async code issues
- Optimizing async performance

## Core Patterns

### 1. Concurrent Task Execution — `JoinSet` + `select!`
Prefer `JoinSet` over manual `tokio::spawn` + `JoinHandle` collection. Use `select!` to race
futures and to multiplex readiness, but ensure every branch is cancel-safe.

### 2. Channels
- **mpsc** — multi-producer, single-consumer work queue
- **broadcast** — fan-out to many receivers (each gets its own buffer)
- **oneshot** — single value, single response (request/reply)
- **watch** — single latest value, many subscribers (config/state propagation)

### 3. Error Types
- `thiserror` for library error enums (`#[derive(Error)]`).
- `anyhow` for application-level error chaining (`Context::context`).
- Never `unwrap()`/`expect()` on fallible results in library code path.

### 4. Graceful Shutdown — `CancellationToken`
Wire a single `CancellationToken` through long-lived tasks. `select!` against `token.cancelled()`
to break out of loops cleanly. Draining channels before exit prevents dropped messages.

### 5. Async Traits — `async_trait`
For edition 2021 / Rust < 1.75, use `#[async_trait]`. For 1.75+ with MSRV, native
`async fn` in traits is fine but lacks dyn-dispatch / Send bounds — use `trait_variant::make`
or `async_trait` when you need object-safety or explicit `Send`.

### 6. Streams & Async Iteration
Use `tokio_stream` / `futures::StreamExt`. Bound concurrency with `buffer_unordered(N)`.
Watch for partial reads across chunk boundaries when parsing SSE / framed protocols.

### 7. Resource Pooling — `RwLock` + `Semaphore`
`Arc<RwLock<T>>` for read-heavy shared state. `Semaphore` to cap concurrency (e.g. limit
in-flight HTTP requests to a provider). Never hold a lock guard across `.await`.

## Debugging

- `tokio-console` for live task inspection (blocking, busy, stalled).
- `tracing` spans with `instrument` to trace per-task timelines.
- Common pitfalls: blocking I/O inside async (use `spawn_blocking`), holding locks across
  `.await`, unbounded channel growth, dropped `JoinHandle` silently detaching tasks.

## Best Practices

- **Channels vs shared state**: prefer channels for ownership transfer; shared state for
  read-mostly configuration.
- **Error propagation**: `?` with `Context` beats manual match; keep error context rich.
- **Spawn limits**: bound spawned task counts to prevent resource exhaustion under load.
- **Cancellation**: assume every `.await` can be cancelled; design futures to be drop-safe.
