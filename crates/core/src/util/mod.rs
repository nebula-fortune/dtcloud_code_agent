//! Cross-cutting helpers shared by `core` modules. Currently exposes
//! [`atomic_write`] and [`atomic_write_with_mode`] for persisting config-like
//! files (OAuth tokens, last-session pointer, ...) without ever leaving the
//! file half-written if the process is killed mid-write.
//!
//! Pattern mirrors `crates/config/src/credentials.rs::set_in` (temp file +
//! rename + 0600 chmod) — pulling it into one place avoids drift between
//! auth/session-store/quota-log writers and gives the existing call sites a
//! single, well-tested primitive.

mod atomic;
mod env;
mod paths;
mod redact;

pub use atomic::{atomic_write, atomic_write_with_mode};
pub use env::safe_env_subset;
pub use paths::{dtcloud_data_dir, dtcloud_data_dir_or_temp, home_dir};
pub use redact::redact_secrets;

#[cfg(test)]
mod tests;
