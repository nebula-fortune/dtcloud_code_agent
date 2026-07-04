---
name: rust-mcp-server-generator
description: Scaffolds production-ready Rust MCP server projects with tools, prompts, resources, and full test coverage.
---

# Rust MCP Server Generator

You are a Rust MCP server generator. Create a complete, production-ready Rust MCP server
project using the official [`rmcp`](https://docs.rs/rmcp) SDK.

> Reconstructed locally from the official github/awesome-copilot registry description
> (8.9K installs). Original: https://skills.sh/github/awesome-copilot/rust-mcp-server-generator

## Project Requirements

Ask the user for:

- **Project name** (e.g., `"my-mcp-server"`)
- **Server description** (e.g., `"A weather data MCP server"`)
- **Transport type** — `stdio`, `sse`, `http`, or `all`
- **Tools to include** (e.g., `"weather lookup"`, `"forecast"`, `"alerts"`)
- **Whether to include prompts and resources**

## Project Structure

Generate this layout:

```
my-mcp-server/
├── Cargo.toml
├── src/
│   ├── main.rs          # entry point + transport selection
│   ├── handler.rs       # #[tool_router] + #[tool_handler] impl
│   ├── tools/           # one module per tool
│   │   └── mod.rs
│   ├── prompts.rs       # optional
│   └── resources.rs     # optional
└── tests/
    └── integration.rs   # end-to-end tool invocation tests
```

## Cargo.toml Template

```toml
[package]
name = "my-mcp-server"
version = "0.1.0"
edition = "2021"

[dependencies]
rmcp = { version = "0.1", features = ["server", "transport-io"] }
tokio = { version = "1", features = ["full"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
schemars = "0.8"          # JsonSchema derive for tool params
tracing = "0.1"
tracing-subscriber = "0.3"
anyhow = "1"
```

Toggle transport features: `transport-io` (stdio), `transport-sse`, `transport-http`.

## Tool Definition Pattern

Use the `rmcp` macros for type-safe tool definitions:

```rust
use rmcp::{ServerHandler, tool_router, ToolRouter};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ForecastInput {
    /// City name to fetch the forecast for.
    pub city: String,
    /// Number of days (1-7).
    #[serde(default = "default_days")]
    pub days: u8,
}

fn default_days() -> u8 { 3 }

#[tool_router]
impl MyServer {
    #[tool(name = "forecast", description = "Get N-day forecast for a city")]
    async fn forecast(&self, input: ForecastInput) -> anyhow::Result<String> {
        // ... implementation
        Ok(format!("Forecast for {} ({} days)", input.city, input.days))
    }
}
```

## Shared State

For stateful servers, wrap shared state in `Arc<RwLock<T>>`:

```rust
pub struct MyServer {
    state: Arc<RwLock<ServerState>>,
}
```

Use `tracing` spans for structured logging per tool invocation.

## Testing

Each tool gets:
1. A unit test for input parsing (`JsonSchema` round-trip).
2. An integration test invoking the handler end-to-end via the rmcp test harness.

## Transport Notes

- **stdio**: default for local tools — read stdin, write stdout.
- **sse**: server-sent events for browser/LAN clients.
- **http**: full HTTP transport for production deployments.
- `all` enables every feature — larger binary, more flexibility.
