# /test

Run the full test suite for the DeepSeek-Rust workspace.

1. Run `cargo test --workspace` and capture the result.
2. Summarize: total passed / failed / ignored, and wall time.
3. For any failing test, show the panic message + the failing assertion, and point to the
   likely source location.
4. If a test is flaky/async-related (timeout, channel hang), flag it for the
   `rust-async-reviewer` skill.

Do NOT modify tests to make them pass — report honestly.
